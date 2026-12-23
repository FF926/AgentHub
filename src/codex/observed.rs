//! Check the live owner first. A separate stdio app-server is useful for
//! persisted metadata and the durable queue, never for steering a live turn.
use super::external::steer::ActiveTurn;
use super::{identifier, is_thread_id, resume, Action, Event, Failure, Transport, BAD_REPLY};
use serde_json::{json, Value};
use std::{
    env,
    fs::{File, TryLockError},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

const PROBE_TIMEOUT: Duration = Duration::from_secs(12);
const VERIFY_FAILED: Failure = "无法读取原会话，请检查 Codex 登录、版本和本机历史记录。";
const TARGET_CHANGED: Failure = "无法确认原会话或当前操作已失效，消息没有发出。";
const NOT_READY: Failure = "无法确认原会话的最新一轮，请在 Codex 中打开该会话后重新核对。";
const UNCERTAIN: Failure = "未收到完整的入队回执，请先查看原会话和它的队列，避免重复发送。";

/// Exact routing evidence only. Never retain the thread's preview, user text
/// or any other messages that may already be in its queue.
pub struct VerifiedThread {
    pub session_id: String,
    pub cwd: String,
    pub turn_id: String,
    pub status: &'static str,
    pub live_turn: bool,
    pub native_queue: bool,
    pub writer_open: bool,
}

fn home() -> Result<PathBuf, Failure> {
    env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .ok_or("用户目录不可用")
}

fn writer_open(home: &Path, session: &str) -> bool {
    let data = env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    writer_in(&data, session)
}

fn writer_in(data: &Path, session: &str) -> bool {
    if !is_thread_id(session) || !data.is_absolute() {
        return false;
    }
    let dir = data.join("thread-writer-locks");
    let path = dir.join(format!("{session}.lock"));
    if !dir.symlink_metadata().is_ok_and(|meta| meta.is_dir())
        || !path.symlink_metadata().is_ok_and(|meta| meta.is_file())
    {
        return false;
    }
    // An existing file by itself is not evidence of a live writer. Never
    // block, create or remove a lock. Any acquired shared lock drops here.
    match File::open(path) {
        Ok(file) => matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)),
        #[cfg(windows)]
        Err(e) if e.raw_os_error() == Some(32) => true, // ERROR_SHARING_VIOLATION
        Err(_) => false,
    }
}

fn status(thread: &Value, last: &Value, writer: bool) -> Result<&'static str, Failure> {
    let state = thread["status"]["type"].as_str().ok_or(NOT_READY)?;
    if !matches!(state, "idle" | "notLoaded" | "active") || !last["error"].is_null() {
        return Err(NOT_READY);
    }
    if state == "active"
        && thread["status"]["activeFlags"]
            .as_array()
            .is_some_and(|f| !f.is_empty())
    {
        return Err("请先处理原会话的提问或审批。");
    }
    match last["status"].as_str() {
        Some("completed") if state != "active" => Ok("done"),
        Some("inProgress") if writer || state == "active" => Ok("running"),
        // A second app-server reconstructs a live turn from its unfinished
        // rollout as 'interrupted' even while the original app is working.
        // Never turn that projection into permission to resume or steer.
        Some("interrupted")
            if state == "notLoaded"
                && writer
                && last["startedAt"].is_number()
                && last.get("completedAt").is_some_and(Value::is_null)
                && last.get("durationMs").is_some_and(Value::is_null) =>
        {
            Ok("running")
        }
        _ => Err(NOT_READY),
    }
}

struct Probe {
    io: Transport,
    _keepalive: mpsc::Sender<Action>,
    deadline: Instant,
}

impl Probe {
    fn open(home: &Path) -> Result<Self, Failure> {
        let deadline = Instant::now() + PROBE_TIMEOUT;
        let (tx, rx) = mpsc::channel();
        // The selected project may contain project-specific configuration.
        // Check history from the user's home without ever loading that project.
        let server = Self {
            io: Transport::open(home, rx)?,
            _keepalive: tx,
            deadline,
        };
        server.call(1, "initialize", json!({
            "clientInfo":{"name":"agenthub","title":"AgentHub","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true}
        }))?.ok_or("Codex 初始化失败，请检查本机版本和登录状态。")?;
        server.io.send(json!({"method":"initialized"}))?;
        Ok(server)
    }

    /// None is an explicit protocol rejection. Disconnects and unexpected
    /// responses are ambiguous and must never trigger a fallback write.
    fn call(&self, id: u64, method: &str, params: Value) -> Result<Option<Value>, Failure> {
        if Instant::now() >= self.deadline {
            return Err(VERIFY_FAILED);
        }
        self.io
            .send(json!({"id":id, "method":method, "params":params}))?;
        loop {
            let left = self
                .deadline
                .checked_duration_since(Instant::now())
                .ok_or(VERIFY_FAILED)?;
            match self.io.recv(left)? {
                Event::Rpc(mut msg) => {
                    if msg.get("method").is_some() && msg.get("id").is_none() {
                        continue;
                    }
                    if msg.get("method").is_some() || msg["id"] != id {
                        return Err(BAD_REPLY);
                    }
                    if msg.get("error").is_some_and(Value::is_object) && msg["result"].is_null() {
                        return Ok(None);
                    }
                    if !msg["result"].is_object() || !msg["error"].is_null() {
                        return Err(BAD_REPLY);
                    }
                    return Ok(Some(msg["result"].take()));
                }
                Event::Failed(e) => return Err(e),
                _ => return Err(VERIFY_FAILED),
            }
        }
    }

    fn inspect(cwd: &str, session: &str) -> Result<(Self, VerifiedThread), Failure> {
        if !is_thread_id(session) {
            return Err("缺少完整的 Codex 会话编号，无法核对原会话。");
        }
        if !resume::local_dir(cwd).is_some_and(Path::is_dir) {
            return Err("未找到原会话的本机工作目录，请检查路径或磁盘连接。");
        }
        let home = home()?;
        let server = Self::open(&home)?;
        let result = server
            .call(
                2,
                "thread/read",
                json!({
                    "threadId": session, "includeTurns":false
                }),
            )?
            .ok_or(VERIFY_FAILED)?;
        let thread = &result["thread"];
        resume::check_identity(thread, session, cwd)?;
        identifier(&thread["modelProvider"])?;
        let native_queue = server
            .call(
                3,
                "thread/queue/list",
                json!({"threadId":session,"limit":1}),
            )?
            .is_some_and(|q| q["data"].is_array());
        // Read last, to minimize the interval from turn identity check to send.
        let page = server
            .call(
                4,
                "thread/turns/list",
                json!({
                    "threadId":session,"limit":1,"sortDirection":"desc","itemsView":"notLoaded"
                }),
            )?
            .ok_or("无法核对最新一轮，请更新本机 Codex 后重试。")?;
        let [last] = page["data"].as_array().ok_or(NOT_READY)?.as_slice() else {
            return Err(NOT_READY);
        };
        let writer_open = writer_open(&home, session);
        let evidence = VerifiedThread {
            session_id: session.to_owned(),
            cwd: cwd.to_owned(),
            turn_id: identifier(&last["id"])?,
            status: status(thread, last, writer_open)?,
            live_turn: false,
            native_queue,
            writer_open,
        };
        Ok((server, evidence))
    }
}

pub fn verify_observed(cwd: &str, session: &str) -> Result<VerifiedThread, String> {
    if let Some(active) = ActiveTurn::inspect(cwd, session)? {
        return Ok(VerifiedThread {
            session_id: session.to_owned(),
            cwd: cwd.to_owned(),
            turn_id: active.turn,
            status: "running",
            live_turn: true,
            native_queue: false,
            writer_open: false,
        });
    }
    Ok(Probe::inspect(cwd, session)?.1)
}

fn confirm(result: &Value, message_id: &str, text: &str) -> Result<String, Failure> {
    let receipt = &result["queuedSubmission"];
    let [input] = receipt["input"].as_array().ok_or(UNCERTAIN)?.as_slice() else {
        return Err(UNCERTAIN);
    };
    if receipt["clientUserMessageId"] != message_id
        || input["type"] != "text"
        || input["text"] != text
    {
        return Err(UNCERTAIN);
    }
    identifier(&receipt["id"]).map_err(|_| UNCERTAIN)
}

pub enum Submission {
    Steered(String),
    Queued(String),
}

/// Recheck the destination immediately before one user-initiated write.
/// Never create a second turn, change permissions, or replay a failed steer.
pub fn send_observed(
    cwd: &str,
    session: &str,
    text: &str,
    current: impl FnOnce(&str, &'static str) -> bool,
) -> Result<Submission, String> {
    if text.trim().is_empty() || text.len() > 32768 || text.contains('\0') {
        return Err("请输入有效消息。".into());
    }
    let _lease = resume::Lease::claim(session)?;
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|_| "无法生成本次消息编号，未发送。")?;
    let message_id = format!("agenthub-{:032x}", u128::from_le_bytes(random));
    if let Some(active) = ActiveTurn::inspect(cwd, session)? {
        // Ordinary chat is scoped to the verified thread. Bind the actual
        // write to the active turn read on this connection, never a cached ID.
        if !current(&active.turn, "running") {
            return Err(TARGET_CHANGED.into());
        }
        active.submit(&message_id, text)?;
        return Ok(Submission::Steered(message_id));
    }
    let (server, verified) = Probe::inspect(cwd, session)?;
    if !verified.native_queue {
        return Err("当前 Codex 无法访问原会话队列，未发送。请更新 Codex 或使用本机续聊。".into());
    }
    if !verified.writer_open {
        return Err("原客户端已释放会话，未发送。请重新核对后选择续聊。".into());
    }
    if server.deadline.saturating_duration_since(Instant::now()) < Duration::from_secs(1) {
        return Err("核对耗时过长，消息未发送，请重试。".into());
    }
    if !current(&verified.turn_id, verified.status) {
        return Err(TARGET_CHANGED.into());
    }
    let result = server
        .call(
            5,
            "thread/queue/add",
            json!({
                "threadId":session,"clientUserMessageId":message_id,
                "input":[{"type":"text","text":text,"text_elements":[]}]
            }),
        )
        .map_err(|_| UNCERTAIN)?
        .ok_or("原客户端拒绝了入队请求，请检查 Codex 版本和当前会话。")?;
    Ok(Submission::Queued(confirm(&result, &message_id, text)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_probe_requires_an_exclusive_lock_and_does_not_keep_it() {
        let id = "01a27951-4faf-7fe3-972e-62ff266fec40";
        let mut random = [0; 16];
        getrandom::fill(&mut random).unwrap();
        let root = env::temp_dir().join(format!(
            "agenthub-writer-{:032x}",
            u128::from_le_bytes(random)
        ));
        let locks = root.join("thread-writer-locks");
        let path = locks.join(format!("{id}.lock"));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&locks).unwrap();
        assert!(!writer_in(&root, id));
        assert!(!path.exists());
        let owner = File::create_new(&path).unwrap();
        assert!(!writer_in(&root, id));
        owner.lock().unwrap();
        assert!(writer_in(&root, id));
        assert!(!writer_in(&root, "01a27951-4faf-7fe3-972e-62ff266fec41"));
        owner.unlock().unwrap();
        assert!(!writer_in(&root, id));
        owner.try_lock().unwrap();
        assert!(writer_in(&root, id));
        drop(owner);
        assert!(!writer_in(&root, id));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(locks).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn only_live_unfinished_external_turns_are_reported_running() {
        let t = json!({"status":{"type":"notLoaded"}});
        let mut last = json!({"status":"interrupted","startedAt":1,"completedAt":null,"durationMs":null,"error":null});
        assert_eq!(status(&t, &last, true), Ok("running"));
        assert!(status(&t, &last, false).is_err());
        last["completedAt"] = json!(23);
        assert!(status(&t, &last, true).is_err());
        last["status"] = json!("failed");
        assert!(status(&t, &last, true).is_err());
        last["status"] = json!("completed");
        assert_eq!(status(&t, &last, true), Ok("done"));
        assert!(status(&json!({"status":{"type":"active"}}), &last, true).is_err());
    }

    #[test]
    fn queue_acceptance_requires_exact_request_text_message_and_submission_id() {
        let mut v = json!({"queuedSubmission":{"clientUserMessageId":"id", "id":"queued",
            "input":[{"type":"text","text":"中文\n回复"}]}});
        assert_eq!(confirm(&v, "id", "中文\n回复").as_deref(), Ok("queued"));
        assert_eq!(confirm(&v, "other", "中文\n回复"), Err(UNCERTAIN));
        assert_eq!(confirm(&v, "id", "中文"), Err(UNCERTAIN));
        v["queuedSubmission"]["id"] = json!("");
        assert_eq!(confirm(&v, "id", "中文\n回复"), Err(UNCERTAIN));
        v["queuedSubmission"]["input"] = json!([]);
        assert_eq!(confirm(&v, "id", "中文\n回复"), Err(UNCERTAIN));
    }

    #[test]
    fn invalid_observed_targets_are_rejected_before_starting_a_subprocess() {
        let id = "01a27951-4faf-7fe3-972e-62ff266fec40";
        assert!(verify_observed(".", id).is_err());
        assert!(verify_observed("project", id).is_err());
        assert!(verify_observed("", "codex:abc").is_err());
        assert!(resume::local_dir("/work/../../other").is_none());
        assert!(send_observed(".", id, "", |_, _| true).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn reject_unc_and_accept_extended_local_drive() {
        assert!(resume::local_dir(r"\\server\path\project").is_none());
        assert!(resume::local_dir(r"\\?\UNC\server\path\project").is_none());
        assert!(resume::local_dir(r"\\?\D:\01_Code\project").is_some());
        assert!(resume::local_dir(r"D:\01_Code\project").is_some());
    }
}
