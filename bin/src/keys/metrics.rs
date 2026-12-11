use crate::scan_msg::ScanMsg;
use crossterm::event::KeyEvent;
use hal_lib::app::App;
use hal_lib::keymap::{self, MetricsKey};
use hal_lib::{live_view, models, platform};
use tokio::sync::mpsc;

pub(super) fn handle(app: &mut App, key: KeyEvent, scan_tx: &mpsc::Sender<ScanMsg>) {
    let Some(key) = keymap::resolve(app.keys.maps().metrics, &key) else {
        return;
    };
    match key {
        MetricsKey::Down => {
            app.metrics_nav_down();
        }
        MetricsKey::Up => {
            app.metrics_nav_up();
        }
        MetricsKey::Open => {
            if let Some(row) = app.selected_metrics_session().cloned() {
                let under = |dir: Option<std::path::PathBuf>| {
                    dir.is_some_and(|dir| row.jsonl_path.starts_with(dir))
                };
                let agent_kind = if under(platform::paths::pi_sessions_dir()) {
                    hal_lib::agent::AgentKind::Pi
                } else if under(platform::paths::harness_sessions_dir()) {
                    hal_lib::agent::AgentKind::Harness
                } else {
                    hal_lib::agent::AgentKind::Claude
                };
                let lv = live_view::LiveView::review(
                    row.jsonl_path.clone(),
                    agent_kind,
                    row.peak_timestamp_ms,
                );
                if lv.messages.is_empty() {
                    app.set_status(format!(
                        "can't open {}: {} missing or empty",
                        models::short_sid(&row.session_id),
                        row.jsonl_path.display()
                    ));
                } else {
                    app.enter_live_tail(lv);
                }
            }
        }
        MetricsKey::Refresh => {
            app.metrics.analysis = None;
            crate::workers::spawn_metrics(scan_tx.clone());
        }
    }
}
