//! A source: the program that says what waits on you, and acts on it.

use super::settings;
use super::{Act, Listing, Plugin};
use crate::config::{Runs, SourceConfig};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

/// A source gets this long to answer; a hung one fails, and the next poll
/// tries again.
const TIMEOUT: Duration = Duration::from_secs(120);
/// An explanation may be written by a model: it gets longer.
const EXPLAIN_TIMEOUT: Duration = Duration::from_secs(300);

/// What a source reads its settings from: the JSON of its table, every
/// secret in it read.
pub const SETTINGS_ENV: &str = "HAL_INBOX_SETTINGS";
/// A folder of the source's own, `~/.hal/inbox/<name>`, for what it keeps
/// between runs. It may not exist yet.
pub const STATE_ENV: &str = "HAL_INBOX_STATE";

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub name: String,
    config: SourceConfig,
}

impl Source {
    pub fn new(name: impl Into<String>, config: SourceConfig) -> Source {
        Source {
            name: name.into(),
            config,
        }
    }

    /// Every source in `[inbox.sources]`, in name order.
    pub fn all() -> Vec<Source> {
        crate::config::get()
            .inbox
            .sources
            .iter()
            .map(|(name, config)| Source::new(name, config.clone()))
            .collect()
    }

    pub fn list(&self) -> Result<Listing, String> {
        Listing::parse(&self.run(&["list"], TIMEOUT)?)
    }

    /// What the item `key` is about, in plain words: Markdown.
    pub fn explain(&self, key: &str) -> Result<String, String> {
        let said = self.run(&["explain", key], EXPLAIN_TIMEOUT)?;
        match said.trim() {
            "" => Err(format!("{}: explained nothing", self.name)),
            text => Ok(text.to_string()),
        }
    }

    /// Do `act` to the item `key`; the source's word on it.
    pub fn act(&self, key: &str, act: Act) -> Result<String, String> {
        let words = act.words();
        let mut args = vec!["act", key];
        args.extend(words.iter().map(String::as_str));
        let said = self.run(&args, TIMEOUT)?;
        Ok(said.lines().next().unwrap_or_default().trim().to_string())
    }

    /// The shell text that runs the source: its own command, or the
    /// plugin's.
    fn program(&self) -> Result<String, String> {
        match &self.config.runs {
            Runs::Command(command) => Ok(command.clone()),
            Runs::Plugin(name) => Plugin::named(name)?.command(),
        }
    }

    fn state(&self) -> Option<PathBuf> {
        crate::platform::paths::hal_home().map(|h| h.join("inbox").join(&self.name))
    }

    /// Run the program with `args` after it, and its stdout. The program is
    /// shell text (`python3 ~/x.py`); the arguments reach it as words of
    /// their own, never through the shell's parser.
    fn run(&self, args: &[&str], timeout: Duration) -> Result<String, String> {
        let failed = |e: String| format!("{}: {e}", self.name);
        let program = self.program().map_err(failed)?;
        let settings = settings::resolved(&self.config.settings).map_err(failed)?;
        #[cfg(unix)]
        let mut cmd = {
            let mut c = Command::new("sh");
            c.arg("-c")
                .arg(format!("{program} \"$@\""))
                .arg(&self.name)
                .args(args);
            c
        };
        #[cfg(windows)]
        let mut cmd = {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(&program).args(args);
            c
        };
        cmd.env(SETTINGS_ENV, settings.to_string())
            .env("PATH", crate::platform::paths::child_path());
        if let Some(state) = self.state() {
            cmd.env(STATE_ENV, state);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let out = crate::title::run_with_timeout(cmd, timeout).ok_or_else(|| {
            format!(
                "{}: no answer in {}s, or it did not start",
                self.name,
                timeout.as_secs()
            )
        })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            log::warn!(
                "inbox: `{} {}` {}: {}",
                program,
                args.join(" "),
                ended(&out.status),
                stderr.trim()
            );
            let last = stderr.lines().rev().find(|l| !l.trim().is_empty());
            let why = match last {
                Some(line) => line.trim().to_string(),
                None => format!("{} with no message", ended(&out.status)),
            };
            return Err(format!("{}: {}", self.name, why));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

/// How a command that failed ended: its exit code, or the signal that
/// killed it.
fn ended(status: &std::process::ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return format!("killed by signal {signal}");
        }
    }
    match status.code() {
        Some(code) => format!("exited {code}"),
        None => "ended".to_string(),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn source(command: &str) -> Source {
        with(command, "")
    }

    /// A source running `command`, with the settings `settings` (TOML).
    fn with(command: &str, settings: &str) -> Source {
        Source::new(
            "test",
            SourceConfig {
                runs: Runs::Command(command.into()),
                settings: settings.parse().unwrap(),
            },
        )
    }

    #[test]
    fn a_source_is_asked_for_its_list() {
        let s = source(r#"f() { [ "$1" = list ] && echo '{"groups":[{"title":"g"}]}'; }; f"#);
        assert_eq!(s.list().unwrap().groups[0].title, "g");
    }

    // A key full of shell syntax arrives as one word.
    #[test]
    fn a_pick_passes_the_key_as_one_word() {
        let s = source(r#"f() { echo "$#|$2|$4"; }; f"#);
        assert_eq!(
            s.act("a b;$(x)@1+2", Act::Pick(3)).unwrap(),
            "4|a b;$(x)@1+2|3"
        );
        assert_eq!(s.act("k", Act::Resolve).unwrap(), "3|k|");
    }

    #[test]
    fn an_explanation_is_what_the_source_prints() {
        let s = source(r#"f() { [ "$1" = explain ] && printf '  It fixes %s.\n\n' "$2"; }; f"#);
        assert_eq!(s.explain("k 1").unwrap(), "It fixes k 1.");
        assert_eq!(
            source("f() { :; }; f").explain("k").unwrap_err(),
            "test: explained nothing"
        );
    }

    // A source that dies without a word still says how it died.
    #[test]
    fn a_silent_failure_names_its_exit_code_or_signal() {
        assert_eq!(
            source("f() { exit 3; }; f").list().unwrap_err(),
            "test: exited 3 with no message"
        );
        assert_eq!(
            source("f() { kill -9 $$; }; f").list().unwrap_err(),
            "test: killed by signal 9 with no message"
        );
    }

    #[test]
    fn a_failing_source_says_its_last_word() {
        let s = source("f() { echo 'Traceback' >&2; echo 'KeyError: x' >&2; exit 1; }; f");
        assert_eq!(s.list().unwrap_err(), "test: KeyError: x");
    }

    #[test]
    fn a_source_reads_its_settings_as_json() {
        let s = with(
            r#"f() { printf '%s\n' "$HAL_INBOX_SETTINGS"; }; f"#,
            "url = \"https://x\"",
        );
        assert_eq!(s.act("k", Act::Resolve).unwrap(), r#"{"url":"https://x"}"#);
    }

    #[test]
    fn a_setting_that_cannot_be_read_fails_the_source_before_it_runs() {
        let s = with(
            "f() { echo ran; }; f",
            "token = { env = \"HAL_TEST_INBOX_NONE\" }",
        );
        assert_eq!(
            s.list().unwrap_err(),
            "test: token: $HAL_TEST_INBOX_NONE is not set"
        );
    }

    #[test]
    fn an_unknown_plugin_fails_the_source() {
        let s = Source::new(
            "test",
            SourceConfig {
                runs: Runs::Plugin("gitlab".into()),
                settings: Default::default(),
            },
        );
        assert!(s.list().unwrap_err().starts_with("test: no plugin gitlab"));
    }
}
