//! The selected resource, opened up: when it was busy, who held it, and
//! what to change in the skills that claim it.

use super::{chart, icon, pct, share_color, state_color, DIM, FAINT};
use crate::resource_stats::{duration, Insight, ResourceReport, Window};
use crate::ui::palette::{accent_fg, separator_fg, theme};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

const CHART_H: usize = 5;
const GUTTER: usize = 6;
const BAR_W: usize = 16;

pub(super) fn render(
    frame: &mut Frame,
    area: Rect,
    r: &ResourceReport,
    window: Window,
    skills_named: bool,
) {
    let header = header(r, area.width);
    frame.render_widget(Paragraph::new(header), Rect { height: 2, ..area });
    let body = Rect {
        y: area.y + 2,
        height: area.height.saturating_sub(2),
        ..area
    };
    // Side by side when both halves keep a readable width; stacked else.
    let (left, right) = if body.width >= 110 {
        let lw = body.width * 3 / 5;
        (
            Rect { width: lw, ..body },
            Rect {
                x: body.x + lw + 2,
                width: body.width - lw - 2,
                ..body
            },
        )
    } else {
        let lh = (body.height * 3 / 5).max(1);
        (
            Rect { height: lh, ..body },
            Rect {
                y: body.y + lh,
                height: body.height - lh,
                ..body
            },
        )
    };
    let mut lines = big_chart(r, window, left.width as usize);
    lines.push(Line::default());
    lines.extend(holders(r, left.width as usize));
    frame.render_widget(Paragraph::new(lines), left);
    frame.render_widget(
        Paragraph::new(advice(r, skills_named, right.width as usize)),
        right,
    );
}

fn section(title: &str, width: usize) -> Line<'static> {
    let rule = width.saturating_sub(title.chars().count() + 4);
    Line::from(vec![
        Span::styled(
            format!("  {title} "),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("─".repeat(rule), Style::default().fg(separator_fg())),
    ])
}

fn header(r: &ResourceReport, width: u16) -> Vec<Line<'static>> {
    let mut spans = vec![
        Span::styled("▌", Style::default().fg(accent_fg())),
        Span::styled(
            format!("{} {}", icon(&r.resource), r.resource.name),
            Style::default()
                .fg(state_color(r))
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if let Some(d) = &r.resource.description {
        spans.push(Span::styled(
            format!("  {d}"),
            Style::default().fg(Color::White),
        ));
    }
    let place = match &r.resource.ssh {
        Some(ssh) => format!("on {} · ssh {}", r.resource.host, ssh),
        None => format!("on {} · this machine", r.resource.host),
    };
    let used: usize = spans.iter().map(|s| s.content.chars().count()).sum();
    let gap = (width as usize).saturating_sub(used + place.chars().count() + 2);
    spans.push(Span::raw(" ".repeat(gap.max(2))));
    spans.push(Span::styled(place, Style::default().fg(DIM)));
    vec![Line::from(spans), Line::default()]
}

/// The busy chart with a percent gutter and a time axis under it.
fn big_chart(r: &ResourceReport, window: Window, width: usize) -> Vec<Line<'static>> {
    let mut out = vec![section(&format!("Busy over {}", window.label()), width)];
    let plot_w = width.saturating_sub(GUTTER + 2);
    for (i, line) in chart(&r.buckets, plot_w, CHART_H).into_iter().enumerate() {
        let label = match i {
            0 => "100% ",
            _ if i == CHART_H - 1 => "  0% ",
            _ if i == CHART_H / 2 => " 50% ",
            _ => "     ",
        };
        let mut spans = vec![
            Span::raw("  "),
            Span::styled(format!("{label:>GUTTER$}"), Style::default().fg(FAINT)),
        ];
        spans.extend(line.spans);
        out.push(Line::from(spans));
    }
    let (start, mid) = match window {
        Window::Day => ("-24h", "-12h"),
        Window::Week => ("-7d", "-3½d"),
        Window::Month => ("-30d", "-15d"),
    };
    let half = plot_w / 2;
    let axis = format!(
        "{start:<half$}{mid:<rest$}now",
        rest = plot_w.saturating_sub(half + 3)
    );
    out.push(Line::from(vec![
        Span::raw(" ".repeat(GUTTER + 2)),
        Span::styled(axis, Style::default().fg(FAINT)),
    ]));
    out
}

/// Each holder's share of the held time, longest first: the rows a skill
/// author reads to find the step that sits on the resource.
fn holders(r: &ResourceReport, width: usize) -> Vec<Line<'static>> {
    let mut out = vec![section("Who holds it", width)];
    if r.shares.is_empty() {
        out.push(Line::from(Span::styled(
            "    nobody in this window",
            Style::default().fg(DIM),
        )));
        return out;
    }
    let top = r.shares[0].held.max(1.0);
    let label_w = r
        .shares
        .iter()
        .map(|s| s.label.chars().count())
        .max()
        .unwrap_or(0)
        .min(24);
    for s in r.shares.iter().take(6) {
        let filled = ((s.held / top * BAR_W as f64).round() as usize).clamp(1, BAR_W);
        let label: String = s.label.chars().take(label_w).collect();
        let mut spans = vec![
            Span::raw("    "),
            Span::styled(
                format!("{label:<label_w$}  "),
                Style::default().fg(Color::White),
            ),
            Span::styled("█".repeat(filled), Style::default().fg(accent_fg())),
            Span::styled("░".repeat(BAR_W - filled), Style::default().fg(FAINT)),
            Span::styled(
                format!("  {:>7}", duration(s.held)),
                Style::default().fg(Color::White),
            ),
            Span::styled(
                format!("  {} hold{}", s.holds, if s.holds == 1 { "" } else { "s" }),
                Style::default().fg(DIM),
            ),
        ];
        if s.timed > 0.0 {
            let idle = s.idle / s.timed;
            spans.push(Span::styled("  󰒲 ", Style::default().fg(DIM)));
            spans.push(Span::styled(
                pct(idle),
                Style::default().fg(share_color(idle)),
            ));
        }
        if s.exits > 0 {
            spans.push(Span::styled(
                format!("  󰗼 {}", s.exits),
                Style::default().fg(theme().failed),
            ));
        }
        out.push(Line::from(spans));
    }
    if r.shares.len() > 6 {
        out.push(Line::from(Span::styled(
            format!("    +{} more", r.shares.len() - 6),
            Style::default().fg(DIM),
        )));
    }
    out.push(Line::default());
    out.push(Line::from(Span::styled(
        "    󰌾 holds  ⌀ median hold  󰔟 p95 wait  󰒲 idle while held  󰗼 never released",
        Style::default().fg(FAINT),
    )));
    out
}

/// Greedy word wrap to `width` columns; a word longer than that gets its
/// own row and overflows rather than being split.
fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let mut rows: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match rows.last_mut() {
            Some(row) if row.chars().count() + 1 + word.chars().count() <= width => {
                row.push(' ');
                row.push_str(word);
            }
            _ => rows.push(word.to_string()),
        }
    }
    rows
}

/// The insights as sentences, each led by its mark.
fn advice(r: &ResourceReport, skills_named: bool, width: usize) -> Vec<Line<'static>> {
    let mut out = vec![section("What to change", width), Line::default()];
    // Wrapped here, not by the Paragraph, so continuation lines hang under
    // the text instead of returning to the mark's column.
    let mut push = |mark: &str, color: Color, text: String| {
        let text_style = Style::default().fg(Color::White);
        for (i, row) in wrap_words(&text, width.saturating_sub(4).max(10))
            .into_iter()
            .enumerate()
        {
            let lead = if i == 0 {
                Span::styled(format!("  {mark} "), Style::default().fg(color))
            } else {
                Span::raw("    ")
            };
            out.push(Line::from(vec![lead, Span::styled(row, text_style)]));
        }
        out.push(Line::default());
    };
    for insight in &r.insights {
        match insight {
            Insight::Idle { holder, share } => push(
                "󰒲",
                theme().usage_mid,
                format!(
                    "{holder} sat idle on it for {} of its hold. Claim right before the step that needs it, and release right after.",
                    pct(*share)
                ),
            ),
            Insight::NoRelease { holder, exits, holds } => push(
                "󰗼",
                theme().failed,
                format!(
                    "{holder} never released it in {exits} of {holds} holds; it came free only when the session ended. Add `hal resource release` after its last use."
                ),
            ),
            Insight::Contended { p95, holder, median_hold } => push(
                "󰔟",
                theme().waiting,
                format!(
                    "Claims waited up to {} (p95). {holder} holds it longest, {} per hold at the median: shorten that step, or add a second {}.",
                    duration(*p95),
                    duration(*median_hold),
                    r.resource.name
                ),
            ),
            Insight::Saturated { share } => push(
                "󰀦",
                theme().usage_high,
                format!("Busy {} of the window: this is the bottleneck.", pct(*share)),
            ),
            Insight::Unused => push(
                "󰒲",
                DIM,
                "Nobody claimed it in this window.".to_string(),
            ),
        }
    }
    if r.insights.is_empty() {
        push(
            "󰄬",
            theme().working,
            "Nothing to fix: holds are short, released, and nobody waits long.".to_string(),
        );
    }
    if !skills_named {
        push(
            "󰌵",
            accent_fg(),
            "Holds are credited to the task's kind and role. Pass `--skill NAME` to `hal resource claim` to credit the skill instead.".to_string(),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn wrap_words_fills_rows_greedily() {
        assert_eq!(
            super::wrap_words("claim right before the step", 12),
            ["claim right", "before the", "step"]
        );
    }
}
