//! Subscribe to the *running* Codex app-server, never a second stdio instance.
//! A local log can identify a conversation but cannot authorize a reply.
//! Pending server requests are replayed only after rejoining a loaded thread.
//! See openai/codex, app-server/src/request_processors/thread_replay_tests.rs.
mod local;
mod permission;
pub(crate) mod setup;
pub(super) mod steer;
mod wire;

use super::{
    is_thread_id,
    prompt::{Prompt, Step},
    resume,
};
use crate::bridge;
pub(crate) use permission::hook;
pub use permission::hook_config;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

static EPOCH: AtomicU64 = AtomicU64::new(0);
const BOUND: usize = 32;
const RETRY: Duration = Duration::from_secs(12);
const HINT_TTL: Duration = Duration::from_secs(90);
const REPLAY_TIMEOUT: Duration = Duration::from_secs(8);
const QUESTION: &str = "item/tool/requestUserInput";

#[derive(Clone, Debug, PartialEq, Eq)]
struct Hint {
    sid: String,
    turn: String,
    cwd: String,
    at: Instant,
}
struct Probe {
    hint: Hint,
    tries: u8,
    next: Instant,
}
struct Monitor {
    status: &'static str,
    hints: VecDeque<Hint>,
}
static MONITOR: Mutex<Monitor> = Mutex::new(Monitor {
    status: "disabled",
    hints: VecDeque::new(),
});
fn monitor() -> std::sync::MutexGuard<'static, Monitor> {
    MONITOR.lock().unwrap_or_else(|e| e.into_inner())
}
pub(crate) fn live_status() -> &'static str {
    monitor().status
}

// Called under the bridge lock. Only enqueue identity hints here. Never
// inspect a project, write to the socket, or call the bridge from this lock.
pub(crate) fn question_hint(session: &str, turn: &str, cwd: &str) {
    if !is_thread_id(session)
        || !is_thread_id(turn)
        || cwd.len() > 4096
        || resume::local_dir(cwd).is_none()
    {
        return;
    }
    let mut m = monitor();
    if m.status == "disabled"
        || m.hints.iter().any(|h| {
            h.sid == session && h.turn == turn && h.cwd == cwd && h.at.elapsed() < HINT_TTL
        })
    {
        return;
    }
    m.hints.retain(|h| h.sid != session);
    if m.hints.len() == BOUND {
        m.hints.pop_front();
    }
    m.hints.push_back(Hint {
        sid: session.to_owned(),
        turn: turn.to_owned(),
        cwd: cwd.to_owned(),
        at: Instant::now(),
    });
}

fn clear_hint(sid: &str, turn: &str) {
    monitor().hints.retain(|h| h.sid != sid || h.turn != turn);
}

fn publish(epoch: u64, status: &'static str) {
    {
        let mut m = monitor();
        if !enabled(epoch) || m.status == status {
            return;
        }
        m.status = status;
    }
    bridge::ipc_changed();
}
fn enabled(epoch: u64) -> bool {
    epoch & 1 == 1 && EPOCH.load(Ordering::Acquire) == epoch
}
fn identifier(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
}
fn valid_rpc(id: &Value) -> bool {
    id.is_i64() || id.is_u64() || id.as_str().is_some_and(identifier)
}
fn project(cwd: &str) -> &str {
    Path::new(cwd)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Codex")
}

/// Called under the Hub lock. Do not do any I/O or join a worker here.
pub(crate) fn observe(on: bool) {
    let old = EPOCH.load(Ordering::Relaxed);
    if (old & 1 != 0) == on {
        return;
    }
    let epoch = old.wrapping_add(1);
    {
        let mut m = monitor();
        EPOCH.store(epoch, Ordering::Release);
        m.status = if on { "connecting" } else { "disabled" };
        m.hints.clear();
    }
    if on {
        let worker = thread::Builder::new()
            .name("codex-live".into())
            .spawn(move || {
                while enabled(epoch) {
                    if let Some(io) = local::Socket::open() {
                        publish(epoch, "connecting");
                        let _ = serve(&io, epoch);
                    }
                    publish(epoch, "unavailable");
                    if enabled(epoch) {
                        thread::sleep(RETRY)
                    }
                }
            });
        if worker.is_err() {
            monitor().status = "unavailable";
        }
    }
}

fn serve(io: &local::Socket, epoch: u64) -> Option<()> {
    let wire::Frame::Ready = io.rx.recv_timeout(Duration::from_secs(6)).ok()? else {
        return None;
    };
    let mut connection = Connection::default();
    connection.call(Call::Hello);
    while enabled(epoch) {
        while let Some(msg) = connection.out.pop_front() {
            if !enabled(epoch) {
                return None;
            }
            io.send(msg)?;
        }
        let delay = if connection
            .requests
            .iter()
            .any(|r| matches!(r.state, Delivery::Pending(_)))
        {
            Duration::from_millis(70)
        } else {
            Duration::from_secs(1)
        };
        match io.rx.recv_timeout(delay) {
            Ok(wire::Frame::Json(v)) => connection.receive(&v)?,
            Ok(wire::Frame::Ping(data)) => io.pong(data)?,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            _ => break,
        }
        if !enabled(epoch) {
            break;
        }
        if connection.pages != 0 {
            publish(epoch, "connected");
            connection.poll_hints(epoch);
        }
        connection.advance()?;
    }
    None
}

enum Call {
    Hello,
    Loaded(Option<String>),
    Read(String),
    Confirm {
        hint: Hint,
        cwd: String,
    },
    Join {
        sid: String,
        cwd: String,
        lease: resume::Lease,
        ended: bool,
        only_turn: Option<String>,
        early: Vec<Value>,
    },
    // Keep the lease until the daemon has actually detached this connection.
    Leave {
        sid: String,
        _lease: resume::Lease,
    },
}

struct Bound {
    cwd: String,
    _lease: resume::Lease,
    changes: HashMap<(String, String), String>,
    // A log-triggered subscription may only accept an actual asynchronous
    // questionnaire on the exact turn confirmed by the daemon.
    only_turn: Option<String>,
    since: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Approval,
    Blocking,
    Async,
}
fn kind(msg: &Value) -> Kind {
    if msg["method"] != QUESTION {
        Kind::Approval
    } else if msg["params"]["isBlocking"] == false {
        Kind::Async
    } else {
        Kind::Blocking
    }
}

struct Live {
    thread: String,
    turn: String,
    item: String,
    rpc: Value,
    kind: Kind,
    conn: bridge::Connection,
    state: Delivery,
}

enum Delivery {
    Pending(Box<Prompt>),
    Sent(Instant),
    // Keep the id until resolution so a replay cannot reopen this request.
    Returned,
}

impl Drop for Live {
    fn drop(&mut self) {
        if !matches!(self.state, Delivery::Returned) {
            bridge::closed(&self.conn.id)
        }
    }
}

#[derive(Default)]
struct Connection {
    serial: u64,
    ready: bool,
    pages: usize,
    calls: HashMap<u64, (Instant, Call)>,
    inspect: VecDeque<String>,
    probes: HashMap<String, Probe>,
    next_poll: Option<Instant>,
    bound: HashMap<String, Bound>,
    requests: Vec<Live>,
    resolved: VecDeque<(String, Value)>,
    out: VecDeque<Value>,
}

fn waiting(status: &Value) -> bool {
    status["type"] == "active"
        && status["activeFlags"].as_array().is_some_and(|flags| {
            flags
                .iter()
                .any(|s| s == "waitingOnApproval" || s == "waitingOnUserInput")
        })
}

fn eligible(thread: &Value, sid: &str) -> bool {
    let Some(cwd) = thread["cwd"].as_str() else {
        return false;
    };
    waiting(&thread["status"])
        && is_thread_id(sid)
        && cwd.len() <= 4096
        && matches!(
            thread["source"].as_str(),
            Some("cli" | "vscode" | "appServer" | "exec")
        )
        && resume::check_identity(thread, sid, cwd).is_ok()
}

impl Connection {
    fn poll_hints(&mut self, epoch: u64) {
        let now = Instant::now();
        if self.next_poll.is_some_and(|at| now < at) {
            return;
        }
        self.next_poll = Some(now + Duration::from_millis(500));
        // Leave recent hints available for a reconnect. The lock must be
        // released before any request, filesystem check or bridge callback.
        let hints = {
            let m = monitor();
            if !enabled(epoch) {
                return;
            }
            m.hints
                .iter()
                .filter(|h| h.at.elapsed() < HINT_TTL)
                .cloned()
                .collect::<Vec<_>>()
        };
        self.probes.retain(|_, p| hints.contains(&p.hint));
        for hint in hints {
            let sid = hint.sid.clone();
            let p = self.probes.entry(sid.clone()).or_insert(Probe {
                hint,
                tries: 0,
                next: now,
            });
            if p.tries < 3 && now >= p.next && !self.bound.contains_key(&sid) {
                p.tries += 1;
                p.next = now + RETRY;
                self.schedule(&sid);
            }
        }
    }
    fn join(&mut self, sid: String, cwd: String, only_turn: Option<String>) {
        if self.bound.len()
            + self
                .calls
                .values()
                .filter(|(_, c)| matches!(c, Call::Join { .. }))
                .count()
            >= BOUND
        {
            return;
        }
        if let Ok(lease) = resume::Lease::claim(&sid) {
            self.call(Call::Join {
                sid,
                cwd,
                lease,
                ended: false,
                only_turn,
                early: Vec::new(),
            });
        }
    }
    fn call(&mut self, call: Call) {
        let (name, params) = match &call {
            Call::Hello => (
                "initialize",
                json!({"clientInfo":{"name":"agenthub_live","title":"AgentHub","version":env!("CARGO_PKG_VERSION")},
                "capabilities":{"experimentalApi":true,"requiredHumanApproval":true,
                "optOutNotificationMethods":["item/agentMessage/delta","item/reasoning/textDelta","item/reasoning/summaryTextDelta","item/commandExecution/outputDelta"]}}),
            ),
            Call::Loaded(cursor) => ("thread/loaded/list", json!({"limit":64,"cursor":cursor})),
            Call::Read(sid) => ("thread/read", json!({"threadId":sid,"includeTurns":false})),
            Call::Confirm { hint, .. } => (
                "thread/turns/list",
                json!({
                    "threadId":hint.sid,"limit":1,"sortDirection":"desc","itemsView":"notLoaded"
                }),
            ),
            Call::Join { sid, .. } => {
                ("thread/resume", json!({"threadId":sid,"excludeTurns":true}))
            }
            Call::Leave { sid, .. } => ("thread/unsubscribe", json!({"threadId":sid})),
        };
        self.serial += 1;
        self.out
            .push_back(json!({"id":self.serial,"method":name,"params":params}));
        self.calls.insert(self.serial, (Instant::now(), call));
    }
    fn schedule(&mut self, sid: &str) {
        if is_thread_id(sid)
            && self.inspect.len() < 256
            && !self.bound.contains_key(sid)
            && !self.inspect.iter().any(|k| k == sid)
            && !self.calls.values().any(|(_, c)| match c {
                Call::Read(id)
                | Call::Join {
                    sid: id,
                    ended: false,
                    ..
                } => id == sid,
                Call::Confirm { hint, .. } => hint.sid == sid,
                _ => false,
            })
        {
            self.inspect.push_back(sid.into());
        }
    }
    fn forget(&mut self, sid: &str) {
        self.requests.retain(|r| r.thread != sid);
        self.inspect.retain(|k| k != sid);
        // A late read is harmless, but a late resume may have subscribed us.
        // Preserve that RPC id for cleanup without ever admitting its requests.
        self.calls.retain(|_, (_, call)| match call {
            Call::Read(id) => id != sid,
            Call::Confirm { hint, .. } => hint.sid != sid,
            Call::Join { sid: id, ended, .. } if id == sid => {
                *ended = true;
                true
            }
            _ => true,
        });
        if let Some(bound) = self.bound.remove(sid) {
            self.call(Call::Leave {
                sid: sid.into(),
                _lease: bound._lease,
            });
        }
    }
    fn advance(&mut self) -> Option<()> {
        if self
            .calls
            .values()
            .any(|(t, _)| t.elapsed() > Duration::from_secs(20))
        {
            return None;
        }
        let expired = self
            .bound
            .iter()
            .filter(|(sid, b)| {
                b.only_turn.is_some()
                    && b.since.elapsed() > REPLAY_TIMEOUT
                    && !self.requests.iter().any(|r| &r.thread == *sid)
            })
            .map(|(sid, _)| sid.clone())
            .collect::<Vec<_>>();
        for sid in expired {
            self.forget(&sid);
        }
        while self.calls.len() < 6 {
            // Unsubscribe is keyed only by thread. Never let the previous
            // turn's cleanup tear down a fresh subscription on that thread.
            // Other threads can still make progress in the meantime.
            let Some(pos) = self.inspect.iter().position(|id| {
                !self.calls.values().any(|(_, call)| {
                    matches!(call, Call::Join { sid, .. } | Call::Leave { sid, .. } if id == sid)
                })
            }) else {
                break;
            };
            let id = self.inspect.remove(pos)?;
            self.call(Call::Read(id));
        }
        for r in &mut self.requests {
            let prompt = match &mut r.state {
                Delivery::Sent(at) if at.elapsed() > Duration::from_secs(25) => return None,
                Delivery::Sent(_) | Delivery::Returned => continue,
                Delivery::Pending(prompt) => prompt,
            };
            let action = match r.conn.rx.try_recv() {
                Ok(v) => v,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(_) => return None,
            };
            if let bridge::Action::ReturnNative { request } = &action {
                // The original client owns the outstanding RPC. Never send
                // a decline, a skip, or a partially filled questionnaire.
                if !request.is_empty() && request == &prompt.token {
                    if r.kind != Kind::Approval {
                        clear_hint(&r.thread, &r.turn);
                    }
                    bridge::closed(&r.conn.id);
                    r.state = Delivery::Returned;
                }
                continue;
            }
            let Some(step) = prompt.answer(&action) else {
                continue;
            };
            match step {
                Step::Next => {
                    prompt.card["canReturn"] = json!(true);
                    prompt.token = bridge::update(&r.conn.id, prompt.card.clone());
                    if prompt.token.is_empty() {
                        return None;
                    }
                }
                Step::Reply(v) => {
                    self.out.push_back(v);
                    r.state = Delivery::Sent(Instant::now());
                }
            }
        }
        Some(())
    }
    fn response(&mut self, id: u64, result: &Value) -> Option<()> {
        let Some((_, call)) = self.calls.remove(&id) else {
            return Some(());
        };
        match call {
            Call::Hello => {
                if !result.is_object() {
                    return None;
                }
                self.ready = true;
                self.out
                    .push_back(json!({"method":"initialized","params":{}}));
                self.call(Call::Loaded(None));
            }
            Call::Loaded(_) => {
                for sid in result["data"]
                    .as_array()?
                    .iter()
                    .filter_map(Value::as_str)
                    .take(256)
                {
                    self.schedule(sid)
                }
                self.pages += 1;
                if let Some(cursor) = result["nextCursor"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() < 2048 && self.pages < 4)
                {
                    self.call(Call::Loaded(Some(cursor.into())));
                }
            }
            Call::Read(sid) => {
                let t = &result["thread"];
                if eligible(t, &sid) {
                    self.join(sid, t["cwd"].as_str()?.into(), None);
                } else if let Some(p) = self.probes.get(&sid) {
                    if p.hint.at.elapsed() < HINT_TTL
                        && steer::check_active(t, &sid, &p.hint.cwd).is_ok()
                    {
                        self.call(Call::Confirm {
                            hint: p.hint.clone(),
                            cwd: t["cwd"].as_str()?.into(),
                        });
                    }
                }
            }
            Call::Confirm { hint, cwd } => {
                if hint.at.elapsed() < HINT_TTL
                    && self.probes.get(&hint.sid).is_some_and(|p| p.hint == hint)
                    && steer::current_turn(result) == Ok(hint.turn.as_str())
                {
                    self.join(hint.sid, cwd, Some(hint.turn));
                }
            }
            Call::Join {
                sid,
                cwd,
                lease,
                ended,
                only_turn,
                early,
            } => {
                if result.is_null() {
                    // RPC error. No subscription was established.
                    return Some(());
                }
                let thread = &result["thread"];
                let verified = eligible(thread, &sid)
                    || (only_turn.is_some() && steer::check_active(thread, &sid, &cwd).is_ok());
                if ended
                    || !verified
                    || thread["cwd"] != cwd
                    || (!result["cwd"].is_null() && result["cwd"] != cwd)
                {
                    self.call(Call::Leave { sid, _lease: lease });
                    return Some(());
                }
                self.bound.insert(
                    sid.clone(),
                    Bound {
                        cwd,
                        _lease: lease,
                        changes: HashMap::new(),
                        only_turn,
                        since: Instant::now(),
                    },
                );
                for msg in early {
                    self.request(&msg, &sid);
                }
            }
            // On an RPC error, close this connection instead of guessing
            // whether it is safe to admit requests for the next turn.
            Call::Leave { .. } if !result.is_object() => return None,
            Call::Leave { .. } => {}
        }
        Some(())
    }
    fn receive(&mut self, msg: &Value) -> Option<()> {
        let Some(method) = msg["method"].as_str() else {
            return if let Some(id) = msg["id"].as_u64() {
                self.response(id, &msg["result"])
            } else {
                Some(())
            };
        };
        if !self.ready {
            return Some(());
        }
        let p = &msg["params"];
        if method == "thread/started" {
            if let Some(id) = p["thread"]["id"]
                .as_str()
                .filter(|id| eligible(&p["thread"], id))
            {
                self.schedule(id)
            }
            return Some(());
        }
        let Some(sid) = p["threadId"].as_str().filter(|id| is_thread_id(id)) else {
            return Some(());
        };
        if !msg["id"].is_null() {
            self.request(msg, sid);
            return Some(());
        }
        if matches!(method, "turn/started" | "turn/completed" | "thread/status/changed") {
            // A server notice is a wake-up, not a grant to join the thread.
            crate::observe::refresh_thread(&format!("codex:{sid}"));
        }
        match method {
            "thread/status/changed" if waiting(&p["status"]) => self.schedule(sid),
            "thread/status/changed"
                if p["status"]["type"] == "active"
                    && p["status"]["activeFlags"]
                        .as_array()
                        .is_some_and(Vec::is_empty) =>
            {
                // Non-blocking inputs stay live while the model keeps working.
                self.requests
                    .retain(|r| r.thread != sid || r.kind == Kind::Async);
                for (_, call) in self.calls.values_mut() {
                    if let Call::Join {
                        sid: id,
                        only_turn: None,
                        ended,
                        ..
                    } = call
                    {
                        if id == sid {
                            *ended = true;
                        }
                    }
                }
                if let Some(bound) = self.bound.get_mut(sid) {
                    if bound.only_turn.is_none() {
                        bound.only_turn = self
                            .requests
                            .iter()
                            .find(|r| r.thread == sid)
                            .map(|r| r.turn.clone());
                        if bound.only_turn.is_none() {
                            self.forget(sid);
                        }
                    }
                }
            }
            "thread/status/changed" | "thread/closed" | "turn/completed" => {
                if let Some(probe) = self.probes.remove(sid) {
                    clear_hint(sid, &probe.hint.turn);
                }
                self.forget(sid);
            }
            "serverRequest/resolved" => {
                if !valid_rpc(&p["requestId"]) {
                    return Some(());
                }
                if self.resolved.len() == 2 * BOUND {
                    self.resolved.pop_front();
                }
                self.resolved
                    .push_back((sid.into(), p["requestId"].clone()));
                if let Some(index) = self
                    .requests
                    .iter()
                    .position(|r| r.thread == sid && r.rpc == p["requestId"])
                {
                    let resolved = self.requests.remove(index);
                    if resolved.kind != Kind::Approval {
                        clear_hint(sid, &resolved.turn);
                        bridge::codex_resolved(sid, &resolved.turn, &resolved.item);
                    }
                    if self.bound.get(sid).is_some_and(|b| b.only_turn.is_some())
                        && !self.requests.iter().any(|r| r.thread == sid)
                    {
                        self.forget(sid);
                    }
                }
                if let Some(early) = self.early(sid) {
                    early.retain(|q| q["id"] != p["requestId"]);
                }
            }
            "item/started" | "item/completed" => {
                if let (Some(bound), Some(turn), Some(item)) = (
                    self.bound.get_mut(sid),
                    p["turnId"].as_str(),
                    p["item"]["id"].as_str(),
                ) {
                    if bound.only_turn.as_deref().is_none_or(|id| id == turn)
                        && super::activity::search_item(&p["item"])
                    {
                        let label = super::activity::web(&p["item"], method == "item/completed");
                        bridge::codex_search(sid, turn, &bound.cwd, &label);
                    }
                    let key = (turn.into(), item.into());
                    if method == "item/completed" {
                        bound.changes.remove(&key);
                        self.requests.retain(|r| {
                            r.thread != sid
                                || r.turn != turn
                                || r.item != item
                                || r.kind == Kind::Async
                        });
                    } else if p["item"]["type"] == "fileChange"
                        && bound.changes.len() < 8
                        && p["item"]["changes"]
                            .as_array()
                            .is_some_and(|v| !v.is_empty())
                    {
                        let preview = p["item"]["changes"].to_string();
                        if preview.len() <= 16384 {
                            bound.changes.insert(key, preview);
                        }
                    }
                }
                if method == "item/completed" {
                    if let Some(early) = self.early(sid) {
                        early.retain(|q| {
                            kind(q) == Kind::Async
                                || q["params"]["turnId"] != p["turnId"]
                                || q["params"]["itemId"] != p["item"]["id"]
                        });
                    }
                }
            }
            _ => {}
        }
        Some(())
    }

    fn early(&mut self, sid: &str) -> Option<&mut Vec<Value>> {
        self.calls.values_mut().find_map(|(_, call)| match call {
            Call::Join {
                sid: id,
                early,
                ended: false,
                ..
            } if id == sid => Some(early),
            _ => None,
        })
    }

    fn request(&mut self, msg: &Value, sid: &str) {
        let p = &msg["params"];
        let (Some(turn), Some(item)) = (p["turnId"].as_str(), p["itemId"].as_str()) else {
            return;
        };
        if !identifier(turn)
            || !identifier(item)
            || !valid_rpc(&msg["id"])
            || self
                .resolved
                .iter()
                .any(|(id, rpc)| id == sid && rpc == &msg["id"])
            || self.requests.len() >= BOUND
            || self.requests.iter().any(|r| {
                r.rpc == msg["id"] || (r.thread == sid && r.turn == turn && r.item == item)
            })
        {
            return;
        }
        let Some(bound) = self.bound.get(sid) else {
            // Codex can replay a request before acknowledging thread/resume.
            // Buffer only validated questionnaires. They cannot reach the UI
            // until the server has also confirmed the subscription identity.
            if msg["method"] == QUESTION {
                if let Some(early) = self.early(sid) {
                    if early.len() < 8
                        && !early.iter().any(|q| q["id"] == msg["id"])
                        && msg.to_string().len() <= 65536
                        && Prompt::parse(msg, &HashMap::new()).is_ok()
                    {
                        early.push(msg.clone());
                    }
                }
            }
            return;
        };
        let kind = kind(msg);
        if bound
            .only_turn
            .as_deref()
            .is_some_and(|t| t != turn || kind != Kind::Async)
        {
            return;
        }
        let mut changes = HashMap::new();
        if let Some(change) = bound.changes.get(&(turn.into(), item.into())) {
            changes.insert(item.into(), change.clone());
        }
        let Ok(mut prompt) = Prompt::parse(msg, &changes) else {
            return;
        };
        prompt.card["sourceId"] = json!(format!("codex:{}", sid.to_ascii_lowercase()));
        prompt.card["turnId"] = json!(turn);
        prompt.card["liveHook"] = json!(true);
        prompt.card["canReturn"] = json!(true);
        prompt.card["watchBound"] = json!(true);
        let (conn, token) = bridge::connect(
            "Codex",
            &bound.cwd,
            project(&bound.cwd),
            prompt.card.clone(),
        );
        if token.is_empty() {
            bridge::closed(&conn.id);
            return;
        }
        prompt.token = token;
        self.requests.push(Live {
            thread: sid.into(),
            turn: turn.into(),
            item: item.into(),
            rpc: prompt.rpc.clone(),
            kind,
            conn,
            state: Delivery::Pending(Box::new(prompt)),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active(id: &str) -> Value {
        json!({"thread":{
            "id":id,"cwd":std::env::current_dir().unwrap(),"source":"appServer",
            "status":{"type":"active","activeFlags":["waitingOnUserInput"]}
        }})
    }

    fn take(c: &mut Connection, method: &str, id: &str) -> u64 {
        let request = c.out.pop_front().unwrap();
        assert_eq!(request["method"], method);
        assert_eq!(request["params"]["threadId"], id);
        request["id"].as_u64().unwrap()
    }

    fn join(c: &mut Connection, id: &str) -> u64 {
        c.schedule(id);
        c.advance().unwrap();
        let read = take(c, "thread/read", id);
        c.response(read, &active(id)).unwrap();
        take(c, "thread/resume", id)
    }

    #[test]
    fn hints_require_a_matching_active_parent_and_current_turn() {
        let sid = "019ba001-0101-7011-8888-afaafbfcfdb1";
        let turn = "019ba001-0101-7011-8888-afaafbfcfdb2";
        let mut t = active(sid);
        t["thread"]["status"]["activeFlags"] = json!([]);
        let mut c = Connection {
            ready: true,
            ..Default::default()
        };
        let read = |c: &mut Connection, thread: &Value| {
            c.schedule(sid);
            c.advance().unwrap();
            let id = take(c, "thread/read", sid);
            c.response(id, thread).unwrap();
        };
        read(&mut c, &t);
        assert!(c.out.is_empty(), "Do not attach to every active thread");
        let now = Instant::now();
        c.probes.insert(
            sid.into(),
            Probe {
                hint: Hint {
                    sid: sid.into(),
                    turn: turn.into(),
                    at: now,
                    cwd: t["thread"]["cwd"].as_str().unwrap().into(),
                },
                tries: 1,
                next: now + RETRY,
            },
        );
        for (key, value) in [
            ("id", json!(turn)),
            ("cwd", json!("relative")),
            ("parentThreadId", json!(turn)),
            ("ephemeral", json!(true)),
            ("canAcceptDirectInput", json!(false)),
        ] {
            let mut bad = t.clone();
            bad["thread"][key] = value;
            read(&mut c, &bad);
            assert!(c.out.is_empty());
        }
        for (current, status) in [
            (sid, "inProgress"),
            (turn, "completed"),
            (turn, "inProgress"),
        ] {
            read(&mut c, &t);
            let id = take(&mut c, "thread/turns/list", sid);
            c.response(id, &json!({"data":[{"id":current,"status":status}]}))
                .unwrap();
            if current != turn || status != "inProgress" {
                assert!(c.out.is_empty());
            }
        }
        let join = take(&mut c, "thread/resume", sid);
        c.response(join, &t).unwrap();
        let b = c.bound.get_mut(sid).unwrap();
        assert_eq!(b.only_turn.as_deref(), Some(turn));
        b.since = now - REPLAY_TIMEOUT;
        c.advance().unwrap();
        take(&mut c, "thread/unsubscribe", sid);
        assert!(c.requests.is_empty());
    }

    #[test]
    fn resolved_or_ended_early_replays_cannot_enter_the_bridge() {
        let sid = "019ba001-0101-7011-8888-afaafbfcfdb3";
        let mut c = Connection {
            ready: true,
            ..Default::default()
        };
        let join = join(&mut c, sid);
        let msg = json!({"method":QUESTION,"id":"question-1","params":{
            "threadId":sid,"turnId":"turn","itemId":"ask","isBlocking":false,
            "questions":[{"id":"q","question":"选择？"}]}});
        c.receive(&msg).unwrap();
        c.receive(&msg).unwrap();
        assert_eq!(c.early(sid).unwrap().len(), 1);
        c.receive(&json!({"method":"serverRequest/resolved","params":{"threadId":sid,"requestId":"question-1"}})).unwrap();
        assert!(c.early(sid).unwrap().is_empty());
        c.response(join, &active(sid)).unwrap();
        c.receive(&msg).unwrap();
        assert!(c.requests.is_empty());
    }

    #[test]
    fn late_join_cleans_up_once_before_a_new_turn_on_the_same_thread() {
        let id = "019ba001-0101-7011-8888-afaafbfcfdfe";
        let other = "019ba001-0101-7011-8888-afaafbfcfdfa";
        let mut c = Connection {
            ready: true,
            ..Default::default()
        };
        let stale = join(&mut c, id);
        c.receive(&json!({"method":"turn/completed","params":{"threadId":id}}))
            .unwrap();
        c.forget(id);
        c.schedule(id);
        c.schedule(id);
        c.schedule(other);
        c.advance().unwrap();
        take(&mut c, "thread/read", other);
        assert!(c.out.is_empty());
        c.response(stale, &active(id)).unwrap();
        let leave = take(&mut c, "thread/unsubscribe", id);
        c.advance().unwrap();
        assert!(c.out.is_empty() && c.bound.is_empty());
        assert!(resume::Lease::claim(id).is_err());
        c.response(leave, &json!({"status":"unsubscribed"}))
            .unwrap();
        let fresh = join(&mut c, id);
        c.response(fresh, &active(id)).unwrap();
        c.response(stale, &active(id)).unwrap();
        assert!(c.bound.contains_key(id) && c.out.is_empty());
    }

    #[test]
    fn returning_a_subscription_sends_no_reply_and_blocks_replay_until_resolution() {
        let id = "019ba001-0101-7011-8888-afaafbfcfdfe";
        for (method, params) in [
            (
                "item/commandExecution/requestApproval",
                json!({"command":"echo hi","cwd":"/example"}),
            ),
            (
                "item/tool/requestUserInput",
                json!({"questions":[{"id":"q","question":"选择？"}]}),
            ),
        ] {
            let msg = json!({"id":17,"method":method,"params":params});
            let mut prompt = Prompt::parse(&msg, &HashMap::new()).unwrap();
            prompt.token = "original".into();
            let (tx, rx) = mpsc::channel();
            let mut c = Connection {
                ready: true,
                ..Default::default()
            };
            c.requests.push(Live {
                thread: id.into(),
                turn: "turn".into(),
                item: "item".into(),
                rpc: prompt.rpc.clone(),
                kind: kind(&msg),
                conn: bridge::Connection {
                    id: "test-only".into(),
                    rx,
                },
                state: Delivery::Pending(Box::new(prompt)),
            });
            let send = |req: &str| {
                tx.send(bridge::Action::ReturnNative {
                    request: req.into(),
                })
                .unwrap()
            };
            send("stale");
            c.advance().unwrap();
            assert!(matches!(c.requests[0].state, Delivery::Pending(_)));
            send("original");
            c.advance().unwrap();
            assert!(matches!(c.requests[0].state, Delivery::Returned));
            tx.send(bridge::Action::Approve {
                request: "original".into(),
                allow: true,
            })
            .unwrap();
            c.advance().unwrap();
            assert!(c.out.is_empty() && c.requests.len() == 1);
            c.receive(
                &json!({"method":"serverRequest/resolved","params":{"threadId":id,"requestId":17}}),
            )
            .unwrap();
            assert!(c.requests.is_empty() && c.out.is_empty());
        }
    }

    #[test]
    fn failed_late_join_releases_lease_and_cleared_retry_stays_cleared() {
        let id = "019ba001-0101-7011-8888-afaafbfcfdff";
        let mut c = Connection::default();
        let stale = join(&mut c, id);
        c.forget(id);
        c.schedule(id);
        c.forget(id);
        c.receive(&json!({"id":stale,"error":{"code":-1}})).unwrap();
        c.advance().unwrap();
        assert!(c.out.is_empty() && c.bound.is_empty() && c.calls.is_empty());
        assert!(resume::Lease::claim(id).is_ok());
    }
}
