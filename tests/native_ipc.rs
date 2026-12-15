//! Cross-process test. Run on actual OS runners with local IPC enabled.
use agenthub::request;
use serde_json::{json, Value};
use std::{
    env, fs,
    io::Write,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
#[test]
#[ignore = "requires a runner allowing AF_UNIX or Windows named pipes; CI runs this explicitly"]
fn authenticated_hook_is_delivered_once() {
    #[cfg(not(target_os = "macos"))]
    let temp = env::temp_dir().join(format!("ah-{}-ipc", std::process::id()));
    #[cfg(target_os = "macos")]
    let temp = std::path::PathBuf::from("/tmp").join(format!("ah-{}-ipc", std::process::id()));
    fs::create_dir(&temp).unwrap();
    env::set_var(
        if cfg!(windows) {
            "LOCALAPPDATA"
        } else {
            "HOME"
        },
        &temp,
    );
    agenthub::listen().unwrap();
    assert!(agenthub::listen().is_err());
    let mut hook = Command::new(env!("CARGO_BIN_EXE_agenthub"))
        .args(["hook", "claude"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(hook.stdin.take().unwrap(),"{}",json!({"hook_event_name":"PermissionRequest","session_id":"test","cwd":"/tmp/project","tool_name":"Read","tool_input":{"file_path":"sample.csv"}})).unwrap();
    let now = Instant::now();
    loop {
        let snap = request(json!({"op":"snapshot"}));
        let s = &snap["sessions"][0];
        if s["status"] == "approval" {
            let action = json!({"op":"approve","id":s["id"],"request":s["request"],"allow":false});
            assert_eq!(request(action.clone())["ok"], true);
            assert_eq!(request(action)["ok"], false);
            break;
        }
        if now.elapsed() > Duration::from_secs(8) {
            let _ = hook.kill();
            let _ = hook.wait();
            panic!("no IPC event: {snap}")
        }
        thread::sleep(Duration::from_millis(25));
    }
    let output = hook.wait_with_output().unwrap();
    assert!(output.status.success());
    let resp: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(resp["hookSpecificOutput"]["decision"]["behavior"], "deny");
    let _ = fs::remove_dir_all(&temp);
}
