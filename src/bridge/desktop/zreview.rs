//! ZCode PermissionRequest runs as a short-lived child process. Only the child
//! retains the original tool input. The desktop sees a bounded, typed card,
//! never an instruction to execute or to modify a standing permission rule.
use super::*;
use sha2::{Digest, Sha256};
use std::path::Path;

fn alias<'a>(data: &'a Value, name: &str, alt: &str) -> Option<&'a Value> {
    match (data.get(name), data.get(alt)) {
        (Some(a), Some(b)) if a != b => None,
        (Some(a), _) | (_, Some(a)) => Some(a),
        _ => None,
    }
}
fn nonempty(v: &Value, k: &str) -> bool {
    !string(v, k).trim().is_empty()
}
fn eligible(tool: &str, input: &Value) -> bool {
    match tool {
        "Read" => nonempty(input, "file_path"),
        "Write" => nonempty(input, "file_path") && input["content"].is_string(),
        "Edit" => {
            nonempty(input, "file_path")
                && input["old_string"].is_string()
                && input["new_string"].is_string()
        }
        "Bash" | "PowerShell" => nonempty(input, "command"),
        _ => false,
    }
}
fn build(data: &Value) -> Option<Vec<Value>> {
    if alias(data, "hookEventName", "hook_event_name")? != "PermissionRequest"
        || [
            "origin",
            "parentSessionId",
            "parent_session_id",
            "agentName",
            "agent_type",
            "mcp_server",
            "parentId",
        ]
        .iter()
        .any(|k| !data[*k].is_null())
        || [
            "isSubagent",
            "isSubAgent",
            "is_subagent",
            "sensitive",
            "isSecret",
        ]
        .iter()
        .any(|k| data[*k] == true)
        || data["approvalMode"] == "user-once"
    {
        return None;
    }
    let sid = alias(data, "sessionId", "session_id")?.as_str()?;
    let original = alias(data, "requestId", "request_id")?.as_str()?;
    let call = alias(data, "toolCallId", "tool_use_id")?.as_str()?;
    let tool = alias(data, "toolName", "tool_name")?.as_str()?;
    let input = alias(data, "toolInput", "tool_input")?;
    let cwd = string(data, "cwd");
    if !valid_zid(sid)
        || !crate::extra::same_workspace(cwd, cwd)
        || ![original, call].iter().all(|s| {
            !s.is_empty()
                && s.len() <= 200
                && !s.chars().any(|c| c.is_whitespace() || c.is_control())
        })
        || !input.is_object()
        || interactions::sensitive(input, 0)
    {
        return None;
    }
    let mut result = Vec::new();
    let mut add = |mut v: Value| -> Option<()> {
        let index = result.len() + 1;
        let id = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&json!([sid, original, call, index])).ok()?)
        )[..32]
            .to_owned();
        v["id"] = json!(id);
        v["questionIndex"] = json!(index);
        interactions::card(&v)?;
        result.push(json!({"sessionId":sid,"cwd":cwd,"requestId":id,"interaction":v}));
        Some(())
    };
    if tool == "AskUserQuestion" {
        if input
            .as_object()?
            .keys()
            .any(|k| !matches!(k.as_str(), "questions" | "metadata"))
        {
            return None;
        }
        let list = input["questions"].as_array()?;
        if !(1..=4).contains(&list.len()) {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        for q in list {
            let question = q["question"].as_str()?;
            let header = q["header"].as_str()?;
            let options = q["options"].as_array()?;
            if !seen.insert(question)
                || matches!(question, "__proto__" | "prototype" | "constructor")
                || !interactions::plain(header, 96)
                || q["sensitive"] == true
                || q["isSecret"] == true
                || !(1..=8).contains(&options.len())
            {
                return None;
            }
            let mut detail = question.to_owned();
            if q["multiSelect"] == true {
                detail.push_str("\n可在其他回答中用逗号分隔多项。");
            }
            let mut labels = vec![];
            let mut descriptions = vec![];
            for opt in options {
                let label = opt["label"].as_str()?;
                if opt.get("value").is_some_and(|s| s != label) {
                    return None;
                }
                let desc = ["description", "preview"]
                    .iter()
                    .map(|k| string(opt, k))
                    .filter(|v| !v.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                detail.push_str(&format!("\n{label}  {desc}"));
                labels.push(label);
                descriptions.push(desc);
            }
            add(
                json!({"kind":"question","questionHeader":header,"summary":question,"detail":detail,
                "options":labels,"optionDescriptions":descriptions,"canText":true,"canSkip":true,"questionCount":list.len()}),
            )?;
        }
    } else if eligible(tool, input) {
        let args = serde_json::to_string_pretty(input).ok()?;
        let detail = format!("{tool}\n{}\n{args}", string(data, "reason"));
        add(
            json!({"kind":"approval","summary":format!("{tool} 请求本次授权"),"questionHeader":tool,"detail":detail}),
        )?;
    } else {
        return None;
    }
    Some(result)
}

fn respond(data: &Value, mut send: impl FnMut(&Value) -> Option<Value>) -> Option<Value> {
    let events = build(data)?;
    let mut answers = serde_json::Map::new();
    let mut input = alias(data, "toolInput", "tool_input")?.clone();
    let decision = |decision: Value| json!({"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":decision}});
    for (i, e) in events.iter().enumerate() {
        let reply = send(e)?;
        if reply["ok"] != true || reply["requestId"] != e["requestId"] {
            return None;
        }
        let msg = &e["interaction"];
        if msg["kind"] == "approval" {
            return Some(decision(if reply["allow"].as_bool()? {
                json!({"behavior":"allow"})
            } else {
                json!({"behavior":"deny","message":"用户拒绝了本次请求。"})
            }));
        }
        if reply["skip"] == true {
            continue;
        }
        let text = reply["text"].as_str()?.trim();
        if text.is_empty() {
            return None;
        }
        let normalized = if input["questions"][i]["multiSelect"] == true
            && !msg["options"].as_array()?.contains(&json!(text))
        {
            text.split([',', '，'])
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            text.to_owned()
        };
        if normalized.is_empty() {
            return None;
        }
        answers.insert(msg["summary"].as_str()?.into(), json!(normalized));
    }
    if answers.is_empty() {
        return Some(decision(
            json!({"behavior":"deny","message":"用户跳过了本次提问。"}),
        ));
    }
    input["answers"] = Value::Object(answers);
    let out = decision(json!({"behavior":"allow","updatedInput":input}));
    (serde_json::to_vec(&out).ok()?.len() <= 32000).then_some(out)
}
pub fn zcode_hook(event: Value) -> Value {
    respond(&event, |e| {
        crate::ipc::call(json!({"provider":"zcode-native","event":e})).ok()
    })
    .unwrap_or_else(|| json!({}))
}

fn begin(h: &mut Hub, event: &Value, native: bool) -> Option<(Connection, String)> {
    let sid = string(event, "sessionId");
    let cwd = string(event, "cwd");
    let request = string(event, "requestId");
    if !permitted(h)
        || (native != h.desktop.z_review)
        || !valid_zid(sid)
        || !crate::extra::same_workspace(cwd, cwd)
        || request != string(&event["interaction"], "id")
        || h.desktop.resolved.iter().any(|s| s == request)
    {
        return None;
    }
    let card = interactions::card(&event["interaction"])?;
    let key = format!("zcode:{sid}");
    if h.hidden_children.contains_key(&key)
        || h.items.values().any(|e| {
            e.row["sourceId"] == key
                && ((!string(&e.row, "cwd").is_empty()
                    && !crate::extra::same_workspace(cwd, string(&e.row, "cwd")))
                    || (e.sender.is_some() && waiting(&e.row) && e.row["interactionId"] == request))
        })
    {
        return None;
    }
    if let Some(live) = h.desktop.live_zcode(&key) {
        if !crate::extra::same_workspace(cwd, string(live, "cwd"))
            || live["interaction"]["interactionId"] == request
        {
            return None;
        }
    }
    let id = h.token();
    let token = h.token();
    let (tx, rx) = mpsc::channel();
    let mut row = empty(&id);
    let project = Path::new(cwd)
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or(ZC);
    merge(
        &mut row,
        &json!({"agent":ZC,"project":project,"cwd":cwd,"sessionId":sid,
        "liveHook":true,"watchBound":true,"sourceId":key}),
        String::new(),
        false,
    );
    merge(&mut row, &card, token.clone(), false);
    row["interactionId"] = json!(request);
    if h.hidden(&row) {
        return None;
    }
    h.items.insert(
        id.clone(),
        Entry {
            row,
            key: None,
            sender: Some(tx),
        },
    );
    h.changed();
    Some((Connection { id, rx }, token))
}
// Bound each connection probe by the original per-page deadline. A late
// wake-up or a busy hub lock must not extend the user's approval window.
fn wait_slice(now: Instant, deadline: Instant) -> Option<Duration> {
    (now < deadline).then(|| (deadline - now).min(Duration::from_millis(350)))
}
pub(crate) fn receive(event: Value, native: bool, connected: impl Fn() -> bool) -> Value {
    let Some((conn, token)) = mutate(|h| begin(h, &event, native)) else {
        return json!({"ok":false});
    };
    let deadline = Instant::now() + Duration::from_secs(75);
    let answer = loop {
        if !connected() {
            break Err(mpsc::RecvTimeoutError::Disconnected);
        }
        let Some(wait) = wait_slice(Instant::now(), deadline) else {
            break Err(mpsc::RecvTimeoutError::Timeout);
        };
        match conn.rx.recv_timeout(wait) {
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            v => break v,
        }
    };
    let alive = connected();
    mutate(|h| {
        let current = h.items.remove(&conn.id);
        h.timeline.forget(&conn.id);
        h.changed();
        let request_id = string(&event, "requestId");
        if !alive
            || current.is_none()
            || !permitted(h)
            || h.desktop.z_review != native
            || h.desktop.resolved.iter().any(|s| s == request_id)
        {
            return json!({"ok":false});
        }
        let mut out = json!({"ok":true,"requestId":request_id});
        match answer {
            Ok(Action::Send { text, request }) if request == token => out["text"] = json!(text),
            Ok(Action::Approve { allow, request }) if request == token => {
                out["allow"] = json!(allow)
            }
            Ok(Action::Skip { request }) if request == token => out["skip"] = json!(true),
            _ => return json!({"ok":false}),
        }
        if wait_slice(Instant::now(), deadline).is_none() {
            return json!({"ok":false});
        }
        interactions::remember(h, request_id);
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Value {
        json!({"hookEventName":"PermissionRequest","cwd":std::env::current_dir().unwrap(),"requestId":"perm_1",
            "sessionId":"sess_1","toolCallId":"call_1","toolName":"AskUserQuestion",
            "toolInput":{"questions":[{"header":"更新","question":"如何处理？","options":[{"label":"保持现状","description":"不改动"}]},
            {"header":"其他","question":"还有建议吗？","options":[{"label":"稍后"}]}]}})
    }
    #[test]
    fn deadline_excludes_the_last_instant_and_late_wakes() {
        let now = Instant::now();
        let end = now + Duration::from_secs(75);
        let tick = Duration::from_millis(1);
        assert_eq!(wait_slice(now, end), Some(Duration::from_millis(350)));
        assert_eq!(wait_slice(end - tick, end), Some(tick));
        assert_eq!(wait_slice(end, end), None);
        assert_eq!(wait_slice(end + tick, end), None);
    }

    #[test]
    fn never_publish_secret_approval_fields_or_private_questions() {
        let mut bash = sample();
        bash["toolName"] = json!("Bash");
        bash["toolInput"] = json!({"command":"echo task-dashboard"});
        assert!(build(&bash).is_some());
        let mut secret = bash.clone();
        secret["isSecret"] = json!(true);
        assert!(build(&secret).is_none());
        for marker in ["isSecret", "sensitive"] {
            let mut secret = bash.clone();
            secret["toolInput"][marker] = json!(true);
            assert!(build(&secret).is_none());
        }
        for data in [
            json!({"token":"abc"}),
            json!([{"isSecret":true}]),
            json!({"command":"sk-abcdefghij"}),
            json!("a".repeat(49)),
        ] {
            bash["toolInput"]["additional"] = data;
            assert!(build(&bash).is_none());
        }
        let mut q = sample();
        q["toolInput"]["questions"][0]["options"][0]["sensitive"] = json!(true);
        assert!(build(&q).is_none());
    }

    #[test]
    fn original_question_keys_only_and_no_implicit_consent() {
        let e = sample();
        let mut ids = vec![];
        let result = respond(&e, |v| {
            ids.push(v["requestId"].clone());
            if ids.len() == 1 {
                Some(json!({"ok":true,"requestId":v["requestId"],"text":"保持现状"}))
            } else {
                Some(json!({"ok":true,"requestId":v["requestId"],"skip":true}))
            }
        })
        .unwrap();
        assert_ne!(ids[0], ids[1]);
        let d = &result["hookSpecificOutput"]["decision"];
        assert_eq!(
            d["updatedInput"]["answers"],
            json!({"如何处理？":"保持现状"})
        );
        assert!(d["updatedPermissions"].is_null());
        assert!(respond(&e, |_| Some(
            json!({"ok":true,"text":"B","requestId":"wrong"})
        ))
        .is_none());
        for key in ["parentSessionId", "origin", "agent_type", "mcp_server"] {
            let mut bad = e.clone();
            bad[key] = json!("child");
            assert!(build(&bad).is_none());
        }
        let mut bad = e.clone();
        bad["session_id"] = json!("sess_other");
        assert!(build(&bad).is_none());
        let mut bad = e;
        bad["toolInput"]["questions"][0]["question"] = json!("密码");
        assert!(build(&bad).is_none());
    }
}
