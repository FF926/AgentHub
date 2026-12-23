//! Local, read-only client adapters. This module owns the filesystem boundary.
//! Format readers only receive bounded text, never a path supplied by a client.
use super::{
    caption, child, directory, env_path, plain, snippet, stamp, timestamp, Session, Stamp, WEEK,
};
use crate::history::{message, Page, MAX_MESSAGES};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

mod addresses;
mod addresses_alt;
mod auggie;
mod cline;
mod codewhale;
mod google;
mod goose;
mod hermes;
mod ide;
mod minimax;
mod pi;
const LIMIT: u64 = 4 * 1024 * 1024;
const RECENT: usize = 32;
const PER_CLIENT: usize = 6;

#[derive(Default)]
struct Chat {
    native_id: Option<String>,
    title: String,
    cwd: String,
    status: &'static str,
    tokens: u64,
    messages: Vec<Value>,
    first: String,
    user_count: u64,
    clipped: bool,
}
impl Chat {
    fn push(&mut self, role: &str, text: &str, at: u64) {
        let text = text.trim();
        if text.starts_with("<system-reminder>")
            || text.starts_with("<thinking>")
            || text.starts_with("<think>")
            || text.starts_with("<system_instruction>")
        {
            return;
        }
        let Some(m) = message(role, text, at) else {
            return;
        };
        if role == "user" {
            if self.first.is_empty() {
                self.first = caption(text);
            }
            self.user_count += 1;
        }
        if self.messages.len() >= MAX_MESSAGES + 32 {
            self.messages.drain(..32);
            self.clipped = true;
        }
        self.messages.push(m);
    }
    fn page(mut self, limit: usize) -> Page {
        let more = self.messages.len() > limit;
        if more {
            self.messages.drain(..self.messages.len() - limit);
        }
        Page {
            messages: self.messages,
            more,
            hint: if !more && self.clipped {
                "仅显示最近可读取的消息。".into()
            } else {
                String::new()
            },
        }
    }
    fn row(&self, agent: &str, key: &str, updated: u64, now: u64) -> Option<Value> {
        let last = self.messages.last()?;
        let user = self.messages.iter().rev().find(|m| m["role"] == "user");
        if self.first.is_empty() && !self.clipped {
            return None;
        }
        let at = last["at"]
            .as_u64()
            .filter(|t| *t > 0 && *t <= now + 60)
            .unwrap_or(updated);
        if now.saturating_sub(at) > WEEK {
            return None;
        }
        let state = match self.status {
            "running" if now.saturating_sub(updated) < 3600 => "running",
            "done" if last["role"] == "assistant" => "done",
            "error" => "error",
            _ => "idle",
        };
        let reply = if last["role"] == "assistant" {
            snippet(last["text"].as_str()?, 480)
        } else {
            String::new()
        };
        let title = caption(&self.title);
        let mut session = Session {
            title: if title.is_empty() {
                self.first.clone()
            } else {
                title
            },
            cwd: self.cwd.clone(),
            time: updated,
            tokens: self.tokens.min(i64::MAX as u64),
            status: state,
            ..Session::default()
        };
        if let Some(u) = user {
            session.last_user = snippet(u["text"].as_str()?, 240);
        }
        let (_, mut row) = session.row(agent, key.split_once(':')?.1, now)?;
        row["sourceId"] = json!(key);
        row["lastAssistant"] = json!(reply);
        row["detail"] = json!("");
        row["status"] = json!(state);
        if let Some(sid) = self.native_id.as_ref().filter(|_| state == "done") {
            row["sessionId"] = json!(sid);
            // A cached card never authorizes the send. Rebuild this identity on
            // disk before restoration and again before the first prompt.
            let revision = fingerprint(&(
                agent,
                key,
                sid,
                &self.cwd,
                self.user_count,
                serde_json::to_vec(&self.messages).ok()?,
            ));
            row["nativeRevision"] = json!(format!("{revision:016x}"));
        }
        if state == "idle" {
            row["summary"] = if reply.is_empty() {
                json!("近期对话")
            } else {
                json!(snippet(&reply, 240))
            };
        }
        // A quick round can start and finish between scans. Only a different
        // user turn may produce another completion, not a late token write.
        if let Some(m) = user {
            row["turnId"] = json!(format!(
                "local-{:x}",
                fingerprint(&(
                    m["at"].as_u64(),
                    &session.last_user,
                    if self.clipped { 0 } else { self.user_count }
                ))
            ));
        }
        Some(row)
    }
}
fn fingerprint(value: &impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish() & i64::MAX as u64
}
fn unix(v: &Value) -> u64 {
    let s = v.as_str().unwrap_or("");
    if let Some(t) = crate::usage::event_time(s) {
        return t;
    }
    let n = v.as_f64().or_else(|| s.parse().ok()).unwrap_or(0.);
    if !n.is_finite() || n <= 0. {
        return 0;
    }
    super::sec(n as u64)
}

#[derive(Clone)]
struct Log {
    agent: &'static str,
    path: PathBuf,
    stamp: Stamp,
    key: String,
}
impl Log {
    fn new(agent: &'static str, path: PathBuf, stamp: Stamp) -> Self {
        let key = format!("local:{:016x}", fingerprint(&(agent, &path)));
        Self {
            agent,
            path,
            stamp,
            key,
        }
    }
    // The client may finalize metadata after flushing the last message.
    fn version(&self) -> u64 {
        let p = &self.path;
        let sidecar = match self.agent {
            "Cline"
                if p.file_name()
                    .is_some_and(|n| n.to_string_lossy().ends_with(".messages.json")) =>
            {
                stamp(&p.with_extension("").with_extension("json"))
            }
            "MiniMax Code" => {
                let index = p.ancestors().nth(6).and_then(|v2| child(v2, &["sqlite"]));
                return fingerprint(&(
                    self.stamp,
                    stamp(&p.with_file_name("manifest.json")),
                    index
                        .as_ref()
                        .and_then(|d| stamp(&d.join("runtime-state.sqlite"))),
                    index.and_then(|d| stamp(&d.join("runtime-state.sqlite-wal"))),
                ));
            }
            "Oh My Pi" => p
                .ancestors()
                .nth(3)
                .and_then(|dir| stamp(&dir.join("acp-session-handles.json"))),
            "Grok Build" => stamp(&p.with_file_name("summary.json")),
            "Mistral Vibe" => stamp(&p.with_file_name("meta.json")),
            "CodeBuddy" => stamp(&p.with_extension("meta.json")),
            "Gemini CLI" => p
                .ancestors()
                .nth(2)
                .and_then(|dir| stamp(&dir.join(".project_root"))),
            "Kimi Code" if p.file_name().is_some_and(|n| n == "wire.jsonl") => p
                .ancestors()
                .find(|dir| dir.file_name().is_some_and(|n| n == "sessions"))
                .and_then(Path::parent)
                .and_then(|dir| stamp(&dir.join("session_index.jsonl"))),
            _ => None,
        };
        fingerprint(&(self.stamp, sidecar))
    }

    fn read(&self) -> Option<Chat> {
        if stamp(&self.path)? != self.stamp {
            return None;
        }
        let mut f = File::open(&self.path).ok()?;
        let clipped = self.stamp.0 > LIMIT;
        let mut bytes = Vec::new();
        if clipped {
            if self.path.extension()?.to_str()? != "jsonl" {
                return None;
            }
            let mut head = Vec::new();
            f.by_ref().take(65536).read_to_end(&mut head).ok()?;
            let offset = self.stamp.0 - LIMIT;
            if let Some(i) = head.iter().position(|b| *b == b'\n') {
                if i as u64 <= offset {
                    bytes.extend_from_slice(&head[..=i]);
                }
            }
            f.seek(SeekFrom::Start(offset)).ok()?;
            let mut tail = Vec::new();
            f.take(LIMIT).read_to_end(&mut tail).ok()?;
            let start = tail.iter().position(|b| *b == b'\n')? + 1;
            bytes.extend_from_slice(&tail[start..]);
        } else {
            f.take(LIMIT).read_to_end(&mut bytes).ok()?;
        }
        if self.agent == "DeepSeek Harness" && self.path.extension()?.to_str()? == "zstd" {
            bytes = ide::decode_harness(&bytes, LIMIT)?;
        }
        let raw = std::str::from_utf8(&bytes)
            .ok()?
            .trim_start_matches('\u{feff}');
        if self.agent == "Gajae Code" {
            // Verify the filename-derived identity before exposing a transcript.
            let head: Value = serde_json::from_str(raw.lines().next()?).ok()?;
            if head["type"] != "session" || head["id"] != gajae_id(&self.path)? {
                return None;
            }
        }
        let mut c = match self.agent {
            "Gemini CLI" | "Qwen Code" | "Copilot CLI" | "CodeBuddy" | "WorkBuddy"
            | "WorkBuddy AI" | "Cursor" => google::parse(self.agent, raw, clipped)?,
            "Cline" if self.path.file_name()?.to_str()?.ends_with(".messages.json") => {
                cline::parse(&self.path, raw, clipped)?
            }
            "Amp" | "Mistral Vibe" | "Cline" | "Roo Code" | "DeepSeek Harness" => {
                ide::parse(self.agent, raw, clipped)?
            }
            "Auggie" => auggie::parse(&self.path, raw, clipped)?,
            "MiniMax Code" => minimax::parse(&self.path, raw, clipped)?,
            "CodeWhale" => codewhale::parse(raw, clipped)?,
            _ => pi::parse(self.agent, raw, clipped)?,
        };
        c.clipped |= clipped;
        if !clipped && c.status == "done" && crate::acp::native::supports(self.agent) {
            if let Some((sid, cwd)) = addresses::address(self.agent, &self.path, raw)
                .or_else(|| addresses_alt::address(self.agent, &self.path, raw))
            {
                let dir_ok = if cwd.is_empty() {
                    c.cwd.is_empty() && crate::acp::native::uses_listed_dir(self.agent)
                } else {
                    (c.cwd.is_empty() || Path::new(&c.cwd) == Path::new(&cwd))
                        && cwd.len() < 2048
                        && Path::new(&cwd).is_absolute()
                        && !cwd.chars().any(char::is_control)
                };
                if dir_ok && crate::acp::native::valid_sid(&sid) {
                    c.native_id = Some(sid);
                    c.cwd = cwd;
                }
            }
        }
        Some(c)
    }
}

// Gajae's copy-retain migration leaves the legacy transcript on disk.
// Prefer the managed v2 copy even if the legacy mtime is newer. Keep a
// stable card ID across migration and deduplicate before applying limits.
fn gajae_id(path: &Path) -> Option<&str> {
    let (timestamp, id) = path.file_stem()?.to_str()?.split_once('_')?;
    (!timestamp.is_empty() && !id.is_empty()).then_some(id)
}

fn index_gajae(sessions: &mut HashMap<String, Log>, mut log: Log) {
    let Some(id) = gajae_id(&log.path) else {
        return;
    };
    let rank = |l: &Log| {
        let v2 = l
            .path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|s| s.to_string_lossy().starts_with("v2-"));
        (v2, l.stamp.1)
    };
    log.key = format!("local:{:016x}", fingerprint(&(log.agent, id)));
    if sessions
        .get(&log.key)
        .is_none_or(|old| rank(old) < rank(&log))
    {
        sessions.insert(log.key.clone(), log);
    }
}

// Each * expands just one path component. Never descend into arbitrary
// workspaces, subagent directories or symlink/reparse point targets.
fn visit(
    root: &Path,
    parts: &[&str],
    budget: &mut usize,
    callback: &mut impl FnMut(PathBuf, Stamp),
) {
    let Some((&part, rest)) = parts.split_first() else {
        return;
    };
    if *budget == 0 {
        return;
    }
    if !part.contains('*') {
        if rest.is_empty() {
            let p = root.join(part);
            if let Some(st) = stamp(&p) {
                callback(p, st)
            }
        } else if let Some(next) = child(root, &[part]) {
            visit(&next, rest, budget, callback)
        }
        return;
    }
    let Some((prefix, suffix)) = part.split_once('*') else {
        return;
    };
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let n = entry.file_name();
        let Some(n) = n.to_str() else { continue };
        if n.starts_with('.')
            || !n.starts_with(prefix)
            || !n.ends_with(suffix)
            || n.starts_with("agent-") && rest.is_empty()
        {
            continue;
        }
        let p = entry.path();
        if rest.is_empty() {
            if let Some(st) = stamp(&p) {
                callback(p, st)
            }
        } else if directory(&p) {
            visit(&p, rest, budget, callback)
        }
    }
}

fn home() -> Option<PathBuf> {
    env_path(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).filter(|p| directory(p))
}
fn latest_session(p: &Path) -> bool {
    let Some(dir) = p.parent() else { return false };
    let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let version = |n: &str| -> Option<u32> {
        let base = n
            .strip_suffix(".zstd")
            .unwrap_or(n)
            .strip_suffix(".jsonl")?;
        if base == "session" {
            Some(0)
        } else {
            base.strip_prefix("session.v")?.parse().ok()
        }
    };
    let Some(v) = version(name) else { return false };
    fs::read_dir(dir).is_ok_and(|entries| {
        !entries.take(128).flatten().any(|e| {
            let file = e.file_name();
            let n = file.to_str().unwrap_or("");
            version(n).is_some_and(|k| {
                k > v || (k == v && n.ends_with(".zstd") && !name.ends_with(".zstd"))
            })
        })
    })
}
fn discover(home: &Path, now: u64) -> Vec<Log> {
    let mut logs = Vec::new();
    let mut gajae = HashMap::new();
    let mut add = |agent: &'static str, root: &Path, pattern: &str| {
        if !directory(root) {
            return;
        }
        let parts: Vec<_> = pattern.split('/').collect();
        let mut budget = 3072;
        visit(root, &parts, &mut budget, &mut |p, stamp| {
            let at = timestamp(stamp.1);
            if stamp.0 == 0 || at > now + 60 || now.saturating_sub(at) > WEEK {
                return;
            }
            if agent == "Auggie" && p.file_name().is_some_and(|n| n == "session.json") {
                return;
            }
            if agent == "Cursor"
                && p.parent()
                    .and_then(Path::file_name)
                    .is_some_and(|n| n != "agent-transcripts")
                && p.parent().and_then(Path::file_name) != p.file_stem()
            {
                return;
            }
            if agent == "Kimi Code"
                && p.file_name().is_some_and(|n| n == "wire.jsonl")
                && p.parent()
                    .and_then(Path::file_name)
                    .is_none_or(|n| n != "main")
                && p.parent()
                    .and_then(|d| child(d, &["agents", "main"]))
                    .is_some_and(|d| plain(&d.join("wire.jsonl")).is_some())
            {
                return;
            }
            if agent == "CodeWhale" {
                let Some(name) = p.file_name().and_then(|v| v.to_str()) else {
                    return;
                };
                if matches!(name, "latest.json" | "offline_queue.json")
                    || name.ends_with(".offline_queue.json")
                {
                    return;
                }
                // A migration can leave an older copy under ~/.deepseek.
                if pattern.starts_with(".deepseek/")
                    && child(home, &[".codewhale", "sessions"])
                        .is_some_and(|dir| plain(&dir.join(name)).is_some())
                {
                    return;
                }
            }
            if agent == "DeepSeek Harness" && !latest_session(&p) {
                return;
            }
            let log = Log::new(agent, p, stamp);
            if agent == "Gajae Code" {
                index_gajae(&mut gajae, log);
            } else {
                logs.push(log);
            }
        });
    };
    for (agent, pattern) in [
        ("CodeWhale", ".codewhale/sessions/*.json"),
        ("CodeWhale", ".deepseek/sessions/*.json"),
        ("Amp", ".local/share/amp/threads/T-*.json"),
        ("Mistral Vibe", ".vibe/logs/session/*/messages.jsonl"),
        ("Cline", ".cline/data/tasks/*/api_conversation_history.json"),
        ("Cline", ".cline/data/sessions/*/*.messages.json"),
        ("Gemini CLI", ".gemini/tmp/*/chats/session-*.json"),
        ("Gemini CLI", ".gemini/tmp/*/chats/session-*.jsonl"),
        ("Qwen Code", ".qwen/projects/*/chats/*.jsonl"),
        ("Qwen Code", ".qwen/tmp/*/chats/*.jsonl"),
        ("Cursor", ".cursor/projects/*/agent-transcripts/*.jsonl"),
        ("Cursor", ".cursor/projects/*/agent-transcripts/*/*.jsonl"),
        ("Copilot CLI", ".copilot/session-state/*/events.jsonl"),
        ("CodeBuddy", ".codebuddy/projects/*/*.jsonl"),
        ("WorkBuddy", ".workbuddy/projects/*/*.jsonl"),
        ("WorkBuddy AI", ".workbuddy-ai/projects/*/*.jsonl"),
        ("Pi", ".pi/agent/sessions/*/*.jsonl"),
        ("Gajae Code", ".gjc/agent/sessions/v2-*/*.jsonl"),
        ("Gajae Code", ".gjc/agent/sessions/-*/*.jsonl"),
        ("Oh My Pi", ".omp/agent/sessions/*/*.jsonl"),
        ("OpenClaw", ".openclaw/agents/*/sessions/*.jsonl"),
        (
            "MiniMax Code",
            ".minimax/v2/sessions/*/*/*/*/messages.jsonl",
        ),
        ("Droid", ".factory/sessions/*.jsonl"),
        ("Droid", ".factory/sessions/*/*.jsonl"),
        ("Grok Build", ".grok/sessions/*/*/updates.jsonl"),
        ("Kimi Code", ".kimi/sessions/*/*/context.jsonl"),
        ("Qoder", ".qoder/projects/*/*.jsonl"),
        ("Qoder CN", ".qoder-cn/projects/*/*.jsonl"),
        ("Step Code", ".stepcode/agent/sessions/*/*.jsonl"),
        ("Raft", ".slock/agents/*/.pi-sessions/*.jsonl"),
        ("Raft", ".slock/agents/*/.builtin-sessions/*.jsonl"),
    ] {
        add(agent, home, pattern);
    }
    if let Some(root) = env_path("AUGMENT_HOME").or_else(|| child(home, &[".augment"])) {
        add("Auggie", &root, "sessions/*.json");
    }
    if let Some(root) = env_path("DSH_HOME").or_else(|| child(home, &[".dsh"])) {
        add("DeepSeek Harness", &root, "sessions/*/*/session*.jsonl");
        add(
            "DeepSeek Harness",
            &root,
            "sessions/*/*/session*.jsonl.zstd",
        );
    }
    if let Some(kimi) = env_path("KIMI_CODE_HOME").or_else(|| child(home, &[".kimi-code"])) {
        add("Kimi Code", &kimi, "sessions/*/*/agents/main/wire.jsonl");
        add("Kimi Code", &kimi, "sessions/*/*/wire.jsonl");
    }
    let config = if cfg!(windows) {
        env_path("APPDATA")
    } else if cfg!(target_os = "macos") {
        child(home, &["Library", "Application Support"])
    } else {
        env_path("XDG_CONFIG_HOME").or_else(|| child(home, &[".config"]))
    };
    if let Some(dir) = config {
        for editor in ["Code", "Code - Insiders", "VSCodium", "Cursor"] {
            for (agent, ext) in [
                ("Cline", "saoudrizwan.claude-dev"),
                ("Roo Code", "rooveterinaryinc.roo-cline"),
            ] {
                add(
                    agent,
                    &dir,
                    &format!(
                        "{editor}/User/globalStorage/{ext}/tasks/*/api_conversation_history.json"
                    ),
                );
            }
        }
        add("Cindy", &dir, "Cindy/pi-agent-home/sessions/*.jsonl");
        add("Cindy", &dir, "CindyGlobal/pi-agent-home/sessions/*.jsonl");
    }
    logs.extend(gajae.into_values());
    logs.sort_unstable_by(|a, b| b.stamp.1.cmp(&a.stamp.1).then_with(|| a.key.cmp(&b.key)));
    let mut counts = HashMap::new();
    logs.retain(|l| {
        let n = counts.entry(l.agent).or_insert(0usize);
        *n += 1;
        *n <= PER_CLIENT
    });
    logs.truncate(RECENT);
    logs
}

// Keep only compact card projections in the observer thread. Closing the
// selected page discards the transcript. Disabling observation drops this cache.
type Index = HashMap<String, (u64, Option<Value>)>;
thread_local! { static CARDS: RefCell<Index> = RefCell::new(HashMap::new()); }

pub(super) fn scan(now: u64) -> Vec<(String, Value)> {
    let Some(home) = home() else { return vec![] };
    let logs = discover(&home, now);
    let mut rows = Vec::new();
    CARDS.with_borrow_mut(|cache| {
        let mut visited = HashSet::new();
        for log in logs {
            if !visited.insert(log.key.clone()) {
                continue;
            }
            let version = log.version();
            if cache.get(&log.key).is_none_or(|(s, _)| *s != version) {
                let modified = timestamp(log.stamp.1);
                let card = log
                    .read()
                    .and_then(|chat| chat.row(log.agent, &log.key, modified, now));
                cache.insert(log.key.clone(), (version, card));
            }
            if let Some((_, Some(card))) = cache.get(&log.key) {
                let mut row = card.clone();
                row["transcriptRevision"] = json!(version);
                if row["status"] == "running" && now.saturating_sub(timestamp(log.stamp.1)) >= 3600
                {
                    row["status"] = json!("idle");
                    row["summary"] = json!("近期对话");
                }
                rows.push((log.key, row));
            }
        }
        cache.retain(|k, _| visited.contains(k));
    });
    // Session IDs can be repeated by copied logs and migrated profiles.
    // Require a single binding and an installed runtime. Never probe by
    // launching processes in the background.
    let mut counts = HashMap::new();
    let mut installed = HashMap::new();
    for (_, r) in &rows {
        if let (Some(agent), Some(sid)) = (r["agent"].as_str(), r["sessionId"].as_str()) {
            *counts
                .entry((agent.to_owned(), sid.to_owned()))
                .or_insert(0usize) += 1;
        }
    }
    for (_, r) in &mut rows {
        if let (Some(agent), Some(sid)) = (r["agent"].as_str(), r["sessionId"].as_str()) {
            if counts.get(&(agent.to_owned(), sid.to_owned())) != Some(&1)
                || !*installed
                    .entry(agent.to_owned())
                    .or_insert_with(|| crate::acp::native::program(agent).is_some())
            {
                r.as_object_mut().unwrap().remove("sessionId");
                r.as_object_mut().unwrap().remove("nativeRevision");
            }
        }
    }
    rows.extend(hermes::scan(&home, now));
    rows.extend(goose::scan(&home, now));
    rows
}

// Resolve an opaque source key exclusively from the same bounded discovery
// as the UI. No path supplied by a message or the frontend is opened.
pub(crate) fn current(
    agent: &str,
    key: &str,
    sid: &str,
    cwd: &str,
    revision: &str,
) -> Option<PathBuf> {
    let home = home()?;
    let now = timestamp(SystemTime::now());
    let mut target = None;
    for log in discover(&home, now)
        .into_iter()
        .filter(|l| l.agent == agent)
    {
        let Some(chat) = log.read() else { continue };
        if chat.native_id.as_deref() != Some(sid) {
            continue;
        }
        if log.key != key || target.is_some() || stamp(&log.path)? != log.stamp {
            return None;
        }
        let row = chat.row(agent, key, timestamp(log.stamp.1), now)?;
        if row["status"] != "done" || row["nativeRevision"] != revision || chat.cwd != cwd {
            return None;
        }
        target = Some(log.path);
    }
    target
}

pub(crate) fn listed_matches(agent: &str, path: &Path, cwd: &str) -> bool {
    addresses::listed_matches(agent, path, cwd) || addresses_alt::listed_matches(agent, path, cwd)
}

pub(crate) fn goose_unchanged(key: &str, sid: &str, cwd: &str, revision: &str) -> bool {
    goose::unchanged(key, sid, cwd, revision)
}

pub(crate) fn hermes_unchanged(key: &str, sid: &str, cwd: &str, revision: &str) -> bool {
    hermes::unchanged(key, sid, cwd, revision)
}

pub(super) fn history(key: &str, limit: usize) -> Option<Page> {
    let home = home()?;
    if key.starts_with("goose:") {
        return goose::history(&home, key, limit);
    }
    if key.starts_with("hermes:") {
        return hermes::history(&home, key, limit);
    }
    if !key.starts_with("local:") {
        return None;
    }
    let now = timestamp(SystemTime::now());
    let mut logs = discover(&home, now).into_iter().filter(|l| l.key == key);
    let log = logs.next()?;
    if logs.next().is_some() {
        return None;
    }
    Some(log.read()?.page(limit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gajae_retained_legacy_copy_keeps_one_stable_managed_card() {
        let mut index = HashMap::new();
        let make = |path: &str, seconds| {
            let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
            Log::new("Gajae Code", path.into(), (16, at))
        };
        let legacy = make("--work--/2026-01-02T00-00-00-000Z_x_y.jsonl", 10);
        let managed = make("v2-abc/2026-01-01T00-00-00-000Z_x_y.jsonl", 5);
        index_gajae(&mut index, legacy.clone());
        let id = index.keys().next().unwrap().clone();
        index_gajae(&mut index, managed.clone());
        index_gajae(&mut index, legacy);
        index_gajae(&mut index, make("v2-abc/malformed.jsonl", 20));
        assert_eq!(index.len(), 1);
        assert_eq!(index[&id].path, managed.path);
        index_gajae(
            &mut index,
            make("v2-abc/2026-01-01T00-00-00-000Z_z_y.jsonl", 1),
        );
        assert_eq!(index.len(), 2);
    }
}
