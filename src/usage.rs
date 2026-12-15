//! Read plan windows through each CLI's own account channel. No model turn,
//! credential files, API keys, project files or user prompts are needed.
use crate::{
    bridge,
    codex::transport::{Event, Transport},
};
use serde_json::{json, Value};
use std::{
    env,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(18);
const CODEX_FAILURE: &str = "Codex 未返回套餐额度，请确认已通过 ChatGPT 登录 Codex CLI";
const CLAUDE_FAILURE: &str = "Claude Code 未返回套餐额度，请检查登录和 CLI 版本";
pub(crate) const WINDOWS: [(&str, &str, &str); 2] = [
    ("quota", "quotaAt", "resetAt"),
    ("weekly", "weeklyAt", "weeklyResetAt"),
];

fn seconds(value: &Value) -> Option<u64> {
    if let Some(n) = value.as_u64() {
        return Some(if n > 100_000_000_000 { n / 1000 } else { n });
    }
    let s = value.as_str()?;
    event_time(s).or_else(|| s.parse::<u64>().ok())
}

// Missing windows are omitted, not zeroed. Only a window whose own reset time
// has not passed may be reported as a measured percentage.
fn window(out: &mut Value, index: usize, at: u64, used: Option<f64>, reset: &Value) {
    let Some(used) = used.filter(|v| (0.0..=100.0).contains(v)) else {
        return;
    };
    let (key, stamp, end) = WINDOWS[index];
    let deadline = seconds(reset).unwrap_or(0);
    if deadline != 0 && deadline <= at {
        return;
    }
    out[key] = json!((100.0 - used + 1e-9).floor() as i64);
    out[stamp] = json!(at);
    out[end] = json!(deadline);
}

/// Accept both the CLI's account responses and the on-disk snake_case format.
/// A model-specific or review-only allowance is not the main Codex allowance.
pub(crate) fn codex_limits(limits: &Value, at: u64) -> Value {
    let mut delta = json!({});
    if limits
        .get("limitId")
        .or_else(|| limits.get("limit_id"))
        .and_then(Value::as_str)
        .is_some_and(|id| !id.eq_ignore_ascii_case("codex"))
    {
        return delta;
    }
    for w in [&limits["primary"], &limits["secondary"]] {
        let field = |name: &str, alt: &str| w.get(name).unwrap_or(&w[alt]);
        let index = match field("windowDurationMins", "window_minutes").as_u64() {
            Some(300) => 0,
            Some(10080) => 1,
            _ => continue,
        };
        window(
            &mut delta,
            index,
            at,
            field("usedPercent", "used_percent").as_f64(),
            field("resetsAt", "resets_at"),
        );
    }
    delta
}

fn codex_response(result: &Value, at: u64) -> Value {
    let preferred = &result["rateLimitsByLimitId"]["codex"];
    let limits = if preferred.is_object() {
        preferred
    } else {
        &result["rateLimits"]
    };
    codex_limits(limits, at)
}

/// Claude's account response uses percent. Streamed rate_limit_event uses a
/// fraction and reports just one of the windows at a time.
pub(crate) fn claude_limits(event: &Value, at: u64) -> Value {
    let mut out = json!({});
    if event["type"] == "rate_limit_event" {
        let info = &event["rate_limit_info"];
        let index = match info["rateLimitType"].as_str() {
            Some("five_hour") => 0,
            Some("seven_day") => 1,
            _ => return out,
        };
        window(
            &mut out,
            index,
            at,
            info["utilization"].as_f64().map(|v| v * 100.0),
            &info["resetsAt"],
        );
    } else if event["rate_limits_available"] != false {
        for (index, name) in ["five_hour", "seven_day"].iter().enumerate() {
            let w = &event["rate_limits"][*name];
            window(
                &mut out,
                index,
                at,
                w["utilization"]
                    .as_f64()
                    .or_else(|| w["used_percentage"].as_f64()),
                &w["resets_at"],
            );
        }
    }
    out
}

type Reading = Result<Value, &'static str>;

fn work_dir() -> Result<PathBuf, &'static str> {
    // Avoid the user's currently selected project, its hooks and MCP config.
    env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|d| d.is_absolute() && d.is_dir())
        .ok_or("用户目录不可用")
}

fn codex() -> Reading {
    let (_keepalive, rx) = mpsc::channel();
    let cli = Transport::open(&work_dir()?, rx)?;
    cli.send(json!({"id":1, "method":"initialize", "params":{
        "clientInfo":{"name":"agenthub","title":"AgentHub","version":env!("CARGO_PKG_VERSION")}
    }}))?;
    let until = Instant::now() + TIMEOUT;
    let mut ready = false;
    loop {
        let left = until
            .checked_duration_since(Instant::now())
            .ok_or(CODEX_FAILURE)?;
        let Event::Rpc(msg) = cli.recv(left).map_err(|_| CODEX_FAILURE)? else {
            return Err(CODEX_FAILURE);
        };
        if msg.get("method").is_some() {
            continue;
        }
        match (ready, msg["id"].as_u64()) {
            (false, Some(1)) if msg["result"].is_object() => {
                cli.send(json!({"method":"initialized"}))?;
                cli.send(json!({"id":2,"method":"account/rateLimits/read"}))?;
                ready = true;
            }
            (true, Some(2)) if msg["result"].is_object() => {
                let v = codex_response(&msg["result"], bridge::now());
                return if v == json!({}) {
                    Err(CODEX_FAILURE)
                } else {
                    Ok(v)
                };
            }
            _ => return Err(CODEX_FAILURE),
        }
    }
}

fn claude_response(reader: impl Read) -> Reading {
    for line in BufReader::new(reader.take(512 * 1024)).lines().take(96) {
        let line = line.map_err(|_| CLAUDE_FAILURE)?;
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let r = &v["response"];
        if v["type"] != "control_response" || r["request_id"] != "agenthub-usage" {
            continue;
        }
        if r["subtype"] != "success" {
            return Err(CLAUDE_FAILURE);
        }
        let value = claude_limits(&r["response"], bridge::now());
        return if value == json!({}) {
            Err(CLAUDE_FAILURE)
        } else {
            Ok(value)
        };
    }
    Err(CLAUDE_FAILURE)
}

fn claude_query() -> Reading {
    let exe = crate::claude_cli::executable().ok_or("未找到 Claude Code CLI")?;
    let mut command = Command::new(exe);
    command
        .args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--settings",
            r#"{"disableAllHooks":true}"#,
            "--strict-mcp-config",
            "--safe-mode",
            "--disable-slash-commands",
            "--no-session-persistence",
            "--tools",
            "",
        ])
        .current_dir(work_dir()?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut cli = command.spawn().map_err(|_| CLAUDE_FAILURE)?;
    let result = (|| {
        let mut input = cli.stdin.take().ok_or(CLAUDE_FAILURE)?;
        let out = cli.stdout.take().ok_or(CLAUDE_FAILURE)?;
        let (send, recv) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("claude-usage".into())
            .spawn(move || {
                let _ = send.send(claude_response(out));
            })
            .map_err(|_| CLAUDE_FAILURE)?;
        let query = json!({"type":"control_request","request_id":"agenthub-usage","request":{"subtype":"get_usage","skip_behaviors":true}});
        writeln!(input, "{query}").map_err(|_| CLAUDE_FAILURE)?;
        drop(input);
        recv.recv_timeout(TIMEOUT).map_err(|_| CLAUDE_FAILURE)?
    })();
    let _ = cli.kill();
    let _ = cli.wait();
    result
}

// Only the usage record for the configured account can stand in for a failed
// get_usage. Never open Claude's separate credentials store or persist config.
fn cached_claude(config: &Value, now: u64) -> Option<Value> {
    let id = config["oauthAccount"]["accountUuid"]
        .as_str()
        .filter(|v| !v.is_empty())?;
    let cache = &config["cachedUsageUtilization"];
    if cache["accountUuid"] != id {
        return None;
    }
    let fetched = cache["fetchedAtMs"].as_u64()? / 1000;
    let age = now.checked_sub(fetched)?;
    if age >= 7 * 86400 {
        return None;
    }
    let mut data = claude_limits(&json!({"rate_limits":cache["utilization"]}), fetched);
    for (field, stamp, reset) in WINDOWS {
        let end = data[reset].as_u64().unwrap_or(0);
        if (end == 0 && age >= 300) || (end != 0 && end <= now) {
            for key in [field, stamp, reset] {
                data.as_object_mut()?.remove(key);
            }
        }
    }
    if data == json!({}) {
        return None;
    }
    data["source"] = json!("本机缓存");
    Some(data)
}

fn claude_cache() -> Option<Value> {
    let dir = env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| work_dir().ok())?;
    if !dir.is_absolute() {
        return None;
    }
    let path = dir.join(".claude.json");
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 {
        return None;
    }
    let config: Value = serde_json::from_reader(BufReader::new(
        std::fs::File::open(path).ok()?.take(4 * 1024 * 1024),
    ))
    .ok()?;
    cached_claude(&config, bridge::now())
}

fn claude() -> Reading {
    let cached = claude_cache();
    if let Some(data) = cached.as_ref() {
        let last = WINDOWS
            .iter()
            .filter_map(|(_, stamp, _)| data[*stamp].as_u64())
            .max()
            .unwrap_or(0);
        if bridge::now().saturating_sub(last) < 60 {
            return Ok(data.clone());
        }
    }
    match claude_query() {
        Ok(data) => Ok(data),
        Err(reason) => {
            let mut v = cached.ok_or(reason)?;
            v["usageError"] = json!("实时读取失败，显示 Claude 本机缓存");
            Ok(v)
        }
    }
}

const AGY_FAILURE: &str = "未获取到 Antigravity CLI 的 Gemini 额度，请检查 agy 版本与登录";

fn gemini_buckets(v: &Value, at: u64) -> Reading {
    if v["status"] != "SUCCESS"
        || v["command"]["name"] != "usage"
        || v["num_turns"].as_u64().is_some_and(|n| n != 0)
    {
        return Err(AGY_FAILURE);
    }
    let mut data = json!({});
    let groups = v["command"]["data"]["groups"]
        .as_array()
        .ok_or(AGY_FAILURE)?;
    for group in groups {
        let Some(buckets) = group["buckets"].as_array() else {
            continue;
        };
        for bucket in buckets {
            let index = match (bucket["id"].as_str(), bucket["window"].as_str()) {
                (Some("gemini-5h"), None | Some("5h")) => 0,
                (Some("gemini-weekly"), None | Some("weekly")) => 1,
                _ => continue,
            };
            if data[WINDOWS[index].0].is_number() {
                return Err(AGY_FAILURE);
            }
            let fraction = bucket["remaining_fraction"]
                .as_f64()
                .filter(|v| (0.0..=1.0).contains(v));
            window(
                &mut data,
                index,
                at,
                fraction.map(|v| 100.0 * (1.0 - v)),
                &bucket["reset_time"],
            );
        }
    }
    if data == json!({}) {
        return Err(AGY_FAILURE);
    }
    data["usageError"] = json!("");
    data["source"] = json!("Gemini · agy");
    Ok(data)
}

fn agy_query(path: &std::path::Path) -> Reading {
    let expected = if cfg!(windows) { "agy.exe" } else { "agy" };
    if !path.is_absolute()
        || !path.is_file()
        || !path
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case(expected))
    {
        return Err(AGY_FAILURE);
    }
    let mut cli = Command::new(path);
    cli.current_dir(work_dir()?)
        .args(["-p", "/usage", "--output-format", "json"])
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cli.creation_flags(0x0800_0000);
    }
    let mut child = cli.spawn().map_err(|_| AGY_FAILURE)?;
    let result = (|| {
        let output = child.stdout.take().ok_or(AGY_FAILURE)?;
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("agy-usage".into())
            .spawn(move || {
                let mut bytes = Vec::new();
                let res = output.take(512 * 1024 + 1).read_to_end(&mut bytes);
                if res.is_ok() && bytes.len() <= 512 * 1024 {
                    let _ = tx.send(bytes);
                }
            })
            .map_err(|_| AGY_FAILURE)?;
        let until = Instant::now() + TIMEOUT;
        let data = rx.recv_timeout(TIMEOUT).map_err(|_| AGY_FAILURE)?;
        loop {
            match child.try_wait() {
                Ok(Some(s)) if s.success() => break,
                Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(20)),
                _ => return Err(AGY_FAILURE),
            }
        }
        gemini_buckets(
            &serde_json::from_slice(&data).map_err(|_| AGY_FAILURE)?,
            bridge::now(),
        )
    })();
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// Manual refresh only. The caller checks that this is the CLI, not the GUI launcher.
pub(crate) fn refresh_agy(path: &std::path::Path) {
    if bridge::can_receive() {
        let data = agy_query(path).unwrap_or_else(|e| json!({"usageError":e}));
        bridge::account("Antigravity", data);
    }
}

/// The bridge runs this off the UI thread, with one refresh in flight at a
/// time. Start only one short-lived CLI at once to bound peak working set.
pub(crate) fn refresh() {
    for (agent, query) in [("Codex", codex as fn() -> Reading), ("Claude Code", claude)] {
        if !bridge::can_receive() {
            return;
        }
        let data = match query() {
            Ok(mut value) => {
                if value.get("usageError").is_none() {
                    value["usageError"] = json!("");
                }
                value
            }
            Err(reason) => json!({"usageError":reason}),
        };
        bridge::account(agent, data);
    }
}

// The standard rollout / transcript formats use UTC. Unknown or local formats fall back
// to the file modification time instead of being interpreted as the local clock.
pub(crate) fn event_time(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 20
        || !s.is_ascii()
        || !(s.ends_with('Z') || s.ends_with("+00:00"))
        || (b[4], b[7], b[10], b[13], b[16]) != (b'-', b'-', b'T', b':', b':')
    {
        return None;
    }
    let number = |i: usize, j: usize| s[i..j].parse::<u64>().ok();
    let (y, m, d) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hr, min, sec) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1970..=9999).contains(&y) || !(1..=12).contains(&m) || hr > 23 || min > 59 || sec > 60 {
        return None;
    }
    let leaps = |y: u64| y / 4 - y / 100 + y / 400;
    let months = [
        31,
        28 + leaps(y) - leaps(y - 1),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if d == 0 || d > months[(m - 1) as usize] {
        return None;
    }
    let days = (y - 1970) * 365 + leaps(y - 1) - leaps(1969)
        + months[..(m - 1) as usize].iter().sum::<u64>()
        + d
        - 1;
    Some(days * 86400 + hr * 3600 + min * 60 + sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_uses_correct_pool_and_window_not_position() {
        let data = json!({
            "rateLimits":{"primary":{"usedPercent":98,"windowDurationMins":300}},
            "rateLimitsByLimitId":{"codex":{
                "primary":{"usedPercent":34.5,"windowDurationMins":10080,"resetsAt":9000},
                "secondary":{"usedPercent":11,"windowDurationMins":300,"resetsAt":5000}
            }}
        });
        let got = codex_response(&data, 1000);
        assert_eq!(
            got,
            json!({"quota":89,"weekly":65,"quotaAt":1000,"weeklyAt":1000,"resetAt":5000,"weeklyResetAt":9000})
        );
        assert_eq!(
            codex_limits(
                &json!({"limitId":"image","primary":{"usedPercent":0,"windowDurationMins":300}}),
                1000
            ),
            json!({})
        );
        assert_eq!(
            codex_limits(
                &json!({"primary":{"usedPercent":0,"windowDurationMins":300,"resetsAt":999}}),
                1000
            ),
            json!({})
        );
        assert_eq!(codex_limits(&Value::Null, 1000), json!({}));
    }

    #[test]
    fn claude_controls_are_matched_and_window_units_are_explicit() {
        let response = json!({"type":"control_response","response":{"subtype":"success","request_id":"agenthub-usage","response":{"rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":37},"seven_day":{"utilization":100}}}}});
        let got = claude_response(response.to_string().as_bytes()).unwrap();
        assert_eq!(got["quota"], 63);
        assert_eq!(got["weekly"], 0);
        let fraction = json!({"type":"rate_limit_event","rate_limit_info":{"rateLimitType":"five_hour","utilization":0.37,"resetsAt":1234}});
        let got = claude_limits(&fraction, 1100);
        assert_eq!(got, json!({"quota":63,"quotaAt":1100,"resetAt":1234}));
        assert!(claude_response(
            response
                .to_string()
                .replace("agenthub-usage", "different")
                .as_bytes()
        )
        .is_err());
        assert!(claude_response(b"{}".as_slice()).is_err());
        assert!(claude_response(b"non-json".as_slice()).is_err());
    }

    #[test]
    fn claude_cache_requires_the_current_account_and_unexpired_windows() {
        let now = 1709164800;
        let mut config = json!({"oauthAccount":{"accountUuid":"a"},"cachedUsageUtilization":{"accountUuid":"a","fetchedAtMs":now*1000_u64,"utilization":{"five_hour":{"utilization":99,"resets_at":"2024-02-29T01:00:00.000+00:00"},"seven_day":{"utilization":0,"resets_at":"2024-03-04T00:00:00Z"}}}});
        let data = cached_claude(&config, now + 1300).unwrap();
        assert_eq!(data["quota"], 1);
        assert_eq!(data["weekly"], 100);
        assert_eq!(data["resetAt"], now + 3600);
        assert!(cached_claude(&config, now - 1).is_none());
        assert!(cached_claude(&config, now + 8 * 86400).is_none());
        let later = cached_claude(&config, now + 3600).unwrap();
        assert_eq!(later["weekly"], 100);
        assert!(later.get("quota").is_none());
        config["oauthAccount"]["accountUuid"] = json!("b");
        assert!(cached_claude(&config, now).is_none());
    }

    #[test]
    fn agy_uses_gemini_only_and_rejects_model_output() {
        let mut response = json!({"status":"SUCCESS","num_turns":0,"command":{"name":"usage","data":{"groups":[
            {"buckets":[{"id":"other-5h","window":"5h","remaining_fraction":1}]},
            {"buckets":[{"id":"gemini-5h","window":"5h","remaining_fraction":0.63},{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.91}]}
        ]}}});
        let got = gemini_buckets(&response, 100).unwrap();
        assert_eq!(got["quota"], 63);
        assert_eq!(got["weekly"], 91);
        response["num_turns"] = json!(1);
        assert!(gemini_buckets(&response, 100).is_err());
        response["num_turns"] = json!(0);
        response["command"]["name"] = json!("chat");
        assert!(gemini_buckets(&response, 100).is_err());
    }
}
