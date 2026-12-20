//! The task editor's state: three text fields (name, description, files)
//! and the cursor that moves inside them. Rendering lives in
//! `ui/popups/task_input.rs`; keys in `bin/src/keys/tasks.rs`.

use crate::tasks::store::TaskState;
use std::ops::Range;
use unicode_width::UnicodeWidthChar;

/// A multiline text buffer with a cursor, as a byte offset that always sits
/// on a char boundary.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextBuffer {
    text: String,
    cursor: usize,
}

impl TextBuffer {
    /// `text` with the cursor at its end.
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_string(),
            cursor: text.len(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn insert(&mut self, c: char) {
        self.text.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    pub fn insert_str(&mut self, s: &str) {
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    /// Drop the char before the cursor.
    pub fn backspace(&mut self) {
        if let Some(c) = self.text[..self.cursor].chars().next_back() {
            self.cursor -= c.len_utf8();
            self.text.remove(self.cursor);
        }
    }

    /// Drop the char under the cursor.
    pub fn delete(&mut self) {
        if self.cursor < self.text.len() {
            self.text.remove(self.cursor);
        }
    }

    pub fn left(&mut self) {
        if let Some(c) = self.text[..self.cursor].chars().next_back() {
            self.cursor -= c.len_utf8();
        }
    }

    pub fn right(&mut self) {
        if let Some(c) = self.text[self.cursor..].chars().next() {
            self.cursor += c.len_utf8();
        }
    }

    pub(crate) fn replace_range(&mut self, range: Range<usize>, replacement: &str) {
        self.cursor = range.start + replacement.len();
        self.text.replace_range(range, replacement);
    }

    pub(crate) fn line_start(&self) -> usize {
        self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1)
    }

    pub(crate) fn line_end(&self) -> usize {
        self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i)
    }

    pub fn home(&mut self) {
        self.cursor = self.line_start();
    }

    pub fn end(&mut self) {
        self.cursor = self.line_end();
    }

    /// Up one line, keeping the column (in chars) where the line allows.
    /// Returns false on the first line, so the caller can leave the field.
    pub fn up(&mut self) -> bool {
        let start = self.line_start();
        if start == 0 {
            return false;
        }
        let col = self.text[start..self.cursor].chars().count();
        let prev_start = self.text[..start - 1].rfind('\n').map_or(0, |i| i + 1);
        self.cursor = Self::at_col(&self.text, prev_start, start - 1, col);
        true
    }

    /// Down one line; false on the last line.
    pub fn down(&mut self) -> bool {
        let end = self.line_end();
        if end == self.text.len() {
            return false;
        }
        let col = self.text[self.line_start()..self.cursor].chars().count();
        let next_start = end + 1;
        let next_end = self.text[next_start..]
            .find('\n')
            .map_or(self.text.len(), |i| next_start + i);
        self.cursor = Self::at_col(&self.text, next_start, next_end, col);
        true
    }

    /// The byte offset `col` chars into `text[start..end]`, or `end`.
    fn at_col(text: &str, start: usize, end: usize, col: usize) -> usize {
        text[start..end]
            .char_indices()
            .nth(col)
            .map_or(end, |(i, _)| start + i)
    }

    /// Put the cursor at byte `at`, or at the char boundary before it.
    pub fn set_cursor(&mut self, at: usize) {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        self.cursor = at;
    }

    /// The text as it shows `width` columns wide: each screen row as the
    /// byte range it holds. Lines break by column, so indentation survives;
    /// a `cursor_shown` at the end of a full row takes a row of its own.
    /// The renderer draws these rows and a click reads them back, so the
    /// two cannot disagree on where a char sits.
    pub fn rows(&self, width: usize, cursor_shown: bool) -> Vec<Range<usize>> {
        let width = width.max(1);
        let mut rows = Vec::new();
        let mut offset = 0;
        for line in self.text.split('\n') {
            let mut start = offset;
            let mut used = 0;
            for (i, c) in line.char_indices() {
                let w = cell_width(c);
                if used + w > width && used > 0 {
                    rows.push(start..offset + i);
                    start = offset + i;
                    used = 0;
                }
                used += w;
            }
            let end = offset + line.len();
            rows.push(start..end);
            if cursor_shown && self.cursor == end && used + 1 > width && used > 0 {
                rows.push(end..end);
            }
            offset = end + 1;
        }
        rows
    }

    /// The row of [`Self::rows`] the cursor shows on: the last one that
    /// holds it, as a wrapped row's end is the next row's start.
    pub fn cursor_row(rows: &[Range<usize>], cursor: usize) -> usize {
        rows.iter()
            .rposition(|r| r.start <= cursor && cursor <= r.end)
            .unwrap_or(0)
    }

    /// The byte offset drawn at `(row, col)` of [`Self::rows`]. Past a
    /// row's text it is the line's end, or the row's last char when the
    /// line wraps on; below the last row, the text's end.
    pub fn offset_at(&self, width: usize, cursor_shown: bool, row: usize, col: usize) -> usize {
        let rows = self.rows(width, cursor_shown);
        let Some(r) = rows.get(row) else {
            return self.text.len();
        };
        let mut x = 0;
        let mut last = r.start;
        for (i, c) in self.text[r.clone()].char_indices() {
            x += cell_width(c);
            if col < x {
                return r.start + i;
            }
            last = r.start + i;
        }
        let wraps_on = rows.get(row + 1).is_some_and(|next| next.start == r.end);
        match wraps_on && r.start < r.end {
            true => last,
            false => r.end,
        }
    }
}

/// Columns a char takes on screen; a tab shows as one space.
fn cell_width(c: char) -> usize {
    match c {
        '\t' => 1,
        c => c.width().unwrap_or(0),
    }
}

/// Which editor field keystrokes land in. The popup walks Name,
/// Description, Files; the task page walks Name, Description, Attachments,
/// where the card's attachments are picked and acted on rather than typed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorField {
    #[default]
    Name,
    Description,
    Files,
    Attachments,
}

/// The add/edit-task popup's state.
#[derive(Clone, Debug, Default)]
pub struct TaskEditor {
    /// One line. `#tag` and `!1`–`!4` in it set tags and priority on add.
    pub name: TextBuffer,
    /// Markdown, any number of lines.
    pub description: TextBuffer,
    pub markdown: crate::app::markdown_edit::MarkdownEdit,
    /// Paths or URLs to attach on save, one per line.
    pub files: TextBuffer,
    pub field: EditorField,
    /// The card being edited; `None` adds a new one.
    pub editing: Option<String>,
    /// Attachments the card already has, shown under the files field.
    pub attached: usize,
    /// Editing in place on the task page, not in the popup.
    pub inline: bool,
}

impl TaskEditor {
    /// A blank editor for a new card.
    pub fn new_task() -> Self {
        Self::default()
    }

    /// An editor over `t`, its cursor in `field`. A card whose name is only
    /// its description's first line opens with the name blank, so saving
    /// it untouched keeps it that way.
    pub fn edit(t: &TaskState, field: EditorField) -> Self {
        let name = t.title.as_deref().unwrap_or_default();
        Self {
            name: TextBuffer::new(name),
            description: TextBuffer::new(&t.prompt),
            markdown: Default::default(),
            files: TextBuffer::default(),
            field,
            editing: Some(t.task_id.clone()),
            attached: t.artifacts.len(),
            inline: false,
        }
    }

    /// An editor over `t` in place on the task page, cursor at the end of
    /// the description.
    pub fn inline(t: &TaskState) -> Self {
        Self {
            inline: true,
            ..Self::edit(t, EditorField::Description)
        }
    }

    /// The field after this one, wrapping.
    pub fn next_field(&mut self) {
        let last = self.last_field();
        self.field = match self.field {
            EditorField::Name => EditorField::Description,
            EditorField::Description => last,
            EditorField::Files | EditorField::Attachments => EditorField::Name,
        };
    }

    pub fn prev_field(&mut self) {
        self.field = match self.field {
            EditorField::Name => self.last_field(),
            EditorField::Description => EditorField::Name,
            EditorField::Files | EditorField::Attachments => EditorField::Description,
        };
    }

    fn last_field(&self) -> EditorField {
        match self.inline {
            true => EditorField::Attachments,
            false => EditorField::Files,
        }
    }

    /// The focused field's text. The attachments field has none: what is
    /// typed there lands in a scratch buffer nothing reads.
    pub fn buffer(&mut self) -> &mut TextBuffer {
        match self.field {
            EditorField::Name => &mut self.name,
            EditorField::Description => &mut self.description,
            EditorField::Files | EditorField::Attachments => &mut self.files,
        }
    }

    /// Shift+Enter: a new line in the description or the files list; on the
    /// name it moves on to the description, as the name is one line.
    pub fn newline(&mut self) {
        match self.field {
            EditorField::Name => self.field = EditorField::Description,
            _ => self.buffer().insert('\n'),
        }
    }

    /// A bracketed paste. One with line breaks never lands in the name: it
    /// goes to the description and takes the cursor with it.
    pub fn paste(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.field == EditorField::Attachments
            || (self.field == EditorField::Name && text.contains('\n'))
        {
            self.field = EditorField::Description;
        }
        let keep = |c: &char| !c.is_control() || matches!(c, '\n' | '\t');
        let clean: String = text.chars().filter(keep).collect();
        if self.field == EditorField::Description {
            self.markdown.checkpoint(&self.description);
        }
        self.buffer().insert_str(&clean);
    }

    /// A click on `field`, `row` rows into its [`TextBuffer::rows`] at
    /// `width`, `col` columns in: the field takes the cursor, put on the
    /// char drawn there.
    pub fn click(&mut self, field: EditorField, width: usize, row: usize, col: usize) {
        let shown = self.field == field;
        self.field = field;
        let buf = self.buffer();
        let at = buf.offset_at(width, shown, row, col);
        buf.set_cursor(at);
    }

    /// A wheel notch: the cursor moves 3 lines, as the arrow keys would,
    /// and the field scrolls after it.
    pub fn wheel(&mut self, up: bool) {
        if self.field == EditorField::Attachments {
            return;
        }
        for _ in 0..3 {
            let buf = self.buffer();
            if up {
                buf.up();
            } else {
                buf.down();
            }
        }
    }

    /// The file paths and URLs typed into the files field.
    pub fn file_lines(&self) -> Vec<String> {
        self.files
            .text()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// The editor as one Markdown file for `$EDITOR`: the name in front
    /// matter, the description as the body.
    pub fn to_markdown(&self) -> String {
        format!(
            "---\nname: {}\n---\n{}\n",
            self.name.text().trim(),
            self.description.text().trim_end()
        )
    }

    /// Take back what `$EDITOR` saved. A file without front matter is all
    /// description, and the name stays as it was.
    pub fn apply_markdown(&mut self, raw: &str) {
        let raw = raw.replace("\r\n", "\n");
        let mut body = raw.as_str();
        if let Some(rest) = raw.strip_prefix("---\n") {
            let close = rest.find("\n---\n").map(|i| (i, i + 5)).or_else(|| {
                rest.ends_with("\n---")
                    .then(|| (rest.len() - 4, rest.len()))
            });
            if let Some((end, body_at)) = close {
                for line in rest[..end].lines() {
                    if let Some(name) = line.strip_prefix("name:") {
                        self.name = TextBuffer::new(name.trim());
                    }
                }
                body = &rest[body_at..];
            }
        }
        self.markdown.checkpoint(&self.description);
        self.description = TextBuffer::new(body.trim_end());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_and_erasing_follow_the_cursor() {
        let mut b = TextBuffer::new("ac");
        b.left();
        b.insert('b');
        assert_eq!((b.text(), b.cursor()), ("abc", 2));
        b.backspace();
        assert_eq!(b.text(), "ac");
        b.delete();
        assert_eq!(b.text(), "a");
        b.backspace();
        b.backspace();
        assert_eq!(b.text(), "");
    }

    #[test]
    fn up_and_down_keep_the_column_and_clamp_to_short_lines() {
        let mut b = TextBuffer::new("hello\nhi\nworld");
        assert!(!b.down());
        assert!(b.up());
        assert_eq!(&b.text()[..b.cursor()], "hello\nhi");
        assert!(b.up());
        assert_eq!(&b.text()[..b.cursor()], "he");
        assert!(!b.up());
        assert!(b.down());
        assert!(b.down());
        assert_eq!(&b.text()[..b.cursor()], "hello\nhi\nwo");
    }

    #[test]
    fn home_and_end_stay_on_the_line() {
        let mut b = TextBuffer::new("one\ntwo");
        b.home();
        assert_eq!(b.cursor(), 4);
        b.up();
        b.end();
        assert_eq!(b.cursor(), 3);
    }

    #[test]
    fn wide_chars_move_whole() {
        let mut b = TextBuffer::new("漢字");
        b.left();
        b.insert('x');
        assert_eq!(b.text(), "漢x字");
        b.backspace();
        b.backspace();
        assert_eq!(b.text(), "字");
    }

    #[test]
    fn rows_break_by_column_and_the_end_cursor_takes_its_own_row() {
        let b = TextBuffer::new("abcd\nef");
        let text = |rows: Vec<Range<usize>>| -> Vec<String> {
            rows.into_iter().map(|r| b.text()[r].to_string()).collect()
        };
        assert_eq!(text(b.rows(2, false)), ["ab", "cd", "ef"]);
        assert_eq!(text(b.rows(2, true)), ["ab", "cd", "ef", ""]);
    }

    #[test]
    fn a_click_lands_on_the_char_drawn_there() {
        let b = TextBuffer::new("abcd\nef");
        assert_eq!(b.offset_at(2, false, 0, 1), 1);
        assert_eq!(b.offset_at(2, false, 1, 0), 2);
        // Past a wrapped row: its last char, on the row clicked.
        assert_eq!(b.offset_at(2, false, 0, 9), 1);
        // Past a line's last row: the line's end.
        assert_eq!(b.offset_at(2, false, 1, 9), 4);
        assert_eq!(b.offset_at(2, false, 9, 0), b.text().len());
        // A wide char takes both of its cells.
        let wide = TextBuffer::new("漢字");
        assert_eq!(wide.offset_at(10, false, 0, 1), 0);
        assert_eq!(wide.offset_at(10, false, 0, 2), 3);
    }

    #[test]
    fn set_cursor_stays_on_a_char_boundary() {
        let mut b = TextBuffer::new("漢字");
        b.set_cursor(1);
        assert_eq!(b.cursor(), 0);
        b.set_cursor(99);
        assert_eq!(b.cursor(), 6);
    }

    #[test]
    fn enter_on_the_name_moves_to_the_description() {
        let mut e = TaskEditor::new_task();
        e.buffer().insert_str("fix it");
        e.newline();
        assert_eq!(e.field, EditorField::Description);
        e.buffer().insert_str("a");
        e.newline();
        e.buffer().insert_str("b");
        assert_eq!(e.description.text(), "a\nb");
        assert_eq!(e.name.text(), "fix it");
    }

    #[test]
    fn a_multiline_paste_skips_the_name() {
        let mut e = TaskEditor::new_task();
        e.paste("one\r\ntwo");
        assert_eq!(e.name.text(), "");
        assert_eq!(e.description.text(), "one\ntwo");
        assert_eq!(e.field, EditorField::Description);
    }

    #[test]
    fn the_page_walks_to_attachments_and_the_popup_to_files() {
        let mut popup = TaskEditor::new_task();
        popup.next_field();
        popup.next_field();
        assert_eq!(popup.field, EditorField::Files);
        let mut page = TaskEditor {
            inline: true,
            ..TaskEditor::new_task()
        };
        page.prev_field();
        assert_eq!(page.field, EditorField::Attachments);
        page.next_field();
        assert_eq!(page.field, EditorField::Name);
    }

    #[test]
    fn a_click_moves_the_cursor_and_the_field() {
        let mut e = TaskEditor::new_task();
        e.name = TextBuffer::new("name");
        e.description = TextBuffer::new("abcd\nef");
        e.click(EditorField::Description, 2, 2, 1);
        assert_eq!(e.field, EditorField::Description);
        assert_eq!(e.description.cursor(), 6);
        e.click(EditorField::Name, 10, 0, 2);
        assert_eq!((e.field, e.name.cursor()), (EditorField::Name, 2));
    }

    #[test]
    fn markdown_round_trips_through_the_external_editor() {
        let mut e = TaskEditor::new_task();
        e.name = TextBuffer::new("Rate limiter");
        e.description = TextBuffer::new("# Plan\n\n- token bucket");
        let md = e.to_markdown();
        assert_eq!(
            md,
            "---\nname: Rate limiter\n---\n# Plan\n\n- token bucket\n"
        );

        let mut back = TaskEditor::new_task();
        back.apply_markdown(&md.replace("Rate limiter", "Limiter"));
        assert_eq!(back.name.text(), "Limiter");
        assert_eq!(back.description.text(), "# Plan\n\n- token bucket");

        // No front matter: all of it is the description.
        back.apply_markdown("just text\n");
        assert_eq!(back.name.text(), "Limiter");
        assert_eq!(back.description.text(), "just text");
    }
}
