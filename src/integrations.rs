//! Opt-in user-level command hooks. See docs/agent-hooks.md for the host
//! contracts. No hook output instructs the host to allow, deny or continue.
use crate::bridge;
use serde_json::{json, Value};

pub fn agent_name(provider: &str) -> Option<&'static str> {
    Some(match provider {
        "trae" => "TRAE",
        "traecn" => "TRAE CN",
        "traecli" => "TRAE CLI",
        "kiro" => "Kiro CLI",
        "devin" => "Devin CLI",
        "iflow" => "iFlow CLI",
        "qoderwork" => "QoderWork",
        "qwenwork" => "QwenWork",
        _ => return None,
    })
}

pub fn supported(provider: &str) -> bool {
    agent_name(provider).is_some()
}

fn valid_dir(s: &str) -> bool {
    (s.starts_with('/') || (s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && matches!(s.as_bytes().get(1..3), Some(b":/" | b":\\"))))
        && s.len() <= 2048
        && !s.chars().any(|c| c.is_control() ||
            matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
}

struct Notice<'a> {
    name: &'static str,
    session: &'a str,
    cwd: &'a str,
    event: &'a str,
    kind: &'a str,
    status: &'static str,
    summary: &'static str,
}

impl<'a> Notice<'a> {
    fn parse(provider: &str, raw: &'a Value) -> Option<Self> {
        let name = agent_name(provider)?;
        // Never reclassify a child task, policy request or tool output by
        // parsing its message. Only the host's event discriminator counts.
        if [
            "parent_session_id",
            "parentSessionId",
            "subagent_id",
            "subagentId",
        ]
        .iter()
        .any(|k| !raw[*k].is_null() && raw[*k] != "")
            || raw["is_subagent"] == true
            || raw.get("hookEventName").is_some()
            || raw.get("sessionId").is_some()
        {
            return None;
        }
        let session = raw["session_id"].as_str().filter(|id| {
            (1..=128).contains(&id.len())
                && id.as_bytes()[0].is_ascii_alphanumeric()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })?;
        let cwd = raw["cwd"].as_str().filter(|s| valid_dir(s))?;
        let event = raw["hook_event_name"].as_str()?;
        let kind = if event == "Notification" {
            raw["notification_type"].as_str()?
        } else {
            ""
        };
        let approval = ("stale", "需要授权，请在原客户端确认");
        let (status, summary) = match (provider, event, kind) {
            (_, "UserPromptSubmit", "") => ("running", "已提交任务"),
            (_, "Stop", "") => ("done", "本轮已到停止检查点，请在原客户端查看结果"),
            ("kiro" | "traecli", "PermissionRequest", "") => approval,
            ("trae" | "traecn", "Notification", "permission_prompt") => approval,
            (
                "trae" | "traecn",
                "Notification",
                "ask_user_question" | "document_review" | "browser_interaction",
            ) => ("stale", "需要回复，请在原客户端处理"),
            ("qoderwork" | "qwenwork", "Notification", "permission") => approval,
            _ => return None,
        };
        Some(Self {
            name,
            session,
            cwd,
            event,
            kind,
            status,
            summary,
        })
    }

    fn wire(&self) -> Value {
        let mut wire =
            json!({"hook_event_name":self.event,"session_id":self.session,"cwd":self.cwd});
        if !self.kind.is_empty() {
            wire["notification_type"] = json!(self.kind);
        }
        wire
    }

    fn row(&self, provider: &str) -> Value {
        let suffix = &self.session[self.session.len().saturating_sub(8)..];
        json!({
            "sourceId":format!("hooks-{provider}:{}",self.session),
            "status":self.status,"summary":self.summary,
            "inputSignal":self.status == "stale",
            "detail":format!("{} · #{}\n只读通知。请在原客户端查看或回复。",self.name,suffix),
            "liveHook":true,"readonly":true,"canText":false,"canReply":false,"options":[]
        })
    }
}

/// Strip command arguments, message contents, file lists, transcripts,
/// answers, tokens and any extension-defined fields before local IPC.
pub fn sanitize(provider: &str, input: &Value) -> Option<Value> {
    if provider == "devin" && input.get("cwd").is_none() {
        // Devin exports the project separately from the stdin payload.
        let mut local = input.as_object()?.clone();
        local.insert(
            "cwd".into(),
            json!(std::env::var("DEVIN_PROJECT_DIR").ok()?),
        );
        return Notice::parse(provider, &Value::Object(local)).map(|n| n.wire());
    }
    Notice::parse(provider, input).map(|n| n.wire())
}

pub fn handle(provider: &str, input: Value) -> Value {
    if let Some(n) = Notice::parse(provider, &input) {
        let project = n
            .cwd
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(n.name);
        let mut event = n.row(provider);
        if n.status == "done" && crate::acp::native::program(n.name).is_some() {
            event["sessionId"] = json!(n.session);
        }
        bridge::notify(n.name, n.cwd, project, event);
    }
    json!({})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(event: &str) -> Value {
        json!({"hook_event_name":event,"session_id":"main-41.1","cwd":"C:\\项目\\演示",
               "prompt":"PRIVATE","last_assistant_message":"PRIVATE","transcript_path":"PRIVATE",
               "tool_input":{"command":"PRIVATE"},"message":"PRIVATE","tool_name":"PRIVATE"})
    }

    #[test]
    fn separate_sessions_and_revalidate_before_display() {
        let mut keys = std::collections::HashSet::new();
        for host in [
            "trae",
            "traecn",
            "traecli",
            "kiro",
            "devin",
            "iflow",
            "qoderwork",
            "qwenwork",
        ] {
            assert!(supported(host));
            for (event, state) in [("UserPromptSubmit", "running"), ("Stop", "done")] {
                let wire = sanitize(host, &sample(event)).unwrap();
                assert_eq!(wire.as_object().unwrap().len(), 3);
                assert!(!wire.to_string().contains("PRIVATE"));
                let row = Notice::parse(host, &wire).unwrap().row(host);
                assert_eq!(row["status"], state);
                assert_eq!(row["readonly"], true);
                assert_eq!(row["canReply"], false);
                if state == "done" {
                    assert!(keys.insert(row["sourceId"].as_str().unwrap().to_owned()));
                }
            }
        }
    }

    #[test]
    fn approval_signals_never_open_a_writer() {
        for (agent, event, kind) in [
            ("trae", "Notification", "permission_prompt"),
            ("traecn", "Notification", "ask_user_question"),
            ("qoderwork", "Notification", "permission"),
            ("qwenwork", "Notification", "permission"),
            ("kiro", "PermissionRequest", ""),
            ("traecli", "PermissionRequest", ""),
        ] {
            let mut input = sample(event);
            input["notification_type"] = json!(kind);
            let wire = sanitize(agent, &input).unwrap();
            assert!(!wire.to_string().contains("PRIVATE"));
            let row = Notice::parse(agent, &wire).unwrap().row(agent);
            assert_eq!(row["inputSignal"], true);
            assert_eq!(row["canText"], false);
            assert_eq!(row["status"], "stale");
            assert!(row["options"].as_array().unwrap().is_empty());
            assert!(sanitize("devin", &input).is_none());
        }
    }

    #[test]
    fn no_spurious_tool_or_subagent_notifications() {
        for event in [
            "SessionStart",
            "SubagentStop",
            "PreToolUse",
            "PostToolUse",
            "Notification",
        ] {
            assert!(sanitize("trae", &sample(event)).is_none());
        }
        let raw = sample("Stop");
        assert!(sanitize("any", &raw).is_none());
        for (k, v) in [
            ("cwd", "../"),
            ("cwd", "/a\u{202e}t"),
            ("session_id", "/evil"),
            ("parent_session_id", "s"),
            ("hookEventName", "PermissionRequest"),
        ] {
            let mut input = raw.clone();
            input[k] = json!(v);
            assert!(sanitize("kiro", &input).is_none());
            assert_eq!(handle("kiro", input), json!({}));
        }
    }
}
