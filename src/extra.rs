//! Local sessions keep only a bounded title and last user prompt for list
//! cards. The full selected transcript is read separately, on demand.
mod antigravity;
pub(crate) mod clients;
mod dialogue;
pub(crate) mod opencode;
mod workspace;
use crate::observe::{caption, snippet};
pub(crate) use antigravity::{agy_app_exists, agy_cli_idle};
pub(crate) use dialogue::history;
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    env,
    ffi::{c_char, c_int, c_void, CStr, CString},
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    ptr,
    time::{SystemTime, UNIX_EPOCH},
};
pub(crate) use workspace::same_workspace;

const WEEK: u64 = 7 * 86400;
const TRANSCRIPT_BYTES: u64 = 192 * 1024;
const CLIENTS: [&str; 3] = ["antigravity", "antigravity-cli", "antigravity-ide"];

fn valid_id(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
// ZCode accepts opaque dotted IDs in both current and legacy format. Keep
// this exception strictly on the parameterized SQL path, never on filenames.
fn valid_db_session(id: &str) -> bool {
    valid_id(id)
        || (id.len() <= 128
            && !id.contains("..")
            && id
                .strip_prefix("sess_")
                .or_else(|| id.strip_prefix("session_"))
                .is_some_and(|suffix| {
                    !suffix.is_empty()
                        && suffix
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
                }))
}
fn plain(path: &Path) -> Option<fs::Metadata> {
    let md = path.symlink_metadata().ok()?;
    if md.is_symlink() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    Some(md)
}

fn directory(p: &Path) -> bool {
    p.is_absolute()
        && !p.components().any(|s| s == Component::ParentDir)
        && plain(p).is_some_and(|m| m.is_dir())
}
fn child(root: &Path, parts: &[&str]) -> Option<PathBuf> {
    let mut path = root.to_path_buf();
    if !directory(&path) {
        return None;
    }
    for name in parts {
        path.push(name);
        if !directory(&path) {
            return None;
        }
    }
    Some(path)
}
fn env_path(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}
pub(crate) fn zcode_directory() -> Option<PathBuf> {
    let home = env_path(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    child(&home, &[".zcode", "cli", "db"])
}

// XiaomiMiMo/MiMo-Code packages/shared/src/global.ts and cli/src/storage/db.ts.
// The explicit profile takes precedence over XDG, even when it is empty on disk.
fn mimocode_database(data: Option<&Path>) -> Option<PathBuf> {
    let dir = match env::var_os("MIMOCODE_HOME").filter(|s| !s.is_empty()) {
        Some(home) => child(Path::new(&home), &["data"])?,
        None => child(data?, &["mimocode"])?,
    };
    let path = dir.join("mimocode.db");
    plain(&path)?.is_file().then_some(path)
}

fn source_prefix(agent: &str) -> String {
    match agent {
        "MiMo Code" => "mimocode".into(),
        "Kilo Code" => "kilo".into(),
        _ => agent.to_ascii_lowercase(),
    }
}

fn locations() -> Vec<(&'static str, PathBuf)> {
    let Some(home) = env_path(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) else {
        return vec![];
    };
    let mut roots = vec![];
    if let Some(dir) = zcode_directory() {
        let p = dir.join("db.sqlite");
        if plain(&p).is_some_and(|m| m.is_file()) {
            roots.push(("ZCode", p))
        }
    }
    let data = env_path("XDG_DATA_HOME").or_else(|| child(&home, &[".local", "share"]));
    if let Some(data) = data.as_deref() {
        // Kilo uses OpenCode's session schema but has an independent
        // profile. Never pair default-profile rows with a custom database.
        if env::var_os("KILO_DB").is_none() {
            if let Some(dir) = child(data, &["kilo"]) {
                let p = dir.join("kilo.db");
                if plain(&p).is_some_and(|m| m.is_file()) {
                    roots.push(("Kilo Code", p));
                }
            }
        }
        if let Some(dir) = child(data, &["opencode"]) {
            let p = dir.join("opencode.db");
            if plain(&p).is_some_and(|m| m.is_file()) {
                roots.push(("OpenCode", p))
            }
        }
    }
    if let Some(path) = mimocode_database(data.as_deref()) {
        roots.push(("MiMo Code", path));
    }
    if let Some(g) = env_path("GEMINI_CLI_HOME").or_else(|| child(&home, &[".gemini"])) {
        for name in CLIENTS {
            if let Some(brain) = child(&g, &[name, "brain"]) {
                roots.push(("Antigravity", brain));
            }
        }
    }
    roots
}
pub fn detected() -> Vec<String> {
    let mut list = Vec::new();
    for (name, _) in locations() {
        if !list.iter().any(|s| s == name) {
            list.push(name.to_string());
        }
    }
    list
}

// Use the OS SQLite library for all three targets. The Windows SDK ships winsqlite3.
// raw-dylib keeps cross-compilation independent of a MinGW import library.
#[cfg_attr(windows, link(name = "winsqlite3", kind = "raw-dylib"))]
#[cfg_attr(target_os = "macos", link(name = "sqlite3"))]
#[cfg_attr(
    target_os = "linux",
    link(name = "libsqlite3.so.0", kind = "dylib", modifiers = "+verbatim")
)]
unsafe extern "C" {
    fn sqlite3_open_v2(
        path: *const c_char,
        db: *mut *mut c_void,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        n: c_int,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_text(
        s: *mut c_void,
        index: c_int,
        value: *const c_char,
        len: c_int,
        destructor: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> c_int;
    fn sqlite3_step(s: *mut c_void) -> c_int;
    fn sqlite3_column_text(s: *mut c_void, i: c_int) -> *const c_char;
    fn sqlite3_finalize(s: *mut c_void) -> c_int;
    fn sqlite3_limit(db: *mut c_void, category: c_int, limit: c_int) -> c_int;
}
struct Db(*mut c_void);
struct Statement(*mut c_void);
impl Drop for Db {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close(self.0);
        }
    }
}
impl Drop for Statement {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}

impl Db {
    fn open(p: &Path) -> Option<Self> {
        if !plain(p)?.is_file() {
            return None;
        }
        for suffix in ["-shm", "-wal", "-journal"] {
            let mut name = p.as_os_str().to_os_string();
            name.push(suffix);
            let path = Path::new(&name);
            if path.symlink_metadata().is_ok() && !plain(path)?.is_file() {
                return None;
            }
        }
        Self::connect(p.to_str()?, 1 | 0x01000000) // READONLY | NOFOLLOW
    }
    fn connect(path: &str, flags: c_int) -> Option<Self> {
        let p = CString::new(path).ok()?;
        let mut handle = ptr::null_mut();
        // SAFETY: sqlite3_open_v2 borrows the terminated path for this call and writes one handle.
        let rc = unsafe { sqlite3_open_v2(p.as_ptr(), &mut handle, flags, ptr::null()) };
        if handle.is_null() {
            return None;
        }
        let db = Self(handle);
        if rc != 0 {
            return None;
        }
        unsafe {
            sqlite3_limit(db.0, 0, 2 * 1024 * 1024);
        }
        db.query("PRAGMA trusted_schema=OFF", |_| {})?;
        db.query("PRAGMA temp_store=MEMORY", |_| {})?;
        Some(db)
    }
    fn query(&self, sql: &str, visit: impl FnMut(&Statement)) -> Option<()> {
        self.bound_query(sql, None, visit)
    }
    fn for_session(&self, sql: &str, id: &str, visit: impl FnMut(&Statement)) -> Option<()> {
        self.bound_query(sql, Some(CString::new(id).ok()?), visit)
    }
    fn bound_query(
        &self,
        sql: &str,
        id: Option<CString>,
        mut visit: impl FnMut(&Statement),
    ) -> Option<()> {
        let c = CString::new(sql).ok()?;
        let mut s = ptr::null_mut();
        // SAFETY: statement lifetime is bounded by this call and our DB borrow.
        if unsafe { sqlite3_prepare_v2(self.0, c.as_ptr(), -1, &mut s, ptr::null_mut()) } != 0
            || s.is_null()
        {
            return None;
        }
        let s = Statement(s);
        if let Some(value) = id.as_ref() {
            // SAFETY: the owned CString parameter outlives the local Statement
            // and is unchanged until sqlite3_finalize; null destructor means STATIC.
            if unsafe { sqlite3_bind_text(s.0, 1, value.as_ptr(), -1, None) } != 0 {
                return None;
            }
        }
        loop {
            match unsafe { sqlite3_step(s.0) } {
                100 => visit(&s),
                101 => return Some(()),
                _ => return None,
            }
        }
    }
    fn columns(&self, table: &str) -> HashSet<String> {
        let mut out = HashSet::new();
        // Table identifiers come from the fixed adapters below, never from a database.
        self.query(&format!("PRAGMA table_info({table})"), |s| {
            out.insert(s.text(1).to_string());
        });
        out
    }
}
impl Statement {
    fn text(&self, col: i32) -> &str {
        // SAFETY: all column numbers are constant positions of a known SELECT. SQLite
        // keeps this NUL-terminated UTF-8 view valid until the next step or finalize.
        unsafe {
            let c = sqlite3_column_text(self.0, col);
            if c.is_null() {
                return "";
            }
            CStr::from_ptr(c).to_str().unwrap_or("")
        }
    }
    fn n(&self, col: i32) -> u64 {
        self.text(col).parse::<u64>().unwrap_or(0)
    }
}
fn sec(n: u64) -> u64 {
    if n > 10_000_000_000 {
        n / 1000
    } else {
        n
    }
}
fn timestamp(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}
#[derive(Clone, Default)]
struct Session {
    cwd: String,
    title: String,
    last_user: String,
    project: String,
    time: u64,
    // Only an authored message can establish recent ZCode conversation activity.
    // A session rename or a usage adjustment can change `time` independently.
    z_message_at: u64,
    turn_duration: u64,
    tokens: u64,
    cost: Option<f64>,
    status: &'static str,
    pet_activity: &'static str,
}
impl Session {
    fn prompt(&mut self, body: &str) {
        if self.title.is_empty() {
            self.title = caption(body);
        }
        self.last_user = snippet(body, 240);
    }
    fn antigravity_card(&mut self, v: &Value) {
        if let Some(dir) = antigravity::project(v) {
            self.cwd = dir.to_owned();
        }
        if let Some(("user", user)) = dialogue::authored(v) {
            self.prompt(user);
        }
        // Only accept explicit conversation labels. Tool titles and internal
        // task summaries must not be mistaken for an authored session title.
        if let Some(title) = ["conversationTitle", "conversation_title"]
            .iter()
            .find_map(|k| v[*k].as_str().filter(|s| !s.trim().is_empty()))
        {
            self.title = caption(title);
        }
        if let Some(project) = ["projectName", "project_name"]
            .iter()
            .find_map(|k| v[*k].as_str().filter(|s| !s.trim().is_empty()))
        {
            self.project = caption(project);
        }
    }
    fn add(&mut self, n: u64, cost: &str) {
        self.tokens = self.tokens.saturating_add(n);
        if let Ok(x) = cost.parse::<f64>() {
            if x.is_finite() && (0.0..=1_000_000.0).contains(&x) {
                self.cost = Some(self.cost.unwrap_or(0.) + x);
            }
        }
    }
    fn row(&self, agent: &str, id: &str, now: u64) -> Option<(String, Value)> {
        if !(valid_id(id) || (agent == "ZCode" && valid_db_session(id)))
            || self.time == 0
            || self.time > now + 60
            || now.saturating_sub(self.time) > WEEK
        {
            return None;
        }
        let cwd = self.cwd.as_str();
        let cwd = if cwd.len() < 2048
            && !cwd.chars().any(char::is_control)
            && Path::new(cwd).is_absolute()
        {
            cwd
        } else {
            ""
        };
        let project = if self.project.is_empty() {
            Path::new(cwd)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(agent)
        } else {
            &self.project
        };
        let status = match self.status {
            "running" if now.saturating_sub(self.time) < crate::observe::RUNNING_TTL => "running",
            "done" => "done",
            "error" => "error",
            _ => "stale",
        };
        let summary = match status {
            "running" => "最近有任务活动",
            "done" => "本轮已结束",
            "error" => "本轮出现错误",
            _ => "近期会话 · 状态待确认",
        };
        let key = format!("{}:{id}", source_prefix(agent));
        let mut v = json!({"agent":agent,"sourceId":key,"project":project,"title":self.title,"lastUser":self.last_user,"cwd":cwd,"status":status,"summary":summary,
            "tokens":self.tokens,"updated":self.time,"readonly":true,
            "detail":"来自本机近期记录，计数可能仅覆盖部分会话。请在原客户端回复。"});
        if !self.pet_activity.is_empty() && status == self.status {
            v["petActivity"] = json!(self.pet_activity);
        }
        if status == "done" && self.turn_duration > 0 {
            v["turnDurationSec"] = json!(self.turn_duration);
        }
        if agent == "ZCode" && self.z_message_at != 0 {
            v["zMessageAt"] = json!(self.z_message_at);
        }
        if let Some(cost) = self.cost {
            v["costUsd"] = json!(cost);
        }
        Some((key, v))
    }
}
type Sessions = HashMap<String, Session>;

// Only project a bounded name and a visible user prompt for each card.
// Do not retain any raw message JSON, assistant text or tool arguments.
// Rowid windows avoid scanning the whole database even on long-lived accounts.
#[cfg(test)]
fn database(db: &Db, zcode: bool) -> Sessions {
    database_rows(
        db,
        if zcode { "ZCode" } else { "OpenCode" },
        &mut HashSet::new(),
    )
}

fn database_rows(db: &Db, agent: &str, hidden: &mut HashSet<String>) -> Sessions {
    let zcode = agent == "ZCode";
    let mut sessions = Sessions::new();
    let mut selected = HashSet::new();
    for (st, mt) in [("session_v2", "session_message"), ("session", "message")] {
        let cols = db.columns(st);
        if !cols.contains("id") {
            continue;
        }
        let updated = if cols.contains("time_updated") {
            "time_updated"
        } else if cols.contains("time_created") {
            "time_created"
        } else {
            "NULL"
        };
        let dir = if cols.contains("directory") {
            "directory"
        } else if cols.contains("path") {
            "path"
        } else {
            "NULL"
        };
        let title = ["title", "name"]
            .into_iter()
            .find(|key| cols.contains(*key))
            .unwrap_or("NULL");
        let mut cond = String::new();
        for name in ["time_archived", "time_deleted"] {
            if cols.contains(name) {
                cond.push_str(&format!(" AND {name} IS NULL"))
            }
        }
        // ZCode stores user forks in parent_id too. Its task_type and
        // task-link table identify actual delegated agents and workflow
        // nodes. OpenCode/legacy databases only provide the parent field.
        let mut delegated = Vec::new();
        if zcode && st == "session" && db.columns("session_task_link").contains("child_session_id")
        {
            delegated.push(
                "EXISTS (SELECT 1 FROM session_task_link lk WHERE lk.child_session_id=session.id)"
                    .to_owned(),
            );
        }
        let typed = zcode && cols.contains("task_type");
        if typed {
            delegated.push("task_type IN ('selection_side_chat','subagent_child','workflow_child','nested_workflow_child')".to_owned());
        }
        for field in ["parent_id", "parent_session_id"] {
            if cols.contains(field) {
                let fallback = if typed {
                    " AND coalesce(task_type,'') NOT IN ('fork','interactive','workflow_parent')"
                } else {
                    ""
                };
                delegated.push(format!(
                    "(coalesce({field},'')<>'' AND {field}<>id{fallback})"
                ));
            }
        }
        let delegated = if delegated.is_empty() {
            "0".to_owned()
        } else {
            delegated.join(" OR ")
        };
        let sql = format!(
            "SELECT id,{dir},{updated},{title},CASE WHEN {delegated} THEN 1 ELSE 0 END FROM {st}
                           WHERE 1{cond} ORDER BY rowid DESC LIMIT 256"
        );
        db.query(&sql, |s| {
            if valid_id(s.text(0)) || (zcode && valid_db_session(s.text(0))) {
                if s.n(4) == 1 {
                    if !sessions.contains_key(s.text(0)) {
                        hidden.insert(s.text(0).to_owned());
                    }
                    return;
                }
                if hidden.contains(s.text(0)) {
                    return;
                }
                let cwd = s.text(1);
                sessions
                    .entry(s.text(0).to_owned())
                    .or_insert_with(|| Session {
                        cwd: if cwd.len() <= 2048 {
                            cwd.to_owned()
                        } else {
                            String::new()
                        },
                        title: caption(s.text(3)),
                        time: sec(s.n(2)),
                        ..Session::default()
                    });
            }
        });
        let messages = db.columns(mt);
        if !messages.contains("data") || !messages.contains("session_id") {
            continue;
        }
        let role = if mt == "session_message" {
            "type"
        } else {
            "json_extract(data,'$.role')"
        };
        let clock = if messages.contains("time_created") {
            "time_created"
        } else {
            "json_extract(data,'$.time.created')"
        };
        let parts = if mt == "session_message" {
            "session_part"
        } else {
            "part"
        };
        let pcols = db.columns(parts);
        let structured = pcols.contains("message_id") && pcols.contains("data");
        let (fields, visible, order) = dialogue::CardBatch::fields(&messages, role, agent);
        let mut cards = dialogue::CardBatch::default();
        let sql = format!(
            "SELECT session_id,{role},{clock},json_extract(data,'$.finish'),
            json_extract(data,'$.time.completed'),coalesce(json_extract(data,'$.error.type'),json_extract(data,'$.error.name')),
            json_extract(data,'$.tokens'),json_extract(data,'$.cost'),{fields}
            FROM (SELECT rowid AS card_row,* FROM {mt} ORDER BY rowid DESC LIMIT 512)
            WHERE json_valid(data) AND ({visible}) ORDER BY {order}"
        );
        let mut candidates = Vec::new();
        db.query(&sql, |s| {
            let id = s.text(0);
            if selected.contains(id) {
                return;
            }
            let Some(row) = sessions.get_mut(id) else {
                return;
            };
            let role = s.text(1);
            if !matches!(role, "assistant" | "user") {
                return;
            }
            if role == "user" {
                cards.include(s, structured, zcode);
            }
            let pet_activity = match s.text(3) {
                "tool-calls" | "tool_calls" | "tool_use" => "executing",
                "thinking" | "reasoning" => "thinking",
                "streaming" => "writing",
                "cancelled" | "canceled" | "aborted" | "interrupted" => "cancelled",
                "paused" => "paused",
                _ if role == "user" => "thinking",
                _ => "",
            };
            let status = if matches!(pet_activity, "paused" | "cancelled") {
                "stale"
            } else if !s.text(5).is_empty() {
                "error"
            } else if role == "user"
                || matches!(
                    s.text(3),
                    "tool-calls"
                        | "tool_calls"
                        | "tool_use"
                        | "thinking"
                        | "reasoning"
                        | "continue"
                        | "in_progress"
                        | "streaming"
                )
                || s.n(4) == 0
            {
                "running"
            } else if s.text(3) == "error" {
                "error"
            } else {
                "done"
            };
            // A user-role row may contain only runtime reminders in its parts.
            // Wait for the shared parts pass before treating it as activity.
            let prompt = (role == "user").then(|| (id.to_owned(), s.text(8).to_owned()));
            candidates.push((
                id.to_owned(),
                prompt,
                sec(s.n(2)),
                sec(s.n(4)),
                status,
                pet_activity,
            ));
            if zcode || role != "assistant" {
                return;
            }
            if let Ok(t) = serde_json::from_str::<Value>(s.text(6)) {
                let tokens = t["total"].as_u64().unwrap_or_else(|| {
                    [
                        &t["input"],
                        &t["output"],
                        &t["reasoning"],
                        &t["cache"]["read"],
                        &t["cache"]["write"],
                    ]
                    .iter()
                    .fold(0u64, |a, b| a.saturating_add(b.as_u64().unwrap_or(0)))
                });
                row.add(tokens, s.text(7));
            }
        });
        let shown = cards.apply(db, parts, &pcols, &mut sessions, zcode);
        // Walk backwards from the latest completed reply to the preceding
        // visible prompt. Never use activity, usage or file modification times.
        let mut ends = HashMap::<String, u64>::new();
        for (id, prompt, created, completed, status, pet_activity) in candidates {
            let authored = prompt.as_ref().is_some_and(|key| shown.contains(key));
            if (zcode || agent == "MiMo Code") && prompt.is_some() && !authored {
                continue;
            }
            if !selected.insert(id.clone()) {
                if authored {
                    if let Some(end) = ends.remove(&id) {
                        let duration = end.saturating_sub(created);
                        if created > 0 && (1..=WEEK).contains(&duration) {
                            if let Some(row) = sessions.get_mut(&id) {
                                row.turn_duration = duration;
                            }
                        }
                    }
                }
                continue;
            }
            if status == "done" && completed > 0 && completed >= created {
                ends.insert(id.clone(), completed);
            }
            let at = created.max(completed);
            if let Some(row) = sessions.get_mut(&id) {
                row.time = row.time.max(at);
                row.status = status;
                row.pet_activity = pet_activity;
                if zcode {
                    row.z_message_at = at;
                }
            }
        }
    }
    if zcode {
        let cols = db.columns("model_usage");
        let opt = |name: &'static str| if cols.contains(name) { name } else { "NULL" };
        let total = opt("computed_total_tokens");
        let cost = opt("cost_usd");
        let end = opt("completed_at");
        let sql = format!(
            "SELECT session_id,started_at,{end},input_tokens,output_tokens,{total},{cost}
                         FROM model_usage ORDER BY rowid DESC LIMIT 1024"
        );
        db.query(&sql, |s| {
            if let Some(row) = sessions.get_mut(s.text(0)) {
                let t = sec(s.n(1).max(s.n(2)));
                if t >= row.time && s.n(2) == 0 && cols.contains("completed_at") {
                    row.status = "running";
                }
                row.time = row.time.max(t);
                row.add(s.n(5).max(s.n(3).saturating_add(s.n(4))), s.text(6));
            }
        });
    }
    sessions
}

fn transcript(path: &Path, time: u64, id: &str) -> Option<Session> {
    transcript_row(path, time, id, &mut HashSet::new())
}

fn transcript_row(
    path: &Path,
    time: u64,
    id: &str,
    hidden: &mut HashSet<String>,
) -> Option<Session> {
    let mut file = antigravity::read_log(path)?;
    let mut initial = true;
    let mut valid = |v: &Value, starts_at_head: bool| {
        if (initial && starts_at_head && antigravity::delegated_start(v, id))
            || crate::observe::children::antigravity(v, id)
        {
            hidden.insert(id.to_owned());
            return false;
        }
        initial = false;
        antigravity::matches_session(v, id)
    };
    let len = file.metadata().ok()?.len();
    let offset = len.saturating_sub(TRANSCRIPT_BYTES);
    let mut row = Session {
        time,
        ..Session::default()
    };
    if offset > 0 {
        // Large logs usually put the first prompt and project before the
        // tail window. Read a small head only, never count these tokens twice.
        let mut start = vec![0; len.min(64 * 1024) as usize];
        file.read_exact(&mut start).ok()?;
        for line in start.split_inclusive(|b| *b == b'\n') {
            if !line.ends_with(b"\n") {
                break;
            }
            if let Ok(v) = serde_json::from_slice::<Value>(line) {
                if !valid(&v, true) {
                    return None;
                }
                row.antigravity_card(&v);
            }
        }
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = Vec::new();
    file.take(TRANSCRIPT_BYTES).read_to_end(&mut buf).ok()?;
    let mut counters = HashMap::new();
    for (i, line) in buf.split(|b| *b == b'\n').enumerate() {
        if i == 0 && offset != 0 {
            continue;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            // A last, half-written step must not leave a previous DONE actionable.
            row.status = "stale";
            continue;
        };
        if !valid(&v, offset == 0) {
            return None;
        }
        row.antigravity_card(&v);
        match v["type"].as_str() {
            Some("USER_INPUT") if v["source"] != "SYSTEM" => {
                row.status = "running";
                row.pet_activity = "thinking";
            }
            Some("TOOL_RESPONSE" | "GENERIC") => {
                row.status = "running";
                row.pet_activity = if v["type"] == "TOOL_RESPONSE" {
                    "thinking"
                } else {
                    ""
                };
            }
            Some("PLANNER_RESPONSE") => {
                let tools = v["tool_calls"].as_array().is_some_and(|a| !a.is_empty());
                row.pet_activity = match v["status"].as_str() {
                    Some("CANCELED" | "CANCELLED") => "cancelled",
                    Some("PAUSED") => "paused",
                    _ if tools => "executing",
                    Some("STREAMING") => "writing",
                    Some("IN_PROGRESS" | "THINKING") => "thinking",
                    _ => "",
                };
                row.status = match v["status"].as_str() {
                    Some("DONE") if !tools => "done",
                    Some("ERROR") => "error",
                    Some("CANCELED" | "CANCELLED" | "PAUSED") => "stale",
                    _ => "running",
                };
                let count = [
                    "input_tokens",
                    "output_tokens",
                    "cache_read_tokens",
                    "cache_write_tokens",
                ]
                .into_iter()
                .filter_map(|k| v[k].as_u64())
                .fold(0u64, u64::saturating_add);
                if let Some(step) = dialogue::step_index(&v) {
                    let existing = counters.entry(step).or_insert(0u64);
                    *existing = (*existing).max(count);
                } else {
                    row.add(count, "");
                }
            }
            _ => continue,
        }
    }
    row.add(
        counters.values().copied().fold(0u64, u64::saturating_add),
        "",
    );
    (!row.status.is_empty()).then_some(row)
}

type Stamp = (u64, SystemTime);
fn stamp(path: &Path) -> Option<Stamp> {
    let meta = plain(path)?;
    meta.is_file()
        .then_some((meta.len(), meta.modified().ok()?))
}
struct Cached {
    stamp: Stamp,
    wal: Option<Stamp>,
    data: Sessions,
    hidden: HashSet<String>,
}
thread_local! {
    // Each opt-in observation thread owns its cache. Quitting observation drops all entries.
    static CACHE: RefCell<HashMap<PathBuf,Cached>>=RefCell::default();
}

pub fn scan() -> Vec<(String, Value)> {
    let mut rows = scan_sources(false);
    opencode::offer(&mut rows);
    rows.extend(clients::scan(timestamp(SystemTime::now())));
    rows
}

// FSEvents may merge two consecutive WAL updates (e.g. message then
// text). Compare just the two file stamps, never re-open a clean DB.
pub(crate) fn zcode_changed() -> bool {
    let Some(dir) = zcode_directory() else {
        return false;
    };
    let path = dir.join("db.sqlite");
    let Some(db) = stamp(&path) else {
        return false;
    };
    let wal = stamp(&dir.join("db.sqlite-wal"));
    CACHE.with_borrow(|cache| {
        cache
            .get(&path)
            .is_some_and(|prev| db != prev.stamp || wal != prev.wal)
    })
}

pub(crate) fn scan_zcode() -> Vec<(String, Value)> {
    scan_sources(true)
}

fn scan_sources(only_zcode: bool) -> Vec<(String, Value)> {
    let now = timestamp(SystemTime::now());
    let mut targets = Vec::new();
    let mut logs = Vec::new();
    let mut children = HashSet::new();
    let roots = if only_zcode {
        zcode_directory()
            .map(|dir| ("ZCode", dir.join("db.sqlite")))
            .into_iter()
            .collect()
    } else {
        locations()
    };
    for (agent, root) in roots.iter().cloned() {
        if agent != "Antigravity" {
            if let Some(st) = stamp(&root) {
                let mut name = root.as_os_str().to_os_string();
                name.push("-wal");
                targets.push((agent, root, st, stamp(Path::new(&name)), None));
            }
            continue;
        }
        let Ok(dirs) = fs::read_dir(&root) else {
            continue;
        };
        for item in dirs.take(512).flatten() {
            let Some(id) = item
                .file_name()
                .to_str()
                .filter(|s| valid_id(s))
                .map(str::to_owned)
            else {
                continue;
            };
            antigravity::descendants(&root, &id, &mut children);
            if let Some((file, st)) = antigravity::recent(&root, &id, now) {
                logs.push((agent, file, st, None, Some(id)));
            }
        }
    }
    logs.retain(|s| s.4.as_ref().is_none_or(|id| !children.contains(id)));
    logs.sort_unstable_by_key(|s| std::cmp::Reverse(s.2 .1));
    targets.extend(logs.into_iter().take(12));
    CACHE.with_borrow_mut(|c| {
        if !only_zcode {
            c.retain(|path, _| targets.iter().any(|r| &r.1 == path));
        }
        let mut rows = Vec::new();
        let mut hidden: HashSet<_> = children
            .into_iter()
            .map(|id| format!("antigravity:{id}"))
            .collect();
        for (agent, path, stamp, wal, id) in targets {
            // A WAL frame can be overwritten without growing the file, and
            // Windows can defer the timestamp until the writer closes it.
            if only_zcode
                || !c
                    .get(&path)
                    .is_some_and(|v| v.stamp == stamp && v.wal == wal)
            {
                let mut child_ids = HashSet::new();
                let data = if let Some(id) = id {
                    match transcript_row(&path, timestamp(stamp.1), &id, &mut child_ids) {
                        Some(session) => HashMap::from([(id, session)]),
                        None if !child_ids.is_empty() => HashMap::new(),
                        None => continue,
                    }
                } else {
                    let Some(db) = Db::open(&path) else {
                        continue;
                    };
                    let mut data = database_rows(&db, agent, &mut child_ids);
                    if data.is_empty() && child_ids.is_empty() {
                        continue;
                    }
                    data.retain(|_, v| now.saturating_sub(v.time) <= WEEK);
                    data
                };
                c.insert(
                    path.clone(),
                    Cached {
                        stamp,
                        wal,
                        data,
                        hidden: child_ids,
                    },
                );
            }
            if let Some(db) = c.get(&path) {
                hidden.extend(
                    db.hidden
                        .iter()
                        .map(|id| format!("{}:{id}", source_prefix(agent))),
                );
                let mut entries: Vec<_> = db.data.iter().collect();
                entries.sort_unstable_by_key(|(id, s)| (std::cmp::Reverse(s.time), *id));
                rows.extend(
                    entries
                        .into_iter()
                        .filter_map(|(id, s)| s.row(agent, id, now))
                        .take(12),
                );
            }
        }
        let mut seen = HashSet::new();
        rows.retain(|(id, _)| seen.insert(id.clone()));
        for (key, row) in &mut rows {
            if let Some(id) = key.strip_prefix("antigravity:") {
                let origin = antigravity::unique(&roots, id).map_or("conflict", |v| v.0);
                row["agyOrigin"] = json!(origin);
                row["detail"] = json!("");
                if origin == "conflict" {
                    row["cwd"] = json!("");
                    row["project"] = json!("Antigravity");
                    row["title"] = json!("");
                    row["lastUser"] = json!("");
                    row["status"] = json!("stale");
                    row["summary"] = json!("多个客户端使用同一会话编号，请在原客户端查看。");
                }
            }
        }
        rows.retain(|(key, _)| !hidden.contains(key));
        rows.extend(
            hidden
                .into_iter()
                .map(|id| (id, json!({"hiddenChild":true}))),
        );
        rows
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dotted_zcode_ids_are_opaque_database_keys_only() {
        for id in ["sess_x.y", "session_legacy.594e9b9d"] {
            assert!(valid_db_session(id));
            assert!(!valid_id(id));
        }
        for bad in [
            "..",
            "sess_a..b",
            "session_/x",
            r"sess_x\y",
            "sess_../x",
            "abc.def",
            "session_中文",
            "sess_x.1' ",
        ] {
            assert!(!valid_db_session(bad));
        }
    }

    fn memory(sql: &[&str]) -> Db {
        let db = Db::connect(":memory:", 6).unwrap();
        for statement in sql {
            db.query(statement, |_| {}).unwrap();
        }
        db
    }
    #[test]
    fn zcode_filters_delegated_tasks_but_keeps_regular_forks() {
        let db = memory(&[
            "CREATE TABLE session(id TEXT,parent_id TEXT,task_type TEXT)",
            "INSERT INTO session VALUES('main',NULL,'interactive'),('fork','main','fork'),('worker',NULL,'subagent_child'),
                ('planner','main','workflow_child'),('nested','planner','nested_workflow_child'),('linked',NULL,'interactive')",
            "CREATE TABLE session_task_link(child_session_id TEXT UNIQUE)",
            "INSERT INTO session_task_link VALUES('linked')",
        ]);
        let mut hidden = HashSet::new();
        let rows = database_rows(&db, "ZCode", &mut hidden);
        assert_eq!(rows.len(), 2);
        assert!(rows.contains_key("main") && rows.contains_key("fork"));
        for id in ["worker", "planner", "nested", "linked"] {
            assert!(hidden.contains(id));
        }
    }

    #[test]
    fn antigravity_first_sender_and_later_reports_are_different() {
        let file = env::temp_dir().join(format!("agenthub-delegated-{}.jsonl", std::process::id()));
        let parent = "ec33ebf9-0cba-4100-8142-c61503f6c587";
        let msg = json!({"type":"SYSTEM_MESSAGE","source":"SYSTEM","content":format!("[Message] sender={parent} time=now")});
        let user = json!({"type":"USER_INPUT","source":"USER","content":"root"});
        let done = json!({"type":"PLANNER_RESPONSE","status":"DONE"});
        fs::write(&file, format!("{msg}\n{done}\n")).unwrap();
        assert!(transcript(&file, 1, "child").is_none());
        fs::write(&file, format!("{user}\n{msg}\n{done}\n")).unwrap();
        assert!(transcript(&file, 1, "main").is_some());
        fs::remove_file(&file).unwrap();
    }

    #[test]
    fn zcode_session_filter_totals_and_cost() {
        let db=memory(&[
          "CREATE TABLE session (id TEXT, directory TEXT, time_updated INT, time_archived INT, parent_id TEXT)",
          "INSERT INTO session VALUES ('task','/project',1750000000000,NULL,NULL),('old','/private',1750000000000,75,NULL),('child','/private',1750000000000,NULL,'task')",
          "CREATE TABLE model_usage(session_id TEXT,started_at INT, input_tokens INT,output_tokens INT,computed_total_tokens INT,cost_usd REAL)",
          "INSERT INTO model_usage VALUES('task',1750000000000,10,5,25,0.125), ('task',1750000000000,3,7,0,0.125)",
        ]);
        let rows = database(&db, true);
        assert_eq!(rows.len(), 1);
        let (key, v) = rows["task"].row("ZCode", "task", 1750000001).unwrap();
        assert_eq!(key, "zcode:task");
        assert_eq!(v["tokens"], 35);
        assert_eq!(v["costUsd"], 0.25);
        assert_eq!(v["readonly"], true);
        assert!(rows["task"]
            .row("ZCode", "task", 1750000001 + WEEK)
            .is_none());
    }
    #[test]
    fn opencode_activity_and_privacy() {
        let db = memory(&[
            "CREATE TABLE session(id TEXT,time_updated INT,title TEXT)",
            "INSERT INTO session VALUES('ses_test',1750000000000,'API_KEY=secret')",
            "CREATE TABLE message(session_id TEXT,data TEXT)",
            r#"INSERT INTO message VALUES('ses_test','{"role":"assistant","text":"secret","time":{"completed":1750000001000},"tokens":{"input":44,"output":5,"cache":{"read":9}},"cost":0.25,"finish":"stop"}')"#,
        ]);
        let rows = database(&db, false);
        let (_, v) = rows["ses_test"]
            .row("OpenCode", "ses_test", 1750000003)
            .unwrap();
        assert_eq!(v["tokens"], 58);
        assert_eq!(v["costUsd"], 0.25);
        assert_eq!(v["status"], "done");
        assert!(!v.to_string().contains("secret"));
    }
    #[test]
    fn opencode_v2_wins_over_migrated_records() {
        let db = memory(&[
            "CREATE TABLE session_v2(id TEXT, time_updated INT)",
            "INSERT INTO session_v2 VALUES('ses_same',1750000000000)",
            "CREATE TABLE session_message(session_id TEXT, type TEXT, data TEXT)",
            r#"INSERT INTO session_message VALUES('ses_same','assistant','{"time":{"completed":1750000001000},"tokens":{"total":35},"finish":"stop"}')"#,
            "CREATE TABLE session(id TEXT)",
            "INSERT INTO session VALUES('ses_same')",
            "CREATE TABLE message(session_id TEXT,data TEXT)",
            r#"INSERT INTO message VALUES('ses_same','{"role":"assistant","tokens":{"input":9},"cost":1.25}')"#,
        ]);
        let rows = database(&db, false);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows["ses_same"].tokens, 35);
        assert_eq!(rows["ses_same"].cost, None);
    }
    #[test]
    fn passive_activity_does_not_expire_during_long_thinking() {
        let row = Session {
            status: "running",
            time: 100,
            ..Default::default()
        };
        for provider in ["ZCode", "Antigravity", "OpenCode", "MiMo Code"] {
            for (age, status) in [(301, "running"), (3600, "running"), (86400, "stale")] {
                assert_eq!(
                    row.row(provider, "session-id", 100 + age).unwrap().1["status"],
                    status
                );
            }
        }
    }
    #[test]
    fn antigravity_filters_prompt_and_duplicate_step() {
        let p = env::temp_dir().join(format!("agenthub-transcript-{}.jsonl", std::process::id()));
        let line = json!({"type":"PLANNER_RESPONSE","status":"DONE","step_index":9,"thinking_tokens":1,"input_tokens":12,"cache_read_tokens":8,"output_tokens":5,"content":"secret"});
        fs::write(&p, format!("{line}\n{line}\n")).unwrap();
        let s = transcript(&p, 100, "session-id").unwrap();
        fs::remove_file(&p).unwrap();
        let v = s.row("Antigravity", "session-id", 100).unwrap().1;
        assert_eq!(v["tokens"], 25);
        assert_eq!(v["status"], "done");
        assert!(!v.to_string().contains("secret"));
    }
}
