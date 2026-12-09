use crate::resource_stats::{self, Report, Snapshot, Window};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The broker writes on every claim, release and tool call; rereading this
/// often keeps the tab live without a watcher.
const STALE_AFTER: Duration = Duration::from_secs(5);

/// Resources-tab state: the broker's files as last read, the window the
/// report covers, and the selected card.
#[derive(Default)]
pub struct ResourcesView {
    pub snapshot: Snapshot,
    pub window: Window,
    /// Index into the report's resources.
    pub selected: usize,
    /// Cards per row, written by the renderer so up and down move a row.
    pub cols: usize,
    loaded_at: Option<Instant>,
}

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

    /// Move the selection `dx` cards along a row and `dy` rows, staying on
    /// the grid.
    pub fn step(&mut self, dx: isize, dy: isize) {
        let len = self.snapshot.resources.len();
        if len == 0 {
            return;
        }
        let cols = self.cols.max(1) as isize;
        let next = self.selected as isize + dx + dy * cols;
        if (0..len as isize).contains(&next) {
            self.selected = next as usize;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resource_stats::Resource;

    fn view(n: usize, cols: usize) -> ResourcesView {
        let mut view = ResourcesView {
            cols,
            ..Default::default()
        };
        view.snapshot.resources = (0..n)
            .map(|i| Resource {
                name: format!("r{i}"),
                ..Default::default()
            })
            .collect();
        view
    }

    #[test]
    fn steps_move_along_the_grid_and_stop_at_its_edges() {
        let mut v = view(5, 2);
        v.step(0, 1);
        assert_eq!(v.selected, 2);
        v.step(1, 0);
        assert_eq!(v.selected, 3);
        v.step(0, 1);
        assert_eq!(v.selected, 3, "no card below");
        v.step(-1, -1);
        assert_eq!(v.selected, 0);
        v.step(-1, 0);
        assert_eq!(v.selected, 0);
    }

    #[test]
    fn the_window_cycles() {
        let mut v = view(1, 1);
        let seen: Vec<_> = (0..3)
            .map(|_| {
                v.cycle_window();
                v.window
            })
            .collect();
        assert_eq!(seen, [Window::Week, Window::Month, Window::Day]);
    }
}
