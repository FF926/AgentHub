//! Pure presentation policy. No OS handles or assumptions about provider order.
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub id: String,
    pub request: String,
}

pub fn s<'a>(t: &'a Value, key: &str) -> &'a str {
    t[key].as_str().unwrap_or("")
}
pub fn n(t: &Value, key: &str) -> u64 {
    t[key].as_u64().unwrap_or(0)
}
pub fn sessions(snapshot: &Value) -> &[Value] {
    snapshot["sessions"].as_array().map_or(&[], Vec::as_slice)
}
pub fn choices(t: &Value) -> Vec<&str> {
    t["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}
pub fn target(t: &Value) -> Target {
    Target {
        id: s(t, "id").into(),
        request: s(t, "request").into(),
    }
}
pub fn resolve<'a>(snapshot: &'a Value, key: &Target) -> Option<&'a Value> {
    sessions(snapshot)
        .iter()
        .find(|t| s(t, "id") == key.id && s(t, "request") == key.request)
}
pub fn pending(t: &Value) -> bool {
    matches!(s(t, "status"), "question" | "approval")
}
pub fn can_write(t: &Value) -> bool {
    t["readonly"] == false && !s(t, "request").is_empty() && !s(t, "id").is_empty()
}
pub fn can_edit(t: &Value) -> bool {
    can_write(t)
        && match s(t, "status") {
            "question" => t["canText"] == true,
            "done" | "running" => {
                t["canReply"] == true
                    && match s(t, "relay") {
                        "queued" | "sending" | "verify" | "verifying" | "delivered" => false,
                        "enqueue" => t["verified"] == true && t["agent"] == "Codex",
                        _ => true,
                    }
            }
            _ => false,
        }
}
// Capability to write into a local draft is distinct from permission to transmit.
pub fn can_draft(t: &Value) -> bool {
    can_edit(t) || (s(t, "agent") == "Codex" && matches!(s(t, "relay"), "verify" | "verifying"))
}

pub fn verify_command(t: &Value) -> Option<Value> {
    if s(t, "agent") != "Codex"
        || !matches!(s(t, "relay"), "verify" | "resume" | "queue")
        || s(t, "request").is_empty()
        || s(t, "id").is_empty()
        || t["verified"] == true
    {
        return None;
    }
    Some(json!({"op":"verifyThread","id":t["id"],"request":t["request"]}))
}

// An observed thread may get a fresh request nonce between verification and
// its reply. Transfer *only* the draft, never a previous send/approval.
pub fn follows_thread(a: &Value, b: &Value) -> bool {
    let eligible = |t: &Value| {
        matches!(
            s(t, "relay"),
            "verify" | "verifying" | "enqueue" | "queue" | "resume" | "sending" | "delivered"
        )
    };
    fn turn(t: &Value) -> &str {
        ["verifiedTurn", "turnId"]
            .into_iter()
            .map(|key| s(t, key))
            .find(|id| !id.is_empty())
            .unwrap_or("")
    }
    let (old_turn, new_turn) = (turn(a), turn(b));
    // A submission may race the log watcher. If a new turn appears before
    // the receipt, never present the previous text as a new, sendable draft.
    let same_turn = old_turn.is_empty() || new_turn.is_empty() || old_turn == new_turn;
    let awaiting_receipt = s(a, "relay") == "sending";
    eligible(a)
        && eligible(b)
        && same_turn
        && (!awaiting_receipt || matches!(s(b, "relay"), "verify" | "delivered" | "sending"))
        && !pending(a)
        && !pending(b)
        && ["id", "agent", "sourceId", "cwd"]
            .iter()
            .all(|key| !s(a, key).is_empty() && s(a, key) == s(b, key))
}

pub fn project_agent(t: &Value) -> Option<&'static str> {
    if s(t, "cwd").is_empty()
        || pending(t)
        || matches!(s(t, "relay"), "sending" | "queued" | "delivered")
    {
        return None;
    }
    AGENTS.into_iter().find(|&name| s(t, "agent") == name)
}

pub fn filtered(snapshot: &Value, tab: u8) -> Vec<&Value> {
    let mut rows: Vec<_> = sessions(snapshot)
        .iter()
        .filter(|t| match tab {
            1 => pending(t),
            2 => s(t, "status") == "running",
            _ => true,
        })
        .collect();
    rows.sort_by_key(|t| match s(t, "status") {
        "approval" | "question" => 0,
        "running" => 1,
        _ => 2,
    });
    rows
}
pub fn submitted(t: &Value, text: &str) -> Option<Value> {
    if !can_write(t)
        || text.trim().is_empty()
        || matches!(
            s(t, "relay"),
            "verify" | "verifying" | "sending" | "delivered"
        )
    {
        return None;
    }
    if can_edit(t) || (s(t, "status") == "question" && choices(t).contains(&text)) {
        Some(json!({"op":"send","id":t["id"],"request":t["request"],"text":text}))
    } else {
        None
    }
}
pub fn disclosure(t: &Value) -> String {
    // Identity, route and project live in the header and composer. Keep the
    // complete request text here, in particular approval arguments and options.
    let mut out = String::new();
    let (user, assistant) = (s(t, "lastUser"), s(t, "lastAssistant"));
    if !pending(t) && (!user.is_empty() || !assistant.is_empty()) {
        if !user.is_empty() {
            out.push_str(&format!("你   {user}"));
        }
        if !assistant.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&format!("{}   {assistant}", s(t, "agent")));
        }
    } else {
        if pending(t) && !s(t, "cwd").is_empty() {
            out.push_str(s(t, "cwd"));
            out.push_str("\n\n");
        }
        out.push_str(s(t, "summary"));
        let detail = s(t, "detail");
        if !detail.is_empty()
            && detail != out
            && detail != s(t, "summary")
            && (pending(t) || s(t, "replyHint").is_empty() || !detail.contains(s(t, "replyHint")))
        {
            out.push_str("\n\n");
            out.push_str(detail);
        }
    }
    for (i, x) in choices(t).iter().enumerate() {
        out.push_str(&format!("\n\n{}. {}", i + 1, x));
    }
    // Win32 EDIT expects CRLF and terminates at NUL. Make embedded NUL visible.
    out.replace('\0', "␀")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n")
}

pub const AGENTS: [&str; 4] = ["Codex", "Claude Code", "ZCode", "Antigravity"];

/// Lookup is by provider identity, even if backend discovery order changes.
pub fn provider<'a>(snapshot: &'a Value, agent: &str) -> &'a Value {
    snapshot["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|v| s(v, "agent") == agent)
        .unwrap_or(&Value::Null)
}

pub fn default_agent(snapshot: &Value) -> &'static str {
    AGENTS
        .into_iter()
        .find(|agent| provider(snapshot, agent)["canStart"] == true)
        .unwrap_or(AGENTS[0])
}

pub fn start_command(snapshot: &Value, agent: &str, dir: &str, text: &str) -> Option<Value> {
    if snapshot["demo"] == true
        || !AGENTS.contains(&agent)
        || provider(snapshot, agent)["canStart"] != true
        || dir.trim().is_empty()
        || text.trim().is_empty()
    {
        return None;
    }
    Some(json!({"op":"start", "agent":agent, "cwd":dir, "text":text}))
}

pub fn remaining(v: &Value, weekly: bool, now: u64) -> Option<i32> {
    let (key, deadline) = if weekly {
        ("weekly", "weeklyResetAt")
    } else {
        ("quota", "resetAt")
    };
    let until = n(v, deadline);
    if until != 0 && until <= now {
        return None;
    }
    v[key]
        .as_f64()
        .filter(|q| (0.0..=100.0).contains(q))
        .map(|v| v.floor() as i32)
}

pub fn cost(v: &Value) -> Option<String> {
    let value = v["costUsd"]
        .as_f64()
        .filter(|c| c.is_finite() && *c >= 0.0)?;
    Some(if value > 0. && value < 0.01 {
        "<$0.01".to_owned()
    } else {
        format!("${value:.2}")
    })
}

pub fn card_action(v: &Value) -> &'static str {
    match s(v, "relay") {
        "queued" => return "已排队",
        "verify" => return "连接会话",
        "verifying" => return "连接中",
        "enqueue" => return "发送消息",
        "sending" => return "发送中",
        "delivered" => return "已提交",
        _ => {}
    }
    if v["readonly"] == true {
        return "查看详情";
    }
    match s(v, "status") {
        "approval" => "查看请求",
        "question" => "回答问题",
        "running" if can_edit(v) && v["relay"] == "queue" => "排队回复",
        "running" if can_edit(v) => "追加指令",
        "done" if can_edit(v) => "继续对话",
        _ => "查看详情",
    }
}

pub fn cancel_queue(v: &Value) -> Option<Value> {
    if s(v, "relay") == "queued" && !s(v, "request").is_empty() && !s(v, "id").is_empty() {
        Some(json!({"op":"cancelQueue","id":v["id"],"request":v["request"]}))
    } else {
        None
    }
}

/// The final page is allowed to collapse too, but empty states have room for onboarding.
pub fn panel_height(count: usize, offset: usize) -> i32 {
    match count.saturating_sub(offset) {
        0 => 292,
        rows => 94 + rows.min(4) as i32 * 76,
    }
}

/// Show the most useful valid window instead of an empty short-window label.
pub fn pill_value(v: &Value, now: u64) -> String {
    if let Some(q) = remaining(v, false, now) {
        return format!("{q}%");
    }
    if let Some(q) = remaining(v, true, now) {
        return format!("周 {q}%");
    }
    if let Some(c) = cost(v) {
        return c;
    }
    String::new()
}

pub fn strip_agents(snapshot: &Value, now: u64) -> Vec<&'static str> {
    let list: Vec<_> = AGENTS
        .into_iter()
        .filter(|&a| {
            let v = provider(snapshot, a);
            v["detected"] == true
                || v["canStart"] == true
                || n(v, "sessions") > 0
                || !pill_value(v, now).is_empty()
        })
        .collect();
    if list.is_empty() {
        AGENTS.to_vec()
    } else {
        list
    }
}
