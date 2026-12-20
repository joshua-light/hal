//! The task editor popup: a name line, a Markdown description and a files
//! list, each with a real cursor.

use crate::app::{App, EditorField, TextBuffer};
use crate::keymap;
use crate::ui::common::{centered_fixed, popup_block};
use crate::ui::palette::{accent_fg, DIM_TEXT};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

/// Rows the files list may take before it scrolls.
const FILES_ROWS: usize = 4;

/// The task editor. Enter saves, Shift+Enter breaks a line (on the name it
/// moves to the description), Tab walks the fields, Ctrl+E hands the text
/// to `$EDITOR`, Esc saves and closes.
pub(crate) fn render_task_input(frame: &mut Frame, area: Rect, app: &mut App) {
    let w = area.width.saturating_sub(4).clamp(40, 100).min(area.width);
    let h = area.height.saturating_sub(4).clamp(14, 40).min(area.height);
    let popup = centered_fixed(area, w, h);
    frame.render_widget(Clear, popup);

    let editor = &app.tasks.editor;
    let title = match editor.editing.as_deref() {
        Some(id) => format!(" Edit task · {} ", crate::tasks::store::short_task_id(id)),
        None => " New task ".to_string(),
    };
    let keys = keymap::hints(app.keys.maps().task_editor);
    let block = popup_block(Span::styled(
        title,
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    ))
    .title_bottom(Span::styled(
        format!(" {} ", keys),
        Style::default().fg(Color::DarkGray),
    ));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    app.render.task_fields.clear();
    // One column of air on each side.
    let inner = Rect {
        x: inner.x + 1,
        width: inner.width.saturating_sub(2),
        ..inner
    };
    if inner.height < 8 || inner.width < 10 {
        return;
    }
    let width = inner.width as usize;
    let field = editor.field;
    let focused = |f: EditorField| field == f;

    let name_hint = match editor.editing {
        None => "#tag and !1-!4 set tags and priority",
        Some(_) => "blank shows the description's first line",
    };
    let (name_rows, name_cursor) = field_rows(
        &editor.name,
        focused(EditorField::Name),
        width,
        "what to do",
    );
    let (desc_rows, desc_cursor) = markdown_rows(
        &editor.description,
        focused(EditorField::Description),
        width,
        "the plan, context, acceptance criteria: Markdown",
    );
    let (file_rows, file_cursor) = field_rows(
        &editor.files,
        focused(EditorField::Files),
        width,
        "a path or URL per line",
    );

    // Fixed rows: three labels, two gaps, one name row, the files rows.
    let files_h = file_rows.len().clamp(1, FILES_ROWS);
    let name_h = 1usize;
    let fixed = 3 + 2 + name_h + files_h;
    let desc_h = (inner.height as usize).saturating_sub(fixed).max(1);

    let scroll = &mut app.render.task_editor_scroll;
    if focused(EditorField::Description) {
        if desc_cursor < *scroll as usize {
            *scroll = desc_cursor as u16;
        } else if desc_cursor >= *scroll as usize + desc_h {
            *scroll = (desc_cursor + 1 - desc_h) as u16;
        }
    }
    *scroll = (*scroll).min(desc_rows.len().saturating_sub(desc_h) as u16);
    let desc_top = *scroll as usize;

    let editor = &app.tasks.editor;
    let attached = match editor.attached {
        0 => String::new(),
        1 => "1 attached".into(),
        n => format!("{} attached", n),
    };
    let desc_count = if focused(EditorField::Description) {
        editor.markdown.label().to_string()
    } else {
        match editor.description.text().lines().count() {
            0 | 1 => String::new(),
            n => format!("{} lines", n),
        }
    };
    let mut lines: Vec<Line<'static>> = Vec::with_capacity(inner.height as usize);
    lines.push(field_label("Name", focused(EditorField::Name), name_hint));
    lines.extend(window(name_rows, name_cursor, name_h));
    lines.push(Line::raw(""));
    lines.push(field_label(
        "Description",
        focused(EditorField::Description),
        &desc_count,
    ));
    lines.extend(desc_rows.into_iter().skip(desc_top).take(desc_h));
    while lines.len() < 3 + name_h + desc_h {
        lines.push(Line::raw(""));
    }
    lines.push(Line::raw(""));
    lines.push(field_label("Files", focused(EditorField::Files), &attached));
    lines.extend(window(file_rows, file_cursor, files_h));
    frame.render_widget(Paragraph::new(lines), inner);

    // Where each field's rows landed, so a click can put the cursor there.
    let fields = [
        (EditorField::Name, 1, name_h, name_cursor),
        (EditorField::Description, 4, desc_h, desc_top),
        (
            EditorField::Files,
            6 + desc_h,
            files_h,
            (file_cursor + 1).saturating_sub(files_h),
        ),
    ];
    for (field, y, h, top) in fields {
        let area =
            Rect::new(inner.x, inner.y + y as u16, inner.width, h as u16).intersection(inner);
        app.render.task_fields.push(area, (field, top));
    }
}

/// A field's label row: the name, bright while the field has the cursor,
/// then a dim note.
pub(crate) fn field_label(name: &str, focused: bool, note: &str) -> Line<'static> {
    let style = if focused {
        Style::default()
            .fg(accent_fg())
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(DIM_TEXT)
    };
    let mut spans = vec![Span::styled(name.to_string(), style)];
    if !note.is_empty() {
        spans.push(Span::styled(
            format!("  {}", note),
            Style::default().fg(Color::DarkGray),
        ));
    }
    Line::from(spans)
}

/// `h` rows of `rows` that keep `cursor_row` in view, from the top unless
/// the cursor is below them.
fn window(rows: Vec<Line<'static>>, cursor_row: usize, h: usize) -> Vec<Line<'static>> {
    let top = (cursor_row + 1).saturating_sub(h);
    rows.into_iter().skip(top).take(h).collect()
}

/// A field cut into rows `width` columns wide, by column so indentation
/// survives, with the cursor drawn as a reversed cell when `focused`. An
/// empty field shows `placeholder`, dim. Returns the rows and the row the
/// cursor is on.
pub(crate) fn field_rows(
    buf: &TextBuffer,
    focused: bool,
    width: usize,
    placeholder: &str,
) -> (Vec<Line<'static>>, usize) {
    styled_rows(buf, focused, width, placeholder, vec![])
}

pub(crate) fn markdown_rows(
    buf: &TextBuffer,
    focused: bool,
    width: usize,
    placeholder: &str,
) -> (Vec<Line<'static>>, usize) {
    styled_rows(
        buf,
        focused,
        width,
        placeholder,
        crate::ui::markdown::source_styles(buf.text()),
    )
}

fn styled_rows(
    buf: &TextBuffer,
    focused: bool,
    width: usize,
    placeholder: &str,
    styles: Vec<(std::ops::Range<usize>, Style)>,
) -> (Vec<Line<'static>>, usize) {
    let mut styles = styles.into_iter().peekable();
    let text_style = Style::default().fg(Color::Rgb(220, 220, 228));
    let cursor_style = text_style.add_modifier(Modifier::REVERSED);
    if buf.text().is_empty() {
        let mut spans = Vec::new();
        if focused {
            spans.push(Span::styled(" ", cursor_style));
        }
        spans.push(Span::styled(
            placeholder.to_string(),
            Style::default().fg(Color::DarkGray),
        ));
        return (vec![Line::from(spans)], 0);
    }
    let ranges = buf.rows(width, focused);
    let cursor = focused.then_some(buf.cursor());
    let cursor_row = cursor.map_or(0, |at| TextBuffer::cursor_row(&ranges, at));
    let mut rows: Vec<Line<'static>> = Vec::with_capacity(ranges.len());
    for (r, range) in ranges.iter().enumerate() {
        let cursor = cursor.filter(|_| r == cursor_row);
        let mut row = Row::default();
        let mut style = text_style;
        for (i, c) in buf.text()[range.clone()].char_indices() {
            let at = range.start + i;
            while styles.peek().is_some_and(|(r, _)| r.end <= at) {
                styles.next();
            }
            let next = styles
                .peek()
                .filter(|(r, _)| r.contains(&at))
                .map_or(text_style, |(_, s)| *s);
            if next != style {
                row.flush(style);
                style = next;
            }
            let shown = if c == '\t' { ' ' } else { c };
            if cursor == Some(range.start + i) {
                row.flush(style);
                row.spans
                    .push(Span::styled(shown.to_string(), cursor_style));
            } else {
                row.buf.push(shown);
            }
        }
        if cursor == Some(range.end) {
            row.flush(style);
            row.spans.push(Span::styled(" ", cursor_style));
        }
        rows.push(row.finish(style));
    }
    (rows, cursor_row)
}

/// One display row being built: finished spans plus the plain run after
/// them.
#[derive(Default)]
struct Row {
    spans: Vec<Span<'static>>,
    buf: String,
}

impl Row {
    fn flush(&mut self, style: Style) {
        if !self.buf.is_empty() {
            self.spans
                .push(Span::styled(std::mem::take(&mut self.buf), style));
        }
    }

    fn finish(mut self, style: Style) -> Line<'static> {
        self.flush(style);
        Line::from(self.spans)
    }
}

// Unix-only: `with_temp_home` isolates `$HOME` for `App::new()`'s loads.
#[cfg(all(test, unix))]
mod task_input_tests {
    use super::*;
    use crate::app::View;
    use crate::test_util::with_temp_home;
    use crate::ui::common::buffer_to_string;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn render(app: &mut App, w: u16, h: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("terminal");
        terminal
            .draw(|f| render_task_input(f, f.area(), app))
            .expect("render");
        buffer_to_string(terminal.backend().buffer())
    }

    #[test]
    fn the_editor_shows_three_fields_and_its_keys() {
        with_temp_home(|| {
            let mut app = App::new();
            app.enter_task_input();
            assert_eq!(app.view, View::TaskInput);
            let out = render(&mut app, 90, 30);
            for want in ["New task", "Name", "Description", "Files", "enter:save"] {
                assert!(out.contains(want), "{want}:\n{out}");
            }
        });
    }

    #[test]
    fn a_long_description_follows_the_cursor() {
        with_temp_home(|| {
            let mut app = App::new();
            app.enter_task_input();
            app.tasks.editor.field = EditorField::Description;
            let text: String = (1..=60).map(|n| format!("line {}\n", n)).collect();
            app.tasks.editor.description = TextBuffer::new(text.trim_end());
            let out = render(&mut app, 80, 24);
            assert!(out.contains("line 60"), "tail:\n{out}");
            assert!(!out.contains("line 1 "), "head scrolled away:\n{out}");
            assert!(out.contains("enter:save"), "footer stays:\n{out}");

            // Back at the top, the head shows again.
            for _ in 0..60 {
                app.tasks.editor.description.up();
            }
            let out = render(&mut app, 80, 24);
            assert!(out.contains("line 1 "), "head:\n{out}");
        });
    }

    #[test]
    fn rows_wrap_by_column_and_place_the_cursor() {
        let mut buf = TextBuffer::new("abcdef\n  gh");
        buf.home();
        let (rows, at) = field_rows(&buf, true, 4, "");
        let text: Vec<String> = rows.iter().map(|r| r.to_string()).collect();
        assert_eq!(text, ["abcd", "ef", "  gh"]);
        assert_eq!(at, 2);
        // At the end of a full row the cursor takes a fresh one.
        let buf = TextBuffer::new("abcd");
        let (rows, at) = field_rows(&buf, true, 4, "");
        assert_eq!((rows.len(), at), (2, 1));
    }

    #[test]
    fn editing_titles_the_popup_with_the_card() {
        with_temp_home(|| {
            let mut app = App::new();
            let id = app.tasks.board.add("plain").unwrap().unwrap();
            app.focus_task(&id);
            assert!(app.enter_task_rename());
            let out = render(&mut app, 90, 30);
            assert!(out.contains("Edit task"), "{out}");
            assert!(out.contains("plain"), "{out}");
        });
    }
}
