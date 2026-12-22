//! What a reader was already told: so an agent that waits for sessions again
//! and again hears about each of them once per time it stops.
//!
//! Without a memory, a waiter has two bad choices. Asking "is any session
//! waiting" answers at once, forever, for the one it already knows about;
//! asking "did any change since I started to wait" misses the one that
//! stopped while it was busy with another. The memory is a file per reader,
//! `~/.hal/news/<reader>.json`, so it outlives the process that waits.

use crate::models::SessionInfo;
use crate::persist::save_json;
use crate::platform::paths::hal_home;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

/// [`SessionInfo::stay`] as the file keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stay {
    state: String,
    since: Option<u64>,
}

impl Stay {
    fn of(session: &SessionInfo) -> Self {
        let (state, since) = session.stay();
        Self {
            state: state.to_string(),
            since,
        }
    }
}

pub struct News {
    path: PathBuf,
    /// Session id to the stay its reader knows about.
    told: BTreeMap<String, Stay>,
}

impl News {
    /// `None` for a name that cannot be a file (the rule for agent names) or
    /// when there is no home directory. A reader nobody heard of was told
    /// nothing yet.
    pub fn of_reader(name: &str) -> Option<Self> {
        if !crate::harness::valid_name(name) {
            return None;
        }
        let path = hal_home()?.join("news").join(format!("{name}.json"));
        let told = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        Some(Self { path, told })
    }

    pub fn is_new(&self, session: &SessionInfo) -> bool {
        self.told.get(&session.session_id) != Some(&Stay::of(session))
    }

    /// Record that the reader now knows about `told`, and forget every
    /// session that left the state it was told about. `all` is the scan both
    /// come from.
    pub fn tell(&mut self, told: &[SessionInfo], all: &[SessionInfo]) -> io::Result<()> {
        self.told.retain(|id, stay| {
            all.iter()
                .any(|s| s.session_id == *id && Stay::of(s) == *stay)
        });
        for session in told {
            self.told
                .insert(session.session_id.clone(), Stay::of(session));
        }
        save_json(&self.path, &self.told)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::models::SessionState;
    use crate::test_util::with_temp_home;

    fn session(state: SessionState, since: u64) -> SessionInfo {
        SessionInfo {
            state,
            state_since: Some(since),
            ..crate::test_util::session_info()
        }
    }

    #[test]
    fn a_stay_is_told_once_across_processes() {
        with_temp_home(|| {
            let waiting = session(SessionState::WaitingForInput, 10);
            let mut news = News::of_reader("lead").unwrap();
            assert!(news.is_new(&waiting));
            let all = [waiting.clone()];
            news.tell(&all, &all).unwrap();

            let later = News::of_reader("lead").unwrap();
            assert!(!later.is_new(&waiting));
            // It worked and stopped again while nobody was waiting.
            assert!(later.is_new(&session(SessionState::WaitingForInput, 20)));
            // Another reader has heard of nothing.
            assert!(News::of_reader("other").unwrap().is_new(&waiting));
        });
    }

    #[test]
    fn a_reader_needs_a_name_that_can_be_a_file() {
        assert!(News::of_reader("../lead").is_none());
    }
}
