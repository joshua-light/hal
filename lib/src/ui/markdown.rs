//! Shared terminal presentation for Notes, Tasks and Inbox. Source offsets
//! travel with display rows so reader actions never modify rendered text.
mod code;
mod source;
pub(crate) use source::source_styles;
mod table;
use super::palette::{accent_fg, separator_fg, tag_fg, unfocused_row_bg, DIM_TEXT, SIDEBAR_TEXT};
use crate::app::Tab;
use crate::markdown::{card_id, events, tags};
use pulldown_cmark::{BlockQuoteKind, CodeBlockKind, Event, Tag, TagEnd};
use ratatui::{
    style::{Color, Style, Stylize},
    text::{Line, Span},
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

const CODE: Color = Color::Rgb(190, 205, 160);
/// The current name of a board card by id. A link without one keeps its text.
type CardName<'a> = &'a dyn Fn(&str) -> Option<&'a str>;
type Runs = Vec<Span<'static>>;
#[derive(Default)]
pub(crate) struct Rendered {
    pub lines: Vec<Line<'static>>,
    pub offsets: Vec<usize>,
}

pub(crate) fn render(text: &str, width: usize) -> Vec<Line<'static>> {
    layout(text, width, &|_| None).lines
}

/// Wrap without truncating unbroken tokens or cutting a grapheme in two.
fn wrap(spans: Runs, width: usize, words: bool) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    let mut row = Line::default();
    let mut used = 0;
    for span in spans {
        let mut rest = span.content.as_ref();
        while !rest.is_empty() {
            let mut end = 0;
            let mut count = 0;
            let mut space = None;
            for (i, g) in rest.grapheme_indices(true) {
                if words && g == " " {
                    space = Some(i);
                }
                let w = g.width();
                if used + count + w > width {
                    break;
                }
                end = i + g.len();
                count += w;
            }
            if end == rest.len() {
                row.spans.push(Span::styled(rest.to_string(), span.style));
                used += count;
                break;
            }
            let mut skip = 0;
            if let Some(i) = space {
                end = i;
                skip = 1;
            } else if used > 0 && words && rest.width() <= width {
                end = 0;
            }
            if end == 0 && used == 0 && skip == 0 {
                end = rest.graphemes(true).next().unwrap().len();
            }
            if end > 0 {
                row.spans
                    .push(Span::styled(rest[..end].to_string(), span.style));
            }
            if end > 0 || used > 0 {
                rows.push(std::mem::take(&mut row));
            }
            used = 0;
            rest = &rest[end + skip..];
        }
    }
    if !row.spans.is_empty() || rows.is_empty() {
        rows.push(row);
    }
    rows
}

fn alert(kind: BlockQuoteKind) -> (&'static str, Color) {
    use BlockQuoteKind::*;
    match kind {
        Note => ("󰋽  Note", accent_fg()),
        Tip => ("󰌵  Tip", Color::Green),
        Important => ("󰀨  Important", tag_fg()),
        Warning => ("  Warning", Color::Yellow),
        Caution => ("󰅚  Caution", Color::Red),
    }
}
fn heading(level: usize) -> Style {
    match level {
        1 => Style::default().fg(accent_fg()).bold(),
        2 => Style::default().white().bold(),
        3 => Style::default().fg(SIDEBAR_TEXT).bold(),
        _ => Style::default().fg(DIM_TEXT).bold(),
    }
}
fn inline_style(tag: &Tag<'_>, style: Style) -> Option<Style> {
    Some(match tag {
        Tag::Strong => style.bold(),
        Tag::Emphasis => style.italic(),
        Tag::Strikethrough => style.crossed_out(),
        Tag::Link { .. } => style.fg(accent_fg()).underlined(),
        Tag::Image { .. } => style.fg(tag_fg()).italic(),
        _ => return None,
    })
}
fn code_style(style: Style) -> Style {
    style.fg(CODE).bg(unfocused_row_bg())
}

struct Prefix {
    first: String,
    rest: String,
    style: Style,
}
struct Writer<'a> {
    card_name: CardName<'a>,
    width: usize,
    output: Rendered,
    prefix: Vec<Prefix>,
    runs: Runs,
    at: usize,
    styles: Vec<Style>,
    table: Option<table::Table>,
}
impl Writer<'_> {
    fn style(&self) -> Style {
        *self.styles.last().unwrap()
    }
    fn push(&mut self, s: impl Into<String>, style: Style) {
        self.runs.push(Span::styled(s.into(), style));
    }
    fn text(&mut self, s: &str) {
        let mut start = 0;
        for link in crate::markdown::urls(s) {
            self.prose(&s[start..link.start()]);
            self.push(link.as_str(), self.style().fg(accent_fg()).underlined());
            start = link.end();
        }
        self.prose(&s[start..]);
    }
    fn prose(&mut self, s: &str) {
        let mut start = 0;
        let style = self.style();
        for r in tags(s) {
            if r.start > start {
                self.push(&s[start..r.start], style);
            }
            self.push(&s[r.clone()], style.fg(tag_fg()));
            start = r.end;
        }
        if start < s.len() {
            self.push(&s[start..], style);
        }
    }
    fn indent(&mut self, first: String, repeat: bool, color: Color) {
        let rest = if repeat {
            first.clone()
        } else {
            " ".repeat(first.width())
        };
        self.prefix.push(Prefix {
            first,
            rest,
            style: Style::default().fg(color),
        });
    }
    fn room(&self) -> usize {
        self.width
            .saturating_sub(self.prefix.iter().map(|p| p.rest.width()).sum::<usize>())
            .max(1)
    }
    fn emit(&mut self, mut row: Line<'static>) {
        let mut prefix = Vec::new();
        let mut room = self.width.saturating_sub(row.width());
        for p in &mut self.prefix {
            if p.first.width() <= room {
                room -= p.first.width();
                prefix.push(Span::styled(p.first.clone(), p.style));
            }
            p.first.clone_from(&p.rest);
        }
        prefix.append(&mut row.spans);
        row.spans = prefix;
        self.output.lines.push(row);
        self.output.offsets.push(self.at);
    }
    fn flush(&mut self) {
        if self.runs.is_empty() || self.table.is_some() {
            return;
        }
        for row in wrap(std::mem::take(&mut self.runs), self.room(), true) {
            self.emit(row);
        }
    }
    fn block(&mut self, text: &str, at: usize) {
        self.flush();
        self.at = at.saturating_sub(1);
        if self.prefix.is_empty()
            && !self.output.lines.is_empty()
            && text[..at]
                .trim_end_matches([' ', '\t', '\r'])
                .strip_suffix('\n')
                .is_some_and(|s| s.trim_end_matches([' ', '\t', '\r']).ends_with('\n'))
            && self.output.lines.last().is_some_and(|l| l.width() > 0)
        {
            self.emit(Line::default());
        }
        self.at = at;
    }
    fn start(
        &mut self,
        text: &str,
        tag: Tag<'_>,
        range: Range<usize>,
        lists: &mut Vec<Option<u64>>,
    ) {
        if let Some(style) = inline_style(&tag, self.style()) {
            self.styles.push(style);
            if let Tag::Image { dest_url, .. } = tag {
                self.push(format!("󰋩 {dest_url} "), style);
            }
            return;
        }
        let at = range.start;
        match tag {
            Tag::Paragraph if self.prefix.last().is_some_and(|p| p.first != p.rest) => {}
            Tag::Paragraph | Tag::HtmlBlock => self.block(text, at),
            Tag::Heading { level, .. } => {
                self.block(text, at);
                self.styles.push(heading(level as usize));
            }
            Tag::BlockQuote(kind) => {
                self.block(text, at);
                let color = kind.map_or(DIM_TEXT, |k| alert(k).1);
                self.indent("▎ ".into(), true, color);
                if let Some(k) = kind {
                    self.push(alert(k).0, Style::default().fg(color).bold());
                    self.flush();
                }
            }
            Tag::List(n) => {
                self.block(text, at);
                lists.push(n);
            }
            Tag::Item => {
                self.block(text, at);
                let marker = if let Some(Some(n)) = lists.last_mut() {
                    let label = format!("{n}. ");
                    *n = n.saturating_add(1);
                    label
                } else {
                    "• ".into()
                };
                self.indent(marker, false, accent_fg());
            }
            Tag::FootnoteDefinition(name) => {
                self.block(text, at);
                self.indent(format!("[{name}] "), false, accent_fg());
            }
            Tag::Table(align) => {
                self.block(text, at);
                self.table = Some(table::Table {
                    align,
                    rows: Vec::new(),
                });
            }
            Tag::TableHead | Tag::TableRow => {
                if matches!(tag, Tag::TableHead) {
                    self.styles.push(self.style().bold().fg(accent_fg()));
                }
                self.table.as_mut().unwrap().rows.push(Vec::new());
            }
            _ => {}
        }
    }
    fn end(&mut self, tag: TagEnd, lists: &mut Vec<Option<u64>>) {
        match tag {
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Link
            | TagEnd::Image
            | TagEnd::TableHead => {
                self.styles.pop();
            }
            TagEnd::TableCell => self
                .table
                .as_mut()
                .unwrap()
                .rows
                .last_mut()
                .unwrap()
                .push(std::mem::take(&mut self.runs)),
            TagEnd::Table => {
                for row in self.table.take().unwrap().layout(self.room()) {
                    self.emit(row);
                }
            }
            TagEnd::Heading(level) => {
                self.flush();
                self.styles.pop();
                if level as usize <= 2 {
                    let rule = if level as usize == 1 { "━" } else { "─" };
                    self.emit(Line::styled(
                        rule.repeat(self.room()),
                        Style::default().fg(separator_fg()),
                    ));
                }
            }
            TagEnd::List(_) => {
                self.flush();
                lists.pop();
            }
            TagEnd::Item | TagEnd::FootnoteDefinition | TagEnd::BlockQuote(_) => {
                self.flush();
                if tag == TagEnd::Item && self.prefix.last().is_some_and(|p| p.first != p.rest) {
                    self.emit(Line::default());
                }
                self.prefix.pop();
            }
            _ => self.flush(),
        }
    }
}

pub(crate) fn layout(text: &str, width: usize, card_name: CardName) -> Rendered {
    let mut w = Writer {
        card_name,
        width: width.max(1),
        output: Rendered::default(),
        prefix: vec![],
        runs: vec![],
        at: 0,
        styles: vec![Style::default().fg(SIDEBAR_TEXT)],
        table: None,
    };
    let mut lists = Vec::new();
    let mut events = events(text);
    while let Some((event, range)) = events.next() {
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                w.block(text, range.start);
                let lang = match &kind {
                    CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or(""),
                    _ => "",
                };
                let mut code = String::new();
                for (part, _) in events.by_ref() {
                    match part {
                        Event::Text(s) => code.push_str(&s),
                        Event::End(TagEnd::CodeBlock) => break,
                        _ => {}
                    }
                }
                for row in code::block(&code, lang, w.room()) {
                    w.emit(row);
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) if card_id(&dest_url).is_some() => {
                let style = w.style().fg(accent_fg()).underlined();
                w.push(format!("{} ", Tab::Tasks.icon()), style);
                w.styles.push(style);
                if let Some(name) = card_id(&dest_url).and_then(w.card_name) {
                    w.push(name, style);
                    // The current name stands in for the written one.
                    events
                        .by_ref()
                        .find(|(e, _)| matches!(e, Event::End(TagEnd::Link)));
                    w.styles.pop();
                }
            }
            Event::Start(tag) => w.start(text, tag, range, &mut lists),
            Event::End(tag) => w.end(tag, &mut lists),
            Event::TaskListMarker(checked) => {
                w.at = range.start;
                if let Some(p) = w.prefix.last_mut() {
                    p.first = if checked { "[x] " } else { "[ ] " }.into();
                    p.rest = "    ".into();
                }
            }
            Event::Text(s) => w.text(&s.replace('\t', "    ")),
            Event::Code(s) => w.push(s.to_string(), code_style(w.style())),
            Event::FootnoteReference(name) => {
                w.push(format!("[{name}]"), w.style().fg(accent_fg()).underlined())
            }
            Event::Rule => {
                w.block(text, range.start);
                w.emit(Line::styled(
                    "─".repeat(w.room()),
                    Style::default().fg(DIM_TEXT),
                ));
            }
            Event::SoftBreak | Event::HardBreak => {
                w.flush();
                w.at = range.end;
            }
            Event::Html(s) | Event::InlineHtml(s) => {
                // HTML is inert. Only an explicit line break has layout semantics.
                if matches!(s.trim(), "<br>" | "<br/>" | "<br />") && w.table.is_none() {
                    w.flush();
                } else {
                    for line in s.lines() {
                        w.push(line, w.style().fg(DIM_TEXT));
                        if s.contains('\n') {
                            w.flush();
                        }
                    }
                }
            }
            _ => {}
        }
    }
    w.flush();
    // A paragraph, table or code block may occupy many screenfuls. Keep
    // the exact anchor on its first row, interpolate subsequent rows so
    // opening the editor halfway through doesn't jump to the beginning.
    let offsets = &mut w.output.offsets;
    let mut start = 0;
    while start < offsets.len() {
        let at = offsets[start];
        let mut end = start + 1;
        while end < offsets.len() && offsets[end] == at {
            end += 1;
        }
        let limit = offsets.get(end).copied().unwrap_or(text.len());
        for (i, offset) in offsets[start..end].iter_mut().enumerate().skip(1) {
            let approx = at + limit.saturating_sub(at).saturating_mul(i) / (end - start);
            *offset = text.floor_char_boundary(approx);
        }
        start = end;
    }
    w.output
}
#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Modifier;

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
                "━━━━━━━━━━━━━━━━━━━━",
                "",
                "• one",
                "[ ] two",
                "[x] three",
                "2. four",
                "▎ quoted",
                "────────────────────",
                "╭──────────────────╮",
                "│ let x = 1;       │",
                "╰──────────────────╯",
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

#[cfg(test)]
mod rich_tests {
    use super::*;
    use ratatui::style::Modifier;
    #[test]
    fn table_aligns_cells_and_wraps_without_losing_text() {
        let s="| Name | Code | Cost |\n| :--- | :---: | ---: |\n| 紅茶 | **tea** | 12 |\n| coffee | a\\|b | 4 |";
        let rows = render(s, 48);
        let lines = rows.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(lines[3], "│ 紅茶   │ tea  │   12 │");
        assert!(lines[4].contains("a|b"));
        assert!(rows.iter().all(|r| r.width() == rows[0].width()));
        assert!(rows[3]
            .spans
            .iter()
            .any(|s| s.content == "tea" && s.style.add_modifier.contains(Modifier::BOLD)));
        for width in [8, 16, 18, 22, 30] {
            let rows = render(s, width);
            assert!(rows.iter().all(|l| l.width() <= width), "{width}: {rows:?}");
            let text = rows.iter().map(ToString::to_string).collect::<String>();
            assert!(text.contains("紅") && text.contains("茶"));
        }
    }
    #[test]
    fn nested_styles_callouts_footnotes_and_images() {
        let rows=render("> [!TIP]\n> A **very *good*** ~~old~~ [idea][x].\n\n1. first\n   - child\n\n![alt](pic.jpg) and note[^n]\n\n[^n]: Footnote\n\n[x]: https://example.com",70);
        let all = rows
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        for part in [
            "Tip",
            "A very good old idea.",
            "   • child",
            "pic.jpg",
            "alt",
            "note[n]",
            "[n] Footnote",
        ] {
            assert!(all.contains(part), "{part}: {all}");
        }
        let style = |word: &str| {
            rows.iter()
                .flat_map(|l| &l.spans)
                .find(|s| s.content == word)
                .unwrap()
                .style
                .add_modifier
        };
        assert!(style("good").contains(Modifier::BOLD | Modifier::ITALIC));
        assert!(style("old").contains(Modifier::CROSSED_OUT));
    }
    #[test]
    fn code_wraps_and_highlights_and_unknown_languages_stay_literal() {
        let rows = render("```rust\nlet x = 32;\n```", 30);
        assert!(rows[0].to_string().contains("rust"));
        assert!(
            rows[1]
                .spans
                .iter()
                .filter_map(|s| s.style.fg)
                .collect::<std::collections::HashSet<_>>()
                .len()
                > 2
        );
        let rows = render("```madeup\n**raw** verylongword\n```", 11);
        assert!(rows.iter().all(|l| l.width() <= 11));
        assert!(rows[1].to_string().contains("**raw**"));
        assert!(rows.iter().any(|l| l.to_string().contains("word")));
    }
}
