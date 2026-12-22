use crate::titles::Titles;
use crate::workers;
use hal_lib::app::App;
use hal_lib::sessions::count;
use hal_lib::{config, harness, metrics, models, spend, ui, usage};

/// A background worker's result, drained by the event loop between frames.
pub(crate) enum ScanMsg {
    SessionList(Vec<models::SessionInfo>),
    /// The full transcript archive for the session finder, built off the
    /// event loop by [`Effect::BuildSessionIndex`](app::Effect::BuildSessionIndex).
    SessionIndex(Vec<hal_lib::sessions::index::IndexedSession>),
    Detail(models::SessionDetail),
    Usage(usage::UsageInfo),
    Spend(spend::Spend),
    SessionCounts(count::SessionCounts),
    Metrics(metrics::MetricsAnalysis),
    TaskStats(Vec<(String, hal_lib::tasks::stats::TaskStats)>),
    MetricsProgress {
        scanned: usize,
        total: usize,
    },
    GhCreateDone {
        name: String,
        result: Result<String, String>,
    },
    /// Fresh on-disk snapshot of every persistent agent (Agents tab).
    Harness(Vec<harness::AgentSnapshot>),
    /// What an Inbox source answered (see [`hal_lib::inbox`]).
    Inbox {
        source: String,
        answer: Result<hal_lib::inbox::Listing, String>,
    },
    /// A source's word on an act: the status line, success or failure.
    InboxActed(Result<String, String>),
    /// What a source said when asked to explain the item `key`.
    InboxExplained {
        key: String,
        answer: Result<String, String>,
    },
    /// A persistent agent finished a tick; carries its status-bar line.
    HarnessTick(harness::supervisor::TickReport),
    /// Result of a `send::send_prompt` run off the event-loop thread (see
    /// [`spawn_dispatch`](crate::workers::spawn_dispatch)). `ok` carries the
    /// finished status line, success or failure.
    DispatchResult {
        ok: Result<String, String>,
    },
    /// A line for the status bar from a worker with nothing else to change.
    Status(String),
}

/// Apply one drained [`ScanMsg`] to `app`. A `SessionList` also queues
/// titlers for untitled sessions.
///
/// Returns true when the message changed anything the renderer shows. A
/// `SessionList` reports no change on the common all-idle tick so the caller
/// can skip the repaint; every other message exists to change visible state,
/// so it always returns true.
pub(crate) fn apply_scan_msg(app: &mut App, msg: ScanMsg, titles: &Titles) -> bool {
    match msg {
        ScanMsg::SessionList(mut sessions) => {
            titles.queue_missing(&mut sessions);
            let changed = app.update_sessions(sessions);
            for question in app.take_question_news() {
                workers::spawn_notification(question);
            }
            return changed;
        }
        ScanMsg::TaskStats(stats) => app.tasks.board.update_stats(stats),
        ScanMsg::SessionIndex(index) => app.update_session_index(index),
        ScanMsg::Detail(detail) => app.update_detail(detail),
        ScanMsg::Usage(u) => {
            let line = ui::build_usage_line(&u);
            app.update_usage(u, line);
        }
        ScanMsg::Spend(s) => {
            let budget_usd = config::get().spend.weekly_budget_usd;
            app.update_spend(ui::build_spend_line(&s, budget_usd));
        }
        ScanMsg::SessionCounts(c) => {
            app.update_session_counts(c);
        }
        ScanMsg::Metrics(m) => {
            app.update_metrics(m);
        }
        ScanMsg::MetricsProgress { scanned, total } => {
            app.update_metrics_progress(scanned, total);
        }
        ScanMsg::GhCreateDone { name, result } => {
            if let Some(picker) = app.folder_picker.as_mut() {
                picker.reload();
                if result.is_ok() {
                    if let Some(idx) = picker.entries.iter().position(|e| e == &name) {
                        picker.selection = idx;
                    }
                }
            }
            let status = match result {
                Ok(url) if !url.is_empty() => {
                    format!("created {} — press space to spawn", url)
                }
                Ok(_) => format!("created {} — press space to spawn", name),
                Err(e) => format!("gh create failed: {}", e),
            };
            app.set_status(status);
        }
        ScanMsg::Harness(agents) => app.update_harness(agents),
        ScanMsg::Inbox { source, answer } => {
            let configured = config::get().inbox.sources.keys();
            let configured: Vec<&str> = configured.map(String::as_str).collect();
            app.inbox.update(&source, answer, &configured);
        }
        ScanMsg::InboxActed(said) => match said {
            Ok(line) => app.set_status(line),
            Err(e) => app.set_error(e),
        },
        ScanMsg::InboxExplained { key, answer } => {
            if let Err(e) = &answer {
                app.set_error(e.clone());
            }
            app.inbox.adopt_explanation(key, answer);
        }
        ScanMsg::HarnessTick(report) => {
            if !report.ok {
                app.set_status(report.status);
            } else {
                log::info!("harness: {}", report.status);
            }
        }
        ScanMsg::DispatchResult { ok } => {
            // Success and failure both already hold the rendered
            // status line; either way it goes straight to the bar.
            app.set_status(ok.unwrap_or_else(|e| e));
        }
        ScanMsg::Status(line) => app.set_status(line),
    }
    true
}
