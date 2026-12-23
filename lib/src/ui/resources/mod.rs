//! Resources tab: what the broker lends out, who has it, and how well it
//! is used. Laid out as Inbox is: the resources down the side, the selected
//! one's page beside them.
//!
//! - `list`: the resources under their groups, and each account's quota
//! - `page`: the selected resource's state, numbers, advice, chart and
//!   holders, over the window its frame picks

use crate::app::App;
use crate::resource_stats::{ResourceReport, State};
use crate::ui::common::Dot;
use crate::ui::palette::{theme, DIM_TEXT};
use crate::ui::split::Split;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

mod list;
mod page;

const FAINT: Color = Color::Rgb(60, 60, 75);

pub(crate) fn render_resources_body(frame: &mut Frame, area: Rect, app: &mut App) {
    app.render.split = Default::default();
    app.render.resource_windows.clear();
    if area.height < 2 || area.width < 10 {
        return;
    }
    app.resources.reload_if_stale();
    let report = app.resources.report();
    if report.resources.is_empty() {
        render_empty(frame, area);
        return;
    }
    let split = Split::of(area, false);
    app.render.split.page = split.page;
    list::render(frame, split, app, &report);
    if !split.page.is_empty() {
        page::render(frame, split, app, &report);
    }
    split.dim_unfocused(frame);
}

fn render_empty(frame: &mut Frame, area: Rect) {
    let path = crate::resources::config_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "~/.hal/resources.toml".into());
    let text = format!(
        " No resources in {path}. Add a [resources.<name>] table with a host and a description; see docs/resource-management.md."
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            text,
            Style::default().fg(DIM_TEXT),
        )))
        .wrap(Wrap { trim: false }),
        area,
    );
}

/// A resource's dot: gray while it is free, white while it is held, green
/// while someone waits for it.
fn dot(r: &ResourceReport) -> Dot {
    match &r.state {
        State::Free => Dot::Resting,
        State::Held { queue, .. } if queue.is_empty() => Dot::Working,
        State::Held { .. } => Dot::Waiting,
    }
}

/// The resource's mark: a phone, a checkout, a game client, or a machine.
/// Its group says which when it has one; a description mentions other
/// things too.
fn icon(r: &crate::resource_stats::Resource) -> &'static str {
    let text = match &r.group {
        Some(group) => group.to_lowercase(),
        None => format!(
            "{} {}",
            r.name,
            r.description.as_deref().unwrap_or_default()
        )
        .to_lowercase(),
    };
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    if has(&["phone", "android", "ios", "device", "tablet"]) {
        "󰄜"
    } else if has(&["checkout", "repo", "git", "worktree", "editor"]) {
        "󰊢"
    } else if has(&["gpu", "cuda"]) {
        "󰢮"
    } else if has(&["client", "game"]) {
        "󰊴"
    } else {
        "󰒋"
    }
}

/// Usage colour of a 0..=1 share: the title bar's quota colours.
fn share_color(share: f64) -> Color {
    if share >= 0.8 {
        theme().usage_high
    } else if share >= 0.5 {
        theme().usage_mid
    } else {
        theme().usage_low
    }
}

/// `share` as a whole percent.
fn pct(share: f64) -> String {
    // An empty sum is `-0.0`; adding zero keeps the sign off the screen.
    format!("{:.0}%", (share * 100.0).round() + 0.0)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::resource_stats::Window;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// A day of a phone and two checkouts: the phone is fought over and
    /// sat on, one checkout is busy, the other unused.
    fn write_fixture(now: f64) {
        let hal = crate::platform::paths::hal_home().unwrap();
        let dir = hal.join("resources");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            hal.join("resources.toml"),
            r#"
[hosts.main]
[hosts.wh]
ssh = "workhorse"
[resources.android]
host = "wh"
description = "Android phone, for installing and running a client build"
group = "Devices"
[resources.main-tps]
host = "main"
description = "TPS checkout + Unity Editor on this machine"
group = "Checkouts"
[resources.wh-tps]
host = "wh"
description = "TPS checkout + Unity Editor on the workhorse"
group = "Checkouts"
[accounts.cc-1]
provider = "claude"
home_mode = "default"
[accounts.codex-1]
provider = "codex"
home = "~/.codex"
"#,
        )
        .unwrap();
        let h = 3600.0;
        let hold = |res: &str,
                    holder: &str,
                    kind: &str,
                    role: &str,
                    skill: Option<&str>,
                    start: f64,
                    len: f64,
                    waited: f64,
                    ended: &str,
                    idle: Option<f64>| {
            serde_json::json!({"type": "hold", "resource": res, "holder": holder, "who": "worker",
                "kind": kind, "role": role, "skill": skill, "start": now - start,
                "end": now - start + len, "waited": waited, "ended": ended, "idle": idle, "tools": 10})
            .to_string()
        };
        let lines = [
            hold(
                "android",
                "tk-1",
                "tps",
                "verification",
                None,
                20.0 * h,
                2.0 * h,
                0.0,
                "exit",
                Some(1.2 * h),
            ),
            hold(
                "android",
                "tk-2",
                "tps",
                "verification",
                None,
                15.0 * h,
                1.5 * h,
                900.0,
                "release",
                Some(0.6 * h),
            ),
            hold(
                "android",
                "tk-3",
                "tps",
                "implementation",
                Some("device-test"),
                9.0 * h,
                0.5 * h,
                1200.0,
                "release",
                Some(60.0),
            ),
            hold(
                "android",
                "tk-4",
                "tps",
                "verification",
                None,
                6.0 * h,
                3.0 * h,
                0.0,
                "exit",
                Some(2.0 * h),
            ),
            hold(
                "main-tps",
                "tk-5",
                "tps",
                "implementation",
                None,
                23.0 * h,
                6.0 * h,
                0.0,
                "release",
                Some(0.2 * h),
            ),
            hold(
                "main-tps",
                "tk-6",
                "tps",
                "implementation",
                None,
                12.0 * h,
                8.0 * h,
                0.0,
                "release",
                Some(0.5 * h),
            ),
        ];
        std::fs::write(dir.join("ledger.jsonl"), lines.join("\n") + "\n").unwrap();
        std::fs::write(
            dir.join("holdings.json"),
            serde_json::json!({"holds": {"android": {"session": "w7", "holder": "tk-7", "who": "worker",
                "kind": "tps", "role": "verification", "skill": null, "start": now - 0.4 * h, "waited": 300,
                "activity": {"last": now - 600.0, "idle": 0, "tools": 4, "in_tool": false, "ends_seen": true}}},
                "waits": {"w8 android": {"session": "w8", "holder": "tk-8", "who": "worker", "kind": "tps",
                "role": "implementation", "skill": null, "resource": "android", "start": now - 200.0}}})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("usage.json"),
            r#"{"cc-1": {"health": "ready", "windows": [{"name": "five_hour", "used": 63.0}, {"name": "seven_day", "used": 41.0}]},
                "codex-1": {"health": "login_required", "windows": []}}"#,
        )
        .unwrap();
    }

    fn draw(app: &mut App, w: u16, h: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal
            .draw(|f| render_resources_body(f, f.area(), app))
            .unwrap();
        let buf = terminal.backend().buffer().clone();
        (0..h)
            .map(|y| {
                (0..w)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_tab_draws_the_list_the_page_and_the_accounts() {
        crate::test_util::with_temp_home(|| {
            write_fixture(crate::app::resources_now());
            let mut app = App::new();
            // The checkouts stand first; android, the last one, has the story.
            app.resources.reload();
            app.resources.select(2);
            let screen = draw(&mut app, 140, 48);
            if std::env::var_os("SHOW_RESOURCES").is_some() {
                println!("{screen}");
            }
            for needle in [
                " Checkouts ─",
                "2 of 2 free",
                "0 of 1 free",
                "3 to fix  24m",
                " Accounts ─",
                "5h 63%  7d 41%",
                "login required",
                " ● android ",
                "Last  24h  7d  30d   press w",
                "Held 24m by tps/verification · queued: tps/implementation",
                "Devices · on wh · ssh workhorse",
                "31% busy",
                "typical hold",
                "What to fix",
                "never released it",
                "When it was busy",
                "Who held it",
                "unreleased",
            ] {
                assert!(screen.contains(needle), "missing {needle:?} in\n{screen}");
            }
        });
    }

    // The page scrolls when it is taller than the screen, stops at its end,
    // and opens at its top for another resource.
    #[test]
    fn the_page_scrolls_to_its_end_and_no_further() {
        crate::test_util::with_temp_home(|| {
            write_fixture(crate::app::resources_now());
            let mut app = App::new();
            app.resources.reload();
            app.resources.select(2);
            assert!(!draw(&mut app, 120, 16).contains("device-test"));
            for _ in 0..20 {
                app.resources.scroll_page(false);
            }
            assert!(draw(&mut app, 120, 16).contains("device-test"));
            let end = app.resources.page_scroll;
            assert!(end < 200, "clamped, not {end}");
            app.resources.nav(-1);
            assert_eq!(app.resources.page_scroll, 0);
            // The narrowest page beside a list still fits the whole table.
            app.resources.nav(1);
            assert!(draw(&mut app, 80, 48).contains(" unreleased │"));
        });
    }

    // A click on a row selects its resource; a heading takes none. The
    // wheel moves the cursor over the list and the page over the page.
    #[test]
    fn the_mouse_selects_a_row_and_scrolls_the_page() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        crate::test_util::with_temp_home(|| {
            write_fixture(crate::app::resources_now());
            let mut app = App::new();
            app.current_tab = crate::app::Tab::Resources;
            draw(&mut app, 120, 16);
            let mouse = |app: &mut App, kind, column, row| {
                app.mouse(MouseEvent {
                    kind,
                    column,
                    row,
                    modifiers: KeyModifiers::NONE,
                });
            };
            let click = MouseEventKind::Down(MouseButton::Left);
            mouse(&mut app, click, 3, 2);
            assert_eq!(app.resources.selected, 1);
            mouse(&mut app, click, 3, 0);
            assert_eq!(app.resources.selected, 1);
            mouse(&mut app, MouseEventKind::ScrollDown, 3, 2);
            assert_eq!(app.resources.selected, 2);
            mouse(&mut app, MouseEventKind::ScrollDown, 60, 8);
            assert_eq!(app.resources.selected, 2);
            assert!(app.resources.page_scroll > 0);
        });
    }

    #[test]
    fn a_click_on_a_window_chip_reports_over_it() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        crate::test_util::with_temp_home(|| {
            write_fixture(crate::app::resources_now());
            let mut app = App::new();
            app.current_tab = crate::app::Tab::Resources;
            let screen = draw(&mut app, 140, 48);
            let (row, line) = screen
                .lines()
                .enumerate()
                .find(|(_, l)| l.contains("30d"))
                .unwrap();
            let column = line[..line.find("30d").unwrap()].chars().count();
            app.mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: column as u16,
                row: row as u16,
                modifiers: KeyModifiers::NONE,
            });
            assert_eq!(app.resources.window, Window::Month);
            assert!(draw(&mut app, 140, 48).contains("Last 30d:"));
        });
    }
}
