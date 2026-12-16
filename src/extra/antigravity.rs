//! Match the client by its registered data root, never by a project name or by
//! a field in a transcript. A copied id in another client is ambiguous.
use super::*;

fn log(root: &Path, id: &str) -> Option<PathBuf> {
    if !valid_id(id) {
        return None;
    }
    let folder = child(root, &[id])?;
    let current =
        child(&folder, &[".system_generated", "logs"]).map(|logs| logs.join("transcript.jsonl"));
    if let Some(path) = current {
        // A symlink or device cannot downgrade verification to the legacy path.
        if path.symlink_metadata().is_ok() {
            return plain(&path)?.is_file().then_some(path);
        }
    }
    let legacy = folder.join("transcript.jsonl");
    plain(&legacy)?.is_file().then_some(legacy)
}

fn origin(root: &Path) -> Option<&'static str> {
    match root.parent()?.file_name()?.to_str()? {
        "antigravity" => Some("app"),
        "antigravity-cli" => Some("cli"),
        "antigravity-ide" => Some("ide"),
        _ => None,
    }
}

/// Never join an App/IDE id to the CLI by accident. This check includes older
/// logs outside the recent-session list and its display limits.
pub(super) fn unique(roots: &[(&str, PathBuf)], id: &str) -> Option<(&'static str, PathBuf)> {
    let mut found = None;
    for (name, root) in roots {
        if *name != "Antigravity" {
            continue;
        }
        if let Some(path) = log(root, id) {
            if found.is_some() {
                return None;
            }
            found = Some((origin(root)?, path));
        }
    }
    found
}

pub(super) fn matches_session(record: &Value, id: &str) -> bool {
    ["conversationId", "conversation_id"]
        .iter()
        .all(|key| record.get(*key).is_none_or(|actual| actual == id))
        && !crate::observe::children::antigravity(record, id)
}

// Native descriptors are written inside the *parent's* generated folder.
// Never inspect project names or the prompt to determine ancestry.
pub(super) fn descendants(root: &Path, parent: &str, children: &mut HashSet<String>) {
    if children.len() >= 512 {
        return;
    }
    let Some(dir) = child(root, &[parent, ".system_generated", "subagents"]) else {
        return;
    };
    let Ok(files) = fs::read_dir(dir) else { return };
    for entry in files.take(512 - children.len()).flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let Some(id) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| valid_id(s))
        else {
            continue;
        };
        if id != parent && plain(&path).is_some_and(|meta| meta.is_file()) {
            children.insert(id.to_owned());
        }
    }
}

// Earlier CLI transcripts encode the delegating agent as the sender of
// step zero. Completion messages from a child later in a root must not
// misclassify the root itself. Never inspect arbitrary user/tool text.
pub(super) fn delegated_start(record: &Value, id: &str) -> bool {
    if record["source"] != "SYSTEM"
        || record["type"] != "SYSTEM_MESSAGE"
        || dialogue::step_index(record).is_some_and(|n| n != 0)
    {
        return false;
    }
    let Some(header) = record["content"].as_str().and_then(|s| s.lines().next()) else {
        return false;
    };
    let header = header.trim_start();
    if !header.starts_with("[Message]")
        && !header.starts_with("sender=")
        && !header.starts_with("sender:")
    {
        return false;
    }
    let Some((_, raw)) = header
        .split_once("sender=")
        .or_else(|| header.split_once("sender:"))
    else {
        return false;
    };
    let sender = raw
        .trim_start()
        .split(|c: char| !c.is_ascii_hexdigit() && c != '-')
        .next()
        .unwrap_or("");
    crate::observe::is_uuid(sender) && !sender.eq_ignore_ascii_case(id)
}

pub(crate) fn agy_cli_idle(session: &str) -> bool {
    let Some(("cli", path)) = unique(&locations(), session) else {
        return false;
    };
    let Some(before) = stamp(&path) else {
        return false;
    };
    let age = timestamp(SystemTime::now()).saturating_sub(timestamp(before.1));
    age <= WEEK
        && transcript(&path, timestamp(before.1), session).is_some_and(|s| s.status == "done")
        && stamp(&path) == Some(before)
}

/// Verify the App's actual session before delivery. Joining the supplied id
/// can succeed with the wrong case on Windows and on default Mac volumes.
pub(crate) fn agy_app_exists(session: &str) -> bool {
    app_session(&locations(), session)
}

pub(super) fn app_session(roots: &[(&str, PathBuf)], session: &str) -> bool {
    let Some(("app", path)) = unique(roots, session) else {
        return false;
    };
    let Some(before) = stamp(&path) else {
        return false;
    };
    roots.iter().any(|(name, root)| {
        *name == "Antigravity"
            && origin(root) == Some("app")
            && path.starts_with(root)
            && fs::read_dir(root)
                .is_ok_and(|items| items.flatten().any(|item| item.file_name() == session))
    }) && transcript(&path, timestamp(before.1), session).is_some()
        && stamp(&path) == Some(before)
}

pub(super) fn read_log(path: &Path) -> Option<File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

pub(super) fn project(record: &Value) -> Option<&str> {
    let candidate = record["cwd"].as_str().or_else(|| {
        let [folder] = record["workspacePaths"].as_array()?.as_slice() else {
            return None;
        };
        folder.as_str()
    })?;
    let path = Path::new(candidate);
    if candidate.len() > 2048
        || candidate.chars().any(char::is_control)
        || !path.is_absolute()
        || path.components().any(|part| part == Component::ParentDir)
        || candidate.starts_with("//")
    {
        return None;
    }
    #[cfg(windows)]
    if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return None;
    }
    Some(candidate)
}

pub(super) fn recent(root: &Path, id: &str, now: u64) -> Option<(PathBuf, Stamp)> {
    let path = log(root, id)?;
    let st = stamp(&path)?;
    (now.saturating_sub(timestamp(st.1)) <= WEEK).then_some((path, st))
}
