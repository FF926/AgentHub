//! MiniMax Code v2 local runtime. See MiniMax-AI/minimax-code,
//! packages/local-runtime-v2/src/service/session-system/messages/history/
//! session-history-paths.ts and packages/tui/src/acp/agent.ts.
use super::super::Db;
use super::*;

// The folder embeds a transformed ID. Use the runtime's manifest and the
// database binding instead of guessing an ID from the directory name.
fn identity(path: &Path) -> Option<(String, u64)> {
    if path.file_name()? != "messages.jsonl" || !directory(path.parent()?) {
        return None;
    }
    let manifest = path.with_file_name("manifest.json");
    let md = plain(&manifest)?;
    if !md.is_file() || md.len() > 64 * 1024 {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(manifest)
        .ok()?
        .take(md.len() + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 != md.len() {
        return None;
    }
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let id = v["sessionId"].as_str()?;
    if v["schemaVersion"] != 1
        || v["source"] != "local-runtime"
        || v["layout"] != "v2-final-dated-session"
        || v["paths"]["messages"].as_str().map(Path::new) != Some(path)
        || !crate::acp::native::valid_sid(id)
    {
        return None;
    }
    Some((id.to_owned(), v["createdAtMs"].as_u64()?))
}

fn metadata(db: &Db, id: &str, created: u64, relative: &Path) -> Option<Chat> {
    let mut found = None;
    let mut count = 0;
    db.for_session(
        "SELECT workspace_dir,title,status,history_relative_dir,created_at_ms
         FROM local_runtime_sessions WHERE session_id=?1 AND columnar_version=3
         AND archived=0 AND visibility='visible' AND parent_session_id IS NULL
         AND runtime='pi-agent' AND session_type='root'
         AND session_kind IN ('conversation','task') LIMIT 2",
        id,
        |row| {
            count += 1;
            let cwd = row.text(0);
            if !Path::new(cwd).is_absolute()
                || cwd.len() >= 2048
                || cwd.chars().any(char::is_control)
                || Path::new(row.text(3)) != relative
                || row.n(4) != created
            {
                return;
            }
            let status = match row.text(2) {
                "idle" => "done",
                "started" => "running",
                "error" => "error",
                _ => "idle",
            };
            found = Some(Chat {
                cwd: cwd.to_owned(),
                title: caption(row.text(1)),
                status,
                ..Chat::default()
            });
        },
    )?;
    if count != 1 {
        return None;
    }
    found
}

fn text(content: &Value) -> Option<String> {
    if let Some(text) = content.as_str() {
        return Some(text.to_owned());
    }
    Some(
        content
            .as_array()?
            .iter()
            .filter(|part| {
                part["type"] == "text" && part["hidden"] != true && part["thought"] != true
            })
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn prompt(msg: &Value) -> Option<String> {
    // Offsets count JS UTF-16 units, not UTF-8 bytes. Never expose injected
    // context or fall back to the full prompt if the range is invalid.
    let range = &msg["canonicalTextRange"];
    let start = usize::try_from(range["startOffset"].as_u64()?).ok()?;
    let end = usize::try_from(range["endOffset"].as_u64()?).ok()?;
    let units: Vec<u16> = text(&msg["content"])?.encode_utf16().collect();
    let s = String::from_utf16(units.get(start..end)?).ok()?;
    (!s.trim().is_empty() && !s.contains("<system-reminder>")).then_some(s)
}

fn transcript(mut chat: Chat, raw: &str, id: &str) -> Option<Chat> {
    let mut seen = HashSet::new();
    let mut turn = None;
    let mut complete = false;
    for line in raw.lines().filter(|s| !s.trim().is_empty()) {
        let record: Value = serde_json::from_str(line).ok()?;
        let mid = record["message_id"].as_str()?;
        let tid = record["turn_id"].as_str()?;
        if mid.is_empty() || tid.is_empty() || !seen.insert(mid.to_owned()) {
            return None;
        }
        complete = false;
        let msg = &record["message"];
        let at = unix(&msg["timestamp"]);
        match msg["role"].as_str()? {
            "user" => {
                turn = None;
                if let Some(text) = prompt(msg) {
                    chat.push("user", &text, at);
                    turn = Some(tid.to_owned());
                }
            }
            "assistant" if turn.as_deref() == Some(tid) => {
                let content = &msg["content"];
                let answer = text(content)?;
                chat.push("assistant", &answer, at);
                chat.tokens = chat
                    .tokens
                    .saturating_add(msg["usage"]["totalTokens"].as_u64().unwrap_or(0));
                complete = msg["stopReason"] == "stop"
                    && !answer.trim().is_empty()
                    && !content
                        .as_array()
                        .is_some_and(|blocks| blocks.iter().any(|b| b["type"] == "toolCall"))
                    && chat
                        .messages
                        .last()
                        .is_some_and(|m| m["role"] == "assistant" && m["text"] == answer.trim());
            }
            _ => {}
        }
    }
    if chat.user_count == 0 {
        return None;
    }
    if chat.status == "done" {
        if complete && !chat.clipped {
            chat.native_id = Some(id.to_owned());
        } else {
            chat.status = "idle";
        }
    }
    Some(chat)
}

pub(super) fn parse(path: &Path, raw: &str, clipped: bool) -> Option<Chat> {
    if clipped {
        return None;
    }
    let (id, created) = identity(path)?;
    let v2 = path.ancestors().nth(6)?;
    let sessions = child(v2, &["sessions"])?;
    let relative = path.parent()?.strip_prefix(&sessions).ok()?;
    let data = v2.parent()?;
    if ["MINIMAX_DATA_DIR", "MAVIS_DATA_DIR"]
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|p| !p.is_empty() && Path::new(&p) != data))
    {
        return None;
    }
    let db = Db::open(&child(v2, &["sqlite"])?.join("runtime-state.sqlite"))?;
    let chat = metadata(&db, &id, created, relative)?;
    transcript(chat, raw, &id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages() -> String {
        let first = json!({"message_id":"u","turn_id":"one",
            "message":{"role":"user","content":"🤖你好<system-reminder>private</system-reminder>",
                       "canonicalTextRange":{"startOffset":2,"endOffset":4}}});
        let last = json!({"message_id":"a","turn_id":"one",
            "message":{"role":"assistant","content":[{"type":"thinking","text":"private"},
                       {"type":"text","text":"done"}],"stopReason":"stop","usage":{"totalTokens":17}}});
        format!("{first}\n{last}")
    }

    #[test]
    fn only_matching_visible_root_and_idle_turn_can_resume() {
        let db = Db::connect(":memory:", 6).unwrap();
        db.query("CREATE TABLE local_runtime_sessions(session_id,workspace_dir,title,status,
            history_relative_dir,created_at_ms,columnar_version,archived,visibility,parent_session_id,
            runtime,session_type,session_kind)", |_|{}).unwrap();
        let cwd = std::env::temp_dir();
        db.for_session("INSERT INTO local_runtime_sessions VALUES ('sid',?1,'demo','idle',
            '2026/01/01/00-00-00-000-session_c2lk',123,3,0,'visible',NULL,'pi-agent','root','conversation')",
            cwd.to_str().unwrap(), |_|{}).unwrap();
        let relative = Path::new("2026/01/01/00-00-00-000-session_c2lk");
        let load = || metadata(&db, "sid", 123, relative);
        let chat = transcript(load().unwrap(), &messages(), "sid").unwrap();
        assert_eq!(chat.native_id.as_deref(), Some("sid"));
        assert_eq!(chat.messages[0]["text"], "你好");
        assert_eq!(chat.messages[1]["text"], "done");
        assert_eq!(chat.tokens, 17);
        assert!(metadata(&db, "other", 123, relative).is_none());
        assert!(metadata(&db, "sid", 124, relative).is_none());
        assert!(metadata(&db, "sid", 123, Path::new("unrelated")).is_none());
        db.query("UPDATE local_runtime_sessions SET status='started'", |_| {})
            .unwrap();
        assert!(transcript(load().unwrap(), &messages(), "sid")
            .unwrap()
            .native_id
            .is_none());
        db.query(
            "UPDATE local_runtime_sessions SET parent_session_id='parent'",
            |_| {},
        )
        .unwrap();
        assert!(load().is_none());
    }

    #[test]
    fn rejects_bad_ranges_repeated_messages_and_incomplete_turns() {
        let parse_text = |s: &str| {
            transcript(
                Chat {
                    status: "done",
                    ..Chat::default()
                },
                s,
                "sid",
            )
        };
        let raw = messages();
        assert!(parse_text(&raw.replace("\"startOffset\":2", "\"startOffset\":1")).is_none());
        assert!(parse_text(&format!("{raw}\n{raw}")).is_none());
        for invalid in [
            raw.replace("\"stop\"", "\"toolUse\""),
            raw.replacen("one", "changed", 1),
        ] {
            assert!(parse_text(&invalid).unwrap().native_id.is_none());
        }
    }
}
