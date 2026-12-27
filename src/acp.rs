//! ACP 1 sessions created by this client, plus explicitly selected, idle
//! sessions the original provider confirms it can restore.
//! We neither join an IDE process nor emulate its keyboard.
mod form;
mod restore;
pub(crate) mod native;
mod pi_rpc;
use crate::bridge::{self, Action, Connection};
pub use restore::{resolve_agy, resume_agy, resume_opencode};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};

const FAIL: &str = "ACP 客户端通信失败，请检查登录和版本。没有自动重试。";
const MAX: u64 = 2_097_152;
type ResultA<T> = Result<T, &'static str>;
fn dirs() -> Vec<PathBuf> {
    let mut d: Vec<_> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).filter(|v| v.is_absolute()).collect())
        .unwrap_or_default();
    if let Some(home) = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|x| x.is_absolute())
    {
        d.push(home.join(".local/bin"));
        d.push(home.join(".gemini/antigravity-cli/bin"));
    }
    #[cfg(windows)]
    if let Some(app) = env::var_os("APPDATA") {
        d.push(PathBuf::from(app).join("npm"));
    }
    #[cfg(unix)]
    d.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    d
}
fn valid(p: &Path) -> bool {
    if !p.is_absolute() || !p.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(windows)]
    {
        p.extension().is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    }
}
fn find(name: &str) -> Option<PathBuf> {
    dirs()
        .into_iter()
        .map(|d| d.join(format!("{}{}", name, env::consts::EXE_SUFFIX)))
        .find(|p| valid(p))
}

// The IDE also installs a launcher named agy. Reject that candidate and
// continue searching: shortcuts started from Finder/Explorer often don't
// inherit the PATH that points to the actual CLI.
fn agy_cli(p: &Path, explicit: bool) -> bool {
    if !valid(p) {
        return false;
    }
    let Ok(real) = fs::canonicalize(p) else {
        return false;
    };
    if real.components().any(|c| {
        c.as_os_str().to_str().is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "antigravity.app" | "antigravity ide.app" | "resources" | "antigravity ide"
            )
        })
    }) {
        return false;
    }
    // Allow a user-selected wrapper. For implicit discoveries, a shell
    // launcher must be Homebrew's antigravity-cli wrapper.
    if cfg!(unix) && !explicit {
        let mut bytes = [0; 4096];
        let Ok(n) = fs::File::open(real).and_then(|mut f| f.read(&mut bytes)) else {
            return false;
        };
        if bytes.starts_with(b"#!") {
            let script = String::from_utf8_lossy(&bytes[..n]);
            return script.contains("/Caskroom/antigravity-cli/") && script.contains("exec ");
        }
    }
    true
}
fn find_agy() -> Option<PathBuf> {
    if let Some(p) = env::var_os("AGENTHUB_AGY").map(PathBuf::from) {
        return agy_cli(&p, true).then_some(p);
    }
    let mut paths = dirs();
    #[cfg(windows)]
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        paths.push(PathBuf::from(local).join("agy/bin"));
    }
    // https://antigravity.google/docs/ide/extensions/vscode/
    // The extension may already have installed the shared agy backend.
    if let Some(base) = env::var_os("GEMINI_CLI_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|p| PathBuf::from(p).join(".gemini"))
        })
    {
        paths.push(base.join("bin"));
    }
    paths
        .into_iter()
        .map(|dir| dir.join(if cfg!(windows) { "agy.exe" } else { "agy" }))
        .find(|p| agy_cli(p, false))
}
fn js(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("js") || s.eq_ignore_ascii_case("mjs") || s.eq_ignore_ascii_case("cjs"))
}
pub(crate) fn opencode_path() -> Option<PathBuf> {
    if let Some(name) = env::var_os("AGENTHUB_OPENCODE") {
        let p = PathBuf::from(name);
        return valid(&p).then_some(p);
    }
    find("opencode").or_else(|| {
        let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
        let candidate = PathBuf::from(home).join(".opencode/bin")
            .join(format!("opencode{}", env::consts::EXE_SUFFIX));
        valid(&candidate).then_some(candidate)
    })
}

pub fn executable(agent: &str) -> Option<PathBuf> {
    let path = match agent {
        "Antigravity" => return find_agy(),
        "ZCode" => env::var_os("AGENTHUB_ZCODE_ACP")
            .map(PathBuf::from)
            .or_else(|| find("zcode-acp"))
            .or_else(|| {
                dirs()
                    .into_iter()
                    .map(|dir| dir.join("node_modules/zcode-acp-server/dist/cli.js"))
                    .find(|p| p.is_file())
            })?,
        _ => return None,
    };
    if agent == "ZCode" && js(&path) {
        return (path.is_absolute() && path.is_file() && find("node").is_some()).then_some(path);
    }
    valid(&path).then_some(path)
}
struct Wire {
    child: Child,
    rx: Receiver<Value>,
    tx: SyncSender<Value>,
}
impl Drop for Wire {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Wire {
    fn command(path: &Path) -> ResultA<Command> {
        Ok(if js(path) {
            let mut cmd = Command::new(find("node").ok_or(FAIL)?);
            cmd.arg(path);
            cmd
        } else {
            Command::new(path)
        })
    }

    fn spawn(agent: &str, path: &Path, cwd: &Path) -> ResultA<Self> {
        let mut cmd = Self::command(path)?;
        if agent == "Antigravity" {
            cmd.arg("acp").env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
        } else if agent == "OpenCode" {
            cmd.arg("acp");
        } else if agent == "ZCode" {
            cmd.arg("server");
        } else {
            cmd.args(native::arguments(agent).ok_or(FAIL)?);
        }
        Self::start_process(cmd, cwd, true)
    }

    fn start_process(mut cmd: Command, cwd: &Path, jsonrpc: bool) -> ResultA<Self> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let (tx, output) = mpsc::sync_channel::<Value>(8);
        let (input, rx) = mpsc::sync_channel(64);
        let mut w = Wire {
            child: cmd
                .current_dir(cwd)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| FAIL)?,
            rx,
            tx,
        };
        let mut sink = w.child.stdin.take().ok_or(FAIL)?;
        let mut src = BufReader::new(w.child.stdout.take().ok_or(FAIL)?);
        thread::Builder::new()
            .name("acp-out".into())
            .spawn(move || {
                while let Ok(msg) = output.recv() {
                    if writeln!(sink, "{msg}").and_then(|_| sink.flush()).is_err() {
                        return;
                    }
                }
            })
            .map_err(|_| FAIL)?;
        thread::Builder::new()
            .name("acp-in".into())
            .spawn(move || {
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match src.by_ref().take(MAX + 1).read_until(b'\n', &mut line) {
                        Ok(n) if n > 0 && (n as u64) <= MAX && line.last() == Some(&b'\n') => {}
                        _ => return,
                    }
                    if line.iter().all(u8::is_ascii_whitespace) {
                        continue;
                    }
                    let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
                        return;
                    };
                    if (jsonrpc && msg["jsonrpc"] != "2.0") || !msg.is_object() || input.send(msg).is_err() {
                        return;
                    }
                }
            })
            .map_err(|_| FAIL)?;
        Ok(w)
    }
    fn send(&self, mut v: Value) -> ResultA<()> {
        v["jsonrpc"] = json!("2.0");
        self.tx.try_send(v).map_err(|_| FAIL)
    }
}
fn text(v: &Value, n: usize) -> Option<&str> {
    v.as_str().filter(|s| {
        !s.trim().is_empty()
            && s.len() <= n
            && !s.chars().any(|c| {
                c.is_control() && !matches!(c, '\n' | '\r' | '\t')
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
    })
}
fn permission_card(tool: &Value) -> Option<Value> {
    let title = text(&tool["title"], 240)?;
    let input = &tool["rawInput"];
    let detail = serde_json::to_string_pretty(tool).ok()?;
    if !input.is_object() || !crate::claude::approval_detail(&detail) {
        return None;
    }
    let object = ["command", "CommandLine", "file_path", "path", "url"]
        .iter()
        .find_map(|key| input[*key].as_str().filter(|v| !v.trim().is_empty()))
        .unwrap_or(title);
    let operation = match tool["kind"].as_str() {
        Some("read") => "读取",
        Some("edit") => "编辑",
        Some("delete") => "删除",
        Some("move") => "移动",
        Some("execute") => "执行命令",
        Some("fetch") => "获取",
        Some("search") => "搜索",
        _ => "工具调用",
    };
    Some(json!({"status":"approval","summary":title,"detail":detail,
        "highRisk":bridge::explicit_high_risk(tool),
        "approvalTarget":crate::claude::approval_target(operation, object)}))
}

// A peer may finish a prompt or close its pipe while a local card is open.
// Replay intervening frames in wire order after the card relinquishes its nonce.
struct PromptInput<'a> {
    rx: &'a Receiver<Value>,
    id: u64,
    pending: VecDeque<String>,
    bytes: usize,
    ended: bool,
}

impl PromptInput<'_> {
    fn next(&mut self, deadline: Instant) -> ResultA<Value> {
        if let Some(msg) = self.pending.pop_front() {
            self.bytes -= msg.len() + std::mem::size_of::<String>();
            return serde_json::from_str(&msg).map_err(|_| FAIL);
        }
        if self.ended {
            return Err(FAIL);
        }
        self.rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| FAIL)
    }

    fn wait(&mut self, c: &Connection, deadline: Instant) -> Option<Action> {
        let mut action = None;
        loop {
            // Check the wire even after waking for a click. A terminal frame
            // already received takes priority over that local decision.
            match self.rx.try_recv() {
                Ok(msg) => {
                    self.ended = !msg["method"].is_string() && msg["id"] == self.id;
                    // Limit buffered data by size, not by the number of small
                    // chunks a streaming agent sends. Fail closed on overflow.
                    let frame = msg.to_string();
                    self.bytes += frame.len() + std::mem::size_of::<String>();
                    if self.bytes > 4 * MAX as usize {
                        self.ended = true;
                        return None;
                    }
                    self.pending.push_back(frame);
                    if self.ended {
                        return None;
                    }
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.ended = true;
                    return None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if action.is_some() || left.is_zero() {
                return action;
            }
            match c.rx.recv_timeout(left.min(Duration::from_millis(40))) {
                Ok(a) => action = Some(a),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
    }
}

fn permit(c: &Connection, p: &Value, input: &mut PromptInput<'_>) -> Value {
    let cancel = json!({"outcome":{"outcome":"cancelled"}});
    let Some(options) = p["options"].as_array() else {
        return cancel;
    };
    let opt = |kind: &str| {
        options
            .iter()
            .find(|o| o["kind"] == kind)
            .and_then(|o| text(&o["optionId"], 192))
    };
    let (Some(yes), Some(no)) = (opt("allow_once"), opt("reject_once")) else {
        return cancel;
    };
    if yes == no
        || [yes, no]
            .iter()
            .any(|id| options.iter().filter(|o| o["optionId"] == **id).count() != 1)
    {
        return cancel;
    }
    let Some(mut card) = permission_card(&p["toolCall"]) else {
        return cancel;
    };
    let limit = Duration::from_secs(120);
    let until = Instant::now() + limit;
    card["deadlineMs"] = json!(bridge::deadline_ms(limit));
    let request = bridge::update(&c.id, card);
    if request.is_empty() {
        return cancel;
    }
    match input.wait(c, until) {
        Some(Action::Approve { allow, request: id }) if id == request && Instant::now() < until => {
            json!({"outcome":{"outcome":"selected","optionId":if allow{yes}else{no}}})
        }
        _ => cancel,
    }
}
fn received(w: &Wire, c: &Connection, session: &str, id: u64, agent: &str) -> ResultA<Value> {
    let mut input = PromptInput {
        rx: &w.rx,
        id,
        pending: VecDeque::new(),
        bytes: 0,
        ended: false,
    };
    let mut buffer = String::new();
    let mut planning = false;
    let mut remaining_chars = 16384usize;
    let mut deadline = Instant::now() + Duration::from_secs(1200);
    let mut draw = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);
    loop {
        let msg = input.next(deadline)?;
        let p = &msg["params"];
        let Some(method) = msg["method"].as_str() else {
            if msg["id"] != id {
                continue;
            }
            if let Some(error) = msg.get("error") {
                return Err(restore::rpc_error(error));
            }
            if !buffer.is_empty() {
                bridge::chat(&c.id, "assistant", &buffer);
                bridge::update(&c.id, json!({"detail":buffer}));
            }
            return Ok(msg["result"].clone());
        };
        if msg.get("id").is_some() {
            if input.ended {
                continue;
            }
            if !msg["id"].is_string() && !msg["id"].is_number() {
                return Err(FAIL);
            }
            if session.is_empty() || p["sessionId"] != session {
                w.send(
                    json!({"id":msg["id"],"error":{"code":-32602,"message":"unbound session"}}),
                )?;
                continue;
            }
            let result = match method {
                "session/request_permission" => permit(c, p, &mut input),
                "elicitation/create" => {
                    if !buffer.is_empty() {
                        bridge::chat(&c.id, "assistant", &buffer);
                        buffer.clear();
                        remaining_chars = 16384;
                    }
                    form::answer(c, p, agent, &mut input)
                }
                _ => {
                    w.send(json!({"id":msg["id"],"error":{"code":-32601,"message":"unsupported capability"}}))?;
                    continue;
                }
            };
            planning = false;
            let summary = if input.ended { "本轮交互已结束" } else { "已返回处理结果，等待客户端…" };
            bridge::update(
                &c.id,
                json!({"status":"running","summary":summary,"detail":buffer}),
            );
            if input.ended {
                // The old nonce is invalid and no follow-up is enabled yet.
                // Discard the single click that could have raced completion.
                let _ = c.rx.try_recv();
                continue;
            }
            w.send(json!({"id":msg["id"],"result":result}))?;
            continue;
        }
        if method != "session/update" || session.is_empty() || p["sessionId"] != session {
            continue;
        }
        deadline = Instant::now() + Duration::from_secs(1200);
        let u = &p["update"];
        match u["sessionUpdate"].as_str() {
            Some("agent_thought_chunk" | "plan") if !planning => {
                planning = true;
                bridge::update(&c.id, json!({"petActivity":"thinking"}));
            }
            Some("agent_message_chunk") if u["content"]["type"] == "text" => {
                planning = false;
                if let Some(t) = u["content"]["text"].as_str() {
                    if remaining_chars > 0 {
                        for ch in t.chars().take(remaining_chars) {
                            buffer.push(ch);
                            remaining_chars -= 1;
                        }
                    }
                    if draw.elapsed() >= Duration::from_millis(140) {
                        bridge::update(
                            &c.id,
                            json!({"summary":"正在回复…","detail":buffer,"petActivity":"writing"}),
                        );
                        draw = Instant::now();
                    }
                }
            }
            Some("tool_call") => {
                planning = false;
                let phase = match u["kind"].as_str() {
                    Some("read" | "search" | "fetch") => "reading",
                    Some("edit" | "delete" | "move") => "writing",
                    Some("think") => "thinking",
                    _ => "executing",
                };
                bridge::update(
                    &c.id,
                    json!({"summary":text(&u["title"],240).unwrap_or("正在调用工具"), "petActivity":phase}),
                );
            }
            Some("usage_update") if u["cost"]["currency"] == "USD" => {
                if let Some(amount) = u["cost"]["amount"]
                    .as_f64()
                    .filter(|x| x.is_finite() && *x >= 0.0)
                {
                    bridge::update(&c.id, json!({"costUsd":amount}));
                }
            }
            _ => {}
        }
    }
}
fn run(
    agent: &str,
    path: &Path,
    cwd: &str,
    c: &Connection,
    message: String,
    target: Option<(String, restore::Lease)>,
) -> ResultA<()> {
    if let Some((sid, guard)) = target {
        let source = format!("{}:{sid}", agent.to_ascii_lowercase());
        let mut first = true;
        return converse(c, message, |body| {
            let mut turn = guard.turn.clone();
            if !first && agent == "OpenCode" {
                let row = bridge::acp_observed(&source).ok_or(FAIL)?;
                if row["agent"] != agent || row["sessionId"] != sid || row["cwd"] != cwd {
                    return Err(FAIL);
                }
                turn = row["turnId"].as_str().map(str::to_string);
            }
            first = false;
            let (w, id) = restore::reopen(agent, &sid, path, cwd, turn.as_deref())?;
            prompt(agent, c, &w, &sid, id + 1, body, &source)
        });
    }
    let (w, sid, mut id, _owner) = {
        let w = Wire::spawn(agent, path, Path::new(cwd))?;
        let deadline = Instant::now() + Duration::from_secs(45);
        restore::initialize(&w, deadline)?;
        let created = restore::setup(
            &w,
            2,
            "session/new",
            json!({"cwd":cwd,"mcpServers":[]}),
            deadline,
        )?;
        let sid = text(&created["sessionId"], 180).ok_or(FAIL)?.to_owned();
        let lease = if agent == "Antigravity" {
            Some(restore::Lease::claim(&sid)?)
        } else {
            None
        };
        (w, sid, 2u64, lease)
    };
    let source = format!("{}:{sid}", agent.to_ascii_lowercase());
    converse(c, message, |body| {
        id += 1;
        prompt(agent, c, &w, &sid, id, body, &source)
    })
}

fn prompt(agent: &str, c: &Connection, w: &Wire, sid: &str, id: u64,
          message: &str, source: &str) -> ResultA<bool> {
    if !bridge::can_receive() {
        return Err("连接已结束，消息未发送。");
    }
    bridge::update(
        &c.id,
        json!({"sourceId":source,"status":"running","summary":"已连接，正在等待回复…","detail":"","petActivity":"thinking"}),
    );
    w.send(json!({"id":id,"method":"session/prompt","params":{"sessionId":sid,"prompt":[{"type":"text","text":message}]}}))?;
    bridge::chat(&c.id, "user", message);
    let end = received(w, c, sid, id, agent)?;
    if matches!(end["stopReason"].as_str(), Some("cancelled" | "canceled")) {
        bridge::update(
            &c.id,
            json!({"status":"cancelled","summary":"本轮任务已取消","readonly":true}),
        );
        return Ok(false);
    }
    if end["stopReason"] != "end_turn" {
        return Err("本轮未正常完成，请在对应客户端核对。");
    }
    Ok(true)
}

// A resumed client's Wire lives inside the callback. Drop it *before* publishing
// completion, so the original app can use the session while this card is idle.
fn converse(c: &Connection, mut message: String, mut turn: impl FnMut(&str) -> ResultA<bool>) -> ResultA<()> {
    loop {
        if !turn(&message)? {
            return Ok(());
        }
        let req = bridge::update(
            &c.id,
            json!({"status":"done","summary":"本轮已完成，可继续回复","canReply":true}),
        );
        match c.rx.recv_timeout(Duration::from_secs(900)) {
            Ok(Action::Send { request, text }) if request == req => message = text,
            _ => return Ok(()),
        }
    }
}
pub fn start(agent: &str, cwd: String, message: String) -> Result<(), String> {
    let path = executable(agent).ok_or("找不到对应的本机 ACP 客户端，请检查接入说明")?;
    launch(agent, path, cwd, message, None)
}
fn launch(
    agent: &str,
    path: PathBuf,
    cwd: String,
    message: String,
    target: Option<(String, restore::Lease)>,
) -> Result<(), String> {
    let initial = target.as_ref().map_or(Value::Null, |(sid, _)| {
        json!({"sourceId":format!("{}:{sid}",agent.to_ascii_lowercase()), "status":"running","summary":format!("正在重新核对 {agent} 原会话…")})
    });
    let (c, _) = bridge::connect(
        agent,
        &cwd,
        Path::new(&cwd)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&cwd),
        initial,
    );
    let id = c.id.clone();
    let agent = agent.to_owned();
    thread::Builder::new()
        .name("agenthub-acp".into())
        .spawn(
            move || match run(&agent, &path, &cwd, &c, message, target) {
                Ok(()) => bridge::closed(&c.id),
                Err(e) => bridge::report(&c.id, e),
            },
        )
        .map_err(|_| {
            bridge::closed(&id);
            "无法启动 ACP 工作线程".to_owned()
        })?;
    Ok(())
}

#[cfg(test)]
mod permission_tests {
    use super::*;
    #[test]
    fn one_time_only_with_a_complete_safe_tool_call() {
        let mut tool = json!({"toolCallId":"test","title":"读取地图","kind":"read",
            "rawInput":{"path":"地图/北京.json","offset":123,"limit":456}});
        let card = permission_card(&tool).unwrap();
        assert_eq!(card["approvalTarget"], "读取 · 地图/北京.json");
        assert_eq!(
            serde_json::from_str::<Value>(card["detail"].as_str().unwrap()).unwrap(),
            tool
        );
        assert_ne!(card["canSkip"], true);
        assert_ne!(card["canReturn"], true);
        for unsafe_input in [
            Value::Null,
            json!({"token":"test"}),
            json!({"path":"x\u{202e}"}),
            json!({"path":"😀".repeat(2048)}),
        ] {
            tool["rawInput"] = unsafe_input;
            assert!(permission_card(&tool).is_none());
        }
    }
}
