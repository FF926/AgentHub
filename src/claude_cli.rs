//! AgentHub-owned Claude Code conversations. Each turn owns its process and
//! stdio pipes. No global hook installation, shell interpolation or auto-approval.
use crate::bridge::{self, Action, Connection};
use serde_json::{json, Value};
use std::{
    env,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};

const AGENT: &str = "Claude Code";
const DISCONNECTED: &str = "Claude Code 通信中断，请检查登录、CLI 版本及会话状态。";
const INVALID: &str = "Claude Code 返回的会话、目录或权限与预期不符，已中止。";
const WAIT: Duration = Duration::from_secs(600);
const MAX_LINE: u64 = 4 * 1024 * 1024;
type Failure = &'static str;

fn native(path: &Path) -> bool {
    #[cfg(windows)]
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !path
            .metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
        {
            return false;
        }
    }
    path.is_absolute() && path.is_file()
}

pub(crate) fn executable() -> Option<PathBuf> {
    if let Some(path) = env::var_os("AGENTHUB_CLAUDE").map(PathBuf::from) {
        return native(&path).then_some(path);
    }
    let mut dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        dirs.push(PathBuf::from(home).join(".local/bin"));
    }
    #[cfg(windows)]
    if let Some(app) = env::var_os("APPDATA") {
        dirs.push(PathBuf::from(app).join("npm"))
    }
    #[cfg(unix)]
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    for dir in dirs.into_iter().filter(|d| d.is_absolute()) {
        let path = dir.join(if cfg!(windows) {
            "claude.exe"
        } else {
            "claude"
        });
        if native(&path) {
            return Some(path);
        }
        // The npm shim on Windows is a .cmd file. Resolve its bundled
        // native binary instead of involving a shell in the command line.
        #[cfg(windows)]
        for arch in [
            if cfg!(target_arch = "aarch64") {
                "arm64"
            } else {
                "x64"
            },
            "x64",
        ] {
            for sub in [
                "node_modules/@anthropic-ai",
                "node_modules/@anthropic-ai/claude-code/node_modules/@anthropic-ai",
            ] {
                let path = dir
                    .join(sub)
                    .join(format!("claude-code-win32-{arch}/claude.exe"));
                if native(&path) {
                    return Some(path);
                }
            }
        }
    }
    None
}
pub fn available() -> bool {
    executable().is_some()
}

fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn new_id() -> Result<String, Failure> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|_| "无法生成 Claude 会话编号")?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let mut s = format!("{:032x}", u128::from_be_bytes(b));
    for i in [20, 16, 12, 8] {
        s.insert(i, '-')
    }
    Ok(s)
}
pub fn start(cwd: String, session: Option<String>, text: String) -> Result<(), String> {
    let exe = executable()
        .ok_or("没有找到 Claude Code，请安装并登录原生 CLI，或设置 AGENTHUB_CLAUDE 绝对路径。")?;
    let dir = Path::new(&cwd);
    if !dir.is_absolute()
        || !dir.is_dir()
        || cwd.chars().any(char::is_control)
        || !valid_text(&text)
    {
        return Err("请选择可信的本地目录并填写有效消息。".into());
    }
    let resume = session.is_some();
    let sid = match session {
        Some(s) if uuid(&s) => s,
        Some(_) => return Err("这条记录没有有效的 Claude Code 会话编号，无法续聊。".into()),
        None => new_id()?,
    };
    let project = dir.file_name().and_then(|s| s.to_str()).unwrap_or(&cwd);
    let conn = bridge::connect(AGENT, &cwd, project);
    if conn.id.is_empty() || matches!(conn.rx.try_recv(), Err(mpsc::TryRecvError::Disconnected)) {
        return Err("建立 Claude Code 会话失败，请退出演示后重试。".into());
    }
    let id = conn.id.clone();
    bridge::update(
        &id,
        json!({"sourceId":format!("claude:{sid}"),"summary":"正在启动 Claude Code…"}),
    );
    thread::Builder::new()
        .name("claude-conversation".into())
        .spawn(move || {
            let state = Session {
                exe,
                cwd,
                sid,
                conn,
            };
            match state.run(resume, text) {
                Err(e) => bridge::report(&state.conn.id, e),
                Ok(()) => bridge::closed(&state.conn.id),
            }
        })
        .map_err(|_| {
            bridge::closed(&id);
            "无法创建 Claude Code 工作线程".to_string()
        })?;
    Ok(())
}

fn valid_text(text: &str) -> bool {
    !text.trim().is_empty() && !text.contains('\0') && text.len() <= 32768
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
struct Channel {
    child: Process,
    send: Option<SyncSender<Value>>,
    events: Receiver<Value>,
}
impl Channel {
    fn launch(owner: &Session, resume: bool) -> Result<Self, Failure> {
        let mut cmd = Command::new(&owner.exe);
        // Only offer the question tool. Host answers are scoped to the original
        // control request; no command, file, MCP or shell access is granted.
        cmd.args([
            "-p",
            "--verbose",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--permission-prompt-tool",
            "stdio",
            "--permission-mode",
            "default",
            "--setting-sources",
            "user",
            "--safe-mode",
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--tools",
            "AskUserQuestion",
            "--settings",
            r#"{"permissions":{"ask":["AskUserQuestion"]}}"#,
            if resume { "--resume" } else { "--session-id" },
            &owner.sid,
        ])
        .current_dir(&owner.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = Process(
            cmd.spawn()
                .map_err(|_| "启动 Claude Code 失败，请检查可执行文件与工作目录。")?,
        );
        let mut input = child.0.stdin.take().ok_or(DISCONNECTED)?;
        let mut output = BufReader::new(child.0.stdout.take().ok_or(DISCONNECTED)?);
        let (send, read) = mpsc::sync_channel::<Value>(3);
        let (pipe, events) = mpsc::sync_channel(8);
        thread::Builder::new()
            .name("claude-input".into())
            .spawn(move || {
                for v in read {
                    if writeln!(input, "{v}").and_then(|_| input.flush()).is_err() {
                        break;
                    }
                }
            })
            .map_err(|_| DISCONNECTED)?;
        thread::Builder::new()
            .name("claude-output".into())
            .spawn(move || {
                let mut line = Vec::new();
                loop {
                    line.clear();
                    let Ok(n) = (&mut output)
                        .take(MAX_LINE + 1)
                        .read_until(b'\n', &mut line)
                    else {
                        break;
                    };
                    if n == 0 || n as u64 > MAX_LINE || line.last() != Some(&b'\n') {
                        break;
                    }
                    if line.iter().all(u8::is_ascii_whitespace) {
                        continue;
                    }
                    let Ok(v) = serde_json::from_slice::<Value>(&line) else {
                        break;
                    };
                    if !v.is_object() || pipe.send(v).is_err() {
                        break;
                    }
                }
            })
            .map_err(|_| DISCONNECTED)?;
        Ok(Self {
            child,
            send: Some(send),
            events,
        })
    }
    fn put(&self, msg: Value) -> Result<(), Failure> {
        self.send
            .as_ref()
            .ok_or(DISCONNECTED)?
            .try_send(msg)
            .map_err(|_| DISCONNECTED)
    }
    fn finish(&mut self) -> Result<(), Failure> {
        // Close stdin so Claude can write the transcript before --resume.
        self.send.take();
        let end = Instant::now() + Duration::from_secs(12);
        loop {
            if let Some(status) = self.child.0.try_wait().map_err(|_| DISCONNECTED)? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(DISCONNECTED)
                };
            }
            if Instant::now() >= end {
                return Err("Claude Code 保存会话超时，请在客户端确认结果。");
            }
            for _ in self.events.try_iter().take(8) {}
            thread::sleep(Duration::from_millis(30))
        }
    }
}

struct Session {
    exe: PathBuf,
    cwd: String,
    sid: String,
    conn: Connection,
}

impl Session {
    fn run(&self, mut resume: bool, mut text: String) -> Result<(), Failure> {
        loop {
            let delta = self.turn(resume, &text)?;
            let req = bridge::update(&self.conn.id, delta);
            if req.is_empty() {
                return Ok(());
            }
            // No CLI process, timer or active polling between user messages.
            let Ok(Action::Send {
                text: next,
                request,
            }) = self.conn.rx.recv()
            else {
                return Ok(());
            };
            if req != request || !valid_text(&next) {
                return Err(INVALID);
            }
            text = next;
            resume = true;
        }
    }
    fn turn(&self, resume: bool, text: &str) -> Result<Value, Failure> {
        let mut conn = Channel::launch(self, resume)?;
        conn.put(json!({"type":"user","message":{"role":"user","content":text}}))?;
        let end = Instant::now() + WAIT;
        let mut initialized = false;
        loop {
            if Instant::now() >= end {
                return Err("Claude Code 本轮超时，请在客户端确认结果。");
            }
            let event = conn
                .events
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .map_err(|e| match e {
                    mpsc::RecvTimeoutError::Timeout => "Claude Code 本轮超时，请在客户端确认结果。",
                    mpsc::RecvTimeoutError::Disconnected => DISCONNECTED,
                })?;
            let ty = event["type"].as_str().ok_or(INVALID)?;
            if let Some(s) = event["session_id"].as_str() {
                if s != self.sid {
                    return Err(INVALID);
                }
            }
            match ty {
                "system" if event["subtype"] == "init" => {
                    let reported = event["cwd"].as_str().ok_or(INVALID)?;
                    if initialized
                        || event["session_id"] != self.sid
                        || event["permissionMode"] != "default"
                        || !event["tools"]
                            .as_array()
                            .is_some_and(|v| v.iter().all(|n| n == "AskUserQuestion"))
                        || !same_dir(Path::new(reported), Path::new(&self.cwd))
                    {
                        return Err(INVALID);
                    }
                    initialized = true;
                    bridge::chat(&self.conn.id, "user", text);
                    bridge::update(
                        &self.conn.id,
                        json!({"status":"running","summary":"Claude Code 正在处理…","detail":"对话模式 · 不执行文件操作或命令"}),
                    );
                }
                "control_request" if initialized => {
                    let id = event["request_id"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() < 256)
                        .ok_or(INVALID)?;
                    let response = self.answer(&event["request"]);
                    conn.put(json!({"type":"control_response","response":{"subtype":"success","request_id":id,"response":response}}))?;
                    if let Some(text) = response["updatedInput"]["answers"]
                        .as_object()
                        .and_then(|answers| answers.values().next()?.as_str())
                    {
                        bridge::chat_ephemeral(&self.conn.id, "user", text);
                    }
                }
                "rate_limit_event" => {
                    let delta = crate::usage::claude_limits(&event, bridge::now());
                    if delta.as_object().is_some_and(|v| !v.is_empty()) {
                        bridge::account(AGENT, delta);
                    }
                }
                "result" => {
                    if event["subtype"] != "success" || event["is_error"] != false {
                        return Err(
                            "Claude Code 未完成本轮。请检查登录、模型额度及目标会话是否仍可续聊。",
                        );
                    }
                    if !initialized || event["session_id"] != self.sid {
                        return Err(INVALID);
                    }
                    let answer = event["result"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .ok_or("Claude Code 未返回可显示的回答。")?;
                    let mut delta = json!({"status":"done","summary":answer,"detail":answer,"canReply":true,"canText":true,"tokens":tokens(&event)});
                    // The CLI may report a list-price estimate even on subscription plans.
                    // Only forward its own USD field, never infer a price from tokens.
                    if let Some(cost) = event["total_cost_usd"]
                        .as_f64()
                        .filter(|v| v.is_finite() && *v >= 0.0)
                    {
                        delta["costUsd"] = json!(cost);
                    }
                    conn.finish()?;
                    bridge::chat(&self.conn.id, "assistant", answer);
                    return Ok(delta);
                }
                _ => {}
            }
        }
    }
    fn answer(&self, req: &Value) -> Value {
        let deny = json!({"behavior":"deny","message":"AgentHub could not confirm this request."});
        let Some((q, opts, detail)) = question(req) else {
            return deny;
        };
        bridge::chat_ephemeral(&self.conn.id, "assistant", q);
        let id = bridge::update(
            &self.conn.id,
            json!({"status":"question","summary":q,"detail":detail,"options":opts,"canText":true}),
        );
        if id.is_empty() {
            return deny;
        }
        let result = self.conn.rx.recv_timeout(Duration::from_secs(90));
        if let Ok(Action::Send { text, request }) = result {
            if request == id && valid_text(&text) {
                let mut updated = req["input"].clone();
                updated["answers"] = json!({(q):text});
                return json!({"behavior":"allow","updatedInput":updated});
            }
        }
        bridge::update(
            &self.conn.id,
            json!({"status":"running","summary":"问题未及时回答，本次请求已拒绝。","detail":""}),
        );
        deny
    }
}
fn same_dir(a: &Path, b: &Path) -> bool {
    a.is_absolute()
        && b.is_absolute()
        && (a == b || matches!((a.canonicalize(),b.canonicalize()),(Ok(a),Ok(b)) if a==b))
}
fn question(req: &Value) -> Option<(&str, Vec<&str>, String)> {
    if req["subtype"] != "can_use_tool"
        || req["tool_name"] != "AskUserQuestion"
        || !req["mcp_server"].is_null()
    {
        return None;
    }
    let input = &req["input"];
    if input
        .as_object()?
        .keys()
        .any(|k| !matches!(k.as_str(), "questions" | "metadata"))
    {
        return None;
    }
    let [item] = input["questions"].as_array()?.as_slice() else {
        return None;
    };
    if !matches!(item.get("multiSelect"), None | Some(Value::Bool(false))) {
        return None;
    }
    let plain = |s: &str, n: usize| {
        !s.trim().is_empty()
            && s.chars().count() <= n
            && !s.chars().any(|c| {
                c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
    };
    let q = item["question"].as_str()?;
    let choices = item["options"].as_array()?;
    if !plain(q, 350) || !(2..=4).contains(&choices.len()) {
        return None;
    }
    let mut opts = vec![];
    let mut detail = q.to_owned();
    for ch in choices {
        let label = ch["label"].as_str()?;
        let desc = ch["description"].as_str().unwrap_or_default();
        if !plain(label, 96)
            || opts.contains(&label)
            || label.trim() != label
            || ch.get("preview").is_some()
            || ch.get("markdown").is_some()
            || (!desc.is_empty() && !plain(desc, 512))
        {
            return None;
        }
        opts.push(label);
        detail.push_str(&format!("\n{}. {label}  {desc}", opts.len()));
    }
    if detail.encode_utf16().count() > 4096 {
        return None;
    }
    Some((q, opts, detail))
}

fn tokens(event: &Value) -> u64 {
    // Claude's result.usage covers the latest turn, while modelUsage includes
    // earlier resumed turns. Never add these two counters.
    let sum = |v: &Value, fields: [&str; 4]| {
        fields
            .into_iter()
            .filter_map(|key| v[key].as_u64())
            .fold(0_u64, u64::saturating_add)
    };
    let count = event["modelUsage"]
        .as_object()
        .into_iter()
        .flat_map(|map| map.values())
        .map(|v| {
            sum(
                v,
                [
                    "inputTokens",
                    "outputTokens",
                    "cacheReadInputTokens",
                    "cacheCreationInputTokens",
                ],
            )
        })
        .fold(0_u64, u64::saturating_add);
    if count > 0 {
        count
    } else {
        sum(
            &event["usage"],
            [
                "input_tokens",
                "output_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uuid_only_never_resume_latest_or_accept_flags() {
        assert!(uuid(&new_id().unwrap()));
        for s in [
            "latest",
            "--help",
            "../../session",
            "00000000-aaaa-bbbb-cccc-dddddddddddd/",
        ] {
            assert!(!uuid(s))
        }
        assert!(!valid_text("   "));
    }
    #[test]
    fn only_a_single_ask_user_question_is_answerable() {
        let q = json!({"question":"选择图层？","options":[{"label":"地图"},{"label":"影像"}]});
        let request = json!({"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[q]}});
        assert_eq!(question(&request).unwrap().1, ["地图", "影像"]);
        let mut bad = request.clone();
        bad["tool_name"] = json!("Bash");
        assert!(question(&bad).is_none());
        bad = request.clone();
        bad["input"]["questions"] = json!([q, q]);
        assert!(question(&bad).is_none());
        bad = request;
        bad["input"]["questions"][0]["multiSelect"] = json!(true);
        assert!(question(&bad).is_none());
    }
    #[test]
    fn resumed_tokens_not_counted_twice() {
        let v = json!({"modelUsage":{"a":{"inputTokens":3,"outputTokens":6},"b":{"inputTokens":2,"cacheReadInputTokens":4,"cacheCreationInputTokens":7}},"usage":{"input_tokens":1}});
        assert_eq!(tokens(&v), 22);
        assert_eq!(tokens(&v["usage"]), 0);
        assert_eq!(
            tokens(&json!({"usage":{"input_tokens":3,"output_tokens":5}})),
            8
        )
    }
}
