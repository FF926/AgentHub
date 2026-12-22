//! Pair two synchronous process hooks from the same ZCode product turn.
//! No transcript or prompt leaves the hook. Only a UI-authored supplement
//! can continue a turn. A Stop response is not a model execution receipt.
use super::*;
use std::path::Path;

pub(super) const PREFIX: &str = "desk-zHook-";
const WINDOW: Duration = Duration::from_secs(30 * 60);
const WAITING: &str = "已暂存，等待本轮结束。关闭观察或退出将取消。";
const MISSED: &str = "本轮已变化或超时，补充未发送。";
const UNKNOWN: &str = "无法确认停止回调是否收到补充，请先核对原任务。";

pub(super) struct Turn {
    sid: String,
    cwd: String,
    turn: String,
    ticket: String,
    until: Instant,
    body: Option<String>,
    continued: bool,
}

impl Turn {
    pub(super) fn pending(&self) -> bool {
        self.body.is_some()
    }
}

fn alias<'a>(e: &'a Value, name: &str, alt: &str) -> Option<&'a Value> {
    match (e.get(name), e.get(alt)) {
        (Some(a), Some(b)) if a != b => None,
        (Some(v), _) | (_, Some(v)) => Some(v),
        _ => None,
    }
}

// ZCode exposes the same fields in camelCase and snake_case. Reject
// conflicting aliases before the IPC boundary and re-check on the host.
fn project(e: &Value) -> Option<Value> {
    let kind = alias(e, "hookEventName", "hook_event_name")?.as_str()?;
    let sid = alias(e, "sessionId", "session_id")?.as_str()?;
    let turn = alias(e, "turnId", "turn_id")?.as_str()?;
    let cwd = string(e, "cwd");
    if !valid_zid(sid)
        || !valid(turn)
        || !turn.starts_with("turn_")
        || turn.len() <= 5
        || !crate::extra::same_workspace(cwd, cwd)
        || crate::observe::children::zcode(e, sid)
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
        .any(|k| !e[*k].is_null())
        || e["isSecret"] == true
        || e["sensitive"] == true
    {
        return None;
    }
    let mut event = json!({"hookEventName":kind, "sessionId":sid, "turnId":turn, "cwd":cwd});
    match kind {
        "UserPromptSubmit" => {}
        "Stop" => {
            let active = alias(e, "stopHookActive", "stop_hook_active")?.as_bool()?;
            event["stopHookActive"] = json!(active);
        }
        _ => return None,
    }
    Some(event)
}

fn call(event: Value) -> Value {
    let (tx, rx) = mpsc::sync_channel(1);
    let _ = thread::Builder::new()
        .name("zcode-supplement".into())
        .spawn(move || {
            let _ = tx.send(crate::ipc::call(json!({"provider":"zcode-reply","event":event})).ok());
        });
    rx.recv_timeout(Duration::from_secs(2))
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn valid_text(text: &str) -> bool {
    !text.trim().is_empty()
        && !text.contains('\0')
        && text.len() <= 32768
        && text.encode_utf16().count() <= 24000
}

pub fn reply_hook(raw: Value, emit: impl FnOnce(&Value) -> bool) {
    let Some(event) = project(&raw) else {
        emit(&json!({}));
        return;
    };
    let reply = call(event.clone());
    let text = string(&reply, "text");
    let token = string(&reply, "token");
    if event["hookEventName"] == "Stop"
        && event["stopHookActive"] == false
        && reply["event"] == event
        && token.starts_with(PREFIX)
        && valid_text(text)
    {
        if emit(&json!({"decision":"block","reason":text})) {
            // Acknowledge only successful writes to the real process stream.
            // Never retry after a lost handoff or an ambiguous failure.
            call(json!({"ack":token}));
        }
    } else {
        emit(&json!({}));
    }
}

pub(crate) fn receive(event: Value, connected: impl Fn() -> bool) -> Value {
    mutate(|h| {
        if !permitted(h) || !h.desktop.z_reply || !connected() {
            return json!({});
        }
        if let Some(token) = event["ack"].as_str().filter(|s| s.starts_with(PREFIX)) {
            if let Some(rec) = h
                .desktop
                .receipts
                .values_mut()
                .find(|r| r.request == token && r.status == "unknown")
            {
                rec.status = "handedOff";
                rec.hint = "已交给 ZCode 停止回调，请在原任务核对结果。";
                h.changed();
            }
            return json!({});
        }
        project(&event)
            .and_then(|e| handle(h, &e))
            .unwrap_or_else(|| json!({}))
    })
}

fn mark(h: &mut Hub, id: &str, token: &str, status: &'static str, hint: &'static str) {
    h.desktop.receipts.insert(
        id.into(),
        Receipt {
            request: token.into(),
            status,
            hint,
            sent: None,
            at: now(),
            key: String::new(),
        },
    );
    h.changed();
}

fn retire(h: &mut Hub, id: &str, note: &'static str) {
    if let Some(t) = h.desktop.z_turns.remove(id) {
        if t.pending() {
            mark(h, id, &t.ticket, "rejected", note);
        }
        // Hook-only rows must not stay green forever if the task was
        // interrupted before Stop. A newer DB sample owns its own status.
        if let Some(e) = h
            .items
            .get_mut(id)
            .filter(|e| e.row["turnId"] == t.turn && status(&e.row) == "running")
        {
            e.row["status"] = json!("stale");
            e.row["summary"] = json!("请回原任务核对状态");
            e.row["turnId"] = json!("");
        }
        h.changed();
    }
}

pub(super) fn expire(h: &mut Hub) {
    let expired: Vec<_> = h
        .desktop
        .z_turns
        .iter()
        .filter(|(id, t)| t.until <= Instant::now() || !current(h, id, t))
        .map(|(id, _)| id.clone())
        .collect();
    for id in expired {
        retire(h, &id, MISSED);
    }
}

// Shared with send and Stop. The database may already show the last
// assistant message as complete just before the synchronous hook fires.
fn current(h: &Hub, id: &str, t: &Turn) -> bool {
    let Some(e) = h.items.get(id) else {
        return false;
    };
    let key = format!("zcode:{}", t.sid);
    let row = &e.row;
    permitted(h)
        && h.desktop.z_reply
        && e.sender.is_none()
        && e.key.as_deref() == Some(key.as_str())
        && row["sourceId"] == key
        && row["agent"] == ZC
        && !h.hidden(row)
        && crate::extra::same_workspace(string(row, "cwd"), &t.cwd)
        && matches!(status(row), "running" | "done")
        && (string(row, "sessionId").is_empty() || row["sessionId"] == t.sid)
        && (string(row, "turnId").is_empty() || row["turnId"] == t.turn)
        && h.desktop.live_zcode(&key).is_none()
        && !h
            .desktop
            .jobs
            .iter()
            .any(|j| j.id == id && j.read.is_none() && j.open.is_none())
}

fn handle(h: &mut Hub, event: &Value) -> Option<Value> {
    let sid = string(event, "sessionId");
    let key = format!("zcode:{sid}");
    let turn = string(event, "turnId");
    let cwd = string(event, "cwd");
    let id = h
        .items
        .iter()
        .find(|(_, e)| e.key.as_deref() == Some(&key))
        .map(|(id, _)| id.clone());
    if event["hookEventName"] == "UserPromptSubmit" {
        if let Some(id) = &id {
            if let Some(t) = h.desktop.z_turns.get(id) {
                if t.turn == turn && crate::extra::same_workspace(cwd, &t.cwd) {
                    return None;
                }
                retire(h, id, MISSED);
            }
        }
        if h.hidden_children.contains_key(&key)
            || h.desktop.live_zcode(&key).is_some()
            || h.desktop.z_turns.len() >= 64
            || h.items.values().any(|e| {
                e.row["sourceId"] == key
                    && (e.sender.is_some()
                        || !string(&e.row, "cwd").is_empty()
                            && !crate::extra::same_workspace(cwd, string(&e.row, "cwd")))
            })
            || !monitor(h)
        {
            return None;
        }
        let ticket = format!("{PREFIX}{}", random_id()?);
        let id = id.unwrap_or_else(|| h.token());
        // A past handoff must not label a fresh prompt as already delivered.
        // Keep ambiguous or rejected receipts visible for reconciliation.
        if h.desktop.receipts.get(&id).is_some_and(|r| {
            r.request.starts_with(PREFIX) && r.status == "handedOff"
        }) {
            h.desktop.receipts.remove(&id);
        }
        let project = Path::new(cwd)
            .file_name()
            .and_then(|v| v.to_str())
            .unwrap_or(ZC);
        let e = h.items.entry(id.clone()).or_insert_with(|| Entry {
            row: empty(&id),
            key: Some(key.clone()),
            sender: None,
        });
        merge(
            &mut e.row,
            &json!({"agent":ZC,"project":project,"sourceId":key,
            "cwd":cwd,"sessionId":sid,"turnId":turn,"status":"running","updated":now(),
            "summary":"ZCode 正在处理本轮任务"}),
            String::new(),
            true,
        );
        set_route(&mut e.row, "", String::new());
        h.desktop.z_turns.insert(
            id,
            Turn {
                sid: sid.into(),
                cwd: cwd.into(),
                turn: turn.into(),
                ticket,
                until: Instant::now() + WINDOW,
                body: None,
                continued: false,
            },
        );
        h.prune(true, 84);
        h.changed();
        return None;
    }
    let id = id?;
    let t = h.desktop.z_turns.get(&id)?;
    if t.turn != turn {
        return None;
    }
    if !crate::extra::same_workspace(cwd, &t.cwd)
        || t.until <= Instant::now()
        || !current(h, &id, t)
        || !h.visible(&id)
    {
        retire(h, &id, MISSED);
        return None;
    }
    if !t.pending() || event["stopHookActive"] != false {
        if t.continued && event["stopHookActive"] == false {
            return None;
        }
        retire(h, &id, MISSED);
        if let Some(e) = h.items.get_mut(&id) {
            e.row["status"] = json!("done");
            e.row["summary"] = json!("本轮已到停止检查点");
            e.row["updated"] = json!(now());
        }
        return None;
    }
    let t = h.desktop.z_turns.get_mut(&id)?;
    let text = t.body.take()?;
    let token = t.ticket.clone();
    t.continued = true;
    mark(h, &id, &token, "unknown", UNKNOWN);
    Some(json!({"text":text, "token":token, "event":event}))
}

pub(super) fn decorate(h: &Hub, id: &str, row: &mut Value) {
    let Some(t) = h.desktop.z_turns.get(id) else {
        return;
    };
    if t.continued
        || t.until <= Instant::now()
        || !current(h, id, t)
        || !t.pending() && status(row) != "running"
    {
        return;
    }
    let pending = t.pending();
    row["detail"] = json!("");
    row["relay"] = json!(if pending { "zPending" } else { "zHook" });
    row["sessionId"] = json!(t.sid);
    row["verified"] = json!(true);
    row["readonly"] = json!(pending);
    row["canReply"] = json!(!pending);
    row["canText"] = json!(!pending);
    row["request"] = json!(t.ticket);
    row["replyHint"] = json!(if pending {
        WAITING
    } else {
        "本轮结束时补充，仅在本轮开始后 30 分钟内有效。"
    });
}

pub(super) fn submit(h: &mut Hub, id: &str, j: &Value) -> Result<(), String> {
    let bad = "本轮或连接已变化，消息未发送。";
    let t = h.desktop.z_turns.get(id).ok_or(bad)?;
    if !permitted(h) || !h.desktop.z_reply || j["request"] != t.ticket || t.continued {
        return Err(bad.into());
    }
    if j["op"] == "cancelQueue" && t.pending() {
        let ticket = format!("{PREFIX}{}", random_id().ok_or(bad)?);
        let t = h.desktop.z_turns.get_mut(id).ok_or(bad)?;
        t.body = None;
        t.ticket = ticket.clone();
        mark(h, id, &ticket, "rejected", "已取消本轮补充，未发送。");
        return Ok(());
    }
    if j["op"] != "send"
        || t.pending()
        || !current(h, id, t)
        || !h.visible(id)
        || status(&h.items[id].row) != "running"
        || t.until <= Instant::now()
        || h.desktop.z_turns.values().filter(|v| v.pending()).count() >= 12
    {
        return Err(bad.into());
    }
    let body = string(j, "text");
    if !valid_text(body) {
        return Err("补充内容为空或过长，请缩短后再发送。".into());
    }
    let ticket = format!("{PREFIX}{}", random_id().ok_or(bad)?);
    let t = h.desktop.z_turns.get_mut(id).ok_or(bad)?;
    t.ticket = ticket.clone();
    t.body = Some(body.into());
    mark(h, id, &ticket, "pending", WAITING);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str) -> Value {
        json!({"sessionId":"sess_hook.1","session_id":"sess_hook.1","turnId":"turn_7",
          "cwd":std::env::current_dir().unwrap(),"hookEventName":kind,"hook_event_name":kind,
          "stop_hook_active":false,"stopHookActive":false,"prompt":"private prompt","responseText":"private answer"})
    }

    fn pending() -> (Hub, String) {
        let mut h = super::super::tests::fixture();
        h.desktop.set_zreply(true);
        let start = project(&event("UserPromptSubmit")).unwrap();
        assert!(handle(&mut h, &start).is_none());
        let id = h.desktop.z_turns.keys().next().unwrap().clone();
        let mut row = h.items[&id].row.clone();
        decorate(&h, &id, &mut row);
        assert_eq!(row["relay"], "zHook");
        let cmd = json!({"op":"send","request":row["request"],"text":"测试补充"});
        submit(&mut h, &id, &cmd).unwrap();
        assert!(submit(&mut h, &id, &cmd).is_err());
        decorate(&h, &id, &mut row);
        assert_eq!(row["relay"], "zPending");
        assert!(!row.to_string().contains("测试补充"));
        (h, id)
    }

    #[test]
    fn hooks_minimize_fields_and_reject_conflicting_or_delegated_events() {
        let stop = event("Stop");
        let safe = project(&stop).unwrap();
        assert_eq!(project(&safe), Some(safe.clone()));
        assert!(safe.get("prompt").is_none() && safe.get("responseText").is_none());
        for (k, v) in [
            ("session_id", json!("sess_other")),
            ("hook_event_name", json!("UserPromptSubmit")),
            ("turn_id", json!("turn_other")),
            ("stopHookActive", json!(true)),
            ("isSubagent", json!(true)),
            ("parentSessionId", json!("sess_parent")),
            ("turnId", Value::Null),
            ("cwd", json!("relative")),
        ] {
            let mut bad = stop.clone();
            bad[k] = v;
            assert!(project(&bad).is_none(), "{k}");
        }
        assert!(project(&event("PermissionRequest")).is_none());
        assert!(!valid_text(&"a".repeat(24001)));
    }

    #[test]
    fn one_explicit_supplement_only_on_matching_stop() {
        let (mut h, id) = pending();
        let stop = project(&event("Stop")).unwrap();
        for (k, v) in [
            ("sessionId", json!("sess_other")),
            ("turnId", json!("turn_old")),
        ] {
            let mut wrong = stop.clone();
            wrong[k] = v;
            assert!(handle(&mut h, &wrong).is_none());
        }
        let out = handle(&mut h, &stop).unwrap();
        assert_eq!(out["text"], "测试补充");
        assert_eq!(h.desktop.receipts[&id].status, "unknown");
        assert!(handle(&mut h, &stop).is_none());
        let mut continued = stop;
        continued["stopHookActive"] = json!(true);
        assert!(handle(&mut h, &continued).is_none());
        assert!(!h.desktop.z_turns.contains_key(&id));
    }

    #[test]
    fn no_late_send_on_cancel_disable_expiry_or_changed_target() {
        for cause in [
            "cancel",
            "disable",
            "expiry",
            "turn",
            "workspace",
            "status",
            "disconnect",
            "recursion",
        ] {
            let (mut h, id) = pending();
            let mut stop = project(&event("Stop")).unwrap();
            match cause {
                "cancel" => {
                    let data = json!({"op":"cancelQueue","request":h.desktop.z_turns[&id].ticket});
                    submit(&mut h, &id, &data).unwrap();
                    assert!(submit(&mut h, &id, &data).is_err());
                }
                "disable" => h.desktop.set_zreply(false),
                "disconnect" => h.desktop.disconnect(),
                "expiry" => h.desktop.z_turns.get_mut(&id).unwrap().until = Instant::now(),
                "turn" => {
                    let mut other = project(&event("UserPromptSubmit")).unwrap();
                    other["turnId"] = json!("turn_9");
                    handle(&mut h, &other);
                }
                "workspace" => stop["cwd"] = json!(std::env::current_dir().unwrap().join("other")),
                "status" => h.items.get_mut(&id).unwrap().row["status"] = json!("error"),
                "recursion" => stop["stopHookActive"] = json!(true),
                _ => unreachable!(),
            }
            assert!(handle(&mut h, &stop).is_none(), "{cause}");
            assert!(
                handle(&mut h, &project(&event("Stop")).unwrap()).is_none(),
                "{cause}"
            );
        }
    }
}
