//! The Tasks tab: the persistent board, the kanban cursor, and the state of
//! its popups.
//!
//! - `order`: column order, cursor resolution, the board filter.
//! - `lifecycle`: status transitions, priority, delete and undo.
//! - `editor`: the task editor's fields and cursor.
//! - `input`: the task editor, the tag popup and paste routing.
//! - `attach`: the task page and card attachments.
//! - `kind_picker`: the deliverable-kind picker (`T`).
//! - `assign`: spawning or resuming the agent bound to a card.

use crate::config;
use crate::fuzzy::fuzzy_match;
use crate::tasks::store::{TaskState, TaskStatus};
use crate::tasks::PersonalBoard;

mod assign;
mod attach;
mod editor;
mod input;
mod kind_picker;
mod lifecycle;
mod order;

pub use editor::{EditorField, TaskEditor, TextBuffer};
pub use kind_picker::TaskKindPickerState;
pub use lifecycle::PROCEED_PROMPT;

/// Full board column order. Planning is optional at render time (see
/// [`visible_task_columns`]); this stays the canonical set the board logic
/// and on-disk statuses are defined against. Review holds cards whose
/// session opened a pull request — a `PR:` note puts them there — so what
/// wants a reading of yours never sits among what wants an answer.
pub const TASK_COLUMNS: [TaskStatus; 5] = [
    TaskStatus::Backlog,
    TaskStatus::Planning,
    TaskStatus::Running,
    TaskStatus::Review,
    TaskStatus::Done,
];

/// Columns shown on the Tasks board, in cursor (`col`) order. The Planning
/// column is optional (`ui.show_planning_column`); when off it's dropped here
/// and its cards fold into In Progress (see [`column_statuses`]), so the
/// status stays reachable — only the dedicated column disappears.
pub fn visible_task_columns() -> Vec<TaskStatus> {
    visible_columns(config::get().ui.show_planning_column)
}

/// The board statuses one visible column renders. One status per column,
/// except In Progress absorbs Planning when the Planning column is hidden so
/// plan-ready cards still appear (and Space still approves them — the action
/// keys off the card's own status).
pub fn column_statuses(col: TaskStatus) -> Vec<TaskStatus> {
    statuses_for(col, config::get().ui.show_planning_column)
}

/// Pure core of [`visible_task_columns`], split out so the column logic is
/// testable without the global config singleton.
fn visible_columns(show_planning: bool) -> Vec<TaskStatus> {
    TASK_COLUMNS
        .into_iter()
        .filter(|s| show_planning || *s != TaskStatus::Planning)
        .collect()
}

/// Pure core of [`column_statuses`].
fn statuses_for(col: TaskStatus, show_planning: bool) -> Vec<TaskStatus> {
    if col == TaskStatus::Running && !show_planning {
        vec![TaskStatus::Planning, TaskStatus::Running]
    } else {
        vec![col]
    }
}

/// How the Tasks tab lays out its cards. `Split` is what it opens on: every
/// card in a list on the left, the selected one's page on the right, as the
/// Sessions tab docks a session; `f` moves the keyboard into the page to
/// edit the card in place. `Board` is the kanban columns. Runtime toggle
/// (`v`), in-memory only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TasksLayout {
    #[default]
    Split,
    Board,
}

pub struct TasksView {
    pub board: PersonalBoard,
    /// Most recent repository failure, consumed by `App` and shown in the
    /// status bar rather than allowing a failed write/load to look successful.
    pub persistence_error: Option<String>,
    /// Focused column (index into [`TASK_COLUMNS`]).
    pub col: usize,
    /// Row cursor within the focused column.
    pub row: usize,
    /// In-progress text for the one-line task popups: tags, attach, filter.
    pub input: String,
    /// The task editor ([`crate::app::View::TaskInput`]): add, or edit the
    /// card it names.
    pub editor: TaskEditor,
    /// Ctrl+E in the editor asked for `$EDITOR`. `bin` runs it, since only
    /// it can hand the terminal over, and clears this.
    pub external_edit: bool,
    /// Task id whose tags are being edited: set when `t` opens the tag popup
    /// ([`crate::app::View::TaskTags`]), consumed on submit, cleared on cancel.
    /// Shares the `input` buffer with the attach popup (only one is ever
    /// open at a time).
    pub tagging: Option<String>,
    /// Task id awaiting a folder pick: set when `s` opens the picker, consumed
    /// by the pick handler, cleared if the picker is cancelled.
    pub pending_assign: Option<String>,
    /// Task id whose attach input is open
    /// ([`crate::app::View::TaskAttachInput`]): set when `A` (grid) or `a`
    /// (info popup) opens it, consumed on submit, cleared on cancel. Shares
    /// the `input` buffer with the other single-line task popups.
    pub attaching: Option<String>,
    /// Whether the attach input was opened from the Task Info popup, so
    /// submit/cancel return there instead of the grid.
    pub attach_from_info: bool,
    /// Attach-input mode: true (the default on open) treats the buffer as a
    /// typed note, false as a file path or URL. Tab flips it; the buffer
    /// survives the flip so a wrong-mode start costs nothing.
    pub attach_note: bool,
    /// Selected attachment on the task page while it has the keyboard
    /// ([`crate::app::View::TaskInfo`]).
    pub info_sel: usize,
    /// The split (list and page, the default) or the kanban board.
    pub layout: TasksLayout,
    /// The split's list shows its Done section (`D`). Off by default: the
    /// list is for work in hand, and Done only grows. In-memory, like
    /// [`Self::layout`]; the board always shows Done (see
    /// [`Self::shows_done`]).
    pub show_done: bool,
    /// Frozen display order (task ids) for the live columns. The
    /// needs-input float is computed once on tab entry
    /// ([`crate::app::App::refresh_in_progress_order`]) instead of on every
    /// render: session state flips on scan ticks, and re-sorting by it would
    /// swap cards under the positional cursor. Ids no longer in the column
    /// are skipped; tasks not in the list (e.g. assigned since entry) render
    /// after it in insertion order.
    pub in_progress_order: Vec<String>,
    /// Active board filter (`/`). Empty means no filter. Applied by
    /// [`Self::matches_filter`] to every column's cards and counts; edited
    /// live in [`crate::app::View::TaskFilter`] and kept when that view
    /// closes with Enter, so the board stays narrowed until Esc clears it.
    pub filter: String,
    /// The card `x` staged for deletion behind
    /// [`crate::app::View::ConfirmDeleteTask`].
    pub pending_delete: Option<String>,
    /// Last `x`/`c` removal, one batch deep, for `u` to restore. Held in
    /// memory only — restarts forget it, but the on-disk archive
    /// (`tasks-archive.json`) still has every removed task.
    pub undo: Option<Vec<TaskState>>,
}

impl TasksView {
    pub(crate) fn new() -> Self {
        Self {
            board: PersonalBoard::default(),
            persistence_error: None,
            col: 0,
            row: 0,
            input: String::new(),
            editor: TaskEditor::default(),
            external_edit: false,
            tagging: None,
            pending_assign: None,
            attaching: None,
            attach_from_info: false,
            attach_note: true,
            info_sel: 0,
            layout: TasksLayout::default(),
            show_done: false,
            in_progress_order: Vec::new(),
            filter: String::new(),
            pending_delete: None,
            undo: None,
        }
    }

    /// Does `t` survive the active filter? An empty filter passes
    /// everything. The query fuzzy-matches the card text, or any tag as
    /// `#tag` — so a `#bug` query narrows to tagged cards without also
    /// matching arbitrary text.
    pub fn matches_filter(&self, t: &TaskState) -> bool {
        if self.filter.is_empty() {
            return true;
        }
        fuzzy_match(&self.filter, &t.name()).is_some()
            || fuzzy_match(&self.filter, &t.prompt).is_some()
            || t.tags
                .iter()
                .any(|tag| fuzzy_match(&self.filter, &format!("#{}", tag)).is_some())
    }

    /// The board earlier runs left on disk, read once at startup. A store
    /// that fails to load leaves the board empty and says why.
    pub(crate) fn load(&mut self) {
        match PersonalBoard::load_result() {
            Ok(board) => self.board = board,
            Err(e) => self.persistence_error = Some(format!("task board load failed: {e}")),
        }
    }

    /// Reload the board from disk (picks up hand edits / other instances),
    /// keeping the cursor in range if the columns shrank.
    pub fn reload(&mut self) {
        match PersonalBoard::load_result() {
            Ok(board) => {
                self.board = board;
                self.persistence_error = None;
            }
            Err(e) => self.persistence_error = Some(format!("task board reload failed: {e}")),
        }
        self.clamp_row();
    }

    pub fn record_persistence_error(&mut self, operation: &str, error: impl std::fmt::Display) {
        self.persistence_error = Some(format!("task {operation} failed: {error}"));
    }

    pub fn take_persistence_error(&mut self) -> Option<String> {
        self.persistence_error.take()
    }

    /// Whether Done cards are on screen: always on the board, in the split
    /// only after `D`.
    pub fn shows_done(&self) -> bool {
        self.layout == TasksLayout::Board || self.show_done
    }

    pub fn col_status(&self) -> TaskStatus {
        let cols = visible_task_columns();
        cols[self.col.min(cols.len() - 1)]
    }

    /// Cards under visible column `col`, after the filter — the cursor's
    /// bound, so it must count exactly what the column renders.
    pub fn column_len(&self, col: usize) -> usize {
        let cols = visible_task_columns();
        let status = cols[col.min(cols.len() - 1)];
        column_statuses(status)
            .into_iter()
            .map(|s| {
                self.board
                    .column(s)
                    .into_iter()
                    .filter(|t| self.matches_filter(t))
                    .count()
            })
            .sum()
    }

    pub fn row_down(&mut self) {
        let len = self.column_len(self.col);
        if len > 0 && self.row + 1 < len {
            self.row += 1;
        }
    }

    pub fn row_up(&mut self) {
        if self.row > 0 {
            self.row -= 1;
        }
    }

    pub fn col_right(&mut self) {
        if self.col + 1 < visible_task_columns().len() {
            self.col += 1;
            self.row = 0;
        }
    }

    pub fn col_left(&mut self) {
        if self.col > 0 {
            self.col -= 1;
            self.row = 0;
        }
    }

    /// Put the cursor on card `row` of column `col`, or the column's last
    /// card when it has fewer.
    pub fn focus(&mut self, col: usize, row: usize) {
        self.col = col.min(visible_task_columns().len() - 1);
        self.row = row;
        self.clamp_row();
    }

    /// Keep the row cursor inside the focused column after the board shrank
    /// (delete, clear-done, status move).
    pub fn clamp_row(&mut self) {
        let len = self.column_len(self.col);
        if self.row >= len {
            self.row = len.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_new_app_reads_nothing_from_disk_until_told_to() {
        crate::test_util::with_temp_home(|| {
            let mut board = PersonalBoard::load_result().unwrap();
            board.add("left by an earlier run").unwrap().unwrap();

            let mut app = crate::app::App::new();
            assert!(app.tasks.board.tasks().is_empty());

            app.load_persisted();
            assert_eq!(app.tasks.board.tasks().len(), 1);
        });
    }

    #[test]
    fn planning_shown_keeps_every_column() {
        assert_eq!(
            visible_columns(true),
            vec![
                TaskStatus::Backlog,
                TaskStatus::Planning,
                TaskStatus::Running,
                TaskStatus::Review,
                TaskStatus::Done,
            ]
        );
        // Each visible column maps to exactly its own status.
        for col in visible_columns(true) {
            assert_eq!(statuses_for(col, true), vec![col]);
        }
    }

    #[test]
    fn planning_hidden_drops_column_and_folds_into_in_progress() {
        assert_eq!(
            visible_columns(false),
            vec![
                TaskStatus::Backlog,
                TaskStatus::Running,
                TaskStatus::Review,
                TaskStatus::Done,
            ]
        );
        // In Progress now also renders Planning cards; the other columns are
        // unchanged.
        assert_eq!(
            statuses_for(TaskStatus::Running, false),
            vec![TaskStatus::Planning, TaskStatus::Running]
        );
        assert_eq!(
            statuses_for(TaskStatus::Backlog, false),
            vec![TaskStatus::Backlog]
        );
        assert_eq!(
            statuses_for(TaskStatus::Done, false),
            vec![TaskStatus::Done]
        );
    }
}
