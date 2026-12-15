//! Reopen an explicitly chosen, completed rollout by CLI thread UUID. A log
//! is a hint, not authority: validate again using the app-server before sending.
use super::{identifier, Failure, BAD_REPLY};
use serde_json::Value;
use std::{
    collections::HashSet,
    path::{Component, Path},
    sync::{LazyLock, Mutex},
};

const BUSY: Failure = "这个 Codex 会话已连接，请在对应卡片回复。";
const NOT_IDLE: Failure = "原会话状态已改变，未发送回复。请在原客户端确认任务已结束。";
const TARGET_CHANGED: Failure = "Codex 线程、工作目录或模型服务与原会话不符，未发送回复。";

// Prevent two local drivers racing to resume the same thread between the UI
// snapshot and CLI acknowledgement. Never write a lock into the user's project.
static LIVE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

pub(super) struct Lease(String);

pub(crate) fn is_thread_id(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

impl Lease {
    pub(super) fn claim(id: &str) -> Result<Self, Failure> {
        if !is_thread_id(id) {
            return Err(BAD_REPLY);
        }
        let id = id.to_ascii_lowercase();
        if !LIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone())
        {
            return Err(BUSY);
        }
        Ok(Self(id))
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        LIVE.lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

/// Observed workspaces must not cause a remote path lookup on Windows.
pub(super) fn local_dir(s: &str) -> Option<&Path> {
    let path = Path::new(s);
    if s.chars()
        .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        || !path.is_absolute()
        || path.components().any(|c| c == Component::ParentDir)
    {
        return None;
    }
    #[cfg(windows)]
    if !matches!(
        path.components().next(),
        Some(Component::Prefix(p)) if matches!(
            p.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
        )
    ) {
        return None;
    }
    Some(path)
}

fn same_dir(actual: &Value, expected: &str) -> bool {
    let (Some(actual), Some(expected)) = (actual.as_str().and_then(local_dir), local_dir(expected))
    else {
        return false;
    };
    actual == expected
        || matches!((actual.canonicalize(),expected.canonicalize()), (Ok(a), Ok(b)) if a==b)
}

pub(super) fn check_identity(thread: &Value, id: &str, cwd: &str) -> Result<(), Failure> {
    if thread["id"] != id
        || !same_dir(&thread["cwd"], cwd)
        || thread["ephemeral"] == true
        || !thread["parentThreadId"].is_null()
        || !thread["attachedToThreadId"].is_null()
        || thread["source"].get("subAgent").is_some()
        || thread["source"].get("subagent").is_some()
        || thread["canAcceptDirectInput"] == false
    {
        return Err(TARGET_CHANGED);
    }
    Ok(())
}

pub(super) fn check_thread(
    thread: &Value,
    id: &str,
    cwd: &str,
    resumed: bool,
) -> Result<(), Failure> {
    check_identity(thread, id, cwd)?;
    match thread["status"]["type"].as_str() {
        Some("idle") => Ok(()),
        Some("notLoaded") if !resumed => Ok(()),
        _ => Err(NOT_IDLE),
    }
}

pub(super) fn check_resume(r: &Value, id: &str, cwd: &str, provider: &str) -> Result<(), Failure> {
    check_thread(&r["thread"], id, cwd, true)?;
    if !same_dir(&r["cwd"], cwd) || provider.is_empty() || r["modelProvider"] != provider {
        return Err(TARGET_CHANGED);
    }
    Ok(())
}

pub(super) fn latest_completed(page: &Value) -> Result<String, Failure> {
    let [last] = page["data"].as_array().ok_or(BAD_REPLY)?.as_slice() else {
        return Err(NOT_IDLE);
    };
    if last["status"] != "completed" {
        return Err(NOT_IDLE);
    }
    identifier(&last["id"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const ID: &str = "01a27951-4faf-7fe3-972e-62ff266fec40";
    #[test]
    fn leases_require_uuid_and_prevent_duplicate_resumes() {
        assert!(!is_thread_id("codex:unknown"));
        assert!(!is_thread_id("../../../malformed"));
        let guard = Lease::claim(ID).unwrap();
        assert!(Lease::claim(&ID.to_ascii_uppercase()).is_err());
        drop(guard);
        assert!(Lease::claim(ID).is_ok());
    }
    #[test]
    fn refuse_active_subagent_wrong_directory_and_wrong_provider() {
        let path = std::env::current_dir().unwrap();
        let cwd = path.to_str().unwrap();
        let good = json!({"thread":{"id":ID,"cwd":cwd,"status":{"type":"idle"}},"modelProvider":"test","cwd":cwd});
        assert!(check_resume(&good, ID, cwd, "test").is_ok());
        assert!(check_resume(&good, ID, cwd, "other").is_err());
        for (k, v) in [
            ("id", json!("other")),
            ("parentThreadId", json!("parent")),
            ("status", json!({"type":"active"})),
            ("cwd", json!(path.join("another"))),
            ("ephemeral", json!(true)),
            ("canAcceptDirectInput", json!(false)),
        ] {
            let mut bad = good.clone();
            bad["thread"][k] = v;
            assert!(check_resume(&bad, ID, cwd, "test").is_err(), "{k}");
        }
        for s in ["inProgress", "failed", "interrupted"] {
            assert!(latest_completed(&json!({"data":[{"id":"a","status":s}]})).is_err());
        }
    }
}
