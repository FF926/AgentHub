//! AgentHub shared core. Native surfaces and the scripted test console call the same state machine.
mod acp;
mod bridge;
mod claude;
mod claude_cli;
mod codex;
mod extra;
mod history;
mod markdown;
pub mod sidecar;
pub use markdown::{markdown, valid_chat_target};
mod ipc;
mod observe;
pub mod pet;
mod providers;
mod signals;
pub mod integrations;
mod usage;
pub use bridge::desktop::zreply::reply_hook as zcode_reply_hook;
pub use bridge::desktop::zreview::zcode_hook;
pub use bridge::set_waker;
pub use codex::external::hook_config as codex_hook_config;
pub use ipc::listen;
use serde_json::{json, Value};
use std::ffi::{c_char, CStr, CString};
pub use usage::antigravity::status_line as antigravity_status_line;
pub fn request(input: Value) -> Value {
    bridge::execute(input).unwrap_or_else(|e| json!({"ok":false,"error":e}))
}
/// In-process entry point for supervised hooks (no implicit authorizations).
pub fn process_hook(input: Value) -> Value {
    if bridge::can_receive() {
        claude::handle(input)
    } else {
        json!({})
    }
}
fn dispatch(mut data: Value, connected: impl Fn() -> bool) -> Value {
    if data["provider"] == "desktop" {
        return bridge::desktop::handle(&data);
    }
    if !bridge::can_receive() {
        return json!({});
    }
    let event = data["event"].take();
    match data["provider"].as_str() {
        Some("antigravity-quota") => usage::antigravity::notify(),
        Some("claude") => process_hook(event),
        Some("codex") => codex::external::hook(event, connected),
        Some("antigravity-review") => sidecar::review(event),
        Some("agenthub-ask") => sidecar::ask(event),
        Some("zcode-reply") => bridge::desktop::zreply::receive(event, connected),
        Some(p @ ("zcode-review" | "zcode-native")) => {
            bridge::desktop::zreview::receive(event, p == "zcode-native", connected)
        }
        Some(p @ ("zcode" | "antigravity")) => signals::handle(p, event),
        Some(p) if integrations::supported(p) => integrations::handle(p, event),
        _ => json!({}),
    }
}
pub fn forward_hook(provider: &str, event: Value) -> Value {
    let (event, seconds) = match provider {
        "claude" | "codex" => (event, 86),
        "antigravity-review" => match sidecar::review_input(&event) {
            Some(v) => (v, 86),
            None => return json!({}),
        },
        "zcode" | "antigravity" => match signals::sanitize(provider, &event) {
            Some(value) => (value, 3),
            None => return json!({}),
        },
        p if integrations::supported(p) => match integrations::sanitize(p, &event) {
            Some(value) => (value, 3),
            None => return json!({}),
        },
        _ => return json!({}),
    };
    let input = json!({"provider":provider,"event":event});
    // A broken/missing desktop listener must not hold the CLI open indefinitely.
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let _ = std::thread::Builder::new()
        .name("hook-client".into())
        .spawn(move || {
            let _ = tx.send(ipc::call(input).unwrap_or_else(|_| json!({})));
        });
    rx.recv_timeout(std::time::Duration::from_secs(seconds))
        .unwrap_or_else(|_| json!({}))
}
/// Validate before dispatch in AppKit. This function never opens the target.
/// # Safety
/// Both arguments must be null or live NUL-terminated strings for this call.
#[no_mangle]
pub unsafe extern "C" fn hub_valid_chat_target(kind: *const c_char, target: *const c_char) -> bool {
    if kind.is_null() || target.is_null() {
        return false;
    }
    std::panic::catch_unwind(|| {
        let kind = unsafe { CStr::from_ptr(kind) }.to_str();
        let target = unsafe { CStr::from_ptr(target) }.to_str();
        matches!((kind, target), (Ok(k), Ok(t)) if valid_chat_target(k, t))
    })
    .unwrap_or(false)
}
/// # Safety
/// input must be a valid live, NUL-terminated string or null. Release the result once with hub_free.
#[no_mangle]
pub unsafe extern "C" fn hub_request(input: *const c_char) -> *mut c_char {
    let out = std::panic::catch_unwind(|| {
        if !input.is_null() {
            // SAFETY: Swift passes a temporary, immutable withCString buffer for this call.
            let s = unsafe { CStr::from_ptr(input) }.to_bytes();
            if s.len() <= 512 * 1024 {
                if let Ok(j) = serde_json::from_slice(s) {
                    return request(j);
                }
            }
        }
        json!({"ok":false,"error":"无效请求"})
    })
    .unwrap_or_else(|_| json!({"ok":false,"error":"内部请求失败"}));
    CString::new(out.to_string())
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}
/// # Safety
/// Only null or an owned string from hub_request, hub_pet_list or hub_pet_save is valid.
#[no_mangle]
pub unsafe extern "C" fn hub_free(p: *mut c_char) {
    if !p.is_null() {
        drop(unsafe { CString::from_raw(p) })
    }
}
#[no_mangle]
pub extern "C" fn hub_wake(callback: extern "C" fn()) {
    set_waker(move || callback())
}
#[no_mangle]
pub extern "C" fn hub_listen() -> i32 {
    i32::from(listen().is_ok())
}
