//! Only visible text authored by a user or an assistant belongs in a transcript.
//! The observer reads a bounded window on demand. No separate chat database.
use serde_json::{json, Value};

#[derive(Default)]
pub struct Page {
    pub messages: Vec<Value>,
    pub more: bool,
    pub hint: String,
}

pub const MAX_MESSAGES: usize = 256;

// Codex records model output produced for context compression as a normal
// assistant message, with a flag on the rollout envelope. Do not use a
// heading like "Active task" as a filter: it can also be a real answer.
// See openai/codex: codex-rs/history/src/{lib,rollout_payload}.rs.
pub(crate) fn compaction_output(item: &Value) -> bool {
    let meta = &item["metadata"];
    meta["compaction_output"] == true
        || meta["compactionOutput"] == true
        || item["internal_chat_message_metadata_passthrough"]["content_item_kinds"]
            .as_array()
            .is_some_and(|kinds| {
                !kinds.is_empty()
                    && kinds
                        .iter()
                        .all(|k| k.as_str().is_some_and(|s| s.starts_with("compaction.")))
            })
}

pub fn message(role: &str, text: &str, at: u64) -> Option<Value> {
    let raw = text.trim();
    if !matches!(role, "user" | "assistant") || raw.is_empty() {
        return None;
    }
    let body = if crate::observe::sensitive(raw) {
        "已隐藏可能含有敏感信息的消息".to_owned()
    } else {
        let mut it = raw.chars().filter(|c| {
            (!c.is_control() || matches!(c, '\n' | '\t'))
                && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        });
        let mut out: String = it.by_ref().take(8192).collect();
        if it.next().is_some() {
            out.push_str("…\n（消息过长，完整内容请在原会话中查看）");
        }
        out
    };
    (!body.trim().is_empty()).then(|| json!({"role":role,"text":body,"at":at}))
}
