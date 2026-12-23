//! Read just the selected session's visible, authored text. ZCode legacy and
//! OpenCode v1 and MiMo Code use message + part; OpenCode v2 stores roles and ordinals
//! in columns of session_message + session_part. Never merge migrated copies.
use super::*;

struct Body {
    role: String,
    at: u64,
    parts: Vec<(u64, String)>,
}

const VISIBLE: &str = "
    coalesce(json_extract(data,'$.synthetic'),0)=0
    AND coalesce(json_extract(data,'$.ignored'),0)=0
    AND coalesce(json_extract(data,'$.visibility'),'') NOT IN ('model-only','hidden')
    AND coalesce(json_extract(data,'$.metadata.visibility'),'') NOT IN ('model-only','hidden')";

fn choose(
    columns: &HashSet<String>,
    options: &[&'static str],
    fallback: &'static str,
) -> &'static str {
    options
        .iter()
        .copied()
        .find(|k| columns.contains(*k))
        .unwrap_or(fallback)
}

// ZCode's older user-role rows may be runtime context, even when synthetic
// was not recorded. Match the sources in conversation-message-projection-policy.ts.
// Keep genuine legacy prompts with no semantics object.
const ZCODE_VISIBLE: &str = "
    coalesce(json_extract(data,'$.semantics.uiVisibility'),'visible')='visible'
    AND coalesce(json_extract(data,'$.semantics.transcriptVisibility'),'visible')='visible'
    AND coalesce(json_extract(data,'$.metadata.forkContext.kind'),'') <> 'session_fork'
    AND coalesce(json_extract(data,'$.source'), json_extract(data,'$.metadata.source'),
                 json_extract(data,'$.semantics.source'),'') NOT IN (
        'system','agent_runtime','agent_listing_delta','agent_control_message','background_task','fork','goal-continuation',
        'goal_completion_verification','goal_state_change','plugin_reference','bot_topic_context',
        'queued_system_notification','resume_goal_state','resume_referenced_session_context',
        'rewind','selection_side_chat','subagent','subagent_message','target_continuation',
        'task_notification','task_status','todo_reminder','shared_context','workflow_launch')";

// MiMo stores the parent and its subagents in the same session. Mirror the
// default agent slice in XiaomiMiMo/MiMo-Code cli/src/session/message-v2.ts.
fn main_agent(agent: &str, cols: &HashSet<String>) -> &'static str {
    if agent == "MiMo Code" && cols.contains("agent_id") {
        " AND agent_id='main'"
    } else {
        ""
    }
}

fn visible_message(role: &str, agent: &str) -> String {
    if agent != "ZCode" {
        // MiMo uses user provenance for automated hook/machine or agent input,
        // and assistant summary=true for internal compaction messages.
        let extra = if agent == "MiMo Code" {
            " AND coalesce(json_type(data,'$.provenance'),'null')='null'
              AND coalesce(json_type(data,'$.summary'),'null') <> 'true'"
        } else {
            ""
        };
        return format!("{VISIBLE}{extra}
            AND (coalesce(json_type(data,'$.semantics'),'') <> 'object'
                OR (json_extract(data,'$.semantics.uiVisibility')='visible'
                    AND coalesce(json_extract(data,'$.semantics.kind'),'') <> 'timeline_event'
                    AND ({role} <> 'user' OR (json_extract(data,'$.semantics.origin')='real_user'
                    AND json_extract(data,'$.semantics.kind') IN ('user_prompt','slash_command')))))");
    }
    format!("{VISIBLE} AND {ZCODE_VISIBLE}
        AND coalesce(json_extract(data,'$.summary'),0)=0
        AND (({role}='user'
              AND coalesce(json_extract(data,'$.anchor.origin'),'realUser')='realUser'
              AND (coalesce(json_type(data,'$.semantics'),'null')='null'
                   OR (json_extract(data,'$.semantics.origin')='real_user'
                       AND coalesce(json_extract(data,'$.semantics.kind'),'user_prompt')
                           IN ('user_prompt','slash_command'))))
             OR ({role}='assistant'
                 AND coalesce(json_extract(data,'$.semantics.kind'),'assistant_response')='assistant_response'))")
}

fn visible_part(zcode: bool) -> &'static str {
    if zcode {
        ZCODE_VISIBLE
    } else {
        "coalesce(json_extract(data,'$.semantics.uiVisibility'),'visible')='visible'"
    }
}

fn body_text<'a>(role: &str, raw: &'a str, zcode: bool) -> Option<&'a str> {
    let text = visible_text(role, raw)?;
    if zcode
        && role == "user"
        && [
            "<system-reminder ",
            "<task-notification>",
            "<subagent-notification>",
            "Conversation rewind applied.",
            "Workspace rewind applied.",
        ]
        .iter()
        .any(|prefix| text.starts_with(prefix))
    {
        return None;
    }
    Some(text)
}

// Forked records can retain their original timestamps. For ZCode, use
// sequence then insertion order, and use insertion order alone pre-0014.
// 0015 appends the older client's NULL sequences after numbered records.
fn order_column(
    cols: &HashSet<String>,
    zcode: bool,
    part: bool,
    fallback: &'static str,
) -> &'static str {
    if zcode {
        choose(cols, &["sequence"], fallback)
    } else if part {
        choose(cols, &["sequence", "ordinal", "time_created"], fallback)
    } else {
        choose(cols, &["sequence", "seq", "time_created"], fallback)
    }
}

fn newest_first(cols: &HashSet<String>, zcode: bool, row: &'static str) -> String {
    let col = order_column(cols, zcode, false, row);
    if col == row {
        return format!("{row} DESC");
    }
    if zcode {
        return format!("{col} IS NULL DESC,{col} DESC,{row} DESC");
    }
    format!("{col} DESC,{row} DESC")
}

fn part_order(cols: &HashSet<String>, zcode: bool, row: &'static str) -> String {
    let col = order_column(cols, zcode, true, row);
    if zcode && col != row {
        format!("coalesce({col},9223372036854775807)")
    } else {
        format!("coalesce({col},{row})")
    }
}

#[cfg(test)]
pub(super) fn read(db: &Db, id: &str, limit: usize, zcode: bool) -> Option<Page> {
    read_for(db, id, limit, if zcode { "ZCode" } else { "OpenCode" })
}

pub(super) fn read_for(db: &Db, id: &str, limit: usize, agent: &str) -> Option<Page> {
    if !valid_db_session(id) {
        return None;
    }
    db.query("BEGIN", |_| {})?;
    let result = fetch(db, id, limit, agent);
    db.query("ROLLBACK", |_| {})?;
    result
}

fn fetch(db: &Db, id: &str, limit: usize, agent: &str) -> Option<Page> {
    let zcode = agent == "ZCode";
    for (messages, parts) in [("session_message", "session_part"), ("message", "part")] {
        let cols = db.columns(messages);
        if !["session_id", "id", "data"]
            .iter()
            .all(|s| cols.contains(*s))
        {
            continue;
        }
        let pcols = db.columns(parts);
        let structured = ["message_id", "data"].iter().all(|s| pcols.contains(*s));
        let role = choose(&cols, &["type"], "json_extract(data,'$.role')");
        let created = choose(
            &cols,
            &["time_created"],
            "json_extract(data,'$.time.created')",
        );
        let order = newest_first(&cols, zcode, "rowid");
        let main = main_agent(agent, &cols);
        let visible = visible_message(role, agent);
        let inline = if structured {
            "NULL"
        } else {
            "CASE WHEN json_type(data,'$.text')='text' THEN json_extract(data,'$.text')
            WHEN json_type(data,'$.content')='text' THEN json_extract(data,'$.content') END"
        };
        let mut rows = Vec::new();
        let mut index = HashMap::new();
        let mut count = 0;
        let mut bytes = 0;
        let mut clipped = false;
        // Body columns are never projected for reasoning, tool, or system
        // records. The only runtime SQL parameter is a bound session id.
        let sql = format!(
            "SELECT id,{role},{created},CASE WHEN {visible} THEN 1 ELSE 0 END,
            CASE WHEN {role} IN ('user','assistant') AND {visible} THEN {inline} END
            FROM {messages} WHERE session_id=?1{main} AND json_valid(data)
            ORDER BY {order} LIMIT 1024"
        );
        db.for_session(&sql, id, |s| {
            count += 1;
            let mid = s.text(0);
            let role = s.text(1);
            if s.n(3) == 0
                || !matches!(role, "user" | "assistant")
                || !valid_id(mid)
                || index.contains_key(mid)
            {
                return;
            }
            let mut parts = vec![];
            if !structured && !s.text(4).is_empty() {
                bytes += s.text(4).len();
                if bytes > READ_BYTES as usize {
                    clipped = true;
                    return;
                }
                parts.push((0, s.text(4).to_owned()));
            }
            index.insert(mid.to_string(), rows.len());
            rows.push(Body {
                role: role.to_owned(),
                at: sec(s.n(2)),
                parts,
            });
        })?;
        if count == 0 {
            continue;
        }
        clipped |= count >= 1024;
        if structured && !rows.is_empty() {
            let kind = choose(&pcols, &["type"], "json_extract(data,'$.type')");
            let message_order = order;
            let order = part_order(&pcols, zcode, "rowid");
            let visible = visible_part(zcode);
            let subset = if pcols.contains("session_id") && main.is_empty() {
                "session_id=?1".to_string()
            } else {
                let scope = if pcols.contains("session_id") {
                    "session_id=?1 AND "
                } else {
                    ""
                };
                format!("{scope}message_id IN (SELECT id FROM {messages} WHERE session_id=?1{main} AND json_valid(data) ORDER BY {message_order} LIMIT 1024)")
            };
            let sql = format!(
                "SELECT message_id,{order},json_extract(data,'$.text') FROM {parts}
                WHERE {subset} AND json_valid(data) AND {kind}='text'
                AND json_type(data,'$.text')='text' AND {VISIBLE}
                AND {visible}
                ORDER BY rowid DESC LIMIT 4096"
            );
            let mut scanned = 0;
            db.for_session(&sql, id, |s| {
                scanned += 1;
                let Some(&pos) = index.get(s.text(0)) else {
                    return;
                };
                let t = s.text(2).trim();
                if t.is_empty() {
                    return;
                }
                bytes += t.len();
                if bytes > READ_BYTES as usize {
                    clipped = true;
                    return;
                }
                rows[pos].parts.push((s.n(1), t.to_owned()));
            })?;
            clipped |= scanned >= 4096;
        }
        let mut latest = Vec::new();
        for mut row in rows {
            row.parts.reverse();
            row.parts.sort_by_key(|(n, _)| *n);
            let body = row
                .parts
                .iter()
                .filter_map(|(_, s)| body_text(&row.role, s, zcode))
                .collect::<Vec<_>>()
                .join("\n");
            if let Some(item) = message(&row.role, &body, row.at) {
                latest.push(item);
                if latest.len() > limit {
                    break;
                }
            }
        }
        return Some(page(latest, limit, clipped));
    }
    None
}

// Gather the visible user messages during the existing bounded discovery
// query. Read a single, bounded slice of the parts table across all cards.
// Never run a conversation history query for each row in the list.
#[derive(Default)]
pub(in crate::extra) struct CardBatch {
    prompts: HashMap<(String, String), Vec<(u64, String)>>,
    order: Vec<(String, String)>,
}
impl CardBatch {
    pub(in crate::extra) fn fields(
        cols: &HashSet<String>,
        role: &str,
        agent: &str,
    ) -> (String, String, String) {
        let zcode = agent == "ZCode";
        let id = choose(cols, &["id"], "card_row");
        let filter = visible_message(role, agent);
        let visible = if zcode {
            filter
        } else if agent == "MiMo Code" {
            format!("{filter}{}", main_agent(agent, cols))
        } else {
            format!("{role} <> 'user' OR ({filter})")
        };
        let fields = format!(
            "CASE WHEN {role}='user' THEN {id} END,
            CASE WHEN {role}='user' THEN CASE
                WHEN json_type(data,'$.text')='text' THEN json_extract(data,'$.text')
                WHEN json_type(data,'$.content')='text' THEN json_extract(data,'$.content') END END"
        );
        (fields, visible, newest_first(cols, zcode, "card_row"))
    }

    pub(in crate::extra) fn include(&mut self, s: &Statement, structured: bool, zcode: bool) {
        let id = s.text(8);
        if !valid_id(id) {
            return;
        }
        let sid = s.text(0);
        let mut parts = Vec::new();
        if !structured {
            if let Some(s) = body_text("user", s.text(9), zcode) {
                parts.push((0, snippet(s, 240)));
            }
        }
        self.prompts.insert((sid.to_owned(), id.to_owned()), parts);
        self.order.push((sid.to_owned(), id.to_owned()));
    }

    pub(in crate::extra) fn apply(
        mut self,
        db: &Db,
        table: &str,
        cols: &HashSet<String>,
        sessions: &mut Sessions,
        zcode: bool,
    ) -> HashSet<(String, String)> {
        let mut shown = HashSet::new();
        if self.order.is_empty() {
            return shown;
        }
        if cols.contains("message_id") && cols.contains("data") {
            let kind = choose(cols, &["type"], "json_extract(data,'$.type')");
            let order = part_order(cols, zcode, "card_row");
            let visible = visible_part(zcode);
            let has_session = cols.contains("session_id");
            let session = if has_session { "session_id" } else { "NULL" };
            let mut owners = HashMap::new();
            if !has_session {
                for (sid, mid) in &self.order {
                    owners
                        .entry(mid.as_str())
                        .and_modify(|id| *id = "")
                        .or_insert(sid.as_str());
                }
            }
            let sql = format!(
                "SELECT {session},message_id,{order},json_extract(data,'$.text')
                FROM (SELECT rowid AS card_row,* FROM {table} ORDER BY rowid DESC LIMIT 2048)
                WHERE json_valid(data) AND {kind}='text' AND json_type(data,'$.text')='text'
                AND {VISIBLE}
                AND {visible} ORDER BY card_row DESC"
            );
            if db
                .query(&sql, |s| {
                    let mid = s.text(1);
                    let sid = if has_session {
                        s.text(0)
                    } else {
                        owners.get(mid).copied().unwrap_or("")
                    };
                    if !valid_db_session(sid) || !valid_id(mid) {
                        return;
                    }
                    let Some(parts) = self.prompts.get_mut(&(sid.to_owned(), mid.to_owned()))
                    else {
                        return;
                    };
                    if let Some(body) = body_text("user", s.text(3), zcode) {
                        parts.push((s.n(2), snippet(body, 240)));
                    }
                })
                .is_none()
            {
                return shown;
            }
        }
        // Messages arrive newest-first in the same order as the detail page.
        for (sid, mid) in self.order.into_iter().rev() {
            let Some(row) = sessions.get_mut(&sid) else {
                continue;
            };
            let key = (sid, mid);
            let Some(mut parts) = self.prompts.remove(&key) else {
                continue;
            };
            if parts.is_empty() {
                continue;
            }
            parts.reverse();
            parts.sort_by_key(|p| p.0);
            let text = parts
                .into_iter()
                .map(|(_, t)| t)
                .collect::<Vec<_>>()
                .join("\n");
            row.prompt(&text);
            shown.insert(key);
        }
        shown
    }
}

#[cfg(test)]
#[test]
fn mimocode_main_thread_cards_and_history_use_the_same_messages() {
    let db = Db::connect(":memory:", 6).unwrap();
    for sql in [
        "CREATE TABLE session(id TEXT PRIMARY KEY,time_updated INT,parent_id TEXT,time_archived INT)",
        "INSERT INTO session VALUES('ses_a',100,NULL,NULL),('child',100,'ses_a',NULL),('old',100,NULL,1)",
        "CREATE TABLE message(id TEXT PRIMARY KEY,session_id TEXT,agent_id TEXT,time_created INT,data TEXT)",
        "CREATE TABLE part(session_id TEXT,message_id TEXT,data TEXT)",
        r#"INSERT INTO message VALUES
          ('q','ses_a','main',90,'{"role":"user","summary":{"title":"ok"}}'),
          ('a','ses_a','main',92,'{"role":"assistant","finish":"stop","time":{"completed":98},"tokens":{"total":4}}'),
          ('h','ses_a','main',99,'{"role":"user","provenance":{"machine":"auto"}}'),
          ('c','ses_a','main',99,'{"role":"assistant","summary":true}'),
          ('sub','ses_a','worker',100,'{"role":"user"}'),
          ('suba','ses_a','worker',101,'{"role":"assistant","tokens":{"total":1024}}')"#,
        r#"INSERT INTO part VALUES
          ('ses_a','q','{"type":"text","text":"question"}'),
          ('ses_a','a','{"type":"text","text":"answer"}'),
          ('ses_a','h','{"type":"text","text":"automation"}'),
          ('ses_a','c','{"type":"text","text":"summary"}'),
          ('ses_a','sub','{"type":"text","text":"hidden"}'),
          ('ses_a','suba','{"type":"text","text":"hidden"}')"#,
    ] {
        db.query(sql, |_| {}).unwrap();
    }
    let mut hidden = HashSet::new();
    let rows = database_rows(&db, "MiMo Code", &mut hidden);
    assert!(hidden.contains("child"));
    assert_eq!(rows.len(), 1);
    let (key, row) = rows["ses_a"].row("MiMo Code", "ses_a", 101).unwrap();
    assert_eq!(key, "mimocode:ses_a");
    assert_eq!(row["readonly"], true);
    assert_eq!(row["status"], "done");
    assert_eq!(row["lastUser"], "question");
    assert_eq!(row["tokens"], 4);
    assert_eq!(row["turnDurationSec"], 8);
    let page = read_for(&db, "ses_a", 8, "MiMo Code").unwrap();
    assert_eq!(page.messages.len(), 2);
    assert_eq!(page.messages[0]["text"], "question");
    assert_eq!(page.messages[1]["text"], "answer");
    assert!(read_for(&db, "ses_a", 1, "MiMo Code").unwrap().more);
}
