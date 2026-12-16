//! Optional permission hook for clients with no shared app-server.
//! This never handles PreToolUse or changes the model's arguments or policy.
use super::*;
use crate::bridge::Action;
use std::env;

/// A snippet only. The user chooses the scope and must trust the hook in Codex.
pub fn hook_config() -> Value {
    env::current_exe()
        .ok()
        .and_then(|exe| {
            #[cfg(target_os = "macos")]
            let exe = if exe.parent().is_some_and(|p| p.ends_with("Contents/MacOS")) {
                exe.with_file_name("agenthub-cli")
            } else {
                exe
            };
            command(exe.to_str()?)
        })
        .map_or_else(
            || json!({}),
            |cmd| {
                json!({"hooks":{"PermissionRequest":[{
                    "matcher":"^(Bash|apply_patch)$",
                    "hooks":[{"type":"command","command":cmd,"timeout":90}]
                }]}})
            },
        )
}

fn command(exe: &str) -> Option<String> {
    if !Path::new(exe).is_absolute() || exe.chars().any(char::is_control) {
        return None;
    }
    #[cfg(windows)]
    {
        let exe = exe.strip_prefix(r"\\?\").unwrap_or(exe);
        if exe.contains(['"', '%', '!', '^', '&', '|', '<', '>'])
            || resume::local_dir(exe).is_none()
        {
            return None;
        }
        Some(format!(r#""{exe}" hook codex"#))
    }
    #[cfg(unix)]
    {
        Some(format!("'{}' hook codex", exe.replace('\'', "'\\''")))
    }
}

fn parse(event: &Value) -> Option<(&str, &str, Value)> {
    if event["hook_event_name"] != "PermissionRequest"
        || !event["agent_id"].is_null()
        || !event["agent_type"].is_null()
        || !event["parent_thread_id"].is_null()
    {
        return None;
    }
    let id = event["session_id"].as_str().filter(|s| is_thread_id(s))?;
    let turn = event["turn_id"].as_str().filter(|s| identifier(s))?;
    let cwd = event["cwd"]
        .as_str()
        .filter(|s| resume::local_dir(s).is_some())?;
    let tool = match event["tool_name"].as_str()? {
        "Bash" => "执行命令",
        "apply_patch" => "修改文件",
        _ => return None,
    };
    let fields = event["tool_input"].as_object()?;
    if !fields
        .keys()
        .all(|k| matches!(k.as_str(), "command" | "description"))
    {
        return None;
    }
    let cmd = fields.get("command")?.as_str()?.trim_end_matches('\n');
    let note = match fields.get("description") {
        None | Some(Value::Null) => "",
        Some(v) => v.as_str()?,
    };
    let detail = format!("范围　仅允许本次{tool}\n目录　{cwd}\n说明　{note}\n操作\n{cmd}");
    if cmd.trim().is_empty() || detail.encode_utf16().count()>4096 ||
       detail.chars().any(|c| (c.is_control() && c!='\n')||matches!(c,'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')) {return None;}
    let lower = detail.to_ascii_lowercase();
    if [
        "authorization",
        "password",
        "bearer ",
        "api_key",
        "private key",
        "access_token",
        "ghp_",
        "sk-proj-",
        "secret",
        "token=",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return None;
    }
    Some((
        id,
        cwd,
        json!({"status":"approval","summary":format!("Codex 请求{tool}"),
        "detail":detail,"sourceId":format!("codex:{}",id.to_ascii_lowercase()),
        "turnId":turn,"liveHook":true,"watchBound":true,"canReply":false,"canText":false}),
    ))
}

/// On timeout, disconnection, malformed input, or no active observation,
/// return no decision and let the original client's approval flow proceed.
pub(crate) fn hook(event: Value) -> Value {
    let epoch = EPOCH.load(Ordering::Acquire);
    let Some((id, cwd, card)) = parse(&event) else {
        return json!({});
    };
    if !enabled(epoch) {
        return json!({});
    }
    let Ok(_lease) = resume::Lease::claim(id) else {
        return json!({});
    };
    let (conn, token) = bridge::connect("Codex", cwd, project(cwd), card);
    let start = Instant::now();
    let mut output = json!({});
    while !token.is_empty() && enabled(epoch) && start.elapsed() < Duration::from_secs(75) {
        match conn.rx.recv_timeout(Duration::from_millis(400)) {
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Ok(Action::Approve { allow, request }) if request == token && enabled(epoch) => {
                let decision = if allow {
                    json!({"behavior":"allow"})
                } else {
                    json!({"behavior":"deny","message":"User declined in AgentHub."})
                };
                output = json!({"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":decision}});
            }
            _ => {}
        }
        break;
    }
    if output.get("hookSpecificOutput").is_some() {
        bridge::update(
            &conn.id,
            json!({"status":"done","summary":"已提交本次审批，请在 Codex 查看执行结果。","detail":"","readonly":true}),
        );
    }
    bridge::closed(&conn.id);
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_permission_only() {
        let mut e = json!({"session_id":"abcdef00-1234-4567-89ab-0123456789ab","turn_id":"turn-1",
            "cwd":env::current_dir().unwrap(),"tool_name":"Bash","tool_input":{"command":"echo ok"},"hook_event_name":"PermissionRequest"});
        assert!(parse(&e).is_some());
        for (k, v) in [
            ("hook_event_name", json!("PreToolUse")),
            ("agent_id", json!("sub")),
            ("tool_input", json!({"command":"echo x","scope":"session"})),
            ("tool_name", json!("mcp")),
        ] {
            let mut wrong = e.clone();
            wrong[k] = v;
            assert!(parse(&wrong).is_none());
        }
        e["tool_input"]["command"] = json!("echo \u{202e}cmd");
        assert!(parse(&e).is_none());
        assert!(command("relative-cli").is_none());
    }
}
