//! `hal session ...` — the live sessions, for a script or an agent that
//! looks after other agents. The hub shows the same to the user; these verbs
//! are the way in for everybody else, so nobody has to know how a dialog is
//! drawn or how long to pause before Enter.

use super::{flags::leading_names, parse_flags, piped_stdin, print_json, CliError};
use hal_lib::holds::Holds;
use hal_lib::models::{SessionInfo, SessionState};
use hal_lib::ops::session::{self, Wait};
use hal_lib::sessions::listing::Listing;
use hal_lib::sessions::news::News;
use std::time::Duration;

const VERBS: &str = "`list`, `read`, `send` or `wait`";

/// Rows `read` prints unless told otherwise: a screen and a little above it.
const READ_ROWS: usize = 60;

pub(crate) fn session_subcommand(args: &[String]) -> Result<(), CliError> {
    let (verb, rest) = args
        .split_first()
        .ok_or_else(|| CliError::Usage(format!("session <verb>: missing verb (try {VERBS})")))?;
    match verb.as_str() {
        "list" => list(rest),
        "read" => read(rest),
        "send" => send(rest),
        "wait" => wait(rest),
        other => Err(CliError::Usage(format!(
            "unknown session verb: {other} (try {VERBS})"
        ))),
    }
}

/// `hal session list`
fn list(args: &[String]) -> Result<(), CliError> {
    parse_flags(args)?;
    print_json(&serde_json::json!({ "ok": true, "sessions": listed(&session::live()) }));
    Ok(())
}

/// `hal session read SESSION [--lines N] [--json]`
fn read(args: &[String]) -> Result<(), CliError> {
    let (name, flags) = one_name(args)?;
    let f = parse_flags(flags)?;
    let sessions = session::live();
    let session = session::find(&sessions, name)?;
    let screen = session::screen(session, f.lines.unwrap_or(READ_ROWS))?;
    if f.json {
        let mut out = Listing(session).json();
        out["ok"] = true.into();
        out["screen"] = screen.into();
        print_json(&out);
        return Ok(());
    }

    println!("── {} · {}", session.label(), session.state);
    if let Some(activity) = session.activity() {
        println!("{activity}");
    }
    println!("──");
    println!("{screen}");
    Ok(())
}

/// `hal session send SESSION [--text TEXT]`
fn send(args: &[String]) -> Result<(), CliError> {
    let (name, flags) = one_name(args)?;
    let f = parse_flags(flags)?;
    let text = match f.text {
        Some(text) => text,
        None => piped_stdin()?,
    };
    let sessions = session::live();
    let session = session::find(&sessions, name)?;
    let sent = session::send(session, &text)?;
    print_json(&serde_json::json!({
        "ok": true,
        "session_id": session.session_id,
        "title": session.title,
        "prompt": sent.as_str(),
    }));
    Ok(())
}

/// `hal session wait [SESSION...] [--until STATES] [--as READER]
/// [--wait-secs N]`
fn wait(args: &[String]) -> Result<(), CliError> {
    let (names, flags) = leading_names(args);
    let f = parse_flags(flags)?;
    let news = match f.reader.as_deref() {
        None => None,
        Some(name) => Some(
            News::of_reader(name)
                .ok_or_else(|| CliError::Usage(format!("--as: not a usable name: {name:?}")))?,
        ),
    };
    let reached = Wait {
        names: names.to_vec(),
        states: states(f.until.as_deref().unwrap_or("question,waiting"))?,
        news,
        limit: f.wait_secs.map(Duration::from_secs),
    }
    .run()?;
    print_json(&serde_json::json!({
        "ok": true,
        "timed_out": reached.is_empty(),
        "sessions": listed(&reached),
    }));
    Ok(())
}

/// Each session as [`Listing`] prints it, and whether the user parked it.
fn listed(sessions: &[SessionInfo]) -> Vec<serde_json::Value> {
    let holds = Holds::load();
    sessions
        .iter()
        .map(|s| {
            let mut out = Listing(s).json();
            out["held"] = holds.contains(&s.session_id).into();
            out
        })
        .collect()
}

fn one_name(args: &[String]) -> Result<(&str, &[String]), CliError> {
    match leading_names(args) {
        ([name], flags) => Ok((name, flags)),
        _ => Err(CliError::Usage(
            "name one session: its id, tmux name or title".into(),
        )),
    }
}

/// `question,waiting` as states. A session that ended cannot be waited for:
/// it is no longer among the live ones, and ends a wait by name on its own.
fn states(words: &str) -> Result<Vec<SessionState>, CliError> {
    words
        .split(',')
        .map(|word| match word.trim() {
            "question" => Ok(SessionState::Question),
            "waiting" => Ok(SessionState::WaitingForInput),
            "background" => Ok(SessionState::Background),
            "processing" => Ok(SessionState::Processing),
            "idle" => Ok(SessionState::Idle),
            other => Err(CliError::Usage(format!(
                "--until {other}: expected question, waiting, background, processing or idle"
            ))),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::argv;

    #[test]
    fn a_verb_needs_exactly_one_name() {
        for args in [argv(&["read"]), argv(&["send", "a", "b", "--text", "x"])] {
            let err = session_subcommand(&args).unwrap_err();
            assert!(matches!(err, CliError::Usage(_)), "{err:?}");
        }
    }

    #[test]
    fn until_takes_the_words_of_the_listing() {
        assert_eq!(
            states("question, waiting").unwrap(),
            [SessionState::Question, SessionState::WaitingForInput]
        );
        assert!(matches!(states("done"), Err(CliError::Usage(_))));
    }

    #[test]
    fn a_reader_is_named_like_an_agent() {
        let err = session_subcommand(&argv(&["wait", "--as", "../x"])).unwrap_err();
        assert!(matches!(err, CliError::Usage(_)), "{err:?}");
    }
}
