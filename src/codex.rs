//! Managed Codex threads. A private stdio process is the only authority for a
//! connection. Completed external threads can be resumed via the same CLI.
pub(crate) mod activity;
pub(crate) mod external;
pub(crate) use external::{live_status, question_hint};
mod observed;
mod prompt;
mod resume;
pub use observed::{send_observed, verify_observed, Submission, VerifiedThread};
pub(crate) use resume::is_thread_id;
pub(crate) mod transport;
use self::{
    prompt::{Prompt, UNSUPPORTED},
    transport::{Event, Transport},
};
use crate::bridge::{self, Action, Connection};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    thread,
    time::{Duration, Instant},
};

type Failure = &'static str;
const INTERRUPTED: Failure = "Codex 本轮已中断。";
const BAD_REPLY: Failure = "Codex 返回了无法确认的会话或请求信息，已停止发送。";
const DEADLINE: Failure = "Codex 等待超时，未自动重试。请核实原会话。";
const HANDSHAKE: Duration = Duration::from_secs(60);
const INACTIVE: Duration = Duration::from_secs(30 * 60);
const IDLE: Duration = Duration::from_secs(15 * 60);

pub(crate) fn available() -> bool {
    transport::executable().is_some()
}

pub fn start(cwd: String, text: String) -> Result<(), String> {
    launch(cwd, None, text, None)
}

/// Preserve the last verified turn across a UI delay or a local queue.
/// An unrelated new turn invalidates the pending continuation.
pub fn resume(
    card: &str,
    cwd: String,
    thread_id: String,
    text: String,
    expected_turn: Option<String>,
) -> Result<(), String> {
    if !is_thread_id(&thread_id)
        || expected_turn
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 256)
    {
        return Err(BAD_REPLY.into());
    }
    launch(cwd, Some((card, thread_id)), text, expected_turn)
}

fn launch(
    cwd: String,
    origin: Option<(&str, String)>,
    text: String,
    expected_turn: Option<String>,
) -> Result<(), String> {
    let dir = Path::new(&cwd);
    if !dir.is_absolute()
        || !dir.is_dir()
        || text.trim().is_empty()
        || text.len() > 32768
        || text.contains('\0')
    {
        return Err("请选择有效的项目目录并填写消息。".into());
    }
    let (Connection { id, rx }, target, lease, shadow) = if let Some((card, sid)) = origin {
        let lease = resume::Lease::claim(&sid)?;
        let (connection, shadow) = bridge::borrow_codex(card, &cwd, &sid)?;
        (connection, Some(sid), Some(lease), Some(shadow))
    } else {
        let project = dir.file_name().and_then(|n| n.to_str()).unwrap_or(&cwd);
        let (connection, _) = bridge::connect("Codex", &cwd, project, Value::Null);
        (connection, None, None, None)
    };
    if id.is_empty()
        || matches!(
            rx.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        )
    {
        let error = "无法建立新的 Codex 会话。";
        finish(&id, shadow.as_deref(), Err(error));
        return Err(error.into());
    }
    let key = id.clone();
    let observer = shadow.clone();
    thread::Builder::new()
        .name("codex-session".into())
        .spawn(move || {
            let result = Transport::open(Path::new(&cwd), rx).and_then(|io| {
                let mut driver = Driver::new(&key, &cwd, io);
                driver.previous = expected_turn;
                driver.run(target, lease, text)
            });
            finish(&key, observer.as_deref(), result);
        })
        .map_err(|_| {
            let error = "无法启动 Codex 工作线程。";
            finish(&id, shadow.as_deref(), Err(error));
            error.to_owned()
        })?;
    Ok(())
}

fn finish(id: &str, shadow: Option<&str>, result: Result<Option<Value>, Failure>) {
    let patch = match result {
        Ok(Some(done)) => done,
        Ok(None) => Value::Null,
        Err(INTERRUPTED) => json!({"status":"cancelled","summary":INTERRUPTED,"readonly":true}),
        Err(e) => json!({"status":"error","summary":e,"detail":e,"readonly":true}),
    };
    if let Some(shadow) = shadow {
        bridge::release_codex(id, shadow, patch);
    } else {
        if !patch.is_null() {
            bridge::update(id, patch);
        }
        bridge::closed(id);
    }
}

fn identifier(v: &Value) -> Result<String, Failure> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .map(str::to_owned)
        .ok_or(BAD_REPLY)
}

fn plan(value: &Value) -> Option<Value> {
    let steps = value.as_array()?;
    if steps.is_empty() {
        return Some(json!({"total":0,"step":0}));
    }
    let mut count = 0;
    let mut current = None;
    let mut detail = String::new();
    for s in steps {
        let text = s["step"].as_str()?;
        let prefix = match s["status"].as_str()? {
            "completed" => {
                count += 1;
                "已完成"
            }
            "inProgress" => {
                current = Some(text);
                "进行中"
            }
            "pending" => "待执行",
            _ => return None,
        };
        if detail.len() < 4096 {
            detail.push_str(&format!("{prefix}　{text}\n"))
        }
    }
    Some(
        json!({"step":count,"total":steps.len(),"summary":current.unwrap_or("计划已更新"),"detail":detail}),
    )
}

#[derive(Clone, Copy)]
enum Rpc {
    Init,
    Start,
    Read,
    Latest,
    Resume,
    Verify,
    Turn,
    Steer,
}

impl Rpc {
    fn method(self) -> &'static str {
        match self {
            Self::Init => "initialize",
            Self::Start => "thread/start",
            Self::Read => "thread/read",
            Self::Latest | Self::Verify => "thread/turns/list",
            Self::Resume => "thread/resume",
            Self::Turn => "turn/start",
            Self::Steer => "turn/steer",
        }
    }
}

fn sandbox(r: &Value) -> Result<(), Failure> {
    if r["sandbox"]["type"] != "readOnly"
        || r["sandbox"]["networkAccess"] != false
        || !matches!(
            r["approvalPolicy"].as_str(),
            Some("on-request" | "untrusted")
        )
        || r["approvalsReviewer"] != "user"
    {
        return Err("Codex 没有确认安全的只读沙箱和人工审批策略，已停止。");
    }
    Ok(())
}

enum Session {
    Managed,
    Borrowed,
    Finished(Value),
}

// A very short turn can finish before turn/start is acknowledged. Keep only
// public answer text and the terminal status until the response binds an id.
// Never expose a speculative turn or let another turn's end release the writer.
#[derive(Default)]
struct EarlyTurn {
    answer: Option<String>,
    final_ms: Option<u64>,
    terminal: Option<Value>,
}

// Delayed receipts must not retain the whole item list or command output.
fn receipt(turn: &Value) -> Result<Value, Failure> {
    let mut receipt = json!({"status":identifier(&turn["status"])?,
        "durationMs":turn["durationMs"].as_u64()});
    for field in ["startedAt", "completedAt"] {
        if let Some(value) = turn[field].as_u64() {
            receipt[field] = json!(value);
        }
    }
    Ok(receipt)
}

fn final_ms(item: &Value, start: &Value) -> Option<u64> {
    if item["type"] != "agentMessage" || item["phase"] != "final_answer"
        || item["delivery"] == "async" || item["questions"].as_array().is_some_and(|v| !v.is_empty())
        || crate::history::compaction_output(item)
    {
        return None;
    }
    let at = item["startedAtMs"].as_u64().or_else(|| start.as_u64())?;
    (at > 0 && item["completedAtMs"].as_u64().is_none_or(|end| at <= end)).then_some(at)
}

fn work_seconds(turn: &Value, begin: Option<u64>, answer: Option<u64>) -> Option<u64> {
    let unix_ms = |t: &Value| t.as_u64().filter(|n| *n > 0)?.checked_mul(1000);
    let answer = answer.or_else(|| turn["items"].as_array()?.iter().rev()
        .find_map(|item| final_ms(item, &Value::Null)));
    crate::observe::codex_work_seconds(
        unix_ms(&turn["startedAt"]).or(begin), answer, unix_ms(&turn["completedAt"]),
        turn["durationMs"].as_u64(),
    )
}

#[derive(Default)]
struct Starting(HashMap<String, EarlyTurn>);

impl Starting {
    fn notice(&mut self, msg: &Value) -> Result<(), Failure> {
        let p = &msg["params"];
        let id = match msg["method"].as_str() {
            Some("turn/completed") => identifier(&p["turn"]["id"])?,
            Some("item/completed")
                if p["item"]["type"] == "agentMessage"
                    && !crate::history::compaction_output(msg)
                    && !crate::history::compaction_output(p)
                    && displayed_answer(&p["item"]).is_some() =>
            {
                identifier(&p["turnId"])?
            }
            _ => return Ok(()),
        };
        if self.0.len() >= 4 && !self.0.contains_key(&id) {
            return Err(BAD_REPLY);
        }
        let early = self.0.entry(id).or_default();
        if early.terminal.is_none() {
            if msg["method"] == "turn/completed" {
                early.terminal = Some(receipt(&p["turn"])?);
            } else {
                early.final_ms = final_ms(&p["item"], &Value::Null).or(early.final_ms);
                early.answer = displayed_answer(&p["item"]).map(str::to_owned);
            }
        }
        Ok(())
    }

    fn acknowledge(&mut self, id: &str) -> EarlyTurn {
        std::mem::take(&mut self.0).remove(id).unwrap_or_default()
    }
}

struct Driver<'a> {
    id: &'a str,
    cwd: &'a str,
    io: Transport,
    thread_id: String,
    lease: Option<resume::Lease>,
    session: Session,
    target: Option<String>,
    previous: Option<String>,
    writer_waits: usize,
    provider: String,
    pending_text: String,
    turn_id: Option<String>,
    begin_ms: Option<u64>,
    answer_ms: Option<u64>,
    serial: u64,
    waiting: Option<Rpc>,
    steer: Option<String>,
    starting: Starting,
    completed: Option<Value>,
    deadline: Instant,
    reply: Option<String>,
    prompts: VecDeque<Prompt>,
    changes: HashMap<String, String>,
    output: String,
}

impl<'a> Driver<'a> {
    fn new(id: &'a str, cwd: &'a str, io: Transport) -> Self {
        Self {
            id,
            cwd,
            io,
            thread_id: String::new(),
            lease: None,
            session: Session::Managed,
            target: None,
            previous: None,
            writer_waits: 0,
            provider: String::new(),
            pending_text: String::new(),
            turn_id: None,
            begin_ms: None,
            answer_ms: None,
            serial: 0,
            waiting: None,
            steer: None,
            starting: Starting::default(),
            completed: None,
            deadline: Instant::now(),
            reply: None,
            prompts: VecDeque::new(),
            changes: HashMap::new(),
            output: String::new(),
        }
    }
    fn call(&mut self, rpc: Rpc, params: Value) -> Result<(), Failure> {
        self.serial += 1;
        if self.waiting.is_some() {
            return Err(BAD_REPLY);
        }
        self.waiting = Some(rpc);
        self.deadline = Instant::now() + HANDSHAKE;
        self.io
            .send(json!({"id":self.serial,"method":rpc.method(),"params":params}))
    }
    fn run(
        mut self,
        target: Option<String>,
        lease: Option<resume::Lease>,
        text: String,
    ) -> Result<Option<Value>, Failure> {
        if target.is_some() {
            self.session = Session::Borrowed;
        }
        self.target = target;
        self.lease = lease;
        self.pending_text = text;
        bridge::update(self.id, json!({"summary":"正在连接本机 Codex…","liveActivity":"正在连接 Codex"}));
        self.call(Rpc::Init,json!({
            "clientInfo":{"name":"agenthub","title":"AgentHub","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true,
                "optOutNotificationMethods":["item/agentMessage/delta","item/commandExecution/outputDelta",
                "item/fileChange/outputDelta","item/reasoning/textDelta","item/reasoning/summaryTextDelta"]}
        }))?;
        loop {
            if let Session::Finished(patch) = self.session {
                return Ok(Some(patch));
            }
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                if matches!(self.session, Session::Borrowed) {
                    if let Some(done) = self.completed.take() {
                        self.complete(&done, true)?;
                        continue;
                    }
                }
                if self.writer_waits != 0 && self.target.is_some() && self.waiting.is_none() {
                    self.latest(Rpc::Latest)?;
                    continue;
                }
                return self.timeout().map(|()| None);
            }
            let event = match self.io.recv(remaining) {
                Err(_) if Instant::now() >= self.deadline => continue,
                other => other?,
            };
            match event {
                Event::End => return Ok(None),
                Event::Failed(e) => return Err(e),
                Event::Action(a) => self.action(a)?,
                Event::Rpc(msg) if msg.get("method").is_some() => self.notify(&msg)?,
                Event::Rpc(msg) => self.response(&msg)?,
            }
        }
    }
    fn timeout(&self) -> Result<(), Failure> {
        if self.reply.is_some() {
            bridge::update(
                self.id,
                json!({"status":"done","canReply":false,"readonly":true,
                "summary":"本轮已完成，空闲连接已释放。"}),
            );
            Ok(())
        } else {
            Err(DEADLINE)
        }
    }
    fn turn(&mut self, text: String) -> Result<(), Failure> {
        self.reply = None;
        self.steer = None;
        self.output.clear();
        self.changes.clear();
        bridge::update(
            self.id,
            json!({"summary":"等待 Codex 接收新一轮…","liveActivity":"正在发送消息","detail":"","step":0,"total":0}),
        );
        self.pending_text = text;
        self.call(Rpc::Turn,json!({"threadId":self.thread_id,"input":[{"type":"text","text":self.pending_text,"text_elements":[]}]}))
    }
    fn response(&mut self, msg: &Value) -> Result<(), Failure> {
        if msg["id"] != self.serial {
            return Err(BAD_REPLY);
        }
        let rpc = self.waiting.take().ok_or(BAD_REPLY)?;
        if matches!(rpc, Rpc::Steer) {
            let accepted = msg.get("error").is_none()
                && self
                    .turn_id
                    .as_ref()
                    .is_some_and(|id| msg["result"]["turnId"] == *id);
            let submitted = std::mem::take(&mut self.pending_text);
            if accepted {
                bridge::chat(self.id, "user", &submitted);
            }
            if let Some(done) = self.completed.take() {
                return self.complete(&done, !accepted);
            }
            if self.prompts.is_empty() {
                self.ready(if accepted {
                    "Codex 已接收本轮补充消息"
                } else {
                    "未确认补充消息，请核对当前回合后重试"
                })?;
            }
            return Ok(());
        }
        if msg.get("error").is_some() {
            // A different app-server may retain write ownership briefly after
            // turn/completed. Only retry an explicit refusal, never turn/start.
            if matches!(rpc, Rpc::Resume)
                && msg["error"]["code"] == -32600
                && self.target.as_ref().is_some_and(|id| {
                    msg["error"]["message"] == format!("thread {id} already has an active writer")
                })
            {
                let Some(delay) = [1, 2, 4, 8, 15].get(self.writer_waits) else {
                    return Err("原客户端仍占用会话，消息未发送。请先关闭原会话后重试。");
                };
                if self.writer_waits == 0 {
                    bridge::update(
                        self.id,
                        json!({"summary":"原客户端占用会话，请关闭原会话。待释放后发送，最多等待 30 秒。"}),
                    );
                }
                self.writer_waits += 1;
                self.deadline = Instant::now() + Duration::from_secs(*delay);
                return Ok(());
            }
            // A provider error can contain submitted data or account details.
            return Err(match rpc {
                Rpc::Init => "Codex 初始化失败，请检查版本与登录状态。",
                Rpc::Start => "创建 Codex 线程失败，请检查项目目录、沙箱及权限配置。",
                Rpc::Turn => "Codex 拒绝了启动回合的请求，请检查登录、模型和额度。",
                Rpc::Latest | Rpc::Verify => "无法核对原会话的最新回合，请更新本机 Codex 后重试。",
                _ => "Codex 无法恢复原会话，请检查本机账号、工作目录和 Codex 版本。未发送消息。",
            });
        }
        let r = &msg["result"];
        if !r.is_object() {
            return Err(BAD_REPLY);
        }
        match rpc {
            Rpc::Init => {
                self.io.send(json!({"method":"initialized"}))?;
                if let Some(id) = &self.target {
                    self.call(Rpc::Read, json!({"threadId":id,"includeTurns":false}))
                } else {
                    let mut params = Self::settings();
                    params["cwd"] = json!(self.cwd);
                    params["ephemeral"] = json!(false);
                    if cfg!(target_os = "linux") {
                        // Isolated protocol tests on Linux do not need a tool environment.
                        params["environments"] = json!([]);
                    }
                    self.call(Rpc::Start, params)
                }
            }
            Rpc::Read => {
                let id = self.target.as_deref().ok_or(BAD_REPLY)?;
                resume::check_thread(&r["thread"], id, self.cwd, false)?;
                self.provider = identifier(&r["thread"]["modelProvider"])?;
                self.latest(Rpc::Latest)
            }
            Rpc::Latest => {
                let latest = resume::latest_completed(r)?;
                if self.previous.as_ref().is_some_and(|prior| prior != &latest) {
                    return Err("原会话刚刚新增了回合，本次回复未发送，请刷新后重试。");
                }
                self.previous = Some(latest);
                // Do not supply path, history or a cwd override: those can
                // conceal a different thread or a changed working directory.
                let mut params = Self::settings();
                params["threadId"] = json!(self.target);
                params["excludeTurns"] = json!(true);
                self.call(Rpc::Resume, params)
            }
            Rpc::Resume => {
                sandbox(r)?;
                resume::check_resume(
                    r,
                    self.target.as_deref().ok_or(BAD_REPLY)?,
                    self.cwd,
                    &self.provider,
                )?;
                self.latest(Rpc::Verify)
            }
            Rpc::Verify => {
                let last = resume::latest_completed(r)?;
                if self.previous.as_ref() != Some(&last) {
                    return Err("原会话刚刚新增了回合，本次回复未发送，请刷新后重试。");
                }
                self.thread_id = self.target.take().ok_or(BAD_REPLY)?;
                let text = std::mem::take(&mut self.pending_text);
                self.turn(text)
            }
            Rpc::Start => {
                sandbox(r)?;
                self.thread_id = identifier(&r["thread"]["id"])?;
                self.lease = Some(resume::Lease::claim(&self.thread_id)?);
                bridge::update(
                    self.id,
                    json!({"sourceId":format!("codex:{}",self.thread_id.to_ascii_lowercase())}),
                );
                let text = std::mem::take(&mut self.pending_text);
                self.turn(text)
            }
            Rpc::Turn => {
                let id = identifier(&r["turn"]["id"])?;
                if r["turn"]["status"] != "inProgress" || self.previous.as_ref() == Some(&id) {
                    return Err(BAD_REPLY);
                }
                let early = self.starting.acknowledge(&id);
                self.turn_id = Some(id);
                self.begin_ms = r["turn"]["startedAt"].as_u64().filter(|n| *n > 0)
                    .and_then(|n| n.checked_mul(1000));
                self.answer_ms = early.final_ms;
                // Only show a submitted input once Codex has acknowledged the turn.
                bridge::chat(self.id, "user", &std::mem::take(&mut self.pending_text));
                if let Some(text) = early.answer {
                    self.item(&json!({"type":"agentMessage","text":text}), true)?;
                }
                if let Some(done) = early.terminal {
                    return self.complete(&done, false);
                }
                self.ready("Codex 已开始处理…")
            }
            Rpc::Steer => unreachable!(),
        }
    }
    fn settings() -> Value {
        json!({"approvalPolicy":"on-request","approvalsReviewer":"user",
            "sandbox":"read-only","config":{"features.default_mode_request_user_input":true}})
    }
    fn latest(&mut self, rpc: Rpc) -> Result<(), Failure> {
        self.call(rpc,json!({"threadId":self.target,"limit":1,"sortDirection":"desc","itemsView":"notLoaded"}))
    }
    fn ready(&mut self, label: &str) -> Result<(), Failure> {
        if self.waiting.is_some() {
            return Ok(());
        }
        self.deadline = Instant::now() + INACTIVE;
        let token = bridge::update(
            self.id,
            json!({"status":"running","canReply":true,"summary":label,"petActivity":"thinking",
                   "turnId":self.turn_id}),
        );
        if token.is_empty() {
            return Err(BAD_REPLY);
        }
        self.steer = Some(token);
        Ok(())
    }
    fn action(&mut self, action: Action) -> Result<(), Failure> {
        if let Some(p) = self.prompts.front_mut() {
            if let Some(step) = p.answer(&action) {
                if let prompt::Step::Reply(result) = step {
                    self.io.send(result)?;
                    self.prompts.pop_front();
                }
                if let Action::Send { text, .. } = &action {
                    bridge::chat_ephemeral(self.id, "user", text);
                }
                self.show_next("决定已发出，等待执行结果…")?;
            }
        } else if let Action::Send { text, request } = action {
            if self.reply.as_ref() == Some(&request)
                && !request.is_empty()
                && !text.trim().is_empty()
            {
                self.turn(text)?
            } else if self.steer.as_ref() == Some(&request)
                && !request.is_empty()
                && self.turn_id.is_some()
                && self.waiting.is_none()
                && !text.trim().is_empty()
            {
                self.steer = None;
                self.pending_text = text;
                self.call(
                    Rpc::Steer,
                    json!({"threadId":self.thread_id,"expectedTurnId":self.turn_id,
                    "input":[{"type":"text","text":self.pending_text,"text_elements":[]}]}),
                )?;
            }
        }
        Ok(())
    }
    fn show_next(&mut self, label: &str) -> Result<(), Failure> {
        if self.waiting.is_none() {
            self.deadline = Instant::now() + INACTIVE;
        }
        self.steer = None;
        if let Some(p) = self.prompts.front_mut() {
            if p.card["status"] == "question" {
                if let Some(question) = p.card["summary"].as_str() {
                    bridge::chat_ephemeral(self.id, "assistant", question);
                }
            }
            p.token = bridge::update(self.id, p.card.take());
            if p.token.is_empty() {
                return Err(BAD_REPLY);
            }
        } else {
            bridge::update(
                self.id,
                json!({"status":"running","summary":label,"detail":""}),
            );
            self.ready(label)?;
        }
        Ok(())
    }
    fn notify(&mut self, msg: &Value) -> Result<(), Failure> {
        let m = msg["method"].as_str().ok_or(BAD_REPLY)?;
        let p = &msg["params"];
        let request = msg.get("id").is_some();
        if m == "account/rateLimits/updated" && !request {
            let patch = crate::usage::codex_limits(&p["rateLimits"], bridge::now());
            if patch.as_object().is_some_and(|o| !o.is_empty()) {
                bridge::account("Codex", patch.clone());
                bridge::update(self.id, patch);
            }
            return Ok(());
        }
        if self.thread_id.is_empty() || p["threadId"] != self.thread_id {
            return if request { Err(UNSUPPORTED) } else { Ok(()) };
        }
        if m == "serverRequest/resolved" && !request {
            if let Some(index) = self.prompts.iter().position(|a| a.rpc == p["requestId"]) {
                self.prompts.remove(index);
                if index == 0 {
                    self.show_next("请求已关闭，等待本轮结果…")?
                }
            }
            return Ok(());
        }
        let matches = self.turn_id.as_ref().is_some_and(|id| p["turnId"] == *id);
        if request {
            if !matches
                || self.prompts.len() >= 8
                || self.prompts.iter().any(|s| s.rpc == msg["id"])
            {
                return Err(UNSUPPORTED);
            }
            let prompt = Prompt::parse(msg, &self.changes)?;
            self.prompts.push_back(prompt);
            if self.prompts.len() == 1 {
                self.show_next("")?
            }
            return Ok(());
        }
        if m == "thread/closed" {
            return Err(transport::DISCONNECTED);
        }
        if self.turn_id.is_none() {
            if matches!(self.waiting, Some(Rpc::Turn)) {
                return self.starting.notice(msg);
            }
            return Ok(());
        }
        if m == "turn/completed" {
            if p["turn"]["id"] == *self.turn_id.as_ref().unwrap() {
                if matches!(self.waiting, Some(Rpc::Steer)) {
                    self.completed = Some(receipt(&p["turn"])?);
                    if matches!(self.session, Session::Borrowed) {
                        self.deadline = self.deadline.min(Instant::now() + Duration::from_secs(1));
                    }
                } else {
                    self.complete(&p["turn"], false)?;
                }
            }
            return Ok(());
        }
        if !matches {
            return Ok(());
        }
        if self.prompts.is_empty() && self.waiting.is_none() {
            self.deadline = Instant::now() + INACTIVE
        }
        match m {
            "thread/tokenUsage/updated" => {
                if let Some(n) = p["tokenUsage"]["total"]["totalTokens"].as_u64() {
                    bridge::update(self.id, json!({"tokens":n}));
                }
            }
            "turn/plan/updated" => {
                if let Some(mut patch) = plan(&p["plan"]) {
                    if !self.prompts.is_empty() {
                        patch = json!({"step":patch["step"],"total":patch["total"]});
                    } else {
                        patch["petActivity"] = json!("thinking");
                        patch["liveActivity"] = json!("正在更新计划");
                    }
                    bridge::update(self.id, patch);
                }
            }
            "item/started" | "item/completed"
                if !crate::history::compaction_output(msg)
                    && !crate::history::compaction_output(p) =>
            {
                self.answer_ms = final_ms(&p["item"], &p["startedAtMs"]).or(self.answer_ms);
                self.item(&p["item"], m == "item/completed")?
            }
            _ => {}
        }
        Ok(())
    }
    fn item(&mut self, item: &Value, done: bool) -> Result<(), Failure> {
        let show = self.prompts.is_empty();
        let kind = item["type"].as_str().unwrap_or_default();
        let phase = match kind {
            "reasoning" | "plan" => "thinking",
            "webSearch" | "imageView" => "reading",
            "agentMessage" | "fileChange" | "imageGeneration" => "writing",
            "commandExecution" | "mcpToolCall" | "dynamicToolCall" | "collabAgentToolCall" => {
                "executing"
            }
            _ => "",
        };
        let activity = match kind {
            _ if activity::search_item(item) => activity::web(item, done),
            _ if done => "正在思考".into(),
            "commandExecution" => "正在运行命令".into(),
            "fileChange" => "正在编辑文件".into(),
            "plan" => "正在更新计划".into(),
            "imageView" => "正在查看图片".into(),
            "imageGeneration" => "正在生成图片".into(),
            _ => activity::phase(phase).into(),
        };
        let summary = match kind {
            "agentMessage" if done => {
                let Some(text) = displayed_answer(item) else {
                    return Ok(());
                };
                bridge::chat(self.id, "assistant", text);
                self.output = text.chars().take(4096).collect();
                self.output.lines().next().unwrap_or("Codex 返回了消息")
            }
            "commandExecution" if !done => "正在运行命令…",
            "mcpToolCall" if !done => "正在调用工具…",
            "fileChange" => {
                let id = identifier(&item["id"])?;
                if done {
                    self.changes.remove(&id);
                    if show {
                        bridge::update(self.id, json!({"petActivity":"thinking","liveActivity":activity}));
                    }
                    return Ok(());
                }
                if self.changes.len() < 16
                    && item["changes"].as_array().is_some_and(|a| !a.is_empty())
                {
                    let preview = item["changes"].to_string();
                    if preview.len() <= 16384 {
                        self.changes.insert(id, preview);
                    }
                }
                "正在准备文件修改…"
            }
            _ => {
                if show && (!phase.is_empty() || activity::search_item(item)) {
                    let pose = if done { "thinking" } else { phase };
                    bridge::update(self.id, json!({"petActivity":pose,"liveActivity":activity}));
                }
                return Ok(());
            }
        };
        if show && !summary.is_empty() {
            bridge::update(
                self.id,
                json!({"summary":summary.chars().take(140).collect::<String>(),"petActivity":phase,"liveActivity":activity}),
            );
        }
        Ok(())
    }
    fn complete(&mut self, turn: &Value, unconfirmed: bool) -> Result<(), Failure> {
        let duration = work_seconds(turn, self.begin_ms.take(), self.answer_ms.take());
        let previous = std::mem::replace(&mut self.previous, self.turn_id.take());
        self.steer = None;
        self.prompts.clear();
        self.changes.clear();
        match turn["status"].as_str() {
            Some("completed") => {}
            Some("interrupted" | "cancelled" | "canceled") => return Err(INTERRUPTED),
            _ => return Err("Codex 本轮未完成，请检查原客户端的模型、登录状态与错误提示。"),
        }
        if unconfirmed {
            self.output
                .insert_str(0, "本轮已结束，补充消息未确认，请检查后继续。\n");
        }
        let summary = self
            .output
            .lines()
            .find(|s| !s.trim().is_empty())
            .unwrap_or("本轮已完成");
        // A resumed desktop thread belongs to its original client. Publish
        // completion only after returning from run drops both Transport and
        // Lease. The 15-minute reply channel belongs to new managed tasks.
        if matches!(self.session, Session::Borrowed) {
            self.session = Session::Finished(json!({
                "status":"done", "previousTurn":previous, "turnId":self.previous,
                "turnDurationSec":duration,
                "summary":summary.chars().take(140).collect::<String>(),
                "detail":self.output,"lastAssistant":self.output,"readonly":true
            }));
            return Ok(());
        }
        let token = bridge::update(
            self.id,
            json!({"status":"done","turnDurationSec":duration,"summary":summary.chars().take(140).collect::<String>(),
            "detail":self.output,"canReply":true,"canText":false,"options":[]}),
        );
        if token.is_empty() {
            return Err(BAD_REPLY);
        }
        self.reply = Some(token);
        self.deadline = Instant::now() + IDLE;
        Ok(())
    }
}

fn displayed_answer(item: &Value) -> Option<&str> {
    if crate::history::compaction_output(item) {
        return None;
    }
    item["text"].as_str().filter(|s| !s.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn work_time_uses_the_start_of_the_final_reply_only() {
        let item = json!({"type":"agentMessage","phase":"final_answer","startedAtMs":274925});
        let turn = json!({"status":"completed","startedAt":100,"completedAt":284,"durationMs":184120,"items":[item]});
        assert_eq!(work_seconds(&turn, None, None), Some(174));
        let early = receipt(&turn).unwrap();
        assert_eq!(work_seconds(&early, None, final_ms(&item, &Value::Null)), Some(174));
        assert_eq!(work_seconds(&early, None, None), Some(184));
        assert_eq!(final_ms(&json!({"type":"agentMessage","phase":"commentary"}), &json!(274925)), None);
    }

    #[test]
    fn early_completion_binds_to_the_acknowledged_turn_only() {
        let mut pending = Starting::default();
        for (id, status) in [("previous", "failed"), ("current", "completed")] {
            pending
                .notice(&json!({"method":"item/completed","params":{
                    "turnId":id,"item":{"type":"agentMessage","text":id}
                }}))
                .unwrap();
            pending
                .notice(&json!({"method":"turn/completed","params":{
                    "turn":{"id":id,"status":status,"durationMs":318,"items":["private"]}
                }}))
                .unwrap();
        }
        let current = pending.acknowledge("current");
        assert_eq!(current.answer.as_deref(), Some("current"));
        assert_eq!(
            current.terminal,
            Some(json!({"status":"completed","durationMs":318}))
        );
        assert!(pending.acknowledge("previous").terminal.is_none());
        pending
            .notice(&json!({"method":"turn/completed","params":{
                "turn":{"id":"old","status":"completed"}
            }}))
            .unwrap();
        assert!(pending.acknowledge("new").terminal.is_none());
    }

    #[test]
    fn typed_context_is_not_live_chat_or_the_last_answer() {
        let text = "## Active task\n界面检查";
        let mut item = json!({"type":"agentMessage","text":text});
        assert_eq!(displayed_answer(&item), Some(text));
        item["metadata"] = json!({"compactionOutput":true});
        assert_eq!(displayed_answer(&item), None);
    }
    #[test]
    fn require_explicit_readonly_and_human_review() {
        let ok = json!({"sandbox":{"type":"readOnly","networkAccess":false},"approvalPolicy":"on-request","approvalsReviewer":"user"});
        assert!(sandbox(&ok).is_ok());
        for k in ["approvalsReviewer", "approvalPolicy", "sandbox"] {
            let mut bad = ok.clone();
            bad.as_object_mut().unwrap().remove(k);
            assert!(sandbox(&bad).is_err());
        }
    }
    #[test]
    fn only_explicit_plan_steps_count() {
        let plan=plan(&json!([{"step":"A","status":"completed"},{"step":"B","status":"inProgress"},{"step":"C","status":"pending"}])).unwrap();
        assert_eq!(plan["step"], 1);
        assert_eq!(plan["total"], 3);
        assert_eq!(plan["summary"], "B");
    }
}
