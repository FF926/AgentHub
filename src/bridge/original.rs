//! Read-only checks are separate from one-shot sends to a verified destination.
//! Results bind to the observer generation, card, directory, thread and nonce.
//! No CLI process starts while the application state is locked.
use super::*;
use crate::codex::{self, Submission, VerifiedThread};

#[derive(Clone)]
struct Ticket {
    id: String,
    key: String,
    cwd: String,
    session: String,
    nonce: String,
    epoch: u64,
    sending: bool,
    turn: Option<String>,
}

fn nonempty<'a>(r: &'a Value, name: &str) -> Option<&'a str> {
    r[name].as_str().filter(|s| !s.is_empty())
}

pub(super) fn target(row: &Value) -> Option<&str> {
    if row["agent"] != "Codex"
        || row["inputSignal"] == true
        || !matches!(status(row), "running" | "done" | "stale")
    {
        return None;
    }
    let uuid = nonempty(row, "sourceId")?.strip_prefix("codex:")?;
    if !is_uuid(uuid)
        || (row["sessionId"] != uuid
            && (row["identityProbe"] != true || nonempty(row, "sessionId").is_some()))
        || !std::path::Path::new(nonempty(row, "cwd")?).is_absolute()
    {
        return None;
    }
    Some(uuid)
}

pub(super) fn busy(row: &Value) -> bool {
    matches!(row["relay"].as_str(), Some("verifying" | "sending"))
}

// Keep the selected id and its timeline while a private stdio client runs one
// turn. The observer keeps sampling the same log under a temporary id, with
// no access to the private client's action channel or approval tokens.
pub(crate) fn borrow_codex(
    id: &str,
    cwd: &str,
    session: &str,
) -> Result<(Connection, String), String> {
    mutate(|h| borrow(h, id, cwd, session))
}

fn borrow(h: &mut Hub, id: &str, cwd: &str, session: &str) -> Result<(Connection, String), String> {
    let source = format!("codex:{session}");
    let e = h.items.get(id).ok_or("找不到原会话。")?;
    if h.watch.is_none()
        || h.stopping
        || h.testing
        || !h.visible(id)
        || h.queued.contains_key(id)
        || e.key.as_deref() != Some(&source)
        || e.row["cwd"] != cwd
        || e.row["sessionId"] != session
        || target(&e.row) != Some(session)
        || route(&e.row) != "resume"
        || busy(&e.row)
        || h.items
            .values()
            .any(|other| other.sender.is_some() && other.row["sourceId"] == source)
    {
        return Err("原会话状态已改变，消息未发送。请刷新后重试。".into());
    }
    let shadow = h.token();
    let mut observed = h.items.remove(id).unwrap();
    observed.row["id"] = json!(shadow);
    observed.row["borrowedTurn"] = observed.row["turnId"].clone();
    let mut row = empty(id);
    for field in [
        "agent",
        "cwd",
        "project",
        "sourceId",
        "sessionId",
        "turnId",
        "title",
        "lastUser",
    ] {
        if let Some(v) = observed.row.get(field) {
            row[field] = v.clone();
        }
    }
    h.items.insert(shadow.clone(), observed);
    let (tx, rx) = mpsc::channel();
    h.items.insert(
        id.into(),
        Entry {
            row,
            sender: Some(tx),
            key: None,
        },
    );
    h.timeline.invalidate(id);
    h.changed();
    Ok((Connection { id: id.into(), rx }, shadow))
}

// Called only after dropping the private process and the local writer lease.
// Never re-enable a private sender or transplant a grant into a newer turn.
pub(crate) fn release_codex(id: &str, shadow: &str, patch: Value) {
    let source = mutate(|h| restore(h, id, shadow, patch));
    if let Some(source) = source {
        crate::observe::refresh_thread(&source);
    }
}

fn restore(h: &mut Hub, id: &str, shadow: &str, patch: Value) -> Option<String> {
    let live = h
        .items
        .get_mut(id)
        .filter(|e| e.sender.is_some() && e.key.is_none())?;
    let source = nonempty(&live.row, "sourceId")?.to_owned();
    let cwd = live.row["cwd"].clone();
    let tokens = live.row["tokens"].as_u64().unwrap_or_default();
    let turn = live.row["turnId"].clone();
    merge(&mut live.row, &patch, String::new(), false);
    // Stopping observation or dismissing a child must not resurrect its card.
    if h.hidden_children.contains_key(&source)
        || !h.items.get(shadow).is_some_and(|entry| {
            entry.key.as_ref() == Some(&source)
                && entry.row["sourceId"] == source
                && entry.row["cwd"] == cwd
                && entry.sender.is_none()
        })
    {
        h.close_connection(id);
        return None;
    }
    let mut observed = h.items.remove(shadow).unwrap();
    let row = &mut observed.row;
    row["id"] = json!(id);
    let prior = row.as_object_mut().unwrap().remove("borrowedTurn");
    for key in ["verified", "verifiedTurn", "submissionId"] {
        row.as_object_mut().unwrap().remove(key);
    }
    let current = nonempty(row, "turnId");
    if status(&patch) == "done" {
        if target(row).is_some()
            && current.is_none_or(|turn| patch["previousTurn"] == turn || patch["turnId"] == turn)
        {
            // A typed final-answer timestamp in the log is more precise
            // than the whole-turn duration in the private RPC receipt.
            let measured = (row["turnId"] == patch["turnId"] && status(row) == "done")
                .then(|| row["turnDurationSec"].as_u64()).flatten();
            merge(row, &patch, String::new(), false);
            if let Some(seconds) = measured {
                row["turnDurationSec"] = json!(seconds);
            }
            if tokens > row["tokens"].as_u64().unwrap_or_default() {
                row["tokens"] = json!(tokens);
            }
        }
        set_route(row, route(row), h.token());
    } else if current.is_some_and(|id| turn != id && prior.as_ref().is_none_or(|p| p != id)) {
        set_route(row, route(row), h.token());
    } else {
        // On a timeout the turn may already have been accepted. The old
        // sender, grants and request must not survive an uncertain receipt.
        let message = patch["summary"]
            .as_str()
            .unwrap_or("连接已结束，请核对原会话。");
        let mode = if target(row).is_some() { "verify" } else { "" };
        set_route(row, mode, h.token());
        row["verifyError"] = json!(message);
        row["replyHint"] = json!(message);
        if !mode.is_empty() {
            row["summary"] = json!(message);
        }
    }
    h.items.insert(id.into(), observed);
    h.timeline.invalidate(id);
    h.changed();
    Some(source)
}

// Delivery is not proof that a new turn started. Keep the real status,
// permissions and completion notifications independent of this display hint.
pub(super) fn decorate_activity(row: &mut Value) {
    let label = row.as_object_mut().and_then(|obj| obj.remove("liveActivity"));
    if row["agent"] != "Codex" || waiting(row) || row["maintenance"] == true
        || row["inputSignal"] == true || row["nativePending"] == true
    {
        return;
    }
    let delivery = match row["relay"].as_str() {
        Some("verifying") => Some("正在核对原会话"),
        Some("sending") => Some("正在发送消息"),
        Some("delivered") if status(row) == "done" && row["replyHint"] == "已交给原会话队列" =>
            Some("已排队，等待原会话开始"),
        _ if row["delivery"] == "pending" => Some("正在发送消息"),
        _ if label.as_ref().is_some_and(|v| v == "正在核对原会话") && row["readonly"] == true =>
            Some("正在核对原会话"),
        _ => None,
    };
    if let Some(text) = delivery {
        row["liveActivity"] = json!(text);
        row.as_object_mut().unwrap().remove("turnDurationSec");
    } else if status(row) == "running" && row["history"].is_array() {
        row["liveActivity"] = label.filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
            .unwrap_or_else(|| json!(crate::codex::activity::phase(row["petActivity"].as_str().unwrap_or_default())));
    }
}

fn reserve(h: &mut Hub, j: &Value, sending: bool) -> Result<Ticket, String> {
    if h.testing || h.stopping || h.watch.is_none() {
        return Err("请打开本机观察，退出演示后重试。".into());
    }
    let id = nonempty(j, "id").ok_or("缺少会话")?;
    let request = nonempty(j, "request").ok_or("请重新打开会话。")?;
    let e = h.items.get(id).ok_or("找不到原会话。")?;
    let key = e.key.clone().ok_or("仅支持来自本机的 Codex 会话。")?;
    let r = &e.row;
    let session = target(r)
        .ok_or("缺少可核对的本机 Codex 线程或目录。")?
        .to_owned();
    if r["sourceId"] != key
        || r["request"] != request
        || h.queued.contains_key(id)
        || h.items
            .values()
            .any(|other| other.sender.is_some() && other.row["sourceId"] == key)
    {
        return Err("会话已变化或已连接，请重新打开。".into());
    }
    if h.items.values().filter(|entry| busy(&entry.row)).count() >= 4 {
        return Err("已有 4 个会话正在连接，请稍后重试。".into());
    }
    let turn = if sending {
        if !matches!(r["relay"].as_str(), Some("enqueue" | "delivered"))
            || r["verified"] != true
            || r["readonly"] != false
            || r["canReply"] != true
        {
            return Err("请先确认原会话。".into());
        }
        Some(
            nonempty(r, "verifiedTurn")
                .ok_or("请重新核对当前回合。")?
                .to_owned(),
        )
    } else {
        if !matches!(
            r["relay"].as_str(),
            Some("queue" | "resume" | "verify" | "enqueue")
        ) {
            return Err("当前会话正在处理，请勿重复连接。".into());
        }
        None
    };
    let cwd = nonempty(r, "cwd").ok_or("缺少本地工作目录。")?.to_owned();
    let nonce = h.token();
    let row = &mut h.items.get_mut(id).unwrap().row;
    row["verifyError"] = json!("");
    set_route(
        row,
        if sending { "sending" } else { "verifying" },
        nonce.clone(),
    );
    h.changed();
    Ok(Ticket {
        id: id.into(),
        key,
        cwd,
        session,
        nonce,
        epoch: h.epoch,
        sending,
        turn,
    })
}

impl Ticket {
    fn valid(&self, h: &Hub) -> bool {
        !h.stopping
            && !h.testing
            && self.epoch == h.epoch
            && h.items.get(&self.id).is_some_and(|e| {
                e.key.as_deref() == Some(&self.key)
                    && e.row["request"] == self.nonce
                    && e.row["sourceId"] == self.key
                    && e.row["cwd"] == self.cwd
                    && e.row["relay"] == if self.sending { "sending" } else { "verifying" }
            })
    }
}

// The thread and directory are immutable. A normal chat message follows
// a newly verified turn of that same thread, never a pending interaction.
// This runs once, immediately before the sole outbound write.
fn bind_write(h: &mut Hub, t: &Ticket, actual: &str, state: &str) -> bool {
    if !t.sending
        || !t.valid(h)
        || h.watch.is_none()
        || !h.visible(&t.id)
        || h.items
            .values()
            .any(|e| e.sender.is_some() && e.row["sourceId"] == t.key)
    {
        return false;
    }
    let Some(prior) = t.turn.as_deref() else {
        return false;
    };
    let r = &mut h.items.get_mut(&t.id).unwrap().row;
    if target(r) != Some(t.session.as_str())
        || r["sessionId"] != t.session
        || r["verified"] != true
        || r["nativePending"] == true
        || !matches!(state, "running" | "done")
        || (prior != actual && !(is_uuid(prior) && is_uuid(actual)))
        || nonempty(r, "turnId").is_some_and(|id| id != prior && id != actual)
    {
        return false;
    }
    if actual != prior || status(r) != state {
        r.as_object_mut().unwrap().remove("turnDurationSec");
        r.as_object_mut().unwrap().remove("liveActivity");
        r["turnId"] = json!(actual);
        r["verifiedTurn"] = json!(actual);
        r["status"] = json!(state);
        h.timeline.invalidate(&t.id);
        h.changed();
    }
    true
}

enum Receipt {
    Checked(VerifiedThread),
    Submitted(Submission),
}

fn finish(h: &mut Hub, t: &Ticket, result: Result<Receipt, String>) {
    if t.sending && result.is_err() {
        h.timeline.rollback(&t.id, &t.nonce);
    }
    if !t.valid(h) {
        // The transcript can already have advanced by the time the client
        // replies. Never apply the receipt to the new turn or retry a write.
        if t.sending && h.epoch == t.epoch && !h.stopping && !h.testing {
            if !matches!(result, Ok(Receipt::Submitted(_))) {
                h.notice = "会话状态已改变，请先核实原客户端的消息队列。".into();
                h.changed();
            }
        }
        return;
    }
    let nonce = h.token();
    let r = &mut h.items.get_mut(&t.id).unwrap().row;
    let result = result.and_then(|receipt| {
        if let Receipt::Checked(ref v) = receipt {
            if v.session_id != t.session
                || v.cwd != t.cwd
                || v.turn_id.is_empty()
                || !matches!(v.status, "running" | "done")
                || target(r) != Some(t.session.as_str())
                || nonempty(r, "turnId").is_some_and(|id| {
                    id != v.turn_id
                        && !(is_uuid(id)
                            && is_uuid(&v.turn_id)
                            && (v.live_turn || (v.native_queue && v.writer_open)))
                })
            {
                return Err("原会话已切换回合，请刷新后重新连接。".into());
            }
        }
        Ok(receipt)
    });
    match result {
        Ok(Receipt::Checked(v)) => {
            if r["turnId"] != v.turn_id || status(r) != v.status {
                r.as_object_mut().unwrap().remove("turnDurationSec");
                r.as_object_mut().unwrap().remove("liveActivity");
            }
            r["sessionId"] = json!(v.session_id);
            r["status"] = json!(v.status);
            r["verified"] = json!(true);
            r["turnId"] = json!(v.turn_id);
            r["verifiedTurn"] = json!(v.turn_id);
            r["verifyError"] = json!("");
            let mode = if v.live_turn || (v.native_queue && v.writer_open) {
                "enqueue"
            } else {
                route(r)
            };
            set_route(r, mode, nonce);
        }
        Ok(Receipt::Submitted(submission)) => {
            let (id, queued) = match submission {
                Submission::Steered(id) => (id, false),
                Submission::Queued(id) => (id, true),
            };
            // The observer can see the subsequent turn before the acknowledgement.
            let advanced = nonempty(r, "verifiedTurn").zip(nonempty(r, "turnId"))
                .is_some_and(|(old, new)| old != new);
            if let Some(latest) = nonempty(r, "turnId")
                .filter(|id| is_uuid(id))
                .map(str::to_owned)
            {
                r["verifiedTurn"] = json!(latest);
            }
            set_route(r, "delivered", nonce);
            r["submissionId"] = json!(short(&id, 128));
            r["replyHint"] = json!(if queued && !advanced {
                "已交给原会话队列"
            } else {
                ""
            });
        }
        Err(err) => {
            r["verified"] = json!(false);
            r["verifiedTurn"] = json!("");
            set_route(r, "verify", nonce);
            let message = short(&err, 300);
            r["verifyError"] = json!(message);
            r["replyHint"] = json!(message);
        }
    }
    h.timeline.invalidate(&t.id);
    h.changed();
}

pub(super) fn begin(j: &Value, sending: bool) -> Result<(), String> {
    let text = if sending {
        Some(
            nonempty(j, "text")
                .filter(|s| !s.trim().is_empty() && s.len() <= 32768 && !s.contains('\0'))
                .ok_or("请输入有效消息。")?
                .to_owned(),
        )
    } else {
        None
    };
    let ticket = mutate(|h| -> Result<Ticket, String> {
        let t = reserve(h, j, sending)?;
        if let Some(body) = text.as_deref() {
            h.timeline.echo(&t.id, &h.items[&t.id].row, &t.nonce, body);
        }
        Ok(t)
    })?;
    crate::observe::refresh_thread(&ticket.key);
    let t = ticket.clone();
    let worker = thread::Builder::new()
        .name("agenthub-codex-thread".into())
        .spawn(move || {
            if !t.valid(&guard()) {
                mutate(|h| {
                    h.timeline.rollback(&t.id, &t.nonce);
                    h.changed();
                });
                return;
            }
            let result = if let Some(body) = text {
                codex::send_observed(&t.cwd, &t.session, &body, |actual, state| {
                    mutate(|h| bind_write(h, &t, actual, state))
                })
                .map(Receipt::Submitted)
            } else {
                codex::verify_observed(&t.cwd, &t.session).map(Receipt::Checked)
            };
            mutate(|h| finish(h, &t, result));
            crate::observe::refresh_thread(&t.key);
        });
    if worker.is_err() {
        let err = "无法启动 Codex 连接，请稍后重试。".to_owned();
        mutate(|h| finish(h, &ticket, Err(err.clone())));
        return Err(err);
    }
    Ok(())
}

pub(super) fn is_native_send(j: &Value) -> bool {
    nonempty(j, "id").is_some_and(|id| {
        guard().items.get(id).is_some_and(|e| {
            e.key.is_some() && matches!(e.row["relay"].as_str(), Some("enqueue" | "delivered"))
        })
    })
}

// Reconcile a new log sample with an in-flight operation. Arbitrary text and
// quota updates must not replace the action nonce or lose an unsent draft.
pub(super) fn reconcile(row: &mut Value, before: &Value) -> bool {
    let unchanged = before["sourceId"] == row["sourceId"]
        && before["cwd"] == row["cwd"]
        && before["agent"] == row["agent"]
        && target(row).is_some();
    let old_turn = nonempty(before, "verifiedTurn").or_else(|| nonempty(before, "turnId"));
    let advanced = old_turn
        .zip(nonempty(row, "turnId"))
        .is_some_and(|(a, b)| a != b);
    let phase = before["relay"].as_str().unwrap_or("");
    if unchanged
        && (!advanced || (busy(before) && target(row) == target(before)))
        && (busy(before)
            || (phase == "enqueue" && status(before) == "running" && status(row) == "done")
            || (before["status"] == row["status"]
                && (matches!(phase, "verify" | "delivered" | "enqueue")
                    || (before["verified"] == true
                        && matches!(phase, "queue" | "resume" | "queued")))))
    {
        if before["verified"] == true {
            row["sessionId"] = before["sessionId"].clone();
        }
        if phase == "queued" {
            return false;
        }
        for k in [
            "request",
            "relay",
            "canReply",
            "canText",
            "readonly",
            "replyHint",
        ] {
            row[k] = before[k].clone()
        }
        return true;
    }
    if unchanged
        && !advanced
        && before["verified"] == true
        && phase == "queued"
        && status(row) == "done"
    {
        row["sessionId"] = before["sessionId"].clone();
    } else {
        for field in ["verifiedTurn", "verifyError", "submissionId", "verified"] {
            if let Some(obj) = row.as_object_mut() {
                obj.remove(field);
            }
        }
    }
    false
}

#[cfg(test)]
mod tests;
