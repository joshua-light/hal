//! A source: the command that says what waits on you, and acts on it.

use super::{Act, Listing};
use std::process::{Command, Stdio};
use std::time::Duration;

/// A source gets this long to answer; a hung one fails, and the next poll
/// tries again.
const TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    pub command: String,
}

impl Source {
    /// Every source in `[inbox.sources]`, in name order.
    pub fn all() -> Vec<Source> {
        crate::config::get()
            .inbox
            .sources
            .iter()
            .map(|(name, command)| Source {
                name: name.clone(),
                command: command.clone(),
            })
            .collect()
    }

    pub fn list(&self) -> Result<Listing, String> {
        Listing::parse(&self.run(&["list"])?)
    }

    /// Do `act` to the item `key`; the source's word on it.
    pub fn act(&self, key: &str, act: Act) -> Result<String, String> {
        let words = act.words();
        let mut args = vec!["act", key];
        args.extend(words.iter().map(String::as_str));
        let said = self.run(&args)?;
        Ok(said.lines().next().unwrap_or_default().trim().to_string())
    }

    /// Run the command with `args` after it, and its stdout. The command is
    /// shell text (`python3 ~/x.py`); the arguments reach it as words of
    /// their own, never through the shell's parser.
    fn run(&self, args: &[&str]) -> Result<String, String> {
        #[cfg(unix)]
        let mut cmd = {
            let mut c = Command::new("sh");
            c.arg("-c")
                .arg(format!("{} \"$@\"", self.command))
                .arg(&self.name)
                .args(args);
            c
        };
        #[cfg(windows)]
        let mut cmd = {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(&self.command).args(args);
            c
        };
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let out = crate::title::run_with_timeout(cmd, TIMEOUT).ok_or_else(|| {
            format!(
                "{}: no answer in {}s, or it did not start",
                self.name,
                TIMEOUT.as_secs()
            )
        })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let last = stderr.lines().rev().find(|l| !l.trim().is_empty());
            return Err(format!(
                "{}: {}",
                self.name,
                last.map(str::trim).unwrap_or("failed")
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn source(command: &str) -> Source {
        Source {
            name: "test".into(),
            command: command.into(),
        }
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
    fn a_failing_source_says_its_last_word() {
        let s = source("f() { echo 'Traceback' >&2; echo 'KeyError: x' >&2; exit 1; }; f");
        assert_eq!(s.list().unwrap_err(), "test: KeyError: x");
    }
}
