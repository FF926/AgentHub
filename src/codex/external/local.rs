//! Connect to an existing, local Codex control socket. No daemon startup,
//! remote URLs, token files, execution requests or fallback server process.
use super::*;
use std::{
    env, fs,
    io::{self, BufReader},
    path::PathBuf,
};
use wire::Frame;

fn socket() -> Option<PathBuf> {
    let home =
        env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)?;
    let root = env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    resume::local_dir(root.to_str()?)?;
    #[cfg(windows)]
    if !root.starts_with(&home) {
        return None;
    }
    let dir = root.join("app-server-control");
    let path = dir.join("app-server-control.sock");
    let parent = dir.symlink_metadata().ok()?;
    if !parent.is_dir() {
        return None;
    }
    #[cfg(unix)]
    {
        use sha2::{Digest, Sha256};
        use std::os::unix::{
            ffi::OsStrExt,
            fs::{FileTypeExt, MetadataExt},
        };
        // SAFETY: geteuid has no arguments or side effects.
        let uid = unsafe { libc::geteuid() };
        if parent.uid() != uid || parent.mode() & 0o022 != 0 {
            return None;
        }
        // Current Codex points the conventional socket at the user-private,
        // hashed location. Never follow an alias to an arbitrary endpoint.
        let path = if path.symlink_metadata().ok()?.is_symlink() {
            let canonical = dir.canonicalize().ok()?.join("app-server-control.sock");
            let hash = Sha256::digest(canonical.as_os_str().as_bytes());
            let private = fs::canonicalize("/tmp")
                .ok()?
                .join(format!("codex-daemon-{uid}"));
            let meta = private.symlink_metadata().ok()?;
            let target = private.join(format!("{hash:x}"));
            if !meta.is_dir()
                || meta.uid() != uid
                || meta.mode() & 0o777 != 0o700
                || fs::read_link(path).ok()? != target
            {
                return None;
            }
            target
        } else {
            path
        };
        let meta = path.symlink_metadata().ok()?;
        (meta.file_type().is_socket() && meta.uid() == uid && meta.mode() & 0o077 == 0)
            .then_some(path)
    }
    #[cfg(windows)]
    {
        use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
        use windows_sys::Win32::{
            Foundation::INVALID_HANDLE_VALUE,
            Storage::FileSystem::{
                FindClose, FindFirstFileW, FILE_ATTRIBUTE_REPARSE_POINT, WIN32_FIND_DATAW,
            },
        };
        // Do not follow junctions. A Windows AF_UNIX socket is a specific
        // reparse point, not a regular file, named pipe, or shortcut.
        if parent.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || fs::symlink_metadata(&root).ok()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT
                != 0
        {
            return None;
        }
        let search = path
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        // SAFETY: search is a live nul-terminated UTF-16 path. The output
        // buffer is read only on success and that handle is closed once.
        let tag = unsafe {
            let mut data: WIN32_FIND_DATAW = std::mem::zeroed();
            let handle = FindFirstFileW(search.as_ptr(), &mut data);
            if handle == INVALID_HANDLE_VALUE {
                return None;
            }
            FindClose(handle);
            data.dwReserved0
        };
        (tag == 0x8000_0023).then_some(path)
    }
}

#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Stream = std::process::Child;

struct Guard(Stream);
impl Drop for Guard {
    fn drop(&mut self) {
        #[cfg(unix)]
        let _ = self.0.shutdown(std::net::Shutdown::Both);
        #[cfg(windows)]
        {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(super) struct Socket {
    _guard: Guard,
    pub(super) rx: mpsc::Receiver<Frame>,
    out: mpsc::SyncSender<(u8, Vec<u8>)>,
}

impl Socket {
    pub(super) fn open() -> Option<Self> {
        let path = socket()?;
        #[cfg(unix)]
        let (guard, input, mut output) = {
            let stream = Stream::connect(path).ok()?;
            stream
                .set_write_timeout(Some(Duration::from_secs(4)))
                .ok()?;
            let reader = stream.try_clone().ok()?;
            let writer = stream.try_clone().ok()?;
            (Guard(stream), reader, writer)
        };
        #[cfg(windows)]
        let (guard, input, mut output) = {
            use std::{
                os::windows::process::CommandExt,
                process::{Command, Stdio},
            };
            // The Codex proxy is a raw stdio relay to the existing local
            // socket. No shell, remote default, or fallback to app-server.
            let mut proxy = Guard(super::super::transport::with_runtime(|exe| {
                Command::new(exe)
                    .args(["app-server", "proxy", "--sock"])
                    .arg(&path)
                    .creation_flags(0x0800_0000)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()
            })?);
            let (input, output) = (proxy.0.stdout.take()?, proxy.0.stdin.take()?);
            (proxy, input, output)
        };
        let (tx, rx) = mpsc::sync_channel(16);
        let (out, write) = mpsc::sync_channel::<(u8, Vec<u8>)>(16);
        let expected = wire::start(&mut output).ok()?;
        thread::Builder::new()
            .name("codex-live-in".into())
            .spawn(move || {
                let post = |frame| {
                    tx.send(frame)
                        .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))
                };
                let mut input = BufReader::new(input);
                if wire::handshake(&mut input, &expected).is_ok() && post(Frame::Ready).is_ok() {
                    let _ = wire::read(input, post);
                }
            })
            .ok()?;
        thread::Builder::new()
            .name("codex-live-out".into())
            .spawn(move || {
                for (op, data) in write {
                    if wire::send(&mut output, op, data).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            _guard: guard,
            rx,
            out,
        })
    }
    pub(super) fn pong(&self, data: Vec<u8>) -> Option<()> {
        self.out.try_send((10, data)).ok()
    }
    pub(super) fn send(&self, msg: Value) -> Option<()> {
        self.out.try_send((1, serde_json::to_vec(&msg).ok()?)).ok()
    }
}
