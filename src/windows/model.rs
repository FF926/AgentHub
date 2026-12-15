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
            "done" => t["canReply"] == true,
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
