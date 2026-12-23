//! Pi and Step Code JSON-lines RPC. See earendil-works/pi and
//! stepfun-ai/Step-Code, packages/coding-agent/src/modes/rpc/rpc-mode.ts.
use super::*;

const UNBOUND: &str = "无法确认原会话或会话已变动，未发送。";
const INTERRUPTED: &str = "客户端未返回完整结果，请在原会话核对。没有自动重试。";
const MAX_TEXT: usize = 16_384;

// Pin both the profile and the full session path. Passing an ID here would
// allow Pi's prefix lookup and cross-workspace fallback.
fn configure(cmd: &mut Command, file: &Path, step: bool) -> ResultA<()> {
    let sessions = file.ancestors().nth(2).ok_or(UNBOUND)?;
    if !file.is_absolute()
        || sessions.file_name().is_none_or(|s| s != "sessions")
        || file.extension().is_none_or(|e| e != "jsonl")
    {
        return Err(UNBOUND);
    }
    let profile = sessions.parent().ok_or(UNBOUND)?;
    cmd.args([
        "--mode",
        "rpc",
        "--no-tools",
        "--no-extensions",
        "--no-prompt-templates",
        "--no-skills",
        "--no-context-files",
        // Pi's --no-approve refuses project trust for this run.
        "--no-approve",
    ]);
    if step {
        // Step exposes the profile path via its environment, not a CLI flag.
        cmd.env("STEP_CODING_AGENT_DIR", profile)
            .env_remove("STEP_CODING_AGENT_SESSION_DIR")
            .arg("--no-update-check");
    } else {
        cmd.args(["--no-mcp", "--agent-dir"]).arg(profile);
    }
    cmd.arg("--session").arg(file);
    Ok(())
}

fn matches_state(response: &Value, id: &str, file: &Path) -> bool {
    let state = &response["data"];
    response["type"] == "response"
        && response["id"] == "verify"
        && response["command"] == "get_state"
        && response["success"] == true
        && state["sessionId"] == id
        && state["sessionFile"].as_str().map(Path::new) == Some(file)
        && state["isStreaming"] == false
        && state["isCompacting"] == false
        && state["pendingMessageCount"] == 0
        && state["messageCount"].as_u64().is_some_and(|n| n > 0)
}

#[derive(Default)]
struct Turn {
    step: bool,
    accepted: bool,
    legacy: bool,
    answer: Option<String>,
    aborted: bool,
}

#[derive(PartialEq, Debug)]
enum Event<'a> {
    Waiting,
    Accepted,
    Delta(&'a str),
    Complete(String),
    Cancelled,
}

impl Turn {
    fn event<'a>(&mut self, v: &'a Value) -> ResultA<Event<'a>> {
        let kind = v["type"].as_str().ok_or(INTERRUPTED)?;
        match kind {
            "response" => {
                if self.accepted || v["id"] != "reply" || v["command"] != "prompt" {
                    return Err(INTERRUPTED);
                }
                if v["success"] != true {
                    return Err("客户端未接受消息，请检查原客户端的模型和登录状态。");
                }
                self.legacy = !self.step && v.get("data").is_none();
                if v.get("data").is_some() && v["data"]["disposition"] != "started" {
                    return Err(INTERRUPTED);
                }
                self.accepted = true;
                return Ok(Event::Accepted);
            }
            "extension_ui_request" | "tool_execution_start" => return Err(INTERRUPTED),
            _ if !self.accepted => return Err(INTERRUPTED),
            "message_update" => {
                let delta = &v["assistantMessageEvent"];
                if delta["type"] == "text_delta" {
                    return Ok(Event::Delta(delta["delta"].as_str().ok_or(INTERRUPTED)?));
                }
            }
            "message_end" if v["message"]["role"] == "assistant" => {
                let message = &v["message"];
                self.aborted = message["stopReason"] == "aborted";
                self.answer = None;
                if message["stopReason"] == "stop" {
                    let blocks = message["content"].as_array().ok_or(INTERRUPTED)?;
                    let answer: String = blocks
                        .iter()
                        .filter(|b| b["type"] == "text")
                        .filter_map(|b| b["text"].as_str())
                        .flat_map(str::chars)
                        .take(MAX_TEXT)
                        .collect();
                    if !answer.trim().is_empty() {
                        self.answer = Some(answer);
                    }
                }
            }
            // A run can retry after agent_end. Modern Pi emits agent_settled
            // after all work and session writes. Older RPC used agent_end.
            "agent_end" if self.legacy && v["willRetry"] != true => return self.finish(),
            "agent_settled" => {
                if self.step && !v["failure"].is_null() {
                    return Err(INTERRUPTED);
                }
                // Step omits aborted on successful runs.
                if !self.step || v.get("aborted").is_some() {
                    self.aborted |= v["aborted"].as_bool().ok_or(INTERRUPTED)?;
                }
                return self.finish();
            }
            _ => {}
        }
        Ok(Event::Waiting)
    }

    fn finish(&mut self) -> ResultA<Event<'static>> {
        if self.aborted {
            return Ok(Event::Cancelled);
        }
        self.answer.take().map(Event::Complete).ok_or(INTERRUPTED)
    }
}

pub(super) fn run(t: &native::Target, path: &Path, c: &Connection, message: String) -> ResultA<()> {
    if !matches!(t.agent.as_str(), "Pi" | "Step Code") || message.trim().is_empty() {
        return Err(UNBOUND);
    }
    let file = t.current()?.ok_or(UNBOUND)?;
    let mut cmd = Wire::command(path)?;
    let step = t.agent == "Step Code";
    configure(&mut cmd, &file, step)?;
    let w = Wire::start_process(cmd, Path::new(&t.cwd), false)?;
    w.tx.try_send(json!({"id":"verify","type":"get_state"}))
        .map_err(|_| UNBOUND)?;
    let state =
        w.rx.recv_timeout(Duration::from_secs(45))
            .map_err(|_| UNBOUND)?;
    if !matches_state(&state, &t.sid, &file)
        || !bridge::can_receive()
        || t.current()?.as_deref() != Some(file.as_path())
    {
        return Err(UNBOUND);
    }
    w.tx.try_send(json!({"id":"reply","type":"prompt","message":message}))
        .map_err(|_| UNBOUND)?;
    let mut turn = Turn {
        step,
        ..Turn::default()
    };
    let mut partial = String::new();
    let mut remaining = MAX_TEXT;
    let mut draw = Instant::now();
    loop {
        let v =
            w.rx.recv_timeout(Duration::from_secs(1200))
                .map_err(|_| INTERRUPTED)?;
        match turn.event(&v)? {
            Event::Waiting => {}
            Event::Accepted => {
                bridge::update(
                    &c.id,
                    json!({"sourceId":t.source,"status":"running","summary":format!("正在等待 {} 回复…",t.agent),"detail":"","petActivity":"thinking"}),
                );
                bridge::chat(&c.id, "user", &message);
            }
            Event::Delta(text) => {
                for ch in text.chars().take(remaining) {
                    partial.push(ch);
                    remaining -= 1;
                }
                if draw.elapsed() >= Duration::from_millis(140) {
                    bridge::update(
                        &c.id,
                        json!({"summary":"正在回复…","detail":partial,"petActivity":"writing"}),
                    );
                    draw = Instant::now();
                }
            }
            Event::Cancelled => {
                bridge::update(
                    &c.id,
                    json!({"status":"cancelled","summary":"本轮任务已取消","readonly":true}),
                );
                return Ok(());
            }
            Event::Complete(answer) => {
                bridge::chat(&c.id, "assistant", &answer);
                bridge::update(
                    &c.id,
                    json!({"status":"done","summary":format!("{} 已回复",t.agent),"detail":answer,"readonly":true}),
                );
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> PathBuf {
        env::temp_dir().join("Pi Profile/sessions/project/date_sid.jsonl")
    }

    #[test]
    fn explicit_session_and_profile_no_tool_execution() {
        let mut cmd = Command::new("pi");
        assert!(configure(&mut cmd, Path::new("sid"), false).is_err());
        let path = file();
        configure(&mut cmd, &path, false).unwrap();
        let args: Vec<_> = cmd.get_args().collect();
        assert!(args.windows(2).any(|a| a[0] == "--session" && a[1] == path));
        assert!(args
            .windows(2)
            .any(|a| a[0] == "--agent-dir" && a[1] == path.ancestors().nth(3).unwrap()));
        for flag in ["--no-extensions", "--no-tools", "--no-mcp", "--no-approve"] {
            assert!(args.iter().any(|a| *a == flag));
        }
    }

    #[test]
    fn step_uses_its_own_profile_and_waits_for_settlement() {
        let mut cmd = Command::new("step");
        let path = file();
        configure(&mut cmd, &path, true).unwrap();
        assert!(cmd
            .get_envs()
            .any(|(k, v)| k == "STEP_CODING_AGENT_DIR"
                && v.map(Path::new) == path.ancestors().nth(3)));
        assert!(cmd.get_args().any(|v| v == "--no-tools"));
        assert!(!cmd
            .get_args()
            .any(|v| v == "--agent-dir" || v == "--no-mcp"));
        let mut turn = Turn {
            step: true,
            ..Turn::default()
        };
        assert_eq!(
            turn.event(&json!({"type":"response","command":"prompt","success":true,"id":"reply"})),
            Ok(Event::Accepted)
        );
        turn.event(
            &json!({"type":"message_end","message":{"role":"assistant","stopReason":"stop",
            "content":[{"type":"text","text":"step reply"}]}}),
        )
        .unwrap();
        assert_eq!(turn.event(&json!({"type":"agent_end"})), Ok(Event::Waiting));
        assert_eq!(
            turn.event(&json!({"type":"agent_settled"})),
            Ok(Event::Complete("step reply".to_owned()))
        );
    }

    #[test]
    fn verify_exact_nonempty_idle_session_before_sending() {
        let state = json!({"type":"response","id":"verify","command":"get_state","success":true,
            "data":{"sessionId":"sid","sessionFile":file(),"messageCount":2,
                "isStreaming":false,"isCompacting":false,"pendingMessageCount":0}});
        assert!(matches_state(&state, "sid", &file()));
        assert!(!matches_state(&state, "other", &file()));
        assert!(!matches_state(
            &state,
            "sid",
            &file().with_file_name("other_sid.jsonl")
        ));
        for (key, value) in [
            ("isStreaming", json!(true)),
            ("isCompacting", json!(true)),
            ("pendingMessageCount", json!(1)),
            ("messageCount", json!(0)),
            ("sessionFile", Value::Null),
        ] {
            let mut invalid = state.clone();
            invalid["data"][key] = value;
            assert!(!matches_state(&invalid, "sid", &file()));
        }
    }

    fn accept() -> Value {
        json!({"type":"response","id":"reply","command":"prompt","success":true,"data":{"disposition":"started"}})
    }

    #[test]
    fn accepts_only_this_prompt_and_disallows_tools() {
        for disposition in ["queued", "handled"] {
            let mut v = accept();
            v["data"]["disposition"] = json!(disposition);
            assert!(Turn::default().event(&v).is_err());
        }
        let mut v = accept();
        v["id"] = json!("foreign");
        assert!(Turn::default().event(&v).is_err());
        let mut turn = Turn::default();
        assert_eq!(turn.event(&accept()), Ok(Event::Accepted));
        assert!(turn.event(&json!({"type":"tool_execution_start"})).is_err());
        assert!(turn.event(&json!({"type":"extension_ui_request"})).is_err());
    }

    #[test]
    fn streams_text_and_waits_for_authoritative_settled_reply() {
        let mut turn = Turn::default();
        assert_eq!(turn.event(&accept()), Ok(Event::Accepted));
        for (kind, expected) in [
            ("thinking_delta", Event::Waiting),
            ("text_delta", Event::Delta("partial")),
        ] {
            let v = json!({"type":"message_update","assistantMessageEvent":{"type":kind,"delta":"partial"}});
            assert_eq!(turn.event(&v), Ok(expected));
        }
        let end = json!({"type":"agent_end","willRetry":false});
        let settled = json!({"type":"agent_settled","aborted":false});
        assert_eq!(
            turn.event(
                &json!({"type":"message_end","message":{"role":"assistant","stopReason":"stop",
            "content":[{"type":"thinking","thinking":"private"},{"type":"text","text":"final"}]}})
            ),
            Ok(Event::Waiting)
        );
        assert_eq!(turn.event(&end), Ok(Event::Waiting));
        assert_eq!(turn.event(&settled), Ok(Event::Complete("final".into())));
    }

    #[test]
    fn provider_failure_or_aborted_run_is_not_success() {
        let mut turn = Turn::default();
        turn.event(&accept()).unwrap();
        turn.event(
            &json!({"type":"message_end","message":{"role":"assistant","stopReason":"error"}}),
        )
        .unwrap();
        assert!(turn
            .event(&json!({"type":"agent_settled","aborted":false}))
            .is_err());
        assert_eq!(
            turn.event(&json!({"type":"agent_settled","aborted":true})),
            Ok(Event::Cancelled)
        );
    }
}
