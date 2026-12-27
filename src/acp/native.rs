//! Local transcripts are evidence of identity, not a transport. Only a
//! user submission can spawn a provider, and it must restore this exact ID.
use super::*;
use crate::extra::clients;
use std::collections::HashSet;

const CHANGED: &str = "原会话已变化或工作目录不一致，消息未发送。";
const MISSING: &str = "本机客户端没有确认这条原会话，消息未发送。";
const UNAVAILABLE: &str = "未找到对应的本机运行程序，消息未发送。";

struct Profile {
    command: &'static str,
    args: &'static [&'static str],
    env: &'static str,
    packages: &'static [&'static str],
}
fn profile(agent: &str) -> Option<Profile> {
    let (command, args, env, packages): (
        &'static str,
        &'static [&'static str],
        &'static str,
        &'static [&'static str],
    ) = match agent {
        "Gemini CLI" => ("gemini", &["--acp"], "GEMINI", &["@google/gemini-cli"]),
        "Qwen Code" => ("qwen", &["--acp"], "QWEN", &["@qwen-code/qwen-code"]),
        "Cursor" => ("cursor-agent", &["acp"], "CURSOR", &[]),
        "Kimi Code" => ("kimi", &["acp"], "KIMI", &[]),
        "Copilot CLI" => (
            "copilot",
            &["--acp", "--stdio"],
            "COPILOT",
            &["@github/copilot"],
        ),
        "Mistral Vibe" => ("vibe-acp", &[], "VIBE", &[]),
        "CodeBuddy" => (
            "codebuddy",
            &["--acp"],
            "CODEBUDDY",
            &["@tencent-ai/codebuddy-code"],
        ),
        "MiMo Code" => ("mimo", &["acp"], "MIMO", &["@mimo-ai/cli"]),
        "Cline" => ("cline", &["--acp"], "CLINE", &["cline", "@cline/cli"]),
        "Kilo Code" => ("kilo", &["acp"], "KILO", &[]),
        "MiniMax Code" => ("mcode", &["acp"], "MCODE", &["@minimax-ai/code"]),
        "Auggie" => ("auggie", &["--acp"], "AUGGIE", &["@augmentcode/auggie"]),
        "Goose" => ("goose", &["acp"], "GOOSE", &[]),
        "Hermes" => ("hermes", &["acp"], "HERMES", &[]),
        "Qoder" => ("qoder", &["--acp"], "QODER", &["@qoder-ai/qodercli"]),
        "Qoder CN" => (
            "qodercn",
            &["--acp"],
            "QODERCN",
            &["@qodercn-ai/qoderclicn"],
        ),
        "Droid" => ("droid", &["exec", "--output-format", "acp"], "DROID", &[]),
        "Oh My Pi" => ("omp", &["acp"], "OMP", &["@oh-my-pi/pi-coding-agent"]),
        "Gajae Code" => ("gjc", &["acp"], "GJC", &["@gajae-code/coding-agent"]),
        "DeepSeek Harness" => ("dsh", &["--profile", "acp"], "DSH", &["@deepseek-ai/dsh"]),
        "CodeWhale" => ("codewhale", &["serve", "--acp"], "CODEWHALE", &[]),
        "Grok Build" => ("grok", &["agent", "stdio"], "GROK", &[]),
        "TRAE CLI" => ("traecli", &["acp", "serve"], "TRAECLI", &[]),
        "Kiro CLI" => (
            "kiro-cli",
            &["acp", "--agent-engine=v3", "--workspace-trust=untrusted"],
            "KIRO",
            &[],
        ),
        "Devin CLI" => ("devin", &["acp"], "DEVIN", &[]),
        "Step Code" => (
            "step",
            &[],
            "STEP",
            &["@step-harness/coding-agent", "@step-harness/cli"],
        ),
        "Pi" => (
            "pi",
            &[],
            "PI",
            &[
                "@earendil-works/pi-coding-agent",
                "@mariozechner/pi-coding-agent",
            ],
        ),
        _ => return None,
    };
    Some(Profile {
        command,
        args,
        env,
        packages,
    })
}

pub(crate) fn supports(agent: &str) -> bool {
    profile(agent).is_some()
}
pub(super) fn arguments(agent: &str) -> Option<&'static [&'static str]> {
    if matches!(agent, "Pi" | "Step Code") {
        return None;
    }
    Some(profile(agent)?.args)
}
pub(crate) fn uses_listed_dir(agent: &str) -> bool {
    agent == "Cursor"
}
pub(crate) fn valid_sid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

fn executable_file(p: &Path) -> bool {
    if js(p) {
        p.is_absolute() && p.is_file() && find("node").is_some()
    } else {
        valid(p)
    }
}

// On Windows global npm launchers are commonly .cmd. Resolve an allowlisted
// package's declared JS entry point instead of evaluating a shell wrapper.
fn npm(dir: &Path, package: &str, command: &str) -> Option<PathBuf> {
    let root = dir.join("node_modules").join(package);
    let manifest = root.join("package.json");
    if fs::metadata(&manifest).ok()?.len() > 256 * 1024 {
        return None;
    }
    let value: Value = serde_json::from_slice(&fs::read(manifest).ok()?).ok()?;
    if value["name"] != package {
        return None;
    }
    let bin = &value["bin"];
    let rel = Path::new(bin.as_str().or_else(|| bin[command].as_str())?);
    if rel.components().any(|c| {
        !matches!(
            c,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )
    }) {
        return None;
    }
    let p = root.join(rel);
    (js(&p) && executable_file(&p)).then_some(p)
}

pub(crate) fn program(agent: &str) -> Option<PathBuf> {
    let p = profile(agent)?;
    if let Some(raw) = env::var_os(format!("AGENTHUB_{}", p.env)) {
        let file = PathBuf::from(raw);
        return executable_file(&file).then_some(file);
    }
    let mut paths = dirs();
    if let Some(home) = home() {
        for part in [
            ".bun/bin",
            ".cargo/bin",
            ".kiro/bin",
            ".factory/bin",
            ".cursor/bin",
            ".mimo/bin",
        ] {
            paths.push(home.join(part));
        }
    }
    let name = format!("{}{}", p.command, env::consts::EXE_SUFFIX);
    for d in paths.into_iter().filter(|p| p.is_absolute()) {
        let candidate = d.join(&name);
        if valid(&candidate) {
            return Some(candidate);
        }
        if cfg!(windows) {
            for pkg in p.packages {
                if let Some(file) = npm(&d, pkg, p.command) {
                    return Some(file);
                }
            }
        }
    }
    None
}
fn home() -> Option<PathBuf> {
    env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn hook(agent: &str) -> Option<&'static str> {
    match agent {
        "TRAE CLI" => Some("hooks-traecli"),
        "Kiro CLI" => Some("hooks-kiro"),
        "Devin CLI" => Some("hooks-devin"),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) id: String,
    pub(crate) source: String,
    pub(super) agent: String,
    pub(super) sid: String,
    pub(super) cwd: String,
    revision: String,
}

impl Target {
    pub(crate) fn from_row(row: &Value) -> Option<Self> {
        let agent = row["agent"].as_str()?;
        if !supports(agent) || row["status"] != "done" {
            return None;
        }
        let sid = row["sessionId"].as_str()?;
        let source = row["sourceId"].as_str()?;
        let (prefix, key) = source.split_once(':')?;
        let cwd = row["cwd"].as_str().unwrap_or_default();
        let rev = row["nativeRevision"].as_str()?;
        if !valid_sid(sid)
            || rev.is_empty()
            || rev.len() > 128
            || !(Path::new(cwd).is_absolute() || (cwd.is_empty() && uses_listed_dir(agent)))
        {
            return None;
        }
        if let Some(expected) = hook(agent) {
            if prefix != expected || key != sid || row["liveHook"] != true {
                return None;
            }
        } else if matches!(agent, "MiMo Code" | "Kilo Code") {
            let expected = if agent == "Kilo Code" {
                "kilo"
            } else {
                "mimocode"
            };
            if prefix != expected || key != sid {
                return None;
            }
        } else {
            let expected = match agent {
                "Hermes" => "hermes",
                "Goose" => "goose",
                _ => "local",
            };
            if prefix != expected || key.len() != 16 || !key.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return None;
            }
        }
        Some(Self {
            id: row["id"].as_str()?.into(),
            source: source.into(),
            agent: agent.into(),
            sid: sid.into(),
            cwd: cwd.into(),
            revision: rev.into(),
        })
    }

    pub(super) fn current(&self) -> ResultA<Option<PathBuf>> {
        if !bridge::native_current(self) {
            return Err(CHANGED);
        }
        if !self.cwd.is_empty() {
            restore::local_dir(&self.cwd)?;
        }
        let ok = match self.agent.as_str() {
            "MiMo Code" | "Kilo Code" => crate::extra::opencode::native_unchanged(
                &self.agent,
                &self.sid,
                &self.cwd,
                &self.revision,
            ),
            "Goose" => clients::goose_unchanged(&self.source, &self.sid, &self.cwd, &self.revision),
            "Hermes" => {
                clients::hermes_unchanged(&self.source, &self.sid, &self.cwd, &self.revision)
            }
            a if hook(a).is_some() => true,
            _ => {
                return clients::current(
                    &self.agent,
                    &self.source,
                    &self.sid,
                    &self.cwd,
                    &self.revision,
                )
                .map(Some)
                .ok_or(CHANGED)
            }
        };
        ok.then_some(None).ok_or(CHANGED)
    }
}

pub(super) fn restricted(item: &Value) -> bool {
    [
        "additionalDirectories",
        "additionalDirs",
        "extraDirectories",
        "additionalWorkingDirectories",
    ]
    .iter()
    .any(|k| {
        item.get(k)
            .is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()))
    }) || [
        "parentSessionId",
        "parentSessionID",
        "parentId",
        "parentID",
        "archivedAt",
    ]
    .iter()
    .any(|k| item.get(k).is_some_and(|v| !v.is_null()))
        || [
            "archived",
            "isRunning",
            "isBusy",
            "busy",
            "locked",
            "isLocked",
            "isSubagent",
        ]
        .iter()
        .any(|k| item[*k] == true)
        || matches!(
            item["status"].as_str(),
            Some("active" | "busy" | "running" | "pending" | "waiting" | "locked" | "archived")
        )
}

fn method(t: &Target, caps: &Value) -> ResultA<(&'static str, bool)> {
    if caps["sessionCapabilities"]["list"].is_object() {
        return Ok((restore::restore_method(caps)?, true));
    }
    // Some stdio implementations (notably Gemini) expose only loadSession.
    // Accept that contract only with a complete local transcript and cwd.
    // A hook or an inferred project directory can never substitute for a list.
    if hook(&t.agent).is_none()
        && !matches!(
            t.agent.as_str(),
            "Goose" | "Cursor" | "MiMo Code" | "Hermes" | "Kilo Code" | "MiniMax Code"
        )
        && !t.cwd.is_empty()
        && caps["loadSession"] == true
    {
        return Ok(("session/load", false));
    }
    Err(MISSING)
}

fn locate(
    t: &Target,
    w: &Wire,
    deadline: Instant,
    id: &mut u64,
    file: Option<&Path>,
) -> ResultA<String> {
    let mut params = json!({});
    if !t.cwd.is_empty() {
        params["cwd"] = json!(t.cwd)
    }
    let mut cursors = HashSet::new();
    for _ in 0..12 {
        *id += 1;
        let page = restore::setup(w, *id, "session/list", params.clone(), deadline)?;
        if let Some(dir) = restore::directory(&page, &t.sid)? {
            let item = page["sessions"]
                .as_array()
                .and_then(|a| a.iter().find(|v| v["sessionId"] == t.sid))
                .ok_or(MISSING)?;
            if restricted(item) || restricted(&item["_meta"]) {
                return Err(CHANGED);
            }
            if t.cwd.is_empty() {
                if !clients::listed_matches(&t.agent, file.ok_or(CHANGED)?, &dir) {
                    return Err(CHANGED);
                }
            } else if Path::new(&dir) != Path::new(&t.cwd) {
                return Err(CHANGED);
            }
            return Ok(dir);
        }
        let Some(cursor) = page["nextCursor"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 4096)
        else {
            break;
        };
        if !cursors.insert(cursor.to_string()) {
            return Err(MISSING);
        }
        params["cursor"] = json!(cursor);
    }
    Err(MISSING)
}

fn run(t: &Target, path: &Path, c: &Connection, message: String) -> ResultA<()> {
    if matches!(t.agent.as_str(), "Pi" | "Step Code") {
        return pi_rpc::run(t, path, c, message);
    }
    let mut first = true;
    let mut directory = None;
    converse(c, message, |body| {
        let latest;
        let selected = if first {
            first = false;
            t
        } else {
            let row = bridge::acp_observed(&t.source).ok_or(CHANGED)?;
            latest = Target::from_row(&row).ok_or(CHANGED)?;
            if latest.id != t.id || latest.agent != t.agent || latest.sid != t.sid
                || latest.source != t.source || latest.cwd != t.cwd {
                return Err(CHANGED);
            }
            &latest
        };
        let (w, id, dir) = open_session(selected, path, directory.as_deref())?;
        if selected.cwd.is_empty() {
            bridge::update(&c.id, json!({"cwd":dir}));
        }
        directory = Some(dir);
        prompt(&selected.agent, c, &w, &selected.sid, id + 1, body, &selected.source)
    })
}

fn open_session(t: &Target, path: &Path, expected: Option<&str>) -> ResultA<(Wire, u64, String)> {
    let file = t.current()?;
    let start = if t.cwd.is_empty() {
        home().ok_or(MISSING)?
    } else {
        PathBuf::from(&t.cwd)
    };
    let w = Wire::spawn(&t.agent, path, &start)?;
    let deadline = Instant::now() + Duration::from_secs(45);
    let caps = restore::initialize(&w, deadline)?;
    let (method, list) = method(t, &caps)?;
    let mut id = 1;
    let dir = if list {
        locate(t, &w, deadline, &mut id, file.as_deref())?
    } else {
        t.cwd.clone()
    };
    if expected.is_some_and(|old| old != dir) || t.current()? != file {
        return Err(CHANGED);
    }
    id += 1;
    let result = restore::setup(
        &w,
        id,
        method,
        json!({"sessionId":t.sid,"cwd":dir,"mcpServers":[]}),
        Instant::now() + Duration::from_secs(45),
    )?;
    restore::validate(&result, &t.sid, &dir)?;
    if t.current()? != file {
        return Err(CHANGED);
    }
    Ok((w, id, dir))
}

pub(crate) fn resume(target: Target, message: String) -> Result<(), String> {
    let path = program(&target.agent).ok_or(UNAVAILABLE)?;
    let lease = restore::Lease::claim(&format!("{}:{}", target.agent, target.sid))?;
    let project = Path::new(&target.cwd)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&target.agent);
    let (c, _) = bridge::connect(
        &target.agent,
        &target.cwd,
        project,
        json!({"sourceId":target.source,"sessionId":target.sid,"status":"running","summary":"正在核对原会话…"}),
    );
    let id = c.id.clone();
    thread::Builder::new()
        .name("agenthub-original".into())
        .spawn(move || {
            let result = run(&target, &path, &c, message);
            drop(lease);
            match result {
                Ok(()) => bridge::closed(&c.id),
                Err(e) => bridge::report(&c.id, e),
            }
        })
        .map_err(|_| {
            bridge::closed(&id);
            "无法启动会话工作线程".to_string()
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row() -> Value {
        json!({"id":"card","agent":"Qwen Code","sessionId":"abc-123","sourceId":"local:1234567890abcdef","nativeRevision":"123","cwd":env::temp_dir(),"status":"done"})
    }
    #[test]
    fn requires_full_identity_and_source() {
        assert!(Target::from_row(&row()).is_some());
        for (k, v) in [
            ("agent", "Codex"),
            ("agent", "TRAE CLI"),
            ("sessionId", "../foo"),
            ("sourceId", "qwen:abc-123"),
            ("nativeRevision", ""),
            ("cwd", "relative"),
            ("status", "running"),
        ] {
            let mut r = row();
            r[k] = json!(v);
            assert!(Target::from_row(&r).is_none(), "{k}");
        }
        for r in [
            json!({"parentSessionId":"x"}),
            json!({"additionalDirectories":["/other"]}),
            json!({"status":"running"}),
            json!({"isLocked":true}),
        ] {
            assert!(restricted(&r))
        }
    }
    #[test]
    fn hooks_only_resume_after_native_listing() {
        let mut r = row();
        r["agent"] = json!("Kiro CLI");
        r["sourceId"] = json!("hooks-kiro:abc-123");
        r["liveHook"] = json!(true);
        let t = Target::from_row(&r).unwrap();
        assert!(method(&t, &json!({"loadSession":true})).is_err());
        assert_eq!(
            method(&t, &json!({"sessionCapabilities":{"list":{},"resume":{}}})),
            Ok(("session/resume", true))
        );
        r["sourceId"] = json!("hooks-kiro:other");
        assert!(Target::from_row(&r).is_none());
        assert!(arguments("Kiro CLI")
            .unwrap()
            .contains(&"--workspace-trust=untrusted"));
        assert!(arguments("Pi").is_none());
        assert!(program("unknown").is_none());
    }
}
