//! The roster: every session hal hosts, as the scanner last saw it alive, so
//! that a session lost with its tmux server starts again by itself — the way
//! an OS reopens its apps after a reboot. Kept in `~/.hal/roster.json`.
//!
//! One rule tells a lost session from one that ended. Each entry remembers
//! the [`Server`] that hosted it. A session gone from a server that still runs
//! ended there: `/exit`, a removed card, a finished task. The roster forgets
//! it. A session whose server is gone went down with it: a crash, a
//! `kill-server`, a reboot. The roster starts it again. The rule holds because
//! hal keeps the server running when its last session ends (`exit-empty off`,
//! see [`mux::configure_server`]); otherwise closing the last session would
//! take the server with it and look like a loss.
//!
//! The roster holds hal's own sessions only (see [`spawn::is_hal_session`]).
//! The resource broker's workers are the broker's, and it brings them back
//! itself.

mod census;
mod tenant;

pub use census::{Census, Server};
pub use tenant::{Interrupted, Tenant, COMMANDS_STOPPED, CONTINUE};

use crate::agent_runtime::AgentRuntime;
use crate::holds::Holds;
use crate::models::SessionInfo;
use crate::persist;
use crate::platform::{mux, paths};
use crate::spawn;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

/// How many times the roster tries to start a lost session before it gives
/// up on it.
const MAX_ATTEMPTS: u8 = 3;

/// A hosted session as the roster last saw it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub tmux: String,
    pub cwd: String,
    pub tenant: Tenant,
    /// The server that hosted it.
    pub server: Server,
    /// Failed starts since it was lost.
    #[serde(default)]
    pub attempts: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roster {
    /// The last server hal set up to outlive its sessions. Each new server is
    /// set up once.
    #[serde(default)]
    server: Option<Server>,
    #[serde(default)]
    entries: Vec<Entry>,
}

/// A lost session the roster tried to start again: the new tmux session's
/// name, or why it did not start.
#[derive(Debug)]
pub struct Revival {
    pub entry: Entry,
    pub outcome: io::Result<String>,
}

/// One round, under the roster's lock. Take in the hosted sessions the
/// scanner saw, forget the ones that ended, and start every lost one again.
///
/// `before` is the server that ran when the scan began. A scan that straddled
/// a server restart mixes two servers' sessions, so the round then learns
/// nothing from it; the lost sessions still start again.
pub fn round(
    before: Option<Server>,
    sessions: &[SessionInfo],
    runtime: &dyn AgentRuntime,
) -> io::Result<Vec<Revival>> {
    let Some(path) = roster_path() else {
        return Ok(Vec::new());
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _lock = persist::lock_exclusive(&path.with_extension("lock"))?;
    let mut roster = Roster::load(&path);
    let was = roster.clone();

    let census = Census::take()?;
    if let Some(census) = &census {
        if roster.server != Some(census.server) {
            mux::configure_server();
            roster.server = Some(census.server);
        }
        if before == Some(census.server) {
            roster.observe(census, sessions);
        }
    }
    // Every round, not only when a session is lost: by then its hold may be
    // gone, dropped with a session the scan no longer lists.
    roster.respect(&Holds::load());

    let lost = roster.take_lost(census.map(|c| c.server));
    let revivals: Vec<Revival> = lost
        .into_iter()
        .map(|entry| Revival {
            outcome: entry.tenant.start(&entry.cwd, runtime),
            entry,
        })
        .collect();
    if !revivals.is_empty() {
        // The first start may have started a server, so ask again who hosts
        // the new sessions.
        let host = Census::take().ok().flatten().map(|c| c.server);
        roster.readmit(&revivals, host);
    }

    if roster != was {
        persist::save_json(&path, &roster)?;
    }
    Ok(revivals)
}

/// The status line for a round's revivals, or `None` when there were none.
pub fn report(revivals: &[Revival]) -> Option<String> {
    let started = revivals.iter().filter(|r| r.outcome.is_ok()).count();
    let failed = revivals.iter().find_map(|r| r.outcome.as_ref().err());
    match (started, failed) {
        (0, None) => None,
        (n, None) => Some(format!(
            "restarted {n} session(s) lost with the tmux server"
        )),
        (n, Some(e)) => Some(format!(
            "restarted {n} of {} session(s) lost with the tmux server: {e}",
            revivals.len()
        )),
    }
}

impl Roster {
    fn load(path: &Path) -> Roster {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    /// Take in the hosted sessions the scanner saw alive on `census`'s
    /// server, and forget every session that ended there.
    fn observe(&mut self, census: &Census, sessions: &[SessionInfo]) {
        self.entries
            .retain(|e| e.server != census.server || census.hosts(&e.tmux));
        for session in sessions {
            let Some(tmux) = session.tmux_session.as_deref() else {
                continue;
            };
            if !spawn::is_hal_session(tmux) || !census.hosts(tmux) {
                continue;
            }
            let Some(tenant) = Tenant::of(session) else {
                continue;
            };
            self.admit(Entry {
                tmux: tmux.to_string(),
                cwd: session.cwd.clone(),
                tenant,
                server: census.server,
                attempts: 0,
            });
        }
    }

    fn respect(&mut self, holds: &Holds) {
        for entry in &mut self.entries {
            entry.tenant.respect(holds);
        }
    }

    /// Take out the entries lost with their server that this hal can start
    /// again. With no server at all, every entry is lost.
    fn take_lost(&mut self, live: Option<Server>) -> Vec<Entry> {
        let (lost, kept) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| Some(e.server) != live && e.tenant.belongs_here());
        self.entries = kept;
        lost
    }

    /// Put the revivals back: a started session under the server that hosts
    /// it now, a failed one as it was, to try again next round, until it runs
    /// out of attempts. With no `host` to name, a started session waits for
    /// the scanner to see it.
    fn readmit(&mut self, revivals: &[Revival], host: Option<Server>) {
        for Revival { entry, outcome } in revivals {
            match (outcome, host) {
                (Ok(tmux), Some(server)) => self.admit(Entry {
                    tmux: tmux.clone(),
                    cwd: entry.cwd.clone(),
                    tenant: entry.tenant.restarted(),
                    server,
                    attempts: 0,
                }),
                (Ok(_), None) => {}
                (Err(_), _) if entry.attempts + 1 < MAX_ATTEMPTS => self.admit(Entry {
                    attempts: entry.attempts + 1,
                    ..entry.clone()
                }),
                (Err(e), _) => {
                    log::warn!("roster: gave up on [{}] in {}: {e}", entry.tmux, entry.cwd)
                }
            }
        }
    }

    fn admit(&mut self, entry: Entry) {
        match self.entries.iter_mut().find(|e| e.tmux == entry.tmux) {
            Some(known) => *known = entry,
            None => self.entries.push(entry),
        }
    }
}

fn roster_path() -> Option<PathBuf> {
    paths::hal_home().map(|home| home.join("roster.json"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::census::census;
    use super::*;
    use crate::agent::AgentKind;
    use crate::agent_runtime::testing::RecordingRuntime;
    use crate::models::{SessionKind, SessionState};
    use crate::test_util::session_info;

    /// A Codex session hosted in `tmux`. Not Claude: whether a Claude session
    /// belongs here reads `CLAUDE_CONFIG_DIR`, which other tests change.
    fn hosted(tmux: &str, state: SessionState) -> SessionInfo {
        SessionInfo {
            agent_id: "codex".into(),
            kind: SessionKind::Agent(AgentKind::Codex),
            session_id: format!("sid-{tmux}"),
            tmux_session: Some(tmux.into()),
            jsonl_path: Some(format!("/t/{tmux}.jsonl").into()),
            state,
            ..session_info()
        }
    }

    fn tmux_names(roster: &Roster) -> Vec<&str> {
        roster.entries.iter().map(|e| e.tmux.as_str()).collect()
    }

    #[test]
    fn a_session_gone_from_a_live_server_ended() {
        let mut roster = Roster::default();
        roster.observe(
            &census(7, &["hal-1", "hal-2"]),
            &[
                hosted("hal-1", SessionState::Idle),
                hosted("hal-2", SessionState::Idle),
            ],
        );

        roster.observe(
            &census(7, &["hal-2"]),
            &[hosted("hal-2", SessionState::Idle)],
        );

        assert_eq!(tmux_names(&roster), ["hal-2"]);
        assert!(roster.take_lost(Some(census(7, &[]).server)).is_empty());
    }

    #[test]
    fn a_session_whose_server_is_gone_was_lost() {
        let mut roster = Roster::default();
        roster.observe(
            &census(7, &["hal-1"]),
            &[hosted("hal-1", SessionState::Idle)],
        );

        // A new server, or none at all.
        assert_eq!(
            roster.clone().take_lost(Some(census(8, &[]).server)).len(),
            1
        );
        let lost = roster.take_lost(None);

        assert_eq!(lost[0].tmux, "hal-1");
        assert!(roster.entries.is_empty());
    }

    #[test]
    fn a_lost_session_survives_a_round_on_the_new_server() {
        let mut roster = Roster::default();
        roster.observe(
            &census(7, &["hal-1"]),
            &[hosted("hal-1", SessionState::Idle)],
        );

        roster.observe(&census(8, &[]), &[]);

        assert_eq!(roster.take_lost(Some(census(8, &[]).server)).len(), 1);
    }

    // The broker's workers are the broker's; a pane outside tmux has no host.
    #[test]
    fn only_hal_sessions_are_held() {
        let mut roster = Roster::default();
        let outside = SessionInfo {
            tmux_session: None,
            ..hosted("x", SessionState::Idle)
        };

        roster.observe(
            &census(7, &["halr-a-1", "mine"]),
            &[
                hosted("halr-a-1", SessionState::Idle),
                hosted("mine", SessionState::Idle),
                outside,
            ],
        );

        assert!(roster.entries.is_empty());
    }

    // A session that ended between the scan and the census is not taken in.
    #[test]
    fn a_session_the_server_no_longer_hosts_is_not_taken_in() {
        let mut roster = Roster::default();

        roster.observe(&census(7, &[]), &[hosted("hal-1", SessionState::Idle)]);

        assert!(roster.entries.is_empty());
    }

    #[test]
    fn an_agent_with_no_transcript_has_nothing_to_resume() {
        let mut roster = Roster::default();
        let fresh = SessionInfo {
            jsonl_path: None,
            ..hosted("hal-1", SessionState::Idle)
        };

        roster.observe(&census(7, &["hal-1"]), &[fresh]);

        assert!(roster.entries.is_empty());
    }

    #[test]
    fn a_working_session_is_told_to_continue() {
        let runtime = RecordingRuntime::default();
        let mut roster = Roster::default();
        roster.observe(
            &census(7, &["hal-1", "hal-2"]),
            &[
                hosted("hal-1", SessionState::Processing),
                hosted("hal-2", SessionState::WaitingForInput),
            ],
        );

        for entry in roster.take_lost(None) {
            entry.tenant.start(&entry.cwd, &runtime).unwrap();
        }

        let spawns = runtime.spawns.lock().unwrap();
        assert_eq!(spawns[0].resume.as_deref(), Some("Resume(\"sid-hal-1\")"));
        assert_eq!(spawns[0].initial_prompt.as_deref(), Some(CONTINUE));
        assert_eq!(spawns[1].initial_prompt, None);
    }

    /// The opening prompt each session lost from `roster` starts with.
    fn openings(roster: &mut Roster) -> Vec<Option<String>> {
        let runtime = RecordingRuntime::default();
        for entry in roster.take_lost(None) {
            entry.tenant.start(&entry.cwd, &runtime).unwrap();
        }
        let spawns = runtime.spawns.lock().unwrap();
        spawns.iter().map(|s| s.initial_prompt.clone()).collect()
    }

    // Only its own commands are gone. A session that waits for the user, or
    // asks something, lost nothing it has to know about.
    #[test]
    fn a_background_session_is_told_that_its_commands_stopped() {
        let states = [
            SessionState::Background,
            SessionState::WaitingForInput,
            SessionState::Question,
            SessionState::Idle,
        ];
        let names = ["hal-1", "hal-2", "hal-3", "hal-4"];
        let sessions: Vec<SessionInfo> = std::iter::zip(names, states)
            .map(|(name, state)| hosted(name, state))
            .collect();
        let mut roster = Roster::default();
        roster.observe(&census(7, &names), &sessions);

        assert_eq!(
            openings(&mut roster),
            [Some(COMMANDS_STOPPED.to_string()), None, None, None]
        );
    }

    #[test]
    fn a_held_background_session_starts_again_in_silence() {
        let mut roster = Roster::default();
        let mut holds = Holds::new();
        holds.toggle("sid-hal-1");
        roster.observe(
            &census(7, &["hal-1", "hal-2"]),
            &[
                hosted("hal-1", SessionState::Background),
                hosted("hal-2", SessionState::Background),
            ],
        );
        roster.respect(&holds);

        // The hold is gone by the time the session starts again.
        roster.respect(&Holds::new());

        assert_eq!(
            openings(&mut roster),
            [None, Some(COMMANDS_STOPPED.to_string())]
        );
    }

    // Lost again before the scanner saw it run, it has nothing new to hear.
    #[test]
    fn a_restart_is_told_once() {
        let mut roster = Roster::default();
        roster.observe(
            &census(7, &["hal-1"]),
            &[hosted("hal-1", SessionState::Background)],
        );
        let entry = roster.take_lost(None).remove(0);
        let revival = Revival {
            entry,
            outcome: Ok("hal-new".into()),
        };
        roster.readmit(&[revival], Some(census(8, &[]).server));

        assert_eq!(openings(&mut roster), [None]);
    }

    // hal-code's only prompt flag runs one turn and exits.
    #[test]
    fn hal_code_resumes_without_a_prompt() {
        let runtime = RecordingRuntime::default();
        let session = SessionInfo {
            kind: SessionKind::Agent(AgentKind::Harness),
            ..hosted("hal-1", SessionState::Processing)
        };

        Tenant::of(&session)
            .unwrap()
            .start("/tmp", &runtime)
            .unwrap();

        assert_eq!(runtime.spawns.lock().unwrap()[0].initial_prompt, None);
    }

    #[test]
    fn a_terminal_starts_as_a_new_shell_in_its_directory() {
        let runtime = RecordingRuntime::default();
        let terminal = SessionInfo {
            kind: SessionKind::Terminal,
            cwd: "/w".into(),
            jsonl_path: None,
            ..hosted("hal-sh-1", SessionState::Idle)
        };

        Tenant::of(&terminal)
            .unwrap()
            .start("/w", &runtime)
            .unwrap();

        assert_eq!(*runtime.terminals.lock().unwrap(), ["/w"]);
    }

    #[test]
    fn a_started_session_is_held_under_its_new_server_and_no_longer_working() {
        let mut roster = Roster::default();
        roster.observe(
            &census(7, &["hal-1"]),
            &[hosted("hal-1", SessionState::Processing)],
        );
        let entry = roster.take_lost(None).remove(0);
        let host = census(9, &[]).server;

        roster.readmit(
            &[Revival {
                entry,
                outcome: Ok("hal-new".into()),
            }],
            Some(host),
        );

        let Entry {
            tmux,
            server,
            tenant,
            ..
        } = &roster.entries[0];
        assert_eq!((tmux.as_str(), *server), ("hal-new", host));
        assert!(matches!(
            tenant,
            Tenant::Agent {
                interrupted: None,
                ..
            }
        ));
    }

    #[test]
    fn a_failed_start_is_tried_again_until_it_runs_out_of_attempts() {
        let mut roster = Roster::default();
        roster.observe(
            &census(7, &["hal-1"]),
            &[hosted("hal-1", SessionState::Idle)],
        );

        for _ in 0..MAX_ATTEMPTS {
            let lost = roster.take_lost(None);
            assert_eq!(lost.len(), 1);
            let failed: Vec<Revival> = lost
                .into_iter()
                .map(|entry| Revival {
                    entry,
                    outcome: Err(io::Error::other("no tmux")),
                })
                .collect();
            roster.readmit(&failed, None);
        }

        assert!(roster.entries.is_empty());
    }

    #[test]
    fn a_claude_session_of_another_home_waits_for_its_hal() {
        let tenant = Tenant::Agent {
            agent: "claude".into(),
            provider: AgentKind::Claude,
            resume: spawn::SessionTarget::Resume("s".into()),
            interrupted: None,
            claude_home: Some("/elsewhere/.claude".into()),
        };

        assert!(!tenant.belongs_here());
    }

    // An older hal kept `working` instead. Its sessions still start again.
    #[test]
    fn a_roster_from_an_older_hal_keeps_its_sessions() {
        let old = r#"{"entries":[{"tmux":"hal-1","cwd":"/w","server":{"pid":7,"started":1},
            "tenant":{"kind":"agent","agent":"codex","provider":"codex",
            "resume":{"resume":"s"},"working":true,"claude_home":null}}]}"#;

        let roster: Roster = serde_json::from_str(old).unwrap();

        assert_eq!(tmux_names(&roster), ["hal-1"]);
    }

    #[test]
    fn the_roster_reads_back_what_it_wrote() {
        let mut roster = Roster::default();
        roster.observe(
            &census(7, &["hal-1", "hal-sh-2"]),
            &[
                hosted("hal-1", SessionState::Processing),
                SessionInfo {
                    kind: SessionKind::Terminal,
                    ..hosted("hal-sh-2", SessionState::Idle)
                },
            ],
        );

        let raw = serde_json::to_string(&roster).unwrap();

        assert_eq!(serde_json::from_str::<Roster>(&raw).unwrap(), roster);
    }
}
