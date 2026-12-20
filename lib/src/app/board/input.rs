//! The task editor, the tag popup, and bracketed-paste routing into them.

use super::{EditorField, TaskEditor};
use crate::app::{App, View};

impl App {
    /// Open the editor on a new card.
    pub fn enter_task_input(&mut self) {
        self.tasks.editor = TaskEditor::new_task();
        self.render.task_editor_scroll = 0;
        self.view = View::TaskInput;
    }

    /// `e` (description) or `r` (name) on a focused card: open the editor
    /// over it. Saving changes it in place: id, status and any agent
    /// binding survive. Returns false when no task is focused.
    pub fn enter_task_edit(&mut self, field: EditorField) -> bool {
        let Some(t) = self.selected_board_task() else {
            return false;
        };
        self.tasks.editor = TaskEditor::edit(t, field);
        self.render.task_editor_scroll = 0;
        self.view = View::TaskInput;
        true
    }

    /// `r`: the editor with the cursor on the name.
    pub fn enter_task_rename(&mut self) -> bool {
        self.enter_task_edit(EditorField::Name)
    }

    /// Ctrl+E: hand the editor's text to `$EDITOR` (see
    /// [`super::TasksView::external_edit`]).
    pub fn request_external_edit(&mut self) {
        self.tasks.external_edit = true;
    }

    /// Commit the editor. A new card lands in To-Do with the cursor on it;
    /// an edited one changes in place. The name runs through the quick
    /// syntax on add ([`crate::tasks::parse_quick_add`]): `#tag` and
    /// `!1`–`!4` set tags and priority. Each line of the files field is
    /// attached. Returns false when nothing changed.
    pub fn submit_task_input(&mut self) -> bool {
        let editor = std::mem::take(&mut self.tasks.editor);
        self.view = View::Grid;
        let files = editor.file_lines();
        let (id, changed) = match editor.editing.as_deref() {
            Some(id) => {
                let edited =
                    self.tasks
                        .board
                        .edit(id, editor.name.text(), editor.description.text());
                match edited {
                    Ok(changed) => (id.to_string(), changed),
                    Err(e) => {
                        self.tasks.record_persistence_error("edit", e);
                        return false;
                    }
                }
            }
            None => {
                let quick = crate::tasks::parse_quick_add(editor.name.text());
                let added = self.tasks.board.add_named(
                    &quick.text,
                    editor.description.text(),
                    quick.tags,
                    quick.priority.unwrap_or_default(),
                );
                match added {
                    Ok(Some(id)) => (id, true),
                    Ok(None) => return false,
                    Err(e) => {
                        self.tasks.record_persistence_error("add", e);
                        return false;
                    }
                }
            }
        };
        let attached = self.attach_task_files(&id, &files);
        self.focus_task(&id);
        changed || attached
    }

    /// Attach each path or URL from the editor's files field. A line that
    /// fails is reported and the rest still go. Returns whether any landed.
    fn attach_task_files(&mut self, id: &str, files: &[String]) -> bool {
        let mut any = false;
        for raw in files {
            match crate::ops::task::task_artifact_add(id, raw, None, None, false) {
                Ok(state) => {
                    self.tasks.board.adopt(state);
                    any = true;
                }
                Err(e) => self
                    .tasks
                    .record_persistence_error(&format!("attach {}", raw), e),
            }
        }
        any
    }

    /// `t` on a focused task: open the inline tag editor prefilled with the
    /// task's current tags (space-separated). Returns false when no task is
    /// focused.
    pub fn enter_task_tags(&mut self) -> bool {
        let Some(t) = self.selected_board_task() else {
            return false;
        };
        let (id, prefill) = (t.task_id.clone(), t.tags.join(" "));
        self.tasks.tagging = Some(id);
        self.tasks.input = prefill;
        self.view = View::TaskTags;
        true
    }

    pub fn close_task_tags(&mut self) {
        self.tasks.input.clear();
        self.tasks.tagging = None;
        self.view = View::Grid;
    }

    /// Commit the tag editor: parse the buffer into the normalized tag set and
    /// replace the task's tags (an empty buffer clears them). The cursor
    /// follows the card by id — tags don't reorder columns, but this keeps the
    /// same focus contract as the other task mutations. Returns false when no
    /// task was being edited.
    pub fn submit_task_tags(&mut self) -> bool {
        let text = std::mem::take(&mut self.tasks.input);
        self.view = View::Grid;
        let Some(id) = self.tasks.tagging.take() else {
            return false;
        };
        if let Err(e) = self
            .tasks
            .board
            .set_tags(&id, crate::tasks::parse_tags(&text))
        {
            self.tasks.record_persistence_error("tag update", e);
            return false;
        }
        self.focus_task(&id);
        true
    }

    /// Route a bracketed-paste burst into whichever task input is active.
    /// The editor keeps line breaks (see [`TaskEditor::paste`]); the
    /// one-line popups (tags, attach) fold them into spaces and drop other
    /// control characters. Returns false when the active view has no such
    /// input, so the caller ignores the paste like before.
    pub fn paste_into_input(&mut self, text: &str) -> bool {
        if self.view == View::Grid && self.current_tab == crate::app::Tab::Notes {
            return self.notes.paste(text);
        }
        if let (View::Settings, Some(buf)) = (&self.view, self.settings.editing.as_mut()) {
            buf.extend(text.chars().filter(|c| !c.is_control()));
            return true;
        }
        match self.view {
            View::TaskInput | View::TaskInfo => {
                self.tasks.editor.paste(text);
                return true;
            }
            View::TaskTags | View::TaskAttachInput => {}
            _ => return false,
        }
        for ch in text.chars() {
            if ch == '\n' || ch == '\r' {
                self.tasks.input.push(' ');
            } else if !ch.is_control() {
                self.tasks.input.push(ch);
            }
        }
        true
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::app::TextBuffer;
    use crate::tasks::store::{TaskPriority, TaskStatus};
    use crate::test_util::with_temp_home;

    fn type_into(app: &mut App, name: &str, description: &str) {
        app.tasks.editor.name = TextBuffer::new(name);
        app.tasks.editor.description = TextBuffer::new(description);
    }

    #[test]
    fn a_name_and_a_description_make_one_card() {
        with_temp_home(|| {
            let mut app = App::new();
            app.enter_task_input();
            type_into(&mut app, "Rate limiter #api !1", "# Plan\n\n- token bucket");
            assert!(app.submit_task_input());
            let t = app.selected_board_task().unwrap();
            assert_eq!(t.title.as_deref(), Some("Rate limiter"));
            assert_eq!(t.prompt, "# Plan\n\n- token bucket");
            assert_eq!(t.tags, vec!["api"]);
            assert_eq!(t.priority, TaskPriority::P1);
            assert_eq!(app.view, View::Grid);
        });
    }

    #[test]
    fn a_name_alone_is_the_description() {
        with_temp_home(|| {
            let mut app = App::new();
            app.enter_task_input();
            type_into(&mut app, "fix the parser #bug", "");
            assert!(app.submit_task_input());
            let t = app.selected_board_task().unwrap();
            assert_eq!(
                (t.title.as_deref(), t.prompt.as_str()),
                (None, "fix the parser")
            );
        });
    }

    #[test]
    fn syntax_only_input_adds_nothing() {
        with_temp_home(|| {
            let mut app = App::new();
            app.enter_task_input();
            type_into(&mut app, "#bug !1", "  \n");
            assert!(!app.submit_task_input());
            assert!(app.tasks.board.tasks().is_empty());
        });
    }

    #[test]
    fn editing_keeps_status_binding_and_literal_hashes() {
        with_temp_home(|| {
            let mut app = App::new();
            assert!(!app.enter_task_rename(), "nothing focused");
            let id = app.tasks.board.add("t").unwrap().unwrap();
            app.tasks
                .board
                .assign(&id, "/tmp/proj", "claude", "mux-1")
                .unwrap();
            app.focus_task(&id);
            assert!(app.enter_task_edit(EditorField::Description));
            assert_eq!(app.tasks.editor.name.text(), "");
            assert_eq!(app.tasks.editor.description.text(), "t");
            type_into(&mut app, "Named #hash", "longer\nplan");
            assert!(app.submit_task_input());
            let t = app.tasks.board.get(&id).unwrap();
            assert_eq!(t.title.as_deref(), Some("Named #hash"));
            assert_eq!(t.prompt, "longer\nplan");
            assert_eq!(t.status, TaskStatus::Planning);
            assert_eq!(t.tmux.as_deref(), Some("mux-1"));

            // Blank both: refuse rather than wipe the card.
            assert!(app.enter_task_rename());
            type_into(&mut app, " ", " ");
            assert!(!app.submit_task_input());
            assert_eq!(app.tasks.board.get(&id).unwrap().prompt, "longer\nplan");
        });
    }

    #[test]
    fn files_lines_are_attached_on_save() {
        with_temp_home(|| {
            let mut app = App::new();
            app.enter_task_input();
            type_into(&mut app, "with links", "");
            app.tasks.editor.files =
                TextBuffer::new("https://example.com/a\n\nhttps://example.com/b\n");
            assert!(app.submit_task_input());
            let t = app.selected_board_task().unwrap();
            let paths: Vec<_> = t.artifacts.iter().map(|a| a.path.as_str()).collect();
            assert_eq!(paths, ["https://example.com/a", "https://example.com/b"]);
        });
    }

    #[test]
    fn a_multiline_paste_lands_in_the_description() {
        with_temp_home(|| {
            let mut app = App::new();
            app.enter_task_input();
            app.tasks.editor.name = TextBuffer::new("fix the parser");
            assert!(app.paste_into_input("line one\r\nline two"));
            assert_eq!(app.tasks.editor.name.text(), "fix the parser");
            assert_eq!(app.tasks.editor.description.text(), "line one\nline two");
            assert_eq!(app.tasks.editor.field, EditorField::Description);
        });
    }

    // The page edits in place: a paste lands at the cursor, as in the popup.
    #[test]
    fn a_paste_on_the_task_page_lands_at_the_cursor() {
        with_temp_home(|| {
            let mut app = App::new();
            let id = app.tasks.board.add("plain").unwrap().unwrap();
            app.focus_task(&id);
            assert!(app.enter_task_info());
            app.tasks.editor.description = TextBuffer::new("ab");
            app.tasks.editor.description.left();
            assert!(app.paste_into_input("x\ny"));
            assert_eq!(app.tasks.editor.description.text(), "ax\nyb");
        });
    }

    #[test]
    fn the_tag_popup_still_flattens_a_multiline_paste() {
        with_temp_home(|| {
            let mut app = App::new();
            let id = app.tasks.board.add("plain").unwrap().unwrap();
            app.focus_task(&id);
            assert!(app.enter_task_tags());
            app.tasks.input.clear();
            assert!(app.paste_into_input("one\ntwo"));
            assert_eq!(app.tasks.input, "one two");
        });
    }
}
