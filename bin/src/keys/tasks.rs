use super::{typed, Typed};
use crossterm::event::KeyEvent;
#[cfg(test)]
use crossterm::event::{KeyCode, KeyModifiers};
use hal_lib::app::{App, Command, EditorField, Tab, TasksCommand, View};
use hal_lib::keymap::{self, BoardKey, EditorKey, TaskInfoKey, TextKey};

/// Map a Tasks-board or Tasks-modal-submit key onto a [`Command`]. The
/// Esc-clears-filter binding claims Esc only while a filter is set, so an
/// unfiltered board's Esc falls through. Modal character/backspace editing
/// stays in [`handle`]; only the actions and the input/tags/filter submits
/// are commands.
pub(super) fn map_tasks_command(app: &App, key: &KeyEvent) -> Option<Command> {
    use TasksCommand as T;
    let maps = app.keys.maps();
    let submit = || keymap::resolve(maps.text_input, key) == Some(TextKey::Submit);
    let cmd = match app.view {
        View::Grid if app.current_tab == Tab::Tasks => match keymap::resolve(maps.board, key)? {
            BoardKey::Do(T::ClearFilter) if app.tasks.filter.is_empty() => return None,
            BoardKey::Do(cmd) => cmd,
            // Reads the clipboard: a bin arm, see `handle`.
            BoardKey::PasteNote => return None,
        },
        View::TaskInfo if on_attachments(app) => match keymap::resolve(maps.task_info, key)? {
            TaskInfoKey::Attach => T::OpenAttachInput { from_info: true },
            TaskInfoKey::Remove => T::RemoveAttachment,
            _ => return None,
        },
        View::TaskInput
            if matches!(
                keymap::resolve(maps.task_editor, key),
                Some(EditorKey::Save | EditorKey::Close)
            ) && !(app.tasks.editor.field == EditorField::Description
                && app.tasks.editor.markdown.modal
                && !app.tasks.editor.markdown.normal
                && keymap::resolve(maps.task_editor, key) == Some(EditorKey::Close)) =>
        {
            T::SubmitInput
        }
        View::TaskTags if submit() => T::SubmitTags,
        View::TaskAttachInput if submit() => T::SubmitAttach,
        View::TaskFilter if submit() => T::ApplyFilter,
        _ => return None,
    };
    Some(Command::Tasks(cmd))
}

/// Handle the Tasks modal buffer-edit keys that stay in `bin` (typing into the
/// add/rename, tag, and filter buffers, plus their Esc/Backspace). Board
/// actions and modal submits are commands (see [`map_tasks_command`]); this
/// runs only after `map_tasks_command` returns `None`. Returns true when it
/// consumed the key.
pub(super) fn handle(app: &mut App, key: KeyEvent) -> bool {
    let maps = app.keys.maps();
    match app.view {
        View::Grid if app.current_tab == Tab::Tasks => {
            // `p`/Ctrl+V: attach the clipboard's text as a note. The
            // clipboard read stays bin-side like the copy arm below, so App
            // (and its tests) never touch the real clipboard.
            if keymap::resolve(maps.board, &key) != Some(BoardKey::PasteNote) {
                return false;
            }
            paste_note(app);
            true
        }
        View::TaskInfo if on_attachments(app) => match keymap::resolve(maps.task_info, &key) {
            Some(action) => {
                task_info(app, action);
                true
            }
            None => task_editor(app, key),
        },
        View::TaskInfo => task_editor(app, key),
        _ => edit_buffer(app, key),
    }
}

/// The delete confirmation: the same `y`/`n` as closing a session.
pub(super) fn handle_confirm_delete(app: &mut App, key: KeyEvent) {
    use hal_lib::keymap::ConfirmKey;
    match keymap::resolve(app.keys.maps().confirm_close, &key) {
        Some(ConfirmKey::Yes) => {
            app.execute(Command::Tasks(TasksCommand::ConfirmDelete));
        }
        Some(ConfirmKey::No) => app.cancel_task_delete(),
        None => {}
    }
}

/// Whether the task page has the keyboard with its cursor on the
/// attachments, where letters act instead of type.
fn on_attachments(app: &App) -> bool {
    app.tasks.editor.field == EditorField::Attachments
}

/// The task page's attachments. Attach and remove are commands (see
/// `map_tasks_command`); copy/open stay here because they need the
/// clipboard / OS opener.
fn task_info(app: &mut App, action: TaskInfoKey) {
    match action {
        TaskInfoKey::Next => app.task_info_next(),
        // Up from the first attachment goes back to the description.
        TaskInfoKey::Prev if app.tasks.info_sel == 0 => app.tasks.editor.prev_field(),
        TaskInfoKey::Prev => app.task_info_prev(),
        TaskInfoKey::CopyPath => match app.selected_task_attachment().map(|a| a.path.clone()) {
            None => app.set_status("no attachment to copy".into()),
            Some(path) => match hal_lib::clipboard::copy(&path) {
                Ok(()) => app.set_status(format!("copied: {}", path)),
                Err(e) => app.set_status(format!("copy failed: {}", e)),
            },
        },
        TaskInfoKey::Open => match app.selected_task_attachment().map(|a| a.path.clone()) {
            None => app.set_status("no attachment to open".into()),
            Some(path) => match crate::effects::open_path_detached(&path) {
                Ok(()) => app.set_status(format!("opening {}", path)),
                Err(e) => app.set_status(format!("open failed: {}", e)),
            },
        },
        TaskInfoKey::PasteNote => paste_note(app),
        TaskInfoKey::Attach | TaskInfoKey::Remove => {}
    }
}

/// Typing in the task editor, in its popup or in place on the task page.
/// Up and down leave a field from its first or last line, so the fields
/// read as one page. Enter and Esc both save and close: on the page they
/// give the keyboard back to the list.
fn task_editor(app: &mut App, key: KeyEvent) -> bool {
    use EditorKey as K;
    let on_page = app.view == View::TaskInfo;
    let action = typed(app.keys.maps().task_editor, &key);
    let editor = &mut app.tasks.editor;
    if editor.field == EditorField::Description {
        let (key, text) = match action {
            Typed::Do(k) => (Some(k), None),
            Typed::Char(c) => (None, Some(c)),
            Typed::Nothing => (None, None),
        };
        if editor.markdown.handle(&mut editor.description, key, text) {
            return true;
        }
    }
    let last = matches!(editor.field, EditorField::Files | EditorField::Attachments);
    match action {
        Typed::Do(K::Save | K::Close) if on_page => app.close_task_info(),
        Typed::Do(K::Normal | K::Undo | K::Redo | K::Link | K::Preview | K::Discard) => {}
        Typed::Do(K::External) => app.request_external_edit(),
        Typed::Do(K::NextField) => editor.next_field(),
        Typed::Do(K::PrevField) => editor.prev_field(),
        // Nothing types into the attachments table.
        _ if editor.field == EditorField::Attachments => {}
        Typed::Do(K::Newline) => editor.newline(),
        Typed::Do(K::Left) => editor.buffer().left(),
        Typed::Do(K::Right) => editor.buffer().right(),
        Typed::Do(K::Home) => editor.buffer().home(),
        Typed::Do(K::End) => editor.buffer().end(),
        Typed::Do(K::Erase) => editor.buffer().backspace(),
        Typed::Do(K::Delete) => editor.buffer().delete(),
        Typed::Do(K::Up) => {
            if !editor.buffer().up() && editor.field != EditorField::Name {
                editor.prev_field();
            }
        }
        Typed::Do(K::Down) => {
            if !editor.buffer().down() && !last {
                editor.next_field();
            }
        }
        Typed::Do(K::PageUp) => {
            for _ in 0..10 {
                editor.buffer().up();
            }
        }
        Typed::Do(K::PageDown) => {
            for _ in 0..10 {
                editor.buffer().down();
            }
        }
        Typed::Char(c) => editor.buffer().insert(c),
        // The popup's save and close are a command (see `map_tasks_command`).
        Typed::Do(K::Save | K::Close) | Typed::Nothing => return false,
    }
    true
}

/// Typing into the tag, attach and filter buffers, and the task editor.
fn edit_buffer(app: &mut App, key: KeyEvent) -> bool {
    use TextKey as K;
    if app.view == View::TaskInput {
        return task_editor(app, key);
    }
    let key = typed(app.keys.maps().text_input, &key);
    match (&app.view, key) {
        (View::TaskTags, Typed::Do(K::Cancel)) => app.close_task_tags(),
        (View::TaskTags, Typed::Do(K::Erase)) => {
            app.tasks.input.pop();
        }
        (View::TaskTags, Typed::Char(c)) => app.tasks.input.push(c),
        (View::TaskAttachInput, Typed::Do(K::Cancel)) => app.close_task_attach(),
        (View::TaskAttachInput, Typed::Do(K::Switch)) => app.toggle_task_attach_mode(),
        (View::TaskAttachInput, Typed::Do(K::Erase)) => {
            app.tasks.input.pop();
        }
        (View::TaskAttachInput, Typed::Char(c)) => app.tasks.input.push(c),
        (View::TaskFilter, Typed::Do(K::Cancel)) => app.clear_task_filter(),
        (View::TaskFilter, Typed::Do(K::Erase)) => app.task_filter_pop(),
        (View::TaskFilter, Typed::Char(c)) => app.task_filter_push(c),
        _ => return false,
    }
    true
}

/// Ctrl+E in the task or note editor: write the editor out as Markdown, hand the
/// terminal to `$VISUAL`/`$EDITOR`, and read what it saved back into the
/// editor, which stays open until the user saves. The key handler runs
/// on the input loop's own task, so nothing else reads the terminal while
/// the editor has it.
pub(crate) fn run_external_editor(app: &mut App, terminal: &mut crate::term::Term) {
    let note = std::mem::take(&mut app.notes.external_edit);
    app.tasks.external_edit = false;
    let markdown = if note {
        app.notes.external_text().unwrap_or_default().to_string()
    } else {
        app.tasks.editor.to_markdown()
    };
    // Personal Markdown must not go to a predictable, world-readable file.
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = match builder.prefix("hal-editor-").tempdir() {
        Ok(dir) => dir,
        Err(err) => {
            app.set_error(format!("editor: {err}"));
            return;
        }
    };
    let path = dir.path().join(if note { "note.md" } else { "task.md" });
    if let Err(e) = std::fs::write(&path, markdown) {
        app.set_status(format!("editor: write {}: {}", path.display(), e));
        return;
    }
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .ok()
        .filter(|e| !e.trim().is_empty())
        .unwrap_or_else(|| if cfg!(windows) { "notepad" } else { "vi" }.into());
    let mut words = editor.split_whitespace();
    let program = words.next().unwrap_or("vi").to_string();
    let args: Vec<String> = words.map(str::to_string).collect();
    let wants_mouse = app.wants_mouse();
    let ran = crate::term::outside(terminal, wants_mouse, || {
        std::process::Command::new(&program)
            .args(&args)
            .arg(&path)
            .status()
    });
    match ran {
        Ok(Ok(status)) if status.success() => match std::fs::read_to_string(&path) {
            Ok(text) if note => app.notes.apply_external(&text),
            Ok(text) => {
                app.tasks.editor.apply_markdown(&text);
                app.set_status("back from the editor: enter saves".into());
            }
            Err(e) => app.set_status(format!("editor: read back: {}", e)),
        },
        Ok(Ok(status)) => app.set_status(format!(
            "{} exited with {}: kept the popup as it was",
            program, status
        )),
        Ok(Err(e)) => app.set_status(format!("could not run {}: {}", program, e)),
        Err(e) => app.set_status(format!("terminal: {}", e)),
    }
}

/// Read the host clipboard and attach its text to the focused card as a
/// `note` attachment. All failure modes land in the status bar.
fn paste_note(app: &mut App) {
    match hal_lib::clipboard::paste() {
        Ok(text) => match app.attach_text_to_selected(&text) {
            Some(msg) => app.set_status(msg),
            None => app.set_status("no task focused".into()),
        },
        Err(e) => app.set_status(format!("clipboard read failed: {}", e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::map_command;
    use hal_lib::app::GlobalCommand;
    use hal_lib::keymap::Scheme;

    fn press(app: &App, key: KeyCode) -> Option<Command> {
        map_command(app, &KeyEvent::from(key))
    }

    fn on_board(scheme: Scheme) -> App {
        let mut app = App::new();
        app.keys = scheme;
        app.current_tab = Tab::Tasks;
        app
    }

    // The board's keys run ahead of the global ones; `J`/`K` cycle tabs
    // everywhere and must come through.
    #[test]
    fn vim_board_keeps_the_tab_cycle_and_its_letters() {
        let app = on_board(Scheme::Vim);
        for c in ['J', 'K'] {
            assert!(matches!(
                press(&app, KeyCode::Char(c)),
                Some(Command::Global(GlobalCommand::CycleTab { .. }))
            ));
        }
        assert_eq!(
            press(&app, KeyCode::Char('T')),
            Some(Command::Tasks(TasksCommand::OpenKindPicker))
        );
        assert_eq!(
            press(&app, KeyCode::Char('j')),
            Some(Command::Tasks(TasksCommand::NavDown))
        );
    }

    #[test]
    fn ide_board_moves_with_arrows_and_ignores_hjkl() {
        let app = on_board(Scheme::Ide);
        assert_eq!(
            press(&app, KeyCode::Down),
            Some(Command::Tasks(TasksCommand::NavDown))
        );
        assert_eq!(
            map_command(&app, &KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT)),
            Some(Command::Tasks(TasksCommand::MoveTaskRight))
        );
        assert_eq!(
            map_command(
                &app,
                &KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL)
            ),
            Some(Command::Tasks(TasksCommand::OpenAddInput))
        );
        for c in ['h', 'j', 'k', 'l', 'J', 'K'] {
            assert_eq!(press(&app, KeyCode::Char(c)), None, "{} is a Vim key", c);
        }
    }

    // Esc belongs to the board only while there is a filter to clear.
    #[test]
    fn esc_clears_a_filter_and_is_otherwise_free() {
        let mut app = on_board(Scheme::Ide);
        assert_eq!(press(&app, KeyCode::Esc), None);
        app.tasks.filter = "bug".into();
        assert_eq!(
            press(&app, KeyCode::Esc),
            Some(Command::Tasks(TasksCommand::ClearFilter))
        );
    }

    #[test]
    fn task_markdown_supports_modal_edits_without_closing_the_popup() {
        let mut app = on_board(Scheme::Vim);
        app.enter_task_input();
        app.tasks.editor.field = EditorField::Description;
        app.paste_into_input("你好 world");
        assert!(handle(
            &mut app,
            KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL)
        ));
        for c in "0cwHello".chars() {
            assert!(handle(&mut app, KeyEvent::from(KeyCode::Char(c))));
        }
        assert_eq!(app.tasks.editor.description.text(), "Hello world");
        assert_eq!(press(&app, KeyCode::Esc), None);
        handle(&mut app, KeyEvent::from(KeyCode::Esc));
        assert!(app.tasks.editor.markdown.normal);
        assert_eq!(
            press(&app, KeyCode::Esc),
            Some(Command::Tasks(TasksCommand::SubmitInput))
        );
    }

    #[test]
    fn notes_prompt_takes_global_keys_as_text() {
        let mut app = on_board(Scheme::Vim);
        app.current_tab = Tab::Notes;
        app.notes_key(KeyEvent::from(KeyCode::Char('n')));
        assert!(app.types_text());
        for code in [
            KeyCode::Char('q'),
            KeyCode::Char(','),
            KeyCode::Char('K'),
            KeyCode::Tab,
        ] {
            assert_eq!(press(&app, code), None);
        }
    }

    // Esc in the editor popup saves like Ctrl+S: a typed task is never
    // thrown away by a stray Esc.
    #[test]
    fn esc_in_the_editor_popup_saves() {
        for scheme in [Scheme::Ide, Scheme::Vim] {
            let mut app = on_board(scheme);
            app.view = View::TaskInput;
            for key in [KeyCode::Esc, KeyCode::F(1)] {
                assert_eq!(
                    press(&app, key),
                    Some(Command::Tasks(TasksCommand::SubmitInput))
                );
            }
        }
    }

    #[test]
    fn stray_j_under_ide_is_told_where_vim_keys_went() {
        let mut app = on_board(Scheme::Ide);
        assert!(crate::keys::is_stray_vim_key(
            &app,
            &KeyEvent::from(KeyCode::Char('j'))
        ));
        app.keys = Scheme::Vim;
        assert!(!crate::keys::is_stray_vim_key(
            &app,
            &KeyEvent::from(KeyCode::Char('j'))
        ));
    }
}
