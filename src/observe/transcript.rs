//! On-demand chat pages. Only the opt-in watcher publishes paths; callers
//! pass a source key, never a filesystem path. The index stores no chat text.
use super::*;
use crate::history::{message, Page, MAX_MESSAGES};
use std::sync::LazyLock;

#[derive(Clone)]
pub(super) struct Segment {
    pub path: PathBuf,
    pub account: Option<u64>,
    // Millisecond event rank, independent of the public seconds field.
    pub updated: u64,
    pub modified: Option<SystemTime>,
}

pub(super) type Index = HashMap<String, Vec<Segment>>;
type Owner = thread::ThreadId;
#[derive(Default)]
struct Catalog {
    owner: Option<thread::Thread>,
    index: Index,
    requested: HashSet<PathBuf>,
    focused: Option<String>,
}
static INDEX: LazyLock<Mutex<Catalog>> = LazyLock::new(Default::default);

pub(super) struct Scope(Owner);
impl Scope {
    pub fn begin(stop: &Receiver<()>) -> Option<Self> {
        // An older watcher may not have started before the user toggled
        // observation off and on again. Do not let it replace the new index.
        let mut index = INDEX.lock().unwrap_or_else(|e| e.into_inner());
        if stopped(stop) {
            return None;
        }
        let owner = thread::current();
        let id = owner.id();
        *index = Catalog {
            owner: Some(owner),
            ..Catalog::default()
        };
        Some(Self(id))
    }

    pub(super) fn requests(&self) -> HashSet<PathBuf> {
        let mut state = INDEX.lock().unwrap_or_else(|e| e.into_inner());
        if state.owner.as_ref().map(thread::Thread::id) == Some(self.0) {
            let mut requested = std::mem::take(&mut state.requested);
            // FSEvents can batch notifications. Keep just the newest known
            // segment of the visible conversation hot while it stays open.
            if let Some(segment) = state.focused.as_ref()
                .and_then(|key| state.index.get(key))
                .and_then(|parts| parts.iter().max_by_key(|s| (s.updated, s.modified, &s.path)))
            {
                requested.insert(segment.path.clone());
            }
            requested
        } else {
            HashSet::new()
        }
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        let mut index = INDEX.lock().unwrap_or_else(|e| e.into_inner());
        if index.owner.as_ref().map(thread::Thread::id) == Some(self.0) {
            *index = Default::default();
        }
    }
}
pub(super) fn publish(next: Index) {
    let mut index = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    if index.owner.as_ref().map(thread::Thread::id) == Some(thread::current().id()) {
        index.index = next;
    }
}

pub(crate) fn focus_thread(key: Option<&str>) {
    let mut catalog = INDEX.lock().unwrap_or_else(|e| e.into_inner());
    catalog.focused = key.filter(|s| s.starts_with("codex:")).map(str::to_owned);
    if let Some(owner) = &catalog.owner {
        owner.unpark();
    }
}

/// Request a short follow-up on known log segments only. The observer owns
/// all I/O. Never accept a path from a client or block a caller on a scan.
pub(crate) fn refresh_thread(key: &str) {
    let owner = {
        let mut catalog = INDEX.lock().unwrap_or_else(|e| e.into_inner());
        let Catalog {
            owner,
            index,
            requested,
            ..
        } = &mut *catalog;
        let Some(segments) = index.get(key) else {
            return;
        };
        let before = requested.len();
        for segment in segments {
            if requested.len() >= MAX_FILES {
                break;
            }
            requested.insert(segment.path.clone());
        }
        if before == requested.len() {
            return;
        }
        owner.clone()
    };
    if let Some(owner) = owner {
        owner.unpark();
    }
}

pub(crate) fn history(key: &str, limit: usize) -> Option<Page> {
    let (kind, id) = key.split_once(':')?;
    if !identity::uuid(id) {
        return None;
    }
    let source = match kind {
        "codex" => Source::Codex,
        "claude" => Source::Claude,
        _ => return None,
    };
    let segments = INDEX
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .index
        .get(key)?
        .clone();
    let (_, root) = roots().into_iter().find(|(s, _)| *s == source)?;
    read(&root, source, id, segments, limit)
}

const CHUNK: u64 = 256 * 1024;
const MAX_BYTES: u64 = 12 * 1024 * 1024;

fn open(root: &Path, source: Source, path: &Path) -> Option<File> {
    if !valid_directory(root) {
        return None;
    }
    valid_file(source, root, path)?;
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = opts.open(path).ok()?;
    let md = file.metadata().ok()?;
    if !md.is_file() || !valid_directory(root) {
        return None;
    }
    valid_file(source, root, path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let current = plain(path)?;
        if current.dev() != md.dev() || current.ino() != md.ino() {
            return None;
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    Some(file)
}

// A segment must independently match the selected thread. Claude carries its
// identity on each message; Codex stores it in a sometimes large first record.
fn body_start(file: &mut File, source: Source, id: &str, account: Option<u64>) -> Option<u64> {
    if source == Source::Claude {
        return Some(0);
    }
    let mut head = Vec::new();
    BufReader::new(file.by_ref().take(MAX_HEADER as u64))
        .read_until(b'\n', &mut head)
        .ok()?;
    if !head.ends_with(b"\n") {
        return None;
    }
    let value: Value =
        serde_json::from_slice(head.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&head)).ok()?;
    let p = &value["payload"];
    let mut ids = ["id", "thread_id", "session_id"]
        .into_iter()
        .filter_map(|k| p[k].as_str())
        .filter(|s| identity::uuid(s))
        .peekable();
    if value["type"] != "session_meta"
        || children::codex(p)
        || ids.peek().is_none()
        || !ids.all(|s| s.eq_ignore_ascii_case(id))
        || p["creator_account_id"].as_str().map(|s| hash(&s)) != account
    {
        return None;
    }
    Some(head.len() as u64)
}

// The desktop's work interval ends when the final answer starts streaming.
// A question or commentary item can precede it by many minutes. Read only
// the provider's item timing, never infer it from the message text or mtime.
pub(super) fn final_answer_ms(payload: &Value) -> Option<u64> {
    let item = &payload["item"];
    if !matches!(
        payload["type"].as_str(),
        Some("item_completed" | "item_started")
    ) || item["type"] != "AgentMessage"
        || item["phase"] != "final_answer"
        || item["delivery"] == "async"
        || item["questions"].as_array().is_some_and(|q| !q.is_empty())
    {
        return None;
    }
    let start = payload["started_at_ms"].as_u64()?;
    let end = payload["completed_at_ms"].as_u64().filter(|&t| t > 0);
    (start > 0 && end.is_none_or(|end| start <= end)).then_some(start)
}

/// All inputs are milliseconds. Codex's started_at/completed_at turn fields
/// have whole-second precision, while item start times retain milliseconds.
/// Preserve the full-turn fallback for older logs without final item timing.
pub(crate) fn codex_work_seconds(
    start_ms: Option<u64>,
    final_ms: Option<u64>,
    end_ms: Option<u64>,
    duration_ms: Option<u64>,
) -> Option<u64> {
    let reported = duration_ms.filter(|&ms| ms > 0 && ms <= i64::MAX as u64);
    if let (Some(start), Some(answer)) = (start_ms, final_ms) {
        let limit = end_ms.or_else(|| start.checked_add(reported?));
        let in_turn = limit.is_none_or(|end| answer / 1000 <= end / 1000);
        if in_turn && answer > start && answer < 253_402_300_800_000 {
            return Some(((answer - start) / 1000).max(1));
        }
    }
    record::duration_seconds(reported.or_else(|| end_ms?.checked_sub(start_ms?))?)
}

// Rollouts are read backwards. Only attach counters after seeing both
// boundaries of the same successful turn, and only to its final public reply.
// Never pass tool names, arguments, results or reasoning to the renderer.
#[derive(Default)]
struct Work {
    reply: Option<usize>,
    duration_ms: Option<u64>,
    final_ms: Option<u64>,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    calls: HashSet<u64>,
    commands: usize,
    searches: usize,
}

impl Work {
    fn record(&mut self, p: &Value) {
        let counter = match p["type"].as_str() {
            Some("function_call")
                if matches!(
                    p["name"].as_str(),
                    Some("exec_command" | "shell" | "shell_command" | "local_shell")
                ) =>
            {
                &mut self.commands
            }
            Some("local_shell_call") => &mut self.commands,
            Some("web_search_call") if p["action"]["type"] == "search" => &mut self.searches,
            _ if crate::codex::activity::search_item(p) && p["action"]["type"] == "search" =>
                &mut self.searches,
            _ => return,
        };
        if let Some(id) = p["call_id"]
            .as_str()
            .or_else(|| p["id"].as_str())
            .filter(|s| !s.is_empty())
        {
            if !self.calls.insert(hash(&id)) {
                return;
            }
        }
        *counter += 1;
    }

    fn finish(self, items: &mut [Value], start: &Value) {
        let Some(reply) = self.reply.and_then(|i| items.get_mut(i)) else {
            return;
        };
        let begin = self
            .start_ms
            .or_else(|| record::turn_time_ms(&start["payload"]["started_at"], &start["timestamp"]));
        if let Some(seconds) =
            codex_work_seconds(begin, self.final_ms, self.end_ms, self.duration_ms)
        {
            reply["workSeconds"] = seconds.into();
        }
        let mut summary = Vec::new();
        if self.commands > 0 {
            summary.push(format!("执行了 {} 条命令", self.commands));
        }
        if self.searches > 0 {
            summary.push(format!("搜索了 {} 次网页", self.searches));
        }
        if !summary.is_empty() {
            reply["workSummary"] = summary.join("，").into();
        }
    }
}

#[derive(Default)]
struct Chat {
    work: Option<Work>,
    items: Vec<Value>,
    seen: HashSet<u64>,
    turn: Option<u64>,
    occurrences: HashMap<u64, usize>,
    previous: Option<(u64, u8)>,
    checkpoint: Option<u64>,
    partial: bool,
}

impl Chat {
    fn add(&mut self, source: Source, id: &str, line: &[u8]) {
        if line.len() > MAX_LINE || line.is_empty() {
            return;
        }
        let Ok(v) =
            serde_json::from_slice::<Value>(line.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(line))
        else {
            return;
        };
        let p = &v["payload"];
        if source == Source::Claude {
            if !v["sessionId"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(id))
            {
                return;
            }
        } else {
            if p["thread_id"]
                .as_str()
                .is_some_and(|s| !s.eq_ignore_ascii_case(id))
            {
                return;
            }
            if v["type"] == "compacted" {
                self.checkpoint = preview::checkpoint(&v);
                return;
            }
            if preview::generated(&v) {
                self.checkpoint = None;
                return;
            }
            let turn_id = || {
                p["turn_id"]
                    .as_str()
                    .filter(|id| identity::uuid(id))
                    .map(|id| hash(&id.to_ascii_lowercase()))
            };
            if p["turn_id"].is_string() && self.turn != turn_id() {
                self.work = None;
            }
            if v["type"] == "response_item" {
                if let Some(work) = &mut self.work {
                    work.record(p);
                }
            }
            if v["type"] == "event_msg" {
                match p["type"].as_str() {
                    Some("item_completed" | "item_started") => {
                        if let Some(work) = &mut self.work {
                            if p["type"] == "item_completed" && crate::codex::activity::search_item(&p["item"]) {
                                work.record(&p["item"]);
                            }
                            if self.turn == turn_id() && work.final_ms.is_none() {
                                work.final_ms = final_answer_ms(p);
                            }
                        }
                        return self.add_visible(source, &v);
                    }
                    Some("task_started" | "turn_started") => {
                        if let Some(work) = self.work.take() {
                            if self.turn == turn_id() {
                                work.finish(&mut self.items, &v);
                            }
                        }
                        self.turn = None;
                    }
                    Some("task_complete" | "turn_complete" | "turn_completed") => {
                        self.turn = turn_id();
                        self.work = self
                            .turn
                            .filter(|_| {
                                matches!(p["status"].as_str(), None | Some("completed" | "success"))
                            })
                            .map(|_| Work {
                                duration_ms: p["duration_ms"].as_u64(),
                                start_ms: record::turn_time_ms(&p["started_at"], &Value::Null),
                                end_ms: record::turn_time_ms(&p["completed_at"], &v["timestamp"]),
                                ..Work::default()
                            });
                    }
                    Some(
                        "turn_aborted" | "turn_failed" | "task_failed" | "error" | "turn_cancelled"
                        | "task_cancelled" | "turn_canceled" | "task_canceled",
                    ) => {
                        self.work = None;
                        return;
                    }
                    _ => return self.add_visible(source, &v),
                }
                self.occurrences.clear();
                self.previous = None;
                self.checkpoint = None;
                return;
            }
        }
        self.add_visible(source, &v);
    }
    fn add_visible(&mut self, source: Source, v: &Value) {
        let p = &v["payload"];
        let Some((role, text)) = preview::visible(source, v) else {
            return;
        };
        if let Some(id) = self.checkpoint.take() {
            if role == preview::Role::Assistant
                && v["type"] == "response_item"
                && id == hash(&text.trim())
            {
                return;
            }
        }
        let role = match role {
            preview::Role::User => "user",
            preview::Role::Assistant => "assistant",
        };
        let at = v["timestamp"]
            .as_str()
            .and_then(crate::usage::event_time)
            .unwrap_or_default();
        // Windows can represent the same input with CRLF in one projection
        // and LF in another. Compare unredacted content before masking.
        let fingerprint = if text.contains('\r') {
            hash(&(role, text.trim().replace("\r\n", "\n").as_str()))
        } else {
            hash(&(role, text.trim()))
        };
        if source == Source::Codex {
            // Each message may appear once per projection. Seeing the same
            // projection again starts a distinct message, even for "继续".
            let projection = match p["type"].as_str() {
                Some("message") => 1,
                Some("item_completed") => 2,
                _ => 4,
            };
            if let Some((fp, kinds)) = &mut self.previous {
                if *fp == fingerprint && *kinds & projection == 0 {
                    *kinds |= projection;
                    return;
                }
            }
            self.previous = Some((fingerprint, projection));
            if let Some(turn) = self.turn {
                // A newer rollout segment can replay complete earlier turns
                // with different timestamps. Preserve repeated text *within*
                // each turn by counting occurrences, not just distinct bodies.
                let ordinal = self.occurrences.entry(fingerprint).or_default();
                *ordinal += 1;
                if !self.seen.insert(hash(&(turn, fingerprint, *ordinal))) {
                    return;
                }
            }
        }
        // Claude can revise the same UUID as it streams. Distinct UUIDs
        // with the same content are independent messages.
        let key = match source {
            Source::Claude => v["uuid"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|uid| hash(&(role, uid)))
                .or_else(|| {
                    v["message"]["id"]
                        .as_str()
                        .map(|uid| hash(&(fingerprint, uid)))
                }),
            Source::Codex => p["item"]["id"]
                .as_str()
                .or_else(|| p["id"].as_str())
                .filter(|s| !s.is_empty())
                .map(|uid| hash(&(fingerprint, uid))),
        }
        .or_else(|| {
            if self.turn.is_some() {
                return None;
            }
            v["timestamp"].as_str().map(|at| {
                let group = hash(&(fingerprint, at));
                if source != Source::Codex {
                    return group;
                }
                // Before task_complete, the reverse reader has no turn ID.
                // Even an exact timestamp is not a message ID. Match copies
                // across segments by occurrence, never within this segment.
                let ordinal = self.occurrences.entry(group).or_default();
                *ordinal += 1;
                hash(&(group, *ordinal))
            })
        });
        if key.is_some_and(|k| !self.seen.insert(k)) {
            return;
        }
        if let Some(row) = message(role, &text, at) {
            if let Some(work) = &mut self.work {
                if role == "assistant" {
                    work.reply.get_or_insert(self.items.len());
                }
            }
            self.items.push(row);
        }
    }
    // Scan line endings backwards. The prefix overlap means an incomplete
    // split at a chunk boundary never yields a partial UTF-8/JSON message.
    fn append(
        &mut self,
        mut file: File,
        source: Source,
        id: &str,
        start: u64,
        limit: usize,
        budget: &mut u64,
    ) -> io::Result<()> {
        self.turn = None;
        self.work = None;
        self.occurrences.clear();
        self.previous = None;
        self.checkpoint = None;
        let mut end = file.metadata()?.len();
        while end > start && self.items.len() <= limit && *budget > 0 {
            let bytes = (end - start).min(CHUNK).min(*budget);
            let split = end - bytes;
            let begin = split.saturating_sub(MAX_LINE as u64).max(start);
            *budget -= bytes;
            let mut data = vec![0u8; (end - begin) as usize];
            file.seek(SeekFrom::Start(begin))?;
            file.read_exact(&mut data)?;
            let mut pos = data.len();
            for line in data.split_inclusive(|b| *b == b'\n').rev() {
                if pos as u64 + begin <= split {
                    break;
                }
                pos -= line.len();
                if (pos != 0 || begin == start) && line.ends_with(b"\n") {
                    self.add(source, id, line);
                    if self.items.len() > limit {
                        break;
                    }
                }
            }
            end = split;
        }
        if end > start {
            self.partial = true;
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn work_time_uses_recorded_turn_boundaries_and_ignores_invalid_ranges() {
    let id = "5d73e780-2b40-4619-bbe4-bb2a0039bc54";
    for (end, want) in [
        ("2026-12-23T08:52:00.210Z", Some(120)),
        ("2026-12-23T08:49:00Z", None),
        ("", None),
    ] {
        let mut chat = Chat::default();
        for item in [
            serde_json::json!({"type":"event_msg","timestamp":end,"payload":{"type":"task_complete","turn_id":id}}),
            serde_json::json!({"type":"event_msg","payload":{"type":"agent_message","message":"done"}}),
            serde_json::json!({"type":"event_msg","timestamp":"2026-12-23T08:50:00Z","payload":{"type":"task_started","turn_id":id}}),
        ] {
            chat.add(Source::Codex, id, item.to_string().as_bytes());
        }
        assert_eq!(chat.items[0]["workSeconds"].as_u64(), want);
    }
}

#[cfg(test)]
#[test]
fn only_complete_turns_have_public_work_metadata() {
    let mut chat = Chat::default();
    let id = "5d73e780-2b40-4619-bbe4-bb2a0039bc54";
    for (turn, body, status, start) in [
        (id, "final", "completed", id),
        (id, "final", "completed", id), // replay
        (id, "error", "failed", id),
        (id, "partial", "completed", "other"),
    ] {
        for item in [
            serde_json::json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":turn,"status":status,"duration_ms":88980}}),
            serde_json::json!({"type":"event_msg","payload":{"type":"agent_message","message":body}}),
            serde_json::json!({"type":"response_item","payload":{"type":"function_call","call_id":"a","name":"exec_command","arguments":"secret"}}),
            serde_json::json!({"type":"response_item","payload":{"type":"function_call","call_id":"a","name":"exec_command"}}),
            serde_json::json!({"type":"response_item","payload":{"type":"web_search_call","action":{"type":"search","query":"secret"}}}),
            serde_json::json!({"type":"response_item","payload":{"type":"web_search_call","action":{"type":"open_page"}}}),
            serde_json::json!({"type":"event_msg","payload":{"type":"task_started","turn_id":start}}),
        ] {
            chat.add(Source::Codex, id, item.to_string().as_bytes());
        }
    }
    assert_eq!(chat.items.len(), 3);
    assert_eq!(
        chat.items[0]["workSummary"],
        "执行了 1 条命令，搜索了 1 次网页"
    );
    assert_eq!(chat.items[0]["workSeconds"], 89);
    for row in &chat.items[1..] {
        assert!(row.get("workSeconds").is_none() && row.get("workSummary").is_none());
    }
    assert!(!format!("{:?}", chat.items).contains("secret"));
}

#[cfg(test)]
#[test]
fn same_timestamp_does_not_collapse_identical_inputs_in_a_live_turn() {
    let mut chat = Chat::default();
    let input = br#"{"timestamp":"2026-12-23T08:50:00Z","type":"event_msg","payload":{"type":"user_message","message":"again"}}"#;
    for _ in 0..2 {
        chat.occurrences.clear();
        chat.previous = None;
        chat.add(Source::Codex, "a", input);
        chat.add(Source::Codex, "a", input);
        assert_eq!(chat.items.len(), 2);
    }
}

fn read(
    root: &Path,
    source: Source,
    id: &str,
    mut segments: Vec<Segment>,
    limit: usize,
) -> Option<Page> {
    let limit = limit.clamp(1, MAX_MESSAGES);
    segments
        .sort_by(|a, b| (b.updated, b.modified, &b.path).cmp(&(a.updated, a.modified, &a.path)));
    let first = segments.first()?;
    let account = first.account;
    let matches = |s: &Segment| {
        identity::log_id(source, &s.path).is_some_and(|named| named.eq_ignore_ascii_case(id))
            && s.account == account
    };
    if !matches(first) {
        return None;
    }
    let mut chat = Chat::default();
    let mut budget = MAX_BYTES;
    for (i, segment) in segments.iter().filter(|s| matches(s)).enumerate() {
        if i >= 12 || budget == 0 {
            chat.partial = true;
            break;
        }
        let mut file = open(root, source, &segment.path)?;
        let Some(start) = body_start(&mut file, source, id, account) else {
            if i == 0 {
                return None;
            }
            chat.partial = true;
            continue;
        };
        chat.append(file, source, id, start, limit, &mut budget)
            .ok()?;
        if chat.items.len() > limit {
            break;
        }
    }
    let more = chat.items.len() > limit && limit < MAX_MESSAGES;
    let hint = if more {
        ""
    } else if chat.partial || chat.items.len() > limit {
        "已显示近期可读消息，较早记录请在原客户端查看。"
    } else if chat.items.is_empty() {
        "当前记录中没有可显示的用户或助手消息。"
    } else {
        ""
    };
    chat.items.truncate(limit);
    chat.items.reverse();
    Some(Page {
        messages: chat.items,
        more,
        hint: hint.into(),
    })
}

#[cfg(test)]
#[path = "transcript/tests.rs"]
mod tests;
