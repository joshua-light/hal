//! Talking to live sessions: what `hal session` does, for a script or for an
//! agent that looks after other agents.

use super::OpError;
use crate::agent::AgentKind;
use crate::holds::Holds;
use crate::models::{SessionInfo, SessionState};
use crate::platform::mux;
use crate::send;
use crate::sessions::news::News;
use crate::sessions::scanner;
use crate::sessions::screen::Dialog;
use std::time::{Duration, Instant};

/// How long a wait lets pass between two looks while nothing is there: an
/// agent waits for hours, and a scan costs some CPU even when idle.
const LOOK_EVERY: Duration = Duration::from_secs(5);

/// How long a session has to stay where it was found to count (see
/// [`Wait::run`]).
const SETTLES_IN: Duration = Duration::from_secs(2);

/// How long a prompted session has to start on the prompt.
const START_WITHIN: Duration = Duration::from_secs(10);

/// Every session with a process behind it.
pub fn live() -> Vec<SessionInfo> {
    let mut sessions = scanner::scan_sessions();
    sessions.retain(|s| s.state != SessionState::Inactive);
    sessions
}

/// The one of `sessions` that `name` means: a session id or the start of
/// one, a tmux session, or a title. Titles repeat, so a name that fits
/// several is refused, with the ids that would settle it.
pub fn find<'a>(sessions: &'a [SessionInfo], name: &str) -> Result<&'a SessionInfo, OpError> {
    let exact = sessions
        .iter()
        .find(|s| s.session_id == name || s.tmux_session.as_deref() == Some(name));
    if let Some(session) = exact {
        return Ok(session);
    }

    let fits = |s: &&SessionInfo| {
        let title = s.title.as_deref().unwrap_or_default();
        (name.len() >= 4 && s.session_id.starts_with(name)) || title.eq_ignore_ascii_case(name)
    };
    let fitting: Vec<&SessionInfo> = sessions.iter().filter(fits).collect();
    match fitting[..] {
        [] => Err(OpError::NotFound(format!("no live session: {name}"))),
        [session] => Ok(session),
        _ => {
            let ids: Vec<&str> = fitting.iter().map(|s| s.session_id.as_str()).collect();
            Err(OpError::conflict_with_recipe(
                format!("{} live sessions are called {name}", fitting.len()),
                format!("name one by its id: {}", ids.join(", ")),
            ))
        }
    }
}

/// What a session is followed by from one scan to the next. `/clear` gives a
/// Claude session a new id, and so does a Codex one's first transcript; the
/// tmux session around it stays.
fn handle(session: &SessionInfo) -> &str {
    session
        .tmux_session
        .as_deref()
        .unwrap_or(&session.session_id)
}

/// The last `rows` rows of the session's screen and scrollback, without the
/// blank ones at the end and with runs of them folded into one.
pub fn screen(session: &SessionInfo, rows: usize) -> Result<String, OpError> {
    let text = mux::capture_history(hosted(session)?, rows);
    let mut lines: Vec<&str> = Vec::new();
    for line in text.trim_end().lines().map(str::trim_end) {
        let repeats_a_gap = line.is_empty() && lines.last().is_none_or(|l| l.is_empty());
        if !repeats_a_gap {
            lines.push(line);
        }
    }
    let first = lines.len().saturating_sub(rows);
    Ok(lines[first..].join("\n"))
}

/// What became of a prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    /// The session works on it.
    Started,
    /// The session was in a turn, and takes it up after that.
    Queued,
    /// It was typed and submitted, but no turn began: a slash command that
    /// needs none, or a prompt the agent did not take.
    Unanswered,
}

impl Sent {
    pub fn as_str(self) -> &'static str {
        match self {
            Sent::Started => "started",
            Sent::Queued => "queued",
            Sent::Unanswered => "unanswered",
        }
    }
}

/// Type `text` into the session and submit it.
///
/// Refused while a dialog is open: its keys are the choices, so a prompt
/// would answer the question with whatever it happens to spell, and Enter
/// would confirm. Refused too when the input row holds something already,
/// which the prompt would be glued to.
pub fn send(session: &SessionInfo, text: &str) -> Result<Sent, OpError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(OpError::Usage("the prompt is empty".into()));
    }
    let tmux = hosted(session)?;

    // The scan is a moment old; the screen is what the keys will meet.
    let dialog = Dialog::open_in(tmux);
    if dialog.is_some() || session.state == SessionState::Question {
        let asks = dialog
            .map(|d| d.headline())
            .or_else(|| session.activity())
            .unwrap_or_default();
        return Err(OpError::conflict_with_recipe(
            format!("not sent: {} asks: {asks}", session.label()),
            format!("answer it first: `hal session read {tmux}` shows the choices"),
        ));
    }
    let draws_known_input = matches!(
        session.agent_kind(),
        Some(AgentKind::Claude | AgentKind::Codex)
    );
    if draws_known_input && !send::pane_ready_for_input(tmux) {
        return Err(OpError::conflict_with_recipe(
            format!(
                "not sent: no empty input row in {}: somebody typed there, or a menu is open",
                session.label()
            ),
            format!("see it with `hal session read {tmux}`"),
        ));
    }

    send::send_prompt(tmux, text).map_err(|e| OpError::Other(format!("send: {e}")))?;
    if session.state == SessionState::Processing {
        return Ok(Sent::Queued);
    }
    Ok(if starts_within(session, START_WITHIN) {
        Sent::Started
    } else {
        Sent::Unanswered
    })
}

/// Whether the session leaves the state it was prompted in before `limit`.
fn starts_within(before: &SessionInfo, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(500));
        let moved = live()
            .iter()
            .find(|s| handle(s) == handle(before))
            .is_some_and(|now| {
                now.state == SessionState::Processing || now.stay() != before.stay()
            });
        if moved {
            return true;
        }
    }
    false
}

/// A wait for sessions to reach one of `states`.
pub struct Wait {
    /// The sessions to watch, as [`find`] reads them. Empty means every live
    /// one the user did not put on hold.
    pub names: Vec<String>,
    pub states: Vec<SessionState>,
    /// Whose memory decides what is new (see [`News`]). Without one, a
    /// session already in the state ends the wait at once.
    pub news: Option<News>,
    pub limit: Option<Duration>,
}

impl Wait {
    /// Block until at least one session is there, and return those that are.
    /// Empty when `limit` ran out first.
    ///
    /// A session counts once two looks in a row find it in the same stay: a
    /// turn that ends and goes on by itself, because a prompt was queued or a
    /// background task reported, is not worth waking anyone for.
    pub fn run(mut self) -> Result<Vec<SessionInfo>, OpError> {
        let handles: Vec<String> = {
            let sessions = live();
            let found: Result<Vec<_>, _> = self
                .names
                .iter()
                .map(|name| find(&sessions, name).map(|s| handle(s).to_string()))
                .collect();
            found?
        };
        let deadline = self.limit.map(|limit| Instant::now() + limit);
        let mut seen: Vec<SessionInfo> = Vec::new();
        loop {
            let sessions = live();
            if let Some(gone) = handles
                .iter()
                .find(|h| !sessions.iter().any(|s| handle(s) == **h))
            {
                return Err(OpError::NotFound(format!("the session ended: {gone}")));
            }

            let there = self.there(&sessions, &handles);
            let settled: Vec<SessionInfo> = there
                .iter()
                .filter(|now| {
                    seen.iter().any(|before| {
                        before.session_id == now.session_id && before.stay() == now.stay()
                    })
                })
                .cloned()
                .collect();
            if !settled.is_empty() {
                if let Some(news) = &mut self.news {
                    news.tell(&settled, &sessions)
                        .map_err(|e| OpError::Other(format!("remember what was told: {e}")))?;
                }
                return Ok(settled);
            }
            seen = there;

            if deadline.is_some_and(|at| Instant::now() >= at) {
                return Ok(Vec::new());
            }
            std::thread::sleep(if seen.is_empty() {
                LOOK_EVERY
            } else {
                SETTLES_IN
            });
        }
    }

    /// The watched `sessions` that are in one of the states and are news.
    fn there(&self, sessions: &[SessionInfo], handles: &[String]) -> Vec<SessionInfo> {
        let holds = Holds::load();
        sessions
            .iter()
            .filter(|s| match handles {
                [] => !holds.contains(&s.session_id),
                handles => handles.iter().any(|h| h == handle(s)),
            })
            .filter(|s| self.states.contains(&s.state))
            .filter(|s| self.news.as_ref().is_none_or(|news| news.is_new(s)))
            .cloned()
            .collect()
    }
}

/// The tmux session behind `session`: without one there is no screen to read
/// and nowhere to type.
fn hosted(session: &SessionInfo) -> Result<&str, OpError> {
    session
        .tmux_session
        .as_deref()
        .ok_or_else(|| OpError::Conflict {
            msg: format!("{} runs outside tmux", session.label()),
            recipe: None,
        })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::test_util::{session_info, with_temp_home};

    fn session(id: &str, title: &str, state: SessionState) -> SessionInfo {
        SessionInfo {
            session_id: id.into(),
            title: Some(title.into()),
            tmux_session: Some(format!("hal-{title}")),
            state,
            state_since: Some(1),
            ..session_info()
        }
    }

    #[test]
    fn a_session_is_found_by_id_tmux_or_title() {
        let all = [
            session("aaaa-1", "Fix", SessionState::Idle),
            session("aaaa-2", "Twice", SessionState::Idle),
            session("bbbb-3", "twice", SessionState::Idle),
        ];
        for name in ["aaaa-1", "hal-Fix", "fix"] {
            assert_eq!(find(&all, name).unwrap().session_id, "aaaa-1", "{name}");
        }
        assert_eq!(find(&all, "bbbb").unwrap().session_id, "bbbb-3");
        for shared in ["aaaa", "TWICE"] {
            assert!(
                matches!(find(&all, shared), Err(OpError::Conflict { .. })),
                "{shared}"
            );
        }
        // Three characters are a guess, not an id.
        assert!(matches!(find(&all, "bbb"), Err(OpError::NotFound(_))));
    }

    #[test]
    fn a_question_takes_no_prompt() {
        let asking = session("a", "a-tmux-that-is-not-there", SessionState::Question);
        assert!(matches!(
            send(&asking, "go on"),
            Err(OpError::Conflict { .. })
        ));
    }

    #[test]
    fn a_held_session_is_waited_for_only_by_name() {
        with_temp_home(|| {
            Holds::load().toggle("held");
            let all = [
                session("held", "Parked", SessionState::WaitingForInput),
                session("free", "Free", SessionState::WaitingForInput),
                session("busy", "Busy", SessionState::Processing),
            ];
            let wait = Wait {
                names: Vec::new(),
                states: vec![SessionState::WaitingForInput],
                news: None,
                limit: None,
            };

            let ids = |there: Vec<SessionInfo>| -> Vec<String> {
                there.into_iter().map(|s| s.session_id).collect()
            };
            assert_eq!(ids(wait.there(&all, &[])), ["free"]);
            assert_eq!(ids(wait.there(&all, &["hal-Parked".into()])), ["held"]);
        });
    }
}
