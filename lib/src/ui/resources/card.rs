//! One resource card. The border says the state (free, held, queued on);
//! the chip says how busy the window was; the body draws when, and the
//! bottom border says who has it now and where it lives.

use super::{chart, icon, pct, share_color, since, state_color, DIM};
use crate::resource_stats::{duration, ResourceReport, State};
use crate::ui::palette::{accent_fg, border_type};
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Frame;

pub(super) fn render(frame: &mut Frame, area: Rect, r: &ResourceReport, selected: bool) {
    let color = state_color(r);
    let border = if selected {
        Style::default()
            .fg(accent_fg())
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(color)
    };
    let title = Line::from(vec![
        Span::styled(
            format!(" {} ", icon(&r.resource)),
            Style::default().fg(color),
        ),
        Span::styled(
            format!("{} ", r.resource.name),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    let busy = Line::from(Span::styled(
        format!(" {} busy ", pct(r.busy)),
        Style::default()
            .fg(Color::Black)
            .bg(share_color(r.busy))
            .add_modifier(Modifier::BOLD),
    ))
    .alignment(Alignment::Right);
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type())
        .border_style(border)
        .title(title)
        .title(busy);
    let host = match &r.resource.ssh {
        Some(ssh) => format!(" 󰒍 {} ", ssh),
        None => format!(" 󰍹 {} ", r.resource.host),
    };
    if let State::Held {
        by,
        since: start,
        queue,
        ..
    } = &r.state
    {
        let age = since(*start);
        let waiting = (!queue.is_empty()).then(|| format!(" 󰔟 {} ", queue.len()));
        // The holder's name gives way first: the age and the queue are what
        // say the resource is stuck.
        let room = (area.width as usize)
            .saturating_sub(2 + host.chars().count() + 1)
            .saturating_sub(age.chars().count() + 3)
            .saturating_sub(waiting.as_ref().map_or(0, |w| w.chars().count()));
        let label = clip(&by.label(), room);
        let mut spans = vec![Span::styled(
            format!(" {age} {label} "),
            Style::default().fg(color),
        )];
        if let Some(waiting) = waiting {
            spans.push(Span::styled(
                waiting,
                Style::default().fg(Color::Black).bg(color),
            ));
        }
        block = block.title_bottom(Line::from(spans).alignment(Alignment::Left));
    }
    block = block.title_bottom(
        Line::from(Span::styled(host, Style::default().fg(DIM))).alignment(Alignment::Right),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let chart_h = inner.height.saturating_sub(1).max(1) as usize;
    let mut lines = chart(&r.buckets, inner.width as usize, chart_h);
    if inner.height > 1 {
        lines.push(stats_line(r));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

/// `text` cut to `width` columns, with `…` when cut.
fn clip(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let kept: String = text.chars().take(width.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// Holds, median hold, worst wait and idle share: the four numbers a skill
/// rewrite moves.
fn stats_line(r: &ResourceReport) -> Line<'static> {
    let value = |text: String, color: Color| Span::styled(text, Style::default().fg(color));
    let label = |text: &'static str| Span::styled(text, Style::default().fg(DIM));
    let mut spans = vec![label("󰌾 "), value(r.holds.to_string(), Color::White)];
    if let Some(m) = r.median_hold {
        spans.extend([label("  ⌀ "), value(duration(m), Color::White)]);
    }
    if let Some(w) = r.p95_wait {
        let color = if w >= 300.0 {
            super::theme().waiting
        } else {
            Color::White
        };
        spans.extend([label("  󰔟 "), value(duration(w), color)]);
    }
    if let Some(idle) = r.idle_share {
        spans.extend([label("  󰒲 "), value(pct(idle), share_color(idle))]);
    }
    if r.exits > 0 {
        spans.extend([
            label("  󰗼 "),
            value(r.exits.to_string(), super::theme().failed),
        ]);
    }
    Line::from(spans)
}
