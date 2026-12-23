//! The mouse on any tab with nothing over it: a left click on the tab strip
//! opens that tab, one on a sidebar, list or board puts the cursor on what
//! it lands on, and one on a sidebar-and-page tab's page gives the page the
//! keyboard. The wheel moves the cursor as the arrow keys would, or scrolls
//! the page under the pointer. A pane with the keyboard takes every other
//! event. In the task editor, popup or page, a click puts the text cursor
//! where it lands; on the task page, one on the list or the tab strip
//! saves the page and hands the keyboard back, as Esc does.

use super::{App, Command, Effect, GlobalCommand, HarnessCommand, InboxCommand};
use super::{SessionsCommand, SessionsLayout, Tab, TasksCommand, TasksLayout, View};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;

impl App {
    /// Whether the hub wants the terminal's mouse: while a tab is on screen
    /// with nothing over it, or a pane is. Without capture the terminal
    /// turns the wheel into arrow keys, and over the dock those would move
    /// the list's cursor.
    pub fn wants_mouse(&self) -> bool {
        self.tab_on_screen() || matches!(self.view, View::TaskInput | View::TmuxPane)
    }

    /// Whether the tab's body is on screen with nothing over it: the dock,
    /// the Agents page and the task page are drawn inside it; every other
    /// view is a popup or an editor.
    fn tab_on_screen(&self) -> bool {
        matches!(
            self.view,
            View::Grid | View::Dock | View::AgentDetail | View::TaskInfo
        )
    }

    fn split_on_screen(&self) -> bool {
        match self.current_tab {
            Tab::Sessions => self.sessions.layout == SessionsLayout::Split,
            Tab::Tasks => self.tasks.layout == TasksLayout::Split,
            Tab::Agents | Tab::Inbox | Tab::Resources => true,
            Tab::Notes | Tab::Metrics => false,
        }
    }

    /// Whether the keyboard is on the page rather than the list.
    fn page_has_keyboard(&self) -> bool {
        matches!(self.view, View::Dock | View::AgentDetail | View::TaskInfo)
    }

    /// Route a captured mouse event. A click that opens a tab, moves the
    /// focus or the cursor goes no further; one inside the pane or the task
    /// page that already has the keyboard does. The dock's pane takes the
    /// wheel over it even without the keyboard.
    pub fn mouse(&mut self, ev: MouseEvent) -> Vec<Effect> {
        if self.view == View::Grid && self.current_tab == Tab::Notes {
            match self.notes.mouse(ev, self.clicked_tab(ev).is_some()) {
                Ok(true) => return Vec::new(),
                Ok(false) => {}
                Err(e) => {
                    self.set_error(format!("Notes: {e}"));
                    return Vec::new();
                }
            }
        }
        if self.view == View::TaskInput {
            self.editor_mouse(ev);
            return Vec::new();
        }
        if let Some(tab) = self.clicked_tab(ev) {
            return self.open_tab(tab);
        }
        if self.click_moves_focus(ev) || self.click_moves_cursor(ev) {
            return Vec::new();
        }
        if self.view == View::TaskInfo {
            self.editor_mouse(ev);
            return Vec::new();
        }
        if let Some(pane) = self.focused_pane() {
            pane.send_mouse(ev);
            return Vec::new();
        }
        let up = match ev.kind {
            MouseEventKind::ScrollUp => true,
            MouseEventKind::ScrollDown => false,
            _ => return Vec::new(),
        };
        if self.view == View::Grid && self.current_tab == Tab::Sessions {
            if let Some(pane) = self.sessions.dock.pane_mut() {
                if pane.covers(ev.column, ev.row) {
                    pane.send_mouse(ev);
                    return Vec::new();
                }
            }
        }
        // Metrics moves its cursor outside the command layer.
        if self.view == View::Grid && self.current_tab == Tab::Metrics {
            if up {
                self.metrics_nav_up();
            } else {
                self.metrics_nav_down();
            }
            return Vec::new();
        }
        let on_page = self.split_on_screen()
            && self
                .render
                .split
                .page
                .contains(Position::new(ev.column, ev.row));
        // So does Resources.
        if self.view == View::Grid && self.current_tab == Tab::Resources {
            match on_page {
                true => self.resources.scroll_page(up),
                false => self.resources.nav(either(up, -1, 1)),
            }
            return Vec::new();
        }
        match self.wheel_command(up, on_page) {
            Some(cmd) => self.execute(cmd),
            None => Vec::new(),
        }
    }

    /// The task editor: a click puts the cursor on the char it lands on, in
    /// whichever field that is; a drag moves it within the field; the wheel
    /// moves it as the arrow keys would.
    fn editor_mouse(&mut self, ev: MouseEvent) {
        let editor = &mut self.tasks.editor;
        let drag = match ev.kind {
            MouseEventKind::Down(MouseButton::Left) => false,
            MouseEventKind::Drag(MouseButton::Left) => true,
            MouseEventKind::ScrollUp => return editor.wheel(true),
            MouseEventKind::ScrollDown => return editor.wheel(false),
            _ => return,
        };
        let Some((area, (field, top))) = self.render.task_fields.hit(ev.column, ev.row) else {
            return;
        };
        if drag && field != editor.field {
            return;
        }
        let row = top + usize::from(ev.row - area.y);
        let col = usize::from(ev.column - area.x);
        editor.click(field, area.width.into(), row, col);
    }

    /// The tab a left click on the strip lands on.
    fn clicked_tab(&self, ev: MouseEvent) -> Option<Tab> {
        let clicked = ev.kind == MouseEventKind::Down(MouseButton::Left);
        if !clicked || !self.tab_on_screen() {
            return None;
        }
        self.render.tabs.at(ev.column, ev.row)
    }

    /// Open `tab` with the keyboard on its list: a page that has the
    /// keyboard gives it back first, as `F1` would.
    fn open_tab(&mut self, tab: Tab) -> Vec<Effect> {
        if tab == self.current_tab {
            return Vec::new();
        }
        if self.page_has_keyboard() {
            self.focus_list(None);
        }
        self.execute(Command::Global(GlobalCommand::SetTab(tab)))
    }

    /// A wheel notch: the list's cursor moves, as its arrow keys would, or
    /// the page under the pointer scrolls.
    fn wheel_command(&self, up: bool, on_page: bool) -> Option<Command> {
        use HarnessCommand as H;
        use InboxCommand as I;
        use SessionsCommand as S;
        use TasksCommand as T;
        Some(match (self.current_tab, &self.view, on_page) {
            (Tab::Sessions, View::Grid, _) => Command::Sessions(either(up, S::NavUp, S::NavDown)),
            (Tab::Tasks, View::Grid, _) => Command::Tasks(either(up, T::NavUp, T::NavDown)),
            (Tab::Agents, View::Grid | View::AgentDetail, false) => {
                Command::Harness(either(up, H::NavUp, H::NavDown))
            }
            (Tab::Agents, View::Grid | View::AgentDetail, true) => {
                Command::Harness(either(up, H::DetailUp, H::DetailDown))
            }
            (Tab::Inbox, View::Grid, false) => Command::Inbox(either(up, I::NavUp, I::NavDown)),
            (Tab::Inbox, View::Grid, true) => Command::Inbox(either(up, I::PageUp, I::PageDown)),
            _ => return None,
        })
    }

    /// A left click on the sidebar gives the list the keyboard, with the
    /// cursor on the item clicked; on the page, the page takes it.
    fn click_moves_focus(&mut self, ev: MouseEvent) -> bool {
        let clicked = ev.kind == MouseEventKind::Down(MouseButton::Left);
        if !clicked || !self.tab_on_screen() || !self.split_on_screen() {
            return false;
        }
        let at = Position::new(ev.column, ev.row);
        let split = &self.render.split;
        if split.sidebar.contains(at) {
            let item = split.item_at(ev.column, ev.row);
            self.focus_list(item);
            return true;
        }
        split.page.contains(at) && !self.page_has_keyboard() && self.focus_page()
    }

    /// A left click on a board card or on a session's row or card in the
    /// List and Cards layouts puts the cursor on it; one on a column's
    /// empty space moves the cursor to that column. On Resources it picks the
    /// window whose chip it hit.
    fn click_moves_cursor(&mut self, ev: MouseEvent) -> bool {
        let clicked = ev.kind == MouseEventKind::Down(MouseButton::Left);
        if !clicked || self.view != View::Grid {
            return false;
        }
        let (x, y) = (ev.column, ev.row);
        let render = &self.render;
        match self.current_tab {
            Tab::Tasks => {
                if let Some((col, row)) = render.task_cards.at(x, y) {
                    self.tasks.focus(col, row);
                    return true;
                }
                let col = render.task_columns.at(x, y);
                if let Some(col) = col.filter(|col| *col != self.tasks.col) {
                    self.tasks.focus(col, 0);
                }
                col.is_some()
            }
            Tab::Sessions => {
                let session = render.sessions.at(x, y);
                if let Some((group, index)) = session {
                    self.sessions.sel_group = group;
                    self.sessions.sel_in_group = index;
                }
                session.is_some()
            }
            Tab::Resources => {
                let window = render.resource_windows.at(x, y);
                if let Some(window) = window {
                    self.resources.window = window;
                }
                window.is_some()
            }
            Tab::Notes | Tab::Agents | Tab::Inbox | Tab::Metrics => false,
        }
    }

    fn focus_list(&mut self, item: Option<(usize, usize)>) {
        match self.current_tab {
            Tab::Sessions => {
                if let Some((group, index)) = item {
                    self.sessions.sel_group = group;
                    self.sessions.sel_in_group = index;
                }
                self.leave_dock();
            }
            Tab::Agents => {
                if let Some((_, index)) = item {
                    let was = self.harness.selected;
                    self.harness.select(index);
                    if self.harness.selected != was {
                        self.render.agent_detail_scroll = 0;
                    }
                }
                self.execute(Command::Harness(HarnessCommand::CloseDetail));
            }
            Tab::Inbox => {
                if let Some((_, index)) = item {
                    self.inbox.select(index);
                }
            }
            Tab::Tasks => {
                if self.view == View::TaskInfo {
                    self.close_task_info();
                }
                if let Some((col, row)) = item {
                    self.tasks.focus(col, row);
                }
            }
            Tab::Resources => {
                if let Some((_, index)) = item {
                    self.resources.select(index);
                }
            }
            Tab::Notes | Tab::Metrics => {}
        }
    }

    fn focus_page(&mut self) -> bool {
        match self.current_tab {
            Tab::Sessions => self.focus_dock(),
            Tab::Agents => {
                self.execute(Command::Harness(HarnessCommand::OpenDetail));
                true
            }
            Tab::Tasks => self.enter_task_info(),
            Tab::Inbox | Tab::Notes | Tab::Resources | Tab::Metrics => false,
        }
    }
}

/// The wheel's way: `up` or `down`.
fn either<T>(up: bool, up_cmd: T, down_cmd: T) -> T {
    if up {
        up_cmd
    } else {
        down_cmd
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::app::test_support::fake_session;
    use crate::harness::{AgentSnapshot, AgentState};
    use crate::models::SessionState;
    use crossterm::event::KeyModifiers;

    fn wheel(kind: MouseEventKind) -> MouseEvent {
        MouseEvent {
            kind,
            column: 1,
            row: 1,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn click(column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    /// Two sessions in the sidebar, rows 1 and 2 under the project's header,
    /// and the dock to the right of column 32.
    fn split_app() -> App {
        let mut app = App::new();
        app.update_sessions(vec![
            fake_session("hal-a", SessionState::Idle),
            fake_session("hal-b", SessionState::Idle),
        ]);
        app.render.split = crate::app::SplitAreas {
            sidebar: ratatui::layout::Rect::new(0, 0, 32, 10),
            page: ratatui::layout::Rect::new(33, 0, 80, 10),
            rows: vec![None, Some((0, 0)), Some((0, 1))],
        };
        app
    }

    // The List layout takes the mouse too; the wheel over it moves the
    // cursor, as its arrow keys would.
    #[test]
    fn the_wheel_over_the_list_moves_the_cursor() {
        let mut app = App::new();
        app.update_sessions(vec![
            fake_session("hal-a", SessionState::Idle),
            fake_session("hal-b", SessionState::Idle),
        ]);
        app.sessions.layout = SessionsLayout::List;
        assert!(app.wants_mouse());

        app.mouse(wheel(MouseEventKind::ScrollDown));
        assert_eq!(app.sessions.sel_in_group, 1);
        app.mouse(wheel(MouseEventKind::ScrollUp));
        assert_eq!(app.sessions.sel_in_group, 0);
    }

    // Split takes the mouse even with no pane in the dock, so a click on
    // another session still lands.
    #[test]
    fn split_takes_the_mouse_without_a_pane() {
        assert!(split_app().wants_mouse());
    }

    // A click on a sidebar row moves the cursor there and the keyboard back
    // to the list; a click on a header only does the latter.
    #[test]
    fn a_click_on_the_sidebar_focuses_the_list_on_that_session() {
        let mut app = split_app();
        app.view = View::Dock;

        app.mouse(click(3, 2));
        assert_eq!(app.view, View::Grid);
        assert_eq!(app.sessions.sel_in_group, 1);

        app.view = View::Dock;
        app.mouse(click(3, 0));
        assert_eq!(app.view, View::Grid);
        assert_eq!(app.sessions.sel_in_group, 1);
    }

    #[test]
    fn a_click_on_the_dock_focuses_it() {
        let mut app = split_app();

        app.mouse(click(50, 5));
        assert_eq!(app.view, View::Dock);
    }

    // A popup over the list keeps the wheel off the cursor.
    #[test]
    fn the_wheel_leaves_the_cursor_alone_under_a_popup() {
        let mut app = App::new();
        app.update_sessions(vec![
            fake_session("hal-a", SessionState::Idle),
            fake_session("hal-b", SessionState::Idle),
        ]);
        app.view = View::RenameSession;

        app.mouse(wheel(MouseEventKind::ScrollDown));
        assert_eq!(app.sessions.sel_in_group, 0);
        assert!(!app.wants_mouse());
    }

    fn agent(name: &str) -> AgentSnapshot {
        let dir = std::path::Path::new("/tmp/agents").join(name);
        AgentSnapshot {
            name: name.into(),
            spec: crate::harness::spec::parse(&dir, "[prompt]\ninstruction = \"go\""),
            dir,
            state: AgentState::default(),
            notes: Vec::new(),
            events: Vec::new(),
            inbox_pending: 0,
        }
    }

    // On the Agents tab a click on a row selects that agent and gives the
    // list the keyboard; a click on the page gives the page the keyboard.
    #[test]
    fn a_click_moves_the_focus_on_the_agents_tab() {
        let mut app = App::new();
        app.current_tab = Tab::Agents;
        app.harness.update(vec![agent("a"), agent("b")]);
        app.render.split = crate::app::SplitAreas {
            sidebar: ratatui::layout::Rect::new(0, 0, 32, 10),
            page: ratatui::layout::Rect::new(33, 0, 80, 10),
            rows: vec![Some((0, 0)), Some((0, 1))],
        };
        assert!(app.wants_mouse());

        app.mouse(click(50, 5));
        assert_eq!(app.view, View::AgentDetail);

        app.mouse(click(3, 1));
        assert_eq!(app.view, View::Grid);
        assert_eq!(app.harness.selected, 1);
    }

    fn rect(x: u16, y: u16, width: u16, height: u16) -> ratatui::layout::Rect {
        ratatui::layout::Rect::new(x, y, width, height)
    }

    // A click on a tab opens it, with the keyboard on its list even when
    // the dock had it; landing on Metrics asks for its scan.
    #[test]
    fn a_click_on_a_tab_opens_it() {
        crate::test_util::with_temp_home(|| {
            let mut app = split_app();
            app.view = View::Dock;
            app.render.tabs.push(rect(2, 2, 10, 2), Tab::Tasks);
            app.render.tabs.push(rect(12, 2, 10, 2), Tab::Metrics);

            assert!(app.mouse(click(5, 3)).is_empty());
            assert_eq!(app.current_tab, Tab::Tasks);
            assert_eq!(app.view, View::Grid);

            let effects = app.mouse(click(15, 2));
            assert_eq!(app.current_tab, Tab::Metrics);
            assert_eq!(effects, vec![crate::app::Effect::SpawnMetricsScan]);
        });
    }

    // In the List and Cards layouts a click on a session's row or card
    // puts the cursor on it; the board's targets, left from the Tasks tab,
    // are not consulted.
    #[test]
    fn a_click_on_a_list_row_selects_that_session() {
        let mut app = App::new();
        app.update_sessions(vec![
            fake_session("hal-a", SessionState::Idle),
            fake_session("hal-b", SessionState::Idle),
        ]);
        app.sessions.layout = SessionsLayout::List;
        app.render.sessions.push(rect(0, 1, 80, 1), (0, 0));
        app.render.sessions.push(rect(0, 2, 80, 1), (0, 1));
        app.render.task_columns.push(rect(0, 0, 80, 10), 3);

        app.mouse(click(10, 2));
        assert_eq!(app.sessions.sel_in_group, 1);
        assert_eq!(app.tasks.col, 0);
    }

    // On the board a click on a card focuses its column and the card; one
    // on another column's empty space moves the cursor to that column.
    #[test]
    fn a_click_on_the_board_moves_its_cursor() {
        crate::test_util::with_temp_home(|| {
            let mut app = App::new();
            app.current_tab = Tab::Tasks;
            app.tasks.board.add("first").unwrap();
            app.tasks.board.add("second").unwrap();
            app.render.task_columns.push(rect(0, 0, 30, 20), 0);
            app.render.task_columns.push(rect(30, 0, 30, 20), 1);
            app.render.task_cards.push(rect(1, 1, 28, 5), (0, 0));
            app.render.task_cards.push(rect(1, 6, 28, 5), (0, 1));
            assert!(app.wants_mouse());

            app.mouse(click(10, 8));
            assert_eq!((app.tasks.col, app.tasks.row), (0, 1));

            app.mouse(click(40, 15));
            assert_eq!((app.tasks.col, app.tasks.row), (1, 0));
        });
    }

    // The editor takes the mouse; a click on a field's row puts the cursor
    // on the char drawn there, scrolled rows included.
    #[test]
    fn a_click_in_the_task_editor_places_the_cursor() {
        let mut app = App::new();
        app.view = View::TaskInput;
        assert!(app.wants_mouse());
        app.tasks.editor.description = crate::app::TextBuffer::new("one\ntwo\nthree");
        app.render
            .task_fields
            .push(rect(10, 5, 20, 1), (crate::app::EditorField::Name, 0));
        app.render.task_fields.push(
            rect(10, 8, 20, 2),
            (crate::app::EditorField::Description, 1),
        );

        app.mouse(click(12, 9));
        let editor = &app.tasks.editor;
        assert_eq!(editor.field, crate::app::EditorField::Description);
        assert_eq!(
            &editor.description.text()[editor.description.cursor()..],
            "ree"
        );

        app.mouse(click(50, 9));
        assert_eq!(app.tasks.editor.field, crate::app::EditorField::Description);
    }

    #[test]
    fn the_wheel_on_the_board_moves_the_card_cursor() {
        crate::test_util::with_temp_home(|| {
            let mut app = App::new();
            app.current_tab = Tab::Tasks;
            app.tasks.board.add("first").unwrap();
            app.tasks.board.add("second").unwrap();

            app.mouse(wheel(MouseEventKind::ScrollDown));
            assert_eq!(app.tasks.row, 1);
            app.mouse(wheel(MouseEventKind::ScrollUp));
            assert_eq!(app.tasks.row, 0);
        });
    }
}
