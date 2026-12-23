//! Codewhale (formerly DeepSeek TUI). SavedSession stores the active branch
//! in messages. Never replay the journal, checkpoints or approval receipts.
//! https://github.com/codewhale-hq/Codewhale/blob/main/crates/engine/src/session_manager.rs
use super::{unix, Chat};
use serde_json::Value;
use std::collections::HashMap;

fn hidden(v: &Value) -> bool {
    [
        "hidden",
        "internal",
        "private",
        "synthetic",
        "is_meta",
        "subagent",
    ]
    .iter()
    .any(|key| v[*key] == true)
        || v["visible"] == false
        || matches!(
            v["visibility"].as_str(),
            Some("internal" | "hidden" | "private")
        )
        || v["spawn_depth"].as_u64().unwrap_or(0) > 0
}

// Only the journal has per-message timestamps. Follow the active leaf back
// once and use a timestamp only for an exact match in the saved projection.
// A missing clock stays zero so a later save cannot create a new user turn.
fn active_entries(journal: &Value, count: usize) -> Option<Vec<&Value>> {
    let entries = journal["entries"].as_array()?;
    let mut by_id = HashMap::new();
    for entry in entries {
        if by_id.insert(entry["id"].as_str()?, entry).is_some() {
            return None;
        }
    }
    let mut branch = Vec::new();
    let mut id = journal["leaf_id"].as_str()?;
    loop {
        let entry = by_id.remove(id)?;
        branch.push(entry);
        let Some(parent) = entry["parent_id"].as_str() else {
            break;
        };
        id = parent;
    }
    branch.reverse();
    (branch.len() == count).then_some(branch)
}

fn internal_text(text: &str) -> bool {
    [
        "<codewhale:",
        "<deepseek:",
        "<system-reminder>",
        "<archived_context",
        "<system_instruction>",
        "<think>",
        "<thinking>",
        "<task-notification>",
        "[compaction summary]",
        "[branch summary]",
    ]
    .iter()
    .any(|tag| text.contains(tag))
}

fn append(chat: &mut Chat, message: &Value, at: u64) {
    let role = match message["role"].as_str() {
        Some("user") => "user",
        Some("assistant") => "assistant",
        Some("assistant_interrupted") => {
            chat.status = "idle";
            return;
        }
        _ => return,
    };
    let Some(blocks) = message["content"].as_array() else {
        return;
    };
    // Tool results and runtime handoffs also have role=user. Never extract
    // sibling text from these packets or recurse into their nested content.
    let mut parts = Vec::new();
    let mut calling_tool = false;
    for block in blocks {
        match block["type"].as_str() {
            Some("text") => {
                let text = block["text"].as_str().unwrap_or_default().trim();
                if internal_text(text) {
                    return;
                }
                if !hidden(block) && !text.is_empty() && !text.contains("<turn_meta>") {
                    parts.push(text);
                }
            }
            Some("image_url") => {}
            Some("thinking" | "redacted_thinking") if role == "assistant" => {}
            Some("tool_use" | "server_tool_use") if role == "assistant" => calling_tool = true,
            _ => return,
        }
    }
    if !parts.is_empty() {
        chat.push(role, &parts.join("\n"), at);
        chat.status = if role == "user" || calling_tool {
            "running"
        } else {
            "done"
        };
    } else if calling_tool {
        chat.status = "running";
    }
}

pub(super) fn parse(raw: &str, clipped: bool) -> Option<Chat> {
    if clipped {
        return None;
    }
    let doc: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let meta = &doc["metadata"];
    if meta["id"].as_str()?.trim().is_empty()
        || meta["archived"] == true
        || hidden(&doc)
        || hidden(meta)
        || hidden(&doc["journal"])
        || !matches!(
            meta["mode"].as_str(),
            None | Some("agent" | "plan" | "ask" | "interactive")
        )
    {
        return None;
    }
    let messages = doc["messages"].as_array()?;
    let branch = active_entries(&doc["journal"], messages.len());
    let mut chat = Chat {
        cwd: meta["workspace"].as_str().unwrap_or_default().to_owned(),
        tokens: meta["total_tokens"].as_u64().unwrap_or_default(),
        ..Chat::default()
    };
    for (i, message) in messages.iter().enumerate() {
        let entry = branch.as_ref().map(|b| b[i]);
        if hidden(message) || entry.is_some_and(hidden) {
            continue;
        }
        let at = entry
            .filter(|e| &e["message"] == message)
            .map(|e| unix(&e["created_at"]))
            .unwrap_or_default();
        append(&mut chat, message, at);
    }
    if chat.first.is_empty() {
        return None;
    }
    if let Some(title) = meta["title"]
        .as_str()
        .filter(|s| !internal_text(s) && !s.contains("<turn_meta>"))
    {
        chat.title = title.to_owned();
    }
    if let Some(last) = doc["turn_outcomes"].as_array().and_then(|rows| rows.last()) {
        if last["status"] == "failed"
            && last["after_message_count"].as_u64() == Some(messages.len() as u64)
        {
            chat.status = "error";
        }
    }
    Some(chat)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "metadata": {"id":"chat", "workspace":"project", "mode":"agent", "total_tokens":19},
            "messages":[
                {"role":"user","content":[{"type":"text","text":"Hi"},{"type":"text","text":"<turn_meta>private</turn_meta>"}]},
                {"role":"assistant","content":[{"type":"thinking","thinking":"private"},{"type":"text","text":"Hello"}]}
            ]
        })
    }

    #[test]
    fn only_visible_active_branch_text() {
        let mut doc = sample();
        doc["messages"].as_array_mut().unwrap().extend([
            json!({"role":"system","content":[{"type":"text","text":"private"}]}),
            json!({"role":"user","content":[{"type":"text","text":"<codewhale:runtime_event>private"},{"type":"text","text":"private"}]}),
            json!({"role":"user","content":[{"type":"tool_result","content":"private"},{"type":"text","text":"private"}]}),
            json!({"role":"assistant","hidden":true,"content":[{"type":"text","text":"private"}]}),
        ]);
        let chat = parse(&doc.to_string(), false).unwrap();
        assert_eq!(chat.messages.len(), 2);
        assert_eq!(chat.messages[0]["text"], "Hi");
        assert_eq!(chat.messages[1]["text"], "Hello");
        assert_eq!((chat.tokens, chat.status), (19, "done"));
    }

    #[test]
    fn ignores_off_branch_and_intermediate_tools() {
        let mut doc = sample();
        doc["messages"][1]["content"] =
            json!([{"type":"text","text":"Checking"},{"type":"tool_use","input":"private"}]);
        doc["journal"] = json!({"leaf_id":"b","entries":[
            {"id":"a","message":doc["messages"][0],"created_at":"2026-01-01T00:00:00Z"},
            {"id":"old","parent_id":"a","message":{"role":"assistant","content":[{"type":"text","text":"private"}]}},
            {"id":"b","parent_id":"a","message":doc["messages"][1],"created_at":"2026-01-01T00:00:02Z"}
        ]});
        let chat = parse(&doc.to_string(), false).unwrap();
        assert_eq!(chat.messages.len(), 2);
        assert_eq!(chat.messages[0]["at"], 1767225600);
        assert_eq!(chat.status, "running");
        doc["turn_outcomes"] =
            json!([{"status":"failed","after_message_count":2,"error":"private"}]);
        assert_eq!(parse(&doc.to_string(), false).unwrap().status, "error");
    }

    #[test]
    fn ignores_hidden_and_incomplete_sessions() {
        for field in [
            json!({"mode":"exec"}),
            json!({"mode":"stream-json"}),
            json!({"spawn_depth":1}),
            json!({"archived":true}),
        ] {
            let mut doc = sample();
            doc["metadata"]
                .as_object_mut()
                .unwrap()
                .extend(field.as_object().unwrap().clone());
            assert!(parse(&doc.to_string(), false).is_none());
        }
        assert!(parse(&sample().to_string(), true).is_none());
        assert!(parse("{", false).is_none());
    }
}
