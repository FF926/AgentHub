//! A local stdio MCP tool. Its answer goes only to the tools/call request
//! which is still waiting on this pipe, never via agentapi or a chat prompt.
//! Antigravity's MCP transport doesn't supply a reliable conversation ID.
//! Do not use a model-supplied session, project name or path to route it.
use super::{nonce, review::plain, review_installed};
use crate::bridge::{self, Action};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{self, BufRead, Read, Write},
    sync::{Arc, LazyLock, Mutex},
    thread,
    time::{Duration, Instant},
};

const NAME: &str = "agenthub_ask";
const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const LIMIT: u64 = 256 * 1024;
const WAIT: Duration = Duration::from_secs(75);
const MAX_PENDING: usize = 4;

fn tool() -> Value {
    json!({
        "name":NAME,
        "description":"Ask the user one non-sensitive question in the AgentHub desktop overlay. Only the original tool call receives the answer. Do not use for credentials, permission grants, or tool approval. If skipped, unavailable, or timed out, never infer consent.",
        "inputSchema":{"type":"object","required":["question"],"additionalProperties":false,"properties":{
            "question":{"type":"string","minLength":1,"maxLength":320},
            "header":{"type":"string","minLength":1,"maxLength":64},
            "options":{"type":"array","maxItems":8,"items":{"type":"object","required":["label"],"additionalProperties":false,"properties":{
                "label":{"type":"string","minLength":1,"maxLength":96},
                "description":{"type":"string","maxLength":300}
            }}}
        }}
    })
}
fn card(args: &Value) -> Option<Value> {
    let obj = args.as_object()?;
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "question" | "header" | "options"))
    {
        return None;
    }
    let prompt = obj.get("question")?.as_str().filter(|s| plain(s, 320))?;
    let header = match obj.get("header") {
        Some(h) => h.as_str().filter(|s| plain(s, 64))?,
        None => "反重力问答",
    };
    let mut labels = Vec::new();
    let mut descriptions = Vec::new();
    if let Some(options) = obj.get("options") {
        let list = options.as_array()?;
        if list.len() > 8 {
            return None;
        }
        for item in list {
            if item
                .as_object()?
                .keys()
                .any(|k| !matches!(k.as_str(), "label" | "description"))
            {
                return None;
            }
            let label = item["label"]
                .as_str()
                .filter(|s| plain(s, 96) && *s == s.trim())?;
            if labels.contains(&label) {
                return None;
            }
            labels.push(label);
            let note = match item.get("description") {
                Some(d) => d.as_str().filter(|s| s.is_empty() || plain(s, 300))?,
                None => "",
            };
            descriptions.push(note);
        }
    }
    Some(json!({
      "liveHook":true,"watchBound":true,"questionHeader":header,"status":"question","summary":prompt,
      "detail":"本次回答仅直接返回正在等待的 agenthub_ask 调用。请勿填写密钥或验证码。",
      "canText":true,"canSkip":true,"options":labels,"optionDescriptions":descriptions,
      "questionIndex":1,"questionCount":1
    }))
}

// Cancellation, including an EOF racing the request itself, is scoped to an
// internal random per-call ID. Clients cannot cancel another process's card.
struct Slot {
    id: Option<String>,
    start: Instant,
}
static CALLS: LazyLock<Mutex<HashMap<String, Slot>>> = LazyLock::new(Mutex::default);
fn reserve(ticket: &str, id: Option<&str>) -> bool {
    let Ok(mut slots) = CALLS.lock() else {
        return false;
    };
    slots.retain(|_, entry| entry.start.elapsed() < Duration::from_secs(100));
    if let Some(entry) = slots.get_mut(ticket) {
        if id.is_none() {
            if let Some(key) = entry.id.take() {
                drop(slots);
                bridge::closed(&key);
            }
        }
        return false;
    }
    if slots.len() >= 256 {
        return false;
    }
    slots.insert(
        ticket.into(),
        Slot {
            id: id.map(str::to_owned),
            start: Instant::now(),
        },
    );
    id.is_some()
}

pub fn ask(event: Value) -> Value {
    answer(&event).unwrap_or_else(|| json!({"status":"unavailable"}))
}
fn answer(event: &Value) -> Option<Value> {
    let ticket = event["ticket"]
        .as_str()
        .filter(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))?;
    if event["cancel"] == true {
        reserve(ticket, None);
        return None;
    }
    let mut initial = card(&event["arguments"])?;
    if !review_installed() {
        return None;
    }
    // A dedicated connection has no writable desktop source or replay route.
    let until = Instant::now() + WAIT;
    initial["deadlineMs"] = json!(bridge::deadline_ms(WAIT));
    let (conn, expected) = bridge::connect("Antigravity", "", "agenthub_ask · MCP", initial);
    if expected.is_empty() {
        return None;
    }
    let action = if reserve(ticket, Some(&conn.id)) {
        let received = conn
            .rx
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .ok();
        let current = CALLS
            .lock()
            .ok()
            .and_then(|mut slots| slots.get_mut(ticket)?.id.take());
        received.filter(|_| {
            current.as_ref() == Some(&conn.id)
                && bridge::can_receive()
                && review_installed()
                && Instant::now() < until
        })
    } else {
        None
    };
    let result = match action {
        Some(Action::Send { text, request })
            if request == expected && !text.trim().is_empty() && !text.contains('\0') =>
        {
            Some(json!({"status":"answered","answer":text}))
        }
        Some(Action::Skip { request }) if request == expected => Some(json!({"status":"skipped"})),
        _ => None,
    };
    // A completed tool has no independent chat history. Do not litter the
    // session list with one terminal row per tool call.
    bridge::closed(&conn.id);
    result
}

fn output(response: Value) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{response}");
    let _ = out.flush();
}
fn ok(id: &Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}
fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn tool_result(id: &Value, reply: &Value) -> Value {
    let failed = !matches!(reply["status"].as_str(), Some("answered" | "skipped"));
    let text = if failed {
        "No user answer. AgentHub is unavailable, the call was cancelled, or it timed out. Do not infer consent.".into()
    } else {
        reply.to_string()
    };
    ok(
        id,
        json!({"content":[{"type":"text","text":text}],"isError":failed}),
    )
}

type Pending = Arc<Mutex<HashMap<Value, String>>>;
fn cancel(ticket: String) {
    let _ = crate::ipc::call(
        json!({"provider":"agenthub-ask","event":{"ticket":ticket,"cancel":true}}),
    );
}
fn launch(pending: &Pending, id: &Value, args: &Value) -> Option<Value> {
    let ticket = nonce().ok()?;
    let mut queue = pending.lock().ok()?;
    if queue.len() >= MAX_PENDING || queue.contains_key(id) {
        return None;
    }
    queue.insert(id.clone(), ticket.clone());
    drop(queue);
    let (calls, key, arguments) = (pending.clone(), id.clone(), args.clone());
    if thread::Builder::new()
        .name("ask-mcp".into())
        .spawn(move || {
            let reply = crate::ipc::call(
                json!({"provider":"agenthub-ask","event":{"ticket":ticket,"arguments":arguments}}),
            )
            .unwrap_or(Value::Null);
            if let Ok(mut active) = calls.lock() {
                if active.get(&key) == Some(&ticket) {
                    active.remove(&key);
                    output(tool_result(&key, &reply));
                }
            }
        })
        .is_err()
    {
        pending.lock().ok()?.remove(id);
        return None;
    }
    Some(Value::Null)
}
fn handle(request: Value, legacy: &mut bool, pending: &Pending) -> Option<Value> {
    let id = &request["id"];
    let method = request["method"].as_str().unwrap_or_default();
    let params = &request["params"];
    let valid_id = id.is_i64() || id.is_u64() || id.as_str().is_some_and(|s| s.len() <= 256);
    if request["jsonrpc"] != "2.0"
        || method.is_empty()
        || (request.get("id").is_some() && !valid_id)
    {
        return Some(error(&Value::Null, -32600, "Invalid Request"));
    }
    if request.get("id").is_none() {
        if method == "notifications/cancelled" {
            let ticket = pending.lock().ok()?.remove(&params["requestId"]);
            if let Some(ticket) = ticket {
                cancel(ticket);
            }
        }
        return None;
    }
    let info = json!({"name":"agenthub","version":env!("CARGO_PKG_VERSION")});
    let version = &params["_meta"]["io.modelcontextprotocol/protocolVersion"];
    if method == "initialize" {
        let requested = params["protocolVersion"].as_str().unwrap_or_default();
        *legacy = true;
        return Some(ok(
            id,
            json!({"protocolVersion":if LEGACY.contains(&requested){requested}else{LEGACY[0]},
            "capabilities":{"tools":{}},"serverInfo":info}),
        ));
    }
    if !version.is_null() && version != MODERN {
        let mut e = error(id, -32022, "Unsupported protocol version");
        e["error"]["data"] = json!({"supported":[MODERN],"requested":version});
        return Some(e);
    }
    if method == "server/discover" {
        return Some(ok(
            id,
            json!({"supportedVersions":[MODERN],"capabilities":{"tools":{}},
            "_meta":{"io.modelcontextprotocol/serverInfo":info}}),
        ));
    }
    if !*legacy && version != MODERN && method != "ping" {
        return Some(error(id, -32600, "MCP initialization required"));
    }
    match method {
        "ping" => Some(ok(id, json!({}))),
        "tools/list" => Some(ok(id, json!({"tools":[tool()]}))),
        "tools/call" if params["name"] == NAME && card(&params["arguments"]).is_some() => {
            if launch(pending, id, &params["arguments"]).is_some() {
                None
            } else {
                Some(error(
                    id,
                    -32603,
                    "Too many outstanding calls or repeated request ID",
                ))
            }
        }
        "tools/call" => Some(error(
            id,
            -32602,
            "Expected a non-sensitive question with optional labelled choices",
        )),
        _ => Some(error(id, -32601, "Method not found")),
    }
}

pub fn mcp() {
    if std::env::var("AGENTHUB_ASK").as_deref() != Ok("v1") {
        return;
    }
    let mut input = io::stdin().lock();
    let mut legacy = false;
    let pending = Pending::default();
    loop {
        let mut line = Vec::new();
        match input.by_ref().take(LIMIT + 1).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(n) if n > LIMIT as usize => break,
            _ => {}
        }
        match serde_json::from_slice(&line) {
            Ok(request) => {
                if let Some(response) = handle(request, &mut legacy, &pending) {
                    output(response)
                }
            }
            Err(_) => output(error(&Value::Null, -32700, "Parse error")),
        }
    }
    let tickets = pending
        .lock()
        .map(|mut calls| calls.drain().map(|(_, t)| t).collect::<Vec<_>>())
        .unwrap_or_default();
    for ticket in tickets {
        cancel(ticket);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_and_modern_handshakes_and_validation() {
        let mut legacy = false;
        let q = Pending::default();
        let mut run = |method: &str, params: Value| {
            handle(
                json!({"jsonrpc":"2.0","id":44,"method":method,"params":params}),
                &mut legacy,
                &q,
            )
            .unwrap()
        };
        assert_eq!(
            run("server/discover", json!({}))["result"]["supportedVersions"][0],
            MODERN
        );
        assert_eq!(
            run(
                "tools/list",
                json!({"_meta":{"io.modelcontextprotocol/protocolVersion":MODERN}})
            )["result"]["tools"][0]["name"],
            NAME
        );
        assert_eq!(run("tools/list", json!({}))["error"]["code"], -32600);
        assert_eq!(
            run("initialize", json!({"protocolVersion":"2025-03-26"}))["result"]["protocolVersion"],
            "2025-03-26"
        );
        assert_eq!(
            run("tools/list", json!({}))["result"]["tools"][0]["name"],
            NAME
        );
        assert_eq!(
            run(
                "tools/call",
                json!({"name":NAME,"arguments":{"question":"输入密码"}})
            )["error"]["code"],
            -32602
        );
        assert!(q.lock().unwrap().is_empty());
    }
    #[test]
    fn no_ambiguous_labels_or_supplied_routes() {
        let args = json!({"question":"请选择","options":[{"label":"保留","description":"不变"},{"label":"编辑"}]});
        let v = card(&args).unwrap();
        assert_eq!(v["options"][0], "保留");
        assert_eq!(v["optionDescriptions"][0], "不变");
        for bad in [
            json!({"question":"请选择","options":[{"label":"A"},{"label":"A"}]}),
            json!({"question":"test","sessionId":"a"}),
            json!({"question":"test","command":"ls"}),
            json!({"question":"secret key?"}),
            json!({"question":"test","options":[{"label":"  "}]}),
        ] {
            assert!(card(&bad).is_none());
        }
        assert!(tool_result(&json!(1), &Value::Null)["result"]["isError"] == true);
    }
}
