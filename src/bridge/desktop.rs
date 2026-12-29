//! A companion initiated by the original desktop app connects as an authenticated
//! IPC client. Only a confirmed, in-process UI request can enqueue a write.
//! A job leaves the queue at most once. Never replay on timeout or client exit.
use super::*;
use crate::history::{message, Page};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
mod diagnostics;
mod interactions;
mod navigation;
pub(super) use navigation::open_session;
mod setup;
pub(super) mod zconfig;
pub(super) mod zinline;
pub(crate) mod zreply;
pub(crate) mod zreview;
pub(super) use setup::setup;

const AG: &str = "Antigravity";
const ZC: &str = "ZCode";
const POLL: Duration = Duration::from_secs(12);
const LEASE: Duration = Duration::from_secs(44);
const READ: Duration = Duration::from_secs(10);
const SEND: Duration = Duration::from_secs(40);

struct Peer {
    client: String,
    generation: String,
    seen: Instant,
    sessions: HashMap<String, Value>,
    signal: Option<Sender<()>>,
}
struct Job {
    id: String,
    sid: String,
    request: String,
    client: String,
    agent: String,
    key: String,
    cwd: String,
    body: String,
    answer: Option<Value>,
    open: Option<String>,
    limit: usize,
    issued: bool,
    until: Instant,
    read: Option<Sender<Option<Page>>>,
}
struct Receipt {
    request: String,
    status: &'static str,
    hint: &'static str,
    sent: Option<Value>,
    at: u64,
    key: String,
}
#[derive(Default)]
pub(super) struct State {
    peers: HashMap<String, Peer>,
    reports: HashMap<String, diagnostics::Report>,
    jobs: VecDeque<Job>,
    receipts: HashMap<String, Receipt>,
    openings: HashMap<String, navigation::ResultState>,
    suppressed: HashMap<String, u64>,
    pub(super) installed: bool,
    pub(super) codex_hook: bool,
    pub(super) agy_review: bool,
    pub(super) z_review: bool,
    pub(super) z_inline: bool,
    z_reply: bool,
    z_turns: HashMap<String, zreply::Turn>,
    resolved: VecDeque<String>,
    exported: String,
    timer: bool,
}
impl State {
    pub(super) fn set_zreply(&mut self, enabled: bool) {
        self.z_reply = enabled;
        if !enabled {
            self.z_turns.clear();
            self.receipts
                .retain(|_, r| !r.request.starts_with(zreply::PREFIX));
        }
    }
    pub(super) fn pending(&self, id: &str) -> bool {
        self.z_turns.get(id).is_some_and(zreply::Turn::pending)
            || self
                .jobs
                .iter()
                .any(|j| j.id == id && j.read.is_none() && j.open.is_none())
    }
    pub(super) fn sending(&self) -> bool {
        self.jobs
            .iter()
            .any(|j| j.read.is_none() && j.open.is_none())
    }
    pub(super) fn forget(&mut self, id: &str) {
        self.z_turns.remove(id);
        self.receipts.remove(id);
        self.openings.remove(id);
    }
    pub(super) fn suppressed(&self, key: &str, src: &Value) -> bool {
        self.suppressed
            .get(key)
            .is_some_and(|seen| *seen >= src["updated"].as_u64().unwrap_or(0))
    }
    pub(super) fn dismiss(&mut self, id: &str, row: &Value) {
        let key = string(row, "sourceId");
        if matches!(key.split_once(':'), Some(("zcode" | "antigravity" | "opencode", sid)) if valid(sid) || (key.starts_with("zcode:") && valid_zid(sid)))
        {
            if self.suppressed.len() >= 256 {
                self.suppressed.clear();
            }
            let remote = self.live_zcode(key).and_then(|v| v["updated"].as_u64());
            let latest = row["updated"]
                .as_u64()
                .unwrap_or(0)
                .max(remote.unwrap_or(0));
            self.suppressed
                .entry(key.to_owned())
                .and_modify(|last| *last = (*last).max(latest))
                .or_insert(latest);
        }
        self.forget(id);
    }
    fn live_zcode(&self, key: &str) -> Option<&Value> {
        let sid = key.strip_prefix("zcode:")?;
        self.online(ZC)?.sessions.get(sid)
    }
    // The periodic DB sample can lack a completion marker, even when an
    // authenticated, writable ZCode task is still available. Its cached status
    // must not disconnect the reply box or replace a live conversation title.
    // Keep the DB accounting fields, and never use the host to mask a conflict.
    pub(super) fn prefer_live(&self, key: &str, mut delta: Value) -> Value {
        let Some(live) = self.live_zcode(key) else {
            return delta;
        };
        if delta.get("agent").is_some_and(|agent| agent != ZC)
            || delta.get("sourceId").is_some_and(|id| id != key)
            || (!string(&delta, "cwd").is_empty() && !workspace(&delta, live))
            || delta["hiddenChild"] == true
        {
            return delta;
        }
        let newer = delta["updated"].as_u64() > live["updated"].as_u64();
        for field in [
            "status",
            "summary",
            "sessionId",
            "title",
            "project",
            "lastUser",
            "lastAssistant",
            "updated",
        ] {
            if newer
                && matches!(field, "updated" | "lastUser" | "lastAssistant")
                && (field == "updated" || !string(&delta, field).is_empty())
            {
                continue;
            }
            if let Some(value) = live.get(field) {
                delta[field] = value.clone();
            }
        }
        // A sparse DB sample cannot clear an already recorded folder (and
        // thereby bypass target()'s workspace mismatch check).
        if string(&delta, "cwd").is_empty() {
            if let Some(fields) = delta.as_object_mut() {
                fields.remove("cwd");
            }
        }
        delta
    }
    pub(super) fn disconnect(&mut self) {
        self.z_turns.clear();
        self.peers.clear();
        self.reports.clear();
        self.jobs.clear();
        self.receipts.clear();
        self.openings.clear();
        self.suppressed.clear();
    }
    fn online(&self, agent: &str) -> Option<&Peer> {
        self.peers.get(agent).filter(|p| p.seen.elapsed() < LEASE)
    }
    fn push(&mut self, j: Job) {
        if let Some(tx) = self.peers.get_mut(&j.agent).and_then(|p| p.signal.take()) {
            let _ = tx.send(());
        }
        self.jobs.push_back(j);
    }
}
fn random_id() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(format!("{:032x}", u128::from_be_bytes(bytes)))
}
fn string<'a>(r: &'a Value, key: &str) -> &'a str {
    r[key].as_str().unwrap_or("")
}
fn valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
fn workspace(row: &Value, live: &Value) -> bool {
    crate::extra::same_workspace(string(row, "cwd"), string(live, "cwd"))
}
fn valid_zid(sid: &str) -> bool {
    sid.len() <= 128
        && sid
            .strip_prefix("sess_")
            .or_else(|| sid.strip_prefix("session_"))
            .is_some_and(|tail| {
                !tail.is_empty()
                    && !tail.contains("..")
                    && tail
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            })
}
fn field(s: &str, n: usize) -> String {
    message("user", s, 0).map_or_else(String::new, |v| short(string(&v, "text"), n))
}
fn permitted(h: &Hub) -> bool {
    !h.testing && !h.stopping && h.watch.is_some()
}
fn target<'a>(h: &'a Hub, id: &str) -> Option<(&'a Peer, &'a str, &'a str, &'a str)> {
    if !permitted(h) {
        return None;
    }
    let e = h.items.get(id)?;
    let r = &e.row;
    let key = e.key.as_deref()?;
    if key != string(r, "sourceId")
        || e.sender.is_some()
        || !(matches!(status(r), "running" | "done" | "error")
            || (status(r) == "stale" && r["agent"] == AG && r["agyOrigin"] == "app"))
    {
        return None;
    }
    let agent = string(r, "agent");
    let p = h.desktop.online(agent)?;
    let (sid, identity) = match agent {
        AG if r["agyOrigin"] == "app" => (key.strip_prefix("antigravity:")?, "app"),
        ZC => {
            let sid = key.strip_prefix("zcode:")?;
            let info = p.sessions.get(sid)?;
            if !string(r, "cwd").is_empty() && !workspace(r, info) {
                return None;
            }
            (sid, string(info, "targetKey"))
        }
        _ => return None,
    };
    if !(if agent == ZC {
        valid_zid(sid)
    } else {
        valid(sid)
    }) || h.hidden(r)
        || h.items
            .values()
            .any(|v| v.sender.is_some() && v.row["sourceId"] == key)
    {
        return None;
    }
    Some((p, agent, sid, identity))
}
fn token(h: &Hub, id: &str, p: &Peer, identity: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let r = &h.items[id].row;
    let mut hash = DefaultHasher::new();
    let live = p.sessions.get(
        string(r, "sourceId")
            .strip_prefix("zcode:")
            .unwrap_or_default(),
    );
    let offer = live.map(|s| (&s["interaction"], &s["needsAttention"], &s["queueOrder"]));
    // A chat preview changing behind an open form must not stale its
    // answers. A new offer, target, workspace or connection must do so.
    let activity = (!live.is_some_and(|s| s["interaction"].is_object()))
        .then_some((&r["status"], &r["updated"]));
    (
        id,
        identity,
        &r["sourceId"],
        &r["cwd"],
        activity,
        offer,
        h.desktop.receipts.get(id).map(|v| &v.request),
    )
        .hash(&mut hash);
    format!("desk-{}-{:016x}", p.generation, hash.finish())
}
fn receipt<'a>(h: &'a Hub, id: &str) -> Option<&'a Receipt> {
    let r = h.desktop.receipts.get(id)?;
    target(h, id).filter(|(_, _, _, key)| *key == r.key)?;
    Some(r)
}
pub(super) fn decorate(h: &Hub, out: &mut Value) {
    let d = &h.desktop;
    out["desktop"] = json!({"agyInstalled":!h.testing && d.installed,"agyConnected":permitted(h) && d.online(AG).is_some(),
        "zcodeConnected":permitted(h) && d.online(ZC).is_some(),"zcodePath":if h.testing{""}else{d.exported.as_str()}});
    out["desktop"]["zReviewInstalled"] = json!(d.z_review && d.z_reply);
    out["desktop"]["zReviewLegacy"] = json!(d.z_review && !d.z_reply);
    out["desktop"]["zReplyInstalled"] = json!(d.z_reply);
    out["desktop"]["zcodeInline"] = json!(d.z_inline);
    out["desktop"]["codexHookInstalled"] = json!(d.codex_hook);
    out["desktop"]["agyReviewInstalled"] = json!(d.agy_review);
    out["desktop"]["codexLive"] = json!(if h.testing || h.watch.is_none() {
        "disabled"
    } else {
        crate::codex::live_status()
    });
    static CONFIG: OnceLock<String> = OnceLock::new();
    out["desktop"]["codexHookConfig"] = json!(CONFIG
        .get_or_init(
            || serde_json::to_string_pretty(&crate::codex_hook_config()).unwrap_or_default()
        ));
    diagnostics::decorate(h, &mut out["desktop"]);
    let Some(rows) = out["sessions"].as_array_mut() else {
        return;
    };
    for r in rows.iter_mut() {
        let id = string(r, "id").to_owned();
        if let Some((peer, agent, sid, identity)) = target(h, &id) {
            let pending = d.pending(&id);
            // The passive DB row can include "请在原客户端回复". This is no
            // longer the right instruction once a verified host is attached.
            r["detail"] = json!("");
            r["relay"] = json!("desktop");
            r["sessionId"] = json!(sid);
            r["verified"] = json!(true);
            r["readonly"] = json!(pending);
            r["canReply"] = json!(!pending);
            r["canText"] = json!(!pending);
            r["request"] = json!(token(h, &id, peer, identity));
            r["replyHint"] = json!(if agent == AG {
                "将发送到原 Antigravity App 对话。"
            } else {
                "将发送到原 ZCode 任务，忙时由客户端排队。"
            });
        } else if let Some(note) = diagnostics::unavailable(h, &id, r) {
            r["replyHint"] = json!(note);
        }
        navigation::decorate(h, &id, r);
        let prompt = interactions::decorate(h, &id, r);
        if !prompt {
            zreply::decorate(h, &id, r);
        }
        if prompt {
            if let Some(order) = d
                .live_zcode(string(r, "sourceId"))
                .and_then(|info| info["queueOrder"].as_u64())
            {
                r["queueOrder"] = json!(order);
            }
        }
        if let Some(rec) = d.receipts.get(&id).filter(|_| !prompt) {
            r["delivery"] = json!(rec.status);
            r["deliveryHint"] = json!(rec.hint);
            if let Some(m) = &rec.sent {
                if receipt(h, &id).is_some() && r["updated"].as_u64().unwrap_or(0) <= rec.at {
                    r["lastUser"] = json!(short(string(m, "text"), 250));
                    r["updated"] = json!(rec.at);
                }
            }
        }
        if string(r, "title").trim().is_empty() {
            let title = string(r, "lastUser")
                .lines()
                .find(|s| !s.trim().is_empty())
                .unwrap_or("");
            if !title.is_empty() {
                r["title"] = json!(short(title.trim(), 44));
            }
        }
    }
}
fn make_job(
    h: &Hub,
    id: &str,
    limit: usize,
    read: Option<Sender<Option<Page>>>,
    body: &str,
) -> Option<Job> {
    let (p, agent, sid, identity) = target(h, id)?;
    if h.desktop.jobs.len() >= 12 {
        return None;
    }
    Some(Job {
        id: id.into(),
        sid: sid.into(),
        client: p.client.clone(),
        agent: agent.into(),
        key: identity.into(),
        cwd: string(&h.items[id].row, "cwd").into(),
        limit,
        issued: false,
        request: random_id()?,
        until: Instant::now() + if read.is_some() { READ } else { SEND },
        read,
        body: body.into(),
        answer: None,
        open: None,
    })
}
pub(super) fn submit(h: &mut Hub, id: &str, j: &Value) -> Result<(), String> {
    if string(j, "request").starts_with(zreply::PREFIX) {
        return zreply::submit(h, id, j);
    }
    let (p, _, _, identity) = target(h, id).ok_or("原客户端已断开或目标发生变化，消息未发送。")?;
    if j["request"] != token(h, id, p, identity) || h.desktop.pending(id) || !h.visible(id) {
        return Err("请求已处理或会话已更新，请核对后再发送。".into());
    }
    if let Some(info) = h.desktop.live_zcode(string(&h.items[id].row, "sourceId")) {
        super::review::check(&info["interaction"], j)?;
    }
    let answer = interactions::answer(h, id, j)?;
    let text = if answer.is_some() {
        ""
    } else {
        string(j, "text")
    };
    if answer.is_none() && (text.trim().is_empty() || text.len() > 32768 || text.contains('\0')) {
        return Err("回复为空、含无效字符或超出 32 KiB。".into());
    }
    let mut job = make_job(h, id, 0, None, text).ok_or("本机通道暂时繁忙，消息未发送。")?;
    job.answer = answer;
    if let Some(a) = &job.answer {
        interactions::remember(h, string(a, "interactionId"));
    } else {
        h.timeline.echo(id, &h.items[id].row, &job.request, text);
    }
    h.desktop.receipts.insert(
        id.into(),
        Receipt {
            request: job.request.clone(),
            key: job.key.clone(),
            status: "pending",
            hint: "正在等待原客户端接收…",
            sent: None,
            at: now(),
        },
    );
    h.desktop.push(job);
    h.changed();
    Ok(())
}
fn matches_target(h: &Hub, j: &Job) -> bool {
    if let Some(expected) = &j.open {
        return navigation::matches(h, j, expected);
    }
    target(h, &j.id).is_some_and(|(p, agent, sid, identity)| {
        p.client == j.client
            && j.agent == agent
            && j.sid == sid
            && j.key == identity
            && interactions::still_current(p, j)
            && string(&h.items[&j.id].row, "cwd") == j.cwd
    })
}
fn finish(h: &mut Hub, job: Job, reply: &Value) {
    let valid = matches_target(h, &job);
    if job.open.is_some() {
        navigation::finish(h, &job, reply, valid);
        return;
    }
    if let Some(tx) = job.read {
        let page = if valid && reply["status"] == "accepted" {
            reply["messages"].as_array().map(|messages| {
                let mut rows: Vec<_> = messages
                    .iter()
                    .rev()
                    .filter_map(|m| {
                        message(
                            string(m, "role"),
                            string(m, "text"),
                            m["at"].as_u64().unwrap_or(0),
                        )
                    })
                    .take(job.limit)
                    .collect();
                rows.reverse();
                Page {
                    more: reply["more"] == true || messages.len() > job.limit,
                    messages: rows,
                    hint: String::new(),
                }
            })
        } else {
            None
        };
        let _ = tx.send(page);
        return;
    }
    let Some(receipt) = h
        .desktop
        .receipts
        .get_mut(&job.id)
        .filter(|r| r.request == job.request)
    else {
        return;
    };
    let (state, hint) = match (job.issued, valid, string(reply, "status")) {
        (false, _, _) => ("rejected", "连接已变化，消息未发出。"),
        (_, true, "accepted") => ("accepted", "原客户端已接收，请在对话中查看执行结果。"),
        (_, true, "rejected") => ("rejected", "原客户端未接收，请检查目标会话和授权。"),
        _ => ("unknown", "未能确认送达，请先核对原对话，避免重复发送。"),
    };
    receipt.status = state;
    receipt.hint = hint;
    receipt.at = now();
    if state == "accepted" {
        if job.answer.is_none() {
            receipt.sent = message("user", &job.body, receipt.at);
        }
        h.timeline.invalidate(&job.id);
    } else {
        h.timeline.rollback(&job.id, &job.request);
    }
    h.changed();
}
fn expire(h: &mut Hub) {
    zreply::expire(h);
    diagnostics::expire_reports(h);
    let now = Instant::now();
    let count = h.desktop.peers.len();
    h.desktop.peers.retain(|_, p| p.seen.elapsed() < LEASE);
    if count != h.desktop.peers.len() {
        h.changed()
    }
    let mut i = 0;
    while i < h.desktop.jobs.len() {
        let job = &h.desktop.jobs[i];
        if job.until <= now || (!job.issued && !matches_target(h, job)) {
            let job = h.desktop.jobs.remove(i).unwrap();
            finish(h, job, &Value::Null);
        } else {
            i += 1
        }
    }
}
fn monitor(h: &mut Hub) -> bool {
    if h.desktop.timer {
        return true;
    }
    h.desktop.timer = thread::Builder::new()
        .name("agenthub-connections".into())
        .spawn(|| loop {
            thread::sleep(Duration::from_secs(4));
            if !mutate(|h| {
                expire(h);
                h.desktop.timer = !h.desktop.peers.is_empty()
                    || !h.desktop.z_turns.is_empty()
                    || !h.desktop.jobs.is_empty()
                    || !h.desktop.reports.is_empty();
                h.desktop.timer
            }) {
                break;
            }
        })
        .is_ok();
    h.desktop.timer
}
fn ztargets(rows: &Value) -> Option<HashMap<String, Value>> {
    let rows = rows.as_array()?;
    if rows.len() > 32 {
        return None;
    }
    let mut out = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for src in rows {
        let sid = string(src, "sessionId");
        let cwd = string(src, "cwd");
        let binding = string(src, "targetKey");
        // One invalid or remote workspace must not hide every other task.
        // Conflicting IDs are ineligible as a group, regardless of row order.
        if !valid_zid(sid) {
            continue;
        }
        if !seen.insert(sid) {
            out.remove(sid);
            continue;
        }
        if binding.len() != 32
            || !binding.bytes().all(|b| b.is_ascii_hexdigit())
            || cwd.chars().any(char::is_control)
            || cwd.chars().count() > 4096
            || !crate::extra::same_workspace(cwd, cwd)
        {
            continue;
        }
        let state = match string(src, "status") {
            "done" => "done",
            "error" => "error",
            "stale" => "stale",
            _ => "running",
        };
        let mut row = json!({"targetKey":binding, "cwd":cwd,"agent":ZC,"sessionId":sid,"sourceId":format!("zcode:{sid}"),
            "status":state,
            "updated":src["updated"].as_u64().unwrap_or(0).min(now())});
        for (key, n) in [
            ("title", 96),
            ("project", 150),
            ("lastUser", 250),
            ("lastAssistant", 510),
        ] {
            let v = field(string(src, key), n);
            if !v.is_empty() {
                row[key] = json!(v)
            }
        }
        row["summary"] = if state == "error" {
            json!("ZCode 本轮出现错误")
        } else if state == "stale" {
            json!("ZCode 本轮已中止")
        } else if state == "running" {
            json!("ZCode 正在处理")
        } else if row["lastAssistant"].is_string() {
            row["lastAssistant"].clone()
        } else {
            json!("已连接原会话")
        };
        interactions::read(src, &mut row);
        if src["canOpen"] == true {
            row["canOpen"] = json!(true);
        }
        if row["needsAttention"] == true {
            row["batchOrder"] = json!(seen.len());
            // Awaiting input is ongoing work even if the catalog still says
            // idle. Only the attached live source can expose a form.
            row["status"] = json!("running");
            row["summary"] = json!("等待 ZCode 确认");
        }
        out.insert(sid.to_string(), row);
    }
    Some(out)
}
fn sync_rows(h: &mut Hub, rows: &HashMap<String, Value>) {
    for src in rows.values() {
        let key = string(src, "sourceId");
        if h.hidden_children.contains_key(key) {
            continue;
        }
        if src["needsAttention"] == true {
            // A new live prompt can arrive without changing the history date.
            h.desktop.suppressed.remove(key);
        } else if h.desktop.suppressed(key, src) {
            continue;
        }
        let id = h
            .items
            .iter()
            .find(|(_, e)| e.key.as_deref() == Some(key))
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| h.token());
        let e = h.items.entry(id.clone()).or_insert_with(|| Entry {
            row: empty(&id),
            key: Some(key.into()),
            sender: None,
        });
        let r = &mut e.row;
        if !string(r, "cwd").is_empty() && !workspace(r, src) {
            continue;
        }
        let old = r.clone();
        merge(r, src, String::new(), true);
        if !string(&old, "cwd").is_empty() {
            r["cwd"] = old["cwd"].clone();
        }
        set_route(r, "", String::new());
        // The extension host (not the database title or project name) owns this identity.
        if *r != old {
            h.timeline.invalidate(&id);
            h.changed();
        }
    }
    h.prune(true, 84);
}
fn register(
    h: &mut Hub,
    agent: &str,
    client: &str,
    mut sessions: HashMap<String, Value>,
) -> Option<Receiver<()>> {
    if !permitted(h) {
        return None;
    }
    expire(h);
    if h.desktop.online(agent).is_some_and(|p| p.client != client) || !monitor(h) {
        return None;
    }
    let first = !h.desktop.peers.contains_key(agent);
    let (tx, rx) = mpsc::channel();
    if first {
        h.desktop.peers.insert(
            agent.into(),
            Peer {
                client: client.into(),
                generation: random_id()?,
                seen: Instant::now(),
                sessions: HashMap::new(),
                signal: None,
            },
        );
        h.changed();
    }
    let peer = h.desktop.peers.get_mut(agent)?;
    // A desktop task may predate its permission prompt by days. The first
    // observation of the offer, not the task timestamp, defines queue order.
    super::review::stamp_offers(&mut h.seq, &peer.sessions, &mut sessions);
    let changed = peer.sessions != sessions;
    peer.seen = Instant::now();
    peer.signal = Some(tx.clone());
    if agent == ZC && (first || changed) {
        peer.sessions = sessions.clone();
        sync_rows(h, &sessions);
        h.changed();
    }
    if h.desktop
        .jobs
        .iter()
        .any(|j| !j.issued && j.client == client && j.agent == agent)
    {
        let _ = tx.send(());
    }
    Some(rx)
}
fn take(h: &mut Hub, agent: &str, client: &str) -> Value {
    expire(h);
    if !permitted(h) || h.desktop.online(agent).is_none_or(|p| p.client != client) {
        return json!({"ok":false});
    }
    let Some(j) = h
        .desktop
        .jobs
        .iter_mut()
        .find(|j| !j.issued && j.agent == agent && j.client == client)
    else {
        return json!({"ok":true,"job":null});
    };
    if let Some(p) = h.desktop.peers.get_mut(agent) {
        p.seen = Instant::now();
    }
    j.issued = true;
    if j.open.is_some() {
        return json!({"ok":true,"job":{"kind":"open","sessionId":j.sid,"requestId":j.request,"targetKey":j.key}});
    }
    let kind = if j.read.is_some() { "history" } else { "send" };
    let mut payload = json!({"kind":kind,"sessionId":j.sid,"requestId":j.request,"text":j.body,"limit":j.limit,"targetKey":j.key});
    if let Some(a) = &j.answer {
        payload =
            json!({"kind":"answer","sessionId":j.sid,"requestId":j.request,"targetKey":j.key});
        payload
            .as_object_mut()
            .unwrap()
            .extend(a.as_object().unwrap().clone());
    }
    json!({"ok":true,"job":payload})
}
fn ack(h: &mut Hub, agent: &str, client: &str, v: &Value) -> bool {
    if !permitted(h) {
        return false;
    }
    let Some(index) = h.desktop.jobs.iter().position(|j| {
        j.issued
            && j.agent == agent
            && j.client == client
            && v["sessionId"] == j.sid
            && v["requestId"] == j.request
    }) else {
        return false;
    };
    let job = h.desktop.jobs.remove(index).unwrap();
    if job.until < Instant::now() {
        finish(h, job, &Value::Null);
        return false;
    }
    if let Some(p) = h
        .desktop
        .peers
        .get_mut(agent)
        .filter(|p| p.client == client)
    {
        p.seen = Instant::now();
    }
    finish(h, job, v);
    true
}
// Only share the focused local ZCode ID with the authenticated ZCode
// extension. This is a lookup hint, never a write target or send request.
fn focus(h: &Hub) -> Option<&str> {
    if !permitted(h) {
        return None;
    }
    let id = h.timeline.focused_id()?;
    let entry = h.items.get(id)?;
    let key = entry.key.as_deref()?;
    let sid = key.strip_prefix("zcode:")?;
    (entry.row["agent"] == ZC
        && entry.row["sourceId"] == key
        && valid_zid(sid)
        && !h.hidden(&entry.row)
        && h.visible(id))
    .then_some(sid)
}

pub(super) fn refocus(h: &mut Hub) {
    if focus(h).is_none() {
        return;
    }
    if let Some(p) = h.desktop.peers.get_mut(ZC) {
        if let Some(sender) = p.signal.take() {
            let _ = sender.send(());
        }
    }
}

pub(super) fn recheck(j: &Value) -> Result<(), String> {
    mutate(|h| {
        if !permitted(h) {
            return Err("请先退出演示并开启本机观察。".into());
        }
        let id = string(j, "id");
        if h.timeline.focused_id() != Some(id) || !h.visible(id) {
            return Err("请重新打开原会话。".into());
        }
        if focus(h).is_none() {
            return Err("此编号不是可核对的 ZCode 桌面会话。".into());
        }
        if h.desktop.online(ZC).is_none() {
            return Err(string(&h.snapshot()["desktop"], "zcodeHint").into());
        }
        refocus(h);
        h.changed();
        Ok(())
    })
}
fn reply(h: &Hub, agent: &str, mut out: Value) -> Value {
    if agent == ZC && out["ok"] == true {
        if let Some(sid) = focus(h) {
            out["focusSessionId"] = json!(sid);
        }
    }
    out
}
/// Reachable only through the mutually authenticated per-launch socket.
/// The consumer has no method to start a send, grant permission or launch a task.
pub(crate) fn handle(data: &Value) -> Value {
    let agent = string(data, "agent");
    let client = string(data, "client");
    if !matches!(agent, ZC | AG) || !valid(client) || !(16..=64).contains(&client.len()) {
        return json!({"ok":false});
    }
    match string(data, "event") {
        "ready" => {
            let h = guard();
            let ok = permitted(&h) && h.desktop.online(agent).is_none_or(|p| p.client == client);
            reply(&h, agent, json!({"ok":ok,"diagnostics":true}))
        }
        "wake" if agent == ZC => mutate(|h| {
            if !permitted(h) {
                return json!({"ok":false});
            }
            if let Some(peer) = h
                .desktop
                .peers
                .get_mut(agent)
                .filter(|p| p.client == client)
            {
                if let Some(tx) = peer.signal.take() {
                    let _ = tx.send(());
                }
            }
            json!({"ok":true})
        }),
        "status" => {
            json!({"ok":mutate(|h|diagnostics::problem(h,agent,client,data,string(data,"status")))})
        }
        "poll" => {
            let sessions = if agent == ZC {
                let Some(rows) = ztargets(&data["sessions"]) else {
                    mutate(|h| diagnostics::problem(h, agent, client, data, "badList"));
                    return json!({"ok":false});
                };
                rows
            } else {
                HashMap::new()
            };
            let Some(rx) = mutate(|h| {
                let rx = register(h, agent, client, sessions)?;
                diagnostics::online(h, agent, data);
                Some(rx)
            }) else {
                return json!({"ok":false});
            };
            match rx.recv_timeout(POLL) {
                Ok(()) | Err(mpsc::RecvTimeoutError::Timeout) => mutate(|h| {
                    let out = take(h, agent, client);
                    reply(h, agent, out)
                }),
                Err(_) => json!({"ok":false}),
            }
        }
        "ack" => json!({"ok":mutate(|h|ack(h,agent,client,data))}),
        _ => json!({"ok":false}),
    }
}
pub(super) fn history(id: &str, key: &str, limit: usize, version: u64) -> Option<Page> {
    let (tx, rx) = mpsc::channel();
    let request = mutate(|h| {
        if !timeline::current(&h.timeline, id, version)
            || h.items.get(id)?.key.as_deref() != Some(key)
        {
            return None;
        }
        let job = make_job(h, id, limit, Some(tx), "")?;
        if job.agent != ZC {
            return None;
        }
        let req = job.request.clone();
        h.desktop.push(job);
        Some(req)
    })?;
    let started = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(150)) {
            Ok(response) => return response,
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(_) => {}
        }
        if started.elapsed() >= READ || !timeline::current(&guard().timeline, id, version) {
            mutate(|h| h.desktop.jobs.retain(|j| j.request != request));
            return None;
        }
    }
}

#[cfg(test)]
mod tests;
