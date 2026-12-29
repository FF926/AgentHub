//! Pure presentation policy. No OS handles or assumptions about provider order.
use serde_json::{json, Value};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub id: String,
    pub request: String,
}

// A navigation capability never authorizes a reply. Bind the HUD hit to
// both the displayed request and the core's independently verified route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeLink {
    pub key: Target,
    native: String,
}

pub fn native_link(row: &Value) -> Option<NativeLink> {
    (row["canOpen"] == true
        && !s(row, "id").is_empty()
        && !s(row, "nativeKey").is_empty()
        && row["nativeOpen"] != "pending")
        .then(|| NativeLink {
            key: target(row),
            native: s(row, "nativeKey").into(),
        })
}

pub fn navigation_request(snapshot: &Value, link: &NativeLink) -> Option<Value> {
    let row = resolve(snapshot, &link.key)?;
    if snapshot["demo"] == true || native_link(row).as_ref() != Some(link) {
        return None;
    }
    Some(json!({"op":"openOriginal","id":link.key.id,"nativeKey":link.native}))
}

// The badge, tray icon and companion must agree about the next
// conversation. A passive observation must not eclipse a real unread reply.
pub fn inbox_target(snapshot: &Value, alerts: &Alerts) -> Option<Target> {
    sessions(snapshot)
        .iter()
        .filter(|t| waiting_notice(t))
        .min_by_key(|t| queue_key(t))
        .map(target)
        .or_else(|| alerts.latest_unread(snapshot))
}

// A notification can carry a deep link to a completed task or to a native
// prompt we cannot answer locally. Keep answerable prompts in the HUD.
pub fn notification_link(
    snapshot: &Value,
    key: &Target,
    link: Option<&NativeLink>,
) -> Option<NativeLink> {
    let link = link.filter(|l| &l.key == key)?;
    let row = resolve(snapshot, key)?;
    if (row["status"] == "done" || (row["nativePending"] == true && pending(row)))
        && !actionable(row)
        && navigation_request(snapshot, link).is_some()
    {
        Some(link.clone())
    } else {
        None
    }
}

pub const PROMPT_DELAY: Duration = Duration::from_millis(360);

/// The guard belongs to the displayed nonce, independently of the server's
/// expiry. A timer can wake the UI but can never authorize a stale command.
#[derive(Default)]
pub struct PromptGate {
    current: Option<(Target, Instant)>,
}

impl PromptGate {
    pub fn show(&mut self, key: Option<&Target>, now: Instant) {
        if self.current.as_ref().map(|(k, _)| k) != key {
            self.current = key.map(|k| (k.clone(), now));
        }
    }

    pub fn remaining(&self, key: &Target, now: Instant) -> Option<Duration> {
        let (current, since) = self.current.as_ref()?;
        (current == key).then(|| PROMPT_DELAY.saturating_sub(now.saturating_duration_since(*since)))
    }

    pub fn ready(&self, key: &Target, now: Instant) -> bool {
        self.remaining(key, now) == Some(Duration::ZERO)
    }
}

pub fn s<'a>(t: &'a Value, key: &str) -> &'a str {
    t[key].as_str().unwrap_or("")
}
pub fn n(t: &Value, key: &str) -> u64 {
    t[key].as_u64().unwrap_or(0)
}
pub fn sessions(snapshot: &Value) -> &[Value] {
    snapshot["sessions"].as_array().map_or(&[], Vec::as_slice)
}
pub fn choices(t: &Value) -> Vec<&str> {
    t["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}
pub fn target(t: &Value) -> Target {
    Target {
        id: s(t, "id").into(),
        request: s(t, "request").into(),
    }
}
pub fn resolve<'a>(snapshot: &'a Value, key: &Target) -> Option<&'a Value> {
    sessions(snapshot)
        .iter()
        .find(|t| s(t, "id") == key.id && s(t, "request") == key.request)
}
pub fn pending(t: &Value) -> bool {
    matches!(s(t, "status"), "question" | "approval")
}
// Only use the core's sanitized activity. Tool arguments, draft text and
// transcript excerpts are not safe substitutes for an absent signal.
pub fn live_activity(t: &Value) -> Option<&str> {
    let text = s(t, "liveActivity").trim();
    if t["agent"] != "Codex" || text.is_empty() || pending(t) { return None; }
    // The previous turn can still be marked done while the new send is
    // verified or queued. That is a transport hint, not a running turn.
    (t["status"] == "running" || t["delivery"] == "pending"
        || matches!(s(t, "relay"), "verifying" | "sending" | "delivered")
        || (t["readonly"] == true && text == "正在核对原会话"))
        .then_some(text)
}

#[test]
fn codex_activity_requires_a_live_turn_or_send() {
    let mut t = json!({"agent":"Codex","status":"running","summary":"private details"});
    assert_eq!(live_activity(&t), None);
    t["liveActivity"] = json!("正在搜索网页 · Rust");
    assert_eq!(live_activity(&t), Some("正在搜索网页 · Rust"));
    t["status"] = json!("done");
    assert_eq!(live_activity(&t), None);
    t["relay"] = json!("verifying");
    t["liveActivity"] = json!("正在核对原会话");
    assert_eq!(live_activity(&t), Some("正在核对原会话"));
    t["relay"] = json!("delivered");
    t["liveActivity"] = json!("已排队，等待原会话开始");
    assert_eq!(live_activity(&t), Some("已排队，等待原会话开始"));
    t["relay"] = Value::Null;
    t["delivery"] = json!("pending");
    t["liveActivity"] = json!("正在发送消息");
    assert_eq!(live_activity(&t), Some("正在发送消息"));
    for status in ["question", "approval"] {
        t["status"] = json!(status);
        assert_eq!(live_activity(&t), None);
    }
}

pub fn can_write(t: &Value) -> bool {
    t["readonly"] == false && !s(t, "request").is_empty() && !s(t, "id").is_empty()
}
fn agy_route(t: &Value) -> bool {
    matches!(
        s(t, "relay"),
        "agyCheck" | "agyChecking" | "agyResume" | "agyUnsupported"
    )
}
pub fn external_agy(t: &Value) -> bool {
    s(t, "agent") == "Antigravity" && !pending(t) && agy_route(t)
}

// Managed CLI sessions use other relays. An observed desktop row stays a
// draft until the original host identifies that exact thread as writable.
pub fn desktop_source(t: &Value) -> bool {
    !pending(t)
        && match s(t, "agent") {
            "Antigravity" if t["agyOrigin"] == "app" => {
                s(t, "sourceId").starts_with("antigravity:")
            }
            "ZCode" => s(t, "sourceId").starts_with("zcode:"),
            _ => false,
        }
}
pub fn desktop_target(t: &Value) -> bool {
    let id = s(t, "sessionId");
    desktop_source(t)
        && !id.is_empty()
        && t["relay"] == "desktop"
        && t["verified"] == true
        && s(t, "sourceId")
            .split_once(':')
            .is_some_and(|(_, src)| src == id)
}

// Both integrations can drop while text is being composed. Retain a
// copyable local draft in the detail view when their transport goes away.
pub fn local_composer(t: &Value) -> bool {
    external_agy(t)
        || (desktop_source(t)
            && t["agent"] == "ZCode"
            && t["readonly"] == true
            && !matches!(s(t, "relay"), "desktop" | "zPending"))
}

pub fn can_edit(t: &Value) -> bool {
    if t["delivery"] == "pending" {
        return false;
    }
    if t["relay"] == "zPending" { return false; }
    if t["relay"] == "zHook" {
        let sid = s(t, "sessionId");
        return t["agent"] == "ZCode" && t["status"] == "running"
            && can_write(t) && t["verified"] == true && t["canReply"] == true && t["canText"] == true
            && !s(t, "cwd").is_empty() && !sid.is_empty()
            && s(t, "sourceId").strip_prefix("zcode:") == Some(sid);
    }
    if t["relay"] == "desktop" {
        return desktop_target(t)
            && can_write(t)
            && t["canReply"] == true
            && t["canText"] == true
            && (matches!(s(t, "status"), "done" | "running" | "error")
                || (t["status"] == "stale"
                    && t["agyOrigin"] == "app"
                    && t["agent"] == "Antigravity"));
    }
    if agy_route(t) {
        return external_agy(t)
            && t["status"] == "done"
            && can_write(t)
            && t["canReply"] == true
            && t["verified"] == true
            && s(t, "relay") == "agyResume"
            && s(t, "agyOrigin") == "cli"
            && !s(t, "cwd").is_empty();
    }
    can_write(t)
        && match s(t, "status") {
            "question" => t["canText"] == true,
            "done" | "running" => {
                t["canReply"] == true
                    && match s(t, "relay") {
                        "queued" | "sending" | "verify" | "verifying" => false,
                        "enqueue" => t["verified"] == true && t["agent"] == "Codex",
                        "delivered" => t["verified"] == true && t["agent"] == "Codex"
                            && t["canText"] == true && !s(t, "verifiedTurn").is_empty(),
                        _ => true,
                    }
            }
            _ => false,
        }
}
// Capability to write into a local draft is distinct from permission to transmit.
pub fn can_draft(t: &Value) -> bool {
    if t["delivery"] == "pending" {
        return false;
    }
    local_composer(t)
        || can_edit(t)
        || (s(t, "agent") == "Codex" && matches!(s(t, "relay"), "verify" | "verifying"))
}

pub fn verify_command(t: &Value) -> Option<Value> {
    if external_agy(t)
        && t["relay"] == "agyCheck"
        && t["agyOrigin"] == "cli"
        && t["status"] == "done"
        && !s(t, "id").is_empty()
        && !s(t, "request").is_empty()
    {
        return Some(json!({"op":"checkAgy","id":t["id"],"request":t["request"]}));
    }
    if s(t, "agent") != "Codex"
        || !matches!(s(t, "relay"), "verify" | "resume" | "queue")
        || s(t, "request").is_empty()
        || s(t, "id").is_empty()
        || t["verified"] == true
    {
        return None;
    }
    Some(json!({"op":"verifyThread","id":t["id"],"request":t["request"]}))
}

// An observed thread may get a fresh request nonce between verification and
// its reply. Transfer *only* the draft, never a previous send/approval.
pub fn follows_thread(a: &Value, b: &Value) -> bool {
    if desktop_source(a) || desktop_source(b) {
        return desktop_source(a)
            && desktop_source(b)
            && ["id", "agent", "sourceId"]
                .iter()
                .all(|k| !s(a, k).is_empty() && s(a, k) == s(b, k))
            && (s(a, "cwd").is_empty() || s(a, "cwd") == s(b, "cwd"))
            && (s(a, "sessionId").is_empty()
                || s(b, "sessionId").is_empty()
                || s(a, "sessionId") == s(b, "sessionId"));
    }
    if external_agy(a) || external_agy(b) {
        // An ACP lookup can supply a missing directory. An existing one
        // changing is a different binding and must never inherit a draft.
        return external_agy(a)
            && external_agy(b)
            && ["id", "sourceId", "agyOrigin"]
                .iter()
                .all(|k| !s(a, k).is_empty() && s(a, k) == s(b, k))
            && (s(a, "cwd").is_empty() || s(a, "cwd") == s(b, "cwd"));
    }
    let eligible = |t: &Value| {
        matches!(
            s(t, "relay"),
            "verify" | "verifying" | "enqueue" | "queue" | "resume" | "sending" | "delivered"
        )
    };
    fn turn(t: &Value) -> &str {
        ["verifiedTurn", "turnId"]
            .into_iter()
            .map(|key| s(t, key))
            .find(|id| !id.is_empty())
            .unwrap_or("")
    }
    let (old_turn, new_turn) = (turn(a), turn(b));
    // A submission may race the log watcher. If a new turn appears before
    // the receipt, never present the previous text as a new, sendable draft.
    let same_turn = old_turn.is_empty() || new_turn.is_empty() || old_turn == new_turn;
    let awaiting_receipt = s(a, "relay") == "sending";
    eligible(a)
        && eligible(b)
        && same_turn
        && (!awaiting_receipt || matches!(s(b, "relay"), "verify" | "delivered" | "sending"))
        && !pending(a)
        && !pending(b)
        && ["id", "agent", "sourceId", "cwd"]
            .iter()
            .all(|key| !s(a, key).is_empty() && s(a, key) == s(b, key))
}

// The transcript can follow a turn change. A checked send still uses the
// narrower follows_thread() above and never inherits another turn's token.
pub fn next_chat<'a>(old: &Value, snapshot: &'a Value) -> Option<&'a Value> {
    if pending(old) || s(old, "id").is_empty() {
        return None;
    }
    let mut candidates = sessions(snapshot).iter().filter(|row| {
        if old["agent"] == "Codex" && old["id"] != row["id"] {
            return !pending(row)
                && !s(row, "id").is_empty()
                && s(old, "sourceId").strip_prefix("codex:") == Some(s(old, "sessionId"))
                && ["agent", "sourceId", "sessionId", "cwd"].iter().all(|k| {
                    !s(old, k).is_empty() && old[*k] == row[*k]
                });
        }
        !pending(row)
            && same_notice_thread(old, row)
            && (old["cwd"] == row["cwd"] || follows_thread(old, row))
            && (old["id"] == row["id"]
                || (!s(old, "sourceId").is_empty() && !s(old, "cwd").is_empty()))
    });
    let row = candidates.next()?;
    candidates.next().is_none().then_some(row)
}

// Native edit and RichEdit children each own their mouse events. Sample from
// the existing outside-click timer so leaving a child also starts the delay.
#[derive(Default)]
pub struct ReplyExit {
    entered: bool,
    outside_since: Option<Instant>,
}

impl ReplyExit {
    pub fn observe(&mut self, now: Instant, inside: bool, busy: bool, delay: u32) -> bool {
        self.entered |= inside;
        if inside || busy || !self.entered {
            self.outside_since = None;
            return false;
        }
        let start = self.outside_since.get_or_insert(now);
        now.saturating_duration_since(*start) >= Duration::from_millis(u64::from(delay))
    }
}

// A keypress can arrive while an observed thread is being checked. Keep
// a single short-lived intent, tied to the row and editor that created it.
// A new question, a different turn or even one edit invalidates the intent.
pub struct CheckedSend {
    pub key: Target,
    pub text: String,
    pub edit: u64,
    started: Instant,
    source: String,
    cwd: String,
    turn: String,
}

impl CheckedSend {
    pub fn new(row: &Value, text: String, edit: u64) -> Option<Self> {
        if text.trim().is_empty() || pending(row)
            || s(row, "request").is_empty() || s(row, "id").is_empty()
            || s(row, "sourceId").is_empty()
            || !(row["agent"] == "Codex" && row["verified"] != true
                    && matches!(s(row, "relay"), "verify" | "verifying" | "queue" | "resume")
                || external_agy(row) && row["agyOrigin"] == "cli"
                    && matches!(s(row, "relay"), "agyCheck" | "agyChecking"))
        {
            return None;
        }
        Some(Self {
            key: target(row), text, edit, started: Instant::now(),
            source: s(row, "sourceId").to_owned(), cwd: s(row, "cwd").to_owned(),
            turn: s(row, "turnId").to_owned(),
        })
    }

    pub fn matches(&self, previous: &Value, row: &Value, text: &str, edit: u64) -> bool {
        self.started.elapsed() < Duration::from_secs(20)
            && self.text == text && self.edit == edit
            && self.key == target(previous) && follows_thread(previous, row)
            && self.source == s(row, "sourceId")
            && (self.cwd.is_empty() || self.cwd == s(row, "cwd"))
            && (self.turn.is_empty() || self.turn == s(row, "turnId")
                || self.turn == s(row, "verifiedTurn"))
    }

    pub fn command(&self, row: &Value) -> Option<Value> {
        if row["verified"] != true || !s(row, "verifyError").is_empty() || pending(row)
            || self.source != s(row, "sourceId") || self.key.id != s(row, "id")
            || !matches!(s(row, "status"), "running" | "done")
        { return None; }
        let verified = match s(row, "agent") {
            "Codex" => matches!(s(row, "relay"), "enqueue" | "queue" | "resume")
                && !s(row, "verifiedTurn").is_empty()
                && (self.turn.is_empty() || self.turn == s(row, "verifiedTurn"))
                && self.source.strip_prefix("codex:") == Some(s(row, "sessionId")),
            "Antigravity" => external_agy(row) && row["relay"] == "agyResume",
            _ => false,
        };
        if !verified { return None; }
        submitted(row, &self.text)
    }
}

pub fn project_agent(t: &Value) -> Option<&'static str> {
    if (s(t, "cwd").is_empty() && !external_agy(t))
        || pending(t)
        || matches!(s(t, "relay"), "sending" | "queued" | "delivered")
    {
        return None;
    }
    AGENTS.into_iter().find(|&name| s(t, "agent") == name)
}

fn desktop_online(snapshot: &Value, name: &str) -> bool {
    match name {
        "ZCode" => snapshot["desktop"]["zcodeConnected"] == true,
        "Antigravity" => snapshot["desktop"]["agyConnected"] == true,
        _ => false,
    }
}

// Keep the underlying sessions intact for draft reconciliation and operations.
// A stale record, installed executable or cached billing sample isn't a channel.
pub fn visible_session(snapshot: &Value, row: &Value) -> bool {
    if snapshot["demo"] == true || pending(row)
        || row["delivery"] == "pending"
    {
        return true;
    }
    if row["status"] == "stale" {
        return false;
    }
    if row["liveHook"] == true || row["delivery"] == "handedOff"
        || (matches!(s(row, "relay"), "desktop" | "zHook") && row["verified"] == true) {
        return true;
    }
    // A fresh ZCode message can surface a read-only card without a hook.
    // Cached history alone must not bring back a disconnected agent.
    let name = s(row, "agent");
    if (name == "ZCode" && s(row, "sourceId").starts_with("zcode:"))
        || (name == "Antigravity" && row["agyOrigin"] == "app")
    {
        return desktop_online(snapshot, name)
            || (name == "ZCode" && snapshot["watching"] == true
                && (row["zLocalActivity"] == true || snapshot["desktop"]["zReplyInstalled"] == true));
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupMode {
    Agent,
    Status,
}

impl Alerts {
    pub fn needs_attention(&self, row: &Value) -> bool {
        pending(row) || self.is_unread(row)
    }

    fn section(&self, row: &Value) -> usize {
        if pending(row) { 0 }
        else if self.is_unread(row) { 1 }
        else if row["status"] == "running" { 2 }
        else { 3 }
    }

    pub fn group_label<'r>(&self, mode: GroupMode, row: &'r Value) -> &'r str {
        match mode {
            GroupMode::Agent => s(row, "agent"),
            GroupMode::Status => ["审批与提问", "未读回复", "活跃", "已完成与近期"][self.section(row)],
        }
    }

    /// Keep groups in the order in which their most urgent member appears.
    /// The core queue remains independent of this presentation order.
    pub fn arrange(&self, rows: &mut [&Value], mode: GroupMode,
                   order: &std::collections::HashMap<String, usize>) {
        rows.sort_by_key(|row| (
            self.section(row), queue_key(row),
            order.get(s(row, "id")).copied().unwrap_or(usize::MAX),
        ));
        if mode == GroupMode::Agent {
            let mut groups = std::collections::HashMap::new();
            for (i, row) in rows.iter().enumerate() {
                groups.entry(s(row, "agent")).or_insert(i);
            }
            rows.sort_by_key(|row| groups[s(row, "agent")]);
        }
    }
}

#[test]
fn status_and_agent_sections_preserve_order_and_unread_identity() {
    let mut alerts = Alerts::default();
    let mut v = json!({"sessions":[
        {"id":"a","agent":"A","status":"running"},
        {"id":"b","agent":"B","status":"done","sourceId":"b1"},
        {"id":"c","agent":"A","status":"question","request":"q"},
        {"id":"d","agent":"B","status":"running"}
    ]});
    alerts.observe(&v,true);
    v["alertSeq"] = json!(1);
    v["alerts"] = json!([{"id":"b","seq":1,"kind":"done"}]);
    alerts.observe(&v,true);
    let mut rows = filtered(&v,0);
    let ids = |rows: &[&Value]| rows.iter().map(|r| s(r,"id").to_string()).collect::<Vec<_>>();
    alerts.arrange(&mut rows,GroupMode::Agent,&Default::default());
    assert_eq!(ids(&rows),["c","a","b","d"]);
    alerts.arrange(&mut rows,GroupMode::Status,&Default::default());
    assert_eq!(ids(&rows),["c","b","a","d"]);
    assert_eq!(rows.iter().filter(|r|alerts.needs_attention(r)).count(),2);
    alerts.read(&target(rows[1]),&v);
    assert!(!alerts.needs_attention(rows[1]));
}

pub fn filtered(snapshot: &Value, tab: u8) -> Vec<&Value> {
    let mut rows: Vec<_> = sessions(snapshot)
        .iter()
        .filter(|t| visible_session(snapshot, t))
        .filter(|t| match tab {
            1 => pending(t),
            2 => s(t, "status") == "running",
            _ => true,
        })
        .collect();
    rows.sort_by_key(|t| queue_key(t));
    rows
}

// Search only what the user already has in the local list. The caller
// first applies visible_session, so a query cannot surface hidden records.
// Normalize the needle once per edit, not once per visible card.
pub fn task_matches(row: &Value, scope: Option<&str>, needle: Option<&str>) -> bool {
    if scope.is_some_and(|name| row["agent"] != name) {
        return false;
    }
    let Some(needle) = needle.filter(|q| !q.is_empty()) else {
        return true;
    };
    let fields = ["project", "title", "cwd", "agent", "lastUser", "lastAssistant", "summary"]
        .map(|key| s(row, key).to_lowercase());
    needle.split_whitespace().all(|term| fields.iter().any(|field| field.contains(term)))
}

#[test]
fn session_search_keeps_scope_visibility_and_status_filters() {
    let row = json!({
        "agent":"Codex", "project":"海图", "title":"Build 地图", "cwd":"C:/Projects/Delta",
        "lastUser":"检查用量", "lastAssistant":"已修复", "summary":"发布成功", "status":"done",
        "history":[{"role":"assistant","text":"另一个历史消息"}], "id":"opaque"
    });
    for query in ["海图  build", "地图 delta", "codex 检查", "已修复 成功", "  "] {
        assert!(task_matches(&row, None, Some(query)));
    }
    for query in ["历史消息", "opaque", "build 缺失"] {
        assert!(!task_matches(&row, None, Some(query)));
    }
    assert!(!task_matches(&row, Some("ZCode"), Some("海图")));
    let snapshot = json!({"sessions":[row,
        {"agent":"ZCode","sourceId":"zcode:sess_test","status":"done","title":"海图"},
        {"agent":"Codex","status":"stale","title":"海图"},
        {"agent":"Codex","status":"running","title":"海图"},
        {"agent":"Codex","status":"question","title":"其他"}
    ]});
    let count = |tab| filtered(&snapshot, tab).into_iter()
        .filter(|r| task_matches(r, None, Some("海图"))).count();
    assert_eq!([count(0), count(1), count(2)], [2, 0, 1]);
}

// Keep provider ordering within each group. A log hint may need attention
// but can never answer a live request, so the two are separate priorities.
pub fn priority(t: &Value) -> u8 {
    match s(t, "status") {
        "approval" | "question" if actionable(t) => 0,
        "approval" | "question" => 1,
        "running" => 2,
        _ => 3,
    }
}

// Use the core's arrival order even when timestamps tie or providers update
// rows in place. Stable sorting retains the order of older snapshots.
pub fn queue_key(row: &Value) -> (u8, u64) {
    let group = priority(row);
    let order = if group == 0 {
        row["queueOrder"].as_u64().unwrap_or(u64::MAX)
    } else {
        u64::MAX
    };
    (group, order)
}

pub fn first_pending(snapshot: &Value) -> Option<Target> {
    sessions(snapshot)
        .iter()
        .filter(|row| pending(row))
        .min_by_key(|row| queue_key(row))
        .map(target)
}
pub fn submitted(t: &Value, text: &str) -> Option<Value> {
    if !can_write(t)
        || text.trim().is_empty()
        || t["delivery"] == "pending"
        || (t["relay"] == "desktop" && !desktop_target(t))
        || matches!(
            s(t, "relay"),
            "verify" | "verifying" | "sending"
        )
    {
        return None;
    }
    if can_edit(t) || (s(t, "status") == "question" && choices(t).contains(&text)) {
        Some(json!({"op":"send","id":t["id"],"request":t["request"],"text":text}))
    } else {
        None
    }
}
/// The reply source is taken from this row only. Form controls, draft
/// text and presentation-only Rich Edit content are never exported.
pub fn latest_reply(t: &Value) -> Option<&str> {
    history(t)
        .iter()
        .rev()
        .filter(|m| m["role"] == "assistant")
        .map(|m| s(m, "text"))
        .find(|v| !v.trim().is_empty())
}

pub fn headline(t: &Value) -> &str {
    let title = s(t, "title").trim();
    if !title.is_empty() && title != s(t, "lastUser").trim() {
        return title;
    }
    if !s(t, "project").is_empty() {
        return s(t, "project");
    }
    s(t, "agent")
}

pub fn task_summary(t: &Value) -> &str {
    if !s(t, "deliveryHint").is_empty()
        && matches!(s(t, "delivery"), "rejected" | "unknown" | "pending" | "handedOff")
    {
        return s(t, "deliveryHint");
    }
    let assistant = s(t, "lastAssistant").trim();
    if !assistant.is_empty() && (t["status"] == "done" || s(t, "summary").is_empty()) {
        return assistant.trim_start_matches(['#', '*', ' ', '\t', '\n', '\r']);
    }
    s(t, "summary")
}

pub fn history(t: &Value) -> &[Value] {
    t["history"].as_array().map_or(&[], Vec::as_slice)
}

pub fn can_copy_context(snapshot: &Value, t: &Value) -> bool {
    external_agy(t)
        && t["relay"] == "agyUnsupported"
        && t["agyOrigin"] != "conflict"
        && (snapshot["demo"] == true || provider(snapshot, "Antigravity")["canStart"] == true)
        && !history(t).is_empty()
        && t["historyLoading"] != true
}
pub fn with_history(prefix: &str, body: &str) -> Option<String> {
    if prefix.trim().is_empty() || prefix.contains('\0') {
        return None;
    }
    let prefix = prefix.trim_end();
    let result = format!("{prefix}\n\n{body}")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n");
    (result.len() <= 32768).then_some(result)
}
pub fn history_request(t: &Value, more: bool) -> Option<Value> {
    if s(t, "id").is_empty() {
        return None;
    }
    let current = n(t, "historyLimit")
        .max(history(t).len() as u64)
        .clamp(32, 256);
    if more && (t["historyMore"] != true || t["historyLoading"] == true || current >= 256) {
        return None;
    }
    let limit = if more { (current + 32).min(256) } else { 32 };
    Some(json!({"op":"history","id":t["id"],"limit":limit}))
}

/// Precision touchpads may deliver partial detents. Retain the residual
/// rather than turning each one-pixel gesture into three lines of scrolling.
pub fn wheel_lines(remainder: &mut i32, delta: i16) -> i32 {
    if (*remainder > 0 && delta < 0) || (*remainder < 0 && delta > 0) {
        *remainder = 0;
    }
    *remainder += i32::from(delta);
    let lines = -*remainder / 40;
    *remainder %= 40;
    lines
}
pub fn disclosure(t: &Value) -> String {
    // An async question can outlive several unrelated assistant messages.
    // Only the redacted, question-specific preview belongs in this control.
    if t["status"] == "question" && t["nativePending"] == true && t["readonly"] == true {
        let question = s(t, "questionPreview");
        if !question.trim().is_empty() {
            return edit_text(question);
        }
    }
    // Identity, route and project live in the header and composer. Keep the
    // complete request text here, in particular approval arguments and options.
    let mut out = String::new();
    if (external_agy(t) || desktop_source(t))
        && history(t).is_empty()
        && s(t, "lastUser").is_empty()
        && s(t, "lastAssistant").is_empty()
    {
        return if t["historyLoading"] == true {
            "正在读取本机对话…".to_owned()
        } else if !s(t, "historyHint").is_empty() {
            s(t, "historyHint").replace('\0', "␀")
        } else {
            "暂未找到可读取的本机消息。".to_owned()
        };
    }
    let (user, assistant) = (s(t, "lastUser"), s(t, "lastAssistant"));
    if !pending(t) && (!user.is_empty() || !assistant.is_empty()) {
        if !user.is_empty() {
            out.push_str(&format!("你   {user}"));
        }
        if !assistant.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&format!("{}   {assistant}", s(t, "agent")));
        }
    } else {
        if pending(t) && !s(t, "cwd").is_empty() {
            out.push_str(s(t, "cwd"));
            out.push_str("\n\n");
        }
        out.push_str(s(t, "summary"));
        let detail = s(t, "detail");
        if !detail.is_empty()
            && detail != out
            && detail != s(t, "summary")
            && (pending(t) || s(t, "replyHint").is_empty() || !detail.contains(s(t, "replyHint")))
        {
            out.push_str("\n\n");
            out.push_str(detail);
        }
    }
    for (i, x) in choices(t).iter().enumerate() {
        out.push_str(&format!("\n\n{}. {}", i + 1, x));
    }
    // Win32 EDIT expects CRLF and terminates at NUL. Make embedded NUL visible.
    edit_text(&out)
}

#[test]
fn native_async_question_shows_the_full_notice_without_answer_controls() {
    let mut row = json!({
        "id":"observed", "agent":"Codex", "status":"question", "nativePending":true,
        "readonly":true, "request":"", "canText":false, "canReply":false, "options":[],
        "canOpen":true, "nativeKey":"codex:2999a421-e44c-41cc-b4c5-ec79b6fe635b",
        "summary":"Codex 有提问，请在原会话确认", "detail":"本机日志 · #b6fe635b",
        "lastAssistant":"正在整理下一份报告", "cwd":"D:/project",
        "questionPreview":"请选择导出格式\n- PDF\n- HTML"
    });
    assert_eq!(disclosure(&row), "请选择导出格式\r\n- PDF\r\n- HTML");
    assert!(native_link(&row).is_some());
    assert!(!actionable(&row) && !can_draft(&row) && choices(&row).is_empty());
    assert!(answer_text(&row, Some(0), "").is_none());
    assert!(submitted(&row, "PDF").is_none());

    row["questionPreview"] = Value::Null;
    assert_eq!(
        disclosure(&row),
        "D:/project\r\n\r\nCodex 有提问，请在原会话确认\r\n\r\n本机日志 · #b6fe635b"
    );
}

pub const AGENTS: [&str; 4] = ["Codex", "Claude Code", "ZCode", "Antigravity"];

pub fn refresh_busy(snapshot: &Value, agent: Option<&str>) -> bool {
    snapshot["refreshingAll"] == true
        || agent.is_some_and(|name| snapshot["refreshingAgent"] == name)
}

pub fn refresh_command(snapshot: &Value, agent: Option<&str>) -> Option<Value> {
    if snapshot["demo"] == true || refresh_busy(snapshot, agent) {
        return None;
    }
    // The core coalesces overlapping refreshes. In particular a manual
    // refresh must still reach it while a background check is running.
    match agent {
        None => Some(json!({"op":"refresh"})),
        Some(name) if AGENTS.contains(&name) => Some(json!({"op":"refresh","agent":name})),
        _ => None,
    }
}

pub fn next_expiry(snapshot: &Value, now: u64) -> Option<u64> {
    snapshot["providers"]
        .as_array()?
        .iter()
        .flat_map(|v| ["expiresAt", "resetAt", "weeklyResetAt", "detailExpiresAt"].map(|k| n(v, k)))
        .filter(|&at| at > now)
        .min()
}

/// Lookup is by provider identity, even if backend discovery order changes.
pub fn provider<'a>(snapshot: &'a Value, agent: &str) -> &'a Value {
    snapshot["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|v| s(v, "agent") == agent)
        .unwrap_or(&Value::Null)
}

pub fn default_agent(snapshot: &Value) -> &'static str {
    AGENTS
        .into_iter()
        .find(|agent| provider(snapshot, agent)["canStart"] == true)
        .unwrap_or(AGENTS[0])
}

pub fn start_command(snapshot: &Value, agent: &str, dir: &str, text: &str) -> Option<Value> {
    if snapshot["demo"] == true
        || !AGENTS.contains(&agent)
        || provider(snapshot, agent)["canStart"] != true
        || dir.trim().is_empty()
        || text.trim().is_empty()
    {
        return None;
    }
    Some(json!({"op":"start", "agent":agent, "cwd":dir, "text":text}))
}

pub fn period(v: &Value, weekly: bool) -> &str {
    let title = s(v, if weekly { "weeklyLabel" } else { "quotaLabel" });
    if !title.is_empty() {
        title
    } else if weekly {
        "本周"
    } else {
        "5 小时"
    }
}

fn valid_at(v: &Value, deadline: &str, now: u64) -> bool {
    let end = n(v, deadline);
    end == 0 || now < end
}

/// The MCP/tool allowance can exist on its own without a model percentage.
pub fn usage_detail(v: &Value, now: u64) -> &str {
    let deadline = if n(v, "detailExpiresAt") > 0 {
        "detailExpiresAt"
    } else {
        "expiresAt"
    };
    if valid_at(v, deadline, now) && n(v, "detailAt") <= now {
        s(v, "usageDetail").trim()
    } else {
        ""
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    Percent(i32),
    Amount(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaWarning {
    Critical,
    Low,
}

impl Reading {
    pub fn usage_text(self) -> String {
        match self {
            Self::Percent(p) => format!("已用 {}% · 剩余 {p}%", 100 - p),
            Self::Amount(_) => format!("剩余 {}", self.label()),
        }
    }

    // Follow the integer shown by the provider. Without an allowance total
    // a remaining count can prove exhaustion, but not a low percentage.
    fn low_remaining(self) -> Option<i32> {
        match self {
            Self::Percent(p @ 0..=25) => Some(p),
            Self::Amount(0) => Some(0),
            _ => None,
        }
    }

    pub fn warning(self) -> Option<QuotaWarning> {
        self.low_remaining().map(|p| {
            if p <= 10 {
                QuotaWarning::Critical
            } else {
                QuotaWarning::Low
            }
        })
    }

    pub fn label(self) -> String {
        match self {
            Self::Percent(percent) => format!("{percent}%"),
            Self::Amount(count) => count.to_string(),
        }
    }
    pub fn compact(self) -> String {
        match self {
            Self::Amount(count) if count >= 10000 => "9999+".into(),
            _ => self.label(),
        }
    }
}

pub fn reading(v: &Value, weekly: bool, now: u64) -> Option<Reading> {
    let (key, amount, deadline) = if weekly {
        ("weekly", "weeklyAmount", "weeklyResetAt")
    } else {
        ("quota", "quotaAmount", "resetAt")
    };
    if !valid_at(v, "expiresAt", now) || !valid_at(v, deadline, now) {
        return None;
    }
    let percent = v[key].as_f64().filter(|q| (0.0..=100.0).contains(q));
    match (percent, v[amount].as_u64()) {
        (Some(p), None) => Some(Reading::Percent(p.floor() as i32)),
        (None, Some(amount)) => Some(Reading::Amount(amount)),
        _ => None,
    }
}

pub fn remaining(v: &Value, weekly: bool, now: u64) -> Option<i32> {
    match reading(v, weekly, now)? {
        Reading::Percent(p) => Some(p),
        Reading::Amount(_) => None,
    }
}

pub fn cost(v: &Value) -> Option<String> {
    let value = v["costUsd"]
        .as_f64()
        .filter(|c| c.is_finite() && *c >= 0.0)?;
    Some(if value > 0. && value < 0.01 {
        "<$0.01".to_owned()
    } else {
        format!("${value:.2}")
    })
}

pub fn card_action(v: &Value) -> &'static str {
    if v["relay"] == "zPending" { return "等待补充"; }
    if v["relay"] == "zHook" && can_edit(v) { return "补充指令"; }
    if v["delivery"] == "pending" {
        return "发送中";
    }
    if v["relay"] == "desktop" && can_edit(v) {
        return "直接回复";
    }
    match s(v, "relay") {
        "agyResume" => return "继续对话",
        "agyCheck" | "agyUnsupported" => return "查看对话",
        "agyChecking" => return "连接中",
        "queued" => return "已排队",
        "verify" => return "连接会话",
        "verifying" => return "连接中",
        "enqueue" => return "发送消息",
        "sending" => return "发送中",
        "delivered" if can_edit(v) => return "直接回复",
        "delivered" => return "已提交",
        _ => {}
    }
    if v["readonly"] == true {
        return "查看详情";
    }
    match s(v, "status") {
        "approval" => "查看请求",
        "question" => "回答问题",
        "running" if can_edit(v) && v["relay"] == "queue" => "排队回复",
        "running" if can_edit(v) => "追加指令",
        "done" if can_edit(v) => "继续对话",
        _ => "查看详情",
    }
}

pub fn cancel_queue(v: &Value) -> Option<Value> {
    if matches!(s(v, "relay"), "queued" | "zPending") && !s(v, "request").is_empty() && !s(v, "id").is_empty() {
        Some(json!({"op":"cancelQueue","id":v["id"],"request":v["request"]}))
    } else {
        None
    }
}

pub const TASK_ROW_HEIGHT: i32 = 104;

/// The last viewport stays full so the footer never moves while scrolling.
pub fn panel_height(count: usize) -> i32 {
    match count {
        0 => 292,
        rows => 94 + rows.min(4) as i32 * TASK_ROW_HEIGHT,
    }
}

/// Keep the short period unless a valid second period is more urgent.
/// Return its identity alongside the reading so the ring and label agree.
pub fn meter_reading(short: Option<Reading>, weekly: Option<Reading>) -> (bool, Option<Reading>) {
    let low = weekly.and_then(Reading::low_remaining);
    if short.is_none()
        || low.is_some_and(|p| short.and_then(Reading::low_remaining).is_none_or(|q| p < q))
    {
        (true, weekly)
    } else {
        (false, short)
    }
}

pub fn pill_value(v: &Value, now: u64) -> String {
    let (weekly, q) = meter_reading(reading(v, false, now), reading(v, true, now));
    let Some(q) = q else {
        return cost(v).unwrap_or_default();
    };
    let label = match (weekly, period(v, true)) {
        (false, _) => "",
        (true, "本周" | "每周") => "周",
        (true, alt) => alt,
    };
    match q {
        Reading::Percent(_) if weekly => format!("{label} {}", q.label()),
        Reading::Percent(_) => q.label(),
        Reading::Amount(_) => format!("{label}余{}", q.compact()),
    }
}

// Previous client names are kept static for native click targets. Never feed
// a provider received via IPC into the list of launchable executables.
pub const OBSERVED: &[(&str, &str)] = &[
    ("OpenCode", "OC"),
    ("MiMo Code", "Mi"),
    ("Gajae Code", "Gj"),
    ("CodeWhale", "CW"),
    ("Gemini CLI", "G"),
    ("Qwen Code", "Q"),
    ("Cursor", "Cu"),
    ("Copilot CLI", "Co"),
    ("CodeBuddy", "CB"),
    ("WorkBuddy", "WB"),
    ("WorkBuddy AI", "WA"),
    ("Pi", "π"),
    ("Oh My Pi", "Oπ"),
    ("OpenClaw", "Cl"),
    ("Droid", "D"),
    ("Grok Build", "Gr"),
    ("Kimi Code", "K"),
    ("Auggie", "Au"),
    ("Kilo Code", "Kl"),
    ("MiniMax Code", "MM"),
    ("Goose", "Go"),
    ("Qoder", "Qo"),
    ("Qoder CN", "QC"),
    ("Step Code", "St"),
    ("Raft", "Ra"),
    ("Cindy", "Ci"),
    ("Hermes", "H"),
    ("Amp", "A"),
    ("Mistral Vibe", "M"),
    ("Cline", "C"),
    ("Roo Code", "R"),
    ("DeepSeek Harness", "DS"),
    ("TRAE", "Tr"),
    ("TRAE CN", "TC"),
    ("TRAE CLI", "TL"),
    ("Kiro CLI", "Ki"),
    ("Devin CLI", "De"),
    ("iFlow CLI", "iF"),
    ("QoderWork", "QW"),
    ("QwenWork", "Qw"),
];

pub fn account_agents(snapshot: &Value) -> Vec<&'static str> {
    AGENTS
        .into_iter()
        .filter(|&name| {
            snapshot["demo"] == true || desktop_online(snapshot, name)
                || sessions(snapshot).iter().any(|r| r["agent"] == name && visible_session(snapshot, r))
        })
        .collect()
}

/// A single target can be opened directly. Multiple conversations must
/// stay selectable, even when only one currently has a pending action.
pub fn single_session(snapshot: &Value, agent: &str) -> Option<Target> {
    let mut rows = sessions(snapshot).iter()
        .filter(|r| s(r, "agent") == agent && visible_session(snapshot, r));
    let row = rows.next()?;
    (rows.next().is_none() && !s(row,"id").is_empty()).then(|| target(row))
}

#[test]
fn direct_open_requires_exactly_one_visible_session_for_the_agent() {
    let mut v = json!({"sessions":[
        {"id":"hidden", "agent":"Codex", "status":"stale"},
        {"id":"live", "agent":"Codex", "status":"question"},
        {"id":"other", "agent":"Claude Code", "status":"done"}
    ]});
    assert_eq!(single_session(&v, "Codex"), Some(target(&v["sessions"][1])));
    assert_eq!(single_session(&v, "ZCode"), None);
    v["sessions"][0]["status"] = json!("done");
    assert_eq!(single_session(&v, "Codex"), None);
}

fn live_slot(row: &Value, alerts: &Alerts) -> bool {
    row["maintenance"] != true
        && (alerts.needs_attention(row) || matches!(s(row, "status"), "running" | "error")
            || matches!(s(row, "delivery"), "pending" | "unknown" | "rejected")
            || live_activity(row).is_some())
}

/// A bounded set of animation channels. The hit target always uses the full
/// request key, including when two sessions share a provider and change order.
pub struct StripItem<'a> {
    pub name: &'static str,
    pub channel: &'static str,
    pub session: Option<&'a Value>,
}

impl StripItem<'_> {
    pub fn account(name: &'static str) -> Self {
        Self { name, channel: name, session: None }
    }
}

fn idle_zcode(snapshot: &Value) -> bool {
    let d = &snapshot["desktop"];
    snapshot["demo"] != true && (d["zcodeConnected"] == true ||
        (snapshot["watching"] == true && (d["zReplyInstalled"] == true ||
         d["zReviewLegacy"] == true || d["zcodeInline"] == true)))
}

pub fn active_slots<'a>(snapshot: &'a Value, alerts: &Alerts, taskbar: bool) -> Vec<StripItem<'a>> {
    if !taskbar && notice_option(snapshot, "island") {
        const CHANNELS: [&str; 6] = ["slot0", "slot1", "slot2", "slot3", "slot4", "slot5"];
        let mut items: Vec<_> = filtered(snapshot, 0).into_iter()
            .filter(|row| live_slot(row, alerts))
            .zip(CHANNELS)
            .map(|(row, channel)| {
                let name = AGENTS.into_iter().chain(OBSERVED.iter().map(|v| v.0))
                    .find(|name| row["agent"] == *name).unwrap_or("AI");
                StripItem { name, channel, session: Some(row) }
            }).collect();
        if !items.is_empty() && items.len() < 6 && idle_zcode(snapshot) && !items.iter().any(|item| item.name == "ZCode") {
            items.push(StripItem::account("ZCode"));
        }
        return items;
    }
    strip_agents(snapshot, alerts).into_iter().map(StripItem::account).collect()
}

/// None means the task strip still has work or unread messages to show.
/// An empty list means no local account is known, so draw one unfilled dial.
pub fn idle_meters(snapshot: &Value, alerts: &Alerts, now: u64) -> Option<Vec<&'static str>> {
    if sessions(snapshot).iter().any(|row| visible_session(snapshot, row) && live_slot(row, alerts)) {
        return None;
    }
    let clients = account_agents(snapshot);
    let mut measured = Vec::new();
    let mut unknown = Vec::new();
    for name in AGENTS.into_iter().chain(OBSERVED.iter().map(|v| v.0)) {
        let v = provider(snapshot, name);
        if reading(v, false, now).is_some() || reading(v, true, now).is_some() || (name == "ZCode" && idle_zcode(snapshot)) {
            measured.push(name);
        } else if AGENTS.contains(&name) && (clients.contains(&name) || v["detected"] == true || v["canStart"] == true) {
            unknown.push(name);
        }
    }
    measured.truncate(6);
    Some(if measured.is_empty() { unknown } else { measured })
}

#[test]
fn plan_without_chat_has_an_idle_ring() {
    let v = json!({"sessions":[],"providers":[{"agent":"Cursor","quota":75,"expiresAt":12}]});
    assert_eq!(idle_meters(&v, &Alerts::default(), 10), Some(vec!["Cursor"]));
    assert_eq!(Reading::Percent(75).usage_text(), "已用 25% · 剩余 75%");
    assert_eq!(idle_meters(&v, &Alerts::default(), 12), Some(vec![]));
}

#[test]
fn configured_zcode_stays_visible_without_usage() {
    let mut v = json!({"watching":true,"desktop":{"zReplyInstalled":true},"sessions":[]});
    let alerts = Alerts::default();
    assert_eq!(idle_meters(&v, &alerts, 0), Some(vec!["ZCode"]));
    v["sessions"] = json!([{"agent":"Codex","status":"running","id":"1"}]);
    let slots = active_slots(&v, &alerts, false);
    assert_eq!(slots.len(), 2);
    assert!(slots[1].session.is_none());
    v["sessions"][0]["agent"] = json!("ZCode");
    assert_eq!(active_slots(&v, &alerts, false).len(), 1);
}

#[test]
fn idle_meters_ignore_read_history_but_never_hide_live_or_unread_work() {
    let mut alerts = Alerts::default();
    let mut v = json!({"sessions": []});
    assert_eq!(idle_meters(&v, &alerts, 10), Some(vec![]));
    v["sessions"] = json!([{"agent":"Codex", "id":"chat", "status":"done"}]);
    assert_eq!(idle_meters(&v, &alerts, 10), Some(vec!["Codex"]));
    v["providers"] = json!([{"agent":"Claude Code","quota":0}, {"agent":"ZCode","weekly":7},
        {"agent":"Codex","quota":95,"expiresAt":8}]);
    assert_eq!(idle_meters(&v, &alerts, 10), Some(vec!["Claude Code", "ZCode"]));
    alerts.unread.insert("chat".into(), (1, String::new()));
    assert_eq!(idle_meters(&v, &alerts, 10), None);
    alerts.unread.clear();
    for status in ["approval", "question", "running", "error"] {
        v["sessions"][0]["status"] = json!(status);
        assert_eq!(idle_meters(&v, &alerts, 10), None);
    }
    v["sessions"][0]["status"] = json!("done");
    for delivery in ["pending", "unknown", "rejected"] {
        v["sessions"][0]["delivery"] = json!(delivery);
        assert_eq!(idle_meters(&v, &alerts, 10), None);
        assert_eq!(strip_agents(&v, &alerts), ["Codex"]);
    }
    v["sessions"][0]["delivery"] = Value::Null;
    v["sessions"][0]["status"] = json!("idle");
    assert!(idle_meters(&v, &alerts, 10).is_some());
}

pub fn strip_agents(snapshot: &Value, alerts: &Alerts) -> Vec<&'static str> {
    let mut result = account_agents(snapshot);
    if snapshot["demo"] != true {
        for r in sessions(snapshot).iter().filter(|r| visible_session(snapshot,r)) {
            if let Some(&(name,_)) = OBSERVED.iter().find(|(name,_)| *name == s(r,"agent")) {
                if !result.contains(&name) { result.push(name) }
            }
        }
    }
    // Connected accounts with no sessions remain reachable. Retire the icon
    // when the last visible conversation finishes and its reply has been read.
    result.retain(|&name| {
        let mut rows = sessions(snapshot).iter()
            .filter(|r| r["agent"] == name && visible_session(snapshot, r))
            .peekable();
        rows.peek().is_none() || rows.any(|r| {
            r["status"] != "done" || matches!(s(r, "delivery"), "pending" | "unknown" | "rejected")
                || live_activity(r).is_some() || alerts.is_unread(r)
        })
    });
    if result.len()>AGENTS.len() {
        // Keep the bar compact. Pending / running work has priority over inactive history.
        result.sort_by_key(|&name| sessions(snapshot).iter()
            .filter(|r| r["agent"] == name && visible_session(snapshot,r))
            .map(|r| (if pending(r) {0} else if r["status"]=="running" {1} else {2}, std::cmp::Reverse(n(r,"updated"))))
            .min().unwrap_or((3,std::cmp::Reverse(0))));
        result.truncate(6);
    }
    result
}

#[test]
fn observed_sources_have_separate_filters_not_commands() {
    let mut snapshot=json!({"sessions":[]});
    for name in ["Gemini CLI","OpenCode","Qwen Code","Cursor","Kiro CLI"] {
        snapshot["sessions"].as_array_mut().unwrap().push(json!({"agent":name,"status":"done"}));
        assert!(refresh_command(&snapshot,Some(name)).is_none());
    }
    snapshot["sessions"][4]["status"]=json!("running");
    assert_eq!(strip_agents(&snapshot, &Alerts::default()), ["Kiro CLI"]);
    assert_eq!(filtered(&snapshot,0).len(),5);
    assert!(account_agents(&snapshot).is_empty());
}

#[test]
fn strip_retires_only_read_completions_and_preserves_history() {
    let mut alerts = Alerts::default();
    let mut snapshot = json!({"sessions":[{"id":"chat","status":"done","agent":"Codex"}]});
    assert!(strip_agents(&snapshot, &alerts).is_empty());
    assert_eq!(account_agents(&snapshot), ["Codex"]);
    assert_eq!(filtered(&snapshot, 0).len(), 1);
    alerts.unread.insert("chat".into(), (1, String::new()));
    assert_eq!(strip_agents(&snapshot, &alerts), ["Codex"]);
    alerts.unread.clear();
    snapshot["sessions"][0]["delivery"] = json!("pending");
    assert_eq!(strip_agents(&snapshot, &alerts), ["Codex"]);
    snapshot["sessions"][0]["delivery"] = Value::Null;
    snapshot["sessions"].as_array_mut().unwrap()
        .push(json!({"agent":"Codex", "status":"approval"}));
    assert_eq!(strip_agents(&snapshot, &alerts), ["Codex"]);
}

/// A log event alone cannot authorize a response. Only a host with a live
/// request ref may open the interactive HUD.
pub fn actionable(row: &Value) -> bool {
    can_write(row)
        && row["delivery"] != "pending"
        && match s(row, "status") {
            "approval" => !s(row, "detail").trim().is_empty(),
            "question" => {
                can_edit(row)
                    || row["canSkip"] == true
                    || row["canReturn"] == true
                    || row["options"]
                        .as_array()
                        .is_some_and(|options| options.iter().any(Value::is_string))
            }
            _ => false,
        }
}

pub fn new_prompt(snapshot: &Value, previous: &Value) -> Option<Target> {
    filtered(snapshot, 1)
        .into_iter()
        .find(|r| {
            actionable(r)
                && resolve(previous, &target(r))
                    .is_none_or(|old| !actionable(old) || old["status"] != r["status"])
        })
        .map(target)
}

pub fn prompt_queue(snapshot: &Value) -> Vec<Target> {
    filtered(snapshot, 1)
        .into_iter()
        .filter(|r| actionable(r))
        .map(target)
        .collect()
}

pub fn next_prompt(snapshot: &Value, current: &Target) -> Option<Target> {
    let active = prompt_queue(snapshot);
    let i = active.iter().position(|k| k == current)?;
    (active.len() > 1).then(|| active[(i + 1) % active.len()].clone())
}

pub fn skip_request(row: &Value) -> Option<Value> {
    (actionable(row) && row["status"] == "question" && row["canSkip"] == true)
        .then(|| json!({"op":"skip","id":row["id"],"request":row["request"]}))
}

pub fn return_request(row: &Value) -> Option<Value> {
    (actionable(row) && row["canReturn"] == true)
        .then(|| json!({"op":"returnNative","id":row["id"],"request":row["request"]}))
}

pub fn wall_ms() -> u64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn deadline_left(row: &Value, now_ms: u64) -> Option<u64> {
    row["deadlineMs"]
        .as_u64()
        .map(|end| end.saturating_sub(now_ms))
}

pub fn deadline_label(left: Option<u64>) -> String {
    match left {
        None => "以原端为准".into(),
        Some(0) => "已到期".into(),
        Some(ms) => format!("剩余 {} 秒", ms.div_ceil(1000)),
    }
}

/// Redraw at the next visible second boundary or the end of the click guard.
/// No timer is necessary for an expired card or one with no known timeout.
pub fn prompt_tick(delay: Duration, left: Option<u64>) -> Option<u32> {
    if left == Some(0) {
        return None;
    }
    let guard = (!delay.is_zero()).then(|| delay.as_micros().div_ceil(1000) as u32);
    let clock = left.map(|ms| ((ms - 1) % 1000 + 1) as u32);
    guard.into_iter().chain(clock).min().map(|ms| ms.max(10))
}

/// The provider can change an approval while a modal is open, even without
/// replacing its request key. Compare the exact operation that was shown.
pub fn same_approval(snapshot: &Value, shown: &Value, now_ms: u64) -> bool {
    if snapshot["ok"] != true || shown["status"] != "approval" || !actionable(shown) {
        return false;
    }
    let Some(row) = resolve(snapshot, &target(shown)) else {
        return false;
    };
    actionable(row)
        && deadline_left(row, now_ms) != Some(0)
        && [
            "status", "agent", "sourceId", "sessionId", "turnId", "queueOrder",
            "deadlineMs", "cwd", "approvalTarget", "summary", "detail", "title",
            "highRisk", "risk", "severity",
        ].iter().all(|&field| row[field] == shown[field])
}

#[test]
fn approval_recheck_rejects_changed_parameters_and_expired_requests() {
    let row = json!({
        "id":"a", "request":"r", "agent":"Codex", "status":"approval",
        "detail":"build --preview", "cwd":"A", "highRisk":true,
        "deadlineMs":5000, "readonly":false
    });
    let ok = json!({"ok":true, "sessions":[row]});
    assert!(same_approval(&ok, &row, 4999));
    assert!(!same_approval(&ok, &row, 5000));
    assert!(!same_approval(&Value::Null, &row, 100));
    for (field, value) in [
        ("request", json!("new")), ("detail", json!("build --publish")),
        ("cwd", json!("B")), ("highRisk", json!(false)), ("readonly", json!(true)),
        ("status", json!("done")), ("approvalTarget", json!("other")),
    ] {
        let mut changed = ok.clone();
        changed["sessions"][0][field] = value;
        assert!(!same_approval(&changed, &row, 100), "{field}");
    }
}

/// Keep complete text available in the native read-only control when one
/// of the option rows is too long to show in full at the current density.
pub fn prompt_body(row: &Value) -> String {
    if row["status"] == "approval" {
        let (summary, detail) = (s(row, "summary"), s(row, "detail"));
        let target = match s(row, "approvalTarget") {
            "" => summary,
            title => title,
        };
        let mut body = String::new();
        if !target.is_empty() {
            body.push_str(&format!("操作对象　{target}\n"));
        }
        if !summary.is_empty() && summary != target && summary != detail {
            body.push_str(&format!("{summary}\n"));
        }
        let cwd = s(row, "cwd");
        if !cwd.is_empty()
            && !detail
                .lines()
                .any(|s| s.strip_prefix("目录　") == Some(cwd))
        {
            body.push_str(&format!("工作目录　{cwd}\n"));
        }
        if !detail.contains("\n参数\n") {
            body.push_str("完整参数\n");
        }
        body.push_str(detail);
        return edit_text(&body);
    }
    if row["status"] != "question" {
        return disclosure(row);
    }
    let summary = s(row, "summary");
    let detail = s(row, "detail");
    let mut body = summary.to_owned();
    let opts = choices(row);
    let mut expanded = String::new();
    let mut verbose = false;
    let mut combined = summary.to_owned();
    let mut numbered = summary.to_owned();
    let mut plain = String::new();
    for (i, label) in opts.iter().enumerate() {
        let desc = option_description(row, i);
        combined.push_str(&format!("\n• {label}　{desc}"));
        plain.push_str(&format!("\n{label}  {desc}"));
        numbered.push_str(&format!("\n{}. {label}  {desc}", i + 1));
        expanded.push_str(&format!("\n\n{}. {label}", i + 1));
        if !desc.is_empty() {
            expanded.push_str(&format!("\n{desc}"));
        }
        verbose |= label.contains(['\n', '\r', '\t'])
            || desc.contains(['\n', '\r', '\t'])
            || label.chars().count() > 22
            || desc.chars().count() > 27;
    }
    // Codex, Claude and ZCode supply both structured options and a textual
    // transcription. Only remove exact duplicates, preserving context.
    let detail = detail
        .strip_suffix(&numbered)
        .or_else(|| detail.strip_suffix(&combined))
        .or_else(|| detail.strip_suffix(&plain))
        .map(str::trim_end)
        .unwrap_or(detail);
    if !detail.is_empty() && detail != summary {
        if let Some(rest) = detail
            .strip_prefix(summary)
            .and_then(|s| s.strip_prefix('\n'))
        {
            if !rest.trim().is_empty() {
                body.push('\n');
                body.push_str(rest);
            }
        } else {
            body.push('\n');
            body.push_str(detail);
        }
    }
    if verbose {
        body.push_str(&expanded);
    }
    let hint = s(row, "skipHint").trim();
    if row["canSkip"] == true && !hint.is_empty() {
        body.push('\n');
        body.push_str(hint);
    }
    edit_text(&body)
}

fn edit_text(body: &str) -> String {
    body.replace('\0', "␀")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n")
}

pub fn option_description(row: &Value, index: usize) -> &str {
    row["optionDescriptions"]
        .get(index)
        .and_then(Value::as_str)
        .unwrap_or("")
}

pub fn answer_text<'a>(row: &'a Value, selected: Option<usize>, typed: &'a str) -> Option<&'a str> {
    if !actionable(row) || row["status"] != "question" {
        return None;
    }
    if let Some(i) = selected {
        return choices(row).get(i).copied();
    }
    (can_edit(row) && !typed.trim().is_empty()).then_some(typed)
}

// Notification policy is kept separate from the scrollable conversation list.
// The core publishes durable event numbers. A task's "updated" timestamp or
// receipt changing is not in itself a reason to ring or expand the panel.
pub fn notice_option(snapshot: &Value, key: &str) -> bool {
    snapshot["notifications"][key].as_bool().unwrap_or(matches!(
        key,
        "sound" | "banner" | "popup" | "popupWaiting" | "popupDone" | "showCounts" | "island"
    ))
}

pub fn auto_open(snapshot: &Value, waiting: bool) -> bool {
    notice_option(snapshot, "popup")
        && notice_option(snapshot, if waiting { "popupWaiting" } else { "popupDone" })
}

/// Use the core's short-lived projection; a historical done row or a
/// disconnected process must never manufacture a successful completion.
pub fn island_row(snapshot: &Value) -> Option<&Value> {
    if !notice_option(snapshot, "island") {
        return None;
    }
    activity_row(snapshot)
}

/// Turning the island off does not disable the companion's session target.
pub fn activity_row(snapshot: &Value) -> Option<&Value> {
    let pet = &snapshot["pet"];
    if s(pet, "id").is_empty() {
        return None;
    }
    let row = resolve(snapshot, &target(pet))?;
    if !visible_session(snapshot, row) || row["status"] != pet["state"] || row["maintenance"] == true {
        return None;
    }
    match s(row, "status") {
        "question" | "approval" if waiting_notice(row) => Some(row),
        "running" | "done" => Some(row),
        _ => None,
    }
}

/// Paint only measured plan progress. Never turn elapsed time or a running
/// flag into a fabricated percentage, even when the provider lacks totals.
pub fn island_progress(row: &Value) -> Option<i32> {
    if row["status"] != "running" {
        return None;
    }
    let (step, total) = (row["step"].as_u64()?, row["total"].as_u64()?);
    (total != 0 && step <= total).then(|| (u128::from(step) * 100 / u128::from(total)) as i32)
}

pub fn show_badge(snapshot: &Value) -> bool {
    notice_option(snapshot, "showCounts")
}

pub fn strip_value(snapshot: &Value, provider: &Value, now: u64) -> String {
    if notice_option(snapshot, "showUsage") {
        pill_value(provider, now)
    } else {
        String::new()
    }
}

pub fn waiting_notice(row: &Value) -> bool {
    pending(row)
        && (actionable(row) || row["nativePending"] == true)
        && deadline_left(row, wall_ms()) != Some(0)
}

// A host may first report that it needs input, then supply the interactive
// form. Follow that replacement only for the same client and conversation.
// Never carry over answers, drafts or approval state to the new request.
pub fn same_notice_thread(old: &Value, next: &Value) -> bool {
    if s(old, "agent").is_empty() || old["agent"] != next["agent"] {
        return false;
    }
    if s(old, "sourceId").is_empty() || s(next, "sourceId").is_empty() {
        return !s(old, "id").is_empty()
            && old["id"] == next["id"]
            && old["sourceId"] == next["sourceId"]
            && old["cwd"] == next["cwd"];
    }
    old["sourceId"] == next["sourceId"]
        && old["agyOrigin"] == next["agyOrigin"]
        && ["cwd", "sessionId"]
            .iter()
            .all(|k| s(old, k).is_empty() || s(next, k).is_empty() || old[*k] == next[*k])
}
pub fn follow_notice(before: &Value, after: &Value, current: &Target) -> Option<Target> {
    let old = resolve(before, current)?;
    if resolve(after, current).is_some() || before["demo"] != after["demo"] {
        return None;
    }
    let mut possible = sessions(after).iter().filter(|row| {
        (pending(row) || old["nativePending"] == true || row["status"] == "done")
            && same_notice_thread(old, row)
    });
    let first = possible.next()?;
    possible.next().is_none().then(|| target(first))
}

// A toast refers to a specific question. The host may have supplied its
// interactive form after the toast appeared, but a later question in the
// same conversation must never inherit that toast's click.
pub fn follow_waiting_preview(before: &Value, after: &Value, key: &Target) -> Option<Target> {
    if resolve(before, key)?["nativePending"] != true {
        return None;
    }
    let next = follow_notice(before, after, key)?;
    let row = resolve(after, &next)?;
    (actionable(row)
        && waiting_notice(row)
        && waiting_seq(before, key)? == waiting_seq(after, &next)?)
    .then_some(next)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Alert {
    pub key: Target,
    pub waiting: bool,
    pub sound: bool,
    pub popup: bool,
}

#[derive(Default)]
pub struct Alerts {
    cursor: Option<(bool, u64)>,
    unread: std::collections::HashMap<String, (u64, String)>,
}

impl Alerts {
    pub fn observe(&mut self, snapshot: &Value, muted: bool) -> Option<Alert> {
        let seq = n(snapshot, "alertSeq");
        let demo = snapshot["demo"] == true;
        // Move the cursor even while muted or on a synchronous settings read.
        // Turning notifications back on must never replay stale decisions.
        let (previous_demo, last) = self.cursor.replace((demo, seq))?;
        if demo || previous_demo != demo || seq < last {
            self.unread.clear();
            return None;
        }
        self.unread.retain(|id, (_, source)| {
            sessions(snapshot)
                .iter()
                .any(|r| s(r, "id") == id && s(r, "sourceId") == source && r["status"] == "done" && visible_session(snapshot, r))
        });
        if seq == last {
            return None;
        }
        let mut first = None;
        for event in snapshot["alerts"].as_array().into_iter().flatten() {
            let incoming = n(event, "seq");
            if incoming <= last || incoming > seq || s(event, "id").is_empty() {
                continue;
            }
            let key = target(event);
            let Some(row) = resolve(snapshot, &key) else {
                continue;
            };
            let waiting = match s(event, "kind") {
                "waiting" if waiting_notice(row) => true,
                "done" if row["status"] == "done" && row["delivery"] != "pending" && visible_session(snapshot, row) => {
                    let entry = self.unread.entry(key.id.clone()).or_default();
                    if incoming > entry.0 {
                        *entry = (incoming, s(row, "sourceId").into());
                    }
                    false
                }
                _ => continue,
            };
            // The core emits waiting before completion. Coalesce simultaneous
            // events into one toast and one sound, retaining all unread badges.
            if first.is_none() && !muted {
                first = Some(Alert {
                    key,
                    waiting,
                    sound: notice_option(snapshot, "sound"),
                    popup: auto_open(snapshot, waiting),
                });
            }
        }
        first
    }

    pub fn read(&mut self, key: &Target, snapshot: &Value) {
        if resolve(snapshot, key).is_some_and(|r| r["status"] == "done") {
            self.unread.remove(&key.id);
        }
    }

    /// Unread is a local receipt, never an actionable request. Session IDs
    /// may be reused by another source after a client reconnects.
    pub fn is_unread(&self, row: &Value) -> bool {
        row["status"] == "done" && self.unread.get(s(row, "id"))
            .is_some_and(|(_, source)| source == s(row, "sourceId"))
    }

    pub fn latest_unread(&self, snapshot: &Value) -> Option<Target> {
        sessions(snapshot)
            .iter()
            .filter(|r| r["status"] == "done" && visible_session(snapshot, r))
            .filter_map(|r| {
                let (seq, source) = self.unread.get(s(r, "id"))?;
                (s(r, "sourceId") == source).then(|| (*seq, target(r)))
            })
            .max_by_key(|(seq, _)| *seq)
            .map(|(_, key)| key)
    }

    pub fn agent_badge(&self, snapshot: &Value, name: &str) -> (usize, bool) {
        let mut count = 0;
        let mut waiting = false;
        for r in sessions(snapshot).iter().filter(|r| r["agent"] == name && visible_session(snapshot, r)) {
            if waiting_notice(r) {
                waiting = true;
                count += 1
            } else if self.is_unread(r) {
                count += 1
            }
        }
        (count, waiting)
    }
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn badge(&self, snapshot: &Value) -> (usize, bool) {
        let mut requests = 0;
        let mut native = 0;
        for row in sessions(snapshot).iter().filter(|r| waiting_notice(r)) {
            if actionable(row) {
                requests += 1;
            } else {
                native += 1;
            }
        }
        if requests > 0 {
            (requests, true)
        } else if native > 0 {
            (native, true)
        } else {
            (self.unread.len(), false)
        }
    }
}

pub fn waiting_seq(view: &Value, key: &Target) -> Option<u64> {
    view["alerts"]
        .as_array()?
        .iter()
        .find(|entry| entry["kind"] == "waiting" && target(entry) == *key)?["seq"]
        .as_u64()
        .filter(|seq| *seq != 0)
}

/// A native question may acquire a form and a new request ID. The event
/// number stays the same until a new question replaces it.
pub fn live_pulse(view: &Value, seq: u64) -> bool {
    view["demo"] != true
        && seq > 0
        && view["alerts"].as_array().is_some_and(|list| {
            list.iter().any(|event| {
                event["kind"] == "waiting"
                    && event["seq"] == seq
                    && resolve(view, &target(event)).is_some_and(waiting_notice)
            })
        })
}

/// A single damped impulse (response 300 ms, damping 0.65) for a new
/// notification. An unresolved request can sustain a one-second glow.
pub fn notice_motion(style: &str, millis: u128, dpi: i32, sustained: bool) -> Option<(i32, u8)> {
    match style {
        "bounce" if millis < 550 => {
            let phase = std::f32::consts::TAU * millis as f32 / 300.;
            let impulse =
                2.1 * (-0.65 * phase).exp() * ((1. - 0.65_f32.powi(2)).sqrt() * phase).sin();
            Some((
                (4. * dpi as f32 / 96. * impulse).round() as i32,
                (255. * impulse.abs()).round() as u8,
            ))
        }
        "breathe" if sustained || millis < 3000 => {
            let t = std::f32::consts::TAU * (millis % 1000) as f32 / 1000.;
            Some((0, (255. * (0.725 - 0.275 * t.cos())).round() as u8))
        }
        _ => None,
    }
}

/// A breathing rim is independent of short notification badge animations.
/// Follow the displayed state only, never old events or transcript content.
pub fn breath_radius(view: &Value, when: usize, size: usize) -> Option<u8> {
    let active = match s(island_row(view)?, "status") {
        "question" | "approval" => matches!(when, 1 | 3),
        "running" => matches!(when, 2 | 3),
        _ => false,
    };
    active.then(|| [4, 8, 13][size.min(2)])
}

pub fn breath_level(ms: u128) -> u8 {
    let phase = std::f32::consts::TAU * (ms % 2800) as f32 / 2800.;
    (127.5 * (1. - phase.cos())).round() as u8
}

pub fn stable_done(snapshot:&Value,key:&Target)->bool {
    let Some(row)=resolve(snapshot,key) else{return false};
    visible_session(snapshot,row) && row["status"]=="done" && row["delivery"]!="pending" &&
        !sessions(snapshot).iter().any(|other| (other["status"]=="running" || waiting_notice(other))
            && same_notice_thread(row,other))
}

#[test]
fn completion_requires_idle_thread() {
    let mut snap=json!({"sessions":[{"id":"a","request":"1","agent":"Codex","sourceId":"abc","status":"done"}]});
    let key=target(&snap["sessions"][0]);
    assert!(stable_done(&snap,&key));
    snap["sessions"][0]["delivery"]=json!("pending");
    assert!(!stable_done(&snap,&key));
    snap["sessions"][0]["delivery"]=json!("accepted");
    snap["sessions"].as_array_mut().unwrap().push(json!({"id":"b","agent":"Codex","sourceId":"abc","status":"running"}));
    assert!(!stable_done(&snap,&key));
    snap["sessions"][1]["sourceId"]=json!("other");
    assert!(stable_done(&snap,&key));
    snap["sessions"][0]["status"]=json!("running");
    assert!(!stable_done(&snap,&key));
}

#[test]
fn zcode_passive_card_does_not_grant_reply() {
    let snapshot = json!({"watching":true});
    let mut row = json!({"id":"one","agent":"ZCode","sourceId":"zcode:local",
        "status":"done","readonly":true});
    assert!(!visible_session(&snapshot, &row));
    row["zLocalActivity"] = json!(true);
    assert!(visible_session(&snapshot, &row));
    assert!(!visible_session(&json!({"watching":false}), &row));
    assert!(!can_edit(&row));
    assert!(submitted(&row, "draft").is_none());
    row["status"] = json!("stale");
    assert!(!visible_session(&snapshot, &row));
}

#[test]
fn zcode_supplements_follow_one_verified_turn() {
    let mut row = json!({"id":"row-1","request":"desk-zHook-ticket","agent":"ZCode",
        "status":"running","readonly":false,"verified":true,"canReply":true,"canText":true,
        "relay":"zHook","cwd":"C:/work","sourceId":"zcode:original","sessionId":"original"});
    assert!(can_edit(&row));
    assert_eq!(submitted(&row, "continue").unwrap()["request"], row["request"]);
    assert!(cancel_queue(&row).is_none());
    row["sessionId"] = json!("other");
    assert!(submitted(&row, "continue").is_none());
    row["sessionId"] = json!("original");
    row["relay"] = json!("zPending");
    row["delivery"] = json!("pending");
    row["request"] = json!("desk-zHook-queued");
    assert!(!can_edit(&row));
    assert!(submitted(&row, "again").is_none());
    assert_eq!(cancel_queue(&row).unwrap()["request"], row["request"]);
    let snap = json!({"watching":true,"desktop":{"zReplyInstalled":true}});
    assert!(!desktop_online(&snap, "ZCode"));
    assert!(visible_session(&snap, &row));
    row["delivery"] = json!("");
    row["status"] = json!("stale");
    assert!(!visible_session(&snap, &row));
}

#[test]
fn verified_send_binds_the_intent_and_preserves_the_next_reply() {
    let before = json!({"agent":"Codex","id":"a","sourceId":"codex:abc",
        "turnId":"one","cwd":"C:/work","relay":"verifying","request":"check","status":"running"});
    let intent = CheckedSend::new(&before, "继续".into(), 3).unwrap();
    let mut unchecked = before.clone();
    unchecked["relay"] = json!("queue");
    assert!(CheckedSend::new(&unchecked, "继续".into(), 3).is_some());
    let mut ready = before.clone();
    ready["request"] = json!("verified");
    ready["sessionId"] = json!("abc");
    ready["verifiedTurn"] = json!("one");
    ready["verified"] = json!(true);
    ready["canReply"] = json!(true);
    ready["canText"] = json!(true);
    ready["readonly"] = json!(false);
    ready["relay"] = json!("enqueue");
    assert!(intent.matches(&before, &ready, "继续", 3));
    assert!(!intent.matches(&before, &ready, "继续", 4));
    assert!(!intent.matches(&before, &ready, "取消", 3));
    assert_eq!(intent.command(&ready).unwrap()["request"], "verified");
    for (key, value) in [("verifiedTurn","two"), ("sessionId","other"), ("status","approval")] {
        let mut changed = ready.clone();
        changed[key] = json!(value);
        assert!(intent.command(&changed).is_none());
    }
    ready["relay"] = json!("delivered");
    assert!(intent.command(&ready).is_none());
    assert!(submitted(&ready, "再补充").is_some());
    ready["readonly"] = json!(true);
    assert!(submitted(&ready, "不能发").is_none());
    assert!(auto_open(&json!({}), false));
    assert!(!auto_open(&json!({"notifications":{"popupDone":false}}), false));
}

#[test]
fn reply_stays_through_reentry_and_draft_edits() {
    let mut exit = ReplyExit::default();
    let start = Instant::now();
    let mut at = |ms, inside, busy| exit.observe(start + Duration::from_millis(ms), inside, busy, 150);
    assert!(!at(0, false, false));
    assert!(!at(200, false, false)); // Return pressed with pointer already outside.
    assert!(!at(300, true, false));
    assert!(!at(800, true, false));
    assert!(!at(900, false, false));
    assert!(!at(1020, true, false));
    assert!(!at(1080, false, false));
    assert!(!at(1300, false, true));
    assert!(!at(1600, false, false));
    assert!(!at(1749, false, false));
    assert!(at(1750, false, false));
}

#[test]
fn following_a_reply_never_redirects_a_checked_send() {
    let old = json!({"id":"one","agent":"Codex","sourceId":"codex:a","sessionId":"a",
        "turnId":"before","cwd":"C:/work","request":"first","status":"running","relay":"verifying"});
    let mut new = old.clone();
    new["turnId"] = json!("after");
    new["request"] = json!("fresh");
    new["relay"] = json!("queue");
    assert!(!follows_thread(&old, &new));
    let rows = json!({"sessions":[new]});
    assert_eq!(next_chat(&old, &rows).unwrap()["request"], "fresh");
    assert!(next_chat(&old, &json!({"sessions":[new, new]})).is_none());
    for (key, value) in [("sessionId","other"), ("sourceId","codex:b"),
                         ("cwd","C:/other"), ("agent","Other"), ("status","approval")] {
        let mut wrong = rows.clone();
        wrong["sessions"][0][key] = json!(value);
        assert!(next_chat(&old, &wrong).is_none());
    }
}

#[test]
fn codex_transcript_follows_only_a_unique_matching_owner() {
    let old = json!({"id":"observer","agent":"Codex","sourceId":"codex:a","sessionId":"a",
        "turnId":"one","cwd":"C:/work","request":"first","status":"done","relay":"verify"});
    let mut managed = old.clone();
    managed["id"] = json!("owner");
    managed["agyOrigin"] = json!("");
    let rows = json!({"sessions":[managed]});
    let observer = json!({"sessions":[old]});
    assert_eq!(next_chat(&old, &rows), Some(&managed));
    assert_eq!(next_chat(&managed, &observer), Some(&old));
    assert!(!follows_thread(&old, &managed));
    let intent = CheckedSend::new(&old, "draft".into(), 7).unwrap();
    assert!(!intent.matches(&old, &managed, "draft", 7));
    assert!(next_chat(&old, &json!({"sessions":[old,managed]})).is_none());
    for (k, v) in [("sessionId",""), ("sessionId","b"), ("id",""), ("agent","Other"),
                   ("cwd",""), ("cwd","D:/work"), ("sourceId","codex:b"), ("status","approval")] {
        let mut wrong = rows.clone();
        wrong["sessions"][0][k] = json!(v);
        assert!(next_chat(&old, &wrong).is_none());
    }
}
