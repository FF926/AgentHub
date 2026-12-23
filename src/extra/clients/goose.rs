//! Goose's own SessionManager database, opened read-only. The ACP server's
//! list_sessions/load_session handlers use these IDs and working directories.
//! See aaif-goose/goose crates/goose/src/{session,acp/server}.
use super::super::Db;
use super::*;

const CARD_LIMIT: usize = 48;
type Cards = Vec<(String, Value)>;
type Version = (PathBuf, Stamp, Option<Stamp>, bool);
thread_local! {
    static CACHE: RefCell<Option<(Version, Cards)>> = const { RefCell::new(None) };
}

fn store(home: &Path) -> Option<PathBuf> {
    // Match Goose Paths::data_dir. Do not follow a second, historical
    // database if the executable will use a different profile.
    let dir = if let Some(root) = env_path("GOOSE_PATH_ROOT") {
        child(&root, &["data", "sessions"])?
    } else if cfg!(windows) {
        child(
            &env_path("APPDATA")?,
            &["Block", "goose", "data", "sessions"],
        )?
    } else {
        let root = env_path("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
        child(&root, &["goose", "sessions"])?
    };
    Some(dir.join("sessions.db"))
}

struct Thread {
    sid: String,
    key: String,
    cwd: String,
    title: String,
    tokens: u64,
}

fn threads(db: &Db, path: &Path) -> Option<Vec<Thread>> {
    let cols = db.columns("sessions");
    let mut filter = String::new();
    for field in [
        "parent_session_id",
        "schedule_id",
        "container_id",
        "archived_at",
    ] {
        if cols.contains(field) {
            filter.push_str(&format!(" AND {field} IS NULL"));
        }
    }
    let sql = format!(
        "SELECT id, working_dir, name, total_tokens FROM sessions
         WHERE id IN (SELECT session_id FROM messages ORDER BY id DESC LIMIT 512)
         AND session_type IN ('user','acp') AND length(id) BETWEEN 1 AND 128
         AND instr(id,char(0))=0 AND instr(working_dir,char(0))=0
         AND length(working_dir)<2048 {filter}
         ORDER BY updated_at DESC, rowid DESC LIMIT 12"
    );
    let mut result = Vec::new();
    db.query(&sql, |row| {
        let sid = row.text(0);
        let cwd = row.text(1);
        if !crate::acp::native::valid_sid(sid)
            || !sid
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            || cwd.len() >= 2048
            || !Path::new(cwd).is_absolute()
            || cwd.chars().any(char::is_control)
        {
            return;
        }
        result.push(Thread {
            key: format!("goose:{:016x}", fingerprint(&(path, sid))),
            sid: sid.to_owned(),
            cwd: cwd.to_owned(),
            title: caption(row.text(2)),
            tokens: row.n(3),
        });
    })?;
    Some(result)
}

// Like Goose's session/last_message_snippet.rs, project only user-facing
// text. Never descend into tool results, thinking blocks or attachments.
fn project(
    role: &str,
    content: &str,
    metadata: &str,
) -> Option<(&'static str, String, &'static str)> {
    let role = match role {
        "user" => "user",
        "assistant" => "assistant",
        _ => return None,
    };
    let meta: Value = serde_json::from_str(metadata).ok()?;
    if !meta.is_object()
        || !matches!(meta["userVisible"], Value::Null | Value::Bool(true))
        || meta["compactionSummary"] == true
        || meta["turnContext"] == true
        || meta["hideResponse"] == true
    {
        return None;
    }
    let blocks: Vec<Value> = serde_json::from_str(content).ok()?;
    let mut lines = Vec::new();
    let mut pending = role == "user";
    let mut failed = meta["outputTokenLimitReached"] == true;
    for block in &blocks {
        match block["type"].as_str()? {
            "text" => {
                let audience = &block["annotations"]["audience"];
                if audience.is_null() || audience.as_array()?.iter().any(|v| v == "user") {
                    let line = block["text"].as_str()?.trim();
                    if !line.is_empty() {
                        lines.push(line);
                    }
                }
            }
            "thinking" | "redactedThinking" | "image" | "document" => {}
            "error" => failed = true,
            "toolRequest" | "toolConfirmationRequest" | "actionRequired" => pending = true,
            // A toolResponse is stored with role=user, but is not a user prompt.
            _ => return None,
        }
    }
    let text = lines.join("\n");
    let state = if failed {
        "error"
    } else if pending || text.is_empty() {
        "running"
    } else {
        "done"
    };
    Some((role, text, state))
}

fn conversation(db: &Db, t: &Thread, cap: usize) -> Option<(Chat, u64)> {
    // Keep *all* row positions when limiting, even filtered/oversized rows.
    // Only a visible terminal answer at the actual tip can enable a reply.
    let query = format!(
        "SELECT role,created_timestamp,
            CASE WHEN length(CAST(content_json AS BLOB))<=131072 AND instr(content_json,char(0))=0
                THEN content_json END,
            CASE WHEN metadata_json IS NULL THEN '{{}}'
                WHEN length(CAST(metadata_json AS BLOB))<=65536 AND instr(metadata_json,char(0))=0
                THEN metadata_json END
         FROM messages WHERE session_id=? ORDER BY created_timestamp DESC, id DESC LIMIT {cap}"
    );
    let mut rows = Vec::new();
    let mut bytes = 0;
    let mut visited = 0;
    let mut state = "idle";
    db.for_session(&query, &t.sid, |r| {
        visited += 1;
        if bytes >= LIMIT as usize {
            return;
        }
        bytes += r.text(2).len() + r.text(3).len();
        if bytes > LIMIT as usize {
            return;
        }
        let at = super::super::sec(r.n(1));
        if at == 0 {
            return;
        }
        let Some((role, text, status)) = project(r.text(0), r.text(2), r.text(3)) else {
            return;
        };
        if visited == 1 {
            state = status;
        }
        if !text.is_empty() {
            rows.push((role, text, at, visited == 1));
        }
    })?;
    let mut chat = Chat {
        title: t.title.clone(),
        cwd: t.cwd.clone(),
        tokens: t.tokens,
        clipped: visited >= cap || bytes >= LIMIT as usize,
        status: state,
        ..Default::default()
    };
    let mut at = 0;
    for (role, text, time, latest) in rows.into_iter().rev() {
        let count = chat.messages.len();
        chat.push(role, &text, time);
        if chat.messages.len() == count {
            if latest {
                chat.status = "idle";
            }
            continue;
        }
        at = time;
        if latest && state == "done" && chat.user_count > 0 {
            chat.native_id = Some(t.sid.clone());
        }
    }
    (at > 0).then_some((chat, at))
}

fn cards(db: &Db, path: &Path, now: u64, native: bool, target: Option<&str>) -> Option<Cards> {
    db.query("BEGIN", |_| {})?;
    let mut result = Vec::new();
    for t in threads(db, path)? {
        if target.is_some_and(|key| t.key != key) {
            continue;
        }
        if let Some((mut chat, at)) = conversation(db, &t, CARD_LIMIT) {
            if !native {
                chat.native_id = None;
            }
            if let Some(mut row) = chat.row("Goose", &t.key, at, now) {
                row["transcriptRevision"] = json!(fingerprint(&(at, &chat.messages)));
                result.push((t.key, row));
            }
        }
    }
    db.query("COMMIT", |_| {})?;
    Some(result)
}

pub(super) fn scan(home: &Path, now: u64) -> Cards {
    let Some(path) = store(home) else {
        return vec![];
    };
    let Some(main) = stamp(&path) else {
        return vec![];
    };
    let wal = stamp(&path.with_file_name("sessions.db-wal"));
    let native = crate::acp::native::program("Goose").is_some();
    let version = (path.clone(), main, wal, native);
    CACHE.with_borrow_mut(|cache| {
        if cache.as_ref().is_none_or(|(v, _)| v != &version) {
            let Some(rows) = Db::open(&path).and_then(|db| cards(&db, &path, now, native, None))
            else {
                return vec![];
            };
            *cache = Some((version, rows));
        }
        let mut out = Vec::new();
        if let Some((_, rows)) = cache {
            for (key, row) in rows {
                let age = now.saturating_sub(row["updated"].as_u64().unwrap_or(0));
                if age > WEEK {
                    continue;
                }
                let mut card = row.clone();
                if age >= 3600 && card["status"] == "running" {
                    card["status"] = json!("idle");
                    card["summary"] = json!("近期对话");
                }
                out.push((key.clone(), card));
            }
        }
        out.sort_by_key(|(_, r)| std::cmp::Reverse(r["updated"].as_u64()));
        out.truncate(PER_CLIENT);
        out
    })
}

pub(super) fn history(home: &Path, key: &str, limit: usize) -> Option<Page> {
    let path = store(home)?;
    let db = Db::open(&path)?;
    db.query("BEGIN", |_| {})?;
    let mut matched = threads(&db, &path)?.into_iter().filter(|t| t.key == key);
    let t = matched.next()?;
    if matched.next().is_some() {
        return None;
    }
    let (chat, _) = conversation(&db, &t, 512)?;
    Some(chat.page(limit.clamp(1, MAX_MESSAGES)))
}

pub(super) fn unchanged(key: &str, sid: &str, cwd: &str, revision: &str) -> bool {
    let Some(path) = home().and_then(|h| store(&h)) else {
        return false;
    };
    if crate::acp::native::program("Goose").is_none() {
        return false;
    }
    let Some(db) = Db::open(&path) else {
        return false;
    };
    verify(
        &db,
        &path,
        timestamp(SystemTime::now()),
        key,
        sid,
        cwd,
        revision,
    )
}

fn verify(db: &Db, path: &Path, now: u64, key: &str, sid: &str, cwd: &str, revision: &str) -> bool {
    let Some(rows) = cards(db, path, now, true, Some(key)) else {
        return false;
    };
    let [(_, row)] = rows.as_slice() else {
        return false;
    };
    row["status"] == "done"
        && row["sessionId"] == sid
        && row["cwd"] == cwd
        && row["nativeRevision"] == revision
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goose_only_projects_public_text_and_blocks_mixed_tool_turns() {
        let payload = r#"[
            {"type":"thinking","thinking":"private"},
            {"type":"text","text":"hidden","annotations":{"audience":["assistant"]}},
            {"type":"text","text":"shown","annotations":{"audience":["user"]}},
            {"type":"toolRequest","toolCall":{"arguments":"private"}}
        ]"#;
        assert_eq!(
            project("assistant", payload, "{}"),
            Some(("assistant", "shown".to_string(), "running"))
        );
        assert!(project("assistant", payload, r#"{"userVisible":false}"#).is_none());
        assert!(project("assistant", payload, r#"{"compactionSummary":true}"#).is_none());
        assert!(project(
            "user",
            r#"[{"type":"toolResponse","text":"not user"}]"#,
            "{}"
        )
        .is_none());
        assert_eq!(
            project("assistant", payload, r#"{"outputTokenLimitReached":true}"#)
                .unwrap()
                .2,
            "error"
        );
    }

    #[test]
    fn goose_revalidates_session_tip_and_store_before_send() {
        let db = Db::connect(":memory:", 6).unwrap();
        let path = Path::new("goose/sessions.db");
        let cwd = if cfg!(windows) { "C:/demo" } else { "/demo" };
        let now = 1800000008;
        let sid = "20261223_1";
        let run = |sql: &str| db.query(sql, |_| {}).unwrap();
        run("CREATE TABLE sessions(id TEXT PRIMARY KEY, session_type TEXT,working_dir TEXT,name TEXT,
            total_tokens INTEGER,updated_at TIMESTAMP,archived_at TIMESTAMP,parent_session_id TEXT)");
        run(
            "CREATE TABLE messages(id INTEGER PRIMARY KEY,session_id TEXT,role TEXT,
            created_timestamp INTEGER,content_json TEXT,metadata_json TEXT)",
        );
        run(&format!(
            "INSERT INTO sessions VALUES ('{sid}','user','{cwd}','Title',10,1800000002,NULL,NULL)"
        ));
        run(r#"INSERT INTO messages VALUES
            (1,'20261223_1','user',1800000001000,'[{"type":"text","text":"first"}]',NULL),
            (2,'20261223_1','assistant',1800000002000,'[{"type":"text","text":"second"}]','{"userVisible":true}')"#);
        let read = |enabled| cards(&db, path, now, enabled, None).unwrap();
        assert!(read(false)[0].1.get("sessionId").is_none());
        let (key, card) = read(true).remove(0);
        assert_eq!(card["sessionId"], sid);
        assert_eq!(card["lastAssistant"], "second");
        assert_eq!(card["updated"], 1800000002);
        let rev = card["nativeRevision"].as_str().unwrap();
        let fresh = || verify(&db, path, now, &key, sid, cwd, rev);
        assert!(fresh());
        assert!(!verify(
            &db,
            Path::new("another/sessions.db"),
            now,
            &key,
            sid,
            cwd,
            rev
        ));
        assert!(!verify(&db, path, now, &key, "other", cwd, rev));
        assert!(!verify(&db, path, now, &key, sid, "wrong", rev));
        run("UPDATE sessions SET session_type='scheduled'");
        assert!(read(true).is_empty());
        run("UPDATE sessions SET session_type='acp', archived_at=1");
        assert!(read(true).is_empty());
        run("UPDATE sessions SET archived_at=NULL");
        assert!(fresh());
        run(r#"UPDATE messages SET content_json='[{"type":"text","text":"changed"}]' WHERE id=2"#);
        assert!(!fresh());
        run(r#"INSERT INTO messages VALUES
            (3,'20261223_1','user',1800000002000,'[{"type":"text","text":"later"}]','{"userVisible":false}')"#);
        assert!(read(true)[0].1.get("sessionId").is_none());
        run("UPDATE messages SET metadata_json=NULL WHERE id=3");
        assert_eq!(read(true)[0].1["status"], "running");
        assert!(!fresh());
    }
}
