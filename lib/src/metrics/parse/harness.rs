use super::{extract_bash_commands, project_of, AssistantCall, ParsedSession, ToolUse};
use crate::conversation::harness::Doc;
use crate::metrics::cost::Tokens;
use std::collections::HashSet;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// A harness session file records each request's tokens but not when it ran,
/// so the session is one synthetic call, as for Codex: its token total, the
/// cost harness itself computed, and the file's mtime as its time.
///
/// A call harness cancelled has a result that says so; any other call with a
/// result completed. A call with no result counts as in flight, not
/// interrupted: harness answers every call before it saves.
pub(super) fn parse_harness_session_file(path: &Path) -> Option<ParsedSession> {
    let doc = Doc::load(path)?;
    let tokens = Tokens {
        input: doc.total.input,
        output: doc.total.output,
        cache_read: doc.total.cache_read,
        cache_creation: doc.total.cache_write,
    };
    let tool_uses: Vec<ToolUse> = doc
        .tool_calls()
        .map(|call| ToolUse {
            name: call.name.to_string(),
            id: call.id.to_string(),
            bash_commands: match call.name {
                "bash" => extract_bash_commands(call.command.unwrap_or_default()),
                _ => Vec::new(),
            },
        })
        .collect();
    if tokens.total() == 0 && tool_uses.is_empty() {
        return None;
    }
    let tool_result_ids: HashSet<String> = doc.completed_calls().map(str::to_string).collect();
    let answered: HashSet<&str> = doc.answered_calls().collect();
    let in_flight_tool_use_ids = tool_uses
        .iter()
        .filter(|t| !answered.contains(t.id.as_str()))
        .map(|t| t.id.clone())
        .collect();
    let timestamp_ms = path
        .metadata()
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(doc.started_at, |d| d.as_millis() as u64);

    let call = AssistantCall {
        model: doc.model.clone(),
        tokens,
        timestamp_ms,
        tool_uses,
        // Zero is "harness had no price for this model", not "free".
        cost_override: Some(doc.cost_usd).filter(|c| *c > 0.0),
        // `/compact` and `/clear` start a new file with new counts, so no
        // call is ever stored twice.
        dedup_key: String::new(),
        folded: true,
    };

    Some(ParsedSession {
        session_id: doc.id.clone(),
        project: project_of(Some(&doc.cwd)),
        cwd: doc.cwd.clone(),
        jsonl_path: path.to_path_buf(),
        is_subagent: false,
        calls: vec![call],
        tool_result_ids,
        in_flight_tool_use_ids,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conversation::harness::test_util::session;
    use serde_json::{json, Value};

    fn parse(doc: &Value) -> Option<ParsedSession> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.json");
        std::fs::write(&path, doc.to_string()).unwrap();
        parse_harness_session_file(&path)
    }

    /// Whether the analysis would count `id` as an interrupted tool call.
    fn interrupted(s: &ParsedSession, id: &str) -> bool {
        !s.tool_result_ids.contains(id) && !s.in_flight_tool_use_ids.contains(id)
    }

    #[test]
    fn the_session_is_one_folded_call_with_harness_own_cost() {
        let s = parse(&session("s1", "/tmp/proj")).unwrap();
        assert_eq!((s.session_id.as_str(), s.project.as_str()), ("s1", "proj"));
        assert_eq!(s.calls.len(), 1);
        let call = &s.calls[0];
        assert!(call.folded);
        assert_eq!(call.model, "gpt-6.1-sol");
        assert_eq!(call.tokens.total(), 1040);
        assert_eq!(call.tokens.cache_read, 900);
        assert_eq!(call.cost_override, Some(0.0125));
        assert_eq!(call.tool_uses[0].bash_commands, ["ls"]);
        assert!(!interrupted(&s, "c1"));
    }

    #[test]
    fn a_cancelled_call_is_an_interruption_and_an_unanswered_one_is_not() {
        let mut doc = session("s1", "/tmp/proj");
        doc["messages"][2]["parts"][0]["content"] = "cancelled by user".into();
        doc["messages"]
            .as_array_mut()
            .unwrap()
            .push(json!({"role": "assistant", "parts": [
                {"type": "tool_call", "id": "c2", "name": "read", "args": {"path": "a.rs"}},
            ]}));
        let s = parse(&doc).unwrap();
        assert!(interrupted(&s, "c1"));
        assert!(!interrupted(&s, "c2"));
    }

    #[test]
    fn a_session_with_no_usage_and_no_tools_is_skipped() {
        let doc = json!({"id": "s1", "cwd": "/tmp/proj", "model": "m", "messages": [
            {"role": "user", "parts": [{"type": "text", "text": "hi"}]},
        ]});
        assert!(parse(&doc).is_none());
    }

    #[test]
    fn an_unpriced_session_has_no_cost_override() {
        let mut doc = session("s1", "/tmp/proj");
        doc["cost_usd"] = json!(0.0);
        assert_eq!(parse(&doc).unwrap().calls[0].cost_override, None);
    }
}
