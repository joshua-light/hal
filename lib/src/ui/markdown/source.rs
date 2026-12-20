//! Syntax colors on the original bytes. Do not render or replace any Markdown
//! here: mouse hit testing, Vim motions and wrapping all use the raw buffer.
use super::*;

pub(crate) fn source_styles(text: &str) -> Vec<(Range<usize>, Style)> {
    let mut styles = vec![Style::default().fg(SIDEBAR_TEXT)];
    let mut ranges = Vec::new();
    let mut fence = None;
    for (event, r) in events(text) {
        let current = *styles.last().unwrap();
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_string()
                    }
                    _ => String::new(),
                };
                fence = Some(language);
            }
            Event::End(TagEnd::CodeBlock) => fence = None,
            Event::Text(s) if fence.is_some() => {
                if text[r.clone()] != *s {
                    ranges.push((r, code_style(current)));
                    continue;
                }
                let mut at = r.start;
                for (line, parts) in s
                    .split_inclusive('\n')
                    .zip(code::highlight(&s, fence.as_deref().unwrap()))
                {
                    let next = at + line.len();
                    for part in parts {
                        let end = at + part.content.len();
                        ranges.push((at..end, part.style));
                        at = end;
                    }
                    at = next;
                }
            }
            Event::Start(tag) => {
                let style = match tag {
                    Tag::Heading { level, .. } => heading(level as usize),
                    Tag::BlockQuote(_) => current.fg(DIM_TEXT),
                    Tag::TableHead => current.fg(accent_fg()).bold(),
                    _ => inline_style(&tag, current).unwrap_or(current),
                };
                styles.push(style);
            }
            Event::End(_) => {
                styles.pop();
            }
            Event::Code(_) => ranges.push((r, code_style(current))),
            Event::TaskListMarker(_) | Event::FootnoteReference(_) => {
                ranges.push((r, current.fg(accent_fg())))
            }
            Event::Text(_) => ranges.push((r, current)),
            _ => {}
        }
    }
    ranges
}
