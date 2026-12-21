//! The same list/page split as Tasks: the page is either rendered Markdown
//! or its editable source, never a second copy beside the first.
use super::{
    common::{centered_fixed, draft_text, popup_block, task_status_meta, truncate_line},
    markdown,
    palette::{accent_fg, selected_row_bg, separator_fg, DIM_TEXT, SIDEBAR_TEXT},
    popups::markdown_rows,
    split::{name_room, page_title, render_row, SidebarRow, Split},
};
use crate::app::notes::{Cards, Draft, EditRow, Notes, Picker, Prompt, PAGE_ICON};
use crate::app::TextBuffer;
use crate::keymap::{self, NotesKey, Scheme};
use ratatui::{
    layout::{Margin, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Clear, Paragraph},
    Frame,
};
use unicode_width::UnicodeWidthStr;

fn window(top: &mut usize, cursor: usize, len: usize, height: usize) {
    *top = (*top)
        .min(cursor)
        .max((cursor + 1).saturating_sub(height))
        .min(len.saturating_sub(height));
}

pub(super) fn render(f: &mut Frame, area: Rect, n: &mut Notes, keys: Scheme) {
    let mut split = Split::of(area, n.draft.is_some());
    if let Some(label) = &n.sync_status {
        let side = &mut split.sidebar;
        if side.height > 2 {
            side.height -= 1;
            let color = if label.starts_with("Retry") {
                Color::Red
            } else {
                DIM_TEXT
            };
            f.render_widget(
                Paragraph::new(format!(" 󰓦  {label}")).fg(color),
                Rect::new(side.x, side.bottom(), side.width, 1),
            );
        }
    }
    n.tree_area = split.sidebar;
    n.body_area = Rect::default();
    let key = |action| keymap::key_for(keys.maps().notes, action);
    let creating = n.new_row().is_some();
    if !split.sidebar.is_empty() {
        if n.tree.is_empty() && !creating {
            let add = format!(" {}: add a note", key(NotesKey::New));
            f.render_widget(Paragraph::new(add).fg(DIM_TEXT), split.sidebar);
        } else {
            render_list(f, split, n);
        }
    }
    if !split.page.is_empty() {
        if creating {
            f.render_widget(split.page_block(Line::raw(" New page ")), split.page);
        } else if n.tree.is_empty() {
            f.render_widget(split.page_block(Line::raw(" No note ")), split.page);
        } else {
            render_page(f, split, n, &key(NotesKey::Edit));
        }
    }
    split.dim_unfocused(f);
    if let Some(p) = n.picker.as_ref().filter(|p| !p.kind.inline()) {
        if p.kind.confirm() {
            let message = if p.kind == Prompt::Archive {
                let count = n.library.branch(n.selected).len();
                let what = if count == 1 {
                    "1 note".to_string()
                } else {
                    format!("{count} notes including all children")
                };
                let days = crate::app::notes::TRASH_DAYS;
                format!(
                    "{what} · {days} days in Trash · {} to restore",
                    key(NotesKey::Restore)
                )
            } else {
                "The saved page will not change.".into()
            };
            super::popups::render_confirm(
                f,
                area,
                keys,
                p.kind.title(),
                crate::models::first_line_truncated(
                    &n.library.pages[n.selected].title,
                    area.width.min(76).saturating_sub(6) as usize,
                ),
                &message,
            );
        } else {
            picker(f, area, p);
        }
    }
}

fn render_list(f: &mut Frame, split: Split, n: &mut Notes) {
    let area = split.sidebar;
    let height = usize::from(area.height);
    let new = n.new_row();
    let cursor = new.map_or_else(|| n.position(), |(at, _)| at);
    let len = n.tree.len() + usize::from(new.is_some());
    window(&mut n.tree_top, cursor, len, height);
    for (y, at) in (n.tree_top..len).take(height).enumerate() {
        let (depth, fold, icon, title) = match new {
            Some((row, depth)) if at == row => (depth, " ", PAGE_ICON, ""),
            _ => {
                let above = new.is_some_and(|(row, _)| row < at);
                let (i, depth, branch) = n.tree[at - usize::from(above)];
                let page = &n.library.pages[i];
                let fold = if !branch {
                    " "
                } else if n.collapsed.contains(&i) {
                    "▸"
                } else {
                    "▾"
                };
                (depth, fold, page.icon, page.title.as_str())
            }
        };
        let indent = " ".repeat(n.indent(depth));
        let mark = Span::styled(
            format!("{indent}{fold} {icon}"),
            Style::default().fg(accent_fg()),
        );
        let (name, color) = match n.naming().filter(|_| at == cursor) {
            Some(p) => (draft_text(&p.input, name_room(area, &mark)), Color::White),
            None => (title.to_string(), SIDEBAR_TEXT),
        };
        let row = SidebarRow {
            mark,
            name,
            name_style: Style::default().fg(color),
        };
        let line = Rect::new(area.x, area.y + y as u16, area.width, 1);
        render_row(f, line, row, (at == cursor).then(|| split.cursor_bg()));
    }
}

fn render_page(f: &mut Frame, split: Split, n: &mut Notes, edit_key: &str) {
    let lib = &n.library;
    let note = &lib.pages[n.selected];
    let mark = Span::styled(note.icon.to_string(), Style::default().fg(accent_fg()));
    let mut block = split.page_block(page_title(mark, &note.title));
    if let Some(d) = &n.draft {
        let dirty = if d.buffer.text() != lib.bodies[n.selected] {
            " ●"
        } else {
            ""
        };
        block = block.title_bottom(Span::styled(
            format!(
                " {}{}{dirty} ",
                if n.preview { "LIVE · " } else { "" },
                d.edit.label()
            ),
            Style::default().fg(DIM_TEXT),
        ));
    } else if let Some(parent) = lib.parent(n.selected) {
        block = block.title_bottom(Span::styled(
            format!(" {} ", lib.path(parent)),
            Style::default().fg(DIM_TEXT),
        ));
    }
    let page = block.inner(split.page).inner(Margin::new(1, 0));
    f.render_widget(block, split.page);
    n.body_area = page;
    if let Some(d) = &mut n.draft {
        let (rows, cursor) = editor_rows(d, page.width as usize, n.preview, &n.cards);
        window(&mut d.top, cursor, rows.len(), page.height as usize);
        let visible = rows
            .into_iter()
            .skip(d.top)
            .take(page.height as usize)
            .collect::<Vec<_>>();
        f.render_widget(Paragraph::new(visible), page);
        render_completion(f, page, d, cursor);
    } else {
        if lib.bodies[n.selected].is_empty() {
            f.render_widget(
                Paragraph::new(format!("{edit_key}: edit")).fg(DIM_TEXT),
                page,
            );
            return;
        }
        render_reader(f, page, n);
    }
}

/// The cards on offer, under the `#word` they would replace, or above it
/// near the bottom of the page.
fn render_completion(f: &mut Frame, page: Rect, d: &Draft, cursor: usize) {
    let Some(c) = &d.completion else { return };
    let y = page.y + cursor.saturating_sub(d.top) as u16;
    let below = page.bottom().saturating_sub(y + 1);
    let above = y - page.y;
    let height = (c.cards.len().min(8) as u16 + 2).min(below.max(above));
    let width = page.width.min(60);
    if height < 3 || width < 8 {
        return;
    }
    let top = if height <= below { y + 1 } else { y - height };
    let rows = d.buffer.rows(page.width as usize, true);
    let row = &rows[TextBuffer::cursor_row(&rows, d.buffer.cursor())];
    let before = d.buffer.text().get(row.start..c.word.start).unwrap_or("");
    let left = (before.width() as u16).min(page.width - width);
    let area = Rect::new(page.x + left, top, width, height);
    let block = popup_block(" Link a task ").title_bottom(" Tab link  ·  Esc dismiss ");
    let inner = block.inner(area);
    f.render_widget(Clear, area);
    f.render_widget(block, area);
    let height = usize::from(inner.height);
    let first = (c.selected + 1).saturating_sub(height);
    for (i, card) in c.cards.iter().enumerate().skip(first).take(height) {
        let (icon, color) = task_status_meta(card.status);
        let mut line = truncate_line(
            Line::from(vec![
                Span::styled(format!(" {icon} "), Style::default().fg(color)),
                Span::raw(card.name.as_str()),
            ]),
            usize::from(inner.width),
        );
        if i == c.selected {
            line = line.style(Style::default().bg(selected_row_bg()).bold());
        }
        let y = inner.y + (i - first) as u16;
        f.render_widget(line, Rect::new(inner.x, y, inner.width, 1));
    }
}

fn editor_rows(
    d: &mut Draft,
    width: usize,
    live: bool,
    cards: &Cards,
) -> (Vec<Line<'static>>, usize) {
    let (source, cursor) = markdown_rows(&d.buffer, true, width, "Write Markdown here…");
    d.hit_rows.clear();
    if !live || d.buffer.text().is_empty() {
        return (source, cursor);
    }
    let text = d.buffer.text();
    let active = crate::markdown::active_block(text, d.buffer.cursor());
    let rendered = markdown::layout(text, width, &|id| cards.name(id));
    let mut rows = Vec::new();
    let mut parts = rendered.lines.into_iter().zip(rendered.offsets).peekable();
    while let Some((row, at)) = parts.next_if(|(_, at)| *at < active.start) {
        rows.push(row);
        d.hit_rows.push(EditRow::Rendered(at));
    }
    let mut pos = 0;
    for (i, (row, r)) in source
        .into_iter()
        .zip(d.buffer.rows(width, true))
        .enumerate()
    {
        if i == cursor || active.contains(&r.start) {
            if i == cursor {
                pos = rows.len();
            }
            rows.push(row);
            d.hit_rows.push(EditRow::Raw(i));
        }
    }
    for (row, at) in parts.filter(|(_, at)| *at >= active.end) {
        rows.push(row);
        d.hit_rows.push(EditRow::Rendered(at));
    }
    (rows, pos)
}

// Cache expensive table and grammar layout between frames. Folds affect
// display rows only: Markdown is always parsed as a complete document.
fn render_reader(f: &mut Frame, page: Rect, n: &mut Notes) {
    let r = &mut n.reader;
    let width = usize::from(page.width);
    let theme = crate::config::get() as *const _ as usize;
    if r.rows.is_empty() || r.width != width || r.theme != theme {
        if r.target.is_none() && r.width != width {
            r.target = r.offsets.get(n.scroll).copied();
        }
        r.width = width;
        r.theme = theme;
        r.rows.clear();
        r.offsets.clear();
        r.boxes.clear();
        let cards = &n.cards;
        let doc = markdown::layout(&n.library.bodies[n.selected], width, &|id| cards.name(id));
        let index = &n.library.indexes[n.selected];
        let mut hidden_until = None;
        let mut headings = index.headings.iter().peekable();
        for (at, mut line) in doc.offsets.into_iter().zip(doc.lines) {
            while headings.peek().is_some_and(|h| h.at < at) {
                headings.next();
            }
            if hidden_until.is_some_and(|end| at < end) {
                continue;
            }
            if let Some(h) = headings.next_if(|h| h.at == at) {
                if r.folded.contains(&at) {
                    hidden_until = Some(h.end);
                    line = Line::styled(
                        format!("▸ {}", h.title),
                        Style::default().fg(accent_fg()).bold(),
                    );
                }
            }
            if index.tasks.binary_search(&at).is_ok() && r.offsets.last() != Some(&at) {
                let s = line.to_string();
                if let Some(start) = s.find('[') {
                    r.boxes.push((r.rows.len(), s[..start].width(), at));
                }
            }
            r.offsets.push(at);
            r.rows.push(line);
        }
    }
    if let Some(at) = r.target.take() {
        let last = r
            .offsets
            .partition_point(|&off| off <= at)
            .saturating_sub(1);
        if let Some(&offset) = r.offsets.get(last) {
            n.scroll = r.offsets.partition_point(|&x| x < offset);
        }
    }
    let height = usize::from(page.height);
    n.scroll = n.scroll.min(r.rows.len().saturating_sub(height));
    let rows = r
        .rows
        .iter()
        .skip(n.scroll)
        .take(height)
        .cloned()
        .collect::<Vec<_>>();
    f.render_widget(Paragraph::new(rows), page);
}

fn picker(f: &mut Frame, area: Rect, p: &Picker) {
    let list = p.kind.list();
    let popup = centered_fixed(area, 64, if list { 18 } else { 5 });
    let count = if list {
        format!("  ·  {}", p.rows.len())
    } else {
        String::new()
    };
    let block = popup_block(format!(" {}{count} ", p.kind.title()))
        .title_bottom(" Enter apply  ·  Esc cancel ");
    let inner = block.inner(popup).inner(Margin::new(1, 0));
    f.render_widget(Clear, popup);
    f.render_widget(block, popup);
    let mut rows = vec![];
    let placeholder = match p.kind {
        Prompt::Icon => "Search icons, e.g. brain, cat, book…",
        _ => "",
    };
    // Keep the insertion point visible even for long pasted titles.
    let mut input = p.input.as_str();
    let mut width = unicode_width::UnicodeWidthStr::width(input);
    for ch in p.input.chars() {
        if width <= usize::from(inner.width.saturating_sub(3)) {
            break;
        }
        width = width.saturating_sub(unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0));
        input = &input[ch.len_utf8()..];
    }
    rows.push(Line::from(vec![
        Span::styled("› ", Style::default().fg(accent_fg())),
        Span::raw(input),
        Span::raw(" ").reversed(),
        Span::raw(if p.input.is_empty() { placeholder } else { "" }).fg(DIM_TEXT),
    ]));
    if list {
        rows.push(Line::raw("─".repeat(inner.width as usize)).fg(separator_fg()));
        let height = inner.height.saturating_sub(2) as usize;
        let top = p
            .selected
            .saturating_sub(height / 2)
            .min(p.rows.len().saturating_sub(height));
        for (i, (_, name)) in p.rows.iter().enumerate().skip(top).take(height) {
            let style = if i == p.selected {
                Style::default().bg(selected_row_bg()).bold()
            } else {
                Style::default()
            };
            rows.push(Line::styled(format!("  {name}  "), style));
        }
        if p.rows.is_empty() {
            rows.push(
                Line::from(if p.kind == Prompt::Restore && p.input.is_empty() {
                    "Trash is empty"
                } else {
                    "No matches"
                })
                .fg(DIM_TEXT),
            );
        }
    }
    f.render_widget(Paragraph::new(rows), inner);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};
    #[test]
    fn empty_notebook_fits_narrow_and_wide_screens() {
        for (w, h) in [(2, 1), (40, 8), (120, 30)] {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            let mut notes = Notes::default();
            term.draw(|f| render(f, f.area(), &mut notes, Scheme::Ide))
                .unwrap();
            if w > 100 {
                assert!(term
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect::<String>()
                    .contains("No note"));
            }
        }
    }
}
