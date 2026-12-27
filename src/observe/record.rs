//! Retain local thread state, counters and bounded display previews. Raw records,
//! tool arguments, commands, internal reasoning and exception strings are discarded.
use super::{
    hash,
    identity::uuid,
    preview::{Preview, Role},
    title::Title,
    Source,
};
use crate::usage::{self, event_time, WINDOWS};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};

use super::RUNNING_TTL;
const MAX_MESSAGES: usize = 256;

struct PendingInput {
    id: u64,
    at: u64,
    asynchronous: bool,
    // Only the redacted, user-facing AgentMessage. Never tool arguments.
    preview: String,
}

#[derive(Default)]
pub(super) struct Record {
    id: String,
    turn_id: String,
    // A non-blocking request is acknowledged before the human answers.
    questions: VecDeque<PendingInput>,
    turn_started_ms: Option<(String, u64)>,
    turn_duration_sec: Option<u64>,
    final_answer_ms: Option<u64>,
    live_activity: Option<String>,
    transcript_revision: u64,
    preview: Preview,
    // A standalone /compact has its own task_started + task_complete, just
    // like a normal turn. Keep the last reply until real work is observed.
    previous_answer: Option<String>,
    maintenance: bool,
    pub(super) title: Title,
    child: bool,
    pub(super) account: Option<u64>,
    cwd: String,
    status: &'static str,
    summary: &'static str,
    pet_activity: &'static str,
    plan: (usize, usize),
    updated: u64,
    pub(super) activity_ms: u64,
    tokens: u64,
    limits: Value,
    cost: Option<f64>,
    messages: HashMap<u64, [u64; 4]>,
    order: VecDeque<u64>,
    pub partial: bool,
}

fn identifier(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

// Only provider times belong in elapsed time. The observer's mtime fallback
// can be the time an entire transcript was copied or synced.
pub(super) fn turn_time_ms(seconds: &Value, timestamp: &Value) -> Option<u64> {
    if let Some(t) = seconds.as_u64().filter(|&n| n > 0 && n <= 253_402_300_799) {
        return Some(t * 1000);
    }
    let stamp = timestamp.as_str()?;
    let whole = event_time(stamp)?;
    let suffix = stamp
        .strip_suffix('Z')
        .or_else(|| stamp.strip_suffix("+00:00"))?
        .get(19..)?;
    let mut ms = 0;
    if !suffix.is_empty() {
        let digits = suffix.strip_prefix('.')?;
        if digits.is_empty() || !digits.bytes().all(|n| n.is_ascii_digit()) {
            return None;
        }
        for (place, digit) in [100, 10, 1].into_iter().zip(digits.bytes()) {
            ms += place * u64::from(digit - b'0');
        }
    }
    Some(whole * 1000 + ms)
}

pub(super) fn duration_seconds(ms: u64) -> Option<u64> {
    (ms > 0).then(|| (ms.saturating_add(500) / 1000).max(1))
}

pub(super) fn reported_duration(value: &Value) -> Option<u64> {
    let ms = u64::try_from(value.as_i64()?).ok()?;
    duration_seconds(ms)
}

impl Record {
    pub(super) fn child_id(&self) -> Option<&str> {
        (self.child && !self.id.is_empty()).then_some(&self.id)
    }

    pub fn line(&mut self, source: Source, line: &[u8], mtime: u64, header_only: bool) {
        if self.child {
            return;
        }
        let line = line.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(line);
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            self.partial = true;
            return;
        };
        let ty = v["type"].as_str().unwrap_or("");
        let payload = &v["payload"];
        let meta = match source {
            Source::Codex if ty == "session_meta" => {
                let id = ["id", "thread_id", "session_id"]
                    .iter()
                    .map(|key| &payload[*key])
                    .find(|id| id.as_str().is_some_and(identifier))
                    .unwrap_or(&Value::Null);
                // A fork can include its parent's header later in the transcript.
                if self.id.is_empty() {
                    self.account = payload["creator_account_id"].as_str().map(|s| hash(&s));
                    self.child = super::children::codex(payload);
                }
                Some((id, &payload["cwd"]))
            }
            Source::Codex if ty == "turn_context" && self.cwd.is_empty() => {
                Some((&Value::Null, &payload["cwd"]))
            }
            Source::Claude if super::children::claude(&v) || ty.starts_with("api-request") => {
                return
            }
            Source::Claude => Some((&v["sessionId"], &v["cwd"])),
            _ => None,
        };
        if let Some((id, cwd)) = meta {
            if let Some(id) = id.as_str().filter(|id| identifier(id)) {
                if !self.id.is_empty()
                    && self.id != id
                    && !(uuid(id) && self.id.eq_ignore_ascii_case(id))
                {
                    return;
                }
                if self.id.is_empty() {
                    self.id = if uuid(id) {
                        id.to_ascii_lowercase()
                    } else {
                        id.to_owned()
                    };
                }
            }
            if self.child {
                return;
            }
            if let Some(cwd) = cwd.as_str().filter(|cwd| {
                !cwd.is_empty() && cwd.len() <= 4096 && !cwd.chars().any(char::is_control)
            }) {
                if self.cwd != cwd {
                    self.cwd = cwd.to_owned();
                }
            }
        }
        if source == Source::Codex
            && payload["thread_id"]
                .as_str()
                .is_some_and(|id| !self.id.is_empty() && !self.id.eq_ignore_ascii_case(id))
        {
            return;
        }
        if header_only {
            self.title.head(source, &v);
            return;
        }
        self.title.inspect(source, &v);
        let at = v["timestamp"]
            .as_str()
            .and_then(event_time)
            .unwrap_or(mtime)
            .min(mtime);
        if source == Source::Codex {
            if ty == "event_msg" && payload["type"] == "item_completed" {
                if let Some(thread) = payload["thread_id"].as_str().filter(|id| uuid(id)) {
                    if self.id.is_empty() {
                        // An oversized first record can leave only the typed thread
                        // event. The filename and CLI must confirm it independently.
                        self.id = thread.to_ascii_lowercase();
                    } else if !self.id.eq_ignore_ascii_case(thread) {
                        return;
                    }
                }
            }
            if !self.track_turn(ty, payload) {
                return;
            }
            let generated = super::preview::generated(&v);
            if generated
                || ty == "compacted"
                || (ty == "event_msg"
                    && (payload["type"] == "context_compacted"
                        || (payload["type"] == "item_completed"
                            && payload["item"]["type"] == "ContextCompaction")))
            {
                if self.previous_answer.is_some() {
                    self.maintenance = true;
                }
                if generated {
                    self.preview.confirm();
                    return;
                }
            }
        }
        let said = self.preview.update(source, &v);
        if source == Source::Codex && said == Some(Role::User) {
            // A plain user message has no correlation ID. Do not assume it
            // settles several distinct notices, or a live request.
            if self.questions.iter().filter(|q| q.asynchronous).count() == 1 {
                self.questions.retain(|q| !q.asynchronous);
            }
        }
        // Two equal prompts can arrive in the same second and turn. Their
        // preview is identical, but the open transcript must still advance.
        if said.is_some() {
            self.transcript_revision = self.transcript_revision.saturating_add(1);
        }
        if said == Some(Role::User) {
            self.title.first(&self.preview.user);
        }
        let activity = match source {
            Source::Codex => {
                let kind = payload["type"].as_str().unwrap_or_default();
                let event = self.codex(&v, at);
                if said.is_some()
                    || (ty == "response_item" && event.is_some())
                    || (ty == "event_msg"
                        && (matches!(kind, "user_message" | "agent_message")
                            || (kind == "item_completed"
                                && payload["item"]["type"] == "UserMessage")
                            || payload["last_agent_message"].is_string()))
                {
                    self.maintenance = false;
                    self.previous_answer = None;
                }
                event.or(match said {
                    Some(Role::User) => Some(("running", "已收到新消息")),
                    Some(Role::Assistant) if !matches!(self.status, "done" | "error") => {
                        Some(("running", "已收到助手消息"))
                    }
                    _ => None,
                })
            }
            Source::Claude => {
                if ty == "cost-state" && v["hasUnknownModelCost"] != true {
                    if let Some(total) = v["totalCostUSD"]
                        .as_f64()
                        .filter(|n| n.is_finite() && *n >= 0.0)
                    {
                        self.cost = Some(total);
                    }
                }
                if ty == "rate_limit_event" || v.get("rate_limits").is_some() {
                    self.remember(usage::claude_limits(&v, at));
                }
                self.claude(ty, &v)
            }
        };
        if let Some((status, summary)) = activity {
            if status != "done" {
                self.turn_duration_sec = None;
            }
            if matches!(status, "stale" | "error") {
                self.turn_started_ms = None;
                self.final_answer_ms = None;
            }
            if status != "running" {
                self.live_activity = None;
            }
            // Only these fixed provider labels reach this point, before the
            // timeline replaces the preview with any user or assistant text.
            self.pet_activity = match summary {
                "已开始新一轮任务"
                | "已收到新消息"
                | "正在更新计划"
                | "正在规划"
                | "已收到工具结果" => "thinking",
                "正在查阅项目文件" | "正在检索资料" => "reading",
                "已请求修改文件" | "已收到助手消息" => "writing",
                "已请求运行命令" | "正在调用工具" => "executing",
                "本轮任务已中止" => "cancelled",
                "本轮任务已暂停" => "paused",
                _ => "",
            };
            if source == Source::Codex && status == "running" && summary != "正在检索资料" {
                // In desktop rollouts a typed web result and the generic
                // tool acknowledgement often arrive in the same flush.
                if summary != "已收到工具结果"
                    || !self.live_activity.as_deref().is_some_and(|v| v.starts_with("已搜索网页"))
                {
                    self.live_activity = Some(match summary {
                        "已请求运行命令" => "正在运行命令",
                        "已请求修改文件" => "正在编辑文件",
                        "正在更新计划" => "正在更新计划",
                        "已收到助手消息" => "正在思考",
                        _ => crate::codex::activity::phase(self.pet_activity),
                    }.into());
                }
            }
            self.status = status;
            self.summary = summary;
            self.updated = at;
            // Keep public timestamps in seconds. A late filesystem touch
            // must not outrank newer activity in the same second.
            self.activity_ms = turn_time_ms(&Value::Null, &v["timestamp"])
                .filter(|t| *t / 1000 == at)
                .unwrap_or_else(|| at.saturating_mul(1000));
        }
    }

    // Sample just the beginning of a large file for the title. Never let early
    // content affect the newest turn's identity, quota, status or progress.
    pub fn leading(&mut self, source: Source, bytes: &[u8]) {
        if self.child || self.id.is_empty() {
            return;
        }
        for line in bytes.split_inclusive(|b| *b == b'\n') {
            if !line.ends_with(b"\n") {
                break;
            }
            let Ok(v) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            match source {
                Source::Claude
                    if super::children::claude(&v)
                        || v["sessionId"]
                            .as_str()
                            .is_none_or(|id| !self.id.eq_ignore_ascii_case(id)) =>
                {
                    continue
                }
                Source::Codex
                    if v["type"] == "session_meta"
                        || v["payload"]["thread_id"]
                            .as_str()
                            .is_some_and(|id| !self.id.eq_ignore_ascii_case(id)) =>
                {
                    break
                }
                _ => self.title.head(source, &v),
            }
            if !self.title.text().is_empty() {
                break;
            }
        }
    }

    // Late events from a different turn cannot release a queued message.
    fn track_turn(&mut self, ty: &str, payload: &Value) -> bool {
        let kind = payload["type"].as_str().unwrap_or_default();
        let start = ty == "event_msg" && matches!(kind, "task_started" | "turn_started");
        if start {
            self.questions.clear();
            self.turn_id.clear();
        }
        let id = match ty {
            "event_msg" | "turn_context" => payload["turn_id"].as_str(),
            "response_item" => {
                payload["internal_chat_message_metadata_passthrough"]["turn_id"].as_str()
            }
            _ => None,
        }
        .filter(|s| uuid(s));
        if let Some(id) = id {
            if self.turn_id.is_empty() || ty == "turn_context" {
                if !self.turn_id.eq_ignore_ascii_case(id) {
                    if !self.turn_id.is_empty() {
                        self.questions.clear();
                    }
                    self.turn_duration_sec = None;
                    self.final_answer_ms = None;
                    self.live_activity = None;
                    if self
                        .turn_started_ms
                        .as_ref()
                        .is_some_and(|(known, _)| !known.eq_ignore_ascii_case(id))
                    {
                        self.turn_started_ms = None;
                    }
                }
                self.turn_id = id.to_ascii_lowercase();
            } else if !self.turn_id.eq_ignore_ascii_case(id) {
                return false;
            }
        }
        true
    }

    fn remember(&mut self, delta: Value) {
        // Tokens and plan windows are independent. Ignore absent, null or older data.
        for (key, stamp, reset) in WINDOWS {
            if delta[key].is_number() && delta[stamp].as_u64() >= self.limits[stamp].as_u64() {
                for field in [key, stamp, reset] {
                    self.limits[field] = delta[field].clone();
                }
            }
        }
    }

    fn plan(&mut self, list: &Value) {
        self.plan = (0, 0);
        let Some(rows) = list.as_array().filter(|rows| rows.len() <= 512) else {
            return;
        };
        let mut done = 0;
        for row in rows {
            match row["status"].as_str() {
                Some("completed") => done += 1,
                Some("pending" | "in_progress") => {}
                _ => return,
            }
        }
        self.plan = (done, rows.len());
    }

    fn remember_question(
        &mut self,
        call: &Value,
        at: u64,
        asynchronous: bool,
    ) -> Option<&mut PendingInput> {
        let call = call.as_str().filter(|s| (1..=512).contains(&s.len()))?;
        let key = hash(&call);
        if let Some(index) = self.questions.iter().position(|q| q.id == key) {
            let question = &mut self.questions[index];
            question.asynchronous |= asynchronous;
            return Some(question);
        }
        if self.questions.len() == 8 {
            self.questions.pop_front();
        }
        self.questions.push_back(PendingInput {
            id: key,
            at,
            asynchronous,
            preview: String::new(),
        });
        self.questions.back_mut()
    }

    fn codex(&mut self, v: &Value, at: u64) -> Option<(&'static str, &'static str)> {
        let ty = v["type"].as_str()?;
        let p = &v["payload"];
        let timestamp = &v["timestamp"];
        let kind = p["type"].as_str()?;
        if ty == "event_msg" {
            if let Some(start) = super::transcript::final_answer_ms(p) {
                self.final_answer_ms = Some(start);
            }
            match kind {
                // Desktop can persist this typed item after the tool call has
                // fallen outside the tail scan. Its text goes through preview's
                // normal redaction. The item itself conveys no write authority.
                "item_completed"
                    if p["item"]["type"] == "AgentMessage"
                        && p["item"]["delivery"] == "async"
                        && p["item"]["questions"]
                            .as_array()
                            .is_some_and(|qs| !qs.is_empty()) =>
                {
                    if let Some(q) = self.remember_question(&p["item"]["id"], at, true) {
                        if let Some((Role::Assistant, text)) =
                            super::preview::visible(Source::Codex, v)
                        {
                            q.preview = super::preview::snippet(&text, 2048);
                        }
                        return Some(("running", "正在处理请求"));
                    }
                }
                "task_complete" | "turn_complete" | "turn_completed" | "turn_aborted"
                | "task_cancelled" | "turn_cancelled" | "task_canceled" | "turn_canceled"
                | "task_failed" | "error" | "turn_paused" | "task_paused" => self.questions.clear(),
                _ => {}
            }
        }
        match (ty, kind) {
            ("event_msg", "task_started" | "turn_started") => {
                self.final_answer_ms = None;
                self.turn_started_ms = p["turn_id"]
                    .as_str()
                    .filter(|id| identifier(id))
                    .zip(turn_time_ms(&p["started_at"], timestamp))
                    .map(|(id, at)| (id.to_owned(), at));
                self.plan = (0, 0);
                self.maintenance = false;
                self.previous_answer = Some(self.preview.begin_turn());
                Some(("running", "已开始新一轮任务"))
            }
            ("event_msg", "user_message") => Some(("running", "已收到新消息")),
            ("event_msg", "task_complete" | "turn_complete" | "turn_completed") => {
                // Codex can include both Unix times in the terminal event,
                // even when a bounded log tail omitted the start.
                let start = self.turn_started_ms.take();
                let begin = turn_time_ms(&p["started_at"], &Value::Null).or_else(|| {
                    let (id, at) = start?;
                    id.eq_ignore_ascii_case(p["turn_id"].as_str()?).then_some(at)
                });
                self.turn_duration_sec = super::transcript::codex_work_seconds(
                    begin,
                    self.final_answer_ms.take(),
                    turn_time_ms(&p["completed_at"], timestamp),
                    p["duration_ms"].as_u64(),
                );
                if let Some(previous) = self.previous_answer.take() {
                    if self.maintenance {
                        self.preview.assistant = previous;
                    }
                }
                if (!p["error"].is_null() && p["error"] != "")
                    || matches!(p["status"].as_str(), Some("failed" | "error"))
                {
                    Some(("error", "本轮执行失败，请在原窗口查看详情"))
                } else if matches!(
                    p["status"].as_str(),
                    Some("interrupted" | "cancelled" | "canceled" | "aborted")
                ) {
                    Some(("stale", "本轮任务已中止"))
                } else if p["status"] == "paused" {
                    Some(("stale", "本轮任务已暂停"))
                } else {
                    Some(("done", "本轮任务已完成"))
                }
            }
            (
                "event_msg",
                "turn_aborted" | "task_cancelled" | "turn_cancelled" | "task_canceled"
                | "turn_canceled",
            ) => Some(("stale", "本轮任务已中止")),
            ("event_msg", "turn_paused" | "task_paused") => Some(("stale", "本轮任务已暂停")),
            ("event_msg", "turn_resumed" | "task_resumed") => Some(("running", "正在规划")),
            ("response_item", "reasoning") | ("event_msg", "agent_reasoning")
                if self.status == "running" && !self.maintenance =>
            {
                Some(("running", "正在规划"))
            }
            ("event_msg", "error" | "task_failed") => {
                Some(("error", "任务出现错误，详情请查看原窗口"))
            }
            ("event_msg", "token_count") => {
                let usage = &p["info"]["total_token_usage"];
                // The total already includes cached input and reasoning. Repeated snapshots
                // must not be summed, and the official counter can reset after compaction.
                if let Some(n) = usage["total_tokens"].as_u64().or_else(|| {
                    Some(
                        usage["input_tokens"]
                            .as_u64()?
                            .saturating_add(usage["output_tokens"].as_u64()?),
                    )
                }) {
                    self.tokens = n;
                }
                self.remember(usage::codex_limits(&p["rate_limits"], at));
                if self.status.is_empty() && (self.tokens > 0 || self.limits.is_object()) {
                    return Some(("stale", "仅有用量记录，活动状态待确认"));
                }
                None
            }
            ("response_item", "function_call" | "custom_tool_call") => {
                let text = match p["name"].as_str() {
                    Some("update_plan") => {
                        if let Some(s) = p["arguments"].as_str() {
                            if let Ok(args) = serde_json::from_str::<Value>(s) {
                                self.plan(&args["plan"]);
                            }
                        } else {
                            self.plan(&p["arguments"]["plan"]);
                        }
                        "正在更新计划"
                    }
                    Some("exec_command" | "shell" | "shell_command") => "已请求运行命令",
                    Some("apply_patch" | "write_file" | "edit_file") => "已请求修改文件",
                    Some("web_search" | "web.run") => {
                        self.live_activity = Some("正在搜索网页".into());
                        "正在检索资料"
                    }
                    Some("read_file" | "list_dir" | "grep_files" | "view_image") => {
                        "正在查阅项目文件"
                    }
                    Some("request_user_input" | "request_user_input_async") => {
                        let asynchronous = p["name"] == "request_user_input_async";
                        if self
                            .remember_question(&p["call_id"], at, asynchronous)
                            .is_some()
                        {
                            return Some(("running", "正在处理请求"));
                        }
                        return Some(("stale", "发现提问记录，请在原窗口确认"));
                    }
                    _ => "正在调用工具",
                };
                Some(("running", text))
            }
            ("response_item", "function_call_output" | "custom_tool_call_output") => {
                if let Some(call) = p["call_id"].as_str().filter(|_| !self.questions.is_empty()) {
                    let key = hash(&call);
                    // Only the explicit async acknowledgement leaves the question open.
                    let accepted = p["output"]
                        .as_str()
                        .filter(|s| s.len() <= 512)
                        .and_then(|s| serde_json::from_str::<Value>(s).ok())
                        .is_some_and(|v| v["accepted"] == true && v.get("answers").is_none());
                    self.questions
                        .retain(|q| q.id != key || q.asynchronous && accepted);
                }
                Some(("running", "已收到工具结果"))
            }
            ("event_msg", "item_started" | "item_completed")
                if self.status == "running" && !self.maintenance
                    && crate::codex::activity::search_item(&p["item"]) =>
            {
                self.live_activity = Some(crate::codex::activity::web(&p["item"], kind == "item_completed"));
                Some(("running", "正在检索资料"))
            }
            ("event_msg", "web_search_begin" | "web_search_end")
            | ("response_item", "web_search_call")
                if !matches!(self.status, "done" | "error" | "stale") =>
            {
                let done = kind == "web_search_end" || p["status"] == "completed";
                self.live_activity = Some(crate::codex::activity::web(p, done));
                Some(("running", "正在检索资料"))
            }
            ("event_msg", "agent_message") => Some(("running", "已收到助手消息")),
            _ => None,
        }
    }

    fn claude(&mut self, ty: &str, v: &Value) -> Option<(&'static str, &'static str)> {
        let m = &v["message"];
        let parts = m["content"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        match ty {
            "system"
                if matches!(
                    v["subtype"].as_str(),
                    Some("turn_duration" | "stop_hook_summary")
                ) =>
            {
                if matches!(self.status, "error" | "stale") {
                    return None;
                }
                if v["subtype"] == "turn_duration" {
                    self.turn_duration_sec = reported_duration(&v["durationMs"])
                        .or_else(|| reported_duration(&v["duration_ms"]));
                }
                Some(("done", "本轮任务已结束"))
            }
            "user" if parts.iter().any(|p| p["type"] == "tool_result") => {
                Some(("running", "已收到工具结果"))
            }
            "user" if v["isMeta"] != true => {
                self.plan = (0, 0);
                if m["content"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("[Request interrupted"))
                {
                    return Some(("stale", "本轮任务已中止"));
                }
                Some(("running", "已收到新消息"))
            }
            "assistant" if v["isApiErrorMessage"] == true => {
                Some(("error", "请求失败，详情请查看原窗口"))
            }
            "assistant" if m["model"] != "<synthetic>" => {
                self.claude_tokens(m, v);
                if matches!(
                    m["stop_reason"].as_str(),
                    Some("end_turn" | "stop_sequence")
                ) {
                    // Claude's authoritative turn_duration follows the answer.
                    self.turn_duration_sec = None;
                    return Some(("done", "本轮任务已完成"));
                }
                if let Some(call) = parts.iter().rev().find(|p| p["type"] == "tool_use") {
                    let line = match call["name"].as_str() {
                        Some("TodoWrite") => {
                            self.plan(&call["input"]["todos"]);
                            "正在更新计划"
                        }
                        Some("AskUserQuestion") => {
                            return Some(("stale", "发现提问记录，请在原窗口确认"))
                        }
                        Some("Bash") => "已请求运行命令",
                        Some("Read" | "Grep" | "Glob" | "WebFetch" | "WebSearch") => {
                            "正在查阅项目文件"
                        }
                        Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit") => "已请求修改文件",
                        _ => "正在调用工具",
                    };
                    return Some(("running", line));
                }
                if parts
                    .last()
                    .is_some_and(|p| p["type"] == "thinking" || p["type"] == "redacted_thinking")
                {
                    return Some(("running", "正在规划"));
                }
                Some(("running", "已收到助手消息"))
            }
            _ => None,
        }
    }

    fn claude_tokens(&mut self, m: &Value, v: &Value) {
        let usage = &m["usage"];
        if !usage.is_object() {
            return;
        }
        let Some(id) = m["id"]
            .as_str()
            .or_else(|| v["requestId"].as_str())
            .filter(|id| !id.is_empty())
        else {
            self.partial = true;
            return;
        };
        let key = hash(&id);
        // A message can be written once per content block, sometimes with increasing
        // counters. Keep only the most recent 256 messages, dropping their counts too.
        if !self.messages.contains_key(&key) {
            if self.order.len() >= MAX_MESSAGES {
                self.partial = true;
                if let Some(old) = self.order.pop_front() {
                    for n in self.messages.remove(&old).unwrap_or_default() {
                        self.tokens = self.tokens.saturating_sub(n);
                    }
                }
            }
            self.order.push_back(key);
        }
        let previous = self.messages.entry(key).or_default();
        for (counter, key) in previous.iter_mut().zip([
            "input_tokens",
            "output_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
        ]) {
            let value = usage[key].as_u64().unwrap_or_default();
            self.tokens = self.tokens.saturating_add(value.saturating_sub(*counter));
            *counter = (*counter).max(value);
        }
    }

    pub fn snapshot(&self, source: Source, now: u64) -> Option<(String, Value)> {
        if self.child || self.status.is_empty() || self.id.is_empty() {
            return None;
        }
        let (prefix, agent) = match source {
            Source::Codex => ("codex", "Codex"),
            Source::Claude => ("claude", "Claude Code"),
        };
        let key = format!("{}:{}", prefix, self.id);
        let project = self
            .cwd
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("外部会话")
            .chars()
            .take(96)
            .collect::<String>();
        let mut status = self.status;
        let mut summary = self.summary;
        if self.maintenance {
            summary = match status {
                "running" => "正在整理上下文",
                "done" => "已整理上下文",
                _ => summary,
            };
        }
        if status == "running" && now.saturating_sub(self.updated) >= RUNNING_TTL {
            status = "stale";
            summary = "超过 24 小时无新活动，状态待确认";
        }
        let coverage = if self.partial {
            " · 近期日志节选"
        } else {
            ""
        };
        let detail = format!(
            "本机日志 · #{}{}",
            &self.id[self.id.len().saturating_sub(8)..],
            coverage
        );
        let mut row = json!({"agent":agent,"sourceId":key,"cwd":self.cwd,"project":project,"status":status,"summary":summary,"detail":detail,"tokens":self.tokens,"updated":self.updated,"step":self.plan.0,"total":self.plan.1,"readonly":true,"canReply":false,"canText":false,"options":[]});
        row["title"] = json!(self.title.text());
        row["turnId"] = json!(self.turn_id);
        if let Some(seconds) = self
            .turn_duration_sec
            .filter(|_| status == "done" && !self.maintenance)
        {
            row["turnDurationSec"] = json!(seconds);
        }
        row["transcriptRevision"] = json!(self.transcript_revision);
        if !self.pet_activity.is_empty() && !self.maintenance && status == self.status {
            row["petActivity"] = json!(self.pet_activity);
        }
        row["lastUser"] = json!(self.preview.user);
        row["lastAssistant"] = json!(self.preview.assistant);
        if source == Source::Codex {
            row["maintenance"] = json!(self.maintenance);
            if status == "running" && !self.maintenance {
                if let Some(label) = &self.live_activity {
                    row["liveActivity"] = json!(label);
                }
            }
            if status == "running" && !self.questions.is_empty() {
                let active = self
                    .questions
                    .iter()
                    .filter(|q| now.saturating_sub(q.at) < RUNNING_TTL)
                    .map(|q| (q.id, q.preview.as_str()))
                    .collect::<Vec<_>>();
                if !active.is_empty() {
                    row["inputSignal"] = json!(true);
                    row["pendingInputs"] = json!(active);
                }
            }
        }
        if let Some(total) = self.cost {
            row["costUsd"] = json!(total);
        }
        for (field, stamp, reset) in WINDOWS {
            let end = self.limits[reset].as_u64().unwrap_or(0);
            let at = self.limits[stamp].as_u64().unwrap_or(0);
            let valid = if end != 0 {
                now < end
            } else {
                now.saturating_sub(at) < if field == "quota" { 18000 } else { 604800 }
            };
            row[field] = if valid && self.limits[field].is_number() {
                self.limits[field].clone()
            } else {
                json!(-1)
            };
            row[stamp] = json!(at);
            row[reset] = json!(end);
        }
        Some((key, row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_questions_survive_async_acknowledgements_not_answers_or_turn_changes() {
        fn event(r: &mut Record, kind: &str, payload: Value) -> Value {
            r.line(
                Source::Codex,
                json!({"type":kind,"payload":payload})
                    .to_string()
                    .as_bytes(),
                1000,
                false,
            );
            let row = r.snapshot(Source::Codex, 1000).unwrap().1;
            assert!(!row.to_string().contains("private"));
            row
        }
        let mut r = Record::default();
        r.line(
            Source::Codex,
            br#"{"type":"session_meta","payload":{"id":"test","cwd":"/example"}}"#,
            999,
            false,
        );
        let ask = json!({"type":"function_call","name":"request_user_input_async","call_id":"private-1","arguments":"private-data"});
        let ack = json!({"type":"function_call_output","call_id":"private-1","output":"{\"accepted\":true}"});
        let item = "response_item";
        let delivery = json!({"type":"item_completed","item":{
            "type":"AgentMessage","id":"private-1","delivery":"async",
            "questions":[{"title":"private-args","options":["one","two"]}],
            "content":[{"type":"Text","text":"请选择导出格式\n- PDF\n- HTML"}]
        }});
        let tail = event(&mut r, "event_msg", delivery.clone());
        assert_eq!(tail["inputSignal"], true);
        assert_eq!(tail["lastAssistant"], "请选择导出格式\n- PDF\n- HTML");
        assert_eq!(event(&mut r, item, ask.clone())["inputSignal"], true);
        let delivered = event(&mut r, "event_msg", delivery.clone());
        assert_eq!(delivered["pendingInputs"].as_array().unwrap().len(), 1);
        assert_eq!(event(&mut r, item, ack)["inputSignal"], true);
        assert_eq!(
            event(
                &mut r,
                item,
                json!({"type":"function_call","name":"exec_command"})
            )["inputSignal"],
            true
        );
        let sync =
            json!({"type":"function_call","name":"request_user_input","call_id":"private-2"});
        assert_eq!(
            event(&mut r, item, sync.clone())["pendingInputs"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let answer =
            json!({"type":"function_call_output","call_id":"private-2","output":"private-answer"});
        assert_eq!(event(&mut r, item, answer.clone())["inputSignal"], true);
        assert!(event(
            &mut r,
            item,
            json!({"type":"message","role":"user","content":[{"type":"input_text","text":"ok"}]})
        )["inputSignal"]
            .is_null());
        event(&mut r, item, sync);
        assert!(event(&mut r, item, answer)["inputSignal"].is_null());
        for output in [
            "error",
            "{}",
            "{\"accepted\":false}",
            "{\"accepted\":true,\"answers\":[]}",
        ] {
            event(&mut r, item, ask.clone());
            assert!(event(
                &mut r,
                item,
                json!({"type":"function_call_output","call_id":"private-1","output":output})
            )["inputSignal"]
                .is_null());
        }
        for kind in [
            "task_started",
            "turn_aborted",
            "task_complete",
            "task_failed",
            "user_message",
        ] {
            event(&mut r, item, ask.clone());
            assert!(
                event(&mut r, "event_msg", json!({"type":kind,"message":"ok"}))["inputSignal"]
                    .is_null()
            );
        }
        event(&mut r, "event_msg", delivery.clone());
        let mut next = delivery;
        next["item"]["id"] = json!("private-3");
        next["item"]["content"][0]["text"] = json!("token=private-3");
        event(&mut r, "event_msg", next);
        let notices = event(
            &mut r,
            "event_msg",
            json!({"type":"user_message","message":"继续工作"}),
        );
        assert_eq!(notices["pendingInputs"].as_array().unwrap().len(), 2);
        assert_eq!(
            notices["pendingInputs"][0][1],
            "请选择导出格式
- PDF
- HTML"
        );
        assert_eq!(
            notices["pendingInputs"][1][1],
            "已隐藏可能含有敏感信息的消息"
        );
        let one = event(
            &mut r,
            item,
            json!({"type":"function_call_output","call_id":"private-1","output":"{}"}),
        );
        assert_eq!(one["pendingInputs"].as_array().unwrap().len(), 1);
        assert_eq!(one["pendingInputs"][0][1], "已隐藏可能含有敏感信息的消息");
        event(&mut r, item, ask);
        assert!(r.snapshot(Source::Codex, 1000 + RUNNING_TTL).unwrap().1["inputSignal"].is_null());
    }

    #[test]
    fn codex_duration_prefers_reported_ms_and_never_uses_file_time_or_previous_turn() {
        let mut r = Record::default();
        r.line(
            Source::Codex,
            br#"{"type":"session_meta","payload":{"id":"thread"}}"#,
            9,
            false,
        );
        let mut feed = |stamp: &str, payload: Value| {
            let line = json!({"type":"event_msg","timestamp":stamp,"payload":payload});
            r.line(Source::Codex, line.to_string().as_bytes(), 9, false);
            r.snapshot(Source::Codex, 9)
                .unwrap()
                .1
                .get("turnDurationSec")
                .cloned()
        };
        assert_eq!(
            feed(
                "",
                json!({"type":"task_complete","turn_id":"one","started_at":100,"completed_at":150,"duration_ms":2750})
            ),
            Some(json!(3))
        );
        assert_eq!(
            feed("", json!({"type":"task_started","turn_id":"two"})),
            None
        );
        assert_eq!(
            feed(
                "2026-01-01T00:00:10Z",
                json!({"type":"task_complete","turn_id":"two"})
            ),
            None
        );
        assert_eq!(
            feed(
                "2026-01-01T00:01:01.950Z",
                json!({"type":"task_started","turn_id":"three"})
            ),
            None
        );
        assert_eq!(
            feed(
                "2026-01-01T00:01:04.120Z",
                json!({"type":"task_complete","turn_id":"three"})
            ),
            Some(json!(2))
        );
        assert_eq!(
            feed(
                "",
                json!({"type":"turn_completed","started_at":110,"completed_at":121})
            ),
            Some(json!(11))
        );
        assert_eq!(
            feed(
                "",
                json!({"type":"turn_completed","started_at":121,"completed_at":110})
            ),
            None
        );
        assert_eq!(
            feed("", json!({"type":"turn_completed","duration_ms":5})),
            Some(json!(1))
        );
        assert_eq!(
            feed(
                "",
                json!({"type":"turn_completed","duration_ms":1000,"status":"failed"})
            ),
            None
        );
    }

    #[test]
    fn codex_duration_is_bound_to_a_matching_turn() {
        let mut r = Record::default();
        let first = "00000000-0000-0000-0000-000000000001";
        let second = "00000000-0000-0000-0000-000000000002";
        r.line(
            Source::Codex,
            br#"{"type":"session_meta","payload":{"id":"thread"}}"#,
            1,
            false,
        );
        for p in [
            json!({"type":"task_started","turn_id":first,"started_at":100}),
            json!({"type":"task_started","turn_id":second,"started_at":120}),
            json!({"type":"task_complete","turn_id":first,"duration_ms":90000}),
            json!({"type":"task_complete","turn_id":second,"completed_at":126}),
        ] {
            r.line(
                Source::Codex,
                json!({"type":"event_msg","payload":p})
                    .to_string()
                    .as_bytes(),
                99,
                false,
            );
        }
        assert_eq!(
            r.snapshot(Source::Codex, 99).unwrap().1["turnDurationSec"],
            6
        );
    }

    #[test]
    fn claude_duration_only_uses_a_turn_summary_and_resets_with_new_messages() {
        let mut r = Record::default();
        let mut feed = |mut v: Value| {
            v["sessionId"] = json!("thread");
            r.line(Source::Claude, v.to_string().as_bytes(), 123, false);
            r.snapshot(Source::Claude, 123)
                .unwrap()
                .1
                .get("turnDurationSec")
                .cloned()
        };
        assert_eq!(
            feed(json!({"type":"assistant","message":{"stop_reason":"end_turn"}})),
            None
        );
        assert_eq!(
            feed(json!({"type":"system","subtype":"turn_duration","durationMs":12003})),
            Some(json!(12))
        );
        assert_eq!(
            feed(json!({"type":"system","subtype":"stop_hook_summary","durationMs":1800})),
            Some(json!(12))
        );
        assert_eq!(
            feed(json!({"type":"user","message":{"content":"next"}})),
            None
        );
        assert_eq!(
            feed(json!({"type":"assistant","message":{"stop_reason":"end_turn"}})),
            None
        );
        assert_eq!(
            feed(json!({"type":"system","subtype":"turn_duration","durationMs":-1})),
            None
        );
        assert_eq!(
            feed(json!({"type":"system","subtype":"turn_duration","duration_ms":5100})),
            Some(json!(5))
        );
    }

    #[test]
    fn identical_inputs_advance_history_in_the_same_second_but_tool_activity_does_not() {
        let mut r = Record::default();
        let mut feed = |line: &[u8]| {
            r.line(Source::Codex, line, 42, false);
            r.snapshot(Source::Codex, 42)
                .map(|(_, row)| row["transcriptRevision"].clone())
        };
        feed(br#"{"type":"session_meta","payload":{"id":"thread"}}"#);
        let message =
            br#"{"type":"event_msg","payload":{"type":"user_message","message":"again"}}"#;
        assert_eq!(feed(message), Some(json!(1)));
        assert_eq!(feed(message), Some(json!(2)));
        assert_eq!(feed(br#"{"type":"response_item","payload":{"type":"function_call","name":"read_file"}}"#), Some(json!(2)));
        assert_eq!(
            feed(br#"{"type":"event_msg","payload":{"type":"token_count"}}"#),
            Some(json!(2))
        );
    }

    #[test]
    fn pet_activity_uses_typed_events_and_never_keeps_reasoning_or_arguments() {
        let mut record = Record::default();
        record.line(
            Source::Codex,
            br#"{"type":"session_meta","payload":{"id":"thread"}}"#,
            1,
            false,
        );
        for (ty, payload, phase) in [
            ("event_msg", json!({"type":"task_started"}), "thinking"),
            (
                "response_item",
                json!({"type":"function_call","name":"read_file","arguments":"private"}),
                "reading",
            ),
            (
                "response_item",
                json!({"type":"custom_tool_call","name":"apply_patch"}),
                "writing",
            ),
            (
                "response_item",
                json!({"type":"function_call","name":"exec_command"}),
                "executing",
            ),
            (
                "response_item",
                json!({"type":"reasoning","text":"private"}),
                "thinking",
            ),
            ("event_msg", json!({"type":"turn_paused"}), "paused"),
            ("event_msg", json!({"type":"turn_resumed"}), "thinking"),
            ("event_msg", json!({"type":"turn_aborted"}), "cancelled"),
        ] {
            record.line(
                Source::Codex,
                json!({"type":ty,"payload":payload}).to_string().as_bytes(),
                10,
                false,
            );
            let row = record.snapshot(Source::Codex, 10).unwrap().1;
            assert_eq!(row["petActivity"], phase);
            assert!(!row.to_string().contains("private"));
        }
        let mut record = Record::default();
        for (name, phase) in [
            ("Read", "reading"),
            ("Edit", "writing"),
            ("Bash", "executing"),
            ("TodoWrite", "thinking"),
        ] {
            let line = json!({"sessionId":"test","type":"assistant","message":{"content":[{"type":"tool_use","name":name}]}});
            record.line(Source::Claude, line.to_string().as_bytes(), 10, false);
            assert_eq!(
                record.snapshot(Source::Claude, 10).unwrap().1["petActivity"],
                phase
            );
        }
    }

    #[test]
    fn claude_session_cost_is_never_added_twice() {
        let mut record = Record::default();
        for v in [
            json!({"type":"assistant","sessionId":"cc","message":{"stop_reason":"end_turn"}}),
            json!({"type":"cost-state","sessionId":"cc","totalCostUSD":0.003,"hasUnknownModelCost":false}),
            json!({"type":"cost-state","sessionId":"cc","totalCostUSD":0.003}),
            json!({"type":"cost-state","sessionId":"cc","totalCostUSD":20.0,"hasUnknownModelCost":true}),
        ] {
            record.line(Source::Claude, v.to_string().as_bytes(), 1500, false);
        }
        let row = record.snapshot(Source::Claude, 1510).unwrap().1;
        assert_eq!(row["costUsd"], 0.003);
        assert_eq!(row["status"], "done");
    }

    #[test]
    fn sparse_counter_updates_do_not_erase_or_renew_an_older_quota() {
        let mut record = Record::default();
        record.line(
            Source::Codex,
            br#"{"type":"session_meta","payload":{"id":"session-A","cwd":"/example"}}"#,
            1000,
            false,
        );
        for (at, limits) in [
            (
                1000,
                json!({"primary":{"window_minutes":300,"used_percent":11,"resets_at":2300}}),
            ),
            (
                1200,
                json!({"secondary":{"window_minutes":10080,"used_percent":48,"resets_at":9000}}),
            ),
            (
                1010,
                json!({"secondary":{"window_minutes":10080,"used_percent":50,"resets_at":9000}}),
            ),
            (1400, json!({"primary":null})),
            (1410, json!(null)),
        ] {
            let body = json!({"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":3392570000_u64}},"rate_limits":limits}});
            record.line(Source::Codex, body.to_string().as_bytes(), at, false);
        }
        let (_, row) = record.snapshot(Source::Codex, 1500).unwrap();
        assert_eq!(row["quota"], 89);
        assert_eq!(row["quotaAt"], 1000);
        assert_eq!(row["weekly"], 52);
        assert_eq!(row["weeklyAt"], 1200);
        assert_eq!(row["tokens"], 3392570000_u64);
        let (_, row) = record.snapshot(Source::Codex, 2300).unwrap();
        assert_eq!(row["quota"], -1);
        assert_eq!(row["weekly"], 52);
    }
}
