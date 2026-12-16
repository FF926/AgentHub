//! Synchronous Claude Code hooks. Every request owns its receiver and token.
//! A fall-through response is {}. It never grants a permission or changes a rule.
pub(crate) mod questions;
use crate::bridge::{self, Action};
use questions::Form;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const DEADLINE: Duration = Duration::from_secs(75);
const DETAIL_LIMIT: usize = 4096;

struct Card<'a> {
    event: &'a str,
    input: &'a Value,
    session: &'a str,
    cwd: &'a str,
    summary: String,
    detail: String,
    target: Option<String>,
    status: &'static str,
    form: Option<Form<'a>>,
}

fn invisible(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn plain(s: &str, max: usize) -> bool {
    !s.trim().is_empty()
        && !s.chars().any(|c| c.is_control() || invisible(c))
        && s.chars().count() <= max
}

// If an operation cannot be fully and legibly displayed, leave it to Claude.
// This heuristic does not promise detection of arbitrary secrets.
fn displayable(s: &str) -> bool {
    if s.len() > DETAIL_LIMIT * 4
        || s.chars()
            .any(|c| invisible(c) || c.is_control() && c != '\n')
    {
        return false;
    }
    let low = s.to_ascii_lowercase();
    // Match "sk-" at the start of a token, not inside paths such as "task-123".
    if low
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .any(|token| token.starts_with("sk-"))
    {
        return false;
    }
    ![
        "api_key",
        "apikey",
        "api-key",
        "access_token",
        "auth_token",
        "bearer ",
        "authorization",
        "password",
        "passwd",
        "private key",
        "secret",
        "ghp_",
        "github_pat_",
        "xoxb-",
        "token=",
        "token:",
        "cookie:",
        ".env",
        "id_rsa",
        "id_ed25519",
        "credentials.json",
    ]
    .iter()
    .any(|pattern| low.contains(pattern))
}

// Shared by all native permission adapters. Never truncate the proposed action.
// Use UTF-16 to fit both the core bound and the Windows controls.
pub(crate) fn approval_detail(s: &str) -> bool {
    if s.trim().is_empty() || !displayable(s) || s.encode_utf16().count() > DETAIL_LIMIT {
        return false;
    }
    // Catch obvious credentials even when embedded in serialized arguments.
    let compact: String = s
        .chars()
        .filter(|c| !matches!(c, ' ' | '\n' | '"' | '\'' | '\\' | '_' | '-'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    ![
        "token:",
        "token=",
        "apitoken",
        "accesstoken",
        "cookie:",
        "cookie=",
        "accesskey",
        "sensitive:true",
        "privatekey",
        "密码",
        "口令",
        "密钥",
        "私钥",
        "验证码",
    ]
    .iter()
    .any(|key| compact.contains(key))
}

// Only this one-line summary may abbreviate a long object. The complete,
// validated operation must always accompany it in detail.
pub(crate) fn approval_target(operation: &str, object: &str) -> String {
    let mut out = format!("{operation} · ");
    let mut length = out.encode_utf16().count();
    for ch in object.trim().chars() {
        length += ch.len_utf16();
        if ch.is_control() || invisible(ch) || length >= 120 {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn valid_tool(tool: &str, params: &Value) -> bool {
    let Some(obj) = params.as_object() else {
        return false;
    };
    let has = |name: &str| {
        obj.get(name)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
    };
    match tool {
        "Read" => has("file_path"),
        "Write" => has("file_path") && params["content"].is_string(),
        "Edit" => {
            has("file_path") && params["old_string"].is_string() && params["new_string"].is_string()
        }
        "Bash" | "PowerShell" => has("command"),
        _ => false,
    }
}

impl<'a> Card<'a> {
    fn parse(data: &'a Value) -> Option<Self> {
        if crate::observe::children::claude(data) {
            return None;
        }
        let event = data["hook_event_name"].as_str()?;
        let cwd = data["cwd"].as_str()?;
        let session = data["session_id"].as_str()?;
        if !plain(cwd, 1024)
            || session.is_empty()
            || session.len() > 128
            || !session
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return None;
        }
        let mut card = Self {
            event,
            input: &data["tool_input"],
            session,
            cwd,
            summary: String::new(),
            detail: format!("Claude Code · {session}\n工作目录  {cwd}"),
            target: None,
            status: "done",
            form: None,
        };
        match event {
            "Stop" => card.summary = "本轮已结束，回到 Claude Code 查看结果".into(),
            "StopFailure" => {
                card.status = "error";
                card.summary = "本轮因错误停止，请在 Claude Code 查看原因".into();
            }
            "Notification" => {
                card.status = "stale";
                card.summary = match data["notification_type"].as_str() {
                    Some("idle_prompt") => "Claude Code 正在等待输入",
                    Some("permission_prompt") => "请在 Claude Code 确认权限请求",
                    Some("elicitation_dialog") => "Claude Code 需要补充信息",
                    _ => "Claude Code 有一条新通知",
                }
                .into();
            }
            "PreToolUse" | "PermissionRequest" => {
                let tool = data["tool_name"].as_str()?;
                // Prevent a custom MCP tool from impersonating a built-in one.
                if !data["mcp_server"].is_null() || !card.input.is_object() {
                    return None;
                }
                if tool == "AskUserQuestion" {
                    card.form = Some(Form::parse(card.input, Some(&card.detail))?);
                    card.status = "question";
                } else {
                    if event != "PermissionRequest" || !valid_tool(tool, card.input) {
                        return None;
                    }
                    card.status = "approval";
                    card.summary = format!("{tool} 请求本次授权");
                    let key = if matches!(tool, "Bash" | "PowerShell") {
                        "command"
                    } else {
                        "file_path"
                    };
                    card.target = Some(approval_target(tool, card.input[key].as_str()?));
                    let params = serde_json::to_string_pretty(card.input).ok()?;
                    card.detail.push_str(&format!(
                        "\n\n请核对以下完整参数。仅决定本次请求，不修改权限规则。\n工具  {tool}\n{params}"
                    ));
                }
                if !approval_detail(&card.detail) {
                    return None;
                }
            }
            _ => return None,
        }
        // Respect both the core character bound and native Windows UTF-16 lengths.
        (card.detail.encode_utf16().count() <= DETAIL_LIMIT).then_some(card)
    }

    fn delta(&self) -> Value {
        let mut source = format!("claude:{}", self.session);
        if crate::codex::is_thread_id(self.session) {
            source.make_ascii_lowercase();
        }
        let mut delta = self.form.as_ref().map_or_else(
            || {
                json!({
                    "status":self.status, "detail":self.detail, "summary":self.summary,
                    "options":[], "canText":false, "canReply":false,
                    "readonly": self.status != "approval"
                })
            },
            |form| form.page(0),
        );
        if let Some(target) = &self.target {
            delta["canReturn"] = json!(true);
            delta["approvalTarget"] = json!(target);
        }
        delta["sourceId"] = json!(source);
        delta["liveHook"] = json!(true);
        delta
    }

    fn answer(&self, expected: &str, action: Action) -> Option<Value> {
        if expected.is_empty() || self.status != "approval" {
            return None;
        }
        if let Action::ReturnNative { request } = &action {
            return (request == expected).then(|| json!({}));
        }
        let Action::Approve { request, allow } = action else {
            return None;
        };
        if request != expected {
            return None;
        }
        let decision = if allow {
            json!({"behavior":"allow"})
        } else {
            json!({"behavior":"deny","message":"User denied this request in AgentHub."})
        };
        Some(json!({"hookSpecificOutput":{
            "hookEventName":"PermissionRequest", "decision":decision
        }}))
    }
    fn answer_form(&self, updated: Value) -> Value {
        if updated.is_null() {
            return json!({});
        }
        if self.event == "PreToolUse" {
            return json!({"hookSpecificOutput":{
                "hookEventName":"PreToolUse",
                "permissionDecision":"allow",
                "updatedInput":updated
            }});
        }
        json!({"hookSpecificOutput":{
            "hookEventName":"PermissionRequest","decision":{"behavior":"allow","updatedInput":updated}
        }})
    }

    #[cfg(test)]
    fn single(&self, expected: &str, action: Action) -> Option<Value> {
        let mut step = Some((expected.to_owned(), action));
        self.form
            .as_ref()?
            .collect(|_| step.take())
            .map(|updated| self.answer_form(updated))
    }
}

/// Called by the per-connection IPC worker, never the native UI thread.
pub fn handle(input: Value) -> Value {
    let Some(card) = Card::parse(&input) else {
        return json!({});
    };
    let project = card
        .cwd
        .rsplit(['/', '\\'])
        .find(|s| !s.is_empty())
        .unwrap_or("Claude");
    if !matches!(card.status, "question" | "approval") {
        let mut delta = card.delta();
        if card.event == "Notification"
            && matches!(
                input["notification_type"].as_str(),
                Some("idle_prompt" | "permission_prompt" | "elicitation_dialog")
            )
        {
            delta["inputSignal"] = json!(true);
        }
        bridge::notify("Claude Code", card.cwd, project, delta);
        return json!({});
    }
    let until = Instant::now() + DEADLINE;
    let deadline_ms = bridge::deadline_ms(DEADLINE);
    let mut delta = card.delta();
    delta["deadlineMs"] = json!(deadline_ms);
    let (conn, token) = bridge::connect("Claude Code", card.cwd, project, delta);
    let id = &conn.id;
    let mut response = json!({});
    if !token.is_empty() {
        let remaining = until.saturating_duration_since(Instant::now());
        let reply = if let Some(form) = &card.form {
            form.ask_until(&conn, Some(&token), until, deadline_ms)
                .map(|v| card.answer_form(v))
        } else {
            conn.rx
                .recv_timeout(remaining)
                .ok()
                .and_then(|a| card.answer(&token, a))
        }
        .filter(|_| Instant::now() < until);
        let (status, summary) = if reply.as_ref() == Some(&json!({})) {
            ("stale", "已交回 Claude Code 处理")
        } else if let Some(value) = reply {
            response = value;
            ("done", "已生成本次答复，处理结果以 Claude Code 为准")
        } else {
            ("stale", "请求已超时或失效，请回到 Claude Code 查看")
        };
        bridge::update(
            id,
            json!({
                "status":status, "summary":summary, "detail":format!("Claude Code · {}", card.session),
                "options":[], "canText":false, "canReply":false, "readonly":true
            }),
        );
    }
    bridge::closed(id);
    if Instant::now() >= until {
        return json!({});
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(tool: &str, params: Value) -> Value {
        json!({"hook_event_name":"PermissionRequest", "session_id":"my-session_1",
          "cwd":"C:\\dev\\标准地图","tool_name":tool, "tool_input":params})
    }
    fn ask() -> Value {
        event(
            "AskUserQuestion",
            json!({"metadata":{"source":"demo"},"questions":[{
                "question":"选择图层？", "header":"图层", "multiSelect":false,
                "options":[{"label":"地形", "description":"默认"},{"label":"矢量","description":"边界"}]
            }]}),
        )
    }
    fn approved(token: &str, allow: bool) -> Action {
        Action::Approve {
            request: token.into(),
            allow,
        }
    }
    fn send(text: &str) -> Action {
        Action::Send {
            request: "ok".into(),
            text: text.into(),
        }
    }

    #[test]
    fn child_hooks_fall_through_but_named_main_agent_stays_visible() {
        let mut data = ask();
        data["agent_type"] = json!("reviewer");
        assert!(Card::parse(&data).is_some());
        data["agent_id"] = json!("agent-72");
        assert!(Card::parse(&data).is_none());
        assert_eq!(handle(data), json!({}));
    }

    #[test]
    fn pretool_echoes_original_questions_and_custom_answer() {
        let mut data = ask();
        data["hook_event_name"] = json!("PreToolUse");
        let c = Card::parse(&data).unwrap();
        assert_eq!(c.delta()["canSkip"], false);
        assert_eq!(c.delta()["canReturn"], true);
        assert!(c
            .single(
                "ok",
                Action::Skip {
                    request: "ok".into()
                }
            )
            .is_none());
        assert_eq!(
            c.single(
                "ok",
                Action::ReturnNative {
                    request: "ok".into()
                }
            ),
            Some(json!({}))
        );
        assert_eq!(c.delta()["options"], json!(["地形", "矢量"]));
        let r = c.single("ok", send("卫星和边界")).unwrap();
        let h = &r["hookSpecificOutput"];
        assert!(h["decision"].is_null());
        assert_eq!(h["permissionDecision"], "allow");
        assert_eq!(h["updatedInput"]["answers"]["选择图层？"], "卫星和边界");
        assert_eq!(
            h["updatedInput"]["questions"],
            data["tool_input"]["questions"]
        );
        assert_eq!(
            h["updatedInput"]["metadata"],
            data["tool_input"]["metadata"]
        );
    }

    #[test]
    fn permission_question_never_grants_a_blank_approval() {
        let data = ask();
        let c = Card::parse(&data).unwrap();
        assert!(c.single("ok", approved("ok", true)).is_none());
        assert!(c.single("ok", send("  ")).is_none());
        assert!(c.single("bad", send("矢量")).is_none());
        let r = c.single("ok", send("矢量")).unwrap();
        assert_eq!(
            r["hookSpecificOutput"]["decision"]["updatedInput"]["answers"]["选择图层？"],
            "矢量"
        );
    }

    #[test]
    fn shows_entire_proposal_and_does_not_save_rules() {
        let mut data = event(
            "Edit",
            json!({"file_path":"地图.ts", "old_string":"a","new_string":"b\nnext"}),
        );
        data["permission_suggestions"] = json!([{"type":"setMode","mode":"acceptEdits"}]);
        let c = Card::parse(&data).unwrap();
        assert!(c
            .detail
            .ends_with(&serde_json::to_string_pretty(&data["tool_input"]).unwrap()));
        assert_eq!(c.delta()["approvalTarget"], "Edit · 地图.ts");
        assert_eq!(c.delta()["canReturn"], true);
        assert_ne!(c.delta()["canSkip"], true);
        let hand_back = Action::ReturnNative {
            request: "ok".into(),
        };
        assert!(c.answer("old", hand_back.clone()).is_none());
        assert_eq!(c.answer("ok", hand_back), Some(json!({})));
        assert!(c
            .answer(
                "ok",
                Action::Skip {
                    request: "ok".into()
                }
            )
            .is_none());
        assert!(c.answer("old", approved("ok", true)).is_none());
        assert!(c.answer("", approved("", true)).is_none());
        assert!(c.answer("ok", send("yes")).is_none());
        let r = c.answer("ok", approved("ok", true)).unwrap();
        assert_eq!(
            r["hookSpecificOutput"]["decision"],
            json!({"behavior":"allow"})
        );
        let r = c.answer("ok", approved("ok", false)).unwrap();
        assert_eq!(r["hookSpecificOutput"]["decision"]["behavior"], "deny");
    }

    #[test]
    fn target_is_bounded_but_multiline_parameters_are_complete() {
        let command = format!("echo {}\necho 全文", "😀".repeat(80));
        let data = event("Bash", json!({"command":command}));
        let c = Card::parse(&data).unwrap();
        let preview = c.target.unwrap();
        assert!(preview.ends_with('…') && preview.encode_utf16().count() <= 120);
        assert!(c.detail.contains(r"\necho 全文"));
        assert!(approval_detail(&"😀".repeat(2048)));
        assert!(!approval_detail(&"😀".repeat(2049)));
    }

    #[test]
    fn unsafe_unsupported_and_oversize_payloads_fall_through() {
        for d in [
            event("Bash", json!({"command":"echo $API_KEY"})),
            event("Bash", json!({"command":"echo $API_TOKEN"})),
            event("Bash", json!({"command":"echo token = abc"})),
            event("Bash", json!({"command":"echo 密钥"})),
            event("Bash", json!({"command":"echo test", "token":"redacted"})),
            event("Bash", json!({"command":"echo test", "sensitive":true})),
            event("Bash", json!({"command":"echo \u{202e}hello"})),
            event("Read", json!({})),
            event("ExitPlanMode", json!({"plan":"test"})),
            event("Write", json!({"file_path":"a","content":"x".repeat(4100)})),
            event(
                "Write",
                json!({"file_path":"a","content":"😀".repeat(2100)}),
            ),
            event("mcp__foo__Bash", json!({"command":"echo hi"})),
        ] {
            assert_eq!(handle(d), json!({}));
        }
        let mut data = event("Bash", json!({"command":"echo hi"}));
        data["hook_event_name"] = json!("PreToolUse");
        assert_eq!(handle(data), json!({}));
    }

    #[test]
    fn ambiguous_or_invalid_question_inputs_fall_through() {
        let mut data = ask();
        data["tool_input"]["questions"][0]["multiSelect"] = json!(true);
        assert_eq!(handle(data), json!({}));
        let mut data = ask();
        data["tool_input"]["questions"][0]["options"][1]["label"] = json!("地形");
        assert_eq!(handle(data), json!({}));
        let mut data = ask();
        data["tool_input"]["questions"]
            .as_array_mut()
            .unwrap()
            .push(json!({}));
        assert_eq!(handle(data), json!({}));
    }

    #[test]
    fn ordinary_notifications_never_reveal_content_or_allow_actions() {
        for kind in ["Notification", "Stop", "StopFailure"] {
            let data = json!({"session_id":"q1","cwd":"/dev/demo","hook_event_name":kind,
                "message":"secret","last_assistant_message":"secret"});
            let c = Card::parse(&data).unwrap();
            let payload = c.delta();
            assert_eq!(payload["readonly"], true);
            assert_eq!(payload["sourceId"], "claude:q1");
            assert!(!payload.to_string().contains("secret"));
            assert!(c.answer("ok", approved("ok", true)).is_none());
        }
    }
}
