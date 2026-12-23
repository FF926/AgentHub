//! Auggie rewrites ~/.augment/sessions/<uuid>.json on each update.
//! See augment-solutions/codeburn tests/fixtures/auggie and
//! junhoyeo/tokscale crates/tokscale-core/src/sessions/augment.rs.
use super::*;

fn primary(v: &Value) -> bool {
    v["isSubagent"] != true
        && v["isSubAgent"] != true
        && v["isSidechain"] != true
        && v["parentSessionId"].is_null()
        && v["rootTaskUuid"].is_null()
        && v["subAgentId"].is_null()
        && v["subagentId"].is_null()
}

// Only IDE workspace metadata identifies the project. A shell can have
// changed directories during a turn, and a workspace ID is not a path.
fn workspace(turns: &[Value]) -> Option<String> {
    let mut cwd = None;
    for turn in turns {
        for node in turn["exchange"]["request_nodes"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let ide = &node["ide_state_node"];
            let Some(folders) = ide.get("workspace_folders") else {
                continue;
            };
            let [folder] = folders.as_array()?.as_slice() else {
                return None;
            };
            let path = folder["folder_root"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| folder["repository_root"].as_str())?;
            if !Path::new(path).is_absolute()
                || path.len() >= 2048
                || path.chars().any(char::is_control)
                || cwd.is_some_and(|old: &str| Path::new(old) != Path::new(path))
            {
                return None;
            }
            cwd = Some(path);
        }
    }
    cwd.map(str::to_owned)
}

pub(super) fn parse(path: &Path, raw: &str, clipped: bool) -> Option<Chat> {
    if clipped || path.extension()? != "json" {
        return None;
    }
    let sid = path.file_stem()?.to_str()?;
    if sid.len() != 36
        || !sid.bytes().enumerate().all(|(n, c)| {
            if matches!(n, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    let doc: Value = serde_json::from_str(raw).ok()?;
    if doc["sessionId"] != sid || !primary(&doc) || !primary(&doc["agentState"]) {
        return None;
    }
    let turns = doc["chatHistory"].as_array()?;
    let mut chat = Chat::default();
    let mut requests = HashSet::new();
    for turn in turns {
        let exchange = &turn["exchange"];
        if !primary(turn)
            || !primary(exchange)
            || exchange.get("session_id").is_some_and(|id| id != sid)
        {
            return None;
        }
        chat.status = "idle";
        if turn["hidden"] == true || exchange["hidden"] == true || exchange["isMeta"] == true {
            continue;
        }
        let prompt = exchange["request_message"].as_str().unwrap_or("").trim();
        if prompt.is_empty() || prompt.starts_with('<') {
            continue;
        }
        let count = chat.user_count;
        chat.push("user", prompt, 0);
        if chat.user_count == count {
            continue;
        }
        if turn["completed"] != true {
            if turn["completed"] == false {
                chat.status = "running";
            }
            continue;
        }
        if !requests.insert(exchange["request_id"].as_str()?.trim()) || requests.contains("") {
            return None;
        }
        // Never render request_nodes, response_nodes, terminal state or
        // model reasoning. Only the completed exchange's visible text.
        let reply = exchange["response_text"].as_str().unwrap_or("").trim();
        if reply.is_empty() || reply.starts_with('<') {
            continue;
        }
        chat.push("assistant", reply, unix(&turn["finishedAt"]));
        if !chat
            .messages
            .last()
            .is_some_and(|m| m["role"] == "assistant")
        {
            continue;
        }
        chat.status = "done";
        let usage = exchange["response_nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .filter_map(|node| node["token_usage"].as_object())
            .find(|m| !m.is_empty());
        if let Some(usage) = usage {
            for key in [
                "input_tokens",
                "output_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
            ] {
                chat.tokens = chat
                    .tokens
                    .saturating_add(usage.get(key).and_then(Value::as_u64).unwrap_or_default());
            }
        }
    }
    if let Some(cwd) = workspace(turns) {
        chat.cwd = cwd;
        if chat.status == "done"
            && !chat.clipped
            && doc["archived"] != true
            && doc["busy"] != true
            && doc["agentState"]["isRunning"] != true
            && doc["pendingRequest"].is_null()
            && std::env::var_os("AUGMENT_HOME")
                .is_none_or(|p| Some(Path::new(&p)) == path.ancestors().nth(2))
        {
            chat.native_id = Some(sid.to_owned());
        }
    }
    (!chat.messages.is_empty()).then_some(chat)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    const ID: &str = "11111111-2222-3333-4444-555555555555";

    fn sample() -> Value {
        json!({"sessionId":ID,"chatHistory":[{"completed":true,"exchange":{
            "request_id":"r","request_message":"hello","response_text":"world",
            "request_nodes":[{"ide_state_node":{"workspace_folders":[{"folder_root":env::temp_dir()}],
                "current_terminal":{"current_working_directory":"private"}}}],
            "response_nodes":[{"tool_use":{"input":"private"}},{"token_usage":{"input_tokens":1}},
                {"token_usage":{"input_tokens":2,"output_tokens":4}}]}}]})
    }

    fn read(doc: &Value) -> Option<Chat> {
        let dir = env::var_os("AUGMENT_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir);
        parse(
            &dir.join("sessions").join(format!("{ID}.json")),
            &doc.to_string(),
            false,
        )
    }

    #[test]
    fn final_exchange_only_and_single_workspace() {
        let mut doc = sample();
        let chat = read(&doc).unwrap();
        assert_eq!(chat.native_id.as_deref(), Some(ID));
        assert_eq!(chat.tokens, 6);
        assert_eq!(chat.messages.len(), 2);
        assert_eq!(chat.messages[0]["text"], "hello");
        assert_eq!(chat.messages[1]["text"], "world");
        doc["chatHistory"][0]["exchange"]["request_nodes"][0]["ide_state_node"]
            ["workspace_folders"]
            .as_array_mut()
            .unwrap()
            .push(json!({"folder_root":env::temp_dir().join("other")}));
        assert!(read(&doc).unwrap().native_id.is_none());
    }

    #[test]
    fn refuses_incomplete_wrong_id_and_nested_sessions() {
        let mut doc = sample();
        doc["chatHistory"][0]["completed"] = json!(false);
        let chat = read(&doc).unwrap();
        assert!(chat.native_id.is_none());
        assert_eq!(chat.messages.len(), 1);
        doc["rootTaskUuid"] = json!("parent");
        assert!(read(&doc).is_none());
        doc = sample();
        doc["sessionId"] = json!("other");
        assert!(read(&doc).is_none());
        assert!(parse(Path::new("session.json"), &sample().to_string(), false).is_none());
    }
}
