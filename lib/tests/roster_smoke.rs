//! The roster against a real tmux server: a session lost with its server
//! starts again, and one that ended on a live server stays ended.
//!
//! A terminal stands in for an agent: it needs no agent CLI, and it goes
//! through the same round. Own test binary: it moves `$HOME`, so the roster
//! file lands in a temp dir.

#![cfg(unix)]

mod common;

use common::{private_tmux_server, tmux_available};
use hal_lib::agent_runtime::SystemAgentRuntime;
use hal_lib::models::SessionInfo;
use hal_lib::roster::{self, Census};
use hal_lib::sessions::terminal;
use hal_lib::spawn;
use std::collections::HashMap;
use std::process::Command;

fn server() -> Option<roster::Server> {
    Census::take().expect("tmux answers").map(|c| c.server)
}

fn terminals() -> Vec<SessionInfo> {
    terminal::scan(&HashMap::new())
}

/// One round as the scanner worker runs it.
fn round() -> Vec<roster::Revival> {
    let before = server();
    roster::round(before, &terminals(), &SystemAgentRuntime).expect("roster round")
}

fn tmux(args: &[&str]) {
    Command::new("tmux").args(args).status().expect("tmux");
}

#[test]
fn a_lost_session_starts_again_and_an_ended_one_does_not() {
    if !tmux_available() {
        eprintln!("roster_smoke: tmux not on PATH, skipping");
        return;
    }
    let _tmux = private_tmux_server();
    let home = tempfile::tempdir().expect("home");
    std::env::set_var("HOME", home.path());
    let work = tempfile::tempdir().expect("work dir");
    let cwd = work.path().canonicalize().unwrap();
    let cwd = cwd.to_str().unwrap();

    let first = spawn::spawn_terminal(cwd).expect("spawn terminal");
    assert!(round().is_empty(), "nothing is lost yet");

    tmux(&["kill-server"]);
    assert_eq!(server(), None);
    let revivals = round();

    assert_eq!(revivals.len(), 1);
    let second = revivals[0].outcome.as_ref().expect("started again").clone();
    assert_ne!(second, first);
    let found = terminals();
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].session_id.as_str(), found[0].cwd.as_str()),
        (second.as_str(), cwd)
    );

    // Ended on a live server: the server outlives its last session, and the
    // roster lets the session go.
    tmux(&["kill-session", "-t", &second]);
    assert!(server().is_some(), "the server runs on empty");
    assert!(round().is_empty());
    assert!(terminals().is_empty());

    tmux(&["kill-server"]);
    assert!(round().is_empty(), "the roster forgot the ended session");
}
