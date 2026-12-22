//! `hal board ...` — the personal Tasks board (`lib/src/tasks/`).
//!
//! `add` mints a card in To-Do the way the `a` key does in the TUI. It exists
//! so a script can hand the user a card — the escalation record — and then
//! open it with a `hal://task` link, which only ever addresses a card that
//! already exists.
//!
//! `note` and `notes` are how a task session writes on the card and reads
//! what was written: the brief it agreed with the user, the branch it built,
//! what verification found. The notes are the same `note` attachments the
//! `p` key pastes, so they show on the board where the user already looks,
//! and `hal open` refuses a hand-over for a card that has none.

use super::{parse_flags, piped_stdin, print_json, CliError};
use hal_lib::ops;
use hal_lib::tasks::store::{self, TaskPriority};
use hal_lib::tasks::{parse_tags, PersonalBoard};

const VERBS: &str = "`add`, `show`, `start`, `note`, `notes` or `done`";

pub(crate) fn board_subcommand(args: &[String]) -> Result<(), CliError> {
    let (verb, rest) = args
        .split_first()
        .ok_or_else(|| CliError::Usage(format!("board <verb>: missing verb (try {})", VERBS)))?;
    match verb.as_str() {
        "add" => board_add(rest),
        "show" => board_show(rest),
        "start" => board_start(rest),
        "note" => board_note(rest),
        "notes" => board_notes(rest),
        "done" => board_done(rest),
        other => Err(CliError::Usage(format!(
            "unknown board verb: {} (try {})",
            other, VERBS
        ))),
    }
}

/// `hal board add --text TEXT [--title TEXT] [--tags "a b"] [--priority
/// p1..p4] [--kind WORD]`
///
/// The card lands in To-Do with no session; nothing is spawned. Emits
/// `{"ok":true,"task_id":"tk-…"}`. `--kind` is the deliverable the task
/// router places the card by, and must be one the config declares — the same
/// list the board's `T` picker offers.
fn board_add(args: &[String]) -> Result<(), CliError> {
    let f = parse_flags(args)?;
    let text = f
        .text
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| CliError::Usage("--text is required".into()))?;
    let tags = f.tags.as_deref().map(parse_tags).unwrap_or_default();
    let priority = match f.priority.as_deref() {
        None => TaskPriority::default(),
        Some(p) => parse_priority(p)?,
    };
    let kind = match f.kind.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        None => None,
        Some(kind) => Some(known_kind(kind)?),
    };

    let mut board =
        PersonalBoard::load_result().map_err(|e| CliError::Other(format!("load board: {}", e)))?;
    let task_id = board
        .add_configured(text, tags, priority)
        .map_err(|e| CliError::Other(format!("write card: {}", e)))?
        .expect("non-empty text yields a card");
    if let Some(kind) = kind {
        board
            .set_kind(&task_id, Some(kind))
            .map_err(|e| CliError::Other(format!("write kind: {}", e)))?;
    }
    if let Some(title) = f.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        store::set_task_title(&task_id, title)
            .map_err(|e| CliError::Other(format!("write title: {}", e)))?;
    }

    print_json(&serde_json::json!({
        "ok": true,
        "task_id": task_id,
        "status": "todo",
    }));
    Ok(())
}

/// `hal board show --task ID [--json]`
///
/// The card as its agent was briefed ([`hal_lib::tasks::brief`]), so a
/// session can read it again after the opening prompt scrolled away.
/// `--json` emits `{"ok":true,"task_id",…,"name","status","description",
/// "task_md","attachments":[{kind,path,caption,added_at}…]}`.
fn board_show(args: &[String]) -> Result<(), CliError> {
    let f = parse_flags(args)?;
    let task_id = super::require_task(&f)?;
    let card = store::read_task_state(&task_id)
        .map_err(|e| CliError::Other(format!("read card {}: {}", task_id, e)))?;
    if !f.json {
        println!("{}", hal_lib::tasks::brief(&card));
        return Ok(());
    }
    let attachments: Vec<serde_json::Value> = card
        .artifacts
        .iter()
        .map(|a| {
            serde_json::json!({
                "kind": a.kind,
                "path": a.path,
                "caption": a.caption,
                "added_at": a.added_at,
            })
        })
        .collect();
    print_json(&serde_json::json!({
        "ok": true,
        "task_id": card.task_id,
        "name": card.name(),
        "status": card.status.as_str(),
        "description": card.prompt,
        "task_md": store::task_md_file(&card.task_id).map(|p| p.display().to_string()),
        "attachments": attachments,
    }));
    Ok(())
}

/// `hal board start --task ID [--kind WORD]`
///
/// Put a card in progress. hal starts nothing itself: an agent that watches
/// the board picks the card up, by its kind. Emits
/// `{"ok":true,"task_id":…,"status":"running","kind":…}`; a null kind is
/// worth a look, since a router has nothing to place such a card by.
fn board_start(args: &[String]) -> Result<(), CliError> {
    let f = parse_flags(args)?;
    let task_id = super::require_task(&f)?;
    let kind = f.kind.as_deref().map(known_kind).transpose()?;
    let state = ops::task::task_start(&task_id, kind)?;
    print_json(&serde_json::json!({
        "ok": true,
        "task_id": state.task_id,
        "status": state.status.as_str(),
        "kind": state.kind,
    }));
    Ok(())
}

/// `hal board note --task ID [--text TEXT]`
///
/// Append a note to the card: `--text`, or stdin when there is none, so a
/// long brief can arrive as a heredoc without a temp file. The note lands
/// as a `<ts>-note.md` in the card's artifacts dir, captioned by its first
/// line. Emits `{"ok":true,"task_id":…,"note":{…},"count":N,"status":"…"}`.
/// The status is echoed because a note can move the card: a `PR:` note
/// carries it to Review, where what wants reading is kept apart from what
/// wants an answer.
fn board_note(args: &[String]) -> Result<(), CliError> {
    let f = parse_flags(args)?;
    let task_id = super::require_task(&f)?;
    let text = match f.text.clone() {
        Some(text) => text,
        None => piped_stdin()?,
    };
    let state = ops::task::task_artifact_add_text(&task_id, &text, "cli")?;
    let added = state.artifacts.last().expect("just pushed");
    print_json(&serde_json::json!({
        "ok": true,
        "task_id": state.task_id,
        "note": {
            "path": added.path,
            "caption": added.caption,
            "added_at": added.added_at,
        },
        "count": state.artifacts.iter().filter(|a| a.kind == "note").count(),
        "status": state.status.as_str(),
    }));
    Ok(())
}

/// `hal board notes --task ID [--json]`
///
/// The record a session reads before it acts on a card: the user's
/// Description as it is now, then the notes in attach order. Plain output
/// puts the Description under its own rule and separates notes by a dated
/// one; `--json` emits
/// `{"ok":true,"description":…,"notes":[{added_at,caption,path,text}…]}`.
fn board_notes(args: &[String]) -> Result<(), CliError> {
    let f = parse_flags(args)?;
    let task_id = super::require_task(&f)?;
    let ops::task::Record { description, notes } = ops::task::task_record(&task_id)?;
    if f.json {
        let arr: Vec<serde_json::Value> = notes
            .iter()
            .map(|n| {
                serde_json::json!({
                    "added_at": n.added_at,
                    "caption": n.caption,
                    "path": n.path,
                    "text": n.text,
                })
            })
            .collect();
        print_json(&serde_json::json!({
            "ok": true,
            "task_id": task_id,
            "description": description,
            "notes": arr,
        }));
        return Ok(());
    }
    println!("── Description (the user's words; the notes are measured against it)");
    println!("{}", description);
    for note in &notes {
        println!();
        println!("── {} · {}", when(note.added_at), note.path);
        println!("{}", note.text);
    }
    Ok(())
}

/// `hal board done --task ID [--text NOTE]`
///
/// What Done on the board does, for the session whose work it was: the
/// closing note, the card to Done, and the card's broker seat given back,
/// so the session ends a few seconds after it says so. A card that still
/// waits on the user is refused. Emits
/// `{"ok":true,"task_id":…,"status":"done","stopped":[worker…]}`.
fn board_done(args: &[String]) -> Result<(), CliError> {
    let f = parse_flags(args)?;
    let task_id = super::require_task(&f)?;
    let state = ops::task::task_finish(&task_id, f.text.as_deref())?;
    let stopped = super::resource::stop_task(&state.task_id, "card done")?;
    print_json(&serde_json::json!({
        "ok": true,
        "task_id": state.task_id,
        "status": state.status.as_str(),
        "stopped": stopped,
    }));
    Ok(())
}

fn when(unix_secs: i64) -> String {
    chrono::DateTime::from_timestamp(unix_secs, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| unix_secs.to_string())
}

/// A kind is only a kind if `[tasks].kinds` says so: one list behind the
/// board picker, this flag, and the routing table the agent reads.
fn known_kind(kind: &str) -> Result<String, CliError> {
    hal_lib::config::get()
        .tasks
        .known_kind(kind)
        .map_err(|why| CliError::Usage(format!("--kind: {}", why)))
}

fn parse_priority(s: &str) -> Result<TaskPriority, CliError> {
    match s.to_ascii_lowercase().as_str() {
        "p1" => Ok(TaskPriority::P1),
        "p2" => Ok(TaskPriority::P2),
        "p3" => Ok(TaskPriority::P3),
        "p4" => Ok(TaskPriority::P4),
        other => Err(CliError::Usage(format!(
            "--priority {}: expected p1, p2, p3 or p4",
            other
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{argv, with_tempdir_home};
    use hal_lib::tasks::store::TaskStatus;

    #[test]
    fn add_mints_a_todo_card_with_its_metadata() {
        with_tempdir_home(|| {
            board_add(&argv(&[
                "--text",
                "Repair agent meetings: halted on daily budget",
                "--title",
                "Repair: meetings",
                "--tags",
                "repair agents",
                "--priority",
                "p1",
            ]))
            .expect("add succeeds");

            let board = PersonalBoard::load();
            let card = board.tasks().first().expect("one card");
            assert!(card.task_id.starts_with("tk-"));
            assert_eq!(card.status, TaskStatus::Backlog);
            assert_eq!(card.prompt, "Repair agent meetings: halted on daily budget");
            assert_eq!(card.title.as_deref(), Some("Repair: meetings"));
            assert_eq!(card.tags, vec!["repair", "agents"]);
            assert_eq!(card.priority, TaskPriority::P1);
            assert!(card.tmux.is_none(), "add spawns nothing");
        });
    }

    #[test]
    fn notes_are_read_back_in_attach_order() {
        with_tempdir_home(|| {
            board_add(&argv(&["--text", "Cache research"])).expect("add");
            let id = PersonalBoard::load().tasks()[0].task_id.clone();
            board_note(&argv(&[
                "--task",
                &id,
                "--text",
                "Problem: the cache is cold",
            ]))
            .expect("first note");
            board_note(&argv(&[
                "--task",
                &id,
                "--text",
                "Candidate: branch fix/cache",
            ]))
            .expect("second note");

            let notes = ops::task::task_notes(&id).expect("notes");
            let texts: Vec<&str> = notes.iter().map(|n| n.text.as_str()).collect();
            assert_eq!(
                texts,
                ["Problem: the cache is cold", "Candidate: branch fix/cache"]
            );
            assert_eq!(
                notes[0].caption.as_deref(),
                Some("Problem: the cache is cold")
            );
            assert!(board_notes(&argv(&["--task", &id, "--json"])).is_ok());
        });
    }

    /// The Description is read with the notes, so a session that rereads
    /// the card after a compaction gets the user's words and not only the
    /// summaries written about them — and gets them as they are now.
    #[test]
    fn the_record_starts_with_the_description_as_it_is_now() {
        with_tempdir_home(|| {
            board_add(&argv(&["--text", "Cache research"])).expect("add");
            let id = PersonalBoard::load().tasks()[0].task_id.clone();
            board_note(&argv(&["--task", &id, "--text", "Delta: none"])).expect("note");
            PersonalBoard::load()
                .rename(&id, "Cache research\n\nDone when: a table")
                .expect("edit the description");

            let record = ops::task::task_record(&id).expect("record");
            assert_eq!(record.description, "Cache research\n\nDone when: a table");
            assert_eq!(record.notes.len(), 1);
            assert!(board_notes(&argv(&["--task", &id])).is_ok());
        });
    }

    /// The whole point of the `PR:` word: a session writes the note it
    /// already writes, and the card leaves In Progress by itself.
    #[test]
    fn a_pr_note_moves_the_card_to_review() {
        with_tempdir_home(|| {
            board_add(&argv(&["--text", "Cache research"])).expect("add");
            let mut board = PersonalBoard::load();
            let id = board.tasks()[0].task_id.clone();
            board
                .set_status(&id, TaskStatus::Running)
                .expect("card in progress");
            // Everything else a session writes leaves the card where it is.
            board_note(&argv(&["--task", &id, "--text", "Candidate: fix/cache"]))
                .expect("candidate note");
            assert_eq!(
                PersonalBoard::load().get(&id).unwrap().status,
                TaskStatus::Running
            );

            board_note(&argv(&[
                "--task",
                &id,
                "--text",
                "PR: https://example.com/pull-requests/42",
            ]))
            .expect("pr note");
            assert_eq!(
                PersonalBoard::load().get(&id).unwrap().status,
                TaskStatus::Review
            );
        });
    }

    #[test]
    fn start_moves_a_card_in_progress_and_wakes_the_board() {
        with_tempdir_home(|| {
            board_add(&argv(&["--text", "Cache research"])).expect("add");
            let id = PersonalBoard::load().tasks()[0].task_id.clone();
            let wake = hal_lib::wake::Wake::named("board").unwrap();
            let before = wake.last();

            board_start(&argv(&["--task", &id])).expect("start");

            let status = || PersonalBoard::load().get(&id).unwrap().status;
            assert_eq!(status(), TaskStatus::Running);
            assert_ne!(wake.last(), before);

            // Finished work is not started again by accident.
            board_done(&argv(&["--task", &id])).expect("done");
            assert!(matches!(
                board_start(&argv(&["--task", &id])),
                Err(CliError::Conflict { .. })
            ));
            assert_eq!(status(), TaskStatus::Done);
        });
    }

    #[test]
    fn a_note_needs_a_card_and_some_text() {
        with_tempdir_home(|| {
            assert!(matches!(
                board_note(&argv(&["--task", "tk-none", "--text", "x"])),
                Err(CliError::Other(_))
            ));
            board_add(&argv(&["--text", "A card"])).expect("add");
            let id = PersonalBoard::load().tasks()[0].task_id.clone();
            assert!(matches!(
                board_note(&argv(&["--task", &id, "--text", "  \n"])),
                Err(CliError::Usage(_))
            ));
            assert!(ops::task::task_notes(&id).expect("notes").is_empty());
        });
    }

    #[test]
    fn add_needs_text_and_a_known_priority() {
        with_tempdir_home(|| {
            assert!(matches!(
                board_add(&argv(&["--text", "  "])),
                Err(CliError::Usage(_))
            ));
            assert!(matches!(
                board_add(&argv(&["--text", "x", "--priority", "urgent"])),
                Err(CliError::Usage(_))
            ));
            assert!(PersonalBoard::load().tasks().is_empty());
        });
    }
}
