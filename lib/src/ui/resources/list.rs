//! The Resources sidebar: the resources under their groups, and under them
//! the quota of each account the broker starts workers on.

use super::{dot, icon, share_color};
use crate::app::App;
use crate::resource_stats::{duration, Account, Report, ResourceReport, State};
use crate::ui::common::Dot;
use crate::ui::palette::{theme, DIM_TEXT, LABEL_GRAY, MUTED_TEXT};
use crate::ui::split::{heading_line, keep_row_in_view, name_room, render_row, SidebarRow, Split};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

/// The heading for resources with no group, once others have one.
const UNGROUPED: &str = "Other";

enum Row<'a> {
    Gap,
    /// A group's heading, with its members.
    Group(&'a [ResourceReport]),
    /// A resource, by its index in the report.
    Resource(usize, &'a ResourceReport),
}

/// Every row, top to bottom. Without a single named group there are no
/// headings.
fn rows(report: &Report) -> Vec<Row<'_>> {
    let resources = &report.resources;
    let grouped = resources.iter().any(|r| r.resource.group.is_some());
    let mut rows = Vec::new();
    let mut next = 0;
    for members in resources.chunk_by(|a, b| a.resource.group == b.resource.group) {
        if !rows.is_empty() {
            rows.push(Row::Gap);
        }
        if grouped {
            rows.push(Row::Group(members));
        }
        for r in members {
            rows.push(Row::Resource(next, r));
            next += 1;
        }
    }
    rows
}

pub(super) fn render(frame: &mut Frame, split: Split, app: &mut App, report: &Report) {
    let area = split.sidebar;
    app.render.split.sidebar = area;
    let rows = rows(report);

    // The accounts stand at the bottom while the list leaves them the room.
    let accounts = account_lines(&app.resources.snapshot.accounts, area.width);
    let accounts_h = match accounts.len() as u16 {
        n if n > 0 && rows.len() as u16 + n < area.height => n,
        _ => 0,
    };
    let list_h = area.height - accounts_h;

    let selected = rows
        .iter()
        .position(|r| matches!(r, Row::Resource(i, _) if *i == app.resources.selected))
        .unwrap_or(0);
    let scroll = &mut app.render.resources_scroll;
    // A group's first resource brings the heading into view with it.
    keep_row_in_view(scroll, selected.saturating_sub(1), list_h);
    keep_row_in_view(scroll, selected, list_h);

    let shown = rows.iter().skip(*scroll as usize).take(list_h as usize);
    let mut targets = Vec::new();
    for (y, row) in shown.enumerate() {
        let line = Rect::new(area.x, area.y + y as u16, area.width, 1);
        targets.push(match row {
            Row::Gap => None,
            Row::Group(members) => {
                frame.render_widget(Paragraph::new(group_line(members, area.width)), line);
                None
            }
            Row::Resource(i, r) => {
                let cursor = (*i == app.resources.selected).then(|| split.cursor_bg());
                render_resource(frame, line, r, cursor);
                Some((0, *i))
            }
        });
    }
    app.render.split.rows = targets;

    frame.render_widget(
        Paragraph::new(accounts),
        Rect::new(area.x, area.y + list_h, area.width, accounts_h),
    );
}

/// ` 󰊢 Checkouts ───── 2 of 3 free`.
fn group_line(members: &[ResourceReport], width: u16) -> Line<'static> {
    let first = &members[0].resource;
    let free = members
        .iter()
        .filter(|r| matches!(r.state, State::Free))
        .count();
    let note = Span::styled(
        format!(" {free} of {} free ", members.len()),
        Style::default().fg(MUTED_TEXT),
    );
    let name = first.group.as_deref().unwrap_or(UNGROUPED);
    let mut line = heading_line(icon(first), name, width.saturating_sub(note.width() as u16));
    line.push_span(note);
    line
}

/// The dot and the name, as every sidebar has them; at the right edge, how
/// many things there are to fix and how long it has been held.
fn render_resource(frame: &mut Frame, area: Rect, r: &ResourceReport, cursor: Option<Color>) {
    let mut note = Vec::new();
    if r.fixes() > 0 {
        note.push(Span::styled(
            format!("  {} to fix", r.fixes()),
            Style::default().fg(theme().usage_mid),
        ));
    }
    if let State::Held { since, .. } = &r.state {
        note.push(Span::styled(
            format!("  {}", duration(crate::app::resources_now() - since)),
            Style::default().fg(DIM_TEXT),
        ));
    }
    note.push(Span::raw(" "));
    let note = Line::from(note);
    let note_w = (note.width() as u16).min(area.width);

    let mark = dot(r).span();
    let room = name_room(area, &mark).saturating_sub(note_w as usize);
    // A free resource is quieter: nobody is in it.
    let name = match r.state {
        State::Free => LABEL_GRAY,
        State::Held { .. } => Color::White,
    };
    let row = SidebarRow {
        name: crate::models::first_line_truncated(&r.resource.name, room),
        name_style: Style::default().fg(name),
        mark,
    };
    render_row(frame, area, row, cursor);
    frame.render_widget(
        note,
        Rect::new(area.x + area.width - note_w, area.y, note_w, 1),
    );
}

/// ` ● cc-1  5h 42%  7d 77%` for each account, under a heading.
fn account_lines(accounts: &[Account], width: u16) -> Vec<Line<'static>> {
    if accounts.is_empty() {
        return Vec::new();
    }
    let name_w = accounts
        .iter()
        .map(|a| a.name.chars().count())
        .max()
        .unwrap_or(0);
    let mut lines = vec![heading_line("󰀄", "Accounts", width)];
    for a in accounts {
        let dot = match a.health.as_str() {
            "ready" => Dot::Working,
            "throttled" | "unknown" => Dot::Waiting,
            "disabled" => Dot::Resting,
            _ => Dot::Failed,
        };
        let name = match dot {
            Dot::Resting => LABEL_GRAY,
            _ => Color::White,
        };
        let mut spans = vec![
            Span::raw(" "),
            dot.span(),
            Span::styled(format!(" {:<name_w$}", a.name), Style::default().fg(name)),
        ];
        if a.health != "ready" {
            spans.push(Span::styled(
                format!("  {}", a.health.replace('_', " ")),
                Style::default().fg(match dot {
                    Dot::Resting => MUTED_TEXT,
                    other => other.steady(),
                }),
            ));
        }
        for (window, used) in &a.windows {
            spans.push(Span::styled(
                format!("  {} ", window_label(window)),
                Style::default().fg(MUTED_TEXT),
            ));
            spans.push(Span::styled(
                format!("{used:.0}%"),
                Style::default().fg(share_color(used / 100.0)),
            ));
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
