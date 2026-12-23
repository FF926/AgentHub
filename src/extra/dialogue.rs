//! Both list previews and on-demand history use the same visibility rules.
//! Use an exact, opaque source id and a known data root. Never treat a path or SQL fragment from a request as authority.
use super::*;
use crate::history::{message, Page};

mod sqlite;
pub(super) use sqlite::CardBatch;

const READ_BYTES: u64 = 4 * 1024 * 1024;
const LINE_BYTES: usize = 512 * 1024;

fn page(mut latest: Vec<Value>, limit: usize, clipped: bool) -> Page {
    let more = latest.len() > limit;
    latest.truncate(limit);
    latest.reverse();
    let hint = if more {
        ""
    } else if clipped {
        "部分记录过长，仅显示可读取的近期消息。"
    } else if latest.is_empty() {
        "这段记录里没有可显示的用户消息或助手回复。"
    } else {
        ""
    };
    Page {
        messages: latest,
        more,
        hint: hint.into(),
    }
}

pub(crate) fn history(key: &str, limit: usize) -> Option<Page> {
    let (source, id) = key.split_once(':')?;
    if !(valid_id(id) || (source == "zcode" && valid_db_session(id))) {
        return None;
    }
    let limit = limit.clamp(1, crate::history::MAX_MESSAGES);
    let roots = locations();
    match source {
        "antigravity" => {
            let (_, path) = antigravity::unique(&roots, id)?;
            transcript_history(&path, id, limit)
        }
        "opencode" | "zcode" | "mimocode" | "kilo" => {
            let (agent, path) = roots
                .iter()
                .find(|(agent, _)| source_prefix(agent) == source)?;
            sqlite::read_for(&Db::open(path)?, id, limit, agent)
        }
        "local" | "hermes" | "goose" => clients::history(key, limit),
        _ => None,
    }
}

// Expose only the person's request. Never include the workspace, settings,
// summaries or other blocks that Antigravity also packs into USER_INPUT.
fn visible_text<'a>(role: &str, raw: &'a str) -> Option<&'a str> {
    let mut s = raw.trim();
    if role == "user" {
        if let Some((_, body)) = s.split_once("<USER_REQUEST>") {
            s = body.split_once("</USER_REQUEST>")?.0;
        }
        for tag in [
            "<ADDITIONAL_METADATA>",
            "<USER_SETTINGS_CHANGE>",
            "<CONTEXT_SUMMARY>",
            "<SYSTEM_REMINDER>",
        ] {
            if let Some((body, _)) = s.split_once(tag) {
                s = body;
            }
        }
    }
    let s = s.trim();
    if s.is_empty()
        || s.starts_with("<system-reminder>")
        || s.starts_with("<thinking>")
        || s.starts_with("<think>")
    {
        return None;
    }
    Some(s)
}

fn event_time(v: &Value) -> u64 {
    [&v["created_at"], &v["timestamp"]]
        .into_iter()
        .find_map(|field| {
            field
                .as_u64()
                .map(sec)
                .or_else(|| crate::usage::event_time(field.as_str()?))
        })
        .unwrap_or(0)
}

pub(super) fn authored(v: &Value) -> Option<(&'static str, &str)> {
    let role = match (v["type"].as_str()?, v["source"].as_str()) {
        ("USER_INPUT", None | Some("USER_EXPLICIT" | "USER" | "HUMAN")) => "user",
        ("PLANNER_RESPONSE", None | Some("MODEL" | "ASSISTANT")) => "assistant",
        _ => return None,
    };
    Some((role, visible_text(role, v["content"].as_str()?)?))
}

pub(super) fn step_index(v: &Value) -> Option<u64> {
    [&v["step_index"], &v["stepIndex"]]
        .into_iter()
        .find_map(|n| n.as_u64().or_else(|| n.as_str()?.parse::<u64>().ok()))
}

fn line_message(v: &Value, seen: &mut HashSet<(&'static str, u64)>) -> Option<Value> {
    let (role, content) = authored(v)?;
    // A model step can be emitted repeatedly as it streams. Read backwards
    // and keep its latest non-empty revision. Repeated prompts in distinct
    // steps remain distinct even if their text happens to be identical.
    if step_index(v).is_some_and(|n| !seen.insert((role, n))) {
        return None;
    }
    message(role, content, event_time(v))
}

fn transcript_history(path: &Path, id: &str, limit: usize) -> Option<Page> {
    let mut file = antigravity::read_log(path)?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(READ_BYTES);
    let mut clipped = start > 0;
    let mut seen = HashSet::new();
    let mut latest = Vec::new();
    // Read backwards in increasingly large windows. Most openings need just
    // 64 KiB, even for multi-megabyte tool-heavy sessions.
    let mut end = len;
    let mut size = 64 * 1024;
    let mut discard_suffix = false;
    while end > start && latest.len() <= limit {
        let pos = end.saturating_sub(size).max(start);
        let mut bytes = vec![0u8; (end - pos) as usize];
        file.seek(SeekFrom::Start(pos)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        let mut lines = bytes.split(|b| *b == b'\n');
        if pos != 0 {
            // A partial record belongs to the next window. Never parse a
            // fragment, even when that fragment itself looks like JSON.
            let first = lines.next()?;
            let next = pos + first.len() as u64;
            if next == end {
                if pos == start {
                    clipped = true;
                    break;
                }
                if size < 2 * LINE_BYTES as u64 {
                    size *= 2;
                    continue;
                }
                // A single oversized line spans multiple windows. Ignore its
                // eventual prefix too, even if it is itself valid JSON.
                clipped = true;
                discard_suffix = true;
                end = pos;
                continue;
            }
            end = next;
        } else {
            end = 0;
        }
        for raw in lines.rev() {
            if std::mem::take(&mut discard_suffix) {
                continue;
            }
            if raw.is_empty() {
                continue;
            }
            if raw.len() > LINE_BYTES {
                clipped = true;
                continue;
            }
            let Ok(v) = serde_json::from_slice::<Value>(raw) else {
                continue;
            };
            if !antigravity::matches_session(&v, id) {
                return None;
            }
            if let Some(m) = line_message(&v, &mut seen) {
                latest.push(m);
                if latest.len() > limit {
                    break;
                }
            }
        }
        size = (size * 2).min(2 * LINE_BYTES as u64);
    }
    Some(page(latest, limit, clipped))
}

#[cfg(test)]
mod tests;
