//! A background process launched only by the user's Antigravity App.
//! https://antigravity.google/docs/sidecars/ documents agentapi on its PATH.
//! The authenticated AgentHub channel never exposes a general command runner.
mod config;
pub use config::{install, installed, uninstall};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn nonce() -> Result<String, String> {
    let mut id = [0u8; 16];
    getrandom::fill(&mut id).map_err(|_| "无法生成本机标识。")?;
    Ok(format!("{:032x}", u128::from_be_bytes(id)))
}

// Only the actual binary on the host-provided PATH. Never let Windows
// resolve an executable from the sidecar's working directory or use cmd.
fn agentapi() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "agentapi.exe"
    } else {
        "agentapi"
    };
    env::split_paths(&env::var_os("PATH")?)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(name))
        .find(|path| {
            let Ok(m) = path.metadata() else { return false };
            #[cfg(unix)]
            if std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 == 0 {
                return false;
            }
            m.is_file()
        })
}

fn invoke(program: &Path, id: &str, text: &str, timeout: Duration) -> &'static str {
    let mut cmd = Command::new(program);
    cmd.args(["send-message", id]);
    if text.starts_with('-') {
        // Markdown lists and horizontal rules must not be parsed as CLI flags.
        cmd.arg("--");
    }
    cmd.arg(text)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
    let Ok(mut child) = cmd.spawn() else {
        return "rejected";
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(exit)) if exit.success() => return "accepted",
            Ok(None) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(50)),
            // The client may have accepted the message before a timeout or
            // error. Do not retry the prompt or silently start a new thread.
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return "unknown";
            }
        }
    }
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

fn exchange(client: &str, program: &Path, receipts: &mut Receipts) -> bool {
    let Ok(response) = crate::ipc::call(json!({
        "provider":"desktop","agent":"Antigravity","event":"poll","client":client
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
    while installed() {
        // Long poll via a named pipe / Unix domain socket, with offline backoff.
        let start = Instant::now();
        if agentapi().is_some_and(|program| exchange(&client, &program, &mut receipts)) {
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
"#,
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let deadline = Duration::from_secs(2);
        for prompt in [
            "# 地图\n\n**完成**，写入 `$HOME`；'quote'",
            "- 列表\n- 下一步",
        ] {
            assert_eq!(invoke(&exe, "abc", prompt, deadline), "accepted");
            assert_eq!(
                std::fs::read_to_string(root.join("agentapi.prompt")).unwrap(),
                prompt
            );
        }
        assert_eq!(invoke(&exe, "abc", "error", deadline), "unknown");
        assert_eq!(
            invoke(&exe, "abc", "timeout", Duration::from_millis(5)),
            "unknown"
        );
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(invoke(&exe, "abc", "missing", deadline), "rejected");
    }
}
