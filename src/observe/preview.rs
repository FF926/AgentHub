//! Short, in-memory previews for verifying the target before a reply. Select
//! positive message roles, never reasoning blocks, tool arguments or outputs.
use super::Source;
use serde_json::Value;
use std::borrow::Cow;

#[derive(Default)]
pub(super) struct Preview {
    pub user: String,
    pub assistant: String,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Role {
    User,
    Assistant,
}

fn context(s: &str) -> bool {
    let s = s.trim_start();
    s.starts_with('<') || s.starts_with("# AGENTS.md") || s.starts_with("[Request interrupted")
}

pub(crate) fn sensitive(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    [
        "bearer ",
        "authorization:",
        "cookie:",
        "api_key",
        "api-key",
        "apikey",
        "password",
        "passwd",
        "access_token",
        "refresh_token",
        "client_secret",
        "token=",
        "token:",
        "private key-----",
        "ghp_",
        "github_pat_",
        "sk-proj-",
        "sk-ant-",
        "xoxb-",
        "密钥",
        "私钥",
        "密码",
        "验证码",
    ]
    .iter()
    .any(|word| s.contains(word))
        || s.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
            .any(|part| (part.starts_with("sk-") && part.len() > 12) || part.len() > 48)
}

pub(crate) fn snippet(text: &str, max: usize) -> String {
    // Redact the entire preview if either side of a secret could be shown.
    if sensitive(text) {
        return "已隐藏可能含有敏感信息的消息".into();
    }
    let mut chars = text.trim().chars().filter(|c| {
        (!c.is_control() || *c == '\n')
            && !matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
    });
    let mut out: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

// One allowlist for both the compact preview and the on-demand conversation.
pub(super) fn visible(source: Source, v: &Value) -> Option<(Role, Cow<'_, str>)> {
    use Role::*;
    let p = &v["payload"];
    let ty = v["type"].as_str()?;
    let mut kinds = None;
    let (role, body, text_type) = match source {
        Source::Codex => match (ty, p["type"].as_str()?) {
            ("response_item", "message") => match p["role"].as_str()? {
                "user" => {
                    kinds = p["internal_chat_message_metadata_passthrough"]["content_item_kinds"]
                        .as_array()
                        .filter(|v| !v.is_empty());
                    (User, &p["content"], "input_text")
                }
                "assistant" => (Assistant, &p["content"], "output_text"),
                _ => return None,
            },
            ("event_msg", "item_completed") => match p["item"]["type"].as_str()? {
                "UserMessage" => (User, &p["item"]["content"], "text"),
                "AgentMessage" => (Assistant, &p["item"]["content"], "Text"),
                _ => return None,
            },
            ("event_msg", "user_message") => (User, &p["message"], ""),
            ("event_msg", "agent_message") => (Assistant, &p["message"], ""),
            _ => return None,
        },
        Source::Claude
            if !super::children::claude(v)
                && v["isMeta"] != true
                && v["isCompactSummary"] != true
                && v["isApiErrorMessage"] != true
                && v["message"]["model"] != "<synthetic>"
                && v["message"]["role"].as_str().is_none_or(|r| r == ty)
                && v.get("toolUseResult").is_none() =>
        {
            let role = match ty {
                "user" => User,
                "assistant" => Assistant,
                _ => return None,
            };
            let content = &v["message"]["content"];
            if content
                .as_array()
                .is_some_and(|parts| parts.iter().any(|p| p["type"] == "tool_result"))
            {
                return None;
            }
            (role, content, "text")
        }
        _ => return None,
    };
    let visible = |s: &str| !s.trim().is_empty() && !context(s);
    if let Some(text) = body.as_str() {
        if kinds.is_some_and(|k| k.first().and_then(Value::as_str) != Some("user.text")) {
            return None;
        }
        return visible(text).then_some((role, Cow::Borrowed(text)));
    }
    let mut blocks = body.as_array()?.iter().enumerate().filter_map(|(i, part)| {
        if part["type"] != text_type
            || kinds.is_some_and(|k| k.get(i).and_then(Value::as_str) != Some("user.text"))
        {
            return None;
        }
        part["text"].as_str().filter(|s| visible(s))
    });
    let mut text = Cow::Borrowed(blocks.next()?);
    for next in blocks {
        text.to_mut().push('\n');
        text.to_mut().push_str(next);
    }
    Some((role, text))
}

impl Preview {
    pub fn update(&mut self, source: Source, v: &Value) -> Option<Role> {
        let (role, text) = visible(source, v)?;
        match role {
            Role::User => self.user = snippet(&text, 240),
            Role::Assistant => self.assistant = snippet(&text, 500),
        }
        Some(role)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn context_tool_results_reasoning_and_secrets_are_excluded() {
        let mut p = Preview::default();
        p.update(Source::Codex,&json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"private metadata"},{"type":"input_text","text":"检查界面"}],"internal_chat_message_metadata_passthrough":{"content_item_kinds":["additional_content.codex_apps_open_page","user.text"]}}}));
        p.update(Source::Codex,&json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"正在检查"}]}}}));
        for payload in [
            json!({"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context> secret"}]}),
            json!({"type":"message","role":"developer","content":[{"type":"input_text","text":"secret"}]}),
            json!({"type":"reasoning","content":[{"type":"output_text","text":"secret"}]}),
            json!({"type":"function_call_output","output":"secret"}),
        ] {
            p.update(
                Source::Codex,
                &json!({"type":"response_item","payload":payload}),
            );
        }
        assert_eq!(p.user, "检查界面");
        assert_eq!(p.assistant, "正在检查");
        p.update(Source::Claude,&json!({"type":"user","message":{"content":[{"type":"tool_result","content":"secret"}]}}));
        p.update(Source::Claude,&json!({"type":"assistant","message":{"content":[{"type":"thinking","thinking":"secret"},{"type":"text","text":"收到"}]}}));
        assert_eq!(p.user, "检查界面");
        assert_eq!(p.assistant, "收到");
        p.update(
            Source::Claude,
            &json!({"type":"user","message":{"content":"密码 secret"}}),
        );
        assert!(p.user.contains("已隐藏"));
        assert!(!p.user.contains("secret"));
        assert_eq!(snippet(&"好".repeat(300), 240).chars().count(), 241);
    }
}
