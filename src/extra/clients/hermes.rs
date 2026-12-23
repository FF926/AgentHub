//! Hermes local session snapshots, including named profiles. See
//! https://github.com/NousResearch/hermes-agent/tree/main/persistence/sqlite/conversation/_store
//! (messages.py and timeline.py) and yetone/magpie internal/sessions/hermes.go.
//! No access to credentials, tool payloads, API input or private reasoning.
use super::super::Db;
use super::*;

type Version = (Stamp, Option<Stamp>);
type Cards = Vec<(String, Value)>;
thread_local! {
    static CACHE: RefCell<HashMap<PathBuf,(Version,bool,Cards)>> = RefCell::new(HashMap::new());
}

// hermes_constants._platform_default_hermes_home and hermes_cli.main
// _apply_profile_override. Never switch the CLI's profile to follow a card.
fn profile_root(home: &Path) -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("HERMES_HOME").filter(|s| !s.is_empty()) {
        let s = value.to_str()?;
        if s.trim() != s || s.contains('$') || (cfg!(windows) && s.contains('%')) {
            return None;
        }
        return directory(Path::new(s)).then(|| PathBuf::from(s));
    }
    let suffix = std::env::var_os("HERMES_DATA_DIR_SUFFIX").unwrap_or_default();
    let suffix = suffix.to_str()?;
    if !suffix
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return None;
    }
    if cfg!(windows) {
        let base = env_path("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData/Local"));
        child(&base, &[&format!("hermes{suffix}")])
    } else {
        child(home, &[&format!(".hermes{suffix}")])
    }
}

fn active_store(root: &Path) -> Option<PathBuf> {
    // A profile-specific HERMES_HOME takes precedence over active_profile.
    if root.parent()?.file_name().is_some_and(|n| n == "profiles") {
        return Some(root.join("state.db"));
    }
    let marker = root.join("active_profile");
    let md = match marker.symlink_metadata() {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Some(root.join("state.db"))
        }
        _ => plain(&marker)?,
    };
    if !md.is_file() || md.len() > 256 {
        return None;
    }
    let name = profile_name(&fs::read_to_string(marker).ok()?)?;
    if name.is_empty() || name == "default" {
        return Some(root.join("state.db"));
    }
    Some(child(root, &["profiles", &name])?.join("state.db"))
}

fn profile_name(raw: &str) -> Option<String> {
    // hermes_cli.profiles.normalize_profile_name + hermes_constants.PROFILE_ID_RE.
    let name = raw
        .trim_start_matches('\u{feff}')
        .trim()
        .to_ascii_lowercase();
    (name.is_empty()
        || (name.len() <= 64
            && name.as_bytes()[0].is_ascii_alphanumeric()
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))))
    .then_some(name)
}

fn stores(home: &Path) -> Vec<(PathBuf, Version)> {
    let mut roots: Vec<_> = profile_root(home).into_iter().collect();
    // Keep legacy Windows installations discoverable for history only.
    if cfg!(windows) && std::env::var_os("HERMES_HOME").is_none() {
        if let Some(legacy) = child(home, &[".hermes"]).filter(|p| !roots.contains(p)) {
            roots.push(legacy);
        }
    }
    let mut result = Vec::new();
    let mut add = |dir: &Path| {
        let path = dir.join("state.db");
        let Some(db) = stamp(&path) else { return };
        let wal = stamp(&dir.join("state.db-wal"));
        result.push((path, (db, wal)));
    };
    for root in roots {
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
    acp: bool,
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
    // Match acp_adapter/catalog.py. A CLI, gateway or tool transcript is
    // not proof of an editor session. Do not guess a compression/reset alias.
    let acp = format!(
        "({source}='acp' OR ({source}='local' AND {created}='acp'))
         AND instr({cwd},char(0))=0
         AND COALESCE({archived},0)=0 AND COALESCE({hidden},0)=0
         AND COALESCE({reason},'') NOT IN ('compression','reset','auto_reset')",
        source = read("source"),
        created = read("created_source"),
        cwd = read("cwd"),
        archived = read("archived"),
        hidden = read("hidden"),
        reason = read("end_reason")
    );
    let sql = format!(
        "SELECT id,{fields},{acp} FROM sessions WHERE id IN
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
            acp: r.n(8) == 1
                && crate::acp::native::valid_sid(sid)
                && Path::new(&cwd).is_absolute()
                && !cwd.chars().any(char::is_control),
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
        COALESCE({},'') NOT IN ('','null','[]'),
        rowid=(SELECT MAX(rowid) FROM messages WHERE session_id=?1)
        FROM messages WHERE session_id=?1 AND role IN ('user','assistant')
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
        rows.push((
            identity,
            r.text(4) != "0",
            role,
            text,
            at,
            status,
            r.n(10) == 1,
        ));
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
    for (id, active, role, text, at, status, newest) in rows.into_iter().rev() {
        if let Some(previous) = seen.insert(id, active) {
            if !previous || !active {
                continue;
            }
        }
        let before = chat.messages.len();
        chat.push(role, &text, at);
        // Hidden, oversized, in-progress and tool rows are deliberately
        // omitted from the UI. Never let an older visible answer enable send.
        if newest && t.acp && active && status == "done" && at > 0 && chat.messages.len() > before {
            chat.native_id = Some(t.sid.clone());
        }
        chat.status = status;
        last = last.max(at);
    }
    (last != 0 && !chat.messages.is_empty()).then_some((chat, last))
}

fn cards(db: &Db, path: &Path, now: u64, native: bool) -> Option<Cards> {
    db.query("BEGIN", |_| {})?;
    let query = message_query(db, 32)?;
    let mut result = Vec::new();
    for t in threads(db, path)? {
        if let Some((mut chat, at)) = conversation(db, &t, &query, 32) {
            if !native {
                chat.native_id = None;
            }
            if let Some(mut card) = chat.row("Hermes", &t.key, at, now) {
                card["transcriptRevision"] = json!(fingerprint(&(at, &chat.messages)));
                result.push((t.key, card));
            }
        }
    }
    db.query("COMMIT", |_| {})?;
    Some(result)
}

fn current_store(home: &Path) -> Option<PathBuf> {
    let active = active_store(&profile_root(home)?)?;
    crate::acp::native::program("Hermes")?;
    Some(active)
}

// Called again at the send boundary. Rebuild the same Chat::row fingerprint
// from one fresh SQLite snapshot, even if state.db / WAL mtimes are unchanged.
pub(super) fn unchanged(key: &str, sid: &str, cwd: &str, revision: &str) -> bool {
    let Some(path) = home().and_then(|h| current_store(&h)) else {
        return false;
    };
    if key != format!("hermes:{:016x}", fingerprint(&(&path, sid))) {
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
    let Some(rows) = cards(db, path, now, true) else {
        return false;
    };
    let mut matched = rows.iter().filter(|(id, _)| id == key);
    let Some((_, row)) = matched.next() else {
        return false;
    };
    matched.next().is_none()
        && row["status"] == "done"
        && row["sessionId"] == sid
        && row["cwd"] == cwd
        && row["nativeRevision"] == revision
}

pub(super) fn scan(home: &Path, now: u64) -> Cards {
    let paths = stores(home);
    let current = if paths.is_empty() {
        None
    } else {
        current_store(home)
    };
    let mut out = Vec::new();
    CACHE.with_borrow_mut(|cache| {
        cache.retain(|p, _| paths.iter().any(|(path, _)| path == p));
        for (path, version) in paths {
            let native = current.as_ref() == Some(&path);
            if cache
                .get(&path)
                .is_none_or(|(v, n, _)| *v != version || *n != native)
            {
                let Some(rows) = Db::open(&path).and_then(|db| cards(&db, &path, now, native))
                else {
                    continue;
                };
                cache.insert(path.clone(), (version, native, rows));
            }
            if let Some((_, _, rows)) = cache.get(&path) {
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
    fn hermes_active_profile_names_are_single_canonical_components() {
        assert_eq!(
            profile_name("\u{feff}DEfault\n").as_deref(),
            Some("default")
        );
        assert_eq!(profile_name(" Team_1-b ").as_deref(), Some("team_1-b"));
        for invalid in ["../x", "a/b", "a\\b", "-opt", "_hidden", "a:b", "a\0b"] {
            assert!(profile_name(invalid).is_none());
        }
        assert!(profile_name(&"z".repeat(65)).is_none());
    }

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
        let scan = cards(&db, a, 1800000010, true).unwrap();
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
        let rows = cards(&db, Path::new("legacy"), 1800000003, true).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1["lastUser"], "hello");
        assert_eq!(rows[0].1["status"], "running");
    }

    #[test]
    fn hermes_native_reply_requires_current_acp_source_and_unchanged_tip() {
        let db = Db::connect(":memory:", 6).unwrap();
        let path = Path::new("profile/state.db");
        let cwd = if cfg!(windows) { "C:/demo" } else { "/demo" };
        let sid = "20261223_090000_abc12345";
        let now = 1800000008;
        let run = |sql: &str| db.query(sql, |_| {}).unwrap();
        run("CREATE TABLE sessions(id TEXT PRIMARY KEY,source TEXT,created_source TEXT,cwd TEXT,archived INTEGER,end_reason TEXT)");
        run("CREATE TABLE messages(session_id TEXT,role TEXT,timestamp REAL,content TEXT,finish_reason TEXT,display_kind TEXT)");
        run(&format!(
            "INSERT INTO sessions VALUES ('{sid}','local','acp','{cwd}',0,NULL)"
        ));
        run(&format!(
            "INSERT INTO messages VALUES
            ('{sid}','user',1800000001,'question',NULL,''),
            ('{sid}','assistant',1800000002,'answer','stop','')"
        ));
        let read = |enabled| cards(&db, path, now, enabled).unwrap().remove(0);
        assert!(read(false).1.get("sessionId").is_none());
        let (key, card) = read(true);
        assert_eq!(card["sessionId"], sid);
        let rev = card["nativeRevision"].as_str().unwrap();
        let fresh = || verify(&db, path, now, &key, sid, cwd, rev);
        assert!(fresh());
        assert!(!verify(
            &db,
            Path::new("other/state.db"),
            now,
            &key,
            sid,
            cwd,
            rev
        ));
        assert!(!verify(&db, path, now, &key, "other", cwd, rev));
        assert!(!verify(&db, path, now, &key, sid, "wrong", rev));
        run("UPDATE sessions SET created_source='cli'");
        assert!(!fresh());
        run("UPDATE sessions SET source='acp', created_source=NULL");
        assert!(fresh());
        run("UPDATE sessions SET end_reason='compression'");
        assert!(!fresh());
        run("UPDATE sessions SET end_reason=NULL, archived=1");
        assert!(!fresh());
        run("UPDATE sessions SET archived=0");
        run("UPDATE messages SET content='different' WHERE role='assistant'");
        assert!(!fresh());
        run("UPDATE messages SET content='answer' WHERE role='assistant'");
        assert!(fresh());
        run(&format!(
            "INSERT INTO messages VALUES ('{sid}','user',1800000003,'later',NULL,'hidden')"
        ));
        assert!(read(true).1.get("sessionId").is_none());
        assert!(!fresh());
        run("UPDATE messages SET display_kind=''");
        assert_eq!(read(true).1["status"], "running");
        assert!(!fresh());
    }
}
