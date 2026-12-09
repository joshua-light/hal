use crossterm::event::KeyEvent;
use hal_lib::app::App;
use hal_lib::keymap::{self, ResourcesKey};

pub(super) fn handle(app: &mut App, key: KeyEvent) {
    let Some(key) = keymap::resolve(app.keys.maps().resources, &key) else {
        return;
    };
    let view = &mut app.resources;
    match key {
        ResourcesKey::Left => view.step(-1, 0),
        ResourcesKey::Right => view.step(1, 0),
        ResourcesKey::Up => view.step(0, -1),
        ResourcesKey::Down => view.step(0, 1),
        ResourcesKey::Window => view.cycle_window(),
        ResourcesKey::Refresh => view.reload(),
    }
}
