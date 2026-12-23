//! The selected resource's page: who has it now and who waits, what it is
//! for, and how the window its frame picks went.

use super::{dot, pct, share_color, FAINT};
use crate::app::App;
use crate::keymap::{self, ResourcesKey};
use crate::models::first_line_truncated;
use crate::resource_stats::{duration, Insight, Report, ResourceReport, State, Window};
use crate::ui::palette::{
    accent_fg, separator_fg, theme, DIM_TEXT, LABEL_GRAY, MUTED_TEXT, SIDEBAR_TEXT,
};
use crate::ui::split::{page_title, Split};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

const CHART_H: usize = 5;
const GUTTER: usize = 6;
/// The holders' bars, where the page has the room.
const BAR_W: usize = 16;
/// The holders' columns of numbers.
const COUNTS_W: usize = 9 + 7 + 7 + 12;
/// Sentences stop here on a wide page: longer lines are hard to read.
const ADVICE_W: usize = 100;
/// Below this the window chips drop their words, so the title still fits.
const SWITCH_WORDS_MIN_W: u16 = 60;

pub(super) fn render(frame: &mut Frame, split: Split, app: &mut App, report: &Report) {
    let Some(r) = report.resources.get(app.resources.selected) else {
        return;
    };
    let area = split.page;
    let window_key = keymap::key_for(app.keys.maps().resources, ResourcesKey::Window);
    let switch = window_switch(
        report.window,
        (area.width >= SWITCH_WORDS_MIN_W).then_some(&window_key),
    );
    let switch_w: usize = switch.iter().map(|(span, _)| span.width()).sum();
    // Right-aligned on the frame, inside its corner.
    let mut x = (area.x + area.width).saturating_sub(switch_w as u16 + 1);
    for (span, window) in &switch {
        let w = span.width() as u16;
        if let Some(window) = window {
            let chip = Rect::new(x, area.y, w, 1);
            app.render.resource_windows.push(chip, *window);
        }
        x += w;
    }
    let block = split
        .page_block(page_title(dot(r).span(), &r.resource.name))
        .title(Line::from_iter(switch.into_iter().map(|(span, _)| span)).right_aligned());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 4 || inner.width < 20 {
        return;
    }
    let inner = Rect::new(inner.x + 1, inner.y, inner.width - 2, inner.height);
    let width = inner.width as usize;

    let head = vec![
        now_line(r),
        place_line(r),
        Line::from(Span::styled(
            "─".repeat(width),
            Style::default().fg(separator_fg()),
        )),
    ];
    let head_h = head.len() as u16;
    frame.render_widget(
        Paragraph::new(head),
        Rect {
            height: head_h,
            ..inner
        },
    );

    let body = Rect {
        y: inner.y + head_h,
        height: inner.height - head_h,
        ..inner
    };
    let mut lines = Vec::new();
    if let Some(description) = &r.resource.description {
        for row in wrap_words(description, width.min(ADVICE_W)) {
            lines.push(Line::from(Span::styled(
                row,
                Style::default().fg(SIDEBAR_TEXT),
            )));
        }
        lines.push(Line::default());
    }
    lines.extend(numbers(r, report.window, width));
    if !app.resources.snapshot.has_ledger {
        lines.push(Line::from(Span::styled(
            "History starts with the next claim: the broker begins its ledger on its next save.",
            Style::default().fg(DIM_TEXT),
        )));
    }
    for section in [
        advice(r, report.skills_named, width),
        big_chart(r, report.window, width),
        holders(r, width),
    ] {
        lines.push(Line::default());
        lines.extend(section);
    }

    let most = (lines.len() as u16).saturating_sub(body.height);
    let scroll = &mut app.resources.page_scroll;
    *scroll = (*scroll).min(most);
    frame.render_widget(Paragraph::new(lines).scroll((*scroll, 0)), body);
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
        Span::styled(text, Style::default().fg(DIM_TEXT))
    }
}

/// The window chips, each with the window a click on it picks. With `key`,
/// they stand between what they are and the key that steps through them.
fn window_switch(on: Window, key: Option<&String>) -> Vec<(Span<'static>, Option<Window>)> {
    let dim = Style::default().fg(DIM_TEXT);
    let mut spans = Vec::new();
    if key.is_some() {
        spans.push((Span::styled(" Last ", dim), None));
    }
    for w in Window::ALL {
        spans.push((chip(format!(" {} ", w.label()), w == on), Some(w)));
    }
    // An override can leave the action with no key; the chips still click.
    if let Some(key) = key.filter(|k| !k.is_empty()) {
        spans.push((Span::styled("  press ", dim), None));
        spans.push((
            Span::styled(
                key.to_string(),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            None,
        ));
    }
    spans.push((Span::raw(" "), None));
    spans
}

/// `Title ───────`.
fn section(title: &str, width: usize) -> Line<'static> {
    let rule = width.saturating_sub(title.chars().count() + 1);
    Line::from(vec![
        Span::styled(
            format!("{title} "),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("─".repeat(rule), Style::default().fg(separator_fg())),
    ])
}

/// Who has it now, and who waits for it.
fn now_line(r: &ResourceReport) -> Line<'static> {
    let quiet = Style::default().fg(MUTED_TEXT);
    let white = Style::default().fg(Color::White);
    let bold = white.add_modifier(Modifier::BOLD);
    let State::Held {
        by, since, queue, ..
    } = &r.state
    else {
        return Line::from(Span::styled("Free", bold));
    };
    let age = duration(crate::app::resources_now() - since);
    let mut spans = vec![
        Span::styled(format!("Held {age}"), bold),
        Span::styled(" by ", quiet),
        Span::styled(by.label(), white),
    ];
    if !queue.is_empty() {
        spans.push(Span::styled(" · queued: ", quiet));
        spans.push(Span::styled(queue.join(", "), white));
    }
    Line::from(spans)
}

/// `Devices · on wh · ssh workhorse`.
fn place_line(r: &ResourceReport) -> Line<'static> {
    let host = format!("on {}", r.resource.host);
    let reach = match &r.resource.ssh {
        Some(ssh) => format!("ssh {ssh}"),
        None => "this machine".to_string(),
    };
    let parts: Vec<_> = r
        .resource
        .group
        .iter()
        .cloned()
        .chain([host, reach])
        .collect();
    Line::from(Span::styled(
        parts.join(" · "),
        Style::default().fg(MUTED_TEXT),
    ))
}

/// The window's numbers, each beside its name: the ones a skill rewrite
/// moves. A narrow page wraps them between two numbers.
fn numbers(r: &ResourceReport, window: Window, width: usize) -> Vec<Line<'static>> {
    let mut parts = vec![(pct(r.busy), "busy", share_color(r.busy))];
    if let Some(m) = r.median_hold {
        parts.push((duration(m), "typical hold", Color::White));
    }
    if let Some(w) = r.p95_wait {
        let color = if w >= 300.0 {
            theme().usage_mid
        } else {
            Color::White
        };
        parts.push((duration(w), "long wait (p95)", color));
    }
    if let Some(idle) = r.idle_share {
        parts.push((pct(idle), "idle while held", share_color(idle)));
    }
    if r.exits > 0 {
        parts.push((r.exits.to_string(), "never released", theme().failed));
    }
    let mut spans = vec![Span::styled(
        format!("Last {}: ", window.label()),
        Style::default().fg(LABEL_GRAY),
    )];
    let mut lines = Vec::new();
    for (i, (value, name, color)) in parts.into_iter().enumerate() {
        let used: usize = spans.iter().map(Span::width).sum();
        let needed = 3 + value.chars().count() + 1 + name.len();
        if i > 0 && used + needed > width {
            lines.push(Line::from(std::mem::take(&mut spans)));
        } else if i > 0 {
            spans.push(Span::styled(" · ", Style::default().fg(FAINT)));
        }
        spans.push(Span::styled(value, Style::default().fg(color)));
        spans.push(Span::styled(
            format!(" {name}"),
            Style::default().fg(DIM_TEXT),
        ));
    }
    lines.push(Line::from(spans));
    lines
}

/// Eight heights of a bar, lowest first.
const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// `buckets` drawn `height` rows tall across `width` columns, top row
/// first. An empty slice keeps a faint floor so the axis reads as time.
fn chart(buckets: &[f64], width: usize, height: usize) -> Vec<Line<'static>> {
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

/// The busy chart with a percent gutter and a time axis under it.
fn big_chart(r: &ResourceReport, window: Window, width: usize) -> Vec<Line<'static>> {
    let mut out = vec![section("When it was busy", width)];
    let plot_w = width.saturating_sub(GUTTER);
    for (i, line) in chart(&r.buckets, plot_w, CHART_H).into_iter().enumerate() {
        let label = match i {
            0 => "100% ",
            _ if i == CHART_H - 1 => "  0% ",
            _ if i == CHART_H / 2 => " 50% ",
            _ => "     ",
        };
        let mut spans = vec![Span::styled(
            format!("{label:>GUTTER$}"),
            Style::default().fg(FAINT),
        )];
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
        Span::raw(" ".repeat(GUTTER)),
        Span::styled(axis, Style::default().fg(FAINT)),
    ]));
    out
}

/// Each holder's share of the held time, longest first: the rows a skill
/// author reads to find the step that sits on the resource.
fn holders(r: &ResourceReport, width: usize) -> Vec<Line<'static>> {
    let mut out = vec![section("Who held it", width)];
    if r.shares.is_empty() {
        out.push(Line::from(Span::styled(
            "nobody in this window",
            Style::default().fg(DIM_TEXT),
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
        .min(24)
        .min(width.saturating_sub(2 + COUNTS_W));
    let bar_w = width.saturating_sub(label_w + 2 + COUNTS_W).min(BAR_W);
    let head = format!(
        "{:<w$}{:>9}{:>7}{:>7}{:>12}",
        "",
        "held",
        "holds",
        "idle",
        "unreleased",
        w = label_w + 2 + bar_w
    );
    out.push(Line::from(Span::styled(
        head,
        Style::default().fg(DIM_TEXT),
    )));
    for s in &r.shares {
        let filled = ((s.held / top * bar_w as f64).round() as usize)
            .max(1)
            .min(bar_w);
        let label = first_line_truncated(&s.label, label_w);
        let (idle, idle_color) = if s.timed > 0.0 {
            let idle = s.idle / s.timed;
            (pct(idle), share_color(idle))
        } else {
            ("–".to_string(), DIM_TEXT)
        };
        let (exits, exits_color) = match s.exits {
            0 => ("0".to_string(), DIM_TEXT),
            n => (n.to_string(), theme().failed),
        };
        let white = Style::default().fg(Color::White);
        out.push(Line::from(vec![
            Span::styled(format!("{label:<label_w$}  "), white),
            Span::styled("█".repeat(filled), Style::default().fg(accent_fg())),
            Span::styled("░".repeat(bar_w - filled), Style::default().fg(FAINT)),
            Span::styled(format!("{:>9}{:>7}", duration(s.held), s.holds), white),
            Span::styled(format!("{idle:>7}"), Style::default().fg(idle_color)),
            Span::styled(format!("{exits:>12}"), Style::default().fg(exits_color)),
        ]));
    }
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
    let mut out = vec![section("What to fix", width)];
    let text_w = width.min(ADVICE_W).saturating_sub(2).max(10);
    // Wrapped here, not by the Paragraph, so continuation lines hang under
    // the text instead of returning to the mark's column.
    let mut push = |mark: &str, color: Color, text: String| {
        let text_style = Style::default().fg(Color::White);
        for (i, row) in wrap_words(&text, text_w).into_iter().enumerate() {
            let lead = if i == 0 {
                Span::styled(format!("{mark} "), Style::default().fg(color))
            } else {
                Span::raw("  ")
            };
            out.push(Line::from(vec![lead, Span::styled(row, text_style)]));
        }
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
                theme().usage_mid,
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
                DIM_TEXT,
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
    use super::*;

    #[test]
    fn wrap_words_fills_rows_greedily() {
        assert_eq!(
            wrap_words("claim right before the step", 12),
            ["claim right", "before the", "step"]
        );
    }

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
