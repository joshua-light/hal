//! The sources hal ships: `plugin = "<name>"` under `[inbox.sources.<name>]`.
//!
//! A plugin is an ordinary source, a Python program that speaks the same
//! protocol a `command` does, kept in `plugins/inbox/<name>/` and built into
//! the binary. hal writes its files once per version under the cache dir and
//! runs them from there.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// The file a plugin starts from.
const MAIN: &str = "source.py";

#[derive(Debug, PartialEq, Eq)]
pub struct Plugin {
    pub name: &'static str,
    /// Its files by name, `source.py` among them.
    files: &'static [(&'static str, &'static str)],
}

/// Every plugin hal ships.
pub const ALL: &[Plugin] = &[Plugin {
    name: "bitbucket-server",
    files: &[
        (
            "source.py",
            include_str!("../../../plugins/inbox/bitbucket-server/source.py"),
        ),
        (
            "bitbucket.py",
            include_str!("../../../plugins/inbox/bitbucket-server/bitbucket.py"),
        ),
        (
            "threads.py",
            include_str!("../../../plugins/inbox/bitbucket-server/threads.py"),
        ),
        (
            "pushes.py",
            include_str!("../../../plugins/inbox/bitbucket-server/pushes.py"),
        ),
        (
            "merges.py",
            include_str!("../../../plugins/inbox/bitbucket-server/merges.py"),
        ),
        (
            "jira.py",
            include_str!("../../../plugins/inbox/bitbucket-server/jira.py"),
        ),
    ],
}];

impl Plugin {
    pub fn named(name: &str) -> Result<&'static Plugin, String> {
        ALL.iter().find(|p| p.name == name).ok_or_else(|| {
            let known: Vec<&str> = ALL.iter().map(|p| p.name).collect();
            format!("no plugin {name} (hal ships {})", known.join(", "))
        })
    }

    /// The command that runs the plugin, its files written first.
    pub fn command(&self) -> Result<String, String> {
        let dir = self
            .publish(&crate::platform::paths::cache_dir().join("inbox"))
            .map_err(|e| format!("could not write plugin {}: {e}", self.name))?;
        Ok(format!("{PYTHON} {}", quoted(&dir.join(MAIN))))
    }

    /// Write the files into `<root>/<name>-<hash>/`, once: the hash is of
    /// their text, so a new hal with a changed plugin gets a folder of its
    /// own while a running one keeps its own.
    fn publish(&self, root: &Path) -> std::io::Result<PathBuf> {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        self.files.hash(&mut hash);
        let dir = root.join(format!("{}-{:x}", self.name, hash.finish()));
        if dir.exists() {
            return Ok(dir);
        }
        // Written aside, then renamed: two hals may publish at once.
        let aside = root.join(format!(".{}-{}", self.name, std::process::id()));
        std::fs::create_dir_all(&aside)?;
        for (name, text) in self.files {
            std::fs::write(aside.join(name), text)?;
        }
        match std::fs::rename(&aside, &dir) {
            Ok(()) => Ok(dir),
            Err(_) if dir.exists() => {
                let _ = std::fs::remove_dir_all(&aside);
                Ok(dir)
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(unix)]
const PYTHON: &str = "python3";
#[cfg(windows)]
const PYTHON: &str = "python";

/// `path` as one word of shell text.
fn quoted(path: &Path) -> String {
    let path = path.display().to_string();
    if cfg!(windows) {
        format!("\"{path}\"")
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_plugin_starts_from_its_source_py() {
        for plugin in ALL {
            assert!(
                plugin.files.iter().any(|(name, _)| *name == MAIN),
                "{}",
                plugin.name
            );
        }
    }

    #[test]
    fn an_unknown_plugin_names_the_ones_there_are() {
        assert_eq!(
            Plugin::named("gitlab").unwrap_err(),
            "no plugin gitlab (hal ships bitbucket-server)"
        );
    }

    #[test]
    fn a_plugin_is_published_once_with_all_its_files() {
        let root = tempfile::tempdir().unwrap();
        let plugin = Plugin::named("bitbucket-server").unwrap();
        let dir = plugin.publish(root.path()).unwrap();
        assert_eq!(plugin.publish(root.path()).unwrap(), dir);
        for (name, text) in plugin.files {
            assert_eq!(std::fs::read_to_string(dir.join(name)).unwrap(), *text);
        }
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_path_with_a_quote_stays_one_word() {
        assert_eq!(quoted(Path::new("/a b/it's")), r"'/a b/it'\''s'");
    }
}
