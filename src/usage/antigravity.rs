//! Supported agy account surfaces only. Refresh is a user action: it makes
//! one live quota request. Automatic updates are local and never start agy.
//! https://antigravity.google/docs/cli/commands/usage/
//! https://antigravity.google/docs/cli/statusline/
mod buckets;
use super::{work_dir, Reading, TIMEOUT};
use crate::{acp, bridge, ipc};
use buckets::Sample;
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const FAILURE: &str = "agy 查询失败，请检查登录。API 密钥模式无套餐额度";
const TIMEOUT_ERROR: &str = "agy 额度查询超时，请稍后刷新";
const SETUP: &str = "请安装并登录 Antigravity CLI，再点刷新用量";
const MAX: u64 = 512 * 1024;
const FRESH: u64 = 900;
const LOCAL: &str = "antigravity-quota.json";

pub(super) fn gemini_buckets(v: &Value, at: u64) -> Reading {
    Sample::cli(v, at)?.render(at, at, 1800, "agy")
}

// Neither call reads stdin. Limit both child lifetime and bytes collected
// even if a broken executable or its descendants never close stdout.
fn run(path: &Path, args: &[&str], timeout: Duration) -> Result<Vec<u8>, &'static str> {
    let mut cli = Command::new(path);
    cli.current_dir(work_dir()?)
        .args(args)
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cli.creation_flags(0x0800_0000);
    }
    let mut child = cli.spawn().map_err(|_| SETUP)?;
    let result = (|| {
        let output = child.stdout.take().ok_or(FAILURE)?;
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("agy-usage".into())
            .spawn(move || {
                let mut bytes = Vec::new();
                if output.take(MAX + 1).read_to_end(&mut bytes).is_ok() && bytes.len() as u64 <= MAX
                {
                    let _ = tx.send(bytes);
                }
            })
            .map_err(|_| FAILURE)?;
        let until = Instant::now() + timeout;
        let data = rx.recv_timeout(timeout).map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => TIMEOUT_ERROR,
            mpsc::RecvTimeoutError::Disconnected => FAILURE,
        })?;
        loop {
            match child.try_wait() {
                Ok(Some(s)) if s.success() => return Ok(data),
                Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(20)),
                Ok(None) => return Err(TIMEOUT_ERROR),
                _ => return Err(FAILURE),
            }
        }
    })();
    let _ = child.kill();
    let _ = child.wait();
    result
}

fn standalone(version: &[u8]) -> bool {
    String::from_utf8_lossy(version)
        .split_whitespace()
        .any(|word| {
            let mut fields = word.trim_start_matches('v').split('.');
            let parse = |s: Option<&str>| s.and_then(|n| n.parse::<u32>().ok());
            match (
                parse(fields.next()),
                parse(fields.next()),
                parse(fields.next()),
            ) {
                (Some(major), Some(minor), Some(patch)) if fields.next().is_none() => {
                    (major, minor, patch) >= (1, 5, 22)
                }
                _ => false,
            }
        })
}

fn manual_query() -> Reading {
    let path = acp::executable("Antigravity").ok_or(SETUP)?;
    if !path
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(if cfg!(windows) { "agy.exe" } else { "agy" }))
    {
        return Err(SETUP);
    }
    let version = run(&path, &["--version"], Duration::from_secs(3))?;
    // Only use the new subcommand when the installed CLI supports it.
    // Never retry a failed command with a second quota request.
    let args: &[&str] = if standalone(&version) {
        &["usage", "--json"]
    } else {
        &["-p", "/usage", "--output-format", "json"]
    };
    let data = run(&path, args, TIMEOUT)?;
    let v = serde_json::from_slice(&data).map_err(|_| FAILURE)?;
    gemini_buckets(&v, bridge::now())
}

fn read(path: &Path) -> Option<Value> {
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX {
        return None;
    }
    serde_json::from_reader(io::BufReader::new(fs::File::open(path).ok()?.take(MAX))).ok()
}

fn cached(hud: bool, now: u64) -> Option<Value> {
    let path = if hud {
        // Read only the one quota report, not the HUD database, identities
        // or hook inbox. Group and label strings are normalized on import.
        let home = work_dir().ok()?;
        #[cfg(windows)]
        let dir = home.join(".agenthud/data");
        #[cfg(target_os = "macos")]
        let dir = home.join("Library/Application Support/app.agenthud.mac");
        #[cfg(not(any(target_os = "macos", windows)))]
        let dir = home.join(".local/share/app.agenthud.linux");
        dir.join("antigravity-usage.json")
    } else {
        ipc::location().ok()?.join(LOCAL)
    };
    let v = read(&path)?;
    let at = buckets::stamp(&v["at"])?;
    if hud {
        Sample::hud(&v, at)?
            .render(at, now, FRESH, "Agent HUD 缓存")
            .ok()
    } else {
        Sample::decode(&v)?
            .render(at, now, FRESH, "agy 状态行")
            .ok()
    }
}

fn magpie(cards: &Value, now: u64) -> Option<Value> {
    let mut available = cards.as_array()?.iter().filter_map(|v| {
        let at = buckets::stamp(&v["asOf"])?;
        (at <= now && now - at < FRESH).then_some((v, at))
    });
    let (card, at) = available.next()?;
    if available.next().is_some()
        || card["readDeferred"] == true
        || !card["readError"].as_str().unwrap_or("").is_empty()
        || !card["error"].as_str().unwrap_or("").is_empty()
    {
        return None;
    }
    Sample::magpie(card, at)?
        .render(at, now, FRESH, "Magpie 缓存")
        .ok()
}

pub(super) fn query(manual: bool) -> Reading {
    let failure = if manual {
        match manual_query() {
            Ok(v) => return Ok(v),
            Err(reason) => reason,
        }
    } else if acp::executable("Antigravity").is_some() {
        "点刷新读取 agy 额度，或配置 CLI 状态行"
    } else {
        SETUP
    };
    let now = bridge::now();
    let mut data = cached(false, now)
        .or_else(|| {
            magpie(
                &super::zcode::magpie_cache(&["agy-cli", "agy-tui", "antigravity"])?,
                now,
            )
        })
        .or_else(|| cached(true, now))
        .ok_or(failure)?;
    if manual {
        data["usageError"] = json!(format!("{failure}。显示近期本机缓存"));
    }
    Ok(data)
}

// At most one report per second and one per minute while the displayed
// values are stable. Atomic replace never truncates the last good sample.
fn store(dir: PathBuf, report: &Value) -> io::Result<bool> {
    let path = dir.join(LOCAL);
    if let Some(old) = read(&path) {
        let now = report["at"].as_u64().unwrap_or(0);
        let previous = old["at"].as_u64().unwrap_or(0);
        if now == previous
            || (now > previous && now - previous < 60 && old["pools"] == report["pools"])
        {
            return Ok(false);
        }
    }
    let tmp = dir.join(format!("agy-{}.tmp", std::process::id()));
    let mut opts = fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut output = opts.open(&tmp)?;
    let written = output.write_all(report.to_string().as_bytes());
    drop(output);
    if let Err(e) = written.and_then(|_| fs::rename(&tmp, &path)) {
        let _ = fs::remove_file(tmp);
        return Err(e);
    }
    Ok(true)
}

/// Invoked by the user's optional interactive statusLine. This process
/// neither starts a network query nor relays any part of the stdin payload.
pub fn status_line() {
    let mut bytes = Vec::new();
    if io::stdin().take(MAX + 1).read_to_end(&mut bytes).is_err() || bytes.len() as u64 > MAX {
        return;
    }
    let Ok(v) = serde_json::from_slice(&bytes) else {
        return;
    };
    let now = bridge::now();
    let Some(sample) = Sample::status(&v, now) else {
        return;
    };
    let Ok(out) = sample.render(now, now, FRESH, "agy") else {
        return;
    };
    let labels = [
        ("quotaLabel", "quota", "quotaAmount"),
        ("weeklyLabel", "weekly", "weeklyAmount"),
    ]
    .iter()
    .filter_map(|&(name, key, amount)| {
        let label = out[name].as_str()?;
        Some(match out[key].as_u64() {
            Some(percent) => format!("{label} {percent}%"),
            None => format!("{label} 剩余 {}", out[amount].as_u64()?),
        })
    })
    .collect::<Vec<_>>()
    .join(" · ");
    println!("{} · {labels}", out["source"].as_str().unwrap_or("agy"));
    if !ipc::location()
        .and_then(|p| store(p, &sample.encode(now)))
        .unwrap_or(false)
    {
        return;
    }
    let (tx, rx) = mpsc::sync_channel(1);
    if thread::Builder::new()
        .spawn(move || {
            let _ = ipc::call(json!({"provider":"antigravity-quota"}));
            let _ = tx.send(());
        })
        .is_ok()
    {
        let _ = rx.recv_timeout(Duration::from_millis(120));
    }
}

// Ignore the caller's payload. The signal only invalidates the cache.
pub(crate) fn notify() -> Value {
    if let Some(data) = cached(false, bridge::now()) {
        bridge::agy_status(data);
    }
    json!({})
}

#[cfg(test)]
mod tests;
