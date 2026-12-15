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
            "done" | "running" => t["canReply"] == true && s(t, "relay") != "queued",
            _ => false,
        }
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
    if !can_write(t) || text.trim().is_empty() {
        return None;
    }
    if can_edit(t) || (s(t, "status") == "question" && choices(t).contains(&text)) {
        Some(json!({"op":"send","id":t["id"],"request":t["request"],"text":text}))
    } else {
        None
    }
}
pub fn disclosure(t: &Value) -> String {
    let mut out = format!(
        "{}   ·   {}   ·   {}\n{}\n\n{}",
        s(t, "agent"),
        s(t, "project"),
        s(t, "id"),
        s(t, "cwd"),
        s(t, "summary")
    );
    if !s(t, "replyHint").is_empty()
        && t["readonly"] == true
        && !s(t, "detail").contains(s(t, "replyHint"))
    {
        out.push_str(&format!("\n\n{}", s(t, "replyHint")));
    }
    let detail = s(t, "detail");
    if !detail.is_empty() && detail != s(t, "summary") {
        out.push_str("\n\n");
        out.push_str(detail)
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

/// Fixed positions are deliberate. A slow or unavailable adapter must not move the
/// other buttons underneath a pointer, or make the entire usage strip disappear.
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
    if s(v, "relay") == "queued" {
        return "已排队";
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
        0 => 338,
        rows => 95 + rows.min(4) as i32 * 103,
    }
}
