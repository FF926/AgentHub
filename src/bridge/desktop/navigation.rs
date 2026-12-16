//! Opening a verified desktop task has no permission to answer, enqueue,
//! create a session, or change the identity of a pending write.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) struct ResultState {
    token: String,
    request: String,
    status: &'static str,
    hint: &'static str,
}

struct Destination<'a> {
    client: &'a str,
    sid: &'a str,
    key: &'a str,
    cwd: &'a str,
    token: String,
}

fn destination<'a>(h: &'a Hub, id: &str) -> Option<Destination<'a>> {
    if !permitted(h) {
        return None;
    }
    let entry = h.items.get(id)?;
    let row = &entry.row;
    let source = string(row, "sourceId");
    let sid = source.strip_prefix("zcode:")?;
    if row["agent"] != ZC || !valid_zid(sid) || row["sessionId"] != sid {
        return None;
    }
    // The short-lived process hook can be the visible owner while the
    // authenticated desktop still knows the same original session.
    if !(entry.key.as_deref() == Some(source)
        || (row["liveHook"] == true && entry.sender.is_some()))
    {
        return None;
    }
    let peer = h.desktop.online(ZC)?;
    let live = peer.sessions.get(sid)?;
    if live["canOpen"] != true || !workspace(row, live) || !h.visible(id) {
        return None;
    }
    let key = string(live, "targetKey");
    let mut hash = DefaultHasher::new();
    (id, sid, key, &row["cwd"], &live["cwd"]).hash(&mut hash);
    Some(Destination {
        client: &peer.client,
        sid,
        key,
        cwd: string(row, "cwd"),
        // A navigation handle survives a new message in this session, but
        // never a different workspace, card or extension connection.
        token: format!("open:{}:{:016x}", peer.generation, hash.finish()),
    })
}

pub(super) fn decorate(h: &Hub, id: &str, row: &mut Value) {
    if row["agent"] != ZC {
        return;
    }
    let Some(dest) = destination(h, id) else {
        return;
    };
    row["canOpen"] = json!(true);
    row["nativeKey"] = json!(dest.token);
    if let Some(result) = h.desktop.openings.get(id).filter(|r| r.token == dest.token) {
        row["nativeOpen"] = json!(result.status);
        row["nativeHint"] = json!(result.hint);
    }
}

pub(super) fn matches(h: &Hub, j: &Job, expected: &str) -> bool {
    destination(h, &j.id).is_some_and(|d| {
        d.client == j.client
            && d.sid == j.sid
            && d.key == j.key
            && d.cwd == j.cwd
            && d.token == expected
            && j.agent == ZC
    })
}

pub(super) fn enqueue(h: &mut Hub, j: &Value) -> Result<Value, String> {
    let id = string(j, "id");
    if j["op"] != "openOriginal" || j.as_object().is_none_or(|o| o.len() != 3) {
        return Err("打开原会话不能附带消息或决定。".into());
    }
    let target = destination(h, id)
        .filter(|d| j["nativeKey"] == d.token)
        .ok_or("原会话已变化或 ZCode 未提供打开权限，请重新核对。")?;
    if h.desktop.jobs.len() >= 12
        || h.desktop
            .jobs
            .iter()
            .any(|j| j.id == id && j.open.is_some())
    {
        return Err("正在打开原会话，请稍候。".into());
    }
    let job = Job {
        id: id.into(),
        sid: target.sid.into(),
        client: target.client.into(),
        agent: ZC.into(),
        key: target.key.into(),
        cwd: target.cwd.into(),
        request: random_id().ok_or("无法准备会话切换。")?,
        issued: false,
        until: Instant::now() + READ,
        open: Some(target.token.clone()),
        answer: None,
        body: String::new(),
        limit: 0,
        read: None,
    };
    let receipt = ResultState {
        token: target.token,
        request: job.request.clone(),
        status: "pending",
        hint: "正在打开原会话…",
    };
    h.desktop.openings.insert(id.into(), receipt);
    h.desktop.push(job);
    h.changed();
    Ok(json!({"ok":true}))
}

pub(in crate::bridge) fn open_session(j: &Value) -> Result<Value, String> {
    mutate(|h| enqueue(h, j))
}

pub(super) fn finish(h: &mut Hub, job: &Job, reply: &Value, valid: bool) {
    let Some(result) = h
        .desktop
        .openings
        .get_mut(&job.id)
        .filter(|r| r.request == job.request)
    else {
        return;
    };
    (result.status, result.hint) = match (job.issued, valid, string(reply, "status")) {
        (false, _, _) => ("rejected", "连接已变化，未打开原会话。"),
        (_, true, "accepted") => ("accepted", "ZCode 已接收打开原会话的请求。"),
        (_, true, "rejected") => ("rejected", "ZCode 未能打开原会话，请检查工作区和权限。"),
        _ => ("unknown", "无法确认打开结果，请在 ZCode 中查看。"),
    };
    h.changed();
}
