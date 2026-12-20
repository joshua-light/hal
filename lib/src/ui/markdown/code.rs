//! Lazy, pure-Rust syntax grammars. Unrecognised languages stay readable.
use super::*;
use std::sync::LazyLock;
use syntect::{
    easy::HighlightLines,
    highlighting::{FontStyle, ThemeSet},
    parsing::SyntaxSet,
};

static SYNTAX: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);
static THEMES: LazyLock<ThemeSet> = LazyLock::new(ThemeSet::load_defaults);

pub(super) fn highlight(text: &str, lang: &str) -> Vec<Vec<Span<'static>>> {
    let syntax = (!lang.is_empty())
        .then(|| SYNTAX.find_syntax_by_token(lang))
        .flatten();
    let mut highlighter =
        syntax.map(|s| HighlightLines::new(s, &THEMES.themes["base16-ocean.dark"]));
    text.split_inclusive('\n')
        .map(|line| {
            let mut spans = Vec::new();
            if let Some(h) = highlighter.as_mut().filter(|_| line.len() < 8192) {
                if let Ok(parts) = h.highlight_line(line, &SYNTAX) {
                    for (token, part) in parts {
                        let c = token.foreground;
                        let mut style = Style::default().fg(Color::Rgb(c.r, c.g, c.b));
                        if token.font_style.contains(FontStyle::BOLD) {
                            style = style.bold();
                        }
                        if token.font_style.contains(FontStyle::ITALIC) {
                            style = style.italic();
                        }
                        spans.push(Span::styled(
                            part.trim_end_matches(['\r', '\n']).to_string(),
                            style,
                        ));
                    }
                }
            }
            if spans.is_empty() {
                spans.push(Span::styled(
                    line.trim_end_matches(['\r', '\n']).to_string(),
                    Style::default().fg(CODE),
                ));
            }
            spans
        })
        .collect()
}

pub(super) fn block(text: &str, lang: &str, width: usize) -> Vec<Line<'static>> {
    let frame = Style::default().fg(separator_fg());
    let border = |s: &str| Span::styled(s.to_string(), frame);
    let mut out = Vec::new();
    let room = width.saturating_sub(4).max(1);
    if width >= 6 {
        let label = if lang.is_empty() {
            String::new()
        } else {
            format!(
                " {} ",
                crate::models::first_line_truncated(lang, room.saturating_sub(1))
            )
        };
        let tail = "─".repeat(width.saturating_sub(label.width() + 3));
        out.push(Line::from(vec![
            border("╭─"),
            Span::styled(label, Style::default().fg(accent_fg())),
            border(&format!("{tail}╮")),
        ]));
    }
    for mut spans in highlight(text, lang) {
        for s in &mut spans {
            s.content = s.content.replace('\t', "    ").into();
        }
        for mut row in wrap(spans, if width >= 6 { room } else { width }, false) {
            if width >= 6 {
                let pad = room.saturating_sub(row.width());
                row.spans.insert(0, border("│ "));
                row.spans.push(border(&format!("{} │", " ".repeat(pad))));
            }
            out.push(row.bg(unfocused_row_bg()));
        }
    }
    if width >= 6 {
        out.push(Line::from(border(&format!("╰{}╯", "─".repeat(width - 2)))));
    }
    out
}
