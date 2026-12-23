//! A visible transcript is never a capability by itself.
//! The CLI has to list the exact conversation, with a single local directory,
//! in each process. No fork, "most recent session" or implicit session/new.
use super::*;
use std::{
    collections::HashSet,
    path::Component,
    sync::{LazyLock, Mutex},
};

const MISSING: &str = "CLI 找不到此会话，请在原窗口继续。";
const UNSUPPORTED: &str = "当前版本未提供会话列表或恢复能力，请更新官方 CLI。";
const CONFLICT: &str = "原会话编号、目录或状态已改变，未发送。请重新核对。";
const BUSY: &str = "原会话正在使用或日志状态未确认，请在原窗口确认本轮已结束。";
const INVALID_DIR: &str = "CLI 返回的工作目录不可用，请检查本机项目路径。";
const NO_CLIENT: &str = "未找到 Antigravity CLI，请安装并登录 agy 后重试。";
const TIMEOUT: &str = "连接 ACP 会话超时。请检查原客户端，稍后重试。";
const INTERRUPTED: &str = "会话连接期间收到交互请求，已中止。请在原客户端确认。";
const PAGE_LIMIT: u64 = 12;

static ACTIVE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

pub(super) struct Lease {
    key: String,
    pub(super) turn: Option<String>,
}

impl Lease {
    pub(super) fn claim(sid: &str) -> ResultA<Self> {
        let key = sid.to_ascii_lowercase();
        if !ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone())
        {
            return Err(BUSY);
        }
        Ok(Self { key, turn: None })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.key);
    }
}

fn check_log(session: &str) -> ResultA<()> {
    if !(1..=128).contains(&session.len())
        || !session
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(CONFLICT);
    }
    if !crate::extra::agy_cli_idle(session) {
        return Err(BUSY);
    }
    Ok(())
}

pub(super) fn local_dir(dir: &str) -> ResultA<&Path> {
    let p = Path::new(dir);
    if !p.is_absolute()
        || dir.len() > 4096
        || dir
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        || p.components().any(|c| c == Component::ParentDir)
    {
        return Err(INVALID_DIR);
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let Some(Component::Prefix(prefix)) = p.components().next() else {
            return Err(INVALID_DIR);
        };
        let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
            return Err(INVALID_DIR);
        };
        let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
        // SAFETY: root is a valid, NUL-terminated drive-root string for the duration of this call.
        if unsafe { GetDriveTypeW(root.as_ptr()) } == 4 {
            return Err(INVALID_DIR);
        }
    }
    p.is_dir().then_some(p).ok_or(INVALID_DIR)
}

pub(super) fn rpc_error(error: &Value) -> &'static str {
    match error["code"].as_i64() {
        Some(-32000) => "请先在对应的 CLI 登录，再继续会话。",
        Some(-32002) => "客户端找不到此会话，请在原窗口核对。",
        _ => "客户端拒绝本次 ACP 操作，请检查会话占用、权限和客户端版本。",
    }
}

// During setup, including a session/load replay, do not parse notifications as
// new chat text or turn a historical permission event into a live request.
pub(super) fn setup(
    w: &Wire,
    id: u64,
    method: &str,
    params: Value,
    deadline: Instant,
) -> ResultA<Value> {
    w.send(json!({"id":id,"method":method,"params":params}))?;
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or(TIMEOUT)?;
        let mut msg = w.rx.recv_timeout(remaining).map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => TIMEOUT,
            mpsc::RecvTimeoutError::Disconnected => FAIL,
        })?;
        if msg.get("method").is_some() {
            if msg.get("id").is_some() {
                return Err(INTERRUPTED);
            }
            continue;
        }
        if msg["id"] != id {
            return Err(FAIL);
        }
        if let Some(error) = msg.get("error") {
            if matches!(method, "session/list" | "session/load" | "session/resume")
                && error["code"] == -32002
            {
                return Err(MISSING);
            }
            return Err(rpc_error(error));
        }
        if !msg["result"].is_object() {
            return Err(FAIL);
        }
        return Ok(msg["result"].take());
    }
}

pub(super) fn initialize(w: &Wire, deadline: Instant) -> ResultA<Value> {
    let mut response = setup(
        w,
        1,
        "initialize",
        json!({
            "protocolVersion":1,
            "clientInfo":{"name":"agenthub","title":"AgentHub","version":env!("CARGO_PKG_VERSION")},
            "clientCapabilities":{"elicitation":{"form":{}}}
        }),
        deadline,
    )?;
    if response["protocolVersion"] != 1 {
        return Err("当前客户端未确认 ACP 1 协议。");
    }
    Ok(response["agentCapabilities"].take())
}

pub(super) fn restore_method(caps: &Value) -> ResultA<&'static str> {
    let feature = &caps["sessionCapabilities"];
    if !feature["list"].is_object() {
        return Err(UNSUPPORTED);
    }
    if feature["resume"].is_object() {
        Ok("session/resume")
    } else if caps["loadSession"] == true {
        Ok("session/load")
    } else {
        Err(UNSUPPORTED)
    }
}

pub(super) fn directory(page: &Value, session: &str) -> ResultA<Option<String>> {
    let entries = page["sessions"].as_array().ok_or(FAIL)?;
    let mut matching = entries.iter().filter(|v| v["sessionId"] == session);
    let Some(item) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some()
        || !item["_meta"]["opencode/child-session"].is_null()
        || !item["parentId"].is_null() || !item["parentID"].is_null()
        || item["archived"] == true
        || item["locked"] == true
        || item["busy"] == true
        || matches!(
            item["status"].as_str(),
            Some("running" | "active" | "busy" | "locked")
        )
    {
        return Err(CONFLICT);
    }
    let cwd = item["cwd"].as_str().ok_or(INVALID_DIR)?;
    local_dir(cwd)?;
    Ok(Some(cwd.to_owned()))
}

struct Listed {
    wire: Wire,
    dir: String,
    method: &'static str,
    id: u64,
}

fn listed(agent: &str, session: &str, path: &Path) -> ResultA<Listed> {
    if agent == "Antigravity" {
        check_log(session)?;
    } else if agent != "OpenCode" {
        return Err(UNSUPPORTED);
    }
    let home =
        env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map_err(|_| INVALID_DIR)?;
    let w = Wire::spawn(agent, path, local_dir(&home)?)?;
    let deadline = Instant::now() + Duration::from_secs(18);
    let method = restore_method(&initialize(&w, deadline)?)?;
    let mut params = json!({});
    let mut visited = HashSet::new();
    for id in 2..2 + PAGE_LIMIT {
        let page = setup(&w, id, "session/list", params, deadline)?;
        if let Some(dir) = directory(&page, session)? {
            // A resume can replace scopes. Leave multi-root workspaces intact.
            if agent == "OpenCode" && page["sessions"].as_array().is_some_and(|entries|
                entries.iter().any(|v| v["sessionId"] == session
                    && !v["additionalDirectories"].is_null()
                    && v["additionalDirectories"].as_array().is_none_or(|dirs| !dirs.is_empty())))
            {
                return Err(CONFLICT);
            }
            return Ok(Listed {
                wire: w,
                dir,
                method,
                id: id + 1,
            });
        }
        if page["nextCursor"].is_null() {
            return Err(MISSING);
        }
        let cursor = text(&page["nextCursor"], 4096).ok_or(FAIL)?;
        if !visited.insert(cursor.to_owned()) {
            return Err(FAIL);
        }
        params = json!({"cursor":cursor});
    }
    Err("在最近的 CLI 会话中未找到该编号，请在原端打开后重新核对。")
}

/// Read-only probe. Runs on the caller's worker thread, never loads a session.
pub fn resolve_agy(session: &str) -> Result<String, String> {
    let path = executable("Antigravity").ok_or(NO_CLIENT)?;
    Ok(listed("Antigravity", session, &path)?.dir)
}

pub(super) fn validate(result: &Value, session: &str, cwd: &str) -> ResultA<()> {
    if result.get("sessionId").is_some_and(|v| v != session)
        || result.get("cwd").is_some_and(|v| v != cwd)
        || result["locked"] == true
        || result["busy"] == true
    {
        return Err(CONFLICT);
    }
    Ok(())
}

pub(super) fn reopen(agent: &str, session: &str, path: &Path, cwd: &str, turn: Option<&str>) -> ResultA<(Wire, u64)> {
    let unchanged = || -> ResultA<()> {
        if agent == "OpenCode" {
            local_dir(cwd)?;
            if !crate::extra::opencode::unchanged(session, cwd, turn.ok_or(CONFLICT)?) {
                return Err(CONFLICT);
            }
        }
        Ok(())
    };
    unchanged()?;
    let Listed {
        wire,
        dir,
        method,
        id,
    } = listed(agent, session, path)?;
    if dir != cwd && (agent != "OpenCode" || Path::new(&dir) != Path::new(cwd)) {
        return Err(CONFLICT);
    }
    if agent == "Antigravity" {
        check_log(session)?;
    }
    unchanged()?;
    let result = setup(
        &wire,
        id,
        method,
        json!({"sessionId":session,"cwd":dir,"mcpServers":[]}),
        Instant::now() + Duration::from_secs(45),
    )?;
    validate(&result, session, &dir)?;
    unchanged()?;
    Ok((wire, id))
}

/// Called only after the user approved the original session and working folder.
pub fn resume_agy(cwd: String, session: String, text: String) -> Result<(), String> {
    if text.trim().is_empty() || text.len() > 32768 || text.contains('\0') {
        return Err("请输入有效消息。".into());
    }
    let path = executable("Antigravity").ok_or(NO_CLIENT)?;
    let lease = Lease::claim(&session)?;
    launch("Antigravity", path, cwd, text, Some((session, lease)))
}

pub fn resume_opencode(cwd: String, session: String, text: String, turn: Option<String>) -> Result<(), String> {
    let path = opencode_path().ok_or("未找到 OpenCode 命令行，请在原客户端回复。")?;
    let mut guard = Lease::claim(&format!("opencode:{session}"))?;
    guard.turn = Some(turn.filter(|s| !s.is_empty()).ok_or(CONFLICT)?);
    launch("OpenCode", path, cwd, text, Some((session, guard)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requires_list_and_explicit_resume_or_load() {
        assert!(restore_method(&json!({"loadSession":true})).is_err());
        assert!(restore_method(&json!({"sessionCapabilities":{"list":{}}})).is_err());
        assert_eq!(
            restore_method(&json!({"loadSession":true,"sessionCapabilities":{"list":{}}})),
            Ok("session/load")
        );
        assert_eq!(
            restore_method(
                &json!({"loadSession":true,"sessionCapabilities":{"list":{},"resume":{}}})
            ),
            Ok("session/resume")
        );
    }
    #[test]
    fn never_matches_suffix_or_conflicting_directory() {
        let cwd = std::env::current_dir().unwrap();
        let page =
            json!({"sessions":[{"sessionId":"ag-one","cwd":cwd},{"sessionId":"ag-two","cwd":cwd}]});
        assert_eq!(directory(&page, "one"), Ok(None));
        assert_eq!(
            directory(&page, "ag-one"),
            Ok(cwd.to_str().map(String::from))
        );
        let duplicate = json!({"sessions":[{"sessionId":"ag-one","cwd":cwd},{"sessionId":"ag-one","cwd":"/else"}]});
        assert!(directory(&duplicate, "ag-one").is_err());
        assert!(directory(
            &json!({"sessions":[{"sessionId":"ag-one","cwd":cwd,"locked":true}]}),
            "ag-one"
        )
        .is_err());
        assert!(validate(&json!({"sessionId":"other"}), "ag-one", "here").is_err());
        assert!(validate(&json!({"cwd":"else"}), "ag-one", "here").is_err());
        assert_eq!(validate(&json!({}), "ag-one", "here"), Ok(()));
        assert!(local_dir("../parent").is_err());
    }
    #[test]
    fn live_sessions_can_only_be_owned_once() {
        let lease = Lease::claim("test-unique-session").unwrap();
        assert!(Lease::claim("TEST-UNIQUE-SESSION").is_err());
        drop(lease);
        assert!(Lease::claim("test-unique-session").is_ok());
    }
}
