//! The TUI's debug log: one `hal_<start time>.log` per run in the cache dir.
//!
//! A hub runs for days and scans every 2 seconds, so the log is bounded three
//! ways: `Changes` drops what the previous scan already said, `LogFile` caps
//! one run, and `prune` caps the number of runs.

use hal_lib::platform;
use log::{Level, LevelFilter, Log, Metadata, Record};
use simplelog::WriteLogger;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A run keeps its current file and the one before it, each this big.
const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Log files kept from earlier runs, the newest first.
const KEPT_FILES: usize = 10;

/// Start the debug-level file logger and return the log's path. Logging is
/// best-effort: an unwritable cache dir leaves the logger uninstalled.
pub(crate) fn init_logging() -> PathBuf {
    let log_dir = platform::paths::cache_dir();
    std::fs::create_dir_all(&log_dir).ok();
    prune(&log_dir, KEPT_FILES);

    let log_path = log_dir.join(format!(
        "hal_{}.log",
        chrono::Local::now().format("%Y%m%d_%H%M%S")
    ));

    if let Ok(file) = LogFile::create(&log_path, MAX_FILE_BYTES) {
        // Millisecond timestamps: input-latency forensics correlate a key's
        // arrival with the frame that follows — second granularity can't
        // show a 200ms stall. (Times are UTC; simplelog's local offset
        // needs an extra feature + unsound-on-unix caveats.)
        let config = simplelog::ConfigBuilder::new()
            .set_time_format_custom(time::macros::format_description!(
                "[hour]:[minute]:[second].[subsecond digits:3]"
            ))
            .build();
        let changes = Changes::new(WriteLogger::new(LevelFilter::Debug, config, file));
        if log::set_boxed_logger(Box::new(changes)).is_ok() {
            log::set_max_level(LevelFilter::Debug);
        }
    }

    log_path
}

/// Delete all but the `keep` most recently written logs in `dir`.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut logs: Vec<_> = entries
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("hal_") && name.ends_with(".log")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    logs.sort_unstable_by(|a, b| b.cmp(a));
    for (_, path) in logs.into_iter().skip(keep) {
        std::fs::remove_file(path).ok();
    }
}

/// A log file that starts over when it is full. The full one stays beside it
/// as `<name>.old.log`, replacing the one before.
struct LogFile {
    path: PathBuf,
    file: File,
    written: u64,
    max: u64,
}

impl LogFile {
    fn create(path: &Path, max: u64) -> io::Result<Self> {
        Ok(Self {
            path: path.to_path_buf(),
            file: File::create(path)?,
            written: 0,
            max,
        })
    }

    fn start_over(&mut self) -> io::Result<()> {
        // Counted from here even when it fails, so that a directory gone
        // read-only costs one attempt per `max` bytes, not one per write.
        self.written = 0;
        std::fs::rename(&self.path, self.path.with_extension("old.log"))?;
        self.file = File::create(&self.path)?;
        Ok(())
    }
}

impl Write for LogFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.file.write(buf)?;
        self.written += n as u64;
        // Only between lines: simplelog writes one line in several pieces.
        if self.written >= self.max && buf[..n].ends_with(b"\n") {
            self.start_over().ok();
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Modules that describe every session again on every scan.
const SCANNERS: [&str; 3] = [
    "hal_lib::sessions",
    "hal_lib::conversation",
    "hal_lib::platform::process",
];

/// Longer than the gap between two scans, slow ones included.
const SCAN_GAP: Duration = Duration::from_secs(15);

/// Passes a scan's line on only when the previous scan did not say the same.
/// A line that stops and comes back is news again. Warnings, errors and
/// everything outside `SCANNERS` always pass.
struct Changes<L> {
    log: L,
    /// When each scan line was last said, by its text.
    said: Mutex<HashMap<String, Instant>>,
}

impl<L: Log> Changes<L> {
    fn new(log: L) -> Self {
        Self {
            log,
            said: Mutex::default(),
        }
    }

    fn is_repeat(&self, record: &Record, now: Instant) -> bool {
        if record.level() <= Level::Warn || !SCANNERS.iter().any(|m| record.target().starts_with(m))
        {
            return false;
        }
        let Ok(mut said) = self.said.lock() else {
            return false;
        };
        let last = said.insert(record.args().to_string(), now);
        if last.is_none() && said.len() > 4096 {
            said.retain(|_, at| now.duration_since(*at) < SCAN_GAP);
        }
        last.is_some_and(|at| now.duration_since(at) < SCAN_GAP)
    }
}

impl<L: Log> Log for Changes<L> {
    fn enabled(&self, metadata: &Metadata) -> bool {
        self.log.enabled(metadata)
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) && !self.is_repeat(record, Instant::now()) {
            self.log.log(record);
        }
    }

    fn flush(&self) {
        self.log.flush();
    }
}

/// Log the 1/5/15-minute load averages. Input-lag forensics repeatedly dead-end
/// at "the app was fast, the delay was outside the process" — this line ties
/// each felt incident to how loaded the whole machine was at that moment.
#[cfg(unix)]
pub(crate) fn log_loadavg() {
    let mut la = [0f64; 3];
    // SAFETY: `la` is a valid buffer of 3 doubles and getloadavg writes at
    // most the 3 requested entries.
    let n = unsafe { libc::getloadavg(la.as_mut_ptr(), 3) };
    if n == 3 {
        log::debug!("sys: loadavg={:.2} {:.2} {:.2}", la[0], la[1], la[2]);
    }
}

#[cfg(not(unix))]
pub(crate) fn log_loadavg() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn repeats(changes: &Changes<Box<dyn Log>>, target: &str, level: Level, at: Instant) -> bool {
        let record = Record::builder()
            .target(target)
            .level(level)
            .args(format_args!("sid=1 state=idle"))
            .build();
        changes.is_repeat(&record, at)
    }

    fn changes() -> Changes<Box<dyn Log>> {
        Changes::new(Box::new(simplelog::SimpleLogger::new(
            LevelFilter::Off,
            simplelog::Config::default(),
        )))
    }

    #[test]
    fn a_scan_line_is_written_once_until_it_stops_and_comes_back() {
        let (changes, start) = (changes(), Instant::now());
        let at = |secs| start + Duration::from_secs(secs);
        let scan = |secs| {
            repeats(
                &changes,
                "hal_lib::sessions::claude",
                Level::Debug,
                at(secs),
            )
        };
        assert!(!scan(0));
        // Said on every scan, it stays a repeat however long that lasts.
        assert!((1..20).all(|i| scan(i * 2)));
        assert!(!scan(38 + SCAN_GAP.as_secs()));
    }

    #[test]
    fn warnings_and_other_modules_are_never_repeats() {
        let (changes, now) = (changes(), Instant::now());
        for _ in 0..2 {
            assert!(!repeats(&changes, "hal_lib::sessions", Level::Warn, now));
            assert!(!repeats(&changes, "hal::keys", Level::Debug, now));
        }
    }

    #[test]
    fn a_full_log_starts_over_between_lines_and_keeps_one_older_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hal_1.log");
        let mut log = LogFile::create(&path, 4).unwrap();
        for piece in ["first", "\n", "second", "\n", "3\n"] {
            log.write_all(piece.as_bytes()).unwrap();
        }
        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
        assert_eq!(read("hal_1.old.log"), "second\n");
        assert_eq!(read("hal_1.log"), "3\n");
    }

    #[test]
    fn prune_keeps_the_newest_logs_and_every_other_file() {
        let dir = tempfile::tempdir().unwrap();
        let start = std::time::SystemTime::UNIX_EPOCH;
        for (age, name) in [
            "session-titles.json",
            "hal_a.log",
            "hal_b.old.log",
            "hal_c.log",
        ]
        .iter()
        .enumerate()
        {
            let file = File::create(dir.path().join(name)).unwrap();
            file.set_modified(start + Duration::from_secs(age as u64))
                .unwrap();
        }
        prune(dir.path(), 2);
        let mut left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["hal_b.old.log", "hal_c.log", "session-titles.json"]);
    }
}
