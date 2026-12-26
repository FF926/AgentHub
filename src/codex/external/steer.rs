//! A short-lived connection to the same local app-server that owns the turn.
//! Never resume, subscribe, grant an approval, or start a private replacement.
use super::{identifier, is_thread_id, local::Socket, resume, wire::Frame};
use serde_json::{json, Value};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const BUSY: &str = "原会话正在等待处理，请先回答问题或处理审批。";
const CHANGED: &str = "原会话或回合已变化，补充未发送。";
const UNKNOWN: &str = "无法确认本轮补充是否送达，请先查看原 Codex 会话。";

struct Client {
    io: Socket,
    deadline: Instant,
}

impl Client {
    fn open() -> Option<Self> {
        let io = Socket::open()?;
        let deadline = Instant::now() + Duration::from_secs(4);
        let Frame::Ready = io.rx.recv_timeout(Duration::from_secs(2)).ok()? else {
            return None;
        };
        let client = Self { io, deadline };
        let response = client.rpc(1, "initialize", json!({
            "clientInfo":{"name":"agenthub_input","title":"AgentHub","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true}
        }))?;
        if !response["result"].is_object() || !response["error"].is_null() {
            return None;
        }
        client.io.send(json!({"method":"initialized"}))?;
        Some(client)
    }

    fn rpc(&self, id: u64, method: &str, params: Value) -> Option<Value> {
        if Instant::now() >= self.deadline {
            return None;
        }
        self.io
            .send(json!({"id":id, "method":method, "params":params}))?;
        loop {
            let left = self.deadline.checked_duration_since(Instant::now())?;
            match self.io.rx.recv_timeout(left).ok()? {
                Frame::Ping(data) => self.io.pong(data)?,
                Frame::Json(v) if v.get("method").is_none() && v["id"] == id => return Some(v),
                Frame::Json(v) if v.get("id").is_none() && v["method"].is_string() => {}
                _ => return None,
            }
        }
    }
}

pub(in crate::codex) struct ActiveTurn {
    client: Client,
    session: String,
    pub(in crate::codex) turn: String,
}

pub(super) fn check_active(thread: &Value, session: &str, cwd: &str) -> Result<(), &'static str> {
    resume::check_identity(thread, session, cwd)?;
    if thread["status"]["type"] != "active"
        || !matches!(
            thread["source"].as_str(),
            Some("cli" | "vscode" | "appServer" | "exec")
        )
    {
        return Err(CHANGED);
    }
    if !thread["status"]["activeFlags"]
        .as_array()
        .is_some_and(Vec::is_empty)
    {
        return Err(BUSY);
    }
    Ok(())
}

pub(super) fn current_turn(page: &Value) -> Result<&str, &'static str> {
    let [last] = page["data"].as_array().ok_or(CHANGED)?.as_slice() else {
        return Err(CHANGED);
    };
    if last["status"] != "inProgress" || !last["error"].is_null() {
        return Err(CHANGED);
    }
    last["id"].as_str().filter(|s| identifier(s)).ok_or(CHANGED)
}

fn accepted(response: &Value, turn: &str) -> Result<(), &'static str> {
    if response["error"].is_object() {
        return Err("Codex 拒绝本轮补充，请核对会话状态。");
    }
    if response["error"].is_null() && response["result"]["turnId"] == turn {
        Ok(())
    } else {
        Err(UNKNOWN)
    }
}

impl ActiveTurn {
    // Only a missing live transport or an unloaded/idle thread can fall
    // through to the independently validated durable queue, before a write.
    pub(in crate::codex) fn inspect(
        cwd: &str,
        session: &str,
    ) -> Result<Option<Self>, &'static str> {
        if !is_thread_id(session) || !resume::local_dir(cwd).is_some_and(Path::is_dir) {
            return Err(CHANGED);
        }
        let Some(client) = Client::open() else {
            return Ok(None);
        };
        let Some(reply) = client.rpc(
            2,
            "thread/read",
            json!({"threadId":session,"includeTurns":false}),
        ) else {
            return Ok(None);
        };
        if reply["error"].is_object() && reply["result"].is_null() {
            return Ok(None);
        }
        let thread = &reply["result"]["thread"];
        if matches!(
            thread["status"]["type"].as_str(),
            Some("notLoaded" | "idle")
        ) {
            resume::check_identity(thread, session, cwd)?;
            return Ok(None);
        }
        check_active(thread, session, cwd)?;
        let page = client
            .rpc(
                3,
                "thread/turns/list",
                json!({
                    "threadId":session,"limit":1,"sortDirection":"desc","itemsView":"notLoaded"
                }),
            )
            .ok_or(CHANGED)?;
        if !page["error"].is_null() {
            return Err(CHANGED);
        }
        let turn = current_turn(&page["result"])?.to_owned();
        Ok(Some(Self {
            client,
            session: session.to_owned(),
            turn,
        }))
    }

    // Consuming the connection makes a second write after an ambiguous
    // timeout impossible. An explicit rejection also never triggers a retry.
    pub(in crate::codex) fn submit(
        mut self,
        message_id: &str,
        text: &str,
    ) -> Result<(), &'static str> {
        self.client.deadline = Instant::now() + Duration::from_secs(10);
        let response = self
            .client
            .rpc(
                4,
                "turn/steer",
                json!({
                    "threadId": self.session, "expectedTurnId": self.turn,
                    "clientUserMessageId": message_id,
                    "input":[{"type":"text","text":text,"text_elements":[]}]
                }),
            )
            .ok_or(UNKNOWN)?;
        accepted(&response, &self.turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn active_parent_only_without_pending_decisions() {
        let cwd = std::env::current_dir().unwrap();
        let dir = cwd.to_str().unwrap();
        let mut row = json!({"id":"session","source":"appServer","cwd":dir,
            "status":{"type":"active","activeFlags":[]}});
        assert!(check_active(&row, "session", dir).is_ok());
        assert!(check_active(&row, "other", dir).is_err());
        for flag in ["waitingOnApproval", "waitingOnUserInput"] {
            row["status"]["activeFlags"] = json!([flag]);
            assert_eq!(check_active(&row, "session", dir), Err(BUSY));
        }
        row["status"]["activeFlags"] = json!([]);
        row["parentThreadId"] = json!("parent");
        assert!(check_active(&row, "session", dir).is_err());
    }

    #[test]
    fn requires_current_turn_and_exact_acknowledgement() {
        let page = json!({"data":[{"id":"turn_1","status":"inProgress"}]});
        assert_eq!(current_turn(&page), Ok("turn_1"));
        for phase in ["completed", "interrupted", "failed"] {
            assert!(current_turn(&json!({"data":[{"id":"turn_1","status":phase}]})).is_err());
        }
        assert!(accepted(&json!({"result":{"turnId":"turn_1"}}), "turn_1").is_ok());
        assert!(accepted(&json!({"result":{"turnId":"turn_2"}}), "turn_1").is_err());
        assert!(accepted(&json!({"error":{"code":-1}}), "turn_1").is_err());
        assert!(accepted(&json!({}), "turn_1").is_err());
    }
}
