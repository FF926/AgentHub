//! Hermes local session snapshots, including named profiles. See
//! https://github.com/NousResearch/hermes-agent/tree/main/persistence/sqlite/conversation/_store
//! (messages.py and timeline.py) and yetone/magpie internal/sessions/hermes.go.
//! No access to credentials, tool payloads, API input or private reasoning.
use super::super::Db;
use super::*;

type Version = (Stamp, Option<Stamp>);
type Cards = Vec<(String, Value)>;
thread_local! {
    static CACHE: RefCell<HashMap<PathBuf,(Version,Cards)>> = RefCell::new(HashMap::new());
}

fn stores(home: &Path) -> Vec<(PathBuf, Version)> {
    let root = env_path("HERMES_HOME")
        .or_else(|| child(home, &[".hermes"]))
        .or_else(|| {
            if cfg!(windows) {
                child(&env_path("LOCALAPPDATA")?, &["hermes"])
            } else {
                None
            }
        });
    let Some(root) = root.filter(|p| directory(p)) else {
        return vec![];
    };
    let mut result = Vec::new();
    let mut add = |dir: &Path| {
        let path = dir.join("state.db");
        let Some(db) = stamp(&path) else { return };
        let wal = stamp(&dir.join("state.db-wal"));
        result.push((path, (db, wal)));
    };
    add(&root);
    if let Some(profiles) = child(&root, &["profiles"]) {
        if let Ok(entries) = fs::read_dir(profiles) {
            for entry in entries.take(64).flatten() {
                if directory(&entry.path()) {
                    add(&entry.path());
                }
            }
        }
    }
    result.sort_by_key(|(_, (db, wal))| std::cmp::Reverse(wal.map_or(db.1, |w| db.1.max(w.1))));
    result.truncate(8);
    result
}

// All SQL identifiers come from fixed column allowlists. The newest message
// IDs bound the lookup even on a database with years of older sessions.
struct Thread {
    key: String,
    sid: String,
    title: String,
    cwd: String,
    ended: bool,
    tokens: u64,
}

fn threads(db: &Db, path: &Path) -> Option<Vec<Thread>> {
    let cols = db.columns("sessions");
    if !cols.contains("id") {
        return None;
    }
    let read = |name: &'static str| if cols.contains(name) { name } else { "NULL" };
    let mut filters = String::new();
    if cols.contains("parent_session_id") {
        filters.push_str(" AND COALESCE(parent_session_id,'')=''");
    }
    if cols.contains("source") {
        filters.push_str(
            " AND COALESCE(source,'') NOT IN ('tool','subagent','cron','memory','system')",
        );
    }
    let fields = [
        "title",
        "cwd",
        "ended_at",
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
    ]
    .map(read)
    .join(",");
    let sql = format!(
        "SELECT id,{fields} FROM sessions WHERE id IN
        (SELECT session_id FROM messages ORDER BY rowid DESC LIMIT 512)
        AND length(id) BETWEEN 1 AND 512 AND instr(id,char(0))=0{filters}
        ORDER BY {} DESC, rowid DESC LIMIT 12",
        if cols.contains("last_activity_at") {
            "last_activity_at"
        } else {
            "rowid"
        }
    );
    let mut list = Vec::new();
    db.query(&sql, |r| {
        let sid = r.text(0);
        if sid.is_empty() || sid.len() > 512 {
            return;
        }
        let title = caption(r.text(1));
        let cwd = r.text(2);
        let cwd = if cwd.len() < 2048 {
            cwd.to_owned()
        } else {
            String::new()
        };
        list.push(Thread {
            key: format!("hermes:{:016x}", fingerprint(&(path, sid))),
            sid: sid.to_owned(),
            title,
            cwd,
            ended: unix(&Value::from(r.text(3))) > 0,
            tokens: (4..=7).fold(0_u64, |n, k| n.saturating_add(r.n(k))),
        });
    })?;
    Some(list)
}

fn message_query(db: &Db, count: usize) -> Option<String> {
    let cols = db.columns("messages");
    if !["session_id", "role", "content", "timestamp"]
        .iter()
        .all(|c| cols.contains(*c))
    {
        return None;
    }
    let read = |name: &'static str| if cols.contains(name) { name } else { "NULL" };
    let fields = [
        "display_metadata",
        "finish_reason",
        "active",
        "display_kind",
        "_compressed_summary",
    ]
    .map(read)
    .join(",");
    let mut filter = String::new();
    if cols.contains("active") {
        filter.push_str(" AND (COALESCE(active,1)<>0");
        if cols.contains("compacted") {
            filter.push_str(" OR compacted=1")
        }
        filter.push(')');
    }
    if cols.contains("display_kind") {
        filter.push_str(
            " AND COALESCE(display_kind,'') NOT IN
         ('hidden','internal_notification','process_complete','async_delegation_complete')",
        );
    }
    // Hermes prefixes multipart content with a NUL byte. Decode the tag in
    // SQLite before requesting text, since the shared UTF-8 API uses CStr.
    Some(format!(
        "SELECT role,timestamp,{fields},
        CASE WHEN substr(CAST(content AS BLOB),1,6)=X'006A736F6E3A'
             THEN substr(CAST(content AS BLOB),7) ELSE content END,
        substr(CAST(content AS BLOB),1,6)=X'006A736F6E3A',
        COALESCE({},'') NOT IN ('','null','[]')
        FROM messages WHERE session_id=? AND role IN ('user','assistant')
        AND length(CAST(content AS BLOB))<=131072{filter}
        ORDER BY rowid DESC LIMIT {count}",
        read("tool_calls")
    ))
}

fn visible_text(raw: &str, multipart: bool, kind: &str, summary: bool) -> Option<String> {
    let decoded;
    let mut text = if multipart {
        let parts: Vec<Value> = serde_json::from_str(raw).ok()?;
        decoded = parts
            .iter()
            .filter_map(|p| {
                if p["hidden"] == true || p["model_only"] == true {
                    return None;
                }
                match p["type"].as_str() {
                    Some("text" | "input_text" | "output_text") => p["text"].as_str(),
                    _ => p.as_str(),
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        decoded.trim()
    } else {
        raw.trim()
    };
    if summary
        || text.starts_with("[CONTEXT COMPACTION")
        || text.starts_with("[CONTEXT SUMMARY]")
        || text.starts_with("[PRIOR CONTEXT")
    {
        text=text.split_once("--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---")?.1.trim();
    }
    if kind == "steer" && text.starts_with("[OUT-OF-BAND USER MESSAGE") {
        text = text
            .split_once('\n')?
            .1
            .split_once("[/OUT-OF-BAND USER MESSAGE]")?
            .0
            .trim();
    }
    if text.is_empty()
        || text.starts_with("[Your active task list was preserved")
        || text.starts_with("[IMPORTANT: Background process ")
        || text.starts_with("[IMPORTANT: Shell hook wake.")
        || text.starts_with("<system-reminder>")
    {
        return None;
    }
    Some(text.to_owned())
}

fn conversation(db: &Db, t: &Thread, query: &str, cap: usize) -> Option<(Chat, u64)> {
    let mut rows = Vec::new();
    let mut bytes = 0_usize;
    let mut visited = 0;
    db.for_session(query, &t.sid, |r| {
        visited += 1;
        if bytes >= LIMIT as usize {
            return;
        }
        let metadata = r.text(2);
        if !metadata.is_empty() {
            let Ok(meta) = serde_json::from_str::<Value>(metadata) else {
                return;
            };
            if !matches!(&meta["model_only"], Value::Null | Value::Bool(false))
                && meta["model_only"] != 0
            {
                return;
            }
        }
        let Some(text) = visible_text(r.text(7), r.n(8) != 0, r.text(5), r.n(6) != 0) else {
            return;
        };
        bytes += text.len();
        let role = if r.text(0) == "user" {
            "user"
        } else {
            "assistant"
        };
        let at = unix(&Value::from(r.text(1)));
        let status = match r.text(3) {
            "error" | "failed" => "error",
            _ if role == "assistant"
                && r.n(9) == 0
                && matches!(r.text(3), "stop" | "end_turn" | "stop_sequence") =>
            {
                "done"
            }
            _ if t.ended => "idle",
            _ if role == "user" || r.n(9) != 0 => "running",
            _ => "idle",
        };
        // A compacted tail may be copied into a newer generation. Match
        // only its exact timestamp, role and projected text. Repeated
        // same-text prompts in normal active turns stay distinct.
        let identity = fingerprint(&(r.text(1), role, &text));
        rows.push((identity, r.text(4) != "0", role, text, at, status));
    })?;
    let mut chat = Chat {
        title: t.title.clone(),
        cwd: t.cwd.clone(),
        tokens: t.tokens,
        clipped: visited >= cap || bytes >= LIMIT as usize,
        ..Default::default()
    };
    let mut seen = HashMap::new();
    let mut last = 0;
    for (id, active, role, text, at, status) in rows.into_iter().rev() {
        if let Some(previous) = seen.insert(id, active) {
            if !previous || !active {
                continue;
            }
        }
        chat.push(role, &text, at);
        chat.status = status;
        last = last.max(at);
    }
    (last != 0 && !chat.messages.is_empty()).then_some((chat, last))
}

fn cards(db: &Db, path: &Path, now: u64) -> Option<Cards> {
    db.query("BEGIN", |_| {})?;
    let query = message_query(db, 32)?;
    let mut result = Vec::new();
    for t in threads(db, path)? {
        if let Some((chat, at)) = conversation(db, &t, &query, 32) {
            if let Some(mut card) = chat.row("Hermes", &t.key, at, now) {
                card["transcriptRevision"] = json!(fingerprint(&(at, &chat.messages)));
                result.push((t.key, card));
            }
        }
    }
    db.query("COMMIT", |_| {})?;
    Some(result)
}

pub(super) fn scan(home: &Path, now: u64) -> Cards {
    let paths = stores(home);
    let mut out = Vec::new();
    CACHE.with_borrow_mut(|cache| {
        cache.retain(|p, _| paths.iter().any(|(path, _)| path == p));
        for (path, version) in paths {
            if cache.get(&path).is_none_or(|(v, _)| *v != version) {
                let Some(rows) = Db::open(&path).and_then(|db| cards(&db, &path, now)) else {
                    continue;
                };
                cache.insert(path.clone(), (version, rows));
            }
            if let Some((_, rows)) = cache.get(&path) {
                for (key, card) in rows {
                    let age = now.saturating_sub(card["updated"].as_u64().unwrap_or(0));
                    if age > WEEK {
                        continue;
                    }
                    let mut row = card.clone();
                    if age >= 3600 && row["status"] == "running" {
                        row["status"] = json!("idle");
                        row["summary"] = json!("近期对话");
                    }
                    out.push((key.to_owned(), row));
                }
            }
        }
    });
    out.sort_by_key(|(_, r)| std::cmp::Reverse(r["updated"].as_u64()));
    out.truncate(PER_CLIENT);
    out
}

pub(super) fn history(home: &Path, key: &str, limit: usize) -> Option<Page> {
    let mut found = None;
    for (path, _) in stores(home) {
        let Some(db) = Db::open(&path) else { continue };
        db.query("BEGIN", |_| {})?;
        let Some(threads) = threads(&db, &path) else {
            continue;
        };
        for t in threads {
            if t.key != key {
                continue;
            }
            if found.is_some() {
                return None;
            }
            let query = message_query(&db, 512)?;
            let (chat, _) = conversation(&db, &t, &query, 512)?;
            found = Some(chat.page(limit.clamp(1, MAX_MESSAGES)));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hermes_visibility_and_profile_identity() {
        let db = Db::connect(":memory:", 6).unwrap();
        for sql in [
            "CREATE TABLE sessions(id TEXT PRIMARY KEY,title TEXT,cwd TEXT,source TEXT,parent_session_id TEXT,input_tokens INTEGER,output_tokens INTEGER)",
            "CREATE TABLE messages(id INTEGER PRIMARY KEY,session_id TEXT,role TEXT,content TEXT,timestamp REAL,display_kind TEXT,display_metadata TEXT,active INTEGER,compacted INTEGER,finish_reason TEXT)",
            "INSERT INTO sessions VALUES ('id-1','Example','/test','cli',NULL,7,4), ('child','Child','/test','tool','id-1',3,4)",
            "INSERT INTO messages VALUES
             (1,'id-1','user','archived',1800000001,'',NULL,0,1,NULL),
             (2,'id-1','assistant','old reply',1800000002,'',NULL,0,1,'stop'),
             (3,'id-1','assistant','old reply',1800000002,'',NULL,1,0,'stop'),
             (4,'id-1','user','archived',1800000003,'',NULL,1,0,NULL),
             (5,'id-1','user','dropped',1800000004,'',NULL,0,0,NULL),
             (6,'id-1','user','internal',1800000005,'hidden',NULL,1,0,NULL),
             (7,'id-1','user','scaffold',1800000006,'','{\"model_only\":true}',1,0,NULL),
             (8,'id-1','assistant',char(0)||'json:[{\"type\":\"text\",\"text\":\"Hello\"},{\"type\":\"thinking\",\"text\":\"secret\"}]',1800000007,'',NULL,1,0,'stop'),
             (9,'child','user','child',1800000008,'',NULL,1,0,NULL)"
        ] { db.query(sql, |_|{}).unwrap() }
        let a = Path::new("profile-one");
        let b = Path::new("profile-two");
        let first = threads(&db, a).unwrap();
        assert_eq!(first.len(), 1);
        assert_ne!(first[0].key, threads(&db, b).unwrap()[0].key);
        let sql = message_query(&db, 32).unwrap();
        let (chat, at) = conversation(&db, &first[0], &sql, 32).unwrap();
        assert_eq!(
            (chat.messages.len(), chat.status, chat.tokens, at),
            (4, "done", 11, 1800000007)
        );
        assert_eq!(chat.messages[3]["text"], "Hello");
        assert_eq!(chat.messages[2]["text"], "archived");
        assert_eq!(chat.messages[0]["text"], "archived");
        let scan = cards(&db, a, 1800000010).unwrap();
        assert_eq!(scan.len(), 1);
        assert_eq!(scan[0].1["lastAssistant"], "Hello");
    }

    #[test]
    fn hermes_legacy_schema_and_compaction_context() {
        let db = Db::connect(":memory:", 6).unwrap();
        for sql in [
            "CREATE TABLE sessions(id TEXT PRIMARY KEY)",
            "CREATE TABLE messages(session_id TEXT, role TEXT, timestamp REAL, content TEXT)",
            "INSERT INTO sessions VALUES ('id''s')",
            "INSERT INTO messages VALUES ('id''s','user',1800000001.42,'hello'),
                ('id''s','assistant',1800000002,'[CONTEXT SUMMARY]: hidden internal notes')",
        ] {
            db.query(sql, |_| {}).unwrap()
        }
        let rows = cards(&db, Path::new("legacy"), 1800000003).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1["lastUser"], "hello");
        assert_eq!(rows[0].1["status"], "running");
    }
}
