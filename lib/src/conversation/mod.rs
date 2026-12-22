//! Agent transcript parsing: reading session logs, deriving session state,
//! extracting messages/metadata, and rendering content previews.
//!
//! Claude parsing lives in focused submodules, all re-exported flat at
//! `conversation::*`:
//! - `io` — JSONL reading, the grow-the-tail loop every dialect shares, and
//!   streaming block counters.
//! - `cache` — mtime-keyed memoization of derived state and summaries.
//! - `state` — entry classification and the session-state machine.
//! - `messages` — message and metadata extraction.
//! - `render` — content-preview and tool-display rendering.
//!
//! Other dialects and helpers stay behind their module names, because their
//! items would clash with the flat Claude API:
//! - [`pi`] — Pi transcript parsing.
//! - [`codex`] — Codex rollout parsing.
//! - [`harness`] — the `harness` CLI's session documents.
//! - [`tool_count`] — incremental tool-use counts across every dialect.
//! - `classify` — the session-state machine every dialect adapts to.

use crate::agent::AgentKind;
use crate::models::ConversationMessage;
use serde_json::Value;

mod cache;
pub(crate) mod classify;
pub mod codex;
pub mod harness;
mod io;
mod messages;
pub mod pi;
mod render;
pub(crate) mod state;
pub mod tool_count;

#[cfg(test)]
pub(crate) mod test_util;

#[cfg(all(test, unix))]
pub(crate) use cache::state_derive_parse_count;
pub use cache::{
    cwd_cached, derive_state_cached, first_user_message_cached, retain_cached, StateDerivation,
};
pub(crate) use io::read_cwd;
pub use io::{
    count_blocks_in_reader, count_blocks_of_type, count_tool_uses_in_reader,
    read_first_user_message, read_jsonl_all, read_jsonl_head, read_jsonl_tail,
    read_jsonl_tail_for_state,
};
pub(crate) use messages::{extract_cwd, extract_started_at, full_text};
pub use messages::{
    extract_first_user_message, extract_last_activity, extract_last_assistant_message,
    extract_last_reply, extract_last_user_message, extract_messages, extract_metadata,
    extract_recap, extract_token_totals, parse_timestamp_ms, AUTOMATION_ROLE,
};
pub(crate) use render::{NO_CONTENT, NO_TEXT_CONTENT, THINKING_MARKER, TOOL_MARKER_PREFIX};
pub use state::{
    extract_context_tokens, extract_current_tool, extract_state, is_currently_thinking, CurrentTool,
};

/// The newest entries of `kind`'s transcript at `path`: about `max_bytes` of
/// its tail. A harness session is one document, so it comes whole.
pub(crate) fn read_tail_for(kind: AgentKind, path: &std::path::Path, max_bytes: u64) -> Vec<Value> {
    match kind {
        AgentKind::Harness => harness::read(path),
        AgentKind::Claude | AgentKind::Pi | AgentKind::Codex => read_jsonl_tail(path, max_bytes),
    }
}

/// Every entry of `kind`'s transcript at `path`.
pub(crate) fn read_all_for(kind: AgentKind, path: &std::path::Path) -> Vec<Value> {
    match kind {
        AgentKind::Harness => harness::read(path),
        AgentKind::Claude | AgentKind::Pi | AgentKind::Codex => read_jsonl_all(path),
    }
}

/// [`extract_messages`] in `kind`'s transcript dialect.
pub(crate) fn extract_messages_for(
    kind: AgentKind,
    entries: &[Value],
    count: usize,
) -> Vec<ConversationMessage> {
    match kind {
        AgentKind::Claude => extract_messages(entries, count),
        AgentKind::Pi => pi::extract_messages(entries, count),
        AgentKind::Codex => codex::extract_messages(entries, count),
        AgentKind::Harness => harness::extract_messages(entries, count),
    }
}

/// [`extract_last_assistant_message`] in `kind`'s transcript dialect.
pub(crate) fn extract_last_assistant_message_for(
    kind: AgentKind,
    entries: &[Value],
) -> Option<String> {
    match kind {
        AgentKind::Claude => extract_last_assistant_message(entries),
        AgentKind::Pi => pi::extract_last_assistant_message(entries),
        AgentKind::Codex => codex::extract_last_assistant_message(entries),
        AgentKind::Harness => harness::extract_last_assistant_message(entries),
    }
}

/// How the newest reply of `kind`'s transcript ends (see
/// [`messages::closing_paragraph`]).
pub(crate) fn closing_words(kind: AgentKind, entries: &[Value]) -> Option<String> {
    let reply = extract_last_assistant_message_for(kind, entries)?;
    Some(messages::closing_paragraph(&reply))
}

/// [`extract_token_totals`] in `kind`'s transcript dialect.
pub(crate) fn extract_token_totals_for(kind: AgentKind, entries: &[Value]) -> (u64, u64) {
    match kind {
        AgentKind::Claude => extract_token_totals(entries),
        AgentKind::Pi => pi::extract_token_totals(entries),
        AgentKind::Codex => codex::extract_token_totals(entries),
        AgentKind::Harness => harness::extract_token_totals(entries),
    }
}
