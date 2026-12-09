//! Resources tab: what the broker lends out, who has it, and how well it
//! is used.
//!
//! - an overview band: counts, the busiest resource, and the window chips
//! - `card`: one card per resource, its border coloured by state
//! - `detail`: the selected resource's chart, holders and advice
//! - an accounts band: each subscription account's quota

use crate::app::App;
use crate::resource_stats::{duration, Report, ResourceReport, State, Window};
use crate::ui::palette::{accent_fg, separator_fg, theme};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

mod card;
mod detail;

const DIM: Color = Color::Rgb(110, 110, 130);
const FAINT: Color = Color::Rgb(60, 60, 75);
const CARD_H: u16 = 6;
const CARD_MIN_W: u16 = 34;
const DETAIL_MAX_H: u16 = 22;

pub(crate) fn render_resources_body(frame: &mut Frame, area: Rect, app: &mut App) {
    app.render.resource_cards.clear();
    if area.height < 3 || area.width < 20 {
        return;
    }
    app.resources.reload_if_stale();
    let report = app.resources.report();
    let snapshot = &app.resources.snapshot;

    if report.resources.is_empty() {
        let path = crate::resources::config_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "~/.hal/resources.toml".into());
        let lines = vec![
            Line::default(),
            Line::from(Span::styled(
                format!("  No resources in {path}."),
                Style::default().fg(Color::White),
            )),
            Line::from(Span::styled(
                "  Add a [resources.<name>] table with a host and a description; see docs/resource-management.md.",
                Style::default().fg(DIM),
            )),
        ];
        frame.render_widget(Paragraph::new(lines), area);
        return;
    }

    let mut y = area.y;
    let bottom = area.y + area.height;
    let overview = overview_lines(&report, snapshot.has_ledger, area.width);
    let overview_h = (overview.len() as u16).min(area.height);
    frame.render_widget(
        Paragraph::new(overview),
        Rect::new(area.x, y, area.width, overview_h),
    );
    y += overview_h;

    // The accounts band sits at the bottom when the screen has room for it
    // after the cards; the selected resource's detail takes what is left.
    let accounts = account_lines(&snapshot.accounts, area.width);
    let cols = (area.width / CARD_MIN_W).clamp(1, 4) as usize;
    app.resources.cols = cols;
    let rows = report.resources.len().div_ceil(cols);
    let room = bottom.saturating_sub(y);
    // The cards get at most half the room, so the detail always shows.
    let grid_rows = (rows as u16).min((room / 2 / CARD_H).max(1)) as usize;
    let grid_h = (grid_rows as u16 * CARD_H).min(room);
    let selected = app.resources.selected.min(report.resources.len() - 1);
    // Scroll the grid a row at a time to keep the selected card on screen.
    let first_row = (selected / cols).saturating_sub(grid_rows.saturating_sub(1));
    let card_w = area.width / cols as u16;
    for (i, resource) in report.resources.iter().enumerate() {
        let row = i / cols;
        if row < first_row || row >= first_row + grid_rows {
            continue;
        }
        let col = (i % cols) as u16;
        let w = if col as usize == cols - 1 {
            area.width - card_w * col
        } else {
            card_w
        };
        let rect = Rect::new(
            area.x + card_w * col,
            y + (row - first_row) as u16 * CARD_H,
            w,
            CARD_H.min(bottom.saturating_sub(y + (row - first_row) as u16 * CARD_H)),
        );
        card::render(frame, rect, resource, i == selected);
        app.render.resource_cards.push(rect, i);
    }
    y += grid_h;

    let room = bottom.saturating_sub(y);
    let accounts_h = accounts.len() as u16;
    let show_accounts = accounts_h > 0 && room >= accounts_h + 8;
    // The detail never needs more than this; the accounts follow it rather
    // than sinking to the bottom of a tall screen.
    let detail_h = if show_accounts {
        (room - accounts_h - 1).min(DETAIL_MAX_H)
    } else {
        room
    };
    if detail_h >= 4 {
        detail::render(
            frame,
            Rect::new(area.x, y, area.width, detail_h),
            &report.resources[selected],
            report.window,
            report.skills_named,
        );
    }
    if show_accounts {
        frame.render_widget(
            Paragraph::new(accounts),
            Rect::new(area.x, y + detail_h + 1, area.width, accounts_h),
        );
    }
}

/// The resource's mark: a phone, a checkout, or a machine.
pub(super) fn icon(r: &crate::resource_stats::Resource) -> &'static str {
    let text = format!(
        "{} {}",
        r.name,
        r.description.as_deref().unwrap_or_default()
    )
    .to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    if has(&["phone", "android", "ios", "device", "tablet"]) {
        "󰄜"
    } else if has(&["checkout", "repo", "git", "worktree", "editor"]) {
        "󰊢"
    } else if has(&["gpu", "cuda"]) {
        "󰢮"
    } else {
        "󰒋"
    }
}

/// The colour a resource's state wears: its border and its dot.
pub(super) fn state_color(r: &ResourceReport) -> Color {
    match &r.state {
        State::Free => theme().resting,
        State::Held { queue, .. } if !queue.is_empty() => theme().waiting,
        State::Held { .. } => theme().working,
    }
}

/// Usage colour of a 0..=1 share: the title bar's quota colours.
pub(super) fn share_color(share: f64) -> Color {
    if share >= 0.8 {
        theme().usage_high
    } else if share >= 0.5 {
        theme().usage_mid
    } else {
        theme().usage_low
    }
}

/// `share` as a whole percent.
pub(super) fn pct(share: f64) -> String {
    // An empty sum is `-0.0`; adding zero keeps the sign off the screen.
    format!("{:.0}%", (share * 100.0).round() + 0.0)
}

/// Eight heights of a bar, lowest first.
const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// `buckets` drawn `height` rows tall across `width` columns, top row
/// first. An empty slice keeps a faint floor so the axis reads as time.
pub(super) fn chart(buckets: &[f64], width: usize, height: usize) -> Vec<Line<'static>> {
    if buckets.is_empty() || width == 0 || height == 0 {
        return Vec::new();
    }
    let levels = (height * 8) as f64;
    let column = |x: usize| buckets[(x * buckets.len() / width).min(buckets.len() - 1)];
    (0..height)
        .map(|row| {
            let floor = (height - 1 - row) * 8;
            let spans: Vec<Span<'static>> = (0..width)
                .map(|x| {
                    let v = column(x);
                    let level = (v * levels).round() as usize;
                    let (glyph, color) = if level > floor + 7 {
                        ('█', share_color(v))
                    } else if level > floor {
                        (BLOCKS[level - floor - 1], share_color(v))
                    } else if row == height - 1 {
                        ('▁', FAINT)
                    } else {
                        (' ', FAINT)
                    };
                    Span::styled(glyph.to_string(), Style::default().fg(color))
                })
                .collect();
            Line::from(spans)
        })
        .collect()
}

fn chip(text: String, on: bool) -> Span<'static> {
    if on {
        Span::styled(
            text,
            Style::default()
                .fg(Color::Black)
                .bg(accent_fg())
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(text, Style::default().fg(DIM))
    }
}

fn overview_lines(report: &Report, has_ledger: bool, width: u16) -> Vec<Line<'static>> {
    let held = report
        .resources
        .iter()
        .filter(|r| matches!(r.state, State::Held { .. }))
        .count();
    let queued: usize = report
        .resources
        .iter()
        .map(|r| match &r.state {
            State::Held { queue, .. } => queue.len(),
            State::Free => 0,
        })
        .sum();
    let busiest = report
        .resources
        .iter()
        .max_by(|a, b| a.busy.total_cmp(&b.busy));
    let mut spans = vec![
        Span::raw("  "),
        Span::styled(
            format!("󰒋 {} resources", report.resources.len()),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("   "),
        Span::styled("● ", Style::default().fg(theme().working)),
        Span::styled(format!("{held} held"), Style::default().fg(Color::White)),
        Span::raw("   "),
        Span::styled(
            "󰔟 ",
            Style::default().fg(if queued > 0 { theme().waiting } else { DIM }),
        ),
        Span::styled(
            format!("{queued} queued"),
            Style::default().fg(Color::White),
        ),
    ];
    let mut chips: Vec<Span<'static>> = Vec::new();
    for w in Window::ALL {
        chips.push(Span::raw(" "));
        chips.push(chip(format!(" {} ", w.label()), w == report.window));
    }
    chips.push(Span::raw("  "));
    let width_of = |spans: &[Span]| {
        spans
            .iter()
            .map(|s| s.content.chars().count())
            .sum::<usize>()
    };
    let right = width_of(&chips);
    if let Some(b) = busiest.filter(|b| b.busy > 0.0) {
        let busiest = [
            Span::raw("   "),
            Span::styled("busiest ", Style::default().fg(DIM)),
            Span::styled(b.resource.name.clone(), Style::default().fg(Color::White)),
            Span::styled(
                format!(" {}", pct(b.busy)),
                Style::default().fg(share_color(b.busy)),
            ),
        ];
        // The window chips matter more than the busiest name on a narrow screen.
        if width_of(&spans) + width_of(&busiest) + right < width as usize {
            spans.extend(busiest);
        }
    }
    let left = width_of(&spans);
    let gap = (width as usize).saturating_sub(left + right).max(1);
    spans.push(Span::raw(" ".repeat(gap)));
    spans.extend(chips);

    let mut lines = vec![Line::default(), Line::from(spans)];
    if !has_ledger {
        lines.push(Line::from(Span::styled(
            "  History starts with the next claim: the broker begins its ledger on its next save.",
            Style::default().fg(DIM),
        )));
    }
    lines.push(Line::default());
    lines
}

fn account_lines(accounts: &[crate::resource_stats::Account], width: u16) -> Vec<Line<'static>> {
    if accounts.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![Line::from(vec![
        Span::styled(
            "  󰀄 Accounts ",
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "─".repeat((width as usize).saturating_sub(14)),
            Style::default().fg(separator_fg()),
        ),
    ])];
    let name_w = accounts
        .iter()
        .map(|a| a.name.chars().count())
        .max()
        .unwrap_or(0);
    for a in accounts {
        let (dot, color) = match a.health.as_str() {
            "ready" => ("●", theme().working),
            "throttled" | "unknown" => ("◐", theme().waiting),
            "disabled" => ("○", DIM),
            _ => ("✕", theme().failed),
        };
        let mut spans = vec![
            Span::raw("    "),
            Span::styled(format!("{dot} "), Style::default().fg(color)),
            Span::styled(
                format!("{:<name_w$}", a.name),
                Style::default().fg(Color::White),
            ),
            Span::styled(format!("  {:<6}", a.provider), Style::default().fg(DIM)),
        ];
        if a.health != "ready" {
            spans.push(Span::styled(
                format!("  {}", a.health.replace('_', " ")),
                Style::default().fg(color),
            ));
        }
        for (name, used) in &a.windows {
            let share = used / 100.0;
            let filled = ((share * 12.0).round() as usize).min(12);
            spans.extend([
                Span::styled(
                    format!("  {} ", window_label(name)),
                    Style::default().fg(DIM),
                ),
                Span::styled("━".repeat(filled), Style::default().fg(share_color(share))),
                Span::styled("╌".repeat(12 - filled), Style::default().fg(FAINT)),
                Span::styled(
                    format!(" {:>3.0}%", used),
                    Style::default().fg(share_color(share)),
                ),
            ]);
        }
        lines.push(Line::from(spans));
    }
    lines
}

/// `five_hour` → `5h`; a Codex `codex:primary` stays itself.
fn window_label(name: &str) -> String {
    match name {
        "five_hour" => "5h".into(),
        "seven_day" => "7d".into(),
        other => other.rsplit(':').next().unwrap_or(other).to_string(),
    }
}

/// `held 12m`, for the open hold's age.
pub(super) fn since(start: f64) -> String {
    duration(crate::app::resources_now() - start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chart_fills_from_the_bottom() {
        let lines = chart(&[0.0, 0.5, 1.0], 3, 2);
        let text: Vec<String> = lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert_eq!(text, ["  █", "▁██"]);
    }
}

#[cfg(all(test, unix))]
mod render_tests {
    use super::*;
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
[resources.main-tps]
host = "main"
description = "TPS checkout + Unity Editor on this machine"
[resources.wh-tps]
host = "wh"
description = "TPS checkout + Unity Editor on the workhorse"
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
    fn the_tab_draws_cards_detail_and_accounts() {
        crate::test_util::with_temp_home(|| {
            write_fixture(crate::app::resources_now());
            let mut app = App::new();
            let screen = draw(&mut app, 140, 48);
            if std::env::var_os("SHOW_RESOURCES").is_some() {
                println!("{screen}");
            }
            for needle in [
                "3 resources",
                "android",
                "main-tps",
                "busy",
                "Who holds it",
                "What to change",
                "never released it",
                "cc-1",
                "login required",
            ] {
                assert!(screen.contains(needle), "missing {needle:?} in\n{screen}");
            }
            // Narrow screens stack the cards and the detail.
            let narrow = draw(&mut app, 60, 40);
            if std::env::var_os("SHOW_RESOURCES").is_some() {
                println!("{narrow}");
            }
            assert!(narrow.contains("android"));
        });
    }
}
