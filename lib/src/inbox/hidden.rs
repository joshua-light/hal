//! The items you hid, by key, in `~/.hal/inbox.json`.
//!
//! A key names an item's state, so hiding one hides it until it moves on:
//! the source's next key for it is not hidden. Keys no source lists any
//! more are dropped, so the file holds only what still hides something.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hidden {
    keys: BTreeSet<String>,
}

impl Hidden {
    fn path() -> Option<PathBuf> {
        crate::platform::paths::hal_home().map(|h| h.join("inbox.json"))
    }

    pub fn load() -> Hidden {
        Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.keys.contains(key)
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn hide(&mut self, key: &str) {
        self.hide_all([key]);
    }

    pub fn hide_all<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>) {
        let before = self.keys.len();
        self.keys.extend(keys.into_iter().map(str::to_string));
        if self.keys.len() != before {
            self.save();
        }
    }

    /// Forget every key not in `listed`.
    pub fn keep_only<'a>(&mut self, listed: impl IntoIterator<Item = &'a str>) {
        let listed: BTreeSet<&str> = listed.into_iter().collect();
        let before = self.keys.len();
        self.keys.retain(|k| listed.contains(k.as_str()));
        if self.keys.len() != before {
            self.save();
        }
    }

    fn save(&self) {
        let Some(path) = Self::path() else { return };
        if let Err(e) = crate::persist::save_json(&path, self) {
            log::warn!("inbox: couldn't save hidden items: {e}");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_key_stays_hidden_across_a_restart_until_no_source_lists_it() {
        crate::test_util::with_temp_home(|| {
            let mut hidden = Hidden::load();
            hidden.hide("a@1");
            assert!(Hidden::load().contains("a@1"));

            hidden.keep_only(["a@2"]);
            assert!(Hidden::load().is_empty());
        });
    }
}
