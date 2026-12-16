//! A user-requested refresh asks for ZCode alone. Automatic samples use only
//! Magpie's published quota cache, never providers, login files or keychains.
use super::{checked_file, user_dir};
use crate::usage::{event_time, TIMEOUT};
use serde_json::Value;
use std::{
    env,
    fs::File,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub(in crate::usage) fn cached(providers: &[&str]) -> Option<Value> {
    let dir = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|x| x.is_absolute())
        .or_else(|| Some(user_dir()?.join(".config")))?;
    let file = checked_file(&dir.join("magpie/quotas.json"), 2 * 1024 * 1024)?;
    let v: Value = serde_json::from_reader(BufReader::new(file.take(2 * 1024 * 1024))).ok()?;
    Some(Value::Array(
        v.as_object()?
            .iter()
            .filter_map(|(k, row)| {
                let (id, _) = k.split_once('/')?;
                if !providers.contains(&id) || row["quota"]["provider"] != id {
                    return None;
                }
                let mut card = row["quota"].as_object()?.clone();
                card.insert("asOf".into(), row.get("at")?.clone());
                Some(Value::Object(card))
            })
            .collect(),
    ))
}

// Go's time.Time JSON may carry a local offset and nanoseconds.
pub(in crate::usage) fn at(v: &Value) -> Option<u64> {
    let s = v.as_str()?;
    if s.ends_with('Z') {
        return event_time(s);
    }
    let (date, offset) = s.split_at_checked(s.len().checked_sub(6)?)?;
    if !offset.is_ascii() || offset.as_bytes()[3] != b':' {
        return None;
    }
    let h = offset[1..3].parse::<i64>().ok()?;
    let m = offset[4..].parse::<i64>().ok()?;
    if !(0..=23).contains(&h) || !(0..=59).contains(&m) {
        return None;
    }
    let sign = match offset.as_bytes()[0] {
        b'+' => -1,
        b'-' => 1,
        _ => return None,
    };
    event_time(&format!("{date}Z"))?.checked_add_signed(sign * (h * 3600 + m * 60))
}

fn native(p: &Path) -> bool {
    let executable = if cfg!(windows) {
        "magpie.exe"
    } else {
        "magpie"
    };
    if !p.is_absolute()
        || !p
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(executable))
        || !p.is_file()
    {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !p
            .metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
        {
            return false;
        }
    }
    let mut magic = [0; 4];
    if File::open(p)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_err()
    {
        return false;
    }
    #[cfg(windows)]
    {
        magic.starts_with(b"MZ")
    }
    #[cfg(target_os = "macos")]
    {
        matches!(
            u32::from_be_bytes(magic),
            0xcffaedfe | 0xcafebabe | 0xcafebabf
        )
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        &magic == b"\x7fELF"
    }
}

fn executable(home: &Path) -> Option<PathBuf> {
    if let Some(p) = env::var_os("AGENTHUB_MAGPIE").map(PathBuf::from) {
        return native(&p).then_some(p);
    }
    let mut dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect())
        .unwrap_or_default();
    dirs.push(home.join(".local/bin"));
    #[cfg(windows)]
    if let Some(local) = env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        dirs.extend([
            local.join("Programs/magpie"),
            local.join("magpie"),
            local.join("Microsoft/WinGet/Links"),
        ]);
    }
    #[cfg(target_os = "macos")]
    dirs.extend([
        PathBuf::from("/Applications/Magpie.app/Contents/MacOS"),
        home.join("Applications/Magpie.app/Contents/MacOS"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    let name = if cfg!(windows) {
        "magpie.exe"
    } else {
        "magpie"
    };
    dirs.into_iter().map(|p| p.join(name)).find(|p| native(p))
}

pub(super) fn ask() -> Option<Value> {
    let home = user_dir()?;
    let path = executable(&home)?;
    let mut cmd = Command::new(path);
    cmd.current_dir(home)
        .args(["quota", "refresh", "zcode", "--json"])
        .env("DO_NOT_TRACK", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().ok()?;
    let response = (|| {
        let stream = child.stdout.take()?;
        let (tx, rx) = mpsc::sync_channel(1);
        const MAX: usize = 256 * 1024;
        thread::Builder::new()
            .name("magpie-zcode".into())
            .spawn(move || {
                let mut buf = Vec::new();
                if stream.take(MAX as u64 + 1).read_to_end(&mut buf).is_ok() && buf.len() <= MAX {
                    let _ = tx.send(buf);
                }
            })
            .ok()?;
        let end = Instant::now() + TIMEOUT;
        let output = rx.recv_timeout(TIMEOUT).ok()?;
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => {
                    return serde_json::from_slice(&output).ok()
                }
                Ok(None) if Instant::now() < end => thread::sleep(Duration::from_millis(20)),
                _ => return None,
            }
        }
    })();
    let _ = child.kill();
    let _ = child.wait();
    response
}
