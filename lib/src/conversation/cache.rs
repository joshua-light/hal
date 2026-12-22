//! Mtime-keyed memoization of derived transcript state, plus the immutable
//! first-user-message summaries and session cwds.

use super::io::{
    read_cwd, read_first_user_message, read_jsonl_head, read_jsonl_tail_for_reply,
    read_jsonl_tail_for_state,
};
use super::messages::{
    extract_first_user_message, extract_last_activity, extract_last_reply,
    extract_last_user_message, extract_metadata, extract_recap, has_prompt,
};
use super::state::{
    extract_context_tokens, extract_current_tool, extract_state_at, is_currently_thinking,
    CurrentTool,
};
use crate::models::SessionState;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

/// All per-tick state derived from a Claude JSONL transcript's tail window.
///
/// Bundling these lets the scan derive them once per `(path, mtime)` and reuse
/// the result across the whole pipeline instead of re-parsing 64 KiB–4 MiB
/// several times every scan tick. Cheap to clone (mostly `Option<String>` and a
/// small `CurrentTool`); cache hits hand out an `Arc` so even that is skipped.
#[derive(Clone, Debug)]
pub struct StateDerivation {
    pub state: SessionState,
    pub last_user_message: Option<String>,
    pub last_reply: Option<String>,
    pub recap: Option<String>,
    pub last_activity: Option<u64>,
    pub git_branch: Option<String>,
    pub model: Option<String>,
    pub version: Option<String>,
    pub current_tool: Option<CurrentTool>,
    pub is_thinking: bool,
    pub context_tokens: Option<u64>,
}

impl StateDerivation {
    /// The state of a session with no readable transcript: Idle, nothing known.
    pub(crate) fn idle() -> Self {
        StateDerivation {
            state: SessionState::Idle,
            last_user_message: None,
            last_reply: None,
            recap: None,
            last_activity: None,
            git_branch: None,
            model: None,
            version: None,
            current_tool: None,
            is_thinking: false,
            context_tokens: None,
        }
    }

    /// Run the full extract pipeline over a tail window. Pure: no IO, no
    /// cache. `source` labels unknown-stop-reason warnings with the file.
    fn derive(entries: &[Value], source: &Path) -> Self {
        let (git_branch, model, version) = extract_metadata(entries);
        StateDerivation {
            state: extract_state_at(entries, Some(source)),
            last_user_message: extract_last_user_message(entries),
            last_reply: extract_last_reply(entries),
            recap: extract_recap(entries),
            last_activity: extract_last_activity(entries),
            git_branch,
            model,
            version,
            current_tool: extract_current_tool(entries),
            is_thinking: is_currently_thinking(entries),
            context_tokens: extract_context_tokens(entries),
        }
    }
}

/// Mtime-keyed map of JSONL path → last-derived state.
type StateCache = HashMap<PathBuf, (SystemTime, Arc<StateDerivation>)>;

/// Process-global mtime-keyed cache of derived transcript state. Keyed by the
/// JSONL's absolute path; value is `(mtime, derived)`. Every scan stat()s each
/// file and only re-reads + re-derives on an mtime change — otherwise it hands
/// back the `Arc` clone, short-circuiting the read_jsonl_tail_for_state +
/// extract_* pipeline entirely. Compare the size-keyed cache in
/// [`crate::conversation::tool_count`].
fn state_cache() -> &'static Mutex<StateCache> {
    static CACHE: OnceLock<Mutex<StateCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Immutable first-user-message summary cache. The first user message of a
/// session never changes once written, so once derived for a path we never
/// re-read the head. Only successful extractions are stored: a fresh session's
/// JSONL exists for a beat before the first prompt is flushed, so a `None`
/// must stay uncached and be re-derived next tick (see
/// [`first_user_message_cached`]).
fn summary_cache() -> &'static Mutex<HashMap<PathBuf, String>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Counts how many times the derivation pipeline actually read+parsed a
/// transcript (i.e. a cache miss). Tests assert this does not advance across a
/// second call with an unchanged mtime.
static STATE_DERIVE_PARSES: AtomicU64 = AtomicU64::new(0);

/// Test/observability hook: total number of cache-missing derivations so far.
#[cfg(test)]
pub fn state_derive_parse_count() -> u64 {
    STATE_DERIVE_PARSES.load(Ordering::Relaxed)
}

/// Derived transcript state for `path`, memoized on `(path, mtime)`.
///
/// On a cache hit (file mtime unchanged since last tick) this returns the
/// cached `Arc` without touching the file beyond the `stat`. On a miss (new
/// entry or changed mtime) it re-reads the tail, re-derives, and updates the
/// entry. The result is byte-for-byte identical to calling
/// [`read_jsonl_tail_for_state`] + the `extract_*` family directly — the cache
/// is purely a memoization layer keyed on mtime — but for `last_reply`, which
/// is looked for further back than the tail that settles the state.
///
/// Returns `None` only when the file is missing/unstattable (mirroring the
/// empty-Vec fallback of the uncached readers, which all degrade to defaults).
pub fn derive_state_cached(path: &Path) -> Option<Arc<StateDerivation>> {
    let mtime = std::fs::metadata(path).ok()?.modified().ok()?;

    let before = {
        let cache = state_cache().lock().unwrap_or_else(|e| e.into_inner());
        match cache.get(path) {
            Some((cached_mtime, derived)) if *cached_mtime == mtime => {
                return Some(Arc::clone(derived));
            }
            stale => stale.map(|(_, derived)| Arc::clone(derived)),
        }
    };

    // Miss: read + derive outside the lock so concurrent spawn_blocking scans
    // of *other* paths aren't serialized behind this file's IO.
    let entries = read_jsonl_tail_for_state(path);
    STATE_DERIVE_PARSES.fetch_add(1, Ordering::Relaxed);
    let mut derived = StateDerivation::derive(&entries, path);
    // A run of tool calls pushes the agent's last words out of the tail. The
    // derivation before this one saw them; without one, read back for them.
    if derived.last_reply.is_none() && !has_prompt(&entries) {
        derived.last_reply = match before {
            Some(before) => before.last_reply.clone(),
            None => extract_last_reply(&read_jsonl_tail_for_reply(path)),
        };
    }
    let derived = Arc::new(derived);

    let mut cache = state_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.insert(path.to_path_buf(), (mtime, Arc::clone(&derived)));
    Some(derived)
}

/// Head window for summary extraction. Covers the meta entries (`mode`,
/// `permission-mode`, `file-history-snapshot`) plus any typical first prompt.
const SUMMARY_HEAD_BYTES: u64 = 4096;

/// First-user-message summary for `path`, memoized permanently per path once
/// a message exists.
///
/// Unlike [`derive_state_cached`] this is NOT keyed on mtime: the first user
/// message is immutable for the life of a session, so once read we never touch
/// the head of the file again. A `None` extraction is NOT cached, though —
/// Claude Code flushes the meta lines (`mode`, `permission-mode`,
/// `file-history-snapshot`) a beat before the first `user` line, so a scan
/// tick can observe the JSONL before the prompt lands. Caching that `None`
/// would leave the session summary-less (and therefore Haiku-title-less) for
/// the rest of the process; instead the head is re-read each tick until the
/// message appears. Stale entries are reclaimed by [`retain_cached`] when the
/// path disappears.
pub fn first_user_message_cached(path: &Path) -> Option<String> {
    {
        let cache = summary_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = cache.get(path) {
            return Some(cached.clone());
        }
    }
    let head = read_jsonl_head(path, SUMMARY_HEAD_BYTES);
    let summary = extract_first_user_message(&head).or_else(|| {
        // A long first prompt can start inside the 4KB window but extend past
        // it, in which case read_jsonl_head discards it as a partial line —
        // follow the transcript until the prompt ends.
        if std::fs::metadata(path).is_ok_and(|m| m.len() > SUMMARY_HEAD_BYTES) {
            read_first_user_message(path)
        } else {
            None
        }
    })?;
    let mut cache = summary_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.insert(path.to_path_buf(), summary.clone());
    Some(summary)
}

/// Immutable cwd cache for transcripts whose head window holds no `cwd`.
/// Same Some-only policy as [`summary_cache`]: the cwd line is the first
/// prompt, which may not have landed yet.
fn cwd_cache() -> &'static Mutex<HashMap<PathBuf, String>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// [`read_cwd`] memoized permanently per path once a cwd exists — a session
/// never changes directory, and finding the cwd can mean reading past a
/// first prompt hundreds of KiB long, so a scan tick must not repeat it.
pub fn cwd_cached(path: &Path) -> Option<String> {
    {
        let cache = cwd_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = cache.get(path) {
            return Some(cached.clone());
        }
    }
    let cwd = read_cwd(path)?;
    let mut cache = cwd_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.insert(path.to_path_buf(), cwd.clone());
    Some(cwd)
}

/// Evict cache entries for transcripts not present in `visited` this scan
/// (sessions that aged out of the window, deleted files). Call once at
/// the end of a scan with the set of paths actually parsed this tick.
pub fn retain_cached(visited: &HashSet<PathBuf>) {
    {
        let mut cache = state_cache().lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|k, _| visited.contains(k));
    }
    {
        let mut cache = summary_cache().lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|k, _| visited.contains(k));
    }
    {
        let mut cache = cwd_cache().lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|k, _| visited.contains(k));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conversation::test_util::{fresh_jsonl, write_jsonl, PARSE_COUNTER_LOCK};

    // The core memoization guarantee: a second call with an unchanged mtime
    // returns the cached derivation without re-reading/re-parsing the file.
    // Proven two ways at once — the parse counter must not advance, and a
    // surreptitious content rewrite that preserves the mtime must NOT leak
    // through (the cache trusts mtime, so it returns the stale-but-correct
    // value rather than re-deriving).
    #[test]
    fn derive_state_cached_skips_reparse_when_mtime_unchanged() {
        let _guard = PARSE_COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let p = fresh_jsonl("skip-reparse");
        write_jsonl(
            &p,
            &[r#"{"type":"user","message":{"role":"user","content":"hello"}}"#],
        );

        let before = state_derive_parse_count();
        let first = derive_state_cached(&p).expect("first derive");
        assert_eq!(
            state_derive_parse_count(),
            before + 1,
            "first call is a cache miss → exactly one parse"
        );
        assert_eq!(first.state, SessionState::Processing);

        // Capture the mtime, rewrite the content to something that would derive
        // a *different* state, then restore the original mtime. The cache keys
        // on mtime, so it must return the original derivation untouched.
        let mtime = std::fs::metadata(&p).unwrap().modified().unwrap();
        write_jsonl(
            &p,
            &[
                r#"{"type":"assistant","message":{"role":"assistant","stop_reason":"end_turn","content":[]}}"#,
            ],
        );
        let f = std::fs::File::options().write(true).open(&p).unwrap();
        f.set_modified(mtime).expect("restore mtime");

        let second = derive_state_cached(&p).expect("second derive");
        assert_eq!(
            state_derive_parse_count(),
            before + 1,
            "second call with unchanged mtime must NOT re-parse"
        );
        assert_eq!(
            second.state,
            SessionState::Processing,
            "cache must return the original derivation, not re-read the rewritten file"
        );

        // A real mtime bump invalidates the entry and re-derives the new state.
        let later = mtime + std::time::Duration::from_secs(2);
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(later)
            .expect("bump mtime");
        let third = derive_state_cached(&p).expect("third derive");
        assert_eq!(
            state_derive_parse_count(),
            before + 2,
            "mtime change is a cache miss → one more parse"
        );
        assert_eq!(third.state, SessionState::WaitingForInput);

        let _ = std::fs::remove_file(&p);
    }

    // Once a first user message exists, the summary cache never re-reads the
    // head — even after the file's content (and mtime) change.
    #[test]
    fn first_user_message_cached_is_immutable_per_path() {
        // Serialized with every other test that touches the process-global
        // caches: retain_cached_evicts_unvisited_paths empties them mid-run,
        // which flakes any unguarded concurrent cache assertion.
        let _guard = PARSE_COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let p = fresh_jsonl("summary-immutable");
        write_jsonl(
            &p,
            &[r#"{"type":"user","message":{"role":"user","content":"original first message"}}"#],
        );
        assert_eq!(
            first_user_message_cached(&p).as_deref(),
            Some("original first message")
        );

        // Rewrite with a different first message AND bump the mtime — the
        // summary cache is not mtime-keyed, so it must keep the original.
        write_jsonl(
            &p,
            &[
                r#"{"type":"user","message":{"role":"user","content":"a totally different message"}}"#,
            ],
        );
        assert_eq!(
            first_user_message_cached(&p).as_deref(),
            Some("original first message"),
            "immutable summary must not be re-read"
        );

        let _ = std::fs::remove_file(&p);
    }

    // A scan can observe a fresh session's JSONL after Claude Code flushes its
    // meta lines but before the first user prompt lands. That None must not be
    // cached, or the session stays summary-less (and Haiku-title-less) for the
    // life of the process.
    #[test]
    fn first_user_message_cached_does_not_cache_none() {
        let _guard = PARSE_COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let p = fresh_jsonl("summary-none-not-cached");
        write_jsonl(
            &p,
            &[
                r#"{"type":"mode","mode":"normal","sessionId":"s"}"#,
                r#"{"type":"permission-mode","permissionMode":"default","sessionId":"s"}"#,
            ],
        );
        assert_eq!(
            first_user_message_cached(&p),
            None,
            "no user message yet → None"
        );

        // The first prompt arrives; the next scan tick must pick it up.
        write_jsonl(
            &p,
            &[
                r#"{"type":"mode","mode":"normal","sessionId":"s"}"#,
                r#"{"type":"permission-mode","permissionMode":"default","sessionId":"s"}"#,
                r#"{"type":"user","message":{"role":"user","content":"first real prompt"}}"#,
            ],
        );
        assert_eq!(
            first_user_message_cached(&p).as_deref(),
            Some("first real prompt"),
            "None must not have been cached"
        );

        let _ = std::fs::remove_file(&p);
    }

    // A first prompt that starts inside the 4KB head window but extends past
    // it is discarded as a partial line by read_jsonl_head — the streaming
    // fallback must recover it.
    #[test]
    fn first_user_message_cached_finds_message_straddling_head_window() {
        let _guard = PARSE_COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let p = fresh_jsonl("summary-straddle");
        let pad = "x".repeat(3500);
        let long_msg = format!("start of a long pasted prompt {}", "y".repeat(2000));
        write_jsonl(
            &p,
            &[
                &format!(r#"{{"type":"file-history-snapshot","snapshot":{{"pad":"{pad}"}}}}"#),
                &format!(r#"{{"type":"user","message":{{"role":"user","content":"{long_msg}"}}}}"#),
            ],
        );
        let got = first_user_message_cached(&p).expect("retry window must find the message");
        assert!(got.starts_with("start of a long pasted prompt"));

        let _ = std::fs::remove_file(&p);
    }

    // A prompt longer than the old 256 KiB retry window, behind
    // `queue-operation` lines that carry no cwd — the shape that hid a quarter
    // of a real archive. Both the summary and the cwd must surface.
    #[test]
    fn summary_and_cwd_found_past_a_huge_first_prompt() {
        let _guard = PARSE_COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let p = fresh_jsonl("huge-first-prompt");
        let queued = "q".repeat(200 * 1024);
        let prompt = format!("refactor the parser {}", "y".repeat(300 * 1024));
        write_jsonl(
            &p,
            &[
                &format!(
                    r#"{{"type":"queue-operation","operation":"enqueue","content":"{queued}"}}"#
                ),
                r#"{"type":"queue-operation","operation":"dequeue"}"#,
                &format!(
                    r#"{{"type":"user","cwd":"/tmp/deep","message":{{"role":"user","content":"{prompt}"}}}}"#
                ),
            ],
        );
        let got = first_user_message_cached(&p).expect("summary past 256 KiB");
        assert!(got.starts_with("refactor the parser"));
        assert_eq!(cwd_cached(&p).as_deref(), Some("/tmp/deep"));

        let _ = std::fs::remove_file(&p);
    }

    // The cwd line may not have landed yet; that None must not stick.
    #[test]
    fn cwd_cached_does_not_cache_none() {
        let _guard = PARSE_COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let p = fresh_jsonl("cwd-none-not-cached");
        write_jsonl(&p, &[r#"{"type":"mode","mode":"normal","sessionId":"s"}"#]);
        assert_eq!(cwd_cached(&p), None);

        write_jsonl(
            &p,
            &[
                r#"{"type":"mode","mode":"normal","sessionId":"s"}"#,
                r#"{"type":"user","cwd":"/tmp/late","message":{"role":"user","content":"hi"}}"#,
            ],
        );
        assert_eq!(cwd_cached(&p).as_deref(), Some("/tmp/late"));

        let _ = std::fs::remove_file(&p);
    }

    // The tail that settles the state ends at the newest tool call. The reply
    // sits further back, behind 200 KiB of results: found once by reading on,
    // then kept while the tail shows neither a new reply nor a new prompt.
    #[test]
    fn the_last_reply_outlives_a_long_run_of_tool_calls() {
        let _guard = PARSE_COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let p = fresh_jsonl("long-run");
        let result = format!(
            r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"t","content":"{}"}}]}}}}"#,
            "x".repeat(2_000)
        );
        let call = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t","name":"Bash","input":{}}]}}"#;
        let mut lines = vec![
            r#"{"type":"user","message":{"content":"fix it"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"I run the tests."}]}}"#,
        ];
        lines.extend(std::iter::repeat_n(result.as_str(), 100));
        lines.push(call);
        write_jsonl(&p, &lines);

        let said = |p: &Path| derive_state_cached(p).unwrap().last_reply.clone();
        assert_eq!(said(&p).as_deref(), Some("I run the tests."));

        lines.extend(std::iter::repeat_n(result.as_str(), 100));
        lines.push(call);
        write_jsonl(&p, &lines);
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(SystemTime::now() + std::time::Duration::from_secs(2))
            .unwrap();
        assert_eq!(said(&p).as_deref(), Some("I run the tests."));
    }

    // retain_cached evicts entries whose paths are absent from the visited set,
    // forcing a re-parse on the next access (proving the entry was dropped).
    #[test]
    fn retain_cached_evicts_unvisited_paths() {
        let _guard = PARSE_COUNTER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let p = fresh_jsonl("evict");
        write_jsonl(
            &p,
            &[r#"{"type":"user","message":{"role":"user","content":"hi"}}"#],
        );
        let before = state_derive_parse_count();
        let _ = derive_state_cached(&p).expect("derive");
        assert_eq!(state_derive_parse_count(), before + 1);

        // Evict with an empty visited set (this path was not seen this scan).
        retain_cached(&HashSet::new());

        // Next access misses the cache → re-parses.
        let _ = derive_state_cached(&p).expect("derive after evict");
        assert_eq!(
            state_derive_parse_count(),
            before + 2,
            "evicted entry must be re-parsed on next access"
        );

        let _ = std::fs::remove_file(&p);
    }
}
