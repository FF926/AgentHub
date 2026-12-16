//! Private local transport for desktop extensions and hooks. No HTTP or TCP server.
//! Per-launch key in the user's profile. Authenticate both peers *before* reading hook content.
use hmac::{Hmac, Mac};
#[cfg(windows)]
use interprocess::local_socket::{
    prelude::*, GenericNamespaced, Listener, ListenerOptions, Stream,
};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use sha2::Sha256;
#[cfg(unix)]
use std::os::unix::{
    fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    net::{UnixListener as Listener, UnixStream as Stream},
};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU8, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
};

const LIMIT: usize = 256 * 1024;

// UI state only, not proof that any particular integration has authenticated.
// No paths, OS messages or request content are sent to the UI.
#[derive(Clone, Copy)]
#[repr(u8)]
enum Availability {
    Offline,
    Starting,
    Ready,
    Busy,
    Invalid,
    Retrying,
}

static START: Mutex<()> = Mutex::new(());
static STATE: AtomicU8 = AtomicU8::new(Availability::Offline as u8);

pub(crate) fn status() -> &'static str {
    match STATE.load(Ordering::Acquire) {
        x if x == Availability::Starting as u8 => "starting",
        x if x == Availability::Ready as u8 => "ready",
        x if x == Availability::Busy as u8 => "busy",
        x if x == Availability::Invalid as u8 => "invalid",
        x if x == Availability::Retrying as u8 => "retrying",
        _ => "offline",
    }
}

fn publish(next: Availability) {
    if STATE.swap(next as u8, Ordering::AcqRel) != next as u8 {
        crate::bridge::ipc_changed();
    }
}

fn profile(
    explicit: Option<PathBuf>,
    home: impl FnOnce() -> Option<PathBuf>,
) -> io::Result<PathBuf> {
    // A restricted child environment may lack LOCALAPPDATA/HOME. Do not
    // override an explicit directory or search other users' profiles.
    let base = explicit
        .or_else(|| {
            let user = home()?;
            Some(if cfg!(windows) {
                user.join("AppData").join("Local")
            } else {
                user
            })
        })
        .filter(|p| p.is_absolute())
        .ok_or_else(invalid)?;
    Ok(base.join(if cfg!(windows) {
        "AgentHub"
    } else {
        ".agenthub"
    }))
}

type Secret = [u8; 32];
type Sign = Hmac<Sha256>;
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid local handshake")
}
fn random() -> io::Result<Secret> {
    let mut x = [0u8; 32];
    getrandom::fill(&mut x).map_err(|_| invalid())?;
    Ok(x)
}
pub(crate) fn location() -> io::Result<PathBuf> {
    let p = profile(
        env::var_os(if cfg!(windows) {
            "LOCALAPPDATA"
        } else {
            "HOME"
        })
        .map(PathBuf::from),
        env::home_dir,
    )?;
    let b = fs::DirBuilder::new();
    #[cfg(unix)]
    let mut b = b;
    #[cfg(unix)]
    b.mode(0o700);
    match b.create(&p) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let meta = fs::symlink_metadata(&p)?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(invalid());
    }
    #[cfg(unix)]
    if meta.uid() != unsafe { libc::geteuid() } || meta.permissions().mode() & 0o077 != 0 {
        return Err(invalid());
    }
    Ok(p)
}
fn auth(secret: &Secret, role: &[u8], a: &Secret, b: &Secret) -> Sign {
    let mut mac = Sign::new_from_slice(secret).expect("HMAC accepts 32-byte keys");
    mac.update(role);
    mac.update(a);
    mac.update(b);
    mac
}
fn read32(r: &mut impl Read) -> io::Result<Secret> {
    let mut b = [0; 32];
    r.read_exact(&mut b)?;
    Ok(b)
}
fn send(w: &mut impl Write, data: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(data)?;
    if bytes.is_empty() || bytes.len() > LIMIT {
        return Err(invalid());
    }
    w.write_all(&(bytes.len() as u32).to_be_bytes())?;
    w.write_all(&bytes)?;
    w.flush()
}
fn receive(r: &mut impl Read) -> io::Result<Value> {
    let mut size = [0; 4];
    r.read_exact(&mut size)?;
    let n = u32::from_be_bytes(size) as usize;
    if !(2..=LIMIT).contains(&n) {
        return Err(invalid());
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    let val: Value = serde_json::from_slice(&buf)?;
    if val.is_object() {
        Ok(val)
    } else {
        Err(invalid())
    }
}
#[cfg(windows)]
fn pipe(key: &Secret) -> String {
    let mut h = Sign::new_from_slice(key).expect("fixed size");
    h.update(b"pipe name");
    format!("AgentHub-{:x}", h.finalize().into_bytes())
}
#[cfg(windows)]
fn listen_at(_: &Path, key: &Secret) -> io::Result<Listener> {
    ListenerOptions::new()
        .name(pipe(key).to_ns_name::<GenericNamespaced>()?)
        .create_sync()
}
#[cfg(unix)]
fn listen_at(p: &Path, _: &Secret) -> io::Result<Listener> {
    let sock = p.join("hub.sock");
    if sock.exists() {
        fs::remove_file(&sock)?
    }
    Listener::bind(sock)
}
#[cfg(windows)]
fn open_at(_: &Path, key: &Secret) -> io::Result<Stream> {
    Stream::connect(pipe(key).to_ns_name::<GenericNamespaced>()?)
}
#[cfg(unix)]
fn open_at(p: &Path, _: &Secret) -> io::Result<Stream> {
    Stream::connect(p.join("hub.sock"))
}
fn timeout(stream: &Stream, seconds: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        stream.set_write_timeout(Some(std::time::Duration::from_secs(4)))?;
        stream.set_read_timeout(Some(std::time::Duration::from_secs(seconds)))
    }
    #[cfg(windows)]
    {
        let _ = (stream, seconds);
        Ok(())
    }
}
// A ZCode hook process is killed if the original window answers first.
// Stop offering its card as soon as the authenticated connection closes.
fn connected(stream: &Stream) -> bool {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let mut fd = libc::pollfd {
            fd: stream.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one initialized, live pollfd and a zero timeout.
        let n = unsafe { libc::poll(&mut fd, 1, 0) };
        n == 0 || (n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted)
    }
    #[cfg(windows)]
    {
        use std::{
            os::windows::io::{AsHandle, AsRawHandle},
            ptr::null_mut,
        };
        use windows_sys::Win32::System::Pipes::PeekNamedPipe;
        let Stream::NamedPipe(pipe) = stream;
        // SAFETY: borrow the existing pipe only, request no data.
        unsafe {
            PeekNamedPipe(
                pipe.as_handle().as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                null_mut(),
            ) != 0
        }
    }
}
fn serve(mut stream: Stream, key: Secret) -> io::Result<()> {
    timeout(&stream, 4)?;
    let a = random()?;
    stream.write_all(&a)?;
    let b = read32(&mut stream)?;
    auth(&key, b"client", &a, &b)
        .verify_slice(&read32(&mut stream)?)
        .map_err(|_| invalid())?;
    stream.write_all(&auth(&key, b"server", &a, &b).finalize().into_bytes())?;
    let data = receive(&mut stream)?;
    let response = crate::dispatch(data, || connected(&stream));
    send(&mut stream, &response)
}
pub fn call(data: Value) -> io::Result<Value> {
    let p = location()?;
    let key = read32(&mut File::open(p.join("channel"))?)?;
    let mut s = open_at(&p, &key)?;
    timeout(&s, 4)?;
    let a = read32(&mut s)?;
    let b = random()?;
    s.write_all(&b)?;
    s.write_all(&auth(&key, b"client", &a, &b).finalize().into_bytes())?;
    auth(&key, b"server", &a, &b)
        .verify_slice(&read32(&mut s)?)
        .map_err(|_| invalid())?;
    send(&mut s, &data)?;
    timeout(&s, 86)?;
    receive(&mut s)
}
pub fn listen() -> io::Result<()> {
    let _start = START.lock().unwrap_or_else(|e| e.into_inner());
    if matches!(status(), "ready" | "retrying") {
        return Err(io::Error::new(io::ErrorKind::AddrInUse, "AgentHub 已启动"));
    }
    publish(Availability::Starting);
    let result = start_listener();
    if let Err(e) = &result {
        publish(match e.kind() {
            io::ErrorKind::AddrInUse => Availability::Busy,
            io::ErrorKind::InvalidData
            | io::ErrorKind::InvalidInput
            | io::ErrorKind::PermissionDenied => Availability::Invalid,
            _ => Availability::Offline,
        });
    }
    result
}

fn start_listener() -> io::Result<()> {
    let dir = location()?;
    let mut opt = OpenOptions::new();
    opt.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    opt.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    let lock = opt.open(dir.join("instance.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => {
            return Err(io::Error::new(io::ErrorKind::AddrInUse, "AgentHub 已启动"))
        }
        Err(fs::TryLockError::Error(e)) => return Err(e),
    }
    let key = random()?;
    let listener = listen_at(&dir, &key)?;
    let mut f = opt.open(dir.join("channel"))?;
    f.set_len(0)?;
    f.write_all(&key)?;
    f.flush()?;
    drop(f);
    publish(Availability::Ready);
    thread::Builder::new()
        .name("agenthub-ipc".into())
        .spawn(move || {
            let _guard = lock;
            let count = Arc::new(AtomicUsize::new(0));
            // A single cancelled client or transient OS resource error must
            // not close the listener, drop the instance lock, and silently
            // disconnect every integration until the next GUI launch.
            let mut delay = 50;
            loop {
                let stream = match listener.accept() {
                    Ok(stream) => {
                        delay = 50;
                        publish(Availability::Ready);
                        stream
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        publish(Availability::Retrying);
                        thread::sleep(std::time::Duration::from_millis(delay));
                        delay = (delay * 2).min(2_000);
                        continue;
                    }
                };
                #[cfg(unix)]
                let stream = stream.0;
                if count.load(Ordering::Relaxed) >= 16 {
                    continue;
                }
                count.fetch_add(1, Ordering::Relaxed);
                let active = count.clone();
                if thread::Builder::new()
                    .name("agenthub-hook".into())
                    .spawn(move || {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            serve(stream, key)
                        }));
                        active.fetch_sub(1, Ordering::Relaxed);
                    })
                    .is_err()
                {
                    count.fetch_sub(1, Ordering::Relaxed);
                }
            }
        })?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_fallback_is_only_for_missing_variables() {
        let user = env::temp_dir().join("AgentHub-test-user");
        assert!(profile(None, || None).is_err());
        assert!(profile(Some("relative".into()), || Some(user.clone())).is_err());
        let conventional = if cfg!(windows) {
            user.join("AppData/Local/AgentHub")
        } else {
            user.join(".agenthub")
        };
        assert_eq!(profile(None, || Some(user.clone())).unwrap(), conventional);
        let custom = user.join("local");
        assert!(profile(Some(custom.clone()), || None)
            .unwrap()
            .starts_with(custom));
    }
    #[test]
    fn reject_oversized_or_truncated() {
        assert!(receive(&mut &u32::MAX.to_be_bytes()[..]).is_err());
        assert!(receive(&mut &[0, 0, 0, 8, 123, 125][..]).is_err());
    }
    #[test]
    fn bound_to_nonce_and_peer() {
        let k = [1; 32];
        let a = [2; 32];
        let b = [3; 32];
        let tag = auth(&k, b"client", &a, &b).finalize().into_bytes();
        assert!(auth(&k, b"server", &a, &b).verify_slice(&tag).is_err());
        assert!(auth(&k, b"client", &b, &a).verify_slice(&tag).is_err());
    }
    #[test]
    fn framed_utf8() {
        let v = json!({"text":"选择\n第一项"});
        let mut frame = Vec::new();
        send(&mut frame, &v).unwrap();
        assert_eq!(receive(&mut frame.as_slice()).unwrap(), v)
    }
}
