//! Subscribe to the *running* Codex app-server, never a second stdio instance.
//! A local log can identify a conversation but cannot authorize a reply.
//! Pending server requests are replayed only after rejoining a loaded thread.
//! See openai/codex, app-server/src/request_processors/thread_replay_tests.rs.
mod local;
mod permission;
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
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

static EPOCH: AtomicU64 = AtomicU64::new(0);
const BOUND: usize = 32;
const RETRY: Duration = Duration::from_secs(12);
fn enabled(epoch: u64) -> bool {
    epoch & 1 == 1 && EPOCH.load(Ordering::Acquire) == epoch
}
fn identifier(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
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
    EPOCH.store(epoch, Ordering::Release);
    if on {
        let _ = thread::Builder::new()
            .name("codex-live".into())
            .spawn(move || {
                while enabled(epoch) {
                    if let Some(io) = local::Socket::open() {
                        let _ = serve(&io, epoch);
                    }
                    if enabled(epoch) {
                        thread::sleep(RETRY)
                    }
                }
            });
    }
}

fn serve(io: &local::Socket, epoch: u64) -> Option<()> {
    let wire::Frame::Ready = io.rx.recv_timeout(Duration::from_secs(6)).ok()? else {
        return None;
    };
    let mut connection = Connection::default();
    connection.call(Call::Hello)?;
    while enabled(epoch) {
        while let Some(msg) = connection.out.pop_front() {
            if !enabled(epoch) {
                return None;
            }
            io.send(msg)?;
        }
        let delay = if connection.requests.is_empty() {
            Duration::from_secs(1)
        } else {
            Duration::from_millis(70)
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
        connection.advance()?;
    }
    None
}

enum Call {
    Hello,
    Loaded(Option<String>),
    Read(String),
    Join(String, String, resume::Lease),
}

struct Bound {
    cwd: String,
    _lease: resume::Lease,
    changes: HashMap<(String, String), String>,
}

struct Live {
    thread: String,
    turn: String,
    item: String,
    prompt: Prompt,
    conn: bridge::Connection,
    sent: Option<Instant>,
}

impl Drop for Live {
    fn drop(&mut self) {
        bridge::closed(&self.conn.id)
    }
}

#[derive(Default)]
struct Connection {
    serial: u64,
    ready: bool,
    pages: usize,
    calls: HashMap<u64, (Instant, Call)>,
    inspect: VecDeque<String>,
    bound: HashMap<String, Bound>,
    requests: Vec<Live>,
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
    fn call(&mut self, call: Call) -> Option<()> {
        let (name, params) = match &call {
            Call::Hello => (
                "initialize",
                json!({"clientInfo":{"name":"agenthub_live","title":"AgentHub","version":env!("CARGO_PKG_VERSION")},
                "capabilities":{"experimentalApi":true,"requiredHumanApproval":true,
                "optOutNotificationMethods":["item/agentMessage/delta","item/reasoning/textDelta","item/reasoning/summaryTextDelta","item/commandExecution/outputDelta"]}}),
            ),
            Call::Loaded(cursor) => ("thread/loaded/list", json!({"limit":64,"cursor":cursor})),
            Call::Read(sid) => ("thread/read", json!({"threadId":sid,"includeTurns":false})),
            Call::Join(sid, _, _) => ("thread/resume", json!({"threadId":sid,"excludeTurns":true})),
        };
        self.serial += 1;
        self.out
            .push_back(json!({"id":self.serial,"method":name,"params":params}));
        self.calls.insert(self.serial, (Instant::now(), call));
        Some(())
    }
    fn schedule(&mut self, sid: &str) {
        if is_thread_id(sid)
            && self.inspect.len() < 256
            && !self.bound.contains_key(sid)
            && !self.inspect.iter().any(|k| k == sid)
            && !self
                .calls
                .values()
                .any(|(_, c)| matches!(c,Call::Read(id)|Call::Join(id,..) if id==sid))
        {
            self.inspect.push_back(sid.into());
        }
    }
    fn forget(&mut self, sid: &str) {
        self.requests.retain(|r| r.thread != sid);
        self.inspect.retain(|k| k != sid);
        self.calls
            .retain(|_, (_, c)| !matches!(c,Call::Read(id)|Call::Join(id,..) if id==sid));
        if self.bound.remove(sid).is_some() {
            self.serial += 1;
            self.out.push_back(
                json!({"id":self.serial,"method":"thread/unsubscribe","params":{"threadId":sid}}),
            );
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
        while self.calls.len() < 6 {
            let Some(id) = self.inspect.pop_front() else {
                break;
            };
            self.call(Call::Read(id))?;
        }
        for r in &mut self.requests {
            if let Some(at) = r.sent {
                if at.elapsed() > Duration::from_secs(25) {
                    return None;
                }
                continue;
            }
            let action = match r.conn.rx.try_recv() {
                Ok(v) => v,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(_) => return None,
            };
            match r.prompt.answer(&action)? {
                Step::Next => {
                    r.prompt.token = bridge::update(&r.conn.id, r.prompt.card.clone());
                    if r.prompt.token.is_empty() {
                        return None;
                    }
                }
                Step::Reply(v) => {
                    self.out.push_back(v);
                    r.sent = Some(Instant::now());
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
                self.call(Call::Loaded(None))?;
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
                    self.call(Call::Loaded(Some(cursor.into())))?;
                }
            }
            Call::Read(sid) => {
                let t = &result["thread"];
                if eligible(t, &sid) && self.bound.len() < BOUND {
                    if let Ok(lease) = resume::Lease::claim(&sid) {
                        self.call(Call::Join(sid, t["cwd"].as_str()?.into(), lease))?;
                    }
                }
            }
            Call::Join(sid, cwd, lease) => {
                let thread = &result["thread"];
                if !eligible(thread, &sid)
                    || thread["cwd"] != cwd
                    || (!result["cwd"].is_null() && result["cwd"] != cwd)
                {
                    self.serial += 1;
                    self.out.push_back(json!({"id":self.serial,"method":"thread/unsubscribe","params":{"threadId":sid}}));
                    return Some(());
                }
                self.bound.insert(
                    sid,
                    Bound {
                        cwd,
                        _lease: lease,
                        changes: HashMap::new(),
                    },
                );
            }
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
        match method {
            "thread/status/changed" if waiting(&p["status"]) => self.schedule(sid),
            "thread/status/changed" | "thread/closed" | "turn/completed" => self.forget(sid),
            "serverRequest/resolved" => self
                .requests
                .retain(|r| r.thread != sid || r.prompt.rpc != p["requestId"]),
            "item/started" | "item/completed" => {
                if let (Some(bound), Some(turn), Some(item)) = (
                    self.bound.get_mut(sid),
                    p["turnId"].as_str(),
                    p["item"]["id"].as_str(),
                ) {
                    let key = (turn.into(), item.into());
                    if method == "item/completed" {
                        bound.changes.remove(&key);
                        self.requests
                            .retain(|r| r.thread != sid || r.turn != turn || r.item != item);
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
            }
            _ => {}
        }
        Some(())
    }

    fn request(&mut self, msg: &Value, sid: &str) {
        let Some(bound) = self.bound.get(sid) else {
            return;
        };
        let p = &msg["params"];
        let (Some(turn), Some(item)) = (p["turnId"].as_str(), p["itemId"].as_str()) else {
            return;
        };
        if !identifier(turn)
            || !identifier(item)
            || self.requests.len() >= BOUND
            || self.requests.iter().any(|r| {
                r.prompt.rpc == msg["id"] || (r.thread == sid && r.turn == turn && r.item == item)
            })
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
            prompt,
            conn,
            sent: None,
        });
    }
}
