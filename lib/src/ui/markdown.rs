//! A small Markdown renderer for task descriptions: headings, lists, task
//! boxes, quotes, rules, fenced code, and inline bold, italic, code and
//! links. Each source line stays a line, as typed; long ones wrap at word
//! boundaries under their own indent.

use crate::ui::palette::{accent_fg, DIM_TEXT};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

const TEXT: Color = Color::Rgb(210, 210, 220);
const CODE: Color = Color::Rgb(190, 205, 160);

/// `text` as display lines `width` columns wide.
pub(crate) fn render(text: &str, width: usize) -> Vec<Line<'static>> {
    let width = width.max(8);
    let mut out = Vec::new();
    let mut fence: Option<String> = None;
    for raw in text.lines() {
        let trimmed = raw.trim_start();
        if let Some(marker) = fence.as_deref() {
            if trimmed.starts_with(marker) {
                fence = None;
            } else {
                // Code keeps its layout: clipped, never wrapped.
                out.push(Line::from(Span::styled(
                    format!("  {}", raw.replace('\t', "    ")),
                    Style::default().fg(CODE),
                )));
            }
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = Some(trimmed[..3].to_string());
            continue;
        }
        out.extend(block_line(raw, width));
    }
    out
}

/// One source line outside a code fence.
fn block_line(raw: &str, width: usize) -> Vec<Line<'static>> {
    let indent = raw.len() - raw.trim_start().len();
    let line = raw.trim();
    if line.is_empty() {
        return vec![Line::raw("")];
    }
    if is_rule(line) {
        return vec![Line::from(Span::styled(
            "─".repeat(width),
            Style::default().fg(DIM_TEXT),
        ))];
    }
    if let Some((level, title)) = heading(line) {
        let style = match level {
            1 => Style::default()
                .fg(accent_fg())
                .add_modifier(Modifier::BOLD),
            2 => Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
            _ => Style::default()
                .fg(Color::Gray)
                .add_modifier(Modifier::BOLD),
        };
        return wrap(&inline(title, style), "", "", width);
    }
    let pad = " ".repeat(indent.min(12));
    if let Some(rest) = line
        .strip_prefix("> ")
        .or_else(|| (line == ">").then_some(""))
    {
        let style = Style::default().fg(DIM_TEXT);
        let lead = format!("{}▎ ", pad);
        return wrap(&inline(rest, style), &lead, &lead, width)
            .into_iter()
            .map(|l| restyle_lead(l, style))
            .collect();
    }
    let body = Style::default().fg(TEXT);
    if let Some((marker, rest)) = list_item(line) {
        let first = format!("{}{}", pad, marker);
        let hang = " ".repeat(first.width());
        let mut lines = wrap(&inline(rest, body), &first, &hang, width);
        if let Some(l) = lines.first_mut() {
            *l = restyle_lead(std::mem::take(l), Style::default().fg(accent_fg()));
        }
        return lines;
    }
    wrap(&inline(line, body), &pad, &pad, width)
}

fn is_rule(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3
        && ["-", "*", "_"]
            .iter()
            .any(|m| compact.chars().all(|c| c.to_string() == *m))
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &line[level..];
    (rest.is_empty() || rest.starts_with(' ')).then(|| (level, rest.trim()))
}

/// A list item's marker as drawn (`• `, `3. `, `[x] `) and its text.
fn list_item(line: &str) -> Option<(String, &str)> {
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(bullet) {
            for (box_, mark) in [("[ ] ", "[ ] "), ("[x] ", "[x] "), ("[X] ", "[x] ")] {
                if let Some(task) = rest.strip_prefix(box_) {
                    return Some((mark.to_string(), task));
                }
            }
            return Some(("• ".to_string(), rest));
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && digits < 4 {
        let rest = &line[digits..];
        for sep in [". ", ") "] {
            if let Some(text) = rest.strip_prefix(sep) {
                return Some((format!("{}{}", &line[..digits], sep), text));
            }
        }
    }
    None
}

/// The first span of `line` (its lead) in `style`.
fn restyle_lead(mut line: Line<'static>, style: Style) -> Line<'static> {
    if let Some(first) = line.spans.first_mut() {
        first.style = style;
    }
    line
}

/// Inline Markdown in `text` as styled runs over `base`.
fn inline(text: &str, base: Style) -> Vec<(String, Style)> {
    let mut runs: Vec<(String, Style)> = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    let flush = |plain: &mut String, runs: &mut Vec<(String, Style)>| {
        if !plain.is_empty() {
            runs.push((std::mem::take(plain), base));
        }
    };
    while let Some(c) = rest.chars().next() {
        let styled = match c {
            '`' => span_between(rest, "`")
                .map(|(inner, n)| (inner.to_string(), Style::default().fg(CODE), n)),
            // `snake_case` and `2*3` are not emphasis.
            '*' | '_' if plain.chars().last().is_some_and(char::is_alphanumeric) => None,
            '*' | '_' if rest.starts_with("**") || rest.starts_with("__") => {
                span_between(rest, &rest[..2])
                    .map(|(inner, n)| (inner.to_string(), base.add_modifier(Modifier::BOLD), n))
            }
            '*' | '_' => span_between(rest, &rest[..1])
                .filter(|(inner, _)| !inner.starts_with(' '))
                .map(|(inner, n)| (inner.to_string(), base.add_modifier(Modifier::ITALIC), n)),
            '[' => link(rest).map(|(label, n)| {
                (
                    label.to_string(),
                    Style::default()
                        .fg(accent_fg())
                        .add_modifier(Modifier::UNDERLINED),
                    n,
                )
            }),
            _ => None,
        };
        match styled {
            Some((s, style, n)) => {
                flush(&mut plain, &mut runs);
                runs.push((s, style));
                rest = &rest[n..];
            }
            None => {
                plain.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    flush(&mut plain, &mut runs);
    runs
}

/// `text` opens with `marker`, closes with it later: the inside and the
/// bytes the whole run takes.
fn span_between<'a>(text: &'a str, marker: &str) -> Option<(&'a str, usize)> {
    let after = &text[marker.len()..];
    let end = after.find(marker)?;
    (end > 0).then(|| (&after[..end], marker.len() * 2 + end))
}

/// `[label](url)`: the label and the bytes the whole link takes.
fn link(text: &str) -> Option<(&str, usize)> {
    let close = text.find("](")?;
    let end = text[close..].find(')')? + close;
    Some((&text[1..close], end + 1))
}

/// Greedy word wrap of styled runs: `first` leads the first row, `hang`
/// the rest. A word wider than a row is cut.
fn wrap(runs: &[(String, Style)], first: &str, hang: &str, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut spans: Vec<Span<'static>> = vec![Span::raw(first.to_string())];
    let mut used = first.width();
    let room = |lead: &str| width.saturating_sub(lead.width()).max(1);
    let mut lead = first;
    for (text, style) in runs {
        for (i, word) in text.split(' ').enumerate() {
            let space = i > 0;
            let w = word.width() + usize::from(space);
            if used + w > width && used > lead.width() {
                lines.push(Line::from(std::mem::take(&mut spans)));
                lead = hang;
                spans.push(Span::raw(hang.to_string()));
                used = hang.width();
                if word.is_empty() {
                    continue;
                }
                let cut = crate::models::first_line_truncated(word, room(lead));
                used += cut.width();
                spans.push(Span::styled(cut, *style));
                continue;
            }
            let piece = if space {
                format!(" {}", word)
            } else {
                word.to_string()
            };
            used += w;
            spans.push(Span::styled(piece, *style));
        }
    }
    lines.push(Line::from(spans));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|l| l.to_string()).collect()
    }

    #[test]
    fn blocks_render_with_their_markers() {
        let out = render(
            "# Plan\n\n- one\n- [ ] two\n- [x] three\n2. four\n> quoted\n---\n```\nlet x = 1;\n```",
            20,
        );
        assert_eq!(
            text(&out),
            [
                "Plan",
                "",
                "• one",
                "[ ] two",
                "[x] three",
                "2. four",
                "▎ quoted",
                "────────────────────",
                "  let x = 1;",
            ]
        );
    }

    #[test]
    fn inline_marks_drop_and_style_their_text() {
        let out = render("a **bold** `code` *it* [site](https://x.y)", 80);
        assert_eq!(text(&out), ["a bold code it site"]);
        let spans = &out[0].spans;
        let bold = spans.iter().find(|s| s.content == "bold").unwrap();
        assert!(bold.style.add_modifier.contains(Modifier::BOLD));
        let code = spans.iter().find(|s| s.content == "code").unwrap();
        assert_eq!(code.style.fg, Some(CODE));
    }

    #[test]
    fn list_items_wrap_under_their_text() {
        let out = render("- alpha beta gamma delta", 14);
        assert_eq!(text(&out), ["• alpha beta", "  gamma delta"]);
    }

    #[test]
    fn a_lone_marker_is_text() {
        assert_eq!(text(&render("2 * 3 = 6", 40)), ["2 * 3 = 6"]);
        assert_eq!(text(&render("#hashtag", 40)), ["#hashtag"]);
        assert_eq!(text(&render("snake_case_name", 40)), ["snake_case_name"]);
    }
}
