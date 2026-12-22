//! Which questions are news: what the hub says out loud when a session starts
//! to ask while nobody looks at the hub.

use crate::app::App;
use crate::holds::Holds;
use crate::models::{SessionInfo, SessionState};
use std::collections::HashMap;

/// A session that started to ask, and what it asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub session: String,
    pub text: String,
}

/// The questions open at the last scan, and those that opened with it.
#[derive(Default)]
pub struct Questions {
    /// Session id to when it began to ask. `None` before the first scan: a
    /// question older than the hub is not news.
    open: Option<HashMap<String, Option<u64>>>,
    news: Vec<Question>,
}

impl Questions {
    /// Take in a scan. A held session asks nobody.
    pub(crate) fn note(&mut self, sessions: &[SessionInfo], holds: &Holds) {
        let asking = sessions
            .iter()
            .filter(|s| s.state == SessionState::Question && !holds.contains(&s.session_id));

        let mut open = HashMap::new();
        for session in asking {
            let id = &session.session_id;
            let news = self
                .open
                .as_ref()
                .is_some_and(|before| before.get(id) != Some(&session.state_since));
            if news {
                self.news.push(Question {
                    session: session.label(),
                    text: session
                        .activity()
                        .unwrap_or_else(|| "waits for an answer".into()),
                });
            }
            open.insert(id.clone(), session.state_since);
        }
        self.open = Some(open);
    }
}

impl App {
    /// The questions to post as desktop notifications, each once. None while
    /// the hub's window has the focus: the blue dot is in front of the user.
    pub fn take_question_news(&mut self) -> Vec<Question> {
        let news = std::mem::take(&mut self.sessions.questions.news);
        let heard = self.window_focused || !crate::config::get().ui.notify_questions;
        if heard {
            return Vec::new();
        }
        news
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(state: SessionState, since: u64) -> SessionInfo {
        SessionInfo {
            session_id: "a-1".into(),
            title: Some("Fix auth".into()),
            last_reply: Some("Which branch?".into()),
            state,
            state_since: Some(since),
            ..crate::test_util::session_info()
        }
    }

    fn news(questions: &mut Questions, session: SessionInfo) -> usize {
        questions.note(&[session], &Holds::new());
        std::mem::take(&mut questions.news).len()
    }

    #[test]
    fn a_question_is_news_once() {
        let mut q = Questions::default();
        assert_eq!(news(&mut q, session(SessionState::Processing, 1)), 0);
        assert_eq!(news(&mut q, session(SessionState::Question, 2)), 1);
        assert_eq!(news(&mut q, session(SessionState::Question, 2)), 0);
        // Answered and asked again between two scans.
        assert_eq!(news(&mut q, session(SessionState::Question, 5)), 1);
    }

    #[test]
    fn a_question_older_than_the_hub_is_not_news() {
        let mut q = Questions::default();
        assert_eq!(news(&mut q, session(SessionState::Question, 1)), 0);
    }

    #[test]
    fn a_held_session_asks_nobody() {
        let mut q = Questions::default();
        let mut holds = Holds::new();
        holds.toggle("a-1");
        q.note(&[session(SessionState::Processing, 1)], &holds);
        q.note(&[session(SessionState::Question, 2)], &holds);
        assert!(q.news.is_empty());
    }

    #[test]
    fn a_focused_window_needs_no_notification() {
        let mut app = App::new();
        for (focused, expected) in [(true, 0), (false, 1)] {
            app.window_focused = focused;
            app.sessions.questions = Questions::default();
            app.update_sessions(vec![session(SessionState::Processing, 1)]);
            app.update_sessions(vec![session(SessionState::Question, 2)]);
            assert_eq!(app.take_question_news().len(), expected);
        }
    }
}
