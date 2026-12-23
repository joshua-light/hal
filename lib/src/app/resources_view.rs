use crate::resource_stats::{self, Report, Snapshot, Window};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The broker writes on every claim, release and tool call; rereading this
/// often keeps the tab live without a watcher.
const STALE_AFTER: Duration = Duration::from_secs(5);

/// Resources-tab state: the broker's files as last read, the window the
/// report covers, and the selected resource.
#[derive(Default)]
pub struct ResourcesView {
    pub snapshot: Snapshot,
    pub window: Window,
    /// Index into the report's resources.
    pub selected: usize,
    /// Lines the page is scrolled down; the renderer clamps it to the page.
    pub page_scroll: u16,
    loaded_at: Option<Instant>,
}

/// Lines a page key scrolls.
const PAGE: u16 = 10;

pub(crate) fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

impl ResourcesView {
    pub fn reload(&mut self) {
        self.snapshot = resource_stats::load(now());
        self.loaded_at = Some(Instant::now());
        self.selected = self
            .selected
            .min(self.snapshot.resources.len().saturating_sub(1));
    }

    /// Reread the broker's files when the last read is older than
    /// [`STALE_AFTER`]. The renderer calls this, so the tab refreshes only
    /// while it is on screen.
    pub fn reload_if_stale(&mut self) {
        if self.loaded_at.is_none_or(|at| at.elapsed() >= STALE_AFTER) {
            self.reload();
        }
    }

    pub fn report(&self) -> Report {
        resource_stats::report(&self.snapshot, self.window, now())
    }

    pub fn cycle_window(&mut self) {
        self.window = self.window.next();
    }

    /// Put the cursor on resource `index`, its page at the top.
    pub fn select(&mut self, index: usize) {
        if index != self.selected && index < self.snapshot.resources.len() {
            self.selected = index;
            self.page_scroll = 0;
        }
    }

    /// Move the cursor `delta` rows, stopping at either end of the list.
    pub fn nav(&mut self, delta: isize) {
        let last = self.snapshot.resources.len().saturating_sub(1);
        self.select(self.selected.saturating_add_signed(delta).min(last));
    }

    pub fn scroll_page(&mut self, up: bool) {
        self.page_scroll = match up {
            true => self.page_scroll.saturating_sub(PAGE),
            false => self.page_scroll.saturating_add(PAGE),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resource_stats::Resource;

    fn view(n: usize) -> ResourcesView {
        let mut view = ResourcesView::default();
        view.snapshot.resources = vec![Resource::default(); n];
        view
    }

    #[test]
    fn the_cursor_stops_at_either_end_and_opens_pages_at_their_top() {
        let mut v = view(2);
        v.scroll_page(false);
        v.nav(-1);
        assert_eq!((v.selected, v.page_scroll), (0, PAGE), "nothing moved");
        v.nav(1);
        assert_eq!((v.selected, v.page_scroll), (1, 0));
        v.nav(1);
        assert_eq!(v.selected, 1);
        view(0).nav(1);
    }

    #[test]
    fn the_window_cycles() {
        let mut v = view(1);
        let seen: Vec<_> = (0..3)
            .map(|_| {
                v.cycle_window();
                v.window
            })
            .collect();
        assert_eq!(seen, [Window::Week, Window::Month, Window::Day]);
    }
}
