//! Voluntary review of ordinary run_command invocations, *before* execution.
//! https://antigravity.google/docs/hooks/#pretooluse
//! No command is executed by AgentHub. The original host retains its policies.
use crate::bridge::{self, Action};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(75);
const NATIVE: &str =
    "反重力内置问卷，请在原窗口回答。要在悬浮窗作答，请让智能体改用 agenthub_ask。";

fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

// The review UI shows the complete payload or defers to the original app.
// Never transmit unrelated hook fields, e.g. the last prompt or transcript.
pub(super) fn plain(s: &str, max: usize) -> bool {
    if s.trim().is_empty() || s.encode_utf16().count()>max ||
       s.chars().any(|c|c.is_control()||matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')){
        return false
    }
    let lower = s.to_ascii_lowercase();
    // A key prefix begins at a token boundary. Ordinary project directories
    // like "task-board" and "ah-ask-project" must still get review requests.
    if lower
        .match_indices("sk-")
        .any(|(i, _)| i == 0 || !lower.as_bytes()[i - 1].is_ascii_alphanumeric())
    {
        return false;
    }
    ![
        "bearer ",
        "authorization",
        "api_key",
        "apikey",
        "api-key",
        "password",
        "passwd",
        "access_token",
        "github_pat_",
        "ghp_",
        "private key",
        "secret",
        "cookie",
        "token",
        ".env",
        "id_rsa",
        "id_ed25519",
        "密钥",
        "密码",
        "验证码",
        "口令",
    ]
    .iter()
    .any(|w| lower.contains(w))
}
fn safe_args(args: &Value) -> bool {
    let Some(obj) = args.as_object() else {
        return false;
    };
    args["CommandLine"].as_str().is_some_and(|s| plain(s, 2048))
        && obj.iter().all(|(k, v)| match k.as_str() {
            "CommandLine" => true,
            "toolSummary" | "Cwd" => v.as_str().is_some_and(|s| plain(s, 512)),
            "IsDaemon" | "BypassSandbox" => v == false,
            "WaitMsBeforeAsync" | "NotificationTimeoutSeconds" => v.is_u64(),
            _ => false,
        })
}
pub fn review_input(input: &Value) -> Option<Value> {
    let sid = input["conversationId"].as_str()?;
    let cwd = input["cwd"].as_str()?;
    let call = &input["toolCall"];
    let id = call["id"].as_str()?;
    if input["hookEventName"] != "PreToolUse"
        || input.get("hook_event_name").is_some()
        || !uuid(sid)
        || crate::observe::children::antigravity(input, sid)
        || input
            .get("rootConversationId")
            .is_some_and(|root| root != sid)
        || !(1..=128).contains(&id.len())
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_:.-".contains(&c))
        || !plain(cwd, 768)
        || !Path::new(cwd).is_absolute()
    {
        return None;
    }
    let args = match call["name"].as_str()? {
        "run_command" if safe_args(&call["args"]) => call["args"].clone(),
        "ask_question" => json!({}), // no supported answer field in this event
        _ => return None,
    };
    Some(
        json!({"hookEventName":"PreToolUse","conversationId":sid,"cwd":cwd,
       "toolCall":{"name":call["name"],"id":id,"args":args}}),
    )
}

fn claim(sid: &str, call: &str) -> bool {
    static RECENT: LazyLock<Mutex<HashMap<(String, String), Instant>>> =
        LazyLock::new(Mutex::default);
    let Ok(mut map) = RECENT.lock() else {
        return false;
    };
    map.retain(|_, at| at.elapsed() < Duration::from_secs(180));
    if map.len() >= 512 {
        return false;
    }
    map.insert((sid.to_string(), call.to_string()), Instant::now())
        .is_none()
}
fn decision(expected: &str, action: Action) -> Option<Value> {
    match action {
        Action::Approve { request, allow } if !expected.is_empty() && request == expected => {
            // 'allow' merely defers to normal prompts. 'auto_approve' applies
            // to this exact invocation only and honors explicit user rules.
            Some(if allow {
                json!({"decision":"auto_approve"})
            } else {
                json!({"decision":"deny","reason":"User declined this command in AgentHub."})
            })
        }
        _ => None,
    }
}

// Explicit "allow" delegates to normal host permissions. Older Antigravity
// builds may reject an empty response. Only a human click can auto_approve.
pub fn review(input: Value) -> Value {
    handle(&input).unwrap_or_else(|| json!({"decision":"allow"}))
}
fn approval_card(event: &Value) -> Option<Value> {
    let sid = event["conversationId"].as_str()?;
    let cwd = event["cwd"].as_str()?;
    let tool = &event["toolCall"];
    let id = tool["id"].as_str()?;
    let command = tool["args"]["CommandLine"].as_str()?;
    let args = serde_json::to_string_pretty(&tool["args"]).ok()?;
    let detail=format!("Antigravity · {sid}\n工作目录  {cwd}\nrun_command · {id}\n{args}\n\n仅允许本次调用。交回或超时后沿用原客户端权限规则。");
    if !crate::claude::approval_detail(&detail) {
        return None;
    }
    Some(json!({
        "status":"approval","summary":"是否允许反重力执行这条命令？","detail":detail,
        "approvalTarget":crate::claude::approval_target("执行命令",command),
        "sourceId":format!("antigravity:{sid}"),"liveHook":true,"watchBound":true,
        "canReturn":true,"canText":false,"canReply":false
    }))
}

fn handle(input: &Value) -> Option<Value> {
    let event = review_input(input)?;
    let sid = event["conversationId"].as_str()?;
    let cwd = event["cwd"].as_str()?;
    let tool = &event["toolCall"];
    let id = tool["id"].as_str()?;
    if !super::review_installed() || !claim(sid, id) {
        return None;
    }
    let project = Path::new(cwd)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Antigravity");
    let source = format!("antigravity:{sid}");
    if tool["name"] == "ask_question" {
        bridge::notify(
            "Antigravity",
            cwd,
            project,
            json!({"status":"stale","summary":NATIVE,"inputSignal":true,
            "detail":NATIVE,"liveHook":true,"watchBound":true,"sourceId":source,"readonly":true}),
        );
        return None;
    }
    let mut card = approval_card(&event)?;
    let until = Instant::now() + WAIT;
    card["deadlineMs"] = json!(bridge::deadline_ms(WAIT));
    let (conn, key) = bridge::connect("Antigravity", cwd, project, card);
    if key.is_empty() {
        return None;
    }
    let received = conn
        .rx
        .recv_timeout(until.saturating_duration_since(Instant::now()))
        .ok();
    bridge::closed(&conn.id);
    received
        .filter(|_| super::review_installed() && bridge::can_receive() && Instant::now() < until)
        .and_then(|action| decision(&key, action))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn example() -> Value {
        json!({"hookEventName":"PreToolUse","conversationId":"ec33ebf9-0cba-4100-8142-c61503f6c587",
           "cwd":std::env::current_dir().unwrap(),"lastUserInput":"PRIVATE PROMPT","artifactDirectoryPath":"PRIVATE",
           "toolCall":{"id":"toolu_01","name":"run_command","args":{"CommandLine":"npm test","WaitMsBeforeAsync":5000}}})
    }
    #[test]
    fn ordinary_task_and_ask_paths_are_not_api_keys() {
        let mut e = example();
        e["cwd"] = json!(std::env::current_dir().unwrap().join("ah-ask-project"));
        assert!(review_input(&e).is_some());
        assert!(plain("task-board", 100));
        assert!(!plain("key=sk-example", 100));
        assert!(!plain("https://invalid/sk-test", 100));
    }

    #[test]
    fn whitelist_and_minimize_hook_fields() {
        let safe = review_input(&example()).unwrap();
        assert_eq!(review_input(&safe).unwrap(), safe);
        let card = approval_card(&safe).unwrap();
        assert_eq!(card["approvalTarget"], "执行命令 · npm test");
        assert_eq!(card["canReturn"], true);
        assert_ne!(card["canSkip"], true);
        assert!(card["detail"]
            .as_str()
            .unwrap()
            .contains(&serde_json::to_string_pretty(&safe["toolCall"]["args"]).unwrap()));
        assert!(!card.to_string().contains("PRIVATE"));
        assert!(!safe.to_string().contains("PRIVATE"));
        for args in [
            json!({"CommandLine":"printenv API_TOKEN"}),
            json!({"CommandLine":"node test","BypassSandbox":true}),
            json!({"CommandLine":"npm\ntest"}),
            json!({"CommandLine":"x","other":123}),
        ] {
            let mut event = example();
            event["toolCall"]["args"] = args;
            assert!(review_input(&event).is_none());
        }
        for key in [
            "rootConversationId",
            "parentConversationId",
            "hook_event_name",
            "conversationId",
            "cwd",
        ] {
            let mut event = example();
            event[key] = json!("wrong");
            assert!(review_input(&event).is_none());
        }
        let mut event = example();
        event["toolCall"]["name"] = json!("ask_question");
        assert_eq!(review_input(&event).unwrap()["toolCall"]["args"], json!({}));
        event["toolCall"]["name"] = json!("mcp_spoof_run_command");
        assert!(review_input(&event).is_none());
        assert_eq!(review(event), json!({"decision":"allow"}));
    }
    #[test]
    fn only_user_confirmed_command_may_override_a_prompt() {
        let action = |allow| Action::Approve {
            allow,
            request: "first".into(),
        };
        assert!(decision("second", action(true)).is_none());
        assert!(decision(
            "first",
            Action::ReturnNative {
                request: "first".into()
            }
        )
        .is_none());
        assert!(decision(
            "first",
            Action::Skip {
                request: "first".into()
            }
        )
        .is_none());
        assert_eq!(
            decision("first", action(true)).unwrap(),
            json!({"decision":"auto_approve"})
        );
        assert_eq!(
            decision("first", action(false)).unwrap()["decision"],
            "deny"
        );
        assert!(decision(
            "first",
            Action::Send {
                text: "yes".into(),
                request: "first".into()
            }
        )
        .is_none());
        assert!(claim("a", "toolX"));
        assert!(!claim("a", "toolX"));
        assert!(claim("b", "toolX"));
    }
}
