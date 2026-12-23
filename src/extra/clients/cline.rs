//! Cline CLI v1, not the extension's api_conversation_history.json.
//! cline/cline: sdk/packages/core/docs/messages-contract-v1.md and
//! src/{services/session-artifacts,session/models/session-manifest}.ts.
use super::*;
use std::env;

fn manifest(path: &Path, id: &str) -> Option<Value> {
    let dir = path.parent()?;
    if dir.file_name()?.to_str()? != id
        || !directory(dir)
        || path.file_name()?.to_str()?.strip_suffix(".messages.json")? != id
        || !crate::acp::native::valid_sid(id)
    {
        return None;
    }
    // Derive the sibling from the discovered filename. A manifest path is
    // checked for equality only, never followed.
    let sibling = path.with_extension("").with_extension("json");
    let meta = plain(&sibling)?;
    if !meta.is_file() || meta.len() > 512 * 1024 {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(&sibling)
        .ok()?
        .take(meta.len() + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 != meta.len() {
        return None;
    }
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    if v["version"] != 1
        || v["session_id"] != id
        || v["source"] != "cli"
        || !v["parent_session_id"].is_null()
        || v.get("messages_path")
            .is_some_and(|p| p.as_str().map(Path::new) != Some(path))
    {
        return None;
    }
    Some(v)
}

fn same_profile(path: &Path) -> bool {
    let Some(data) = path.ancestors().nth(3) else {
        return false;
    };
    [("CLINE_DATA_DIR", Some(data)), ("CLINE_DIR", data.parent())]
        .iter()
        .all(|(key, expected)| env::var_os(key).is_none_or(|p| Some(Path::new(&p)) == *expected))
}

fn user_text(s: &str) -> Option<&str> {
    let mut s = s.trim();
    if let Some((_, body)) = s.split_once("<user_input") {
        s = body
            .split_once('>')?
            .1
            .split_once("</user_input>")?
            .0
            .trim();
    }
    if s.starts_with("[TASK RESUMPTION]")
        || s.starts_with("<mode_notice>")
        || s.starts_with("<environment_details>")
        || s == "The user approved switching to act mode. Continue with the approved plan now."
    {
        return None;
    }
    Some(s)
}

pub(super) fn parse(path: &Path, raw: &str, clipped: bool) -> Option<Chat> {
    if clipped {
        return None;
    }
    let doc: Value = serde_json::from_str(raw).ok()?;
    if doc["version"] != 1 || doc["agent"] != "lead" || !doc["taskType"].is_null() {
        return None;
    }
    let id = doc["sessionId"].as_str()?;
    let meta = manifest(path, id)?;
    let cwd = meta["cwd"].as_str()?;
    if !Path::new(cwd).is_absolute() || cwd.len() >= 2048 || cwd.chars().any(char::is_control) {
        return None;
    }
    let mut chat = Chat {
        cwd: cwd.to_owned(),
        title: caption(meta["metadata"]["title"].as_str().unwrap_or_default()),
        ..Chat::default()
    };
    let mut final_answer = false;
    for msg in doc["messages"].as_array()? {
        final_answer = false;
        let role = msg["role"].as_str()?;
        let parts = msg["content"].as_array()?;
        let display = &msg["metadata"];
        if !matches!(role, "user" | "assistant")
            || msg["hidden"] == true
            || msg["isMeta"] == true
            || matches!(
                display["displayRole"].as_str(),
                Some("system" | "status" | "error")
            )
            || matches!(
                display["kind"].as_str(),
                Some("compaction" | "compaction_summary")
            )
            || parts.iter().any(|p| p["type"] == "tool_result")
        {
            continue;
        }
        let text = parts
            .iter()
            .filter(|p| p["type"] == "text" && p["hidden"] != true && p["thought"] != true)
            .filter_map(|p| p["text"].as_str())
            .filter_map(|s| {
                if role == "user" {
                    user_text(s)
                } else {
                    Some(s)
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let at = unix(&msg["ts"]);
        chat.push(role, &text, at);
        if role == "assistant" {
            let usage = &msg["metrics"];
            for key in [
                "inputTokens",
                "outputTokens",
                "cacheReadTokens",
                "cacheWriteTokens",
            ] {
                chat.tokens = chat
                    .tokens
                    .saturating_add(usage[key].as_u64().unwrap_or_default());
            }
            final_answer = usage["outputTokens"].is_u64()
                && usage["inputTokens"].is_u64()
                && !parts.iter().any(|p| p["type"] == "tool_use")
                && chat.messages.last().is_some_and(|m| {
                    m["role"] == "assistant" && !text.trim().is_empty() && m["text"] == text.trim()
                });
        }
    }
    chat.status = match meta["status"].as_str() {
        Some("completed" | "idle") if final_answer && chat.user_count > 0 => {
            if !chat.clipped && same_profile(path) {
                chat.native_id = Some(id.to_owned());
            }
            "done"
        }
        Some("running" | "pending") => "running",
        Some("failed") => "error",
        _ => "idle",
    };
    (!chat.messages.is_empty()).then_some(chat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_joins_only_matching_lead_and_manifest_and_filters_private_blocks() {
        let id = format!(
            "{}_{}_cli",
            timestamp(SystemTime::now()),
            std::process::id()
        );
        let dir = env::temp_dir().join(&id);
        fs::create_dir(&dir).unwrap();
        let path = dir.join(format!("{id}.messages.json"));
        let manifest = dir.join(format!("{id}.json"));
        let mut meta = json!({"version":1,"source":"cli","session_id":id,"status":"completed",
            "cwd":dir,"messages_path":path,"metadata":{"title":"demo"}});
        let mut doc = json!({"version":1,"agent":"lead","sessionId":id,"messages":[
            {"role":"user","content":[{"type":"text","text":"<user_input mode=\"act\">hello</user_input>"}]},
            {"role":"assistant","content":[{"type":"thinking","thinking":"private"},{"type":"tool_use","name":"read"}]},
            {"role":"user","content":[{"type":"tool_result","content":"private"},{"type":"text","text":"private"}]},
            {"role":"assistant","content":[{"type":"text","text":"done"}],"metrics":{"inputTokens":3,"outputTokens":2}}
        ]});
        let read = |v: &Value| parse(&path, &v.to_string(), false);
        assert!(read(&doc).is_none());
        fs::write(&manifest, meta.to_string()).unwrap();
        let chat = read(&doc).unwrap();
        assert_eq!(
            (chat.status, chat.messages.len(), chat.tokens),
            ("done", 2, 5)
        );
        assert_eq!(chat.messages[0]["text"], "hello");
        assert_eq!(chat.messages[1]["text"], "done");
        assert_eq!(
            chat.native_id.as_deref(),
            same_profile(&path).then_some(id.as_str())
        );
        assert!(parse(&path, &doc.to_string(), true).is_none());
        doc["agent"] = json!("subagent");
        assert!(read(&doc).is_none());
        doc["agent"] = json!("lead");
        meta["status"] = json!("running");
        fs::write(&manifest, meta.to_string()).unwrap();
        assert!(read(&doc).unwrap().native_id.is_none());
        meta["status"] = json!("idle");
        fs::write(&manifest, meta.to_string()).unwrap();
        doc["messages"][3]["metrics"] = Value::Null;
        assert!(read(&doc).unwrap().native_id.is_none());
        meta["messages_path"] = json!("other.messages.json");
        fs::write(&manifest, meta.to_string()).unwrap();
        assert!(read(&doc).is_none());
        fs::remove_file(manifest).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
