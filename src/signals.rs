//! One-way Stop notifications. Never reply to a policy, tool or continuation request.
//! Wire contracts: https://zcode.z.ai/en/docs/hooks and https://antigravity.google/docs/hooks/#stop
use crate::bridge;
use serde_json::{json, Value};

fn valid_cwd(s: &str) -> bool {
    let absolute = s.starts_with('/')
        || s.starts_with(r"\\")
        || (s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && matches!(s.as_bytes().get(1..3), Some(b":/" | b":\\")));
    absolute && s.len() <= 1024 && !s.chars().any(|c| c.is_control() ||
        matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
}

fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

struct Signal<'a> {
    wire: Value,
    agent: &'static str,
    id: &'a str,
    cwd: &'a str,
    status: &'static str,
    summary: &'static str,
    background: bool,
}

impl<'a> Signal<'a> {
    fn parse(provider: &str, input: &'a Value) -> Option<Self> {
        let cwd = input["cwd"].as_str().filter(|s| valid_cwd(s))?;
        match provider {
            "zcode"
                if input["hook_event_name"] == "Stop" && input.get("hookEventName").is_none() =>
            {
                let id = input["session_id"].as_str()?;
                if crate::observe::children::zcode(input, id)
                    || !(1..=128).contains(&id.len())
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                {
                    return None;
                }
                Some(Self {
                    wire: json!({"hook_event_name":"Stop","session_id":id,"cwd":cwd}),
                    agent: "ZCode",
                    id,
                    cwd,
                    status: "done",
                    // ZCode may still continue if another hook asks it to.
                    summary: "本轮已到停止检查点，请回 ZCode 核对结果",
                    background: false,
                })
            }
            "antigravity"
                if input["hookEventName"] == "Stop" && input.get("hook_event_name").is_none() =>
            {
                let id = input["conversationId"].as_str().filter(|s| uuid(s))?;
                if crate::observe::children::antigravity(input, id) {
                    return None;
                }
                let reason = input["terminationReason"].as_str()?;
                let idle = input["fullyIdle"].as_bool()?;
                let (status, summary) = match reason {
                    "ERROR" => ("error", "本轮执行出错，请回 Antigravity 查看"),
                    "USER_CANCELED" => ("stale", "用户已取消本轮任务"),
                    "MAX_TOKEN_BUDGET_EXCEEDED" => ("error", "本轮已超过 Token 预算"),
                    "MAX_INVOCATIONS" | "MAX_FORCED_INVOCATIONS" => {
                        ("error", "本轮已达到调用次数上限")
                    }
                    "TERMINAL_CUSTOM_HOOK" => ("stale", "本轮由其他钩子请求停止"),
                    "NO_TOOL_CALL" | "TERMINAL_STEP_TYPE" | "INJECTED_RESPONSE" if idle => {
                        ("done", "本轮已停止，后台任务已结束")
                    }
                    "NO_TOOL_CALL" | "TERMINAL_STEP_TYPE" | "INJECTED_RESPONSE" => {
                        ("stale", "主循环已停止，仍有后台工作")
                    }
                    _ => return None,
                };
                Some(Self {
                    wire: json!({"hookEventName":"Stop","conversationId":id,"cwd":cwd,"terminationReason":reason,"fullyIdle":idle}),
                    agent: "Antigravity",
                    id,
                    cwd,
                    status,
                    summary,
                    background: !idle,
                })
            }
            _ => None,
        }
    }

    fn project(&self) -> &str {
        self.cwd
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .filter(|v| !v.is_empty())
            .unwrap_or("外部会话")
    }

    fn patch(&self, provider: &str) -> Value {
        let suffix = &self.id[self.id.len().saturating_sub(8)..];
        let bg = if self.background {
            " · 仍有后台工作"
        } else {
            ""
        };
        json!({
            "sourceId":format!("{provider}:{}",self.id),"liveHook":true,
            "petActivity":if self.wire["terminationReason"] == "USER_CANCELED" {"cancelled"} else {""},
            "status":self.status,"summary":self.summary,
            "detail":format!("{} · Stop · #{suffix}{bg}\n只读通知，请回原窗口操作。",self.agent),
            "readonly":true,"canText":false,"canReply":false,"options":[]
        })
    }
}

/// Allowlist before local IPC. Never forward message text, prompts, errors or log paths.
pub fn sanitize(provider: &str, input: &Value) -> Option<Value> {
    Signal::parse(provider, input).map(|event| event.wire)
}

/// Revalidate on receipt. A Stop updates a read-only notice, never a response channel.
pub fn handle(provider: &str, input: Value) -> Value {
    if let Some(event) = Signal::parse(provider, &input) {
        bridge::notify(
            event.agent,
            event.cwd,
            event.project(),
            event.patch(provider),
        );
    }
    json!({})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn agy() -> Value {
        json!({"hookEventName":"Stop","conversationId":"ec33ebf9-0cba-4100-8142-c61503f6c587",
            "cwd":"/workspace/地图","terminationReason":"NO_TOOL_CALL","fullyIdle":true,
            "lastUserInput":"private","error":"private","transcriptPath":"private","modelName":"private"})
    }

    #[test]
    fn stop_notifications_drop_descendants_before_ipc() {
        let mut v = agy();
        v["rootConversationId"] = v["conversationId"].clone();
        assert!(sanitize("antigravity", &v).is_some());
        v["rootConversationId"] = json!("1ab200c0-7867-443c-bff4-da4af5f355e7");
        assert!(sanitize("antigravity", &v).is_none());
        let v = json!({"hook_event_name":"Stop","session_id":"s-7","cwd":"/project",
            "parent_session_id":"s-4"});
        assert!(sanitize("zcode", &v).is_none());
    }

    #[test]
    fn zcode_retains_only_safe_event_fields() {
        let input = json!({"hook_event_name":"Stop","session_id":"s-7","cwd":"C:\\work\\地图",
            "last_assistant_message":"private","transcript_path":"private","permission_mode":"private"});
        let safe = sanitize("zcode", &input).unwrap();
        assert_eq!(
            safe,
            json!({"hook_event_name":"Stop","session_id":"s-7","cwd":"C:\\work\\地图"})
        );
        let event = Signal::parse("zcode", &safe).unwrap();
        assert_eq!(event.project(), "地图");
        assert_eq!(event.status, "done");
        let row = event.patch("zcode");
        assert_eq!(row["sourceId"], "zcode:s-7");
        assert_eq!(row["readonly"], true);
        assert_eq!(row["canReply"], false);
        assert!(!row.to_string().contains("private"));
    }

    #[test]
    fn agy_requires_explicit_idle_before_done() {
        let mut v = agy();
        let safe = sanitize("antigravity", &v).unwrap();
        assert!(!safe.to_string().contains("private"));
        let parse = |v: &Value| {
            Signal::parse("antigravity", v)
                .unwrap()
                .patch("antigravity")
        };
        assert_eq!(parse(&safe)["status"], "done");
        assert_eq!(
            parse(&safe)["sourceId"],
            "antigravity:ec33ebf9-0cba-4100-8142-c61503f6c587"
        );
        v["fullyIdle"] = json!(false);
        assert_eq!(parse(&v)["status"], "stale");
        for (cause, status) in [
            ("USER_CANCELED", "stale"),
            ("ERROR", "error"),
            ("MAX_INVOCATIONS", "error"),
            ("TERMINAL_CUSTOM_HOOK", "stale"),
        ] {
            v["terminationReason"] = json!(cause);
            let row = parse(&v);
            assert_eq!(row["status"], status);
            assert!(row["detail"].as_str().unwrap().contains("仍有后台工作"));
            assert!(!row.to_string().contains("private"));
        }
        v["terminationReason"] = json!("NEW_REASON");
        assert!(sanitize("antigravity", &v).is_none());
    }

    #[test]
    fn no_policy_or_unknown_event_is_forwarded() {
        for event in [
            "PermissionRequest",
            "AskUserQuestion",
            "PreToolUse",
            "SessionStart",
            "Other",
            "PostToolUseFailure",
        ] {
            let mut g = agy();
            g["hookEventName"] = json!(event);
            let z = json!({"session_id":"s-7","cwd":"/work","hook_event_name":event});
            for (src, v) in [("zcode", z), ("antigravity", g)] {
                assert!(sanitize(src, &v).is_none());
                assert_eq!(handle(src, v), json!({}));
            }
        }
        assert!(sanitize("other", &agy()).is_none());
        assert!(sanitize("zcode", &agy()).is_none());
    }

    #[test]
    fn malformed_or_conflicting_input_is_ignored() {
        for (field, bad) in [
            ("fullyIdle", json!("true")),
            ("cwd", json!("relative")),
            ("cwd", json!("/tmp/a\u{202e}b")),
            ("hook_event_name", json!("PreToolUse")),
            ("conversationId", json!("not-a-uuid")),
        ] {
            let mut v = agy();
            v[field] = bad;
            assert!(sanitize("antigravity", &v).is_none());
        }
        assert!(sanitize(
            "zcode",
            &json!({"hook_event_name":"Stop","session_id":"a\nb","cwd":"/tmp"})
        )
        .is_none());
    }
}
