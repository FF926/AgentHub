//! Open an existing conversation. No caller-provided URL, command, prompt,
//! shortened identifier, or guessed project name may reach an OS launcher.
use super::{guard, is_uuid, json, Hub, Value};

fn codex_key(row: &Value) -> Option<&str> {
    if row["agent"] != "Codex"
        || row["hiddenChild"] == true
        || row["identityProbe"] == true && row["verified"] != true
    {
        return None;
    }
    let key = row["sourceId"].as_str()?;
    let sid = key.strip_prefix("codex:")?;
    if !is_uuid(sid)
        || row["sessionId"]
            .as_str()
            .is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case(sid))
    {
        return None;
    }
    Some(key)
}

pub(super) fn decorate(view: &mut Value) {
    if view["demo"] == true || !cfg!(any(windows, target_os = "macos")) {
        return;
    }
    if let Some(rows) = view["sessions"].as_array_mut() {
        for row in rows {
            if let Some(key) = codex_key(row).map(str::to_owned) {
                row["nativeKey"] = json!(key);
                row["canOpen"] = json!(true);
            }
        }
    }
}

fn codex_url(h: &Hub, id: &str, key: &str) -> Option<String> {
    if h.testing || h.stopping || !h.visible(id) {
        return None;
    }
    let e = h.items.get(id)?;
    if e.key.as_ref().is_some_and(|origin| origin != key) || codex_key(&e.row)? != key {
        return None;
    }
    Some(format!("codex://threads/{}", key.strip_prefix("codex:")?))
}

pub(super) fn open(j: &Value) -> Result<Value, String> {
    if j.as_object().is_none_or(|o| o.len() != 3) || j["op"] != "openOriginal" {
        return Err("打开原会话不能附带消息或决定。".into());
    }
    let key = j["nativeKey"].as_str().ok_or("请重新选择会话。")?;
    if !key.starts_with("codex:") {
        return super::desktop::open_session(j);
    }
    let id = j["id"].as_str().ok_or("请重新选择会话。")?;
    let url = codex_url(&guard(), id, key).ok_or("Codex 会话已改变，请重新核对。")?;
    if !launch(&url) {
        return Err("无法打开 Codex，请确认已安装支持会话链接的 Codex 桌面端。".into());
    }
    // The OS can acknowledge dispatch, not which tab the client displayed.
    Ok(json!({"ok":true,"dispatched":true}))
}

#[cfg(windows)]
fn launch(url: &str) -> bool {
    use windows_sys::Win32::UI::{
        Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW},
        WindowsAndMessaging::SW_SHOW,
    };
    let link: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        lpFile: link.as_ptr(),
        // Activate at the current size. SHOWNORMAL restores maximized windows.
        nShow: SW_SHOW,
        fMask: SEE_MASK_FLAG_NO_UI,
        ..Default::default()
    };
    // SAFETY: initialized structure and terminated UTF-16 storage live for the
    // call. The handler is selected by Windows for the fixed codex protocol.
    unsafe { ShellExecuteExW(&mut info) != 0 }
}
#[cfg(target_os = "macos")]
fn launch(url: &str) -> bool {
    use std::process::{Command, Stdio};
    Command::new("/usr/bin/open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
#[cfg(not(any(windows, target_os = "macos")))]
fn launch(_: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{empty, Entry};
    #[test]
    fn original_thread_links_only_use_the_selected_full_identity() {
        let sid = "b2b920f2-4cab-4fd5-8e2b-123456789abc";
        let key = format!("codex:{sid}");
        let mut h = Hub::default();
        let mut row = empty("one");
        row["agent"] = json!("Codex");
        row["sourceId"] = json!(key);
        row["sessionId"] = json!(sid);
        h.items.insert(
            "one".into(),
            Entry {
                row,
                sender: None,
                key: Some(key.clone()),
            },
        );
        assert_eq!(
            codex_url(&h, "one", &key).unwrap(),
            format!("codex://threads/{sid}")
        );
        for bad in [
            "codex:1234",
            "https://example.org",
            "codex:new",
            "codex:b2b920f2-4cab-4fd5-8e2b-123456789abc?prompt=oops",
        ] {
            assert!(codex_url(&h, "one", bad).is_none());
        }
        assert!(
            open(&json!({"op":"openOriginal","nativeKey":key,"id":"one","allow":true})).is_err()
        );
        h.testing = true;
        assert!(codex_url(&h, "one", &key).is_none());
        h.testing = false;
        h.items.get_mut("one").unwrap().row["sessionId"] = json!("wrong");
        assert!(codex_url(&h, "one", &key).is_none());
        h.hide_child(&key);
        assert!(codex_url(&h, "one", &key).is_none());
    }
}
