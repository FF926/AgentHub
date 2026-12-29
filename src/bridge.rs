//! The only owner of presentation state. Callbacks never run while the lock is held.
mod activity;
mod alerts;
mod antigravity;
mod cards;
pub(crate) mod desktop;
mod navigation;
mod original;
mod refresh;
mod review;
mod timeline;
use crate::codex::is_thread_id as is_uuid;
pub(crate) use cards::notify;
pub(crate) use original::{borrow_codex, release_codex};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    collections::HashMap,
    sync::{mpsc, LazyLock, Mutex, OnceLock},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};
pub use timeline::{chat, chat_ephemeral};

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Send { text: String, request: String },
    Approve { allow: bool, request: String },
    Skip { request: String },
    ReturnNative { request: String },
}
pub struct Connection {
    pub id: String,
    pub rx: mpsc::Receiver<Action>,
}
struct Entry {
    row: Value,
    sender: Option<mpsc::Sender<Action>>,
    key: Option<String>,
}
struct PendingReply {
    key: String,
    cwd: String,
    text: String,
    deadline: std::time::Instant,
    turn: Option<String>,
}
struct Watch {
    stop: mpsc::Sender<()>,
    join: thread::JoinHandle<()>,
    _timer: mpsc::Sender<()>,
}
#[derive(Default)]
struct Hub {
    alerts: alerts::Stream,
    completion: activity::Completion,
    items: HashMap<String, Entry>,
    demo: HashMap<String, Entry>,
    testing: bool,
    watch: Option<Watch>,
    watch_started: u64,
    inventory: crate::providers::Inventory,
    timeline: timeline::State,
    desktop: desktop::State,
    queued: HashMap<String, PendingReply>,
    hidden_children: HashMap<String, u64>,
    codex_inputs: HashMap<String, Vec<(u64, String)>>,
    codex_resolved: std::collections::VecDeque<u64>,
    refresh: refresh::Queue,
    initialized: bool,

    refresh_id: u64,
    epoch: u64,
    seq: u64,
    revision: u64,
    notice: String,
    stopping: bool,
}
static STATE: LazyLock<Mutex<Hub>> = LazyLock::new(|| Mutex::new(Hub::default()));
static WAKER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
thread_local! {
    static WATCH_EPOCH:Cell<u64>=const {Cell::new(0)};
    static QUERY:Cell<u64>=const {Cell::new(0)};
}
pub fn set_waker<F: Fn() + Send + Sync + 'static>(f: F) {
    let _ = WAKER.set(Box::new(f));
}
fn wake() {
    if let Some(f) = WAKER.get() {
        f()
    }
}
fn guard() -> std::sync::MutexGuard<'static, Hub> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}
fn mutate<T>(f: impl FnOnce(&mut Hub) -> T) -> T {
    let (r, changed, reader) = {
        let mut h = guard();
        let before = h.revision;
        let r = f(&mut h);
        if before != h.revision && h.timeline.focused_id().is_some_and(|id| !h.visible(id)) {
            h.timeline.close(None);
        }
        (r, before != h.revision, h.timeline.activate())
    };
    if reader {
        timeline::launch();
    }
    if changed {
        wake()
    }
    r
}
// Wall time is for display and a fail-closed check at the UI boundary.
// Each bounded provider also checks its own monotonic deadline.
pub(crate) fn deadline_ms(duration: std::time::Duration) -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .saturating_add(duration)
        .as_millis()
        .min(u64::MAX as u128) as u64
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn short(s: &str, n: usize) -> String {
    let mut it = s.chars();
    let mut out: String = it
        .by_ref()
        .take(n)
        .filter(|c| !matches!(c,'\0'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .collect();
    if it.next().is_some() {
        out.push('…')
    }
    out
}
fn empty(id: &str) -> Value {
    json!({
     "id":id,"agent":"","project":"","cwd":"","summary":"正在连接…","detail":"","status":"running",
     "options":[],"canText":false,"canReply":false,"request":"","step":0,"total":0,"tokens":0,
     "relay":"","replyHint":"","sessionId":"","liveHook":false,"quota":-1,"weekly":-1,"costUsd":-1.0,"updated":now(),"readonly":false,"sourceId":""
    })
}
fn status(r: &Value) -> &str {
    r["status"].as_str().unwrap_or("error")
}
fn waiting(r: &Value) -> bool {
    matches!(status(r), "question" | "approval")
}
fn updatable(r: &Value) -> bool {
    waiting(r) || status(r) == "running"
}
fn invalidate(row: &mut Value) {
    row["options"] = json!([]);
    for field in [
        "optionDescriptions",
        "questionHeader",
        "questionIndex",
        "questionCount",
        "canSkip",
        "skipHint",
        "canReturn",
        "approvalTarget",
        "highRisk",
        "deadlineMs",
        "queueOrder",
    ] {
        if let Some(map) = row.as_object_mut() {
            map.remove(field);
        }
    }
    row["canReply"] = json!(false);
    row["canText"] = json!(false);
    row["relay"] = json!("");
    row["request"] = json!("")
}
/// Risk is display metadata from the sender. It never grants permission.
pub(crate) fn explicit_high_risk(input: &Value) -> bool {
    input["highRisk"] == true
        || ["risk", "severity"].iter().any(|field| {
            input[*field]
                .as_str()
                .is_some_and(|v| v.eq_ignore_ascii_case("high"))
        })
}

#[test]
fn risk_belongs_only_to_the_current_approval() {
    let mut row = json!({});
    for marker in [
        json!({"highRisk":true}),
        json!({"severity":"HIGH"}),
        json!({"risk":"high"}),
    ] {
        let mut request = marker;
        request["status"] = json!("approval");
        merge(&mut row, &request, "a".into(), false);
        assert_eq!(row["highRisk"], true);
        merge(
            &mut row,
            &json!({"status":"approval","urgent":true}),
            "b".into(),
            false,
        );
        assert!(row.get("highRisk").is_none());
        merge(
            &mut row,
            &json!({"status":"question","highRisk":true}),
            "c".into(),
            false,
        );
        assert!(row.get("highRisk").is_none());
    }
}
fn merge(row: &mut Value, delta: &Value, token: String, readonly: bool) {
    let change = delta.get("status").is_some() || delta.get("request").is_some();
    if change {
        invalidate(row);
        // Don't inherit a tool, cancellation or pause from the previous turn.
        if let Some(map) = row.as_object_mut() {
            map.remove("petActivity");
            map.remove("liveActivity");
            map.remove("turnDurationSec");
        }
    }
    for (k, n) in [
        ("agent", 64),
        ("agyOrigin", 16),
        ("project", 150),
        ("title", 96),
        ("questionHeader", 96),
        ("cwd", 4096),
        ("summary", 512),
        ("approvalTarget", 240),
        ("skipHint", 240),
        ("detail", 4096),
        ("status", 16),
        ("petActivity", 16),
        ("liveActivity", 140),
        ("sourceId", 256),
        ("sessionId", 128),
        ("nativeRevision", 128),
        ("identityHint", 240),
        ("lastUser", 250),
        ("lastAssistant", 510),
        ("turnId", 128),
        ("replyHint", 420),
    ] {
        if let Some(v) = delta[k].as_str() {
            row[k] = json!(short(v, n))
        }
    }
    match status(row) {
        "paused" | "canceled" | "cancelled" | "aborted" | "interrupted" => {
            row["petActivity"] = json!(if status(row) == "paused" {
                "paused"
            } else {
                "cancelled"
            });
            row["status"] = json!("stale");
        }
        _ => {}
    }
    if !matches!(
        status(row),
        "running" | "question" | "approval" | "done" | "error" | "stale" | "idle"
    ) {
        row["status"] = json!("error")
    }
    if status(row) == "done" {
        if let Some(seconds) = delta["turnDurationSec"].as_u64().filter(|s| *s > 0) {
            row["turnDurationSec"] = json!(seconds);
        }
    }
    if let Some(cost) = delta["costUsd"]
        .as_f64()
        .filter(|v| v.is_finite() && *v >= 0.)
    {
        row["costUsd"] = json!(cost);
    }
    for k in [
        "step",
        "transcriptRevision",
        "questionIndex",
        "questionCount",
        "total",
        "tokens",
        "quota",
        "weekly",
        "updated",
        "deadlineMs",
        "quotaAt",
        "weeklyAt",
        "resetAt",
        "weeklyResetAt",
    ] {
        if let Some(v) = delta[k].as_i64() {
            row[k] = json!(if matches!(k, "quota" | "weekly") {
                if (0..=100).contains(&v) {
                    v
                } else {
                    -1
                }
            } else {
                v.max(0)
            })
        }
    }
    if !readonly && delta.get("updated").is_none() {
        row["updated"] = json!(now())
    }
    for k in [
        "canText",
        "canSkip",
        "canReturn",
        "canReply",
        "readonly",
        "liveHook",
        "maintenance",
        "watchBound",
        "identityProbe",
    ] {
        if delta[k].is_boolean() {
            row[k] = delta[k].clone()
        }
    }
    if let Some(list) = delta["options"].as_array() {
        row["options"] = json!(list
            .iter()
            .filter_map(Value::as_str)
            .take(32)
            .filter(|s| s.chars().count() <= 512)
            .collect::<Vec<_>>())
    }
    if let Some(items) = delta["optionDescriptions"].as_array() {
        if row["options"]
            .as_array()
            .is_some_and(|labels| labels.len() == items.len())
        {
            row["optionDescriptions"] = Value::Array(
                items
                    .iter()
                    .map(|s| json!(short(s.as_str().unwrap_or_default(), 1024)))
                    .collect(),
            );
        }
    }
    if change && status(row) == "approval" && explicit_high_risk(delta) {
        row["highRisk"] = json!(true);
    }
    if status(row) == "approval"
        && delta["detail"]
            .as_str()
            .is_some_and(|s| s.chars().count() > 4096)
    {
        row["readonly"] = json!(true);
        row["detail"] = json!("参数过长，无法完整核对。请在原客户端处理。");
    }
    if readonly || row["readonly"] == true {
        row["readonly"] = json!(true);
        invalidate(row);
    } else if change
        && (waiting(row) || (matches!(status(row), "done" | "running") && row["canReply"] == true))
    {
        if waiting(row) {
            // Locally issued request tokens end in the issuing sequence.
            // Desktop offers receive their sequence at authenticated ingress.
            if let Some(order) = review::local_order(&token) {
                row["queueOrder"] = json!(order);
            }
        }
        row["request"] = json!(token);
        row["relay"] = json!(if status(row) == "running" {
            "steer"
        } else {
            ""
        })
    }
}
impl Hub {
    fn changed(&mut self) {
        self.revision += 1
    }
    fn token(&mut self) -> String {
        self.seq += 1;
        format!("{}-{:06x}", std::process::id(), self.seq)
    }
    fn shown(&self) -> &HashMap<String, Entry> {
        if self.testing {
            &self.demo
        } else {
            &self.items
        }
    }
    fn visible_mut(&mut self) -> &mut HashMap<String, Entry> {
        if self.testing {
            &mut self.demo
        } else {
            &mut self.items
        }
    }
    fn prune(&mut self, observer: bool, limit: usize) {
        let mut keys: Vec<_> = self
            .items
            .iter()
            .filter(|(id, e)| {
                e.key.is_some() == observer
                    && e.sender.is_none()
                    && !self.queued.contains_key(*id)
                    && !self.desktop.pending(id)
                    && !original::busy(&e.row)
            })
            .map(|(k, e)| (e.row["updated"].as_u64().unwrap_or(0), k.clone()))
            .collect();
        keys.sort_unstable();
        let remove = keys.len().saturating_sub(limit);
        for (_, k) in keys.into_iter().take(remove) {
            self.timeline.forget(&k);
            self.desktop.forget(&k);
            if let Some(source) = self.items.remove(&k).and_then(|entry| entry.key) {
                self.codex_inputs.remove(&source);
            }
        }
    }
    // Account objects contain only small, normalized provider fields.
    // Repeated status-line samples must not wake every visible window.
    fn store_account(&mut self, agent: &str, data: Value) -> bool {
        let previous = self.inventory.accounts.get(agent).cloned();
        self.inventory.account(agent, data);
        previous.as_ref() != self.inventory.accounts.get(agent)
    }
    fn cancel_refresh(&mut self) {
        self.refresh_id += 1;
        self.refresh = refresh::Queue::default();
    }
    fn snapshot(&self) -> Value {
        let visible = self.cards();
        let providers = self.inventory.render(
            &visible.iter().collect::<Vec<_>>(),
            self.testing,
            self.watch.is_some(),
            now(),
        );
        let mut result = json!({"ok":true,"providers":providers,"refreshing":!self.testing && self.refresh.busy(),"refreshingAgent":self.refresh.target(),"refreshingAll":self.refresh.all(),"revision":self.revision,"notice":self.notice,"demo":self.testing,"watching":self.watch.is_some()});
        result["sessions"] = Value::Array(visible);
        desktop::decorate(self, &mut result);
        review::order(&mut result["sessions"]);
        result["pet"] = review::activity(&result["sessions"], crate::pet::skin::snapshot());
        self.timeline.decorate(&mut result);
        if let Some(rows) = result["sessions"].as_array_mut() {
            for row in rows {
                original::decorate_activity(row);
                for k in ["lastAssistant", "summary", "detail"] {
                    if let Some(Value::String(t)) = row.get_mut(k) {
                        timeline::strip_memory(t);
                    }
                }
            }
        }
        result
    }
    fn select_demo(&mut self, on: bool) -> Result<(), String> {
        if on == self.testing {
            return Ok(());
        }
        if on && (!self.queued.is_empty() || self.desktop.sending()) {
            return Err("请先取消排队中的消息".into());
        }
        if on
            && self
                .items
                .values()
                .any(|e| (e.sender.is_some() && updatable(&e.row)) || original::busy(&e.row))
        {
            return Err("请先处理正在运行的真实请求，再进入演示。".into());
        }
        self.timeline.close(None);
        self.desktop.disconnect();
        crate::codex::external::observe(!on && self.watch.is_some());
        self.cancel_refresh();
        self.testing = on;
        crate::pet::skin::demo(on);
        self.demo.clear();
        self.notice.clear();
        if on {
            self.notice = "演示数据 · 不会修改文件或联系模型".into();
            for (i,patch) in [
     json!({"agent":"Codex","project":"MindGIS","title":"底图加载与超时重试","status":"question","summary":"地图切片加载失败时，应该如何处理？","detail":"fix/tiles · 模拟提问，可直接输入处理方式。","canText":true,"options":["重试 3 次","跳过并记录","切换备用底图"],"questionHeader":"底图加载","optionDescriptions":["每隔 5 秒重新请求，恢复后继续加载。","先显示已加载的地图，记录失败的切片编号。","使用本地缓存的底图继续浏览。"],"questionIndex":1,"questionCount":1,"canSkip":true,"tokens":24680,"lastUser":"检查底图加载失败时的处理逻辑。","lastAssistant":"有两张切片请求超时。先重试还是跳过并记录？","quota":89,"weekly":86,"resetAt":now()+8160,"weeklyResetAt":now()+246300}),
     json!({"agent":"Claude Code","project":"MindGIS","title":"统一地图投影","lastUser":"把默认投影改成 Web Mercator。","status":"approval","summary":"请求修改地图的默认投影配置","canReturn":true,"approvalTarget":"编辑 · src/config/projection.ts","deadlineMs":deadline_ms(std::time::Duration::from_secs(120)),"detail":"feat/crs · src/config/projection.ts\n- previewCRS = 'EPSG:4326'\n+ previewCRS = 'EPSG:3857'","tokens":42000,"quota":63,"weekly":38,"resetAt":now()+12180,"weeklyResetAt":now()+127300}),
     json!({"agent":"ZCode","project":"标准地图","title":"图幅编号质量检查","lastUser":"检查全省图幅，列出重号和漏号。","status":"running","summary":"正在校验 1,445 幅标准地图的图幅编号","detail":"已完成 3 项，正在校验图幅编号。","step":3,"total":5,"tokens":38000,"costUsd":3.73,"quota":72,"weekly":58,"resetAt":now()+9500,"weeklyResetAt":now()+378000,"readonly":true}),
     json!({"agent":"Antigravity","project":"海洋预警","title":"近岸异常周报","lastUser":"把高优先级的记录单列一页。","status":"done","summary":"已生成本周预警报告，汇总了 18 条异常记录。","detail":"","agyOrigin":"app","sourceId":"antigravity:demo-000004","tokens":9500,"quota":84,"weekly":67,"resetAt":now()+8900,"weeklyResetAt":now()+204000,"readonly":true})
    ].into_iter().enumerate(){
      let id=format!("demo-{}",i+1);let mut row=empty(&id);merge(&mut row,&patch,self.token(),false);row["updated"]=json!(now().saturating_sub([120,300,720,1560][i]));
      if i==3{set_route(&mut row,"agyUnsupported",self.token());}
      self.demo.insert(id,Entry{row,sender:None,key:None});
    }
        }
        self.changed();
        Ok(())
    }
    fn stop_watch(&mut self) {
        crate::codex::external::observe(false);
        self.timeline.close(None);
        self.timeline.clear_outgoing();
        self.desktop.disconnect();
        self.epoch += 1;
        if let Some(w) = self.watch.take() {
            let _ = w.stop.send(());
            w.join.thread().unpark();
        }
        self.items
            .retain(|_, v| v.key.is_none() && v.row["watchBound"] != true);
        self.hidden_children.clear();
        self.codex_inputs.clear();
        self.queued.clear();
        self.cancel_refresh();
        self.inventory.accounts.clear();
        self.inventory.subscriptions.clear();
    }
    fn monitor(&mut self, on: bool) -> Result<(), String> {
        if on == self.watch.is_some() {
            return Ok(());
        }
        self.stop_watch();
        if on {
            if self.testing {
                return Err("请先退出演示，再开启本机观察。".into());
            }
            let (tx, rx) = mpsc::channel();
            let epoch = self.epoch;
            self.watch_started = now();
            let join = thread::Builder::new()
                .name("agenthub-observer".to_string())
                .spawn(move || {
                    WATCH_EPOCH.set(epoch);
                    crate::observe::run(rx);
                })
                .map_err(|e| e.to_string())?;
            let (timer, stop) = mpsc::channel();
            self.watch = Some(Watch {
                stop: tx,
                join,
                _timer: timer,
            });
            crate::codex::external::observe(true);
            if self.initialized {
                let _ = thread::Builder::new()
                    .name("agenthub-refresh".into())
                    .spawn(move || {
                        while let Err(mpsc::RecvTimeoutError::Timeout) =
                            stop.recv_timeout(std::time::Duration::from_secs(300))
                        {
                            if guard().epoch != epoch {
                                break;
                            }
                            let _ = refresh::start(refresh::Request::Background);
                        }
                    });
            }
        }
        self.changed();
        Ok(())
    }
    fn apply(&mut self, j: &Value) -> Result<(), String> {
        let id = j["id"].as_str().ok_or("缺少会话")?;
        let op = j["op"].as_str().unwrap_or_default();
        if !self.visible(id) {
            return Err("会话已变化，请重新选择。".into());
        }
        if op == "dismiss" {
            return self.dismiss_card(id);
        }
        let token = self.token();
        let demo = self.testing;
        let e = self.visible_mut().get_mut(id).ok_or("会话已结束")?;
        let r = &mut e.row;
        let request = j["request"].as_str().unwrap_or_default().to_string();
        if request.is_empty() || r["request"] != request || r["readonly"] == true {
            return Err("此操作已处理、过期或只读，请重新查看。".into());
        }
        review::check(r, j)?;
        let action = match (status(r), op) {
            ("question", "skip") if r["canSkip"] == true => Action::Skip { request },
            ("question" | "approval", "returnNative") if r["canReturn"] == true => {
                Action::ReturnNative { request }
            }
            ("approval", "approve") => Action::Approve {
                allow: j["allow"].as_bool().ok_or("必须明确选择允许或拒绝")?,
                request,
            },
            ("question" | "done" | "running", "send") => {
                let text = j["text"].as_str().ok_or("请输入回复")?;
                if text.trim().is_empty() || text.len() > 32 * 1024 || text.contains('\0') {
                    return Err("回复为空或过长".into());
                }
                if (matches!(status(r), "done" | "running") && r["canReply"] != true)
                    || (status(r) == "question"
                        && r["canText"] != true
                        && !r["options"]
                            .as_array()
                            .is_some_and(|list| list.iter().any(|v| v == text)))
                {
                    return Err("当前请求只接受指定选项".into());
                }
                Action::Send {
                    text: text.to_string(),
                    request,
                }
            }
            _ => return Err("当前会话不支持该操作".into()),
        };
        if demo {
            let response = match action {
                Action::ReturnNative { .. } => "演示 · 已交回原客户端，未作决定".into(),
                Action::Skip { .. } => "演示 · 已跳过本题".into(),
                Action::Approve { allow: true, .. } => "演示 · 已允许本次修改".into(),
                Action::Approve { allow: false, .. } => "演示 · 已拒绝修改".into(),
                Action::Send { text, .. } => {
                    if let Some(v) = crate::history::message("user", &text, now()) {
                        r["lastUser"] = v["text"].clone();
                    }
                    format!("演示 · 已收到回复：{}", short(&text, 120))
                }
            };
            merge(
                r,
                &json!({"status":"done","summary":response,"detail":"演示已完成，可以继续输入下一条消息。","canReply":true}),
                token,
                false,
            );
        } else {
            e.sender
                .as_ref()
                .ok_or("连接已关闭")?
                .send(action)
                .map_err(|_| "请求已失效")?;
            merge(
                r,
                &json!({"status":"running","summary":"已提交至连接器，等待确认…","detail":"", "liveActivity":"正在发送消息"}),
                token,
                false,
            );
        }
        self.changed();
        Ok(())
    }
}
// Bind a known source before publishing. A separate update would briefly
// render a second, unnamed card when resuming an observed conversation.
pub fn connect(agent: &str, cwd: &str, project: &str, initial: Value) -> (Connection, String) {
    mutate(|h| {
        let id = h.token();
        let (tx, rx) = mpsc::channel();
        let mut request = String::new();
        if !h.testing
            && !h.stopping
            && !h.hidden(&initial)
            && (initial["watchBound"] != true || h.watch.is_some())
        {
            let mut row = empty(&id);
            merge(
                &mut row,
                &json!({"agent":agent,"cwd":cwd,"project":project}),
                String::new(),
                false,
            );
            merge(&mut row, &initial, h.token(), false);
            request = row["request"].as_str().unwrap_or_default().to_owned();
            h.prune(false, 47);
            h.items.insert(
                id.clone(),
                Entry {
                    row,
                    sender: Some(tx),
                    key: None,
                },
            );
            h.changed()
        }
        (Connection { id, rx }, request)
    })
}
pub fn update(id: &str, delta: Value) -> String {
    mutate(|h| {
        let token = h.token();
        let Some(e) = h.items.get_mut(id) else {
            return String::new();
        };
        if e.sender.is_none() {
            return String::new();
        }
        let history_changed = delta
            .get("sourceId")
            .is_some_and(|v| v != &e.row["sourceId"]);
        merge(&mut e.row, &delta, token, false);
        if history_changed {
            h.timeline.invalidate(id);
        }
        let req = e.row["request"].as_str().unwrap_or("").to_string();
        h.changed();
        req
    })
}
// Each external write is bound to the validated local transcript identity. A
// passive row can never grant permission or answer an unrelated live question.
struct Continuation {
    native: Option<crate::acp::native::Target>,
    id: String,
    agent: String,
    cwd: String,
    session: String,
    turn: Option<String>,
    text: String,
}
// A fresh explicit ACP follow-up must revalidate the observed revision, never
// restore the session by title or select a different client from its project.
pub(crate) fn acp_observed(source: &str) -> Option<Value> {
    let h = guard();
    if h.stopping || h.testing || h.watch.is_none() {
        return None;
    }
    let mut matches = h.items.values().filter(|e| e.key.as_deref() == Some(source));
    let row = &matches.next()?.row;
    (matches.next().is_none() && status(row) == "done" && row["sourceId"] == source
        && !h.hidden(row) && row["inputSignal"] != true).then(|| row.clone())
}

pub(crate) fn native_current(target: &crate::acp::native::Target) -> bool {
    let h = guard();
    !h.stopping
        && !h.testing
        && h.watch.is_some()
        && h.items.get(&target.id).is_some_and(|e| {
            e.key.as_deref() == Some(target.source.as_str())
                && crate::acp::native::Target::from_row(&e.row).as_ref() == Some(target)
        })
}

fn route(row: &Value) -> &'static str {
    if row["inputSignal"] == true {
        return "";
    }
    if crate::acp::native::Target::from_row(row).is_some() {
        return "resume";
    }
    let sid = row["sessionId"].as_str().unwrap_or_default();
    match row["agent"].as_str() {
        Some("Antigravity") => return antigravity::channel(row),
        Some("OpenCode")
            if status(row) == "done"
                && sid.starts_with("ses_")
                && row["sourceId"] == format!("opencode:{sid}")
                && row["turnId"].as_str().is_some_and(|v| !v.is_empty())
                && std::path::Path::new(row["cwd"].as_str().unwrap_or_default()).is_absolute() =>
        {
            return "resume"
        }
        Some("Codex") if original::target(row).is_some() => {
            if !is_uuid(sid) || status(row) == "stale" {
                return "verify";
            }
            if row["sourceId"] != format!("codex:{sid}") {
                return "";
            }
        }
        Some("Claude Code")
            if is_uuid(sid)
                && row["sourceId"] == format!("claude:{sid}")
                && std::path::Path::new(row["cwd"].as_str().unwrap_or_default()).is_absolute() => {}
        _ => return "",
    }
    match status(row) {
        "done" => "resume",
        "running" => "queue",
        _ => "",
    }
}
fn active_turn(r: &Value) -> Option<String> {
    ["verifiedTurn", "turnId"]
        .into_iter()
        .find_map(|k| r[k].as_str().filter(|s| !s.is_empty()).map(String::from))
}
fn set_route(row: &mut Value, relay: &str, request: String) {
    let editable = matches!(
        relay,
        "queue" | "resume" | "enqueue" | "delivered" | "agyResume"
    );
    row["readonly"] = json!(!editable);
    row["canReply"] = json!(editable);
    row["canText"] = json!(editable);
    row["relay"] = json!(relay);
    row["request"] = if relay.is_empty() {
        json!("")
    } else {
        json!(request)
    };
    let hint = match relay {
        "agyCheck" => "连接后可在原 Antigravity CLI 会话继续。",
        "agyChecking" => "正在核对原会话和工作目录…",
        "agyResume" => "已核对原 CLI 会话，发送后沿用该会话的上下文。",
        "agyUnsupported" => antigravity::reason(row),
        "verify" => "发送时自动核对原会话。",
        "verifying" => "正在核对 Codex 会话和工作目录…",
        "enqueue" | "delivered" => "",
        "sending" => "正在提交给原 Codex，请勿重复发送。",
        "" if row["identityHint"].as_str().is_some_and(|v| !v.is_empty()) => {
            row["identityHint"].as_str().unwrap()
        }
        "queue" => "本轮正常结束后在本机续聊。可在发送前取消。",
        "resume" if row["agent"] == "OpenCode" => "发送时通过本机 OpenCode 核对原会话和工作目录。",
        "resume" if row["agent"] == "Pi" || row["agent"] == "Step Code" => {
            "在原会话回复，工具和扩展已禁用。"
        }
        "resume" if crate::acp::native::Target::from_row(row).is_some() => {
            "发送时核对客户端版本、原会话和工作目录。"
        }
        "resume" => "在本机继续同一会话，结果在这里显示。",
        "queued" => "消息已排队，尚未发送。关闭观察或退出将取消。",
        _ if row["agent"] == "ZCode" => "可复制草稿，到 ZCode 原任务粘贴发送。",
        _ if row["agent"] == "OpenCode" => "仅可在已完成且支持恢复的本机 OpenCode 会话中回复。",
        _ if row["agent"] == "MiMo Code" || row["agent"] == "Kilo Code" => {
            "本机只读会话，请在原客户端回复。"
        }
        _ if row["sourceId"].as_str().is_some_and(|k| {
            k.starts_with("local:") || k.starts_with("hermes:") || k.starts_with("goose:")
        }) =>
        {
            "本机只读会话，请在原客户端回复。"
        }
        _ if status(row) == "stale" => "现有窗口状态未确认，请在原客户端处理。",
        _ => "无法核对本机会话标识或工作目录，请回原客户端。",
    };
    row["replyHint"] = json!(hint);
}
fn launch(c: Continuation) -> Result<(), String> {
    let res = match c.agent.as_str() {
        "Codex" => crate::codex::resume(&c.id, c.cwd, c.session, c.text, c.turn),
        "Claude Code" => crate::claude_cli::start(c.cwd, Some(c.session), c.text),
        "Antigravity" => crate::acp::resume_agy(c.cwd, c.session, c.text),
        "OpenCode" => crate::acp::resume_opencode(c.cwd, c.session, c.text, c.turn),
        _ => match c.native {
            Some(target) => crate::acp::native::resume(target, c.text),
            None => Err("客户端不支持续聊".into()),
        },
    };
    if let Err(ref msg) = res {
        mutate(|h| {
            let request = h.token();
            if let Some(e) = h.items.get_mut(&c.id).filter(|e| e.key.is_some()) {
                let mode = route(&e.row);
                set_route(&mut e.row, mode, request);
                e.row["summary"] = json!(short(msg, 220));
                h.changed();
            }
        });
    }
    res
}
fn claim(r: &mut Value, id: &str, text: String) -> Continuation {
    invalidate(r);
    r["verifyError"] = json!("");
    r["readonly"] = json!(true);
    r["summary"] = json!("正在核对原始会话…");
    if r["agent"] == "Codex" {
        r["liveActivity"] = json!("正在核对原会话");
        crate::observe::refresh_thread(r["sourceId"].as_str().unwrap_or_default());
    }
    Continuation {
        native: crate::acp::native::Target::from_row(r),
        id: id.into(),
        agent: r["agent"].as_str().unwrap_or("").into(),
        cwd: r["cwd"].as_str().unwrap_or("").into(),
        turn: active_turn(r),
        session: r["sessionId"].as_str().unwrap_or("").into(),
        text,
    }
}
impl Hub {
    fn submit(&mut self, j: &Value) -> Result<Option<Continuation>, String> {
        let id = j["id"].as_str().ok_or("缺少会话")?;
        if self.testing || self.items.get(id).is_none_or(|e| e.key.is_none()) {
            self.apply(j)?;
            return Ok(None);
        }
        if j["request"]
            .as_str()
            .is_some_and(|s| s.starts_with("desk-"))
        {
            desktop::submit(self, id, j)?;
            return Ok(None);
        }
        let token = self.token();
        let e = self.items.get(id).ok_or("此会话已经结束")?;
        let key = e.key.clone().ok_or("会话不可用")?;
        if self
            .items
            .values()
            .any(|other| other.sender.is_some() && other.row["sourceId"] == key)
        {
            return Err("已有连接，请从最新卡片回复".into());
        }
        let r = &mut self.items.get_mut(id).unwrap().row;
        if j["request"].as_str().is_none_or(str::is_empty) || r["request"] != j["request"] {
            return Err("会话状态已变化，请重新确认".into());
        }
        let mut continuation = None;
        if j["op"] == "cancelQueue" && r["relay"] == "queued" {
            self.queued.remove(id).ok_or("排队已结束")?;
            let mode = route(r);
            set_route(r, mode, token);
            r["summary"] = json!("已取消排队，未发送");
        } else {
            if r["canReply"] != true || r["readonly"] == true || j["op"] != "send" {
                return Err("当前会话无法发送".into());
            }
            let text = j["text"]
                .as_str()
                .filter(|s| !s.trim().is_empty() && s.len() <= 32768 && !s.contains('\0'))
                .ok_or("请输入有效回复")?;
            if r["relay"] != route(r) || r["sourceId"] != key {
                return Err("会话目标不一致".into());
            }
            let agent = r["agent"].as_str().unwrap_or_default();
            if self.inventory.scanned
                && !self.inventory.ready.contains(agent)
                && r["relay"] != "agyResume"
                && !(agent == "OpenCode" && r["relay"] == "resume")
                && crate::acp::native::Target::from_row(r).is_none()
            {
                if agent == "Codex" {
                    return Err(
                        "未找到本机 Codex 运行程序。请检查桌面版并刷新用量。消息未发送。".into(),
                    );
                }
                return Err(format!(
                    "未找到 {agent} CLI。请安装并登录后刷新用量，再重试。消息未发送。"
                ));
            }
            match r["relay"].as_str() {
                Some("queue") => {
                    if self.queued.len() >= 12 {
                        return Err("排队已满，请先处理已有消息".into());
                    }
                    self.queued.insert(
                        id.into(),
                        PendingReply {
                            key,
                            cwd: r["cwd"].as_str().unwrap_or("").to_owned(),
                            text: text.to_owned(),
                            turn: active_turn(r),
                            deadline: std::time::Instant::now()
                                + std::time::Duration::from_secs(1800),
                        },
                    );
                    set_route(r, "queued", token);
                    r["summary"] = json!("已排队 · 本轮结束后发送");
                }
                Some("resume" | "agyResume") => continuation = Some(claim(r, id, text.to_owned())),
                _ => return Err("请回到原会话处理".into()),
            }
        }
        self.changed();
        Ok(continuation)
    }
}
// Only an already-verified subscription can provide a transient action.
// Never use an action to start a turn or change the current reply channel.
pub(crate) fn codex_search(sid: &str, turn: &str, cwd: &str, label: &str) {
    mutate(|h| {
        if h.stopping || h.testing || h.watch.is_none() || !is_uuid(turn) {
            return;
        }
        let source = format!("codex:{sid}");
        if let Some(entry) = h.items.values_mut().find(|entry| {
            entry.key.as_deref() == Some(&source) && entry.row["cwd"] == cwd
                && entry.row["turnId"] == turn && entry.row["sessionId"] == sid
                && status(&entry.row) == "running" && entry.row["maintenance"] != true
        }) {
            entry.row["liveActivity"] = json!(label);
            entry.row["petActivity"] = json!("reading");
            h.changed();
        }
    })
}

// Match a live resolution only to the same thread, turn and tool call.
// The log may trail the server; a replay must not reopen an answered card.
fn input_key(source: &str, turn: &str, call: u64) -> u64 {
    crate::observe::hash(&(source, turn, call))
}

// Update the read-only question text and guard together. A later assistant
// message must never replace the question or grant permission to answer.
fn set_input_signal(row: &mut Value, active: &[(u64, String)]) {
    if let Some(fields) = row.as_object_mut() {
        fields.remove("inputSignal");
        fields.remove("questionPreview");
    }
    if !active.is_empty() {
        row["inputSignal"] = json!(true);
        let text = active
            .iter()
            .filter_map(|(_, body)| (!body.is_empty()).then_some(body.as_str()))
            .collect::<Vec<_>>()
            .join("\n\n");
        if !text.is_empty() {
            row["questionPreview"] = json!(short(&text, 4096));
        }
    }
}

pub(crate) fn codex_resolved(sid: &str, turn: &str, item: &str) {
    if !is_uuid(sid) || !is_uuid(turn) || item.is_empty() {
        return;
    }
    let source = format!("codex:{sid}");
    let key = input_key(&source, turn, crate::observe::hash(&item));
    mutate(|h| {
        if h.codex_resolved.len() == 256 {
            h.codex_resolved.pop_front();
        }
        h.codex_resolved.push_back(key);
        let Some(active) = h.codex_inputs.get_mut(&source) else {
            return;
        };
        let count = active.len();
        active.retain(|(id, _)| *id != key);
        if count == active.len() {
            return;
        }
        let empty = active.is_empty();
        if let Some(e) = h
            .items
            .values_mut()
            .find(|e| e.key.as_ref() == Some(&source))
        {
            if e.row["turnId"] == turn && e.row["inputSignal"] == true {
                set_input_signal(&mut e.row, active);
                h.changed();
            }
        }
        if empty {
            h.codex_inputs.remove(&source);
        }
    });
}

// A registry entry or a folder rename can bump session.time_updated. Only a
// real message in this observation period enables a new read-only card.
fn zcode_activity(key: &str, delta: &Value, started: u64, at: u64) -> bool {
    started != 0
        && key.starts_with("zcode:")
        && delta["agent"] == "ZCode"
        && delta["sourceId"] == key
        && matches!(status(delta), "running" | "done" | "error")
        && delta["zMessageAt"]
            .as_u64()
            .is_some_and(|stamp| stamp > started && stamp <= at)
}

pub fn observed(key: &str, delta: Value) {
    let continuation = mutate(|h| {
        if h.watch.is_none() || h.epoch != WATCH_EPOCH.get() || key.is_empty() {
            return None;
        }
        if delta["hiddenChild"] == true {
            h.hide_child(key);
            return None;
        }
        if h.hidden_children.contains_key(key) || h.desktop.suppressed(key, &delta) {
            return None;
        }
        let local_activity = zcode_activity(key, &delta, h.watch_started, now());
        let mut delta = h.desktop.prefer_live(key, delta);
        let id = h
            .items
            .iter()
            .find(|(_, e)| e.key.as_deref() == Some(key))
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| h.token());
        let in_use = h
            .items
            .values()
            .any(|e| e.sender.is_some() && e.row["sourceId"] == key);
        let token = h.token();
        let e = h.items.entry(id.clone()).or_insert_with(|| Entry {
            row: empty(&id),
            key: Some(key.to_owned()),
            sender: None,
        });
        if key.starts_with("zcode:")
            && crate::extra::same_workspace(
                delta["cwd"].as_str().unwrap_or_default(),
                e.row["cwd"].as_str().unwrap_or_default(),
            )
        {
            delta["cwd"] = e.row["cwd"].clone();
        }
        let before = e.row.clone();
        let row = &mut e.row;
        if [
            "sourceId",
            "lastUser",
            "lastAssistant",
            "agyOrigin",
            "status",
            "turnId",
            "transcriptRevision",
        ]
        .iter()
        .any(|k| delta.get(k).is_some_and(|v| v != &before[*k]))
            // A final text part may arrive after the status, in the same
            // second. A live desktop session supplies its own history.
            || (delta["zPartsChanged"] == true && delta["sessionId"].is_null())
            || ((key.starts_with("antigravity:")
                || key.starts_with("zcode:")
                || key.starts_with("mimocode:")
                || key.starts_with("kilo:")
                || key.starts_with("opencode:"))
                && delta["updated"] != before["updated"])
        {
            h.timeline.invalidate(&id);
        }
        for k in [
            "sessionId",
            "nativeRevision",
            "identityHint",
            "title",
            "lastUser",
            "lastAssistant",
            "turnId",
            "identityProbe",
            "agyOrigin",
        ] {
            if let Some(obj) = row.as_object_mut() {
                obj.remove(k);
            }
        }
        merge(row, &delta, String::new(), true);
        if key.starts_with("codex:") {
            h.codex_inputs.remove(key);
            let turn = row["turnId"].as_str().unwrap_or_default();
            let active = delta["pendingInputs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|part| {
                    let id = input_key(key, turn, part[0].as_u64()?);
                    if h.codex_resolved.contains(&id) {
                        return None;
                    }
                    Some((id, part[1].as_str()?.to_owned()))
                })
                .collect::<Vec<_>>();
            set_input_signal(row, &active);
            if !active.is_empty() {
                // Entries have the same lifetime as the bounded observed rows.
                h.codex_inputs.insert(key.to_owned(), active);
            }
            if row["inputSignal"] == true && !in_use && row["identityProbe"] != true {
                if let (Some(sid), Some(turn), Some(cwd)) = (
                    row["sessionId"].as_str(),
                    row["turnId"].as_str(),
                    row["cwd"].as_str(),
                ) {
                    if key.strip_prefix("codex:") == Some(sid) && is_uuid(sid) && is_uuid(turn) {
                        crate::codex::question_hint(sid, turn, cwd);
                    }
                }
            }
        }
        if key.starts_with("zcode:") {
            row["zLocalActivity"] = json!(local_activity);
        }
        if delta.get("sessionId").is_none() {
            row["sessionId"] = json!("");
        }
        if row["agent"] == "Antigravity" {
            antigravity::refresh(row, &before, token);
            if *row != before {
                h.prune(true, 148);
                h.changed()
            }
            return None;
        }
        if original::reconcile(row, &before) {
            if *row != before {
                h.changed();
            }
            return None;
        }
        let mut next = None;
        let mut relay = route(row);
        let same = before["cwd"] == row["cwd"]
            && before["nativeRevision"] == row["nativeRevision"]
            && before["sessionId"] == row["sessionId"]
            && before["sourceId"] == row["sourceId"]
            && active_turn(&before)
                .zip(active_turn(row))
                .is_none_or(|(a, b)| a == b);
        if let Some(reply) = h.queued.remove(&id) {
            if same
                && !in_use
                && !h.testing
                && !h.stopping
                && reply
                    .turn
                    .as_deref()
                    .zip(row["turnId"].as_str().filter(|s| !s.is_empty()))
                    .is_none_or(|(a, b)| a == b)
                && reply.key == key
                && row["cwd"] == reply.cwd
                && std::time::Instant::now() < reply.deadline
                && matches!(relay, "resume" | "queue")
            {
                if relay == "resume" {
                    let mut c = claim(row, &id, reply.text);
                    if reply.turn.is_some() {
                        c.turn = reply.turn;
                    }
                    next = Some(c);
                } else {
                    h.queued.insert(id.clone(), reply);
                    relay = "queued";
                    row["summary"] = json!("已排队 · 本轮结束后发送");
                }
            } else {
                row["summary"] = json!("状态已变化，排队消息已取消");
                h.notice = "会话中断、过期或目标变化，排队消息未发送".into();
            }
        }
        if next.is_none() {
            let preserve = matches!(relay, "queue" | "queued")
                || (relay == "resume" && before["updated"] == row["updated"]);
            let request = if same && preserve && before["relay"] == relay {
                before["request"].as_str().unwrap_or("").to_owned()
            } else {
                token
            };
            set_route(row, relay, request);
        }
        if *row != before {
            h.prune(true, 148);
            h.changed()
        }
        next
    });
    if let Some(c) = continuation {
        let _ = launch(c);
    }
}
pub fn report(id: &str, error: &str) {
    update(
        id,
        json!({"status":"error","summary":short(error,240),"detail":short(error,4096),"readonly":true}),
    );
    closed(id)
}
pub fn closed(id: &str) {
    mutate(|h| h.close_connection(id))
}
impl Hub {
    fn close_connection(&mut self, id: &str) {
        if self
            .items
            .get(id)
            .is_some_and(|e| self.hidden(&e.row) || e.row["watchBound"] == true)
        {
            self.timeline.forget(id);
            self.items.remove(id);
            self.changed();
            return;
        }
        if let Some(e) = self.items.get_mut(id) {
            let failure =
                (status(&e.row) == "error" && e.row["liveHook"] != true).then(|| e.row.clone());
            let source = e
                .sender
                .take()
                .and_then(|_| e.row["sourceId"].as_str().map(String::from));
            if updatable(&e.row) {
                e.row["status"] = json!("stale");
                e.row["summary"] = json!("连接已结束，请回原客户端确认。")
            }
            e.row["readonly"] = json!(true);
            invalidate(&mut e.row);
            if let Some(key) = source.filter(|k| !k.is_empty()) {
                let token = self.token();
                if let Some(original) = self
                    .items
                    .values_mut()
                    .find(|o| o.key.as_ref() == Some(&key))
                {
                    let row = &mut original.row;
                    if row["agent"] == "Antigravity" {
                        row["verified"] = json!(false);
                        row["sessionId"] = json!("");
                        set_route(row, antigravity::channel(row), token);
                        row["summary"] = json!("连接已结束，可重新连接原会话。");
                    } else if row["relay"] == ""
                        && row["summary"] == "正在核对原始会话…"
                        && route(row) == "resume"
                    {
                        set_route(row, "resume", token);
                        row["summary"] = json!("连接已结束，请确认原客户端的会话状态后再继续。");
                    }
                    // A failed resume used to be a second card. Keep its
                    // diagnostic on the reconnectable row, never its authority.
                    if let Some(failed) = failure.filter(|r| {
                        r["agent"] == row["agent"]
                            && row["agyOrigin"] != "conflict"
                            && (row["cwd"] == r["cwd"] || row["cwd"] == "")
                            && row["updated"].as_u64() <= r["updated"].as_u64()
                    }) {
                        row["verifyError"] = failed["summary"].clone();
                        row["replyHint"] = failed["summary"].clone();
                        row["summary"] = failed["summary"].clone();
                    }
                }
            }
            self.changed();
        }
    }
}
pub(crate) fn ipc_changed() {
    mutate(|h| h.changed());
}

pub fn can_receive() -> bool {
    let h = guard();
    !h.testing && !h.stopping && (QUERY.get() == 0 || QUERY.get() == h.refresh_id)
}
pub fn account(agent: &str, data: Value) {
    mutate(|h| {
        let q = QUERY.get();
        if h.stopping || h.testing || (q != 0 && q != h.refresh_id) {
            return;
        }
        if h.store_account(agent, data) {
            h.changed();
        }
    });
}

// Status line IPC carries only an invalidation event. Its payload is never
// used as account data. Stop observation before accepting any further samples.
pub(crate) fn agy_status(data: Value) {
    mutate(|h| {
        if h.watch.is_some() && !h.stopping && !h.testing && h.store_account("Antigravity", data) {
            h.changed();
        }
    });
}

fn inspect() {
    let mut next = crate::providers::detect();
    mutate(|h| {
        let id = QUERY.get();
        if h.stopping || h.testing || (id != 0 && id != h.refresh_id) {
            return;
        }
        if h.inventory.scanned == next.scanned
            && h.inventory.ready == next.ready
            && h.inventory.detected == next.detected
        {
            return;
        }
        next.subscriptions = std::mem::take(&mut h.inventory.subscriptions);
        next.accounts = std::mem::take(&mut h.inventory.accounts);
        h.inventory = next;
        h.changed();
    });
}

pub fn execute(j: Value) -> Result<Value, String> {
    let op = j["op"].as_str().ok_or("缺少操作")?;
    if op == "snapshot" {
        // Only coalesced UI wakeups opt in. Explicit reads and time-based
        // expiry use a full snapshot even if the revision has not changed.
        let mut h = guard();
        if j["ifRevision"].as_u64() == Some(h.revision) {
            return Ok(json!({"ok":true,"unchanged":true}));
        }
        let mut view = h.snapshot();
        let epoch = h.epoch;
        let outcome = h.alerts.decorate(&mut view, epoch);
        h.completion.decorate(&mut view, outcome);
        navigation::decorate(&mut view);
        let action = view["pet"]["display"]["action"].as_u64().unwrap_or(0);
        if (1..=3).contains(&action)
            && view["pet"]["pose"]
                .as_u64()
                .is_some_and(|v| (1..=3).contains(&v))
        {
            view["pet"]["pose"] = json!(action);
        }
        view["notifications"] = crate::pet::skin::notifications();
        return Ok(view);
    }
    if op == "openOriginal" {
        return navigation::open(&j);
    }
    if op == "desktopSetup" {
        return desktop::setup(&j);
    }
    if op == "historyDraft" {
        return timeline::draft(&j);
    }
    if matches!(
        op,
        "petSettings" | "notificationSettings" | "displaySettings"
    ) {
        crate::pet::skin::configure(&j)?;
        mutate(|h| h.changed());
    } else if op == "desktopRecheck" {
        desktop::recheck(&j)?;
    } else if op == "history" || op == "historyClose" {
        timeline::handle(&j)?;
    } else if op == "init" {
        if !guard().initialized {
            crate::pet::skin::load();
            let on = crate::providers::saved();
            let installed = crate::sidecar::installed();
            let codex_hook = crate::codex::external::setup::installed();
            let review = crate::sidecar::review_installed();
            let zreview = desktop::zconfig::installed();
            let zreply = desktop::zconfig::reply_installed();
            let inline = desktop::zinline::installed();
            mutate(|h| {
                h.initialized = true;
                h.desktop.installed = installed;
                h.desktop.codex_hook = codex_hook;
                h.desktop.agy_review = review;
                h.desktop.z_review = zreview;
                h.desktop.set_zreply(zreply);
                h.desktop.z_inline = inline;
                h.monitor(on)
            })?;
            if on {
                refresh::start(refresh::Request::Background)?;
            } else {
                let _ = thread::Builder::new()
                    .name("agenthub-detect".into())
                    .spawn(inspect);
            }
        }
    } else if op == "watch" {
        let on = j["enabled"].as_bool().ok_or("请指定开关")?;
        let desktop = mutate(|h| {
            h.monitor(on)?;
            Ok::<_, String>(h.initialized)
        })?;
        if desktop {
            if on {
                refresh::start(refresh::Request::Background)?;
            }
            crate::providers::remember(on)?;
        }
    } else if op == "refresh" {
        if !can_receive() {
            return Err("请先退出演示".into());
        }
        refresh::start(refresh::Request::manual(&j)?)?;
    } else if op == "checkAgy" {
        antigravity::begin(&j)?;
    } else if op == "verifyThread" {
        original::begin(&j, false)?;
    } else if op == "send" && original::is_native_send(&j) {
        original::begin(&j, true)?;
    } else if matches!(
        op,
        "send" | "cancelQueue" | "skip" | "approve" | "returnNative"
    ) {
        if let Some(next) = mutate(|h| h.submit(&j))? {
            launch(next)?;
        }
    } else if op == "start" {
        if !can_receive() {
            return Err("请先退出演示".into());
        }
        let cwd = j["cwd"].as_str().ok_or("请选择工作目录")?;
        let txt = j["text"].as_str().ok_or("请输入任务")?;
        if !std::path::Path::new(cwd).is_absolute() || !std::path::Path::new(cwd).is_dir() {
            return Err("工作目录无效，请选择本地文件夹".into());
        }
        if txt.trim().is_empty() || txt.len() > 32768 || txt.contains('\0') {
            return Err("任务为空或过长".into());
        }
        match j.get("agent").map_or(Some("Codex"), Value::as_str) {
            Some("Codex") => crate::codex::start(cwd.to_owned(), txt.to_owned())?,
            Some("Claude Code") => crate::claude_cli::start(cwd.to_owned(), None, txt.to_owned())?,
            Some(agent @ ("Antigravity" | "ZCode")) => {
                crate::acp::start(agent, cwd.to_owned(), txt.to_owned())?
            }
            _ => return Err("不支持的客户端".into()),
        }
    } else {
        mutate(|h| match op {
            "demo" => h.select_demo(j["enabled"].as_bool().ok_or("请指定开关")?),
            "dismiss" => h.apply(&j),
            "shutdown" => {
                h.stopping = true;
                h.stop_watch();
                h.timeline = timeline::State::default();
                h.items.clear();
                h.demo.clear();
                h.changed();
                Ok(())
            }
            _ => Err("不支持的操作".into()),
        })?;
    }
    Ok(json!({"ok":true}))
}

#[cfg(test)]
mod reply_tests {
    use super::*;

    #[test]
    fn zcode_activity_requires_a_new_message_in_this_task() {
        let key = "zcode:task.1";
        let mut row = json!({"agent":"ZCode","status":"done","updated":500,"sourceId":key});
        assert!(!zcode_activity(key, &row, 490, 500));
        for stamp in [0, 488, 490, 501] {
            row["zMessageAt"] = json!(stamp);
            assert!(!zcode_activity(key, &row, 490, 500));
        }
        row["zMessageAt"] = json!(499);
        assert!(zcode_activity(key, &row, 490, 500));
        assert!(!zcode_activity("zcode:other", &row, 490, 500));
        assert!(!zcode_activity(key, &row, 0, 500));
        row["status"] = json!("stale");
        assert!(!zcode_activity(key, &row, 490, 500));
    }

    #[test]
    fn duration_only_belongs_to_its_completed_turn() {
        let mut row = empty("local");
        let done = json!({"status":"done","turnDurationSec":125});
        merge(&mut row, &done, String::new(), true);
        assert_eq!(row["turnDurationSec"], 125);
        merge(&mut row, &json!({"status":"running"}), String::new(), true);
        assert!(row.get("turnDurationSec").is_none());
    }

    fn observed_hub(state: &str) -> Hub {
        let mut h = Hub::default();
        let sid = "33333333-0000-4444-8000-000000000012";
        let key = format!("codex:{sid}");
        let mut row = json!({"agent":"Codex","id":"external","sessionId":sid, "sourceId":key, "cwd":std::env::current_dir().unwrap(), "status":state});
        let mode = route(&row);
        set_route(&mut row, mode, "first".into());
        h.items.insert(
            "external".into(),
            Entry {
                row,
                key: Some(key),
                sender: None,
            },
        );
        h
    }
    fn send() -> Value {
        json!({"op":"send","id":"external","request":"first","text":"下一步"})
    }
    #[test]
    fn only_verified_turns_allow_a_continuation() {
        for s in ["question", "approval", "error", "stale"] {
            assert!(observed_hub(s).submit(&send()).is_err());
        }
        let mut h = observed_hub("done");
        h.items.get_mut("external").unwrap().row["sourceId"] = json!("codex:other");
        assert!(h.submit(&send()).is_err());
        let mut h = observed_hub("running");
        h.inventory.scanned = true;
        assert!(h.submit(&send()).is_err());
        assert!(h.queued.is_empty());
    }
    #[test]
    fn cancel_requires_fresh_request_and_disposes_of_message() {
        let mut h = observed_hub("running");
        assert!(h.submit(&send()).unwrap().is_none());
        assert!(h.submit(&send()).is_err());
        assert_eq!(h.queued.len(), 1);
        let mut cancel = json!({"id":"external","op":"cancelQueue","request":"first"});
        assert!(h.submit(&cancel).is_err());
        cancel["request"] = h.items["external"].row["request"].clone();
        assert!(h.submit(&cancel).unwrap().is_none());
        assert!(h.queued.is_empty());
        assert_eq!(h.items["external"].row["relay"], "queue");
    }
    #[test]
    fn failed_connection_releases_only_the_claimed_row_with_a_new_request() {
        let mut h = observed_hub("done");
        assert!(h.submit(&send()).unwrap().is_some());
        let key = h.items["external"].key.clone().unwrap();
        let (tx, _rx) = mpsc::channel();
        h.items.insert(
            "client".into(),
            Entry {
                row: json!({"status":"error","sourceId":key}),
                key: None,
                sender: Some(tx),
            },
        );
        h.close_connection("client");
        assert_eq!(h.items["external"].row["relay"], "resume");
        assert!(h.submit(&send()).is_err());
        let mut retry = send();
        retry["request"] = h.items["external"].row["request"].clone();
        assert!(h.submit(&retry).unwrap().is_some());
    }
}
