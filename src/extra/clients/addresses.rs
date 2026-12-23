//! Derive native session addresses from complete transcripts. The scanner has
//! checked the path and final reply. No IDs or paths come from message bodies.
use super::super::{child, directory, plain};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path};

type Address = (String, String);

fn sidecar(dir: &Path, name: &str, limit: u64) -> Option<String> {
    let file = child(dir, &[])?.join(name);
    let md = plain(&file)?;
    if !md.is_file() || md.len() > limit {
        return None;
    }
    let mut text = String::new();
    fs::File::open(&file)
        .ok()?
        .take(limit + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 == md.len() && plain(&file)?.len() == md.len()).then_some(text)
}

// The display parsers can skip malformed records. Do not let a skipped line
// conceal a changed ID, working directory or a new turn when enabling reply.
fn records(raw: &str, mut visit: impl FnMut(&Value) -> Option<()>) -> Option<()> {
    for line in raw.lines().filter(|s| !s.trim().is_empty()) {
        if line.len() > 1024 * 1024 {
            return None;
        }
        let row: Value = serde_json::from_str(line).ok()?;
        row.as_object()?;
        visit(&row)?;
    }
    Some(())
}

fn agree(cwd: &mut Option<String>, value: &Value) -> Option<()> {
    let path = value.as_str()?;
    if path.is_empty()
        || cwd
            .as_ref()
            .is_some_and(|old| Path::new(old) != Path::new(path))
    {
        return None;
    }
    cwd.get_or_insert_with(|| path.to_owned());
    Some(())
}

fn primary(row: &Value) -> bool {
    row["isSidechain"] != true
        && row["isSubagent"] != true
        && row["parentSessionId"].is_null()
        && row["parent_session_id"].is_null()
}

fn name(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()
}

// Gemini's native selector resolves a UUID by the first eight characters
// in the filename, then by its full sessionId. Never pass a list index or
// "latest", or let the selector silently prefer a newer duplicate.
fn gemini(path: &Path, raw: &str) -> Option<Address> {
    let chats = path.parent()?;
    if name(chats)? != "chats" || !directory(chats) {
        return None;
    }
    let header: Value = if path.extension()? == "json" {
        serde_json::from_str(raw).ok()?
    } else {
        serde_json::from_str(raw.lines().next()?).ok()?
    };
    let sid = header["sessionId"].as_str()?;
    let hash = header["projectHash"].as_str()?;
    if sid.len() != 36
        || !sid.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        || hash.len() != 64
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let check = |row: &Value| {
        (primary(row)
            && (row.get("kind").is_none() || row["kind"] == "main")
            && (row.get("sessionId").is_none() || row["sessionId"] == sid)
            && (row.get("projectHash").is_none() || row["projectHash"] == hash))
            .then_some(())
    };
    check(&header)?;
    if path.extension()? == "jsonl" {
        records(raw, |row| {
            check(row)?;
            if let Some(set) = row.get("$set") {
                check(set)?;
            }
            Some(())
        })?;
    }
    let cwd = sidecar(chats.parent()?, ".project_root", 8192)?
        .trim()
        .to_string();
    // Gemini lowercases the Windows registry marker, while the recorded
    // projectHash is calculated from the original, case-sensitive path.
    if cwd.is_empty() || (!cfg!(windows) && format!("{:x}", Sha256::digest(cwd.as_bytes())) != hash)
    {
        return None;
    }
    let tail = format!("-{}", &sid[..8]);
    let mut found = false;
    for (i, entry) in chats.read_dir().ok()?.enumerate() {
        if i >= 4096 {
            return None;
        }
        let candidate = entry.ok()?.path();
        let stem = candidate.file_stem()?.to_str()?;
        if stem.starts_with("session-")
            && stem.ends_with(&tail)
            && matches!(
                candidate.extension().and_then(|v| v.to_str()),
                Some("json" | "jsonl")
            )
        {
            if found || candidate != path {
                return None;
            }
            found = true;
        }
    }
    found.then(|| (sid.to_owned(), cwd))
}

// Each CodeBuddy and Qwen log has a native sessionId in addition to the
// filename. Cursor's two transcript layouts encode it in the filename only.
fn project_log(agent: &str, path: &Path, raw: &str) -> Option<Address> {
    let sid = path.file_stem()?.to_str()?;
    let mut cwd = None;
    let mut identified = agent == "Cursor";
    let mut done = false;
    let parent = path.parent()?;
    match agent {
        "Qwen Code"
            if name(parent)? == "chats" && name(parent.parent()?.parent()?)? == "projects" =>
        {
            ()
        }
        "CodeBuddy" if name(parent.parent()?)? == "projects" => (),
        "Cursor" => {
            cursor_project(path)?;
        }
        _ => return None,
    }
    records(raw, |row| {
        if !primary(row) || !row["agentId"].is_null() {
            return None;
        }
        if let Some(id) = row.get("sessionId") {
            if id != sid {
                return None;
            }
            identified = true;
        }
        if !row["cwd"].is_null() {
            agree(&mut cwd, &row["cwd"])?;
        }
        let kind = row["type"].as_str().unwrap_or_default();
        match agent {
            "Qwen Code" => {
                if row["subtype"] == "turn_result" && kind == "system" {
                    done = row["systemPayload"]["state"] == "completed";
                } else if matches!(kind, "user" | "assistant") || row["subtype"] == "turn_start" {
                    done = false;
                }
            }
            "CodeBuddy" if kind == "message" => done = row["role"] == "assistant",
            "CodeBuddy" if matches!(kind, "function_call" | "reasoning") => done = false,
            "Cursor" if kind == "turn_ended" => done = true,
            "Cursor" => match row["role"].as_str().unwrap_or(kind) {
                "user" | "turn_started" => done = false,
                "assistant" => done = row["message"]["stop_reason"] == "end_turn",
                _ => (),
            },
            _ => (),
        }
        Some(())
    })?;
    if !identified || !done {
        return None;
    }
    if agent == "CodeBuddy" && cwd.is_none() {
        let meta: Value =
            serde_json::from_str(&sidecar(parent, &format!("{sid}.meta.json"), 128 * 1024)?)
                .ok()?;
        if !primary(&meta) || (!meta["sessionId"].is_null() && meta["sessionId"] != sid) {
            return None;
        }
        agree(&mut cwd, &meta["cwd"])?;
    }
    if agent == "Cursor" && cwd.is_none() {
        return Some((sid.to_string(), String::new()));
    }
    Some((sid.to_string(), cwd?))
}

fn cursor_project(path: &Path) -> Option<&str> {
    let mut parent = path.parent()?;
    if parent.file_name()? == path.file_stem()? {
        parent = parent.parent()?;
    }
    (name(parent)? == "agent-transcripts").then_some(())?;
    name(parent.parent()?)
}

// The lossy Cursor slug is only a cross-check after an exact session/list
// ID match. It cannot be decoded into a working directory.
pub(super) fn listed_matches(agent: &str, path: &Path, cwd: &str) -> bool {
    if agent != "Cursor" || !Path::new(cwd).is_absolute() {
        return false;
    }
    let Some(slug) = cursor_project(path) else {
        return false;
    };
    let encoded = cwd
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    !encoded.is_empty()
        && (encoded == slug || (cfg!(windows) && encoded.eq_ignore_ascii_case(slug)))
}

fn copilot(path: &Path, raw: &str) -> Option<Address> {
    let sid = name(path.parent()?)?;
    let mut cwd = None;
    let mut ready = false;
    records(raw, |row| {
        let data = &row["data"];
        if !row["agentId"].is_null()
            || !data["parentToolCallId"].is_null()
            || row["ephemeral"] == true
        {
            return Some(());
        }
        if !primary(data) || (!data["sessionId"].is_null() && data["sessionId"] != sid) {
            return None;
        }
        match row["type"].as_str()? {
            "session.start" => {
                if cwd.is_some() || data["sessionId"] != sid {
                    return None;
                }
                agree(&mut cwd, &data["context"]["cwd"])?;
            }
            "user.message" | "assistant.turn_start" | "session.error" | "abort" => ready = false,
            "assistant.message" => {
                ready = cwd.is_some()
                    && !data["toolRequests"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty())
            }
            _ => (),
        }
        Some(())
    })?;
    ready.then_some((sid.to_string(), cwd?))
}

fn kimi(path: &Path, raw: &str) -> Option<Address> {
    if name(path)? != "wire.jsonl" {
        return None;
    }
    let mut session = path.parent()?;
    if name(session)? == "main" && name(session.parent()?)? == "agents" {
        session = session.parent()?.parent()?;
    }
    let sid = name(session)?;
    let sessions = session.parent()?.parent()?;
    if name(sessions)? != "sessions" {
        return None;
    }
    let mut done = false;
    records(raw, |row| {
        match row["type"].as_str()? {
            "agent.turn.ended" => done = row["outcome"] == "done",
            "turn.ended" => done = row["reason"] == "completed",
            "agent.turn.started" | "turn.started" | "turn.prompt" | "turn.steer" => done = false,
            _ => (),
        }
        Some(())
    })?;
    if !done {
        return None;
    }
    let index = sidecar(sessions.parent()?, "session_index.jsonl", 4 * 1024 * 1024)?;
    let mut cwd = None;
    records(&index, |entry| {
        if entry["sessionId"] == sid {
            if !primary(entry)
                || entry["hidden"] == true
                || entry["deleted"] == true
                || Path::new(entry["sessionDir"].as_str()?) != session
            {
                return None;
            }
            agree(&mut cwd, &entry["workDir"])?;
        }
        Some(())
    })?;
    Some((sid.to_owned(), cwd?))
}

fn vibe(path: &Path) -> Option<Address> {
    let meta: Value =
        serde_json::from_str(&sidecar(path.parent()?, "meta.json", 512 * 1024)?).ok()?;
    if !primary(&meta) || !meta["archived_at"].is_null() {
        return None;
    }
    Some((
        meta["session_id"].as_str()?.to_owned(),
        meta["environment"]["working_directory"]
            .as_str()?
            .to_owned(),
    ))
}

pub(super) fn address(agent: &str, path: &Path, raw: &str) -> Option<Address> {
    match agent {
        "Gemini CLI" => gemini(path, raw),
        "Qwen Code" | "CodeBuddy" | "Cursor" => project_log(agent, path, raw),
        "Copilot CLI" => copilot(path, raw),
        "Kimi Code" => kimi(path, raw),
        "Mistral Vibe" => vibe(path),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct TestHome(PathBuf);

    impl TestHome {
        fn new() -> Self {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!("agenthub-{}-{now}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }

        fn file(&self, relative: &str, body: &str) -> PathBuf {
            let file = self.0.join(relative);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, body).unwrap();
            file
        }
    }
    impl Drop for TestHome {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn gemini_uses_the_owned_project_and_exact_unique_session() {
        let home = TestHome::new();
        let id = "aabbccdd-0123-4567-89ab-123456789abc";
        let cwd = home.0.to_str().unwrap();
        let head = json!({"kind":"main","sessionId":id,"projectHash":format!("{:x}",Sha256::digest(cwd.as_bytes()))});
        let body = format!("{head}\n{}", json!({"type":"user","content":"hi"}));
        let path = home.file(
            "tmp/pr/chats/session-2026-01-10T12-00-aabbccdd.jsonl",
            &body,
        );
        let read = |text: &str| address("Gemini CLI", &path, text);
        assert!(read(&body).is_none());
        home.file("tmp/pr/.project_root", cwd);
        assert_eq!(read(&body), Some((id.into(), cwd.to_owned())));
        assert!(read(&format!(
            "{body}\n{}",
            json!({"$set":{"sessionId":"latest"}})
        ))
        .is_none());
        assert!(read(&format!("{body}\n{}", json!({"$set":{"kind":"subagent"}}))).is_none());
        home.file("tmp/pr/chats/session-copy-aabbccdd.json", &head.to_string());
        assert!(read(&body).is_none());
    }

    #[test]
    fn qwen_only_accepts_completed_project_logs_with_coherent_metadata() {
        let path = Path::new("projects/pr/chats/sid.jsonl");
        let cwd = std::env::temp_dir();
        let user = json!({"sessionId":"sid","cwd":cwd,"type":"user"});
        let done = json!({"sessionId":"sid","type":"system","subtype":"turn_result","systemPayload":{"state":"completed"}});
        let raw = format!("{user}\n{done}");
        let read = |s: &str| address("Qwen Code", path, s);
        assert_eq!(
            read(&raw),
            Some(("sid".into(), cwd.to_str().unwrap().into()))
        );
        assert!(read(&user.to_string()).is_none());
        assert!(read(&format!("{raw}\n{user}")).is_none());
        assert!(read(&format!("{raw}\n{}", json!({"sessionId":"other"}))).is_none());
        assert!(read(&format!("{raw}\n{}", json!({"cwd":"elsewhere"}))).is_none());
        assert!(read(&format!("{raw}\n{{")).is_none());
        assert!(address("Qwen Code", Path::new("tmp/pr/chats/sid.jsonl"), &raw).is_none());
    }

    #[test]
    fn cursor_requires_the_same_filename_id_and_forward_slug() {
        let cwd = if cfg!(windows) {
            r"C:\My Code\pr"
        } else {
            "/My Code/pr"
        };
        let slug = if cfg!(windows) {
            "C-My-Code-pr"
        } else {
            "My-Code-pr"
        };
        let path = PathBuf::from(slug).join("agent-transcripts/sid/sid.jsonl");
        let raw = "{\"role\":\"assistant\"}\n{\"type\":\"turn_ended\"}";
        assert_eq!(
            address("Cursor", &path, raw),
            Some(("sid".into(), String::new()))
        );
        assert!(listed_matches("Cursor", &path, cwd));
        assert!(!listed_matches("Cursor", &path, &format!("{cwd}/another")));
        assert!(!listed_matches("CodeBuddy", &path, cwd));
        assert!(address("Cursor", &path.with_file_name("unrelated.jsonl"), raw).is_none());
    }

    #[test]
    fn codebuddy_can_use_adjacent_metadata_but_not_another_agents_log() {
        let home = TestHome::new();
        let raw = json!({"type":"message","role":"assistant","sessionId":"sid"}).to_string();
        let path = home.file("projects/pr/sid.jsonl", &raw);
        let read = || address("CodeBuddy", &path, &raw);
        assert!(read().is_none());
        home.file(
            "projects/pr/sid.meta.json",
            &json!({"cwd":home.0}).to_string(),
        );
        assert_eq!(
            read(),
            Some(("sid".into(), home.0.to_str().unwrap().into()))
        );
        assert!(address("WorkBuddy", &path, &raw).is_none());
        home.file(
            "projects/pr/sid.meta.json",
            &json!({"cwd":home.0,"sessionId":"bad"}).to_string(),
        );
        assert!(read().is_none());
    }

    #[test]
    fn copilot_verifies_start_identity_and_ignores_worker_context() {
        let path = Path::new("session-state/sid/events.jsonl");
        let start = json!({"type":"session.start","data":{"sessionId":"sid","context":{"cwd":std::env::temp_dir()}}});
        let worker = json!({"type":"session.start","agentId":"sub","data":{"sessionId":"other"}});
        let raw = format!(
            "{start}\n{worker}\n{}",
            json!({"type":"assistant.message","data":{"content":"ok"}})
        );
        assert_eq!(address("Copilot CLI", path, &raw).unwrap().0, "sid");
        assert!(address("Copilot CLI", path, &raw.replace("sid", "wrong")).is_none());
        assert!(address("Copilot CLI", path, &format!("{raw}\n{start}")).is_none());
    }

    #[test]
    fn kimi_requires_end_event_and_the_exact_indexed_session_dir() {
        let home = TestHome::new();
        let raw =
            "{\"type\":\"turn.prompt\"}\n{\"type\":\"agent.turn.ended\",\"outcome\":\"done\"}";
        let path = home.file("sessions/wd_pr/sid/agents/main/wire.jsonl", raw);
        let read = |r: &str| address("Kimi Code", &path, r);
        let entry = json!({"sessionId":"sid","workDir":home.0,"sessionDir":home.0.join("sessions/wd_pr/sid")});
        home.file("session_index.jsonl", &entry.to_string());
        assert_eq!(
            read(raw),
            Some(("sid".into(), home.0.to_str().unwrap().into()))
        );
        assert!(read(&format!("{raw}\n{}", json!({"type":"turn.started"}))).is_none());
        home.file(
            "session_index.jsonl",
            &entry.to_string().replace("wd_pr", "wd_other"),
        );
        assert!(read(raw).is_none());
    }

    #[test]
    fn vibe_uses_metadata_not_timestamp_folder() {
        let home = TestHome::new();
        let path = home.file("session/2026-01-01/messages.jsonl", "{}");
        let meta = json!({"session_id":"sid","environment":{"working_directory":home.0}});
        home.file("session/2026-01-01/meta.json", &meta.to_string());
        assert_eq!(address("Mistral Vibe", &path, "{}").unwrap().0, "sid");
        home.file("session/2026-01-01/meta.json", &" ".repeat(512 * 1024 + 1));
        assert!(address("Mistral Vibe", &path, "{}").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn linked_metadata_is_never_followed() {
        let home = TestHome::new();
        let outside = home.file("other", "secret");
        std::os::unix::fs::symlink(outside, home.0.join("meta.json")).unwrap();
        assert!(sidecar(&home.0, "meta.json", 1024).is_none());
    }
}
