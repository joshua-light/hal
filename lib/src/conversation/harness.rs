//! The `harness` CLI's saved sessions: one JSON document per session,
//! rewritten whole at every save, at `<data dir>/harness/sessions/<id>.json`.
//!
//! The other dialects are JSONL, read by the tail. This one is read whole:
//! [`read`] returns the document as the single entry the `extract_*`
//! functions take, and [`digest`] caches what a card shows of it. Session
//! state is not derived here: a running harness reports its own in a status
//! file (see [`crate::sessions::hal_code`]).

use crate::conversation::render::truncate_plain;
use crate::conversation::{NO_TEXT_CONTENT, TOOL_MARKER_PREFIX};
use crate::models::ConversationMessage;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

/// What harness writes as the result of a call the user interrupted.
const CANCELLED: &str = "cancelled by user";

/// A session file. Fields a reader here has no use for are left out; a file
/// from an older harness lacks `started_at`.
#[derive(Deserialize)]
pub(crate) struct Doc {
    pub(crate) id: String,
    pub(crate) cwd: String,
    /// Epoch milliseconds; 0 when the file does not say.
    #[serde(default)]
    pub(crate) started_at: u64,
    #[serde(default)]
    pub(crate) model: String,
    /// The whole session's token counts.
    #[serde(default)]
    pub(crate) total: Usage,
    #[serde(default)]
    pub(crate) cost_usd: f64,
    /// One entry per model request, in order.
    #[serde(default)]
    pub(crate) requests: Vec<Usage>,
    #[serde(default)]
    pub(crate) messages: Vec<Message>,
}

/// `input` excludes cached tokens: a request's prompt is [`Usage::prompt`].
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Usage {
    pub(crate) input: u64,
    pub(crate) output: u64,
    pub(crate) cache_read: u64,
    pub(crate) cache_write: u64,
}

impl Usage {
    pub(crate) fn prompt(&self) -> u64 {
        self.input + self.cache_read + self.cache_write
    }
}

#[derive(Deserialize)]
pub(crate) struct Message {
    role: String,
    #[serde(default)]
    parts: Vec<Part>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Part {
    Text {
        text: String,
    },
    ToolCall {
        #[serde(default)]
        id: String,
        name: String,
        #[serde(default)]
        args: Value,
    },
    ToolResult {
        #[serde(default)]
        id: String,
        #[serde(default)]
        content: String,
    },
    /// Provider data replayed verbatim: nothing to show.
    #[serde(other)]
    Other,
}

/// A tool call as the metrics read it.
pub(crate) struct ToolCall<'a> {
    pub(crate) id: &'a str,
    pub(crate) name: &'a str,
    /// The shell command of a `bash` call.
    pub(crate) command: Option<&'a str>,
}

impl Message {
    fn is_user(&self) -> bool {
        self.role == "user"
    }

    /// The text parts, joined. `None` for a message with no text, such as
    /// the tool results harness sends back in the user's role.
    fn text(&self) -> Option<String> {
        let texts: Vec<&str> = self
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Text { text } if !text.trim().is_empty() => Some(text.trim()),
                _ => None,
            })
            .collect();
        (!texts.is_empty()).then(|| texts.join("\n"))
    }
}

impl Doc {
    pub(crate) fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    /// The document behind `entries`, as [`read`] returns them.
    fn of(entries: &[Value]) -> Option<Self> {
        Self::deserialize(entries.first()?).ok()
    }

    /// The text of each message the user typed, in order.
    fn user_texts(&self) -> impl DoubleEndedIterator<Item = String> + '_ {
        self.messages
            .iter()
            .filter(|m| m.is_user())
            .filter_map(Message::text)
    }

    /// Every tool call, in order.
    pub(crate) fn tool_calls(&self) -> impl Iterator<Item = ToolCall<'_>> {
        self.messages
            .iter()
            .flat_map(|m| &m.parts)
            .filter_map(|p| match p {
                Part::ToolCall { id, name, args } => Some(ToolCall {
                    id,
                    name,
                    command: args.get("command").and_then(Value::as_str),
                }),
                _ => None,
            })
    }

    /// The ids of calls that have a result, and that result.
    fn results(&self) -> impl Iterator<Item = (&str, &str)> {
        self.messages
            .iter()
            .flat_map(|m| &m.parts)
            .filter_map(|p| match p {
                Part::ToolResult { id, content } => Some((id.as_str(), content.as_str())),
                _ => None,
            })
    }

    /// The ids of calls that got any result, a cancellation included.
    pub(crate) fn answered_calls(&self) -> impl Iterator<Item = &str> {
        self.results().map(|(id, _)| id)
    }

    /// The ids of calls that ran to a result, as opposed to interrupted ones.
    pub(crate) fn completed_calls(&self) -> impl Iterator<Item = &str> {
        self.results()
            .filter(|(_, content)| *content != CANCELLED)
            .map(|(id, _)| id)
    }
}

/// The session file as the one entry the `extract_*` functions take; empty
/// when it is missing or mid-rewrite.
pub fn read(path: &Path) -> Vec<Value> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .into_iter()
        .collect()
}

/// What a card shows of a saved session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Digest {
    pub session_id: String,
    pub cwd: String,
    /// Epoch milliseconds; 0 when the file does not say.
    pub started_at: u64,
    pub model: Option<String>,
    pub first_user_message: Option<String>,
    pub last_user_message: Option<String>,
    /// Prompt tokens of the latest request.
    pub context_tokens: Option<u64>,
    pub tool_uses: u64,
}

impl Digest {
    fn of(doc: &Doc) -> Self {
        let preview = |text: String| truncate_plain(&text, 200);
        Self {
            session_id: doc.id.clone(),
            cwd: doc.cwd.clone(),
            started_at: doc.started_at,
            model: (!doc.model.is_empty()).then(|| doc.model.clone()),
            first_user_message: doc.user_texts().next().map(preview),
            last_user_message: doc.user_texts().next_back().map(preview),
            context_tokens: doc.requests.last().map(Usage::prompt).filter(|n| *n > 0),
            tool_uses: doc.tool_calls().count() as u64,
        }
    }
}

type Stamp = (SystemTime, u64);

fn cache() -> &'static Mutex<HashMap<PathBuf, (Stamp, Digest)>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (Stamp, Digest)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The digest of the session at `path`. A session file grows into megabytes
/// and every scan asks for every card's, so it is parsed only when its mtime
/// or length changed. `None` when the file is missing or not a session; a
/// file caught mid-rewrite keeps its previous digest.
pub fn digest(path: &Path) -> Option<Digest> {
    let meta = std::fs::metadata(path).ok()?;
    let stamp = (meta.modified().ok()?, meta.len());
    let cached = cache().lock().ok().and_then(|c| c.get(path).cloned());
    if let Some((seen, digest)) = &cached {
        if *seen == stamp {
            return Some(digest.clone());
        }
    }
    let Some(digest) = read_digest(path) else {
        return cached.map(|(_, digest)| digest);
    };
    if let Ok(mut c) = cache().lock() {
        c.insert(path.to_path_buf(), (stamp, digest.clone()));
    }
    Some(digest)
}

/// [`digest`] without the cache, for the archive walk over every session.
pub fn read_digest(path: &Path) -> Option<Digest> {
    Doc::load(path).as_ref().map(Digest::of)
}

/// Drop cached digests of files not in `live`, so the cache holds one entry
/// per session on the grid, not per session ever scanned.
pub fn retain_cached(live: &HashSet<PathBuf>) {
    if let Ok(mut c) = cache().lock() {
        c.retain(|path, _| live.contains(path));
    }
}

pub fn extract_messages(entries: &[Value], count: usize) -> Vec<ConversationMessage> {
    let Some(doc) = Doc::of(entries) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for message in &doc.messages {
        let mut parts: Vec<String> = Vec::new();
        for part in &message.parts {
            match part {
                Part::Text { text } if !text.trim().is_empty() => {
                    parts.push(truncate_plain(text, 200));
                }
                Part::ToolCall { name, .. } => parts.push(format!("{TOOL_MARKER_PREFIX}{name}]")),
                _ => {}
            }
        }
        // Tool results travel in the user's role; they are not dialogue.
        if parts.is_empty() && message.is_user() {
            continue;
        }
        out.push(ConversationMessage {
            role: if message.is_user() {
                "user"
            } else {
                "assistant"
            }
            .to_string(),
            content_preview: if parts.is_empty() {
                NO_TEXT_CONTENT.to_string()
            } else {
                parts.join(" ")
            },
            // Harness does not time its messages.
            timestamp: 0,
            model: None,
            stop_reason: None,
            input_tokens: None,
            output_tokens: None,
            cache_read_input_tokens: None,
            cache_creation_input_tokens: None,
        });
    }
    if out.len() > count {
        out.split_off(out.len() - count)
    } else {
        out
    }
}

/// Harness's side of [`crate::conversation::extract_last_assistant_message`]:
/// the newest assistant message with text, whole.
pub fn extract_last_assistant_message(entries: &[Value]) -> Option<String> {
    let doc = Doc::of(entries)?;
    doc.messages
        .iter()
        .rev()
        .filter(|m| !m.is_user())
        .find_map(Message::text)
}

/// Cumulative `(input, output)` tokens, cached input included.
pub fn extract_token_totals(entries: &[Value]) -> (u64, u64) {
    Doc::of(entries)
        .map(|doc| (doc.total.prompt(), doc.total.output))
        .unwrap_or((0, 0))
}

#[cfg(test)]
pub(crate) mod test_util {
    use serde_json::{json, Value};

    /// A two-turn session: a prompt, a tool call and its result, a reply,
    /// then a second prompt answered in text.
    pub(crate) fn session(id: &str, cwd: &str) -> Value {
        json!({
            "id": id,
            "started_at": 1_700_000_000_000u64,
            "cwd": cwd,
            "provider": "codex",
            "model": "gpt-6.1-sol",
            "effort": "medium",
            "total": {"input": 100, "output": 40, "cache_read": 900, "cache_write": 0, "reasoning": 8},
            "cost_usd": 0.0125,
            "requests": [
                {"input": 60, "output": 10, "cache_read": 0, "cache_write": 0},
                {"input": 20, "output": 20, "cache_read": 400, "cache_write": 0},
                {"input": 20, "output": 10, "cache_read": 500, "cache_write": 0},
            ],
            "messages": [
                {"role": "user", "parts": [{"type": "text", "text": "list the files\nplease"}]},
                {"role": "assistant", "parts": [
                    {"type": "native", "provider": "codex", "data": {"opaque": true}},
                    {"type": "text", "text": "Looking."},
                    {"type": "tool_call", "id": "c1", "name": "bash", "args": {"command": "ls"}},
                ]},
                {"role": "user", "parts": [
                    {"type": "tool_result", "id": "c1", "content": "a.rs\nb.rs", "is_error": false},
                ]},
                {"role": "assistant", "parts": [{"type": "text", "text": "Two files:\na.rs and b.rs"}]},
                {"role": "user", "parts": [{"type": "text", "text": "thanks"}]},
                {"role": "assistant", "parts": [{"type": "text", "text": "Any time."}]},
            ],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::session;
    use super::*;

    #[test]
    fn digest_reads_what_a_card_shows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.json");
        std::fs::write(&path, session("s1", "/tmp/proj").to_string()).unwrap();
        let d = digest(&path).unwrap();
        assert_eq!(d.session_id, "s1");
        assert_eq!(d.cwd, "/tmp/proj");
        assert_eq!(d.started_at, 1_700_000_000_000);
        assert_eq!(d.model.as_deref(), Some("gpt-6.1-sol"));
        assert_eq!(d.first_user_message.as_deref(), Some("list the files"));
        assert_eq!(d.last_user_message.as_deref(), Some("thanks"));
        assert_eq!(d.context_tokens, Some(520));
        assert_eq!(d.tool_uses, 1);
    }

    // A reader can land between the truncate and the write of a save. The
    // card must keep what it showed, not go blank for a tick.
    #[test]
    fn a_file_caught_mid_rewrite_keeps_its_last_digest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s2.json");
        std::fs::write(&path, session("s2", "/tmp/proj").to_string()).unwrap();
        let before = digest(&path).unwrap();
        std::fs::write(&path, "{\"id\": \"s2\", \"cw").unwrap();
        assert_eq!(digest(&path), Some(before));
    }

    #[test]
    fn a_file_that_is_not_a_session_has_no_digest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.json");
        std::fs::write(&path, "[1, 2, 3]").unwrap();
        assert_eq!(digest(&path), None);
        assert_eq!(digest(&dir.path().join("missing.json")), None);
    }

    #[test]
    fn messages_skip_tool_results_and_mark_tool_calls() {
        let entries = vec![session("s3", "/tmp/proj")];
        let msgs = extract_messages(&entries, 10);
        let shown: Vec<(&str, &str)> = msgs
            .iter()
            .map(|m| (m.role.as_str(), m.content_preview.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("user", "list the files"),
                ("assistant", "Looking. [tool: bash]"),
                ("assistant", "Two files:"),
                ("user", "thanks"),
                ("assistant", "Any time."),
            ]
        );
        assert_eq!(extract_messages(&entries, 2).len(), 2);
    }

    #[test]
    fn last_reply_is_whole_and_totals_count_cached_input() {
        let mut doc = session("s4", "/tmp/proj");
        doc["messages"].as_array_mut().unwrap().truncate(4);
        let entries = vec![doc];
        assert_eq!(
            extract_last_assistant_message(&entries).as_deref(),
            Some("Two files:\na.rs and b.rs")
        );
        assert_eq!(extract_token_totals(&entries), (1000, 40));
    }

    #[test]
    fn read_gives_one_entry_or_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s5.json");
        std::fs::write(&path, session("s5", "/tmp/proj").to_string()).unwrap();
        assert_eq!(read(&path).len(), 1);
        assert!(read(&dir.path().join("missing.json")).is_empty());
    }

    #[test]
    fn an_interrupted_call_is_not_a_completed_one() {
        let mut doc = session("s6", "/tmp/proj");
        doc["messages"][2]["parts"][0]["content"] = CANCELLED.into();
        let doc = Doc::deserialize(&doc).unwrap();
        let calls: Vec<_> = doc
            .tool_calls()
            .map(|c| (c.id, c.name, c.command))
            .collect();
        assert_eq!(calls, [("c1", "bash", Some("ls"))]);
        assert_eq!(doc.answered_calls().collect::<Vec<_>>(), ["c1"]);
        assert_eq!(doc.completed_calls().count(), 0);
    }
}
