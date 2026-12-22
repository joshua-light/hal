//! What only a session's screen knows: the [`Dialog`] it has open.
//!
//! An agent writes a dialog to its transcript once it is answered, not while
//! it is open. Claude Code at least says *that* it waits, in its session
//! file; Codex says nothing anywhere, so without the screen a Codex session
//! that asks for a permission reads as idle.
//!
//! The parser knows the shape both draw — numbered choices, one of them under
//! the cursor, and a footer that names `esc` — and none of the wording.

use crate::agent::AgentKind;
use crate::models::{SessionInfo, SessionState};
use crate::platform::mux;
use serde::Serialize;

/// A question an agent put on its screen and waits on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Dialog {
    /// The heading Claude Code gives it: `Bash command`, `Ask · Dot style`.
    pub title: Option<String>,
    /// What the question is about: the command to run, the file to edit.
    pub body: Vec<String>,
    pub question: String,
    pub choices: Vec<Choice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub label: String,
    /// The rows under the label: its description, or the rest of a label
    /// too long for one row. The screen does not tell the two apart.
    pub detail: Option<String>,
}

impl Dialog {
    /// The dialog open in tmux session `tmux`, if there is one.
    pub fn open_in(tmux: &str) -> Option<Self> {
        Self::on(&mux::capture_pane(tmux))
    }

    /// The dialog drawn on `screen`, a pane's plain text.
    pub fn on(screen: &str) -> Option<Self> {
        let rows: Vec<&str> = screen.lines().collect();
        let list = ChoiceList::on(&rows)?;

        let above = &rows[..list.start];
        let rule = above.iter().rposition(|row| is_rule(row, '─'));
        let (title, body, question) = match rule {
            Some(rule) => ruled(&above[rule + 1..])?,
            None => open_topped(above)?,
        };
        Some(Self {
            title,
            body,
            question,
            choices: list.choices,
        })
    }

    /// The dialog in one line: what it is about when it says so, else what
    /// it asks. "Do you want to proceed?" alone tells nobody anything.
    pub fn headline(&self) -> String {
        let command = self.body.iter().find(|row| row.starts_with("$ "));
        match (&self.title, command.or(self.body.first())) {
            (Some(title), Some(about)) => format!("{title}: {about}"),
            (None, Some(about)) => format!("{} {about}", self.question),
            (_, None) => self.question.clone(),
        }
    }
}

/// Fill in what the screens know, for the sessions that need it: the dialog
/// of every session that asks, and whether a Codex session asks at all.
pub(super) fn read_dialogs(sessions: &mut [SessionInfo]) {
    for session in sessions {
        let Some(tmux) = session.tmux_session.as_deref() else {
            continue;
        };
        let asks = session.state == SessionState::Question;
        let silent = session.agent_kind() == Some(AgentKind::Codex)
            && session.state != SessionState::Inactive;
        if !asks && !silent {
            continue;
        }

        session.dialog = Dialog::open_in(tmux).map(Box::new);
        if session.dialog.is_some() {
            session.state = SessionState::Question;
        }
    }
}

type Parts = (Option<String>, Vec<String>, String);

/// The parts of a dialog under a rule, as Claude Code draws it: a title, the
/// body, and the question as the paragraph right above the choices.
fn ruled(rows: &[&str]) -> Option<Parts> {
    let mut paragraphs = paragraphs(rows);
    let question = paragraphs.pop()?.join(" ");
    let mut lines = paragraphs.into_iter().flatten();
    let title = lines.next();
    Some((title, lines.collect(), question))
}

/// The parts of a dialog with no rule above it, as Codex draws it: it starts
/// after the last row of the conversation, and its first row is the question.
fn open_topped(rows: &[&str]) -> Option<Parts> {
    let start = rows
        .iter()
        .rposition(|row| row.trim_start().starts_with(CONVERSATION_MARKS))
        .map_or(0, |mark| mark + 1);
    let mut lines = paragraphs(&rows[start..]).into_iter().flatten();
    let question = lines.next()?;
    Some((None, lines.collect(), question))
}

/// What the rows of a conversation start with, and those of a dialog don't.
const CONVERSATION_MARKS: [char; 6] = ['•', '›', '▸', '└', '⏺', '⎿'];

/// Runs of rows that say something, without the quote bar and the dashed
/// rules around a command.
fn paragraphs(rows: &[&str]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut open = false;
    for row in rows {
        let text = row.trim().trim_start_matches('│').trim();
        if text.is_empty() || is_rule(text, '╌') {
            open = false;
            continue;
        }
        if !open {
            out.push(Vec::new());
            open = true;
        }
        let words: Vec<&str> = text.split_whitespace().collect();
        out.last_mut()
            .expect("a paragraph is open")
            .push(words.join(" "));
    }
    out
}

/// The numbered choices of a dialog, and the row the first one is on.
struct ChoiceList {
    start: usize,
    choices: Vec<Choice>,
}

impl ChoiceList {
    /// The lowest list on screen with the cursor on one of its choices.
    fn on(rows: &[&str]) -> Option<Self> {
        let cursor = rows
            .iter()
            .rposition(|row| Numbered::of(row).is_some_and(|n| n.under_cursor))?;
        let start = rows[..=cursor]
            .iter()
            .rposition(|row| Numbered::of(row).is_some_and(|n| n.number == 1))?;

        let mut choices: Vec<Choice> = Vec::new();
        let mut end = start;
        for (at, row) in rows.iter().enumerate().skip(start) {
            match Numbered::of(row) {
                Some(n) if n.number == choices.len() + 1 => {
                    choices.push(Choice {
                        label: n.label.to_string(),
                        detail: None,
                    });
                    end = at;
                }
                // Rows under a choice belong to it until a blank one.
                None if at == end + 1 && !row.trim().is_empty() && !is_rule(row, '─') => {
                    let choice = choices.last_mut().expect("the list starts with a choice");
                    let detail = choice.detail.get_or_insert_default();
                    if !detail.is_empty() {
                        detail.push(' ');
                    }
                    detail.push_str(row.trim());
                    end = at;
                }
                _ => {}
            }
        }

        // The agent's input row can hold a numbered list too. It has a rule
        // below it, and no footer that says how to leave.
        let footer = &rows[end + 1..];
        let is_dialog = choices.len() > 1
            && !footer.iter().any(|row| is_rule(row, '─'))
            && footer.iter().any(|row| row.contains("esc "));
        is_dialog.then_some(Self { start, choices })
    }
}

/// A row that reads `1. Label`, behind the cursor or not.
struct Numbered<'a> {
    number: usize,
    label: &'a str,
    under_cursor: bool,
}

impl<'a> Numbered<'a> {
    fn of(row: &'a str) -> Option<Self> {
        let row = row.trim();
        let (rest, under_cursor) = match row.strip_prefix(['❯', '›']) {
            Some(rest) => (rest.trim_start(), true),
            None => (row, false),
        };
        let (number, label) = rest.split_once(". ")?;
        Some(Self {
            number: number.parse().ok()?,
            label: label.trim(),
            under_cursor,
        })
    }
}

/// A horizontal line of `dash` alone, long enough to be drawn on purpose.
fn is_rule(row: &str, dash: char) -> bool {
    let row = row.trim();
    row.chars().count() >= 20 && row.chars().all(|c| c == dash)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(dialog: &Dialog) -> Vec<&str> {
        dialog.choices.iter().map(|c| c.label.as_str()).collect()
    }

    #[test]
    fn a_question_has_its_words_and_choices() {
        let dialog = Dialog::on(include_str!("fixtures/claude_question.txt")).unwrap();

        assert_eq!(
            dialog.question,
            "Which dot should a background session have?"
        );
        assert_eq!(
            labels(&dialog),
            ["Steady white", "Blinking white", "Type something else"]
        );
        assert_eq!(
            dialog.choices[0].detail.as_deref(),
            Some("The dot for a background session stays lit without changing.")
        );
        assert_eq!(dialog.headline(), dialog.question);
    }

    #[test]
    fn a_long_question_is_joined_across_its_rows() {
        let dialog = Dialog::on(include_str!("fixtures/claude_two_questions.txt")).unwrap();

        assert!(dialog.question.starts_with("Should the database migration"));
        assert!(dialog.question.ends_with("order of the release steps."));
        assert_eq!(labels(&dialog), ["Now", "After", "Type something else"]);
    }

    // "Do you want to proceed?" says nothing: the headline is the command.
    #[test]
    fn a_permission_says_what_it_is_for() {
        let dialog = Dialog::on(include_str!("fixtures/claude_permission.txt")).unwrap();

        assert_eq!(dialog.question, "Do you want to proceed?");
        assert_eq!(dialog.title.as_deref(), Some("Bash command"));
        assert!(dialog.body[1].starts_with("touch probe-file && curl"));
        assert_eq!(dialog.choices.len(), 4);
        assert_eq!(
            dialog.headline(),
            "Bash command: Create probe-file and download example.com to probe.html"
        );
    }

    #[test]
    fn a_plan_is_a_dialog() {
        let dialog = Dialog::on(include_str!("fixtures/claude_plan.txt")).unwrap();

        assert_eq!(dialog.title, None);
        assert_eq!(dialog.headline(), "Would you like to proceed?");
        assert_eq!(dialog.choices.len(), 3);
    }

    #[test]
    fn codex_asks_with_no_rule_above() {
        let dialog = Dialog::on(include_str!("fixtures/codex_permission.txt")).unwrap();

        assert_eq!(
            dialog.headline(),
            "Would you like to run the following command? $ touch codex-probe-file"
        );
        assert_eq!(dialog.choices.len(), 3);
    }

    // The same list typed into the input row, or printed in a reply, is not
    // a dialog: sending to that session is fine.
    #[test]
    fn a_numbered_list_elsewhere_is_no_dialog() {
        let rule = "─".repeat(60);
        let typed = format!("{rule}\n❯ 1. one\n  2. two\n{rule}\n  esc to interrupt\n");
        assert_eq!(Dialog::on(&typed), None);

        let printed = format!("⏺ Steps:\n  1. one\n  2. two\n\n{rule}\n❯\n{rule}\n  esc \n");
        assert_eq!(Dialog::on(&printed), None);
        assert_eq!(Dialog::on(""), None);
    }
}
