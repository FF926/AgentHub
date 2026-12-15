//! A child owns its stdio. Do not contact the desktop's IPC endpoint or open a socket.
//! Merge control actions and protocol events so an idle turn has no polling timer.
use super::{Action, Failure};
use serde_json::Value;
use std::{
    env,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::Duration,
};

const MAX_LINE: u64 = 4 * 1024 * 1024;
pub(super) const DISCONNECTED: &str = "Codex 通信已中断，请在原客户端核实本轮执行情况。";

pub(super) enum Event {
    Rpc(Value),
    Action(Action),
    End,
    Failed(&'static str),
}

pub(super) struct Transport {
    child: Child,
    events: Receiver<Event>,
    writer: SyncSender<Value>,
}

impl Drop for Transport {
    fn drop(&mut self) {
        // Also runs if the writer stops reading or this handler unwinds.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn executable() -> Option<PathBuf> {
    // Do not let the selected project shadow the configured CLI via a local
    // executable, nor pass a command line to cmd.exe or another shell.
    if let Some(path) = env::var_os("AGENTHUB_CODEX").map(PathBuf::from) {
        #[cfg(windows)]
        if !path.extension()?.eq_ignore_ascii_case("exe") {
            return None;
        }
        return (path.is_absolute() && path.is_file()).then_some(path);
    }
    let mut dirs: Vec<_> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect())
        .unwrap_or_default();
    #[cfg(windows)]
    if let Some(base) = env::var_os("APPDATA") {
        dirs.push(PathBuf::from(base).join("npm"));
    }
    #[cfg(not(windows))]
    {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        if let Some(home) = env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join(".local/bin"));
        }
        #[cfg(target_os = "macos")]
        dirs.push(PathBuf::from("/Applications/Codex.app/Contents/Resources"));
    }
    for dir in dirs.into_iter().filter(|d| d.is_absolute()) {
        let cli = dir.join(if cfg!(windows) { "codex.exe" } else { "codex" });
        if cli.is_file() {
            return Some(cli);
        }
        #[cfg(windows)]
        for arch in ["x86_64", "aarch64"] {
            let suffix = if arch == "x86_64" { "x64" } else { "arm64" };
            let vendor = format!("vendor/{arch}-pc-windows-msvc/codex/codex.exe");
            let base = dir.join("node_modules/@openai");
            for candidate in [
                base.join("codex").join(&vendor),
                base.join(format!("codex-win32-{suffix}")).join(&vendor),
                base.join(format!("codex/node_modules/@openai/codex-win32-{suffix}"))
                    .join(&vendor),
            ] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn read_events(input: impl Read, out: SyncSender<Event>) {
    let mut input = BufReader::new(input);
    let mut line = Vec::new();
    loop {
        line.clear();
        let Ok(n) = (&mut input).take(MAX_LINE + 1).read_until(b'\n', &mut line) else {
            break;
        };
        if n == 0 {
            break;
        }
        if n as u64 > MAX_LINE || line.last() != Some(&b'\n') {
            let _ = out.send(Event::Failed(
                "Codex 返回的单条消息过大或不完整，已关闭连接。",
            ));
            return;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
            break;
        };
        if !msg.is_object() {
            break;
        }
        if out.send(Event::Rpc(msg)).is_err() {
            return;
        }
    }
    let _ = out.send(Event::Failed(DISCONNECTED));
}

impl Transport {
    pub(super) fn open(cwd: &Path, actions: Receiver<Action>) -> Result<Self, Failure> {
        let exe = executable().ok_or(
            "未找到 Codex CLI。请安装并登录，或用 AGENTHUB_CODEX 指定可执行文件的绝对路径。",
        )?;
        let mut cmd = Command::new(exe);
        cmd.arg("app-server")
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let (tx, events) = mpsc::sync_channel(12);
        let (writer, rx) = mpsc::sync_channel::<Value>(8);
        let mut io = Self {
            child: cmd
                .spawn()
                .map_err(|_| "启动 Codex CLI 失败，请检查可执行文件、权限和工作目录。")?,
            events,
            writer,
        };
        let stdout = io.child.stdout.take().ok_or(DISCONNECTED)?;
        let mut stdin = io.child.stdin.take().ok_or(DISCONNECTED)?;
        let out = tx.clone();
        thread::Builder::new()
            .name("codex-stdout".into())
            .spawn(move || read_events(stdout, out))
            .map_err(|_| DISCONNECTED)?;
        let out = tx.clone();
        thread::Builder::new()
            .name("codex-stdin".into())
            .spawn(move || {
                for value in rx {
                    if serde_json::to_writer(&mut stdin, &value).is_err()
                        || stdin.write_all(b"\n").and_then(|_| stdin.flush()).is_err()
                    {
                        let _ = out.send(Event::Failed(DISCONNECTED));
                        break;
                    }
                }
            })
            .map_err(|_| DISCONNECTED)?;
        thread::Builder::new()
            .name("codex-control".into())
            .spawn(move || {
                for action in actions {
                    if tx.send(Event::Action(action)).is_err() {
                        return;
                    }
                }
                let _ = tx.send(Event::End);
            })
            .map_err(|_| DISCONNECTED)?;
        Ok(io)
    }

    pub(super) fn send(&self, msg: Value) -> Result<(), Failure> {
        self.writer.try_send(msg).map_err(|_| DISCONNECTED)
    }

    pub(super) fn recv(&self, timeout: Duration) -> Result<Event, Failure> {
        self.events
            .recv_timeout(timeout)
            .map_err(|_| "Codex 响应超时或请求过期，请在原客户端核实执行情况。")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_partial_or_oversized_rpc() {
        for invalid in [
            b"{}".to_vec(),
            vec![b' '; MAX_LINE as usize + 1],
            b"array\n".to_vec(),
        ] {
            let (tx, rx) = mpsc::sync_channel(2);
            read_events(&invalid[..], tx);
            assert!(matches!(rx.recv().unwrap(), Event::Failed(_)));
        }
    }
}
