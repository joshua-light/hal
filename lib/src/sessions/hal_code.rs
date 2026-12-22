//! Discovery of `hal-code` CLI sessions (the coding agent, not hal's
//! persistent-agent harness in [`crate::harness`]).
//!
//! A running hal-code keeps a status file, `~/.hal-code/live/<pid>.json`,
//! naming its session, cwd and state, and rewrites it at every change. So a
//! live card needs no guessing: the file gives the pid, the pid gives the
//! pane, and the session id gives the transcript. hal-code removes the file
//! when it exits; one a crash left behind fails the process check.
//!
//! Saved sessions are `~/.hal-code/sessions/<id>.json`, written at the
//! end of each turn. A first turn has none yet, so its card is built from the
//! status file alone. Recent sessions no process holds are listed Inactive.

use crate::agent::{AgentConfig, AgentKind};
use crate::config;
use crate::conversation::harness::{digest, Digest};
use crate::conversation::CurrentTool;
use crate::models::{SessionInfo, SessionKind, SessionState};
use crate::platform::{paths, process};
use crate::send;
use crate::sessions::common::{default_agent, project_name, recent_unclaimed};
use crate::sessions::dir_cache::FileEntry;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum LiveState {
    Idle,
    Working,
    /// A tool call waits for the user's approval.
    Asking,
}

/// A status file. Harness writes more than is read here.
#[derive(Clone, Debug, Deserialize)]
struct Live {
    pid: u32,
    cwd: String,
    /// When the process started, epoch milliseconds.
    #[serde(default)]
    started_at: u64,
    #[serde(default)]
    version: Option<String>,
    session: String,
    state: LiveState,
    #[serde(default)]
    model: Option<String>,
    /// The message the turn in flight answers.
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    hint: Option<String>,
    /// Prompt tokens of the latest request; 0 before the first.
    #[serde(default)]
    context: u64,
}

fn load_live() -> Vec<Live> {
    let Some(dir) = paths::harness_live_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        // Harness renames a `.tmp` into place; never read one half-written.
        .filter(|entry| entry.path().extension().and_then(|e| e.to_str()) == Some("json"))
        .filter_map(|entry| std::fs::read(entry.path()).ok())
        .filter_map(|raw| serde_json::from_slice::<Live>(&raw).ok())
        .collect()
}

/// Every saved session with its mtime.
pub(crate) fn session_files() -> Vec<FileEntry> {
    let Some(dir) = paths::harness_sessions_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("json"))
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.modified().ok()?)))
        .collect()
}

fn mtime_ms(path: &Path) -> Option<u64> {
    let mtime = path.metadata().ok()?.modified().ok()?;
    Some(mtime.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// The branch checked out in `cwd`'s repository. Harness records none, so
/// it is read from `HEAD`; a detached head or no repository gives `None`.
fn git_branch(cwd: &str) -> Option<String> {
    let dot_git = Path::new(cwd)
        .ancestors()
        .map(|d| d.join(".git"))
        .find(|p| p.exists())?;
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        // A worktree's `.git` is a file pointing at its own git dir.
        let pointer = std::fs::read_to_string(&dot_git).ok()?;
        let target = PathBuf::from(pointer.trim().strip_prefix("gitdir:")?.trim());
        if target.is_absolute() {
            target
        } else {
            dot_git.parent()?.join(target)
        }
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    Some(head.trim().strip_prefix("ref: refs/heads/")?.to_string())
}

/// The card of a running hal-code: the status file's word on what is
/// happening now, the saved session's on what came before.
fn live_card(agent_id: &str, live: Live, tmux_session: Option<String>) -> SessionInfo {
    let path = paths::harness_sessions_dir().map(|d| d.join(format!("{}.json", live.session)));
    let saved: Option<(PathBuf, Digest)> = path.and_then(|p| digest(&p).map(|d| (p, d)));
    let (jsonl_path, saved) = saved.unzip();
    let saved = saved.as_ref();
    let working = live.state != LiveState::Idle;
    let prompt = live.prompt.filter(|_| working);
    SessionInfo {
        agent_id: agent_id.to_string(),
        kind: SessionKind::Agent(AgentKind::Harness),
        pid: live.pid,
        session_id: live.session,
        project_name: project_name(&live.cwd),
        started_at: saved
            .map(|d| d.started_at)
            .filter(|t| *t > 0)
            .unwrap_or(live.started_at),
        last_activity: jsonl_path.as_deref().and_then(mtime_ms),
        state: match live.state {
            LiveState::Idle => SessionState::Idle,
            LiveState::Working => SessionState::Processing,
            LiveState::Asking => SessionState::WaitingForInput,
        },
        summary: saved
            .and_then(|d| d.first_user_message.clone())
            .or_else(|| prompt.clone()),
        last_user_message: prompt.or_else(|| saved.and_then(|d| d.last_user_message.clone())),
        title: None,
        titling: false,
        model: live.model.or_else(|| saved.and_then(|d| d.model.clone())),
        git_branch: git_branch(&live.cwd),
        version: live.version,
        jsonl_path,
        tmux_session,
        current_tool: live.tool.filter(|_| working).map(|name| CurrentTool {
            name,
            hint: live.hint,
        }),
        is_thinking: false,
        state_since: None,
        last_reply: None,
        recap: None,
        dialog: None,
        context_tokens: Some(live.context)
            .filter(|n| *n > 0)
            .or_else(|| saved.and_then(|d| d.context_tokens)),
        tool_uses_count: saved.map_or(0, |d| d.tool_uses),
        cwd: live.cwd,
    }
}

/// The card of a saved session no process holds.
fn inactive_card(agent_id: &str, path: PathBuf, saved: Digest) -> SessionInfo {
    let last_activity = mtime_ms(&path);
    SessionInfo {
        agent_id: agent_id.to_string(),
        kind: SessionKind::Agent(AgentKind::Harness),
        pid: 0,
        session_id: saved.session_id,
        project_name: project_name(&saved.cwd),
        started_at: Some(saved.started_at)
            .filter(|t| *t > 0)
            .or(last_activity)
            .unwrap_or(0),
        last_activity,
        state: SessionState::Inactive,
        last_user_message: saved.last_user_message,
        summary: saved.first_user_message,
        title: None,
        titling: false,
        model: saved.model,
        git_branch: git_branch(&saved.cwd),
        version: None,
        jsonl_path: Some(path),
        tmux_session: None,
        current_tool: None,
        is_thinking: false,
        state_since: None,
        last_reply: None,
        recap: None,
        dialog: None,
        context_tokens: saved.context_tokens,
        tool_uses_count: saved.tool_uses,
        cwd: saved.cwd,
    }
}

/// One live process per session. `hal-code --resume` twice puts two processes
/// on one session; the higher pid keeps the card, a choice that does not
/// flip between ticks the way "latest written" would.
fn one_per_session(live: Vec<Live>) -> Vec<Live> {
    let mut best: HashMap<String, Live> = HashMap::new();
    for l in live {
        match best.get(&l.session) {
            Some(prev) if prev.pid >= l.pid => {}
            _ => {
                best.insert(l.session.clone(), l);
            }
        }
    }
    best.into_values().collect()
}

/// The sessions among `files` to list Inactive: modified within
/// `window_secs`, not `claimed` by a live process, at most `max_per_cwd` per
/// folder, newest first.
fn inactive_sessions(
    files: &[FileEntry],
    claimed: &HashSet<PathBuf>,
    window_secs: u64,
    max_per_cwd: usize,
) -> Vec<(PathBuf, Digest)> {
    let mut kept: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for path in recent_unclaimed(files, claimed, window_secs) {
        let Some(saved) = digest(&path) else {
            continue;
        };
        let count = kept.entry(saved.cwd.clone()).or_default();
        if *count >= max_per_cwd {
            continue;
        }
        *count += 1;
        out.push((path, saved));
    }
    out
}

pub fn scan(agents: &[AgentConfig], titles: &HashMap<String, String>) -> Vec<SessionInfo> {
    let Some(agent) = default_agent(agents, AgentKind::Harness) else {
        return Vec::new();
    };
    let live: Vec<Live> = load_live()
        .into_iter()
        .filter(|l| process::is_agent_process(AgentKind::Harness, l.pid))
        .collect();
    let tmux_panes = if live.is_empty() {
        Vec::new()
    } else {
        send::tmux_panes()
    };

    let mut sessions = Vec::new();
    let mut claimed = HashSet::new();
    for l in one_per_session(live) {
        let tmux = send::tmux_session_for_pid_in(l.pid, &tmux_panes);
        let card = live_card(&agent.id, l, tmux);
        claimed.extend(card.jsonl_path.clone());
        sessions.push(card);
    }

    let cfg = &config::get().inactive;
    let files = session_files();
    for (path, saved) in inactive_sessions(&files, &claimed, cfg.window_secs, cfg.max_per_project) {
        sessions.push(inactive_card(&agent.id, path, saved));
    }

    for session in sessions.iter_mut() {
        session.title = titles.get(&session.session_id).cloned();
    }
    sessions
}

/// Evict cached digests of sessions that left the grid. Called once per scan
/// with every path that surfaced.
pub(super) fn retain_cached(live: &HashSet<PathBuf>) {
    crate::conversation::harness::retain_cached(live);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::conversation::harness::test_util::session;
    use serde_json::json;
    use std::fs;
    use std::time::SystemTime;

    fn agent() -> AgentConfig {
        AgentConfig {
            id: "harness".into(),
            kind: AgentKind::Harness,
            command: "harness".into(),
            use_bridge: false,
            models: Vec::new(),
        }
    }

    fn ago(secs: u64) -> SystemTime {
        SystemTime::now() - std::time::Duration::from_secs(secs)
    }

    fn with_temp_home<T>(f: impl FnOnce(&Path) -> T) -> T {
        let mut out = None;
        crate::test_util::with_temp_home(|| {
            out = Some(f(&dirs::home_dir().unwrap()));
        });
        out.unwrap()
    }

    #[test]
    fn prefer_hal_code_for_live_and_saved_sessions_with_legacy_fallback() {
        with_temp_home(|home| {
            let legacy = dirs::data_dir().unwrap().join("harness");
            fs::create_dir_all(&legacy).unwrap();
            assert_eq!(paths::harness_home(), Some(legacy));

            let current = home.join(".hal-code");
            fs::create_dir_all(&current).unwrap();
            assert_eq!(paths::harness_live_dir(), Some(current.join("live")));
            assert_eq!(
                paths::harness_sessions_dir(),
                Some(current.join("sessions"))
            );
        });
    }

    fn save(id: &str, cwd: &str) -> PathBuf {
        let dir = paths::harness_sessions_dir().unwrap();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{id}.json"));
        fs::write(&path, session(id, cwd).to_string()).unwrap();
        path
    }

    fn live(pid: u32, session: &str, state: &str) -> Live {
        serde_json::from_value(json!({
            "pid": pid, "cwd": "/tmp/proj", "started_at": 5, "version": "0.1.0",
            "session": session, "state": state, "provider": "codex",
            "model": "gpt-6.1-sol", "prompt": "fix the build", "tool": "bash",
            "hint": "cargo build", "context": 4200,
        }))
        .unwrap()
    }

    #[test]
    fn a_saved_session_no_process_holds_is_inactive() {
        with_temp_home(|_| {
            let path = save("s1", "/tmp/proj");
            let titles = HashMap::from([("s1".to_string(), "Listing".to_string())]);
            let sessions = scan(&[agent()], &titles);
            let s = sessions.iter().find(|s| s.session_id == "s1").unwrap();
            assert_eq!(s.agent_kind(), Some(AgentKind::Harness));
            assert_eq!(s.agent_id, "harness");
            assert_eq!(s.state, SessionState::Inactive);
            assert_eq!(s.cwd, "/tmp/proj");
            assert_eq!(s.project_name, "proj");
            assert_eq!(s.started_at, 1_700_000_000_000);
            assert_eq!(s.summary.as_deref(), Some("list the files"));
            assert_eq!(s.last_user_message.as_deref(), Some("thanks"));
            assert_eq!(s.model.as_deref(), Some("gpt-6.1-sol"));
            assert_eq!(s.context_tokens, Some(520));
            assert_eq!(s.tool_uses_count, 1);
            assert_eq!(s.title.as_deref(), Some("Listing"));
            assert_eq!(s.jsonl_path.as_deref(), Some(path.as_path()));
        });
    }

    #[test]
    fn scan_is_empty_without_a_harness_agent() {
        with_temp_home(|_| {
            save("s1", "/tmp/proj");
            let claude = AgentConfig {
                id: "claude".into(),
                kind: AgentKind::Claude,
                ..agent()
            };
            assert!(scan(&[claude], &HashMap::new()).is_empty());
        });
    }

    // A status file outlives a harness that was killed. The pid in it is
    // dead, or belongs to something else by now: either way, no live card.
    #[test]
    fn a_status_file_of_a_dead_process_gives_no_live_card() {
        with_temp_home(|_| {
            save("s1", "/tmp/proj");
            let dir = paths::harness_live_dir().unwrap();
            fs::create_dir_all(&dir).unwrap();
            // The test process is alive, but is not a harness.
            let pid = std::process::id();
            let doc = json!({"pid": pid, "cwd": "/tmp/proj", "session": "s1", "state": "working"});
            fs::write(dir.join(format!("{pid}.json")), doc.to_string()).unwrap();
            let sessions = scan(&[agent()], &HashMap::new());
            assert_eq!(sessions.len(), 1);
            assert_eq!(sessions[0].state, SessionState::Inactive);
        });
    }

    #[test]
    fn a_working_turn_shows_its_prompt_and_tool_over_the_saved_ones() {
        with_temp_home(|_| {
            let path = save("s1", "/tmp/proj");
            let card = live_card("harness", live(42, "s1", "working"), Some("hal-1".into()));
            assert_eq!(card.state, SessionState::Processing);
            assert_eq!(card.pid, 42);
            assert_eq!(card.tmux_session.as_deref(), Some("hal-1"));
            assert_eq!(card.jsonl_path, Some(path));
            assert_eq!(card.summary.as_deref(), Some("list the files"));
            assert_eq!(card.last_user_message.as_deref(), Some("fix the build"));
            assert_eq!(card.context_tokens, Some(4200));
            assert_eq!(
                card.current_tool,
                Some(CurrentTool {
                    name: "bash".into(),
                    hint: Some("cargo build".into())
                })
            );
        });
    }

    #[test]
    fn a_first_turn_has_a_card_before_any_session_file() {
        with_temp_home(|_| {
            let card = live_card("harness", live(42, "fresh", "asking"), None);
            assert_eq!(card.session_id, "fresh");
            assert_eq!(card.state, SessionState::WaitingForInput);
            assert_eq!(card.jsonl_path, None);
            assert_eq!(card.started_at, 5);
            assert_eq!(card.summary.as_deref(), Some("fix the build"));
            assert_eq!(card.model.as_deref(), Some("gpt-6.1-sol"));
            assert_eq!(card.version.as_deref(), Some("0.1.0"));
        });
    }

    #[test]
    fn an_idle_session_shows_no_stale_prompt_or_tool() {
        with_temp_home(|_| {
            save("s1", "/tmp/proj");
            let card = live_card("harness", live(42, "s1", "idle"), None);
            assert_eq!(card.state, SessionState::Idle);
            assert_eq!(card.last_user_message.as_deref(), Some("thanks"));
            assert_eq!(card.current_tool, None);
        });
    }

    #[test]
    fn two_processes_on_one_session_make_one_card() {
        let kept = one_per_session(vec![
            live(7, "s1", "idle"),
            live(9, "s1", "working"),
            live(8, "s2", "idle"),
        ]);
        let mut pids: Vec<u32> = kept.iter().map(|l| l.pid).collect();
        pids.sort_unstable();
        assert_eq!(pids, [8, 9]);
    }

    #[test]
    fn inactive_sessions_skip_claimed_and_old_ones_and_cap_each_folder() {
        with_temp_home(|_| {
            let files = vec![
                (save("a1", "/tmp/a"), ago(10)),
                (save("a2", "/tmp/a"), ago(20)),
                (save("a3", "/tmp/a"), ago(30)),
                (save("b1", "/tmp/b"), ago(40)),
                (save("old", "/tmp/b"), ago(9_000)),
                (save("held", "/tmp/b"), ago(5)),
            ];
            let claimed = HashSet::from([files[5].0.clone()]);
            let ids: Vec<String> = inactive_sessions(&files, &claimed, 3_600, 2)
                .into_iter()
                .map(|(_, d)| d.session_id)
                .collect();
            assert_eq!(ids, ["a1", "a2", "b1"]);
        });
    }

    #[test]
    fn branch_is_read_from_head_in_a_repository_or_a_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        fs::create_dir_all(repo.join(".git/worktrees/wt")).unwrap();
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let inside = repo.join("src");
        assert_eq!(
            git_branch(&inside.to_string_lossy()).as_deref(),
            Some("main")
        );

        let wt = dir.path().join("wt");
        fs::create_dir_all(&wt).unwrap();
        let wt_git = repo.join(".git/worktrees/wt");
        fs::write(wt.join(".git"), format!("gitdir: {}\n", wt_git.display())).unwrap();
        fs::write(wt_git.join("HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        assert_eq!(
            git_branch(&wt.to_string_lossy()).as_deref(),
            Some("feature/x")
        );

        fs::write(repo.join(".git/HEAD"), "0123abcd\n").unwrap();
        assert_eq!(git_branch(&repo.to_string_lossy()), None);
    }
}
