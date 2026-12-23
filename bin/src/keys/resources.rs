use crossterm::event::KeyEvent;
use hal_lib::app::App;
use hal_lib::keymap::{self, ResourcesKey};

pub(super) fn handle(app: &mut App, key: KeyEvent) {
    let Some(key) = keymap::resolve(app.keys.maps().resources, &key) else {
        return;
    };
    let view = &mut app.resources;
    match key {
        ResourcesKey::Up => view.nav(-1),
        ResourcesKey::Down => view.nav(1),
        ResourcesKey::PageUp => view.scroll_page(true),
        ResourcesKey::PageDown => view.scroll_page(false),
        ResourcesKey::Window => view.cycle_window(),
        ResourcesKey::Refresh => view.reload(),
    }
}
