//! Read just the selected session's visible, authored text. ZCode legacy and
//! OpenCode v1 use message + part; OpenCode v2 stores their roles and ordinals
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

pub(super) fn read(db: &Db, id: &str, limit: usize) -> Option<Page> {
    if !valid_db_session(id) {
        return None;
    }
    db.query("BEGIN", |_| {})?;
    let result = fetch(db, id, limit);
    db.query("ROLLBACK", |_| {})?;
    result
}

fn fetch(db: &Db, id: &str, limit: usize) -> Option<Page> {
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
        let order = choose(&cols, &["sequence", "seq", "time_created"], "rowid");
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
            "SELECT id,{role},{created},{VISIBLE},
            json_extract(data,'$.semantics.uiVisibility'),json_extract(data,'$.semantics.kind'),
            json_extract(data,'$.semantics.origin'),json_type(data,'$.semantics'),{inline}
            FROM {messages} WHERE session_id=?1 AND json_valid(data)
            ORDER BY {order} DESC,rowid DESC LIMIT 1024"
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
            if s.text(7) == "object"
                && (s.text(4) != "visible"
                    || s.text(5) == "timeline_event"
                    || (role == "user"
                        && (s.text(6) != "real_user"
                            || !matches!(s.text(5), "user_prompt" | "slash_command"))))
            {
                return;
            }
            let mut parts = vec![];
            if !structured && !s.text(8).is_empty() {
                bytes += s.text(8).len();
                if bytes > READ_BYTES as usize {
                    clipped = true;
                    return;
                }
                parts.push((0, s.text(8).to_owned()));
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
            let order = choose(&pcols, &["sequence", "ordinal", "time_created"], "rowid");
            let subset = if pcols.contains("session_id") {
                "session_id=?1".to_string()
            } else {
                format!("message_id IN (SELECT id FROM {messages} WHERE session_id=?1 ORDER BY rowid DESC LIMIT 1024)")
            };
            let sql = format!(
                "SELECT message_id,coalesce({order},rowid),json_extract(data,'$.text') FROM {parts}
                WHERE {subset} AND json_valid(data) AND {kind}='text'
                AND json_type(data,'$.text')='text' AND {VISIBLE}
                AND coalesce(json_extract(data,'$.semantics.uiVisibility'),'visible')='visible'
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
                .filter_map(|(_, s)| visible_text(&row.role, s))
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
    order: Vec<(u64, String, String)>,
}
impl CardBatch {
    pub(in crate::extra) fn fields(cols: &HashSet<String>, role: &str) -> String {
        let id = choose(cols, &["id"], "card_row");
        let sequence = choose(cols, &["sequence", "seq", "time_created"], "card_row");
        format!(
            "CASE WHEN {role}='user' AND {VISIBLE}
            AND (coalesce(json_type(data,'$.semantics'),'') <> 'object'
                OR (json_extract(data,'$.semantics.uiVisibility')='visible'
                    AND json_extract(data,'$.semantics.origin')='real_user'
                    AND json_extract(data,'$.semantics.kind') IN ('user_prompt','slash_command')))
            THEN {id} END,
            CASE WHEN {role}='user' THEN CASE
                WHEN json_type(data,'$.text')='text' THEN json_extract(data,'$.text')
                WHEN json_type(data,'$.content')='text' THEN json_extract(data,'$.content') END END,
            {sequence}"
        )
    }

    pub(in crate::extra) fn include(&mut self, s: &Statement, structured: bool) {
        let id = s.text(8);
        if !valid_id(id) {
            return;
        }
        let sid = s.text(0);
        let mut parts = Vec::new();
        if !structured {
            if let Some(s) = visible_text("user", s.text(9)) {
                parts.push((0, snippet(s, 240)));
            }
        }
        self.prompts.insert((sid.to_owned(), id.to_owned()), parts);
        self.order.push((s.n(10), sid.to_owned(), id.to_owned()));
    }

    pub(in crate::extra) fn apply(
        mut self,
        db: &Db,
        table: &str,
        cols: &HashSet<String>,
        sessions: &mut Sessions,
    ) {
        if self.order.is_empty() {
            return;
        }
        if cols.contains("message_id") && cols.contains("data") {
            let kind = choose(cols, &["type"], "json_extract(data,'$.type')");
            let order = choose(cols, &["sequence", "ordinal", "time_created"], "card_row");
            let has_session = cols.contains("session_id");
            let session = if has_session { "session_id" } else { "NULL" };
            let mut owners = HashMap::new();
            if !has_session {
                for (_, sid, mid) in &self.order {
                    owners
                        .entry(mid.as_str())
                        .and_modify(|id| *id = "")
                        .or_insert(sid.as_str());
                }
            }
            let sql = format!(
                "SELECT {session},message_id,coalesce({order},card_row),json_extract(data,'$.text')
                FROM (SELECT rowid AS card_row,* FROM {table} ORDER BY rowid DESC LIMIT 2048)
                WHERE json_valid(data) AND {kind}='text' AND json_type(data,'$.text')='text'
                AND {VISIBLE}
                AND coalesce(json_extract(data,'$.semantics.uiVisibility'),'visible')='visible'"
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
                    if let Some(body) = visible_text("user", s.text(3)) {
                        parts.push((s.n(2), snippet(body, 240)));
                    }
                })
                .is_none()
            {
                return;
            }
        }
        // SQL rows are newest-first. Reverse before stable sorting so that
        // equal timestamps retain their insertion order.
        self.order.reverse();
        self.order.sort_by_key(|p| p.0);
        for (_, sid, mid) in self.order {
            let Some(row) = sessions.get_mut(&sid) else {
                continue;
            };
            let Some(mut parts) = self.prompts.remove(&(sid, mid)) else {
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
        }
    }
}
