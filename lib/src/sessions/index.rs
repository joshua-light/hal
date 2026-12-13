//! The session archive: every transcript on disk, however old.
//!
//! The scanner deliberately looks at a recent window — its job is the live
//! grid. This module is the other half of that decision: when the user wants
//! a session from weeks ago (by saved title, by id, by what it was about),
//! the archive walks the full transcript stores and returns one flat,
//! newest-first list for the session finder to fuzzy-search.
//!
//! Per transcript mostly the head is read (the same few KiB the scanner
//! reads); only a transcript whose first prompt overflows it is followed
//! further. Indexing ~1000 sessions is still a burst of reads — run it off
//! the event loop (see `Effect::BuildSessionIndex`), never on a key press.

use crate::agent::AgentKind;
use crate::config;
use crate::conversation;
use crate::resources;
use crate::sessions::codex;
use crate::sessions::common::project_name;
use crate::sessions::hal_code;
use crate::sessions::pi;
use crate::sessions::scanner;
use crate::title;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

type Accounts = BTreeMap<String, resources::Account>;

/// One archived transcript, with just enough to search it and resume it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedSession {
    pub agent_id: String,
    pub agent_kind: AgentKind,
    pub session_id: String,
    pub cwd: String,
    pub project_name: String,
    pub jsonl_path: PathBuf,
    /// Transcript mtime (epoch ms) — the archive's notion of recency.
    pub mtime_ms: u64,
    /// Saved hal title (Haiku or manual rename), when one exists.
    pub title: Option<String>,
    /// First user message — the cheap "what was this session about" text.
    pub first_message: Option<String>,
}

/// Walk every enabled agent's transcript store and return the full archive,
/// newest first. Sessions whose head carries no cwd are skipped — without a
/// cwd there is nothing to resume them in.
pub fn scan() -> Vec<IndexedSession> {
    let titles = title::load();
    let accounts = resources::accounts();
    let enabled = config::get().enabled_agent_kinds();
    let mut out = Vec::new();
    if enabled.contains(&AgentKind::Claude) {
        out.extend(scan_claude(&titles, &accounts));
    }
    if enabled.contains(&AgentKind::Pi) {
        out.extend(scan_pi(&titles));
    }
    if enabled.contains(&AgentKind::Codex) {
        out.extend(scan_codex(&titles, &accounts));
    }
    if enabled.contains(&AgentKind::Harness) {
        out.extend(scan_hal_code(&titles));
    }
    out.sort_by(|a, b| {
        b.mtime_ms
            .cmp(&a.mtime_ms)
            .then_with(|| a.session_id.cmp(&b.session_id))
    });
    out
}

fn mtime_ms(path: &Path) -> Option<u64> {
    let mtime = path.metadata().ok()?.modified().ok()?;
    mtime
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64)
}

/// The configured agent id for `kind`, alphabetically first when several are
/// configured — a deterministic pick mirroring the sorted pickers. `None`
/// means the kind has no agent to resume with, so its store is skipped.
fn agent_id_for(kind: AgentKind) -> Option<String> {
    config::get()
        .resolved_agents()
        .into_values()
        .filter(|a| a.kind == kind)
        .map(|a| a.id)
        .min()
}

/// Claude transcripts under the default home and every Claude account home —
/// the roots the live scan walks, so a session seen on the grid can be found
/// again once it ages out. Each is resumed under the account that holds it.
fn scan_claude(titles: &HashMap<String, String>, accounts: &Accounts) -> Vec<IndexedSession> {
    let scratch = scanner::scratch_project_dir_name();
    let mut out = Vec::new();
    for home in resources::claude_roots() {
        let Ok(project_dirs) = std::fs::read_dir(home.join("projects")) else {
            continue;
        };
        scan_claude_projects(project_dirs, scratch.as_deref(), titles, accounts, &mut out);
    }
    out
}

fn scan_claude_projects(
    project_dirs: std::fs::ReadDir,
    scratch: Option<&str>,
    titles: &HashMap<String, String>,
    accounts: &Accounts,
    out: &mut Vec<IndexedSession>,
) {
    for proj in project_dirs.flatten() {
        // The titler's one-shot `hal-new -p` runs are not real sessions.
        if scratch == proj.file_name().to_str() {
            continue;
        }
        let Ok(files) = std::fs::read_dir(proj.path()) else {
            continue;
        };
        for entry in files.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(session_id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let session_id = session_id.to_string();
            let head = conversation::read_jsonl_head(&path, 4096);
            // A first prompt longer than the head hides both the cwd and the
            // message it carries; follow the transcript to find them.
            let Some(cwd) =
                conversation::extract_cwd(&head).or_else(|| conversation::read_cwd(&path))
            else {
                continue;
            };
            let first_message = conversation::extract_first_user_message(&head)
                .or_else(|| conversation::read_first_user_message(&path));
            out.push(IndexedSession {
                agent_id: resources::owner(accounts, AgentKind::Claude, &path)
                    .unwrap_or("claude")
                    .into(),
                agent_kind: AgentKind::Claude,
                title: titles.get(&session_id).cloned(),
                session_id,
                project_name: project_name(&cwd),
                cwd,
                mtime_ms: mtime_ms(&path).unwrap_or(0),
                first_message,
                jsonl_path: path,
            });
        }
    }
}

fn scan_pi(titles: &HashMap<String, String>) -> Vec<IndexedSession> {
    let Some(agent_id) = agent_id_for(AgentKind::Pi) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for path in pi::transcripts() {
        let head = conversation::read_jsonl_head(&path, 4096);
        let Some(cwd) = conversation::extract_cwd(&head) else {
            continue;
        };
        let Some(session_id) = conversation::pi::extract_session_id(&head, &path) else {
            continue;
        };
        out.push(IndexedSession {
            agent_id: agent_id.clone(),
            agent_kind: AgentKind::Pi,
            title: titles.get(&session_id).cloned(),
            session_id,
            project_name: project_name(&cwd),
            cwd,
            mtime_ms: mtime_ms(&path).unwrap_or(0),
            first_message: conversation::pi::extract_first_user_message(&head),
            jsonl_path: path,
        });
    }
    out
}

/// Codex rollouts under the default sessions directory and every Codex
/// account's, each resumed under the account that holds it.
fn scan_codex(titles: &HashMap<String, String>, accounts: &Accounts) -> Vec<IndexedSession> {
    let Some(agent_id) = agent_id_for(AgentKind::Codex) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let rollouts = resources::codex_roots()
        .into_iter()
        .flat_map(|root| codex::walk_rollouts(&root));
    for (path, _) in rollouts {
        let head = codex::read_head(&path);
        let Some(cwd) = conversation::codex::extract_cwd(&head) else {
            continue;
        };
        let Some(session_id) = conversation::codex::extract_session_id(&head)
            .or_else(|| codex::session_id_from_filename(&path))
        else {
            continue;
        };
        out.push(IndexedSession {
            agent_id: resources::owner(accounts, AgentKind::Codex, &path)
                .unwrap_or(&agent_id)
                .into(),
            agent_kind: AgentKind::Codex,
            title: titles.get(&session_id).cloned(),
            session_id,
            project_name: project_name(&cwd),
            cwd,
            mtime_ms: mtime_ms(&path).unwrap_or(0),
            first_message: conversation::codex::extract_first_user_message(&head),
            jsonl_path: path,
        });
    }
    out
}

/// Every saved hal-code session. Each file is parsed whole: a session is one
/// JSON document, with no head to read alone.
fn scan_hal_code(titles: &HashMap<String, String>) -> Vec<IndexedSession> {
    let Some(agent_id) = agent_id_for(AgentKind::Harness) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (path, _) in hal_code::session_files() {
        let Some(saved) = conversation::harness::read_digest(&path) else {
            continue;
        };
        out.push(IndexedSession {
            agent_id: agent_id.clone(),
            agent_kind: AgentKind::Harness,
            title: titles.get(&saved.session_id).cloned(),
            session_id: saved.session_id,
            project_name: project_name(&saved.cwd),
            cwd: saved.cwd,
            mtime_ms: mtime_ms(&path).unwrap_or(0),
            first_message: saved.first_user_message,
            jsonl_path: path,
        });
    }
    out
}

// Unix-only: with_temp_home isolation redirects $HOME, which only works on
// unix (mirrors the scanner's own test guard).
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;

    fn with_temp_home<T>(f: impl FnOnce(&Path) -> T) -> T {
        let mut out = None;
        crate::test_util::with_temp_home(|| {
            out = Some(f(&dirs::home_dir().unwrap()));
        });
        out.unwrap()
    }

    fn write_claude_jsonl(home: &Path, dir: &str, sid: &str, cwd: &str, msg: &str) {
        let proj = home.join(".claude/projects").join(dir);
        fs::create_dir_all(&proj).unwrap();
        fs::write(
            proj.join(format!("{sid}.jsonl")),
            format!(
                "{{\"type\":\"user\",\"cwd\":\"{cwd}\",\"timestamp\":1000,\
                 \"message\":{{\"role\":\"user\",\"content\":\"{msg}\"}}}}\n"
            ),
        )
        .unwrap();
    }

    #[test]
    fn scan_indexes_claude_transcripts_with_titles_and_first_message() {
        with_temp_home(|home| {
            write_claude_jsonl(
                home,
                "-tmp-alpha",
                "sid-alpha",
                "/tmp/alpha",
                "fix the parser",
            );
            write_claude_jsonl(
                home,
                "-tmp-beta",
                "sid-beta",
                "/tmp/beta",
                "ship the release",
            );
            title::persist_title("sid-alpha", "Parser surgery").unwrap();

            let index = scan();
            let claude: Vec<&IndexedSession> = index
                .iter()
                .filter(|s| s.agent_kind == AgentKind::Claude)
                .collect();
            assert_eq!(claude.len(), 2);

            let alpha = claude
                .iter()
                .find(|s| s.session_id == "sid-alpha")
                .expect("alpha indexed");
            assert_eq!(alpha.title.as_deref(), Some("Parser surgery"));
            assert_eq!(alpha.cwd, "/tmp/alpha");
            assert_eq!(alpha.project_name, "alpha");
            assert_eq!(alpha.first_message.as_deref(), Some("fix the parser"));

            let beta = claude
                .iter()
                .find(|s| s.session_id == "sid-beta")
                .expect("beta indexed");
            assert_eq!(beta.title, None);
            assert_eq!(beta.first_message.as_deref(), Some("ship the release"));
        });
    }

    #[test]
    fn scan_skips_transcripts_without_a_cwd() {
        with_temp_home(|home| {
            // A head without any cwd entry can't be resumed anywhere.
            let proj = home.join(".claude/projects/-tmp-x");
            fs::create_dir_all(&proj).unwrap();
            fs::write(proj.join("no-cwd.jsonl"), "{\"type\":\"system\"}\n").unwrap();
            assert!(scan().iter().all(|s| s.session_id != "no-cwd"));
        });
    }

    #[test]
    fn scan_indexes_a_transcript_whose_first_prompt_overflows_the_head() {
        with_temp_home(|home| {
            let proj = home.join(".claude/projects/-tmp-deep");
            fs::create_dir_all(&proj).unwrap();
            let prompt = format!("long pasted prompt {}", "y".repeat(8 * 1024));
            fs::write(
                proj.join("sid-deep.jsonl"),
                format!(
                    "{{\"type\":\"queue-operation\",\"operation\":\"dequeue\"}}\n\
                     {{\"type\":\"user\",\"cwd\":\"/tmp/deep\",\
                     \"message\":{{\"role\":\"user\",\"content\":\"{prompt}\"}}}}\n"
                ),
            )
            .unwrap();

            let index = scan();
            let deep = index
                .iter()
                .find(|s| s.session_id == "sid-deep")
                .expect("deep transcript indexed");
            assert_eq!(deep.cwd, "/tmp/deep");
            assert!(deep
                .first_message
                .as_deref()
                .is_some_and(|m| m.starts_with("long pasted prompt")));
        });
    }

    #[test]
    fn scan_indexes_pi_transcripts_under_their_project_dirs() {
        with_temp_home(|home| {
            fs::create_dir_all(home.join(".hal")).unwrap();
            // An account is the one way to enable a kind without touching
            // the process-wide config.
            fs::write(
                home.join(".hal/resources.toml"),
                "[accounts.pi]\nprovider = \"pi\"\n",
            )
            .unwrap();
            let proj = home.join(".pi/agent/sessions/--tmp-pi--");
            fs::create_dir_all(&proj).unwrap();
            fs::write(
                proj.join("2026-01-01T00-00-00-000Z_sid-pi.jsonl"),
                "{\"type\":\"session\",\"id\":\"sid-pi\",\"cwd\":\"/tmp/pi\"}\n",
            )
            .unwrap();

            let index = scan();
            let pi = index
                .iter()
                .find(|s| s.agent_kind == AgentKind::Pi)
                .expect("pi transcript indexed");
            assert_eq!(pi.session_id, "sid-pi");
            assert_eq!(pi.cwd, "/tmp/pi");
            assert_eq!(pi.agent_id, "pi");
        });
    }

    #[test]
    fn scan_indexes_extra_account_homes_under_their_account() {
        with_temp_home(|home| {
            fs::create_dir_all(home.join(".hal")).unwrap();
            fs::write(
                home.join(".hal/resources.toml"),
                "[accounts.work]\nprovider = \"claude\"\nhome = \"~/.claude-work\"\n\
                 [accounts.cdx]\nprovider = \"codex\"\nhome = \"~/.codex-work\"\n",
            )
            .unwrap();
            write_claude_jsonl(home, "-tmp-main", "sid-main", "/tmp/main", "default home");
            let work = home.join(".claude-work/projects/-tmp-work");
            fs::create_dir_all(&work).unwrap();
            fs::write(
                work.join("sid-work.jsonl"),
                "{\"type\":\"user\",\"cwd\":\"/tmp/work\",\
                 \"message\":{\"role\":\"user\",\"content\":\"account home\"}}\n",
            )
            .unwrap();
            let rollouts = home.join(".codex-work/sessions/2026/07/14");
            fs::create_dir_all(&rollouts).unwrap();
            fs::write(
                rollouts
                    .join("rollout-2026-07-14T16-22-22-019f60ca-f883-7a10-a997-5c17d556ee79.jsonl"),
                "{\"type\":\"session_meta\",\"payload\":{\"session_id\":\"sid-cdx\",\"cwd\":\"/tmp/cdx\"}}\n",
            )
            .unwrap();

            let index = scan();
            let agent_of = |sid: &str| {
                index
                    .iter()
                    .find(|s| s.session_id == sid)
                    .map(|s| s.agent_id.as_str())
            };
            assert_eq!(agent_of("sid-main"), Some("claude"));
            assert_eq!(agent_of("sid-work"), Some("work"));
            assert_eq!(agent_of("sid-cdx"), Some("cdx"));
        });
    }

    #[test]
    fn scan_skips_the_titler_scratch_project() {
        with_temp_home(|home| {
            let scratch = scanner::scratch_project_dir_name().expect("scratch dir name");
            write_claude_jsonl(home, &scratch, "sid-scratch", "/tmp/x", "title me");
            assert!(scan().iter().all(|s| s.session_id != "sid-scratch"));
        });
    }
}
