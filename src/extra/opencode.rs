//! OpenCode's database is only a precondition. All writes go through a
//! separately discovered local ACP process which must list the same thread.
//! https://opencode.ai/docs/cli/acp/ and packages/core/src/session/sql.ts
use super::{locations, valid_id, Db};
use serde_json::{json, Value};
use std::path::Path;

fn open(agent: &str) -> Option<Db> {
    let (_, path) = locations().into_iter().find(|r| r.0 == agent)?;
    Db::open(&path)
}

// Check the last message, not a window title, token count, or most recent
// project. Fail closed on migrations and unknown/partial schemas. In v2
// an idle marker can follow the final assistant message.
fn finished(db: &Db, sid: &str, cwd: &str) -> Option<String> {
    if !sid.starts_with("ses_") || !valid_id(sid) || !Path::new(cwd).is_absolute() {
        return None;
    }
    let modern = !db.columns("session_v2").is_empty();
    let sql = if modern {
        "SELECT s.directory,m.id,m.type,m.data FROM session_v2 s
         JOIN session_message m ON m.session_id=s.id
         WHERE s.id=?1 AND s.parent_id IS NULL AND s.workspace_id IS NULL
           AND s.revert IS NULL AND s.time_archived IS NULL
           AND s.idle_outcome='succeeded' AND s.time_idle>=coalesce(s.time_busy,0)
           AND s.time_suspended IS NULL AND s.doorbell=0
           AND NOT EXISTS(SELECT 1 FROM session_inbox WHERE session_id=s.id)
           AND m.type<>'idle' ORDER BY m.seq DESC LIMIT 1"
    } else {
        "SELECT s.directory,m.id,json_extract(m.data,'$.role'),m.data FROM session s
         JOIN message m ON m.session_id=s.id
         WHERE s.id=?1 AND s.parent_id IS NULL AND s.time_archived IS NULL AND s.revert IS NULL
         ORDER BY m.time_created DESC, m.id DESC LIMIT 1"
    };
    let mut result = None;
    db.for_session(sql, sid, |r| {
        if Path::new(r.text(0)) != Path::new(cwd)
            || r.text(2) != "assistant"
            || !valid_id(r.text(1))
        {
            return;
        }
        let Ok(msg) = serde_json::from_str::<Value>(r.text(3)) else {
            return;
        };
        if msg["error"].is_null()
            && msg["finish"] == "stop"
            && msg["time"]["completed"].as_u64().is_some_and(|t| t > 0)
        {
            result = Some(r.text(1).to_owned());
        }
    })?;
    result
}

pub(super) fn offer(rows: &mut [(String, Value)]) {
    offer_native(rows, "MiMo Code", "mimocode:", mimo_turn);
    offer_native(rows, "Kilo Code", "kilo:", kilo_turn);
    let mut candidates = rows
        .iter_mut()
        .filter(|(key, r)| {
            key.starts_with("opencode:") && r["agent"] == "OpenCode" && r["status"] == "done"
        })
        .peekable();
    if candidates.peek().is_none() || crate::acp::opencode_path().is_none() {
        return;
    }
    let Some(db) = open("OpenCode") else { return };
    for (key, row) in candidates {
        let Some(sid) = key.strip_prefix("opencode:") else {
            continue;
        };
        if let Some(turn) = finished(&db, sid, row["cwd"].as_str().unwrap_or_default()) {
            row["sessionId"] = json!(sid);
            row["turnId"] = json!(turn);
            row["detail"] = json!("");
        }
    }
}
pub(crate) fn unchanged(sid: &str, cwd: &str, expected: &str) -> bool {
    open("OpenCode")
        .and_then(|db| finished(&db, sid, cwd))
        .as_deref()
        == Some(expected)
}

// MiMo stores tool subagents in the same session. Its default native
// channel is the main agent only, even when a worker wrote a later row.
fn mimo_turn(db: &Db, sid: &str, cwd: &str) -> Option<String> {
    if !valid_id(sid) || !Path::new(cwd).is_absolute() {
        return None;
    }
    let sql = "SELECT s.directory,m.id,json_extract(m.data,'$.role'),m.data
        FROM session s JOIN message m ON m.session_id=s.id
        WHERE s.id=?1 AND s.parent_id IS NULL AND s.time_archived IS NULL
          AND s.revert IS NULL AND m.agent_id='main'
        ORDER BY m.time_created DESC,m.id DESC LIMIT 1";
    let mut id = None;
    db.for_session(sql, sid, |r| {
        if Path::new(r.text(0)) != Path::new(cwd)
            || r.text(2) != "assistant"
            || !valid_id(r.text(1))
        {
            return;
        }
        let Ok(msg) = serde_json::from_str::<Value>(r.text(3)) else {
            return;
        };
        if msg["error"].is_null()
            && msg["finish"] == "stop"
            && msg["time"]["completed"].as_u64().is_some_and(|t| t > 0)
        {
            id = Some(r.text(1).to_owned());
        }
    })?;
    id
}

// Kilo-Org/kilocode packages/core/src/session/sql.ts. A workspace
// can be remote. Only accept the local, single-directory message store.
fn kilo_turn(db: &Db, sid: &str, cwd: &str) -> Option<String> {
    db.query("BEGIN", |_| {})?;
    let result = (|| {
        let mut local = false;
        db.for_session("SELECT 1 FROM session WHERE id=?1 AND workspace_id IS NULL AND time_compacting IS NULL",sid,|_|local=true)?;
        if !local {
            return None;
        }
        if !db.columns("session_input").is_empty() {
            let mut pending = false;
            db.for_session(
                "SELECT 1 FROM session_input WHERE session_id=?1 AND promoted_seq IS NULL LIMIT 1",
                sid,
                |_| pending = true,
            )?;
            if pending {
                return None;
            }
        }
        finished(db, sid, cwd)
    })();
    db.query("ROLLBACK", |_| {})?;
    result
}

fn offer_native(
    rows: &mut [(String, Value)],
    agent: &str,
    prefix: &str,
    tip: fn(&Db, &str, &str) -> Option<String>,
) {
    if !rows
        .iter()
        .any(|(_, r)| r["agent"] == agent && r["status"] == "done")
        || crate::acp::native::program(agent).is_none()
    {
        return;
    }
    let Some(db) = open(agent) else { return };
    for (key, row) in rows {
        let Some(sid) = key.strip_prefix(prefix) else {
            continue;
        };
        if row["agent"] != agent || row["status"] != "done" {
            continue;
        }
        if let Some(turn) = tip(&db, sid, row["cwd"].as_str().unwrap_or_default()) {
            row["sessionId"] = json!(sid);
            row["nativeRevision"] = json!(turn);
            row["detail"] = json!("");
        }
    }
}

pub(crate) fn native_unchanged(agent: &str, sid: &str, cwd: &str, expected: &str) -> bool {
    let actual = open(agent).and_then(|db| match agent {
        "MiMo Code" => mimo_turn(&db, sid, cwd),
        "Kilo Code" => kilo_turn(&db, sid, cwd),
        _ => None,
    });
    actual.as_deref() == Some(expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kilo_rejects_remote_workspaces_and_pending_inputs() {
        let db = Db::connect(":memory:", 6).unwrap();
        let cwd = if cfg!(windows) { "C:/demo" } else { "/demo" };
        let execute = |sql: &str| db.query(sql, |_| {}).unwrap();
        execute("CREATE TABLE session(id TEXT,directory TEXT,parent_id TEXT,time_archived INT,revert TEXT,workspace_id TEXT,time_compacting INT)");
        execute("CREATE TABLE message(id TEXT,session_id TEXT,data TEXT,time_created INT)");
        execute("CREATE TABLE session_input(session_id TEXT,promoted_seq INTEGER)");
        execute(&format!("INSERT INTO session VALUES('ses_k','{cwd}',NULL,NULL,NULL,NULL,NULL)"));
        execute(r#"INSERT INTO message VALUES('msg_k','ses_k','{"role":"assistant","finish":"stop","time":{"completed":2}}',1)"#);
        let tip = || kilo_turn(&db, "ses_k", cwd);
        assert_eq!(tip().as_deref(), Some("msg_k"));
        execute("INSERT INTO session_input VALUES('ses_k',NULL)");
        assert!(tip().is_none());
        execute("UPDATE session_input SET promoted_seq=1");
        assert!(tip().is_some());
        execute("UPDATE session SET workspace_id='remote'");
        assert!(tip().is_none());
    }

    #[test]
    fn completed_root_only_and_never_another_directory() {
        let db = Db::connect(":memory:", 6).unwrap();
        let cwd = if cfg!(windows) { "C:/demo" } else { "/demo" };
        for sql in [
            "CREATE TABLE session(id TEXT,directory TEXT,parent_id TEXT,time_archived INT,revert TEXT)",
            "CREATE TABLE message(id TEXT,session_id TEXT,data TEXT,time_created INT)",
            "INSERT INTO session VALUES('ses_exact','/demo',NULL,NULL,NULL)",
            r#"INSERT INTO message VALUES('msg_end','ses_exact','{"role":"assistant","finish":"stop","time":{"completed":1}}',1)"#,
        ] {db.query(sql, |_| {}).unwrap()}
        if cfg!(windows) {
            db.query("UPDATE session SET directory='C:/demo'", |_| {})
                .unwrap()
        }
        assert_eq!(finished(&db, "ses_exact", cwd).as_deref(), Some("msg_end"));
        assert!(finished(&db, "ses_other", cwd).is_none());
        assert!(finished(&db, "ses_exact", &format!("{cwd}/else")).is_none());
        db.query(
            r#"INSERT INTO message VALUES('msg_new','ses_exact','{"role":"user"}',2)"#,
            |_| {},
        )
        .unwrap();
        assert!(finished(&db, "ses_exact", cwd).is_none());
        for sql in [
            "CREATE TABLE session_v2(id TEXT,directory TEXT,parent_id TEXT,time_archived INT,revert TEXT,workspace_id TEXT,idle_outcome TEXT,time_busy INT,time_idle INT,time_suspended INT,doorbell INT)",
            "CREATE TABLE session_message(id TEXT,session_id TEXT,data TEXT,seq INT,type TEXT)",
            "CREATE TABLE session_inbox(session_id TEXT)",
            "INSERT INTO session_v2 SELECT id,directory,NULL,NULL,NULL,NULL,'succeeded',1,2,NULL,0 FROM session",
            "INSERT INTO session_message SELECT id,session_id,data,1,'assistant' FROM message WHERE time_created=1",
            "INSERT INTO session_message VALUES('idle','ses_exact','{}',2,'idle')",
        ] {db.query(sql, |_| {}).unwrap()}
        assert_eq!(finished(&db, "ses_exact", cwd).as_deref(), Some("msg_end"));
        db.query("INSERT INTO session_inbox VALUES('ses_exact')", |_| {})
            .unwrap();
        assert!(finished(&db, "ses_exact", cwd).is_none());
    }
}
