//! Recover native resume targets only from complete, parsed main-session logs.
//! Never use the card key, message ID, title or last active session as a target.
use super::super::{directory, plain};
use serde_json::Value;
use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
};

fn sidecar(path: &Path) -> Option<Value> {
    const LIMIT: u64 = 256 * 1024;
    let meta = plain(path)?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut data = Vec::new();
    File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() as u64 != meta.len() {
        return None;
    }
    serde_json::from_slice(&data).ok()
}

// OMP's ACP handle can point at a replacement session after a fork or switch.
// A handle for a different durable session must never be used to reply.
fn omp_matches(path: &Path, id: &str) -> bool {
    let Some(agent_dir) = path.ancestors().nth(3).filter(|p| directory(p)) else {
        return false;
    };
    let handles = agent_dir.join("acp-session-handles.json");
    if handles
        .symlink_metadata()
        .is_err_and(|e| e.kind() == ErrorKind::NotFound)
    {
        return true;
    }
    sidecar(&handles).is_some_and(|map| {
        map.as_object()
            .is_some_and(|m| m.get(id).is_none_or(|target| target == id))
    })
}

fn record(line: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(line).ok()?;
    (v.is_object() && v["isSidechain"] != true).then_some(v)
}

fn header_target(agent: &str, path: &Path, raw: &str) -> Option<(String, String)> {
    let mut lines = raw.lines().filter(|line| !line.trim().is_empty());
    let h = record(lines.next()?)?;
    let id = h["id"].as_str()?;
    if h["origin"] == "subagent"
        || h["origin"]["type"] == "subagent"
        || h["parentSessionId"].as_str().is_some_and(|p| !p.is_empty())
        || id.starts_with("subagent-")
    {
        return None;
    }
    let mut cwd = h["cwd"].as_str();
    match agent {
        "Droid" => {
            let caller = h["callingSessionId"].as_str().unwrap_or_default();
            if h["type"] != "session_start"
                || (!caller.is_empty() && caller != id)
                || path.file_stem()?.to_str()? != id
            {
                return None;
            }
            cwd = h["lastCwd"].as_str().filter(|s| !s.is_empty()).or(cwd);
        }
        "DeepSeek Harness" => {
            // The allowed ASCII ID alphabet survives DSH's encodeSegment unchanged.
            if h["type"] != "session"
                || path.parent()?.file_name()?.to_str()? != id
                || !h["parentSession"].is_null()
                || !h["parentSessionId"].is_null()
                || h["delegationDepth"].as_u64().unwrap_or(0) != 0
            {
                return None;
            }
        }
        "Pi" | "Step Code" | "Oh My Pi" | "Gajae Code" => {
            if h["type"] != "session"
                || super::gajae_id(path)? != id
                || (agent == "Oh My Pi" && !omp_matches(path, id))
            {
                return None;
            }
        }
        _ => return None,
    }
    let patchable = agent == "Gajae Code" && matches!(h["version"].as_u64(), Some(4 | 5));
    let mut cwd = cwd?.to_owned();
    for line in lines {
        let v = record(line)?;
        match v["type"].as_str() {
            Some("session" | "session_start") => return None,
            Some("header_patch") => {
                let patch = v["patch"].as_object()?;
                if !patchable || patch.get("id").is_some_and(|value| value != id) {
                    return None;
                }
                if let Some(value) = patch.get("cwd") {
                    cwd = value.as_str()?.to_owned();
                }
            }
            _ => {}
        }
    }
    Some((id.to_owned(), cwd))
}

fn qoder(path: &Path, raw: &str) -> Option<(String, String)> {
    let id = path.file_stem()?.to_str()?;
    let mut cwd: Option<String> = None;
    for line in raw.lines().filter(|line| !line.trim().is_empty()) {
        let v = record(line)?;
        if v.get("sessionId").is_some_and(|sid| sid != id) {
            return None;
        }
        if !matches!(v["type"].as_str(), Some("user" | "assistant"))
            || v["message"]["role"] != v["type"]
        {
            continue;
        }
        if v["sessionId"] != id {
            return None;
        }
        if let Some(dir) = v["cwd"].as_str().filter(|s| !s.is_empty()) {
            if cwd.as_ref().is_some_and(|old| old != dir) {
                return None;
            }
            cwd.get_or_insert_with(|| dir.to_owned());
        }
    }
    Some((id.to_owned(), cwd?))
}

fn grok(path: &Path, raw: &str) -> Option<(String, String)> {
    let dir = path.parent()?;
    if path.file_name()? != "updates.jsonl" || !directory(dir) {
        return None;
    }
    let summary = sidecar(&dir.join("summary.json"))?;
    let info = &summary["info"];
    let id = info["id"].as_str()?;
    if dir.file_name()?.to_str()? != id
        || summary["session_kind"]
            .as_str()
            .is_some_and(|k| k.starts_with("subagent"))
    {
        return None;
    }
    for line in raw.lines().filter(|line| !line.trim().is_empty()) {
        if record(line)?["params"]
            .get("sessionId")
            .is_some_and(|sid| sid != id)
        {
            return None;
        }
    }
    Some((id.to_owned(), info["cwd"].as_str()?.to_owned()))
}

pub(super) fn address(agent: &str, path: &Path, raw: &str) -> Option<(String, String)> {
    let raw = raw.trim_start_matches('\u{feff}');
    let (id, cwd) = match agent {
        "CodeWhale" => {
            let doc: Value = serde_json::from_str(raw).ok()?;
            let meta = &doc["metadata"];
            let id = meta["id"].as_str()?;
            // CodeWhale accepts prefix selectors. Only send its full stored UUID.
            if path.file_stem()?.to_str()? != id
                || id.len() != 36
                || !id.bytes().enumerate().all(|(n, c)| {
                    if matches!(n, 8 | 13 | 18 | 23) {
                        c == b'-'
                    } else {
                        c.is_ascii_hexdigit()
                    }
                })
            {
                return None;
            }
            (id.to_owned(), meta["workspace"].as_str()?.to_owned())
        }
        "Grok Build" => grok(path, raw)?,
        "Qoder" | "Qoder CN" => qoder(path, raw)?,
        "Droid" | "DeepSeek Harness" | "Pi" | "Step Code" | "Oh My Pi" | "Gajae Code" => {
            header_target(agent, path, raw)?
        }
        _ => return None,
    };
    if id.len() > 128
        || !id.as_bytes().first()?.is_ascii_alphanumeric()
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        || cwd.chars().any(char::is_control)
        || !Path::new(&cwd).is_absolute()
    {
        return None;
    }
    Some((id, cwd))
}

// All formats above have a native workspace field. Never recover a missing
// directory by guessing from a listing or a lossy workspace slug.
pub(super) fn listed_matches(_agent: &str, _path: &Path, _cwd: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        env, fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temp() -> PathBuf {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = env::temp_dir().join(format!("agenthub-target-{}-{n}", std::process::id()));
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn pi_family_checks_filename_and_applies_gajae_patches_in_order() {
        let p = Path::new("2026-06-05_tid.jsonl");
        let dir = env::temp_dir();
        let h = json!({"type":"session","id":"tid","cwd":dir,"version":5});
        let msg = json!({"type":"message","id":"mid"});
        let mut raw = format!("{h}\n{msg}");
        let target = ("tid".to_owned(), dir.to_str().unwrap().to_owned());
        assert_eq!(address("Step Code", p, &raw), Some(target.clone()));
        assert_eq!(address("Pi", p, &raw), Some(target));
        assert!(address("Pi", Path::new("date_bad.jsonl"), &raw).is_none());
        assert!(address("Pi", p, &format!("{raw}\n{h}")).is_none());
        assert!(address("OpenClaw", p, &raw).is_none());
        for name in ["old", "new"] {
            let patch = json!({"type":"header_patch","patch":{"cwd":dir.join(name)}});
            raw.push_str(&format!("\n{patch}"));
        }
        let (_, cwd) = address("Gajae Code", p, &raw).unwrap();
        assert_eq!(Path::new(&cwd), dir.join("new"));
        assert!(address("Pi", p, &raw).is_none());
    }

    #[test]
    fn omp_rejects_moved_handles_and_unreadable_maps() {
        let root = temp();
        let p = root.join("sessions/work/date_tid.jsonl");
        let map = root.join("acp-session-handles.json");
        let raw = json!({"type":"session","id":"tid","cwd":root}).to_string();
        let target = || address("Oh My Pi", &p, &raw);
        assert!(target().is_some());
        fs::write(&map, r#"{"tid":"other"}"#).unwrap();
        assert!(target().is_none());
        fs::write(&map, r#"{"tid":"tid"}"#).unwrap();
        assert!(target().is_some());
        fs::write(&map, b"{").unwrap();
        assert!(target().is_none());
        fs::remove_file(map).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn droid_prefers_last_cwd_and_harness_uses_parent_folder() {
        let dir = env::temp_dir();
        let droid = Path::new("tid.jsonl");
        let mut h = json!({"type":"session_start","id":"tid","cwd":dir.join("old"),"lastCwd":dir});
        let (_, cwd) = address("Droid", droid, &h.to_string()).unwrap();
        assert_eq!(Path::new(&cwd), dir);
        h["callingSessionId"] = json!("other");
        assert!(address("Droid", droid, &h.to_string()).is_none());

        let file = Path::new("project/tid/session.v4.jsonl.zstd");
        let mut h = json!({"type":"session","id":"tid","cwd":dir,"delegationDepth":0});
        assert!(address("DeepSeek Harness", file, &h.to_string()).is_some());
        h["delegationDepth"] = json!(1);
        assert!(address("DeepSeek Harness", file, &h.to_string()).is_none());
    }

    #[test]
    fn qoder_requires_message_identity_and_a_single_workspace() {
        let p = Path::new("tid.jsonl");
        let dir = env::temp_dir();
        let user = json!({"type":"user","sessionId":"tid","cwd":dir,"message":{"role":"user"}});
        let bot = json!({"type":"assistant","sessionId":"tid","message":{"role":"assistant"}});
        for agent in ["Qoder", "Qoder CN"] {
            assert!(address(agent, p, &format!("{user}\n{bot}")).is_some());
            for change in [
                json!({"sessionId":"wrong"}),
                json!({"cwd":dir.join("other")}),
                json!({"isSidechain":true}),
            ] {
                let mut bad = bot.clone();
                bad.as_object_mut()
                    .unwrap()
                    .extend(change.as_object().unwrap().clone());
                assert!(address(agent, p, &format!("{user}\n{bad}")).is_none());
            }
        }
    }

    #[test]
    fn grok_requires_matching_directory_summary_and_updates() {
        let dir = temp();
        let id = dir.file_name().unwrap().to_str().unwrap();
        let file = dir.join("updates.jsonl");
        let summary = dir.join("summary.json");
        let raw = json!({"params":{"sessionId":id,"update":{}}}).to_string();
        let mut doc = json!({"info":{"id":id,"cwd":dir}});
        assert!(!listed_matches("Grok Build", &file, dir.to_str().unwrap()));
        assert!(address("Grok Build", &file, &raw).is_none());
        fs::write(&summary, doc.to_string()).unwrap();
        assert!(address("Grok Build", &file, &raw).is_some());
        assert!(address("Grok Build", &file, &raw.replace(id, "other")).is_none());
        doc["session_kind"] = json!("subagent:worker");
        fs::write(&summary, doc.to_string()).unwrap();
        assert!(address("Grok Build", &file, &raw).is_none());
        fs::write(&summary, format!("{doc}{}", " ".repeat(256 * 1024))).unwrap();
        assert!(sidecar(&summary).is_none());
        fs::remove_file(summary).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn codewhale_requires_full_metadata_id_matching_the_file() {
        let id = "acb208b7-1769-4cae-902e-bb89d38fec7b";
        let p = PathBuf::from(format!("{id}.json"));
        let raw = json!({"metadata":{"id":id,"workspace":env::temp_dir()}}).to_string();
        assert!(address("CodeWhale", &p, &raw).is_some());
        let short = Path::new("acb208b7.json");
        assert!(address("CodeWhale", short, &raw).is_none());
        assert!(address("CodeWhale", short, &raw.replace(id, "acb208b7")).is_none());
    }
}
