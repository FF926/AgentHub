//! Structured host interactions are a different capability from prompt delivery.
//! Only the current authenticated offer can open a question or grant an approval.
use super::*;

// Match the extension's key and opaque-token checks before building any
// human-readable text. Pretty-printing JSON would hide quoted field names.
pub(super) fn sensitive(v: &Value, depth: usize) -> bool {
    match v {
        Value::Array(a) => depth > 16 || a.iter().any(|x| sensitive(x, depth + 1)),
        Value::Object(obj) => {
            depth > 16
                || obj
                    .iter()
                    .any(|(key, child)| match key.to_ascii_lowercase().as_str() {
                        "sensitive" | "issecret" => !child.is_null() && child != false,
                        "authorization" | "cookie" | "token" | "secret" | "api_key" | "api-key"
                        | "apikey" | "password" | "passwd" | "access_token" | "refresh_token"
                        | "client_secret" | "accesstoken" | "refreshtoken" | "clientsecret"
                        | "accesskey" | "access_key" | "privatekey" | "private_key" => true,
                        _ => sensitive(child, depth + 1),
                    })
        }
        _ => false,
    }
}
fn token_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}
pub(super) fn plain(s: &str, max: usize) -> bool {
    let hidden = |c: char| {
        (c.is_control() && c != '\n')
            || matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')
    };
    if s.trim().is_empty() || s.encode_utf16().count() > max || s.chars().any(hidden) {
        return false;
    }
    let low = s.to_ascii_lowercase();
    let bytes = low.as_bytes();
    if bytes
        .split(|c| !token_byte(*c))
        .any(|part| part.len() >= 49)
    {
        return false;
    }
    if low.match_indices("sk-").any(|(i, _)| {
        (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
            && bytes
                .get(i + 3..i + 13)
                .is_some_and(|s| s.iter().copied().all(token_byte))
    }) {
        return false;
    }
    // Opaque host details sometimes contain a serialized JSON document or
    // key/value pairs inside command text rather than structured fields.
    let compact: String = low
        .chars()
        .filter(|c| !matches!(c, ' ' | '\n' | '"' | '\'' | '\\'))
        .collect();
    if [
        "token",
        "secret",
        "cookie",
        "authorization",
        "accesskey",
        "access_key",
        "privatekey",
        "private_key",
    ]
    .iter()
    .any(|key| {
        compact
            .match_indices(key)
            .any(|(i, _)| matches!(compact.as_bytes().get(i + key.len()), Some(b':' | b'=')))
    }) {
        return false;
    }
    ![
        "bearer ",
        "password",
        "passwd",
        "api_key",
        "api-key",
        "apikey",
        "access_token",
        "refresh_token",
        "client_secret",
        "private key-----",
        "ghp_",
        "github_pat_",
        "sk-proj-",
        "sk-ant-",
        "xoxb-",
        "密码",
        "验证码",
        "密钥",
        "私钥",
    ]
    .iter()
    .any(|v| low.contains(v))
}
pub(super) fn card(v: &Value) -> Option<Value> {
    let id = string(v, "id");
    let offer = v.get("offerId");
    let kind = string(v, "kind");
    let header = string(v, "questionHeader");
    let summary = string(v, "summary");
    let detail = string(v, "detail");
    let index = v["questionIndex"].as_u64().unwrap_or(1);
    let count = v["questionCount"].as_u64().unwrap_or(1);
    if offer.is_some_and(|v| {
        !v.as_str()
            .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    }) || sensitive(v, 0)
        || id.len() != 32
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
        || !matches!(kind, "approval" | "question")
        || (!header.is_empty() && !plain(header, 96))
        || !plain(summary, 512)
        || !plain(detail, 4096)
        || count > 4
        || index == 0
        || index > count
    {
        return None;
    }
    let mut labels = vec![];
    let mut descriptions = vec![];
    for (i, item) in v["options"].as_array().into_iter().flatten().enumerate() {
        let label = item.as_str()?;
        let description = v["optionDescriptions"][i].as_str().unwrap_or("");
        if i >= 8
            || !plain(label, 96)
            || label.trim() != label
            || label.contains('\n')
            || labels.contains(&label)
            || (!description.is_empty() && !plain(description, 1024))
        {
            return None;
        }
        labels.push(label);
        descriptions.push(description);
    }
    if kind == "approval" && (!labels.is_empty() || v["canText"] == true || count != 1)
        || kind == "question" && labels.is_empty() && v["canText"] != true
    {
        return None;
    }
    // The adapter supplies only the target. Protocol capabilities and any
    // deadline belong to the receiving channel, never to a plugin snapshot.
    let mut card = json!({"interactionId":id,"offerId":offer,"status":kind,"summary":summary,"detail":detail,
        "questionHeader":header,"questionIndex":index,"questionCount":count,
        "options":labels,"optionDescriptions":descriptions,"canText":kind=="question"&&v["canText"]==true,
        "canSkip":kind=="question"&&v["canSkip"]==true,"readonly":false,"canReply":false});
    if card["canSkip"] == true {
        card["skipHint"] = json!("全部跳过将拒绝本次提问。");
    }
    if kind == "approval" {
        let target = match v.get("approvalTarget") {
            Some(value) => value.as_str()?,
            None => summary, // older plugins have the full parameters in detail
        };
        if !plain(target, 4096) {
            return None;
        }
        let mut target = target.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some((end, _)) = target.char_indices().nth(95) {
            target.truncate(end);
            target.push('…');
        }
        card["approvalTarget"] = json!(target);
        if crate::bridge::explicit_high_risk(v) {
            card["highRisk"] = json!(true);
        }
    }
    Some(card)
}
pub(super) fn read(src: &Value, dest: &mut Value) {
    if let Some(valid) = card(&src["interaction"]) {
        dest["interaction"] = valid;
    } else if !src["interaction"].is_null() {
        dest["interactionState"] = json!("incompatible");
    } else if matches!(
        string(src, "interactionState"),
        "projectRestricted" | "unsupported" | "unavailable" | "waiting" | "incompatible"
    ) {
        dest["interactionState"] = src["interactionState"].clone();
    }
    if src["needsAttention"] == true
        || src["status"] == "needs_attention"
        || !src["interaction"].is_null()
    {
        dest["needsAttention"] = json!(true);
    }
}
fn waiting_hint(h: &Hub, live: &Value) -> &'static str {
    match string(live, "interactionState") {
        "incompatible" => "ZCode 正在等待确认。无法安全展示完整表单，请在原会话处理。",
        "waiting" => "ZCode 正在等待确认。正在获取表单，也可回原会话作答。",
        "projectRestricted" | "unsupported" | "" if !h.desktop.z_review => {
            "ZCode 正在等待确认。请回原会话作答。可在设置中启用「ZCode 本机问答」，重启 ZCode 后接收后续提问。"
        }
        "projectRestricted" => {
            "ZCode 正在等待确认。当前项目须通过本机钩子接收提问，本次未收到表单，请回原会话作答。"
        }
        _ => "ZCode 正在等待确认。尚未收到可应答的表单，请在原会话处理。",
    }
}
pub(super) fn remember(h: &mut Hub, id: &str) {
    if h.desktop.resolved.len() >= 512 {
        h.desktop.resolved.pop_front();
    }
    h.desktop.resolved.push_back(id.into());
}
fn blocked(h: &Hub, id: &str) -> bool {
    id.is_empty() || h.desktop.resolved.iter().any(|s| s == id)
}
fn offer<'a>(h: &'a Hub, id: &str) -> Option<&'a Value> {
    let key = h.items.get(id)?.key.as_deref()?;
    h.desktop
        .live_zcode(key)
        .filter(|s| s["needsAttention"] == true)
}
pub(super) fn decorate(h: &Hub, id: &str, row: &mut Value) -> bool {
    if row["relay"] != "desktop" || row["agent"] != ZC {
        return false;
    }
    let Some(live) = offer(h, id) else {
        return false;
    };
    let card = &live["interaction"];
    if card.is_null() {
        // A verified attention signal can arrive before the host publishes
        // the form. Keep it visible, without granting any decision capability.
        invalidate(row);
        row["status"] = json!("question");
        row["nativePending"] = json!(true);
        row["readonly"] = json!(true);
        row["summary"] = json!("ZCode 正在等待确认");
        row["replyHint"] = json!(waiting_hint(h, live));
        return true;
    }
    if h.desktop.pending(id) || blocked(h, string(card, "interactionId")) {
        invalidate(row);
        row["readonly"] = json!(true);
        row["replyHint"] = json!("本次交互已提交。请在 ZCode 确认进度。");
        return false;
    }
    let token = string(row, "request").to_owned();
    merge(row, card, token, false);
    row["relay"] = json!("interaction");
    row["replyHint"] = json!("");
    true
}
pub(super) fn answer(h: &Hub, id: &str, j: &Value) -> Result<Option<Value>, String> {
    let Some(live) = offer(h, id) else {
        return if j["op"] == "send" {
            Ok(None)
        } else {
            Err("此会话没有相应的待处理请求。".into())
        };
    };
    let c = &live["interaction"];
    let key = string(c, "interactionId");
    if blocked(h, key) {
        return Err("此问题已处理或需回原窗口确认。".into());
    }
    let mut response = json!({"interactionId":key});
    if let Some(offer) = c["offerId"].as_str() {
        response["offerId"] = json!(offer);
    }
    match (status(c), string(j, "op")) {
        ("approval", "approve") if j["allow"].is_boolean() => {
            response["allow"] = j["allow"].clone()
        }
        ("question", "skip") if c["canSkip"] == true => response["skip"] = json!(true),
        ("question", "send") => {
            let s = string(j, "text");
            if s.trim().is_empty()
                || s.len() > 32768
                || s.contains('\0')
                || (c["canText"] != true
                    && !c["options"]
                        .as_array()
                        .is_some_and(|v| v.contains(&j["text"])))
            {
                return Err("请选择有效选项或填写允许的回答。".into());
            }
            response["text"] = json!(s);
        }
        _ => return Err("此操作不匹配当前请求。".into()),
    }
    Ok(Some(response))
}
pub(super) fn still_current(p: &Peer, j: &Job) -> bool {
    if j.agent != ZC || j.read.is_some() {
        return true;
    }
    let Some(s) = p.sessions.get(&j.sid) else {
        return false;
    };
    if let Some(a) = &j.answer {
        s["interaction"]["interactionId"] == a["interactionId"]
            && s["interaction"]["offerId"] == a["offerId"]
    } else {
        s["needsAttention"] != true
    }
}
