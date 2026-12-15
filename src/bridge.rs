//! The only owner of presentation state. Callbacks never run while the lock is held.
use serde_json::{json, Value};
use std::{
    cell::Cell,
    collections::HashMap,
    sync::{mpsc, LazyLock, Mutex, OnceLock},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Send { text: String, request: String },
    Approve { allow: bool, request: String },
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
struct Watch {
    stop: mpsc::Sender<()>,
    join: thread::JoinHandle<()>,
}
#[derive(Default)]
struct Hub {
    items: HashMap<String, Entry>,
    demo: HashMap<String, Entry>,
    testing: bool,
    watch: Option<Watch>,
    epoch: u64,
    seq: u64,
    revision: u64,
    notice: String,
    stopping: bool,
}
static STATE: LazyLock<Mutex<Hub>> = LazyLock::new(|| Mutex::new(Hub::default()));
static WAKER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
thread_local! {static WATCH_EPOCH:Cell<u64>=const {Cell::new(0)};}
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
    let (r, changed) = {
        let mut h = guard();
        let before = h.revision;
        let r = f(&mut h);
        (r, before != h.revision)
    };
    if changed {
        wake()
    }
    r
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
     "liveHook":false,"quota":-1,"updated":now(),"readonly":false,"sourceId":""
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
    row["canReply"] = json!(false);
    row["canText"] = json!(false);
    row["request"] = json!("")
}
fn merge(row: &mut Value, delta: &Value, token: String, readonly: bool) {
    let change = delta.get("status").is_some() || delta.get("request").is_some();
    if change {
        invalidate(row)
    }
    for (k, n) in [
        ("agent", 64),
        ("project", 150),
        ("cwd", 4096),
        ("summary", 350),
        ("detail", 4096),
        ("status", 16),
        ("sourceId", 256),
    ] {
        if let Some(v) = delta[k].as_str() {
            row[k] = json!(short(v, n))
        }
    }
    if !matches!(
        status(row),
        "running" | "question" | "approval" | "done" | "error" | "stale"
    ) {
        row["status"] = json!("error")
    }
    for k in ["step", "total", "tokens", "quota", "updated"] {
        if let Some(v) = delta[k].as_i64() {
            row[k] = json!(if k == "quota" {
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
    for k in ["canText", "canReply", "readonly", "liveHook"] {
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
    if readonly || row["readonly"] == true {
        row["readonly"] = json!(true);
        invalidate(row);
    } else if change && (waiting(row) || (status(row) == "done" && row["canReply"] == true)) {
        row["request"] = json!(token)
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
            .filter(|(_, e)| e.key.is_some() == observer && e.sender.is_none())
            .map(|(k, e)| (e.row["updated"].as_u64().unwrap_or(0), k.clone()))
            .collect();
        keys.sort_unstable();
        let remove = keys.len().saturating_sub(limit);
        for (_, k) in keys.into_iter().take(remove) {
            self.items.remove(&k);
        }
    }
    fn snapshot(&self) -> Value {
        let rows = self.shown();
        let mut visible: Vec<&Value> = rows
            .values()
            .filter(|e| {
                !e.key.as_ref().is_some_and(|k| {
                    rows.values()
                        .any(|r| r.sender.is_some() && r.row["sourceId"] == k.as_str())
                })
            })
            .map(|e| &e.row)
            .collect();
        visible.sort_by_key(|r| {
            (
                match status(r) {
                    "question" | "approval" => 0,
                    "error" => 1,
                    "running" => 2,
                    _ => 3,
                },
                std::cmp::Reverse(r["updated"].as_u64().unwrap_or(0)),
                r["id"].to_string(),
            )
        });
        json!({"ok":true,"revision":self.revision,"notice":self.notice,"sessions":visible,"demo":self.testing,"watching":self.watch.is_some()})
    }
    fn select_demo(&mut self, on: bool) -> Result<(), String> {
        if on == self.testing {
            return Ok(());
        }
        if on
            && self
                .items
                .values()
                .any(|e| e.sender.is_some() && updatable(&e.row))
        {
            return Err("请先处理正在运行的真实请求，再进入演示。".into());
        }
        self.testing = on;
        self.demo.clear();
        self.notice.clear();
        if on {
            self.notice = "演示数据 · 不会修改文件或联系模型".into();
            for (i,patch) in [
     json!({"agent":"Codex","project":"MindGIS","status":"question","summary":"地图切片加载失败时，应该如何处理？","detail":"fix/tiles · 模拟提问，可直接输入处理方式。","canText":true,"options":["重试 3 次","跳过并记录"],"tokens":24680,"quota":72}),
     json!({"agent":"Claude Code","project":"MindGIS","status":"approval","summary":"请求修改地图的默认投影配置","detail":"feat/crs · src/config/projection.ts\n- previewCRS = 'EPSG:4326'\n+ previewCRS = 'EPSG:3857'","tokens":42000,"quota":34}),
     json!({"agent":"ZCode","project":"标准地图","status":"running","summary":"正在校验 1,445 幅标准地图的图幅编号","detail":"已完成 3 项，正在校验图幅编号。","step":3,"total":5,"tokens":38000,"readonly":true}),
     json!({"agent":"Antigravity","project":"海洋预警","status":"done","summary":"已生成本周预警报告，汇总了 18 条异常记录。","detail":"只读示例，请回原客户端继续。","readonly":true})
    ].into_iter().enumerate(){
      let id=format!("demo-{}",i+1);let mut row=empty(&id);merge(&mut row,&patch,self.token(),false);row["updated"]=json!(now().saturating_sub([120,300,720,1560][i]));self.demo.insert(id,Entry{row,sender:None,key:None});
    }
        }
        self.changed();
        Ok(())
    }
    fn stop_watch(&mut self) {
        self.epoch += 1;
        if let Some(w) = self.watch.take() {
            let _ = w.stop.send(());
            w.join.thread().unpark();
        }
        self.items.retain(|_, v| v.key.is_none());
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
            let join = thread::Builder::new()
                .name("agenthub-observer".to_string())
                .spawn(move || {
                    WATCH_EPOCH.set(epoch);
                    crate::observe::run(rx);
                })
                .map_err(|e| e.to_string())?;
            self.watch = Some(Watch { stop: tx, join });
        }
        self.changed();
        Ok(())
    }
    fn apply(&mut self, j: &Value) -> Result<(), String> {
        let id = j["id"].as_str().ok_or("缺少会话")?;
        let op = j["op"].as_str().unwrap_or_default();
        let token = self.token();
        let demo = self.testing;
        let e = self.visible_mut().get_mut(id).ok_or("会话已结束")?;
        if op == "dismiss" {
            if updatable(&e.row) {
                return Err("请先完成或拒绝当前请求".into());
            }
            self.visible_mut().remove(id);
            self.changed();
            return Ok(());
        }
        let r = &mut e.row;
        let request = j["request"].as_str().unwrap_or_default().to_string();
        if request.is_empty() || r["request"] != request || r["readonly"] == true {
            return Err("此操作已处理、过期或只读，请重新查看。".into());
        }
        let action = match (status(r), op) {
            ("approval", "approve") => Action::Approve {
                allow: j["allow"].as_bool().ok_or("必须明确选择允许或拒绝")?,
                request,
            },
            ("question", "send") | ("done", "send") => {
                let text = j["text"].as_str().ok_or("请输入回复")?;
                if text.trim().is_empty() || text.len() > 32 * 1024 || text.contains('\0') {
                    return Err("回复为空或过长".into());
                }
                if (status(r) == "done" && r["canReply"] != true)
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
                Action::Approve { allow: true, .. } => "演示 · 已允许本次修改".into(),
                Action::Approve { allow: false, .. } => "演示 · 已拒绝修改".into(),
                Action::Send { text, .. } => format!("演示 · 已收到回复：{}", short(&text, 120)),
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
                &json!({"status":"running","summary":"已提交至连接器，等待确认…","detail":""}),
                token,
                false,
            );
        }
        self.changed();
        Ok(())
    }
}
pub fn connect(agent: &str, cwd: &str, project: &str) -> Connection {
    mutate(|h| {
        let id = h.token();
        let (tx, rx) = mpsc::channel();
        if !h.testing && !h.stopping {
            let mut row = empty(&id);
            merge(
                &mut row,
                &json!({"agent":agent,"cwd":cwd,"project":project}),
                String::new(),
                false,
            );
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
        Connection { id, rx }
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
        merge(&mut e.row, &delta, token, false);
        let req = e.row["request"].as_str().unwrap_or("").to_string();
        h.changed();
        req
    })
}
pub fn observed(key: &str, delta: Value) {
    mutate(|h| {
        if h.watch.is_none() || h.epoch != WATCH_EPOCH.get() || key.is_empty() {
            return;
        }
        let id = h
            .items
            .iter()
            .find(|(_, e)| e.key.as_deref() == Some(key))
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| h.token());
        let e = h.items.entry(id.clone()).or_insert_with(|| Entry {
            row: empty(&id),
            key: Some(key.to_owned()),
            sender: None,
        });
        let before = e.row.clone();
        merge(&mut e.row, &delta, String::new(), true);
        if e.row != before {
            h.prune(true, 48);
            h.changed()
        }
    })
}
pub fn report(id: &str, error: &str) {
    update(
        id,
        json!({"status":"error","summary":short(error,240),"detail":short(error,4096),"readonly":true}),
    );
    closed(id)
}
pub fn closed(id: &str) {
    mutate(|h| {
        if let Some(e) = h.items.get_mut(id) {
            e.sender = None;
            if updatable(&e.row) {
                e.row["status"] = json!("stale");
                e.row["summary"] = json!("连接已结束，请回原客户端确认。")
            }
            e.row["readonly"] = json!(true);
            invalidate(&mut e.row);
            h.changed();
        }
    })
}
pub fn can_receive() -> bool {
    let h = guard();
    !h.testing && !h.stopping
}
pub fn execute(j: Value) -> Result<Value, String> {
    let op = j["op"].as_str().ok_or("缺少操作")?;
    if op == "snapshot" {
        return Ok(guard().snapshot());
    }
    if op == "start" {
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
        crate::codex::start(cwd.to_owned(), txt.to_owned())?;
    } else {
        mutate(|h| match op {
            "demo" => h.select_demo(j["enabled"].as_bool().ok_or("请指定开关")?),
            "watch" => h.monitor(j["enabled"].as_bool().ok_or("请指定开关")?),
            "dismiss" | "send" | "approve" => h.apply(&j),
            "shutdown" => {
                h.stopping = true;
                h.stop_watch();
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
