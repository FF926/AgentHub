//! Verify a selected local log without interpreting a displayed short id as its identity.
//! The actual CLI checks thread and directory again before any message leaves AgentHub.
use super::{Component, Path, Source};
use serde_json::{json, Value};

pub(super) fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

pub(super) fn log_id(source: Source, path: &Path) -> Option<&str> {
    let stem = path.file_stem()?.to_str()?;
    if source == Source::Claude {
        return uuid(stem).then_some(stem);
    }
    // An edit or retry may produce rollout-<date>-<thread>_<segment>.jsonl.
    // Never mistake a segment UUID for the thread, or match arbitrary substrings.
    let stem = stem.strip_prefix("rollout-")?;
    let base = match stem.rsplit_once('_') {
        Some((base, segment)) if uuid(segment) => base,
        _ => stem,
    };
    let (prefix, id) = base.split_at_checked(base.len().checked_sub(36)?)?;
    (uuid(id) && (prefix.is_empty() || prefix.ends_with('-'))).then_some(id)
}

fn local_project(cwd: &str) -> Result<(), &'static str> {
    if cwd.is_empty() {
        return Err("日志缺少项目目录，请在原客户端打开项目并发送一条消息。");
    }
    let p = Path::new(cwd);
    if !p.is_absolute()
        || p.components().any(|c| matches!(c, Component::ParentDir))
        || cwd
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return Err("项目目录不是有效的本机绝对路径。");
    }
    // A log is not authority to touch a UNC path, device namespace or mapped network drive.
    #[cfg(windows)]
    {
        use std::path::Prefix;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let Some(Component::Prefix(prefix)) = p.components().next() else {
            return Err("项目路径缺少本地盘符。");
        };
        let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
            return Err("仅支持本地盘符下的项目，无法从网络或设备路径续聊。");
        };
        let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
        const DRIVE_REMOTE: u32 = 4;
        // SAFETY: root is a live, NUL-terminated drive-root string.
        if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOTE {
            return Err("项目目录位于映射网络盘，请在原客户端继续。");
        }
    }
    if !p.is_dir() {
        return Err("项目目录不存在或无法访问，请检查磁盘、目录和权限。");
    }
    Ok(())
}

pub(super) fn annotate(key: &str, source: Source, path: &Path, row: &mut Value) {
    let mut probe = false;
    let mut resolve = || {
        let Some((prefix, id)) = key.split_once(':').filter(|(_, id)| uuid(id)) else {
            return Err("日志中未找到完整的会话 UUID，请在原客户端确认会话。");
        };
        if !matches!(
            (source, prefix),
            (Source::Codex, "codex") | (Source::Claude, "claude")
        ) {
            return Err("会话来源不匹配，请检查原客户端。");
        }
        if let Some(hint) = row["identityHint"].as_str().filter(|s| !s.is_empty()) {
            return Err(hint);
        }
        local_project(row["cwd"].as_str().unwrap_or_default())?;
        match log_id(source, path) {
            Some(named) if named.eq_ignore_ascii_case(id) => Ok(id),
            Some(_) => Err("日志文件名与记录中的会话 UUID 不一致，已阻止发送。"),
            None if source == Source::Codex => {
                probe = true;
                Err("日志文件名缺少可核对的线程编号，请先通过 Codex 确认原会话。")
            }
            None => Err("日志文件名缺少可核对的会话编号，请在原客户端继续。"),
        }
    };
    let (session, hint) = match resolve() {
        Ok(id) => (id, json!("")),
        Err(msg) => ("", json!(msg)),
    };
    row["sessionId"] = json!(session);
    row["identityHint"] = hint;
    row["identityProbe"] = json!(probe);
}

#[cfg(test)]
mod tests {
    use super::*;
    const THREAD: &str = "01a0fdc1-6ed0-7cf0-a598-909c75581085";
    const SEGMENT: &str = "01a10216-a179-7500-b703-d6808442b07f";

    fn check(id: &str, source: Source, name: &str, cwd: &str) -> Value {
        let mut row = json!({"cwd":cwd});
        annotate(id, source, Path::new(name), &mut row);
        row
    }

    #[test]
    fn continuations_require_matching_source_file_id_and_project() {
        let file = format!("rollout-2026-12-15T10-00-00-{THREAD}.jsonl");
        let key = format!("codex:{THREAD}");
        let root = std::env::temp_dir();
        let dir = root.to_str().unwrap();
        assert_eq!(check(&key, Source::Codex, &file, dir)["sessionId"], THREAD);
        for cwd in ["relative", "", "missing/../../tmp", "\\\\server\\share"] {
            let row = check(&key, Source::Codex, &file, cwd);
            assert_eq!(row["sessionId"], "");
            assert_eq!(row["identityProbe"], false);
        }
        assert_eq!(check(&key, Source::Claude, &file, dir)["sessionId"], "");
        let unnamed = check(&key, Source::Codex, "rollout-fake.jsonl", dir);
        assert_eq!(unnamed["sessionId"], "");
        assert_eq!(unnamed["identityProbe"], true);
        assert_eq!(
            check(
                &format!("claude:{THREAD}"),
                Source::Claude,
                &format!("{THREAD}.jsonl"),
                dir
            )["sessionId"],
            THREAD
        );
    }

    #[test]
    fn only_the_thread_uuid_of_a_segment_can_be_the_reply_target() {
        let file = format!(
            "rollout-2026-12-15T10-00-00-{}_{SEGMENT}.jsonl",
            THREAD.to_uppercase()
        );
        let root = std::env::temp_dir();
        let dir = root.to_str().unwrap();
        assert_eq!(
            check(&format!("codex:{THREAD}"), Source::Codex, &file, dir)["sessionId"],
            THREAD
        );
        let bad = check(&format!("codex:{SEGMENT}"), Source::Codex, &file, dir);
        assert_eq!(bad["sessionId"], "");
        assert_eq!(bad["identityProbe"], false);
        assert!(bad["identityHint"].as_str().unwrap().contains("不一致"));
        for name in [
            format!("rollout-{THREAD}_bogus.jsonl"),
            format!("rollout-wrong{THREAD}.jsonl"),
        ] {
            assert_eq!(log_id(Source::Codex, Path::new(&name)), None);
        }
    }
}
