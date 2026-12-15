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
pub(crate) const DISCONNECTED: &str = "Codex 通信已中断，请在原客户端核实本轮执行情况。";

pub(crate) enum Event {
    Rpc(Value),
    Action(Action),
    End,
    Failed(&'static str),
}

pub(crate) struct Transport {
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

pub(crate) fn executable() -> Option<PathBuf> {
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
        for app in ["Codex.app", "ChatGPT.app"] {
            dirs.push(
                PathBuf::from("/Applications")
                    .join(app)
                    .join("Contents/Resources"),
            );
            if let Some(home) = env::var_os("HOME") {
                dirs.push(
                    PathBuf::from(home)
                        .join("Applications")
                        .join(app)
                        .join("Contents/Resources"),
                );
            }
        }
    }
    for dir in dirs.into_iter().filter(|d| d.is_absolute()) {
        let cli = dir.join(if cfg!(windows) { "codex.exe" } else { "codex" });
        if cli.is_file() {
            // A Store app execution alias can be a zero-byte redirect to the
            // desktop GUI. Use its actual CLI resource instead.
            #[cfg(windows)]
            if !cli.metadata().is_ok_and(|m| m.len() > 0) {
                continue;
            }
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
    #[cfg(windows)]
    {
        desktop_binary()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

// Resolve package paths through the current user's AppX registration. This
// requires no elevation or enumeration of protected WindowsApps directories.
#[cfg(windows)]
fn store_binary() -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
        Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily},
    };
    let family: Vec<u16> = "OpenAI.Codex_2p2nqsd0c76g0\0".encode_utf16().collect();
    let (mut count, mut len) = (0u32, 0u32);
    // SAFETY: first call queries sizes with null buffers. The second receives
    // arrays of those exact lengths, and all returned names point into storage
    // kept alive until GetPackagePathByFullName has returned.
    let result = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            null_mut(),
            &mut len,
            null_mut(),
        )
    };
    if result != ERROR_INSUFFICIENT_BUFFER
        || !(1..=32).contains(&count)
        || !(1..=32768).contains(&len)
    {
        return None;
    }
    let mut names = vec![null_mut(); count as usize];
    let mut storage = vec![0u16; len as usize];
    let result = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut len,
            storage.as_mut_ptr(),
        )
    };
    if result != ERROR_SUCCESS {
        return None;
    }
    let mut path = vec![0u16; 32768];
    names
        .into_iter()
        .take(count as usize)
        .filter(|p| !p.is_null())
        .filter_map(|name| {
            let mut n = path.len() as u32;
            // SAFETY: name belongs to the still-live registration buffer, path is
            // writable for n wide characters; we only copy the reported prefix.
            if unsafe { GetPackagePathByFullName(name, &mut n, path.as_mut_ptr()) } != ERROR_SUCCESS
            {
                return None;
            }
            let base = PathBuf::from(OsString::from_wide(path.get(..n.checked_sub(1)? as usize)?));
            let exe = base.join("app/resources/codex.exe");
            (base.is_absolute() && exe.is_file()).then_some(exe)
        })
        .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
}

#[cfg(any(windows, test))]
fn cached_binary(root: &Path) -> Option<PathBuf> {
    // Store releases can publish a self-contained runtime beside the user's
    // package cache. Never select a half-installed or staging directory.
    let cache = root.join("OpenAI/Codex/bin");
    std::fs::read_dir(cache)
        .ok()?
        .flatten()
        .take(128)
        .filter(|e| {
            e.file_type().is_ok_and(|f| f.is_dir())
                && e.file_name()
                    .to_str()
                    .is_some_and(|s| s.len() == 16 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        })
        .filter_map(|e| {
            let path = e.path();
            for exe in [
                "codex.exe",
                "codex-windows-sandbox-setup.exe",
                "codex-command-runner.exe",
            ] {
                let md = path.join(exe).symlink_metadata().ok()?;
                if !md.is_file() || md.len() == 0 {
                    return None;
                }
            }
            Some(path.join("codex.exe"))
        })
        .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
}

#[cfg(windows)]
fn desktop_binary() -> Option<PathBuf> {
    let local = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    for base in [
        local.as_ref().map(|p| p.join("Programs")),
        env::var_os("ProgramFiles").map(PathBuf::from),
    ]
    .into_iter()
    .flatten()
    .filter(|p| p.is_absolute())
    {
        for app in ["Codex", "ChatGPT"] {
            let exe = base.join(app).join("resources/codex.exe");
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    store_binary().or_else(|| local.as_deref().and_then(cached_binary))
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
    pub(crate) fn open(cwd: &Path, actions: Receiver<Action>) -> Result<Self, Failure> {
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

    pub(crate) fn send(&self, msg: Value) -> Result<(), Failure> {
        self.writer.try_send(msg).map_err(|_| DISCONNECTED)
    }

    pub(crate) fn recv(&self, timeout: Duration) -> Result<Event, Failure> {
        self.events
            .recv_timeout(timeout)
            .map_err(|_| "Codex 响应超时或请求过期，请在原客户端核实执行情况。")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignore_incomplete_or_staging_desktop_installs() {
        let root =
            std::env::temp_dir().join(format!("agenthub-cli-fixture-{}", std::process::id()));
        let cache = root.join("OpenAI/Codex/bin");
        let staged = cache.join(".staging-example");
        let ready = cache.join("0123456789abcdef");
        std::fs::create_dir(&root).unwrap();
        for path in [&staged, &ready] {
            std::fs::create_dir_all(path).unwrap();
            for exe in ["codex.exe", "codex-command-runner.exe"] {
                std::fs::write(path.join(exe), b"example").unwrap();
            }
        }
        std::fs::write(staged.join("codex-windows-sandbox-setup.exe"), b"example").unwrap();
        assert_eq!(cached_binary(&root), None);
        std::fs::write(ready.join("codex-windows-sandbox-setup.exe"), b"example").unwrap();
        assert_eq!(cached_binary(&root), Some(ready.join("codex.exe")));
        std::fs::remove_dir_all(root).unwrap();
    }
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
