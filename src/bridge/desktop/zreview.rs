//! ZCode PermissionRequest runs as a short-lived child process. Only the child
//! retains the original tool input. The desktop sees a bounded, typed card,
//! never an instruction to execute or to modify a standing permission rule.
use super::*;
use sha2::{Digest, Sha256};
use std::path::Path;

const PAGE_LIMIT: Duration = Duration::from_secs(75);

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
        // The native projection may include empty maps before the first
        // answer. Never replace a populated or unrecognised host response.
        if input
            .as_object()?
            .iter()
            .any(|(k, value)| match k.as_str() {
                "questions" | "metadata" => false,
                "answers" | "annotations" => value.as_object().is_none_or(|m| !m.is_empty()),
                _ => true,
            })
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
        let field = if matches!(tool, "Bash" | "PowerShell") {
            "command"
        } else {
            "file_path"
        };
        let target = format!("{tool} · {}", string(input, field));
        let args = serde_json::to_string_pretty(input).ok()?;
        let detail = format!("{tool}\n{}\n{args}", string(data, "reason"));
        add(
            json!({"kind":"approval","summary":format!("{tool} 请求本次授权"),"questionHeader":tool,"approvalTarget":target,"detail":detail}),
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
        // Returning the whole request discards earlier page answers too.
        // Emit {} for the host, never deny, skip, or authorize implicitly.
        if reply["ok"] != true
            || reply["requestId"] != e["requestId"]
            || reply.get("returnNative").is_some()
        {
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

fn current_project(h: &Hub, key: &str, cwd: &str) -> bool {
    !h.hidden_children.contains_key(key)
        && crate::extra::same_workspace(cwd, cwd)
        && !h.items.values().any(|e| {
            e.row["sourceId"] == key
                && !string(&e.row, "cwd").is_empty()
                && !crate::extra::same_workspace(cwd, string(&e.row, "cwd"))
        })
        && h.desktop
            .live_zcode(key)
            .is_none_or(|live| crate::extra::same_workspace(cwd, string(live, "cwd")))
}
struct Pending {
    conn: Connection,
    token: String,
    deadline: Instant,
    workspace: Option<String>,
}
fn begin(h: &mut Hub, event: &Value, native: bool) -> Option<Pending> {
    let sid = string(event, "sessionId");
    let cwd = string(event, "cwd");
    let request = string(event, "requestId");
    if !permitted(h)
        || (native != h.desktop.z_review)
        || !valid_zid(sid)
        || request != string(&event["interaction"], "id")
        || h.desktop.resolved.iter().any(|s| s == request)
    {
        return None;
    }
    let mut card = interactions::card(&event["interaction"])?;
    let key = format!("zcode:{sid}");
    if !current_project(h, &key, cwd)
        || h.items.values().any(|e| {
            e.row["sourceId"] == key && e.sender.is_some() && e.row["interactionId"] == request
        })
        || h.desktop
            .live_zcode(&key)
            .is_some_and(|live| live["interaction"]["interactionId"] == request)
    {
        return None;
    }
    let workspace = h
        .desktop
        .live_zcode(&key)
        .map(|live| string(live, "targetKey").to_owned());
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
    // Both short-lived hook implementations accept an empty decision.
    // Bind the displayed deadline once, alongside the monotonic timer.
    let deadline = Instant::now() + PAGE_LIMIT;
    card["canReturn"] = json!(true);
    card["deadlineMs"] = json!(crate::bridge::deadline_ms(PAGE_LIMIT));
    merge(&mut row, &card, token.clone(), false);
    row["interactionId"] = json!(request);
    // The process hook may follow an earlier list notification. This is
    // the same wait, now with an authenticated answer channel.
    if card["questionIndex"] == 1
        && !h
            .items
            .values()
            .any(|e| e.row["sourceId"] == key && e.sender.is_some())
    {
        if let Some(order) = h
            .desktop
            .live_zcode(&key)
            .filter(|live| live["needsAttention"] == true && live["interaction"].is_null())
            .and_then(|live| live["queueOrder"].as_u64())
        {
            row["queueOrder"] = json!(order);
        }
    }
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
    Some(Pending {
        conn: Connection { id, rx },
        token,
        deadline,
        workspace,
    })
}
// Bound each connection probe by the original per-page deadline. A late
// wake-up or a busy hub lock must not extend the user's approval window.
fn wait_slice(now: Instant, deadline: Instant) -> Option<Duration> {
    (now < deadline).then(|| (deadline - now).min(Duration::from_millis(350)))
}
pub(crate) fn receive(event: Value, native: bool, connected: impl Fn() -> bool) -> Value {
    let Some(pending) = mutate(|h| begin(h, &event, native)) else {
        return json!({"ok":false});
    };
    let answer = loop {
        if !connected() {
            break Err(mpsc::RecvTimeoutError::Disconnected);
        }
        let Some(wait) = wait_slice(Instant::now(), pending.deadline) else {
            break Err(mpsc::RecvTimeoutError::Timeout);
        };
        match pending.conn.rx.recv_timeout(wait) {
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            v => break v,
        }
    };
    mutate(|h| finish(h, &event, native, pending, answer.ok(), connected))
}
fn finish(
    h: &mut Hub,
    event: &Value,
    native: bool,
    pending: Pending,
    answer: Option<Action>,
    connected: impl Fn() -> bool,
) -> Value {
    let Pending {
        conn,
        token,
        deadline,
        workspace,
    } = pending;
    let current = h.items.remove(&conn.id);
    h.timeline.forget(&conn.id);
    h.desktop.forget(&conn.id);
    h.changed();
    let request_id = string(event, "requestId");
    let key = format!("zcode:{}", string(event, "sessionId"));
    if current.is_none()
        || !permitted(h)
        || h.desktop.z_review != native
        || !current_project(h, &key, string(event, "cwd"))
        || workspace.is_some_and(|expected| {
            h.desktop
                .live_zcode(&key)
                .is_none_or(|live| live["targetKey"] != expected)
        })
        || h.desktop.resolved.iter().any(|s| s == request_id)
    {
        return json!({"ok":false});
    }
    let mut out = json!({"ok":true,"requestId":request_id});
    match answer {
        Some(Action::Send { text, request }) if request == token => out["text"] = json!(text),
        Some(Action::Approve { allow, request }) if request == token => out["allow"] = json!(allow),
        Some(Action::Skip { request }) if request == token => out["skip"] = json!(true),
        Some(Action::ReturnNative { request }) if request == token => {
            out["returnNative"] = json!(true)
        }
        _ => return json!({"ok":false}),
    }
    // The host can resolve while we wait for the hub lock.
    if !connected() || wait_slice(Instant::now(), deadline).is_none() {
        return json!({"ok":false});
    }
    interactions::remember(h, request_id);
    out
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
    fn dual_named_permission_hook_upgrades_the_wait_and_answers_the_exact_question_once() {
        let mut h = super::super::tests::fixture();
        h.desktop.z_review = true;
        let before = super::super::tests::attention(&mut h, Value::Null);
        let question = "哪个更好笑？选完我接着往下编。";
        let choice = "笑话 2《稳定运行》";
        let input = json!({"questions":[{"question":question,"header":"选笑话","multiSelect":false,
            "options":[{"label":"笑话 1《AI 懂我》","description":"AI 看家庭财政的眼神"},
                       {"label":choice,"description":"三年不敢重启的服务器"}]}],
            "metadata":{"source":"chat"},"answers":{},"annotations":{}});
        let data = json!({"hookEventName":"PermissionRequest","hook_event_name":"PermissionRequest",
            "cwd":std::env::current_dir().unwrap(),"requestId":"perm_10",
            "sessionId":"sess_z01","session_id":"sess_z01","toolCallId":"call_10","tool_use_id":"call_10",
            "toolName":"AskUserQuestion","tool_name":"AskUserQuestion","toolInput":input,"tool_input":input});
        let result = respond(&data, |event| {
            let pending = begin(&mut h, event, true)?;
            let snapshot = h.snapshot();
            let row = &snapshot["sessions"][0];
            assert_eq!(row["sourceId"], before["sourceId"]);
            assert_eq!(row["queueOrder"], before["queueOrder"]);
            assert_eq!(row["liveHook"], true);
            assert_eq!(row["canOpen"], true);
            assert_eq!(row["canText"], true);
            assert_eq!(row["readonly"], false);
            assert_eq!(row["summary"], question);
            assert_eq!(row["options"][1], choice);
            assert_eq!(row["optionDescriptions"][1], "三年不敢重启的服务器");
            assert_eq!(
                snapshot["sessions"]
                    .as_array()?
                    .iter()
                    .filter(|r| r["sourceId"] == before["sourceId"])
                    .count(),
                1
            );
            let answer = json!({"op":"send","id":row["id"],"request":row["request"],"text":choice});
            h.submit(&answer).unwrap();
            assert!(h.submit(&answer).is_err());
            let action = pending.conn.rx.try_recv().unwrap();
            Some(finish(&mut h, event, true, pending, Some(action), || true))
        })
        .unwrap();
        let mut answered = input;
        answered["answers"][question] = json!(choice);
        assert_eq!(
            result,
            json!({"hookSpecificOutput":{"hookEventName":"PermissionRequest",
            "decision":{"behavior":"allow","updatedInput":answered}}})
        );
        assert!(h.desktop.jobs.is_empty());
        assert!(begin(&mut h, &build(&data).unwrap()[0], true).is_none());
        let mut different = data.clone();
        different["tool_input"]["questions"][0]["question"] = json!("换了问题");
        assert!(build(&different).is_none());
        for map in ["answers", "annotations"] {
            let mut existing = data.clone();
            for alias in ["toolInput", "tool_input"] {
                existing[alias][map][question] = json!("已有回复");
            }
            assert!(build(&existing).is_none());
        }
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
    fn hook_handoff_discards_earlier_pages_and_cannot_be_a_decision() {
        let data = sample();
        let mut pages = 0;
        let result = respond(&data, |e| {
            pages += 1;
            let mut reply = json!({"ok":true,"requestId":e["requestId"],"text":"保持现状"});
            if pages == 2 {
                reply["returnNative"] = json!(true);
            }
            Some(reply)
        });
        assert_eq!(pages, 2);
        assert!(result.is_none());
        let denied = respond(&data, |e| {
            Some(json!({"ok":true,"requestId":e["requestId"],"skip":true}))
        })
        .unwrap();
        assert_eq!(denied["hookSpecificOutput"]["decision"]["behavior"], "deny");
        let mut read = data;
        read["toolName"] = json!("Read");
        read["toolInput"] = json!({"file_path":"文档/说明.md"});
        assert!(respond(&read, |e| Some(
            json!({"ok":true,"requestId":e["requestId"],"returnNative":true,"allow":true})
        ))
        .is_none());
    }

    #[test]
    fn hook_has_one_fixed_deadline_and_returns_once() {
        for native in [true, false] {
            let mut h = super::super::tests::fixture();
            h.desktop.z_review = native;
            let event = &build(&sample()).unwrap()[0];
            assert!(begin(&mut h, event, !native).is_none());
            let earliest = crate::bridge::deadline_ms(PAGE_LIMIT);
            let pending = begin(&mut h, event, native).unwrap();
            assert!(begin(&mut h, event, native).is_none());
            let row = &h.snapshot()["sessions"][0];
            assert_eq!(row["id"], pending.conn.id);
            assert_eq!(row["canReturn"], true);
            assert_eq!(row["canSkip"], true);
            assert!(string(row, "skipHint").contains("全部跳过将拒绝"));
            let until = row["deadlineMs"].as_u64().unwrap();
            assert!((earliest..=crate::bridge::deadline_ms(PAGE_LIMIT)).contains(&until));
            assert_eq!(h.snapshot()["sessions"][0]["deadlineMs"], until);
            let action = json!({"id":row["id"],"request":row["request"],"op":"returnNative"});
            h.submit(&action).unwrap();
            assert!(h.submit(&action).is_err());
            assert!(begin(&mut h, event, native).is_none());
            let answer = pending.conn.rx.try_recv().unwrap();
            let reply = finish(&mut h, event, native, pending, Some(answer), || true);
            assert_eq!(
                reply,
                json!({"ok":true,"requestId":event["requestId"],"returnNative":true})
            );
            assert!(begin(&mut h, event, native).is_none());
        }
    }

    #[test]
    fn hook_rechecks_revocation_project_connection_and_deadline_before_deciding() {
        let mut data = sample();
        data["sessionId"] = json!("sess_z01");
        data["toolName"] = json!("Read");
        data["toolInput"] = json!({"file_path":"文档/说明.md","offset":6,"limit":120});
        let event = &build(&data).unwrap()[0];
        for reason in [
            "revoked", "changed", "rebound", "closed", "expired", "valid",
        ] {
            let mut h = super::super::tests::fixture();
            let mut pending = begin(&mut h, event, false).unwrap();
            let row = &h.items[&pending.conn.id].row;
            assert_eq!(row["approvalTarget"], "Read · 文档/说明.md");
            assert_eq!(row["canSkip"], false);
            let command =
                json!({"id":row["id"],"request":row["request"],"op":"approve","allow":true});
            h.submit(&command).unwrap();
            let answer = pending.conn.rx.try_recv().unwrap();
            match reason {
                "revoked" => h.desktop.z_review = true,
                "changed" => {
                    h.desktop
                        .peers
                        .get_mut(ZC)
                        .unwrap()
                        .sessions
                        .get_mut("sess_z01")
                        .unwrap()["cwd"] = json!(std::env::current_dir().unwrap().parent().unwrap())
                }
                "rebound" => {
                    h.desktop
                        .peers
                        .get_mut(ZC)
                        .unwrap()
                        .sessions
                        .get_mut("sess_z01")
                        .unwrap()["targetKey"] = json!("f".repeat(32))
                }
                "expired" => pending.deadline = Instant::now(),
                _ => (),
            }
            let reply = finish(&mut h, event, false, pending, Some(answer), || {
                reason != "closed"
            });
            assert_eq!(reply["ok"], reason == "valid", "{reason}");
            assert_eq!(reply.get("allow").is_some(), reason == "valid", "{reason}");
        }
    }

    #[test]
    fn only_target_can_shorten_not_the_approval_input() {
        let mut data = sample();
        data["toolName"] = json!("Bash");
        let command = format!("echo {} 最后一项", "核对 ".repeat(1280));
        data["toolInput"] =
            json!({"command":command,"file_path":"无关项","nested":{"value":"中文文件名"}});
        let event = &build(&data).unwrap()[0];
        let card = interactions::card(&event["interaction"]).unwrap();
        let target = string(&card, "approvalTarget");
        assert!(target.starts_with("Bash · echo") && target.ends_with('…'));
        assert!(string(&card, "detail").contains(&command));
        assert!(string(&card, "detail").contains("中文文件名"));
        data["toolInput"]["extra"] = json!("长".repeat(500));
        assert!(build(&data).is_none());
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
            json!({"accessToken":"abc"}),
            json!(r#"{"secret":"abc"}"#),
            json!(r#"{"cookie":"abc"}"#),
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
