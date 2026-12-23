#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod windows;
use agenthub::request;
use serde_json::{json, Value};
use std::io::{self, BufRead, Read, Write};
fn emit(data: Value) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{}", data);
    let _ = out.flush();
}
fn demo() {
    request(json!({"op":"demo","enabled":true}));
}
fn smoke() {
    demo();
    let data = request(json!({"op":"snapshot"}));
    let first = &data["sessions"][0];
    assert_eq!(data["sessions"].as_array().map(Vec::len), Some(4));
    let cmd = json!({"op":"send","text":"重试 3 次","id":first["id"],"request":first["request"]});
    assert_eq!(request(cmd.clone())["ok"], true);
    assert_eq!(request(cmd)["ok"], false);
    emit(json!({"ok":true,"smoke":"agenthub"}))
}
fn console(hook: bool) {
    let mut stdin = io::stdin().lock();
    let mut s = String::new();
    let mut first = hook;
    if !hook {
        if let Err(e) = agenthub::listen() {
            eprintln!("本地钩子未启动，仍可使用标准输入：{e}")
        }
    }
    loop {
        s.clear();
        match stdin.by_ref().take(512 * 1024).read_line(&mut s) {
            Ok(0) | Err(_) => break,
            _ => {}
        }
        if s.len() >= 512 * 1024 {
            break;
        }
        let value = serde_json::from_str::<Value>(&s).unwrap_or(Value::Null);
        if first {
            first = false;
            std::thread::spawn(move || emit(json!({"hookResponse":agenthub::process_hook(value)})));
            continue;
        }
        let exit = value["op"] == "shutdown";
        emit(request(value));
        if exit {
            break;
        }
    }
    request(json!({"op":"shutdown"}));
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("hook")
            if matches!(
                args.get(1).map(String::as_str),
                Some(
                    "claude"
                        | "zcode"
                        | "antigravity"
                        | "codex"
                        | "antigravity-review"
                        | "zcode-review"
                        | "zcode-reply"
                )
            ) || args.get(1).is_some_and(|p| agenthub::integrations::supported(p)) =>
        {
            let provider = &args[1];
            let mut bytes = Vec::new();
            let payload = if io::stdin().take(262145).read_to_end(&mut bytes).is_ok()
                && bytes.len() <= 262144
            {
                serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .filter(Value::is_object)
            } else {
                None
            };
            if provider == "zcode-reply" {
                agenthub::zcode_reply_hook(payload.unwrap_or_default(), |out| {
                    let mut stdout = io::stdout().lock();
                    writeln!(stdout, "{out}")
                        .and_then(|_| stdout.flush())
                        .is_ok()
                });
            } else if provider == "zcode-review" {
                emit(
                    payload
                        .map(agenthub::zcode_hook)
                        .unwrap_or_else(|| json!({})),
                );
            } else if provider == "antigravity-review" {
                // "allow" delegates to the host's normal permission policy.
                // Only the interactive review path can return auto_approve.
                let response = payload
                    .map(|j| agenthub::forward_hook(provider, j))
                    .unwrap_or_default();
                if response["decision"].is_string() {
                    emit(response)
                } else {
                    emit(json!({"decision":"allow"}))
                }
            } else if provider == "antigravity" {
                if let Some(input) = payload.filter(|j| j["hookEventName"] == "Stop") {
                    agenthub::forward_hook(provider, input);
                    emit(json!({"decision":"stop"}))
                }
            } else {
                emit(
                    payload
                        .map(|j| agenthub::forward_hook(provider, j))
                        .unwrap_or_else(|| json!({})),
                )
            }
        }
        Some("--ask-mcp") => agenthub::sidecar::mcp(),
        Some("--codex-hook") => emit(agenthub::codex_hook_config()),
        Some("--antigravity-statusline") => agenthub::antigravity_status_line(),
        Some("--antigravity-sidecar") => agenthub::sidecar::run(),
        Some(action @ ("--install-antigravity" | "--remove-antigravity" | "--export-zcode")) => {
            let op = match action {
                "--install-antigravity" => "installAgy",
                "--remove-antigravity" => "removeAgy",
                _ => "exportZcode",
            };
            let result = request(json!({"op":"desktopSetup","action":op}));
            let success = result["ok"] == true;
            emit(result);
            if !success {
                std::process::exit(1);
            }
        }
        Some("--smoke-test") => smoke(),
        Some("--stdio") => console(false),
        Some("--hook-stdio") => console(true),
        Some("--version") => println!("AgentHub {}", env!("CARGO_PKG_VERSION")),
        #[cfg(windows)]
        None | Some("--demo") | Some("--ui-smoke") => {
            let demo_mode = matches!(
                args.first().map(String::as_str),
                Some("--demo" | "--ui-smoke")
            );
            if demo_mode {
                demo()
            }
            windows::run();
            request(json!({"op":"shutdown"}));
        }
        #[cfg(not(windows))]
        Some("--demo") => {
            demo();
            console(false)
        }
        _ => eprintln!("AgentHub CLI · --stdio | --demo | --smoke-test | hook claude"),
    }
}
