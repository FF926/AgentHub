//! Managed Codex threads. A private stdio process is the only authority for a
//! connection. We deliberately do not attach to, or write into, desktop sessions.
mod prompt;
mod transport;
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
const BAD_REPLY: Failure = "Codex 返回了无法确认的会话或请求信息，已停止发送。";
const DEADLINE: Failure = "Codex 等待超时，未自动重试。请核实原会话。";
const HANDSHAKE: Duration = Duration::from_secs(60);
const INACTIVE: Duration = Duration::from_secs(30 * 60);
const IDLE: Duration = Duration::from_secs(15 * 60);

pub fn start(cwd: String, text: String) -> Result<(), String> {
    let dir = Path::new(&cwd);
    if !dir.is_absolute() || !dir.is_dir() || text.trim().is_empty() {
        return Err("请选择有效的项目目录并填写消息。".into());
    }
    let project = dir.file_name().and_then(|n| n.to_str()).unwrap_or(&cwd);
    let Connection { id, rx } = bridge::connect("Codex", &cwd, project);
    if id.is_empty()
        || matches!(
            rx.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        )
    {
        return Err("无法建立新的 Codex 会话。".into());
    }
    let key = id.clone();
    thread::Builder::new()
        .name("codex-session".into())
        .spawn(move || {
            let result = Transport::open(Path::new(&cwd), rx)
                .and_then(|io| Driver::new(&key, &cwd, text, io).run());
            match result {
                Err(e) => bridge::report(&key, e),
                Ok(()) => bridge::closed(&key),
            }
        })
        .map_err(|_| {
            bridge::report(&id, "无法启动 Codex 工作线程。");
            "无法启动 Codex 工作线程。".to_owned()
        })?;
    Ok(())
}

fn identifier(v: &Value) -> Result<String, Failure> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .map(str::to_owned)
        .ok_or(BAD_REPLY)
}

fn quota(limit: &Value) -> Option<i64> {
    if limit["limitId"]
        .as_str()
        .is_some_and(|s| !s.eq_ignore_ascii_case("codex"))
    {
        return None;
    }
    let bucket = &limit["primary"];
    if bucket["windowDurationMins"] != 300 {
        return None;
    }
    let used = bucket["usedPercent"].as_f64()?;
    if !(0.0..=100.0).contains(&used) {
        return None;
    }
    Some((100.0 - used).floor() as i64)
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

struct Driver<'a> {
    id: &'a str,
    cwd: &'a str,
    io: Transport,
    first: String,
    thread_id: String,
    turn_id: Option<String>,
    serial: u64,
    waiting: bool,
    deadline: Instant,
    reply: Option<String>,
    prompts: VecDeque<Prompt>,
    changes: HashMap<String, String>,
    output: String,
}

impl<'a> Driver<'a> {
    fn new(id: &'a str, cwd: &'a str, first: String, io: Transport) -> Self {
        Self {
            id,
            cwd,
            io,
            first,
            thread_id: String::new(),
            turn_id: None,
            serial: 0,
            waiting: false,
            deadline: Instant::now(),
            reply: None,
            prompts: VecDeque::new(),
            changes: HashMap::new(),
            output: String::new(),
        }
    }
    fn call(&mut self, method: &str, params: Value) -> Result<(), Failure> {
        self.serial += 1;
        self.waiting = true;
        self.deadline = Instant::now() + HANDSHAKE;
        self.io
            .send(json!({"id":self.serial,"method":method,"params":params}))
    }
    fn run(mut self) -> Result<(), Failure> {
        bridge::update(self.id, json!({"summary":"正在连接 Codex CLI…"}));
        self.call("initialize",json!({
            "clientInfo":{"name":"agenthub","title":"AgentHub","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true,
                "optOutNotificationMethods":["item/agentMessage/delta","item/commandExecution/outputDelta",
                "item/fileChange/outputDelta","item/reasoning/textDelta","item/reasoning/summaryTextDelta"]}
        }))?;
        loop {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return self.timeout();
            }
            let event = match self.io.recv(remaining) {
                Err(_) if Instant::now() >= self.deadline => return self.timeout(),
                other => other?,
            };
            match event {
                Event::End => return Ok(()),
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
        self.output.clear();
        self.changes.clear();
        bridge::update(
            self.id,
            json!({"summary":"等待 Codex 接收新一轮…","detail":"","step":0,"total":0}),
        );
        self.call("turn/start",json!({"threadId":self.thread_id,"input":[{"type":"text","text":text,"text_elements":[]}]}))
    }
    fn response(&mut self, msg: &Value) -> Result<(), Failure> {
        if !self.waiting || msg["id"] != self.serial {
            return Err(BAD_REPLY);
        }
        self.waiting = false;
        if msg.get("error").is_some() {
            // A provider error can contain submitted data or account details.
            return Err(match self.serial {
                1 => "Codex CLI 初始化失败，请检查版本与登录状态。",
                2 => "创建 Codex 线程失败，请检查项目目录、沙箱及权限配置。",
                _ => "Codex 拒绝了启动回合的请求，请检查登录、模型和额度。",
            });
        }
        let r = &msg["result"];
        if !r.is_object() {
            return Err(BAD_REPLY);
        }
        match self.serial {
            1 => {
                self.io.send(json!({"method":"initialized"}))?;
                let mut params = json!({"cwd":self.cwd,"approvalPolicy":"on-request","approvalsReviewer":"user",
                    "sandbox":"read-only","ephemeral":false,"config":{"features.default_mode_request_user_input":true}});
                if cfg!(target_os = "linux") {
                    // Isolated protocol tests on Linux do not need a tool environment.
                    params["environments"] = json!([]);
                }
                self.call("thread/start", params)
            }
            2 => {
                if r["sandbox"]["type"] != "readOnly"
                    || r["sandbox"]["networkAccess"] == true
                    || !matches!(
                        r["approvalPolicy"].as_str(),
                        Some("on-request" | "untrusted")
                    )
                    || r.get("approvalsReviewer").is_some_and(|v| v != "user")
                {
                    return Err("Codex 没有确认安全的只读沙箱和人工审批策略，已停止。");
                }
                self.thread_id = identifier(&r["thread"]["id"])?;
                bridge::update(
                    self.id,
                    json!({"sourceId":format!("codex:{}",self.thread_id)}),
                );
                let text = std::mem::take(&mut self.first);
                self.turn(text)
            }
            _ => {
                self.turn_id = Some(identifier(&r["turn"]["id"])?);
                self.deadline = Instant::now() + INACTIVE;
                bridge::update(self.id, json!({"summary":"Codex 已开始处理…"}));
                Ok(())
            }
        }
    }
    fn action(&mut self, action: Action) -> Result<(), Failure> {
        if let Some(p) = self.prompts.front() {
            if let Some(result) = p.answer(&action) {
                self.io.send(result)?;
                self.prompts.pop_front();
                self.show_next("决定已发出，等待执行结果…")?;
            }
        } else if let Action::Send { text, request } = action {
            if self.reply.as_ref() == Some(&request)
                && !request.is_empty()
                && !text.trim().is_empty()
            {
                self.turn(text)?
            }
        }
        Ok(())
    }
    fn show_next(&mut self, label: &str) -> Result<(), Failure> {
        self.deadline = Instant::now() + INACTIVE;
        if let Some(p) = self.prompts.front_mut() {
            p.token = bridge::update(self.id, p.card.take());
            if p.token.is_empty() {
                return Err(BAD_REPLY);
            }
        } else {
            bridge::update(
                self.id,
                json!({"status":"running","summary":label,"detail":"",
                "canText":false,"options":[],"canReply":false}),
            );
        }
        Ok(())
    }
    fn notify(&mut self, msg: &Value) -> Result<(), Failure> {
        let m = msg["method"].as_str().ok_or(BAD_REPLY)?;
        let p = &msg["params"];
        let request = msg.get("id").is_some();
        if m == "account/rateLimits/updated" && !request {
            if let Some(value) = quota(&p["rateLimits"]) {
                bridge::update(self.id, json!({"quota":value}));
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
            return Ok(());
        }
        if m == "turn/completed" {
            if p["turn"]["id"] == *self.turn_id.as_ref().unwrap() {
                self.complete(&p["turn"])?
            }
            return Ok(());
        }
        if !matches {
            return Ok(());
        }
        if self.prompts.is_empty() {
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
                    }
                    bridge::update(self.id, patch);
                }
            }
            "item/started" | "item/completed" => self.item(&p["item"], m == "item/completed")?,
            _ => {}
        }
        Ok(())
    }
    fn item(&mut self, item: &Value, done: bool) -> Result<(), Failure> {
        let show = self.prompts.is_empty();
        let summary = match item["type"].as_str().unwrap_or_default() {
            "agentMessage" if done => {
                if let Some(text) = item["text"].as_str() {
                    self.output = text.chars().take(4096).collect();
                }
                self.output.lines().next().unwrap_or("Codex 返回了消息")
            }
            "commandExecution" if !done => "正在运行命令…",
            "mcpToolCall" if !done => "正在调用工具…",
            "fileChange" => {
                let id = identifier(&item["id"])?;
                if done {
                    self.changes.remove(&id);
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
            _ => return Ok(()),
        };
        if show && !summary.is_empty() {
            bridge::update(
                self.id,
                json!({"summary":summary.chars().take(140).collect::<String>()}),
            );
        }
        Ok(())
    }
    fn complete(&mut self, turn: &Value) -> Result<(), Failure> {
        self.turn_id = None;
        self.prompts.clear();
        self.changes.clear();
        match turn["status"].as_str() {
            Some("completed") => {}
            Some("interrupted") => return Err("Codex 本轮已中断。"),
            _ => return Err("Codex 本轮未完成，请检查原客户端的模型、登录状态与错误提示。"),
        }
        let summary = self
            .output
            .lines()
            .find(|s| !s.trim().is_empty())
            .unwrap_or("本轮已完成");
        let token = bridge::update(
            self.id,
            json!({"status":"done","summary":summary.chars().take(140).collect::<String>(),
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quota_is_only_real_five_hour_window() {
        assert_eq!(
            quota(&json!({"primary":{"usedPercent":23.5,"windowDurationMins":300}})),
            Some(76)
        );
        assert_eq!(
            quota(&json!({"primary":{"usedPercent":1,"windowDurationMins":10080}})),
            None
        );
        assert_eq!(
            quota(
                &json!({"limitId":"other","primary":{"usedPercent":11,"windowDurationMins":300}})
            ),
            None
        );
    }
    #[test]
    fn only_explicit_plan_steps_count() {
        let plan=plan(&json!([{"step":"A","status":"completed"},{"step":"B","status":"inProgress"},{"step":"C","status":"pending"}])).unwrap();
        assert_eq!(plan["step"], 1);
        assert_eq!(plan["total"], 3);
        assert_eq!(plan["summary"], "B");
    }
}
