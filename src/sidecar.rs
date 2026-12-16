//! A background process launched only by the user's Antigravity App.
//! https://antigravity.google/docs/sidecars/ documents agentapi on its PATH.
//! The authenticated AgentHub channel never exposes a general command runner.
pub(crate) mod config;
mod launcher;
mod mcp;
pub use mcp::{ask, mcp};
mod review;
pub use config::{install, install_review, installed, remove_review, review_installed, uninstall};
use launcher::Launcher;
pub use review::{review, review_input};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    env,
    io::Read,
    process::Stdio,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn nonce() -> Result<String, String> {
    let mut id = [0u8; 16];
    getrandom::fill(&mut id).map_err(|_| "无法生成本机标识。")?;
    Ok(format!("{:032x}", u128::from_be_bytes(id)))
}

// agentapi can exit successfully with a JSON error, even for an unknown
// conversation. Keep raw stdout in this process and never log it or send it
// back over IPC. A timeout after dispatch is an unknown outcome, not a retry.
fn invoke(program: &Launcher, id: &str, text: &str, timeout: Duration) -> &'static str {
    let mut cmd = program.command();
    cmd.args(["send-message", id]);
    if text.starts_with('-') {
        // Markdown lists and horizontal rules must not be parsed as CLI flags.
        cmd.arg("--");
    }
    cmd.arg(text)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else {
        return "rejected";
    };
    let start = Instant::now();
    let result = (|| {
        let stream = child.stdout.take()?;
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("agentapi-result".into())
            .spawn(move || {
                const LIMIT: u64 = 256 * 1024;
                let mut bytes = Vec::new();
                if stream.take(LIMIT + 1).read_to_end(&mut bytes).is_ok()
                    && bytes.len() as u64 <= LIMIT
                {
                    let _ = tx.send(bytes);
                }
            })
            .ok()?;
        let stdout = rx
            .recv_timeout(timeout.checked_sub(start.elapsed())?)
            .ok()?;
        loop {
            match child.try_wait() {
                Ok(Some(exit)) => return Some(receipt(&stdout, id, exit.success())),
                Ok(None) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(15)),
                _ => return None,
            }
        }
    })();
    if result.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result.unwrap_or("unknown")
}

fn receipt(bytes: &[u8], id: &str, success: bool) -> &'static str {
    let Ok(reply) = serde_json::from_slice::<Value>(bytes) else {
        return "unknown";
    };
    if reply
        .get("error")
        .is_some_and(|v| !v.is_null() && v != "" && v != false)
    {
        return "rejected";
    }
    let result = &reply["response"]["sendMessage"];
    if !success || !result.is_object() || !result["error"].is_null() || result["success"] == false {
        return "unknown";
    }
    for key in [
        "recipientId",
        "recipient_id",
        "conversationId",
        "conversation_id",
    ] {
        if result.get(key).is_some_and(|v| v != id) {
            return "unknown";
        }
    }
    "accepted"
}

#[derive(Default)]
struct Receipts(VecDeque<(String, [u8; 32], &'static str)>);

impl Receipts {
    fn handle(
        &mut self,
        client: &str,
        job: &Value,
        send: impl FnOnce(&str, &str) -> &'static str,
    ) -> Option<Value> {
        let id = job["sessionId"].as_str()?;
        let request = job["requestId"]
            .as_str()
            .filter(|r| !r.is_empty() && r.len() <= 256)?;
        let text = job["text"].as_str().unwrap_or_default();
        let fingerprint: [u8; 32] = Sha256::new()
            .chain_update(id)
            .chain_update([0])
            .chain_update(text)
            .finalize()
            .into();
        let status = if job["kind"] != "send"
            || job.get("targetKey").is_some_and(|origin| origin != "app")
            || id.is_empty()
            || id.starts_with('-')
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || text.trim().is_empty()
            || text.len() > 32768
            || text.contains('\0')
        {
            "rejected"
        } else if let Some((_, old, result)) = self.0.iter().find(|(r, _, _)| r == request) {
            if *old == fingerprint {
                *result
            } else {
                "rejected"
            }
        } else {
            let result = send(id, text);
            if self.0.len() >= 128 {
                self.0.pop_front();
            }
            self.0.push_back((request.into(), fingerprint, result));
            result
        };
        Some(json!({
            "provider":"desktop","agent":"Antigravity","event":"ack","client": client,
            "sessionId":id,"requestId":request,"status":status
        }))
    }
}

fn exchange(client: &str, program: &Launcher, receipts: &mut Receipts) -> bool {
    let Ok(response) = crate::ipc::call(json!({
        "provider":"desktop","agent":"Antigravity","event":"poll","client":client,"version":env!("CARGO_PKG_VERSION")
    })) else {
        return false;
    };
    if response["ok"] != true {
        return false;
    }
    if response["job"].is_null() {
        return true;
    }
    let ack = receipts.handle(client, &response["job"], |id, text| {
        // A previous successful observation is insufficient: the user may
        // have disabled the integration or moved a thread while we waited.
        if !installed() || !crate::extra::agy_app_exists(id) {
            return "rejected";
        }
        invoke(program, id, text, Duration::from_secs(15))
    });
    ack.is_some_and(|a| crate::ipc::call(a).is_ok_and(|r| r["ok"] == true))
}

pub fn run() {
    if env::var("AGENTHUB_SIDECAR").as_deref() != Ok(config::MARKER) {
        return;
    }
    let Ok(client) = nonce() else { return };
    let mut receipts = Receipts::default();
    let mut delay = 1;
    let mut transient = 0;
    loop {
        // The host can rewrite config.json while it starts sidecars. Only a
        // verified active configuration may join IPC or send a message.
        match config::current() {
            Ok(true) => transient = 0,
            Err(_) if transient < 5 => {
                transient += 1;
                thread::sleep(Duration::from_millis(400));
                continue;
            }
            _ => return,
        }
        // Long poll via a named pipe / Unix domain socket, with offline backoff.
        let start = Instant::now();
        let active = match launcher::discover() {
            Ok(program) => exchange(&client, &program, &mut receipts),
            Err(status) => {
                // Send diagnostics even when the actual local sender isn't
                // available. A status notification must never claim a job.
                let _ = crate::ipc::call(json!({
                    "provider":"desktop","agent":"Antigravity","event":"status","client":client,
                    "status":status,"version":env!("CARGO_PKG_VERSION")
                }));
                false
            }
        };
        if active {
            delay = 1;
            thread::sleep(Duration::from_millis(75).saturating_sub(start.elapsed()));
        } else {
            thread::sleep(Duration::from_secs(delay));
            delay = (delay * 2).min(12);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_replay_or_retarget_after_an_unknown_result() {
        let mut cache = Receipts::default();
        let mut job =
            json!({"sessionId":"actual-id","text":"请继续","requestId":"r1","kind":"send"});
        let receipt = cache
            .handle("client", &job, |id, text| {
                assert_eq!((id, text), ("actual-id", "请继续"));
                "unknown"
            })
            .unwrap();
        assert_eq!(receipt["status"], "unknown");
        assert!(receipt.get("text").is_none());
        assert_eq!(
            cache.handle("client", &job, |_, _| panic!()).unwrap(),
            receipt
        );
        job["sessionId"] = json!("other");
        assert_eq!(
            cache.handle("client", &job, |_, _| panic!()).unwrap()["status"],
            "rejected"
        );
        job["requestId"] = json!("r2");
        for id in ["", "../app", "x/y", "--help", "antigravity:app"] {
            job["sessionId"] = json!(id);
            assert_eq!(
                cache.handle("client", &job, |_, _| panic!()).unwrap()["status"],
                "rejected"
            );
        }
    }

    #[test]
    fn never_confirm_an_error_or_the_wrong_recipient() {
        for (output, code_ok, state) in [
            (
                r#"{"response":{"sendMessage":{"recipientId":"abc"}}}"#,
                true,
                "accepted",
            ),
            (r#"{"response":{"sendMessage":{}}}"#, true, "accepted"),
            (
                r#"{"response":{"sendMessage":{"recipientId":"another"}}}"#,
                true,
                "unknown",
            ),
            (
                r#"{"response":{"sendMessage":{"recipientId":"abc"}}}"#,
                false,
                "unknown",
            ),
            (r#"{"error":"trajectory not found"}"#, true, "rejected"),
            (r#"{"error":{"code":404}}"#, false, "rejected"),
            ("", true, "unknown"),
            ("unrecognized response", true, "unknown"),
        ] {
            assert_eq!(receipt(output.as_bytes(), "abc", code_ok), state);
        }
    }

    #[cfg(unix)]
    #[test]
    fn fake_agentapi_receives_only_arguments_and_exact_markdown() {
        use std::os::unix::fs::PermissionsExt;
        let root = env::temp_dir().join(nonce().unwrap());
        std::fs::create_dir(&root).unwrap();
        let exe = root.join("agentapi");
        std::fs::write(
            &exe,
            r#"#!/bin/sh
test "$1" = send-message && test "$2" = abc || exit 1
case "$3" in
    timeout) exec /bin/sleep 3 ;;
    error) exit 2 ;;
    --) shift ;;
esac
test "$#" = 3 || exit 3
printf %s "$3" > "$0.prompt"
printf %s '{"response":{"sendMessage":{"recipientId":"abc"}}}'
"#,
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let deadline = Duration::from_secs(2);
        let api = Launcher::test(&exe);
        for prompt in [
            "# 地图\n\n**完成**，写入 `$HOME`；'quote'",
            "- 列表\n- 下一步",
        ] {
            assert_eq!(invoke(&api, "abc", prompt, deadline), "accepted");
            assert_eq!(
                std::fs::read_to_string(root.join("agentapi.prompt")).unwrap(),
                prompt
            );
        }
        assert_eq!(invoke(&api, "abc", "error", deadline), "unknown");
        assert_eq!(
            invoke(&api, "abc", "timeout", Duration::from_millis(5)),
            "unknown"
        );
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(invoke(&api, "abc", "missing", deadline), "rejected");
    }
}
