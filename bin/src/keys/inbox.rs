use crossterm::event::KeyEvent;
use hal_lib::app::{App, Command, Tab, View};
use hal_lib::keymap;

/// Inbox list key mapping. The page beside it never takes the keyboard:
/// it is read, and scrolled from the list.
pub(super) fn map_inbox_command(app: &App, key: &KeyEvent) -> Option<Command> {
    if app.view != View::Grid || app.current_tab != Tab::Inbox {
        return None;
    }
    keymap::resolve(app.keys.maps().inbox, key).map(Command::Inbox)
}
