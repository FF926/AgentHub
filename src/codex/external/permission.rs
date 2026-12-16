//! Optional permission hook for clients with no shared app-server.
//! This never handles PreToolUse or changes the model's arguments or policy.
use super::*;
use crate::bridge::Action;
use crate::claude::{approval_detail, approval_target};
use std::env;

const LIMIT: Duration = Duration::from_secs(75);
const POLL: Duration = Duration::from_millis(400);

fn wait_slice(deadline: Instant, now: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(now)
        .filter(|d| !d.is_zero())
        .map(|remaining| remaining.min(POLL))
}

// The native prompt may have been handled while the receiving thread slept.
// Recheck the channel and observation generation, then the monotonic clock.
fn decision(
    token: &str,
    action: Action,
    deadline: Instant,
    live: impl FnOnce() -> bool,
    now: impl FnOnce() -> Instant,
) -> Option<Value> {
    let Action::Approve { allow, request } = action else {
        return None;
    };
    if token.is_empty() || request != token || !live() || now() >= deadline {
        return None;
    }
    let result = if allow {
        json!({"behavior":"allow"})
    } else {
        json!({"behavior":"deny","message":"User declined in AgentHub."})
    };
    Some(json!({"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":result}}))
}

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
    let cmd = fields.get("command")?.as_str()?;
    let note = match fields.get("description") {
        None | Some(Value::Null) => "",
        Some(v) => v.as_str()?,
    };
    let params = serde_json::to_string_pretty(&event["tool_input"]).ok()?;
    let detail = format!("范围　仅允许本次{tool}\n目录　{cwd}\n参数\n{params}");
    if !approval_detail(cmd)
        || (!note.is_empty() && !approval_detail(note))
        || !approval_detail(&detail)
    {
        return None;
    }
    let target = if tool == "修改文件" {
        cmd.lines()
            .find_map(|line| {
                ["*** Add File: ", "*** Update File: ", "*** Delete File: "]
                    .into_iter()
                    .find_map(|prefix| line.strip_prefix(prefix))
            })
            .unwrap_or(cmd)
    } else {
        cmd
    };
    Some((
        id,
        cwd,
        json!({"status":"approval","summary":format!("Codex 请求{tool}"),
        "approvalTarget":approval_target(tool, target), "canReturn":true,
        "detail":detail,"sourceId":format!("codex:{}",id.to_ascii_lowercase()),
        "turnId":turn,"liveHook":true,"watchBound":true,"canReply":false,"canText":false}),
    ))
}

/// On timeout, disconnection, malformed input, or no active observation,
/// return no decision and let the original client's approval flow proceed.
pub(crate) fn hook(event: Value, connected: impl Fn() -> bool) -> Value {
    let epoch = EPOCH.load(Ordering::Acquire);
    let Some((id, cwd, mut card)) = parse(&event) else {
        return json!({});
    };
    let live = || connected() && enabled(epoch);
    if !live() {
        return json!({});
    }
    let Ok(_lease) = resume::Lease::claim(id) else {
        return json!({});
    };
    let deadline = Instant::now() + LIMIT;
    card["deadlineMs"] = json!(bridge::deadline_ms(LIMIT));
    let (conn, token) = bridge::connect("Codex", cwd, project(cwd), card);
    let mut received = None;
    while !token.is_empty() && live() {
        let Some(wait) = wait_slice(deadline, Instant::now()) else {
            break;
        };
        match conn.rx.recv_timeout(wait) {
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            action => received = action.ok(),
        }
        break;
    }
    // Closing the UI may block on the hub lock. Check freshness *after* it,
    // immediately before producing the native decision.
    bridge::closed(&conn.id);
    received
        .and_then(|action| decision(&token, action, deadline, live, Instant::now))
        .unwrap_or_else(|| json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_wait_and_final_check_never_extend_the_deadline() {
        let now = Instant::now();
        let end = now + LIMIT;
        let tick = Duration::from_nanos(1);
        assert_eq!(wait_slice(end, now), Some(POLL));
        assert_eq!(wait_slice(end, end - tick), Some(tick));
        assert_eq!(wait_slice(end, end), None);
        assert_eq!(wait_slice(end, end + tick), None);
        assert!(decision(
            "original",
            Action::ReturnNative {
                request: "original".into()
            },
            end,
            || true,
            || now
        )
        .is_none());
        for allow in [true, false] {
            let action = Action::Approve {
                allow,
                request: "original".into(),
            };
            let reply = |at, id, live| decision(id, action.clone(), end, || live, || at);
            let result = reply(end - tick, "original", true).unwrap();
            assert_eq!(
                result["hookSpecificOutput"]["decision"]["behavior"],
                if allow { "allow" } else { "deny" }
            );
            assert!(reply(end, "original", true).is_none());
            assert!(reply(end + tick, "original", true).is_none());
            assert!(reply(now, "stale", true).is_none());
            assert!(reply(now, "original", false).is_none());
        }
    }

    #[test]
    fn narrow_permission_only() {
        let mut e = json!({"session_id":"abcdef00-1234-4567-89ab-0123456789ab","turn_id":"turn-1",
            "cwd":env::current_dir().unwrap(),"tool_name":"Bash","tool_input":{"command":"echo ok"},"hook_event_name":"PermissionRequest"});
        let card = parse(&e).unwrap().2;
        assert_eq!(card["approvalTarget"], "执行命令 · echo ok");
        assert_eq!(card["canReturn"], true);
        assert_ne!(card["canSkip"], true);
        assert!(card["detail"]
            .as_str()
            .unwrap()
            .ends_with(&serde_json::to_string_pretty(&e["tool_input"]).unwrap()));
        for (k, v) in [
            ("hook_event_name", json!("PreToolUse")),
            ("agent_id", json!("sub")),
            ("tool_input", json!({"command":"echo x","scope":"session"})),
            (
                "tool_input",
                json!({"command":"echo x","description":"secret"}),
            ),
            (
                "tool_input",
                json!({"command":"echo x","description":"😀".repeat(2047)}),
            ),
            ("tool_input", json!({"command":"cat .env"})),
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
