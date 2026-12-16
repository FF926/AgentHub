//! A transcript is evidence of activity. Only a separately checked, idle CLI
//! session can be resumed and every write is explicitly confirmed by the user.
use super::*;
const PREFIX: &str = "antigravity:";

fn sid(r: &Value) -> Option<&str> {
    let raw = r["sourceId"].as_str()?.strip_prefix(PREFIX)?;
    (!raw.is_empty()
        && raw.len() <= 128
        && raw
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')))
    .then_some(raw)
}

pub(super) fn channel(r: &Value) -> &'static str {
    if r["agyOrigin"] != "cli" || status(r) != "done" {
        return "agyUnsupported";
    }
    let Some(id) = sid(r) else {
        return "agyUnsupported";
    };
    if r["verified"] == true
        && r["sessionId"] == id
        && r["cwd"]
            .as_str()
            .is_some_and(|p| std::path::Path::new(p).is_absolute())
    {
        "agyResume"
    } else {
        "agyCheck"
    }
}

pub(super) fn reason(row: &Value) -> &'static str {
    match row["agyOrigin"].as_str() {
        Some("app") => "请在设置中启用 Antigravity 直连并重启原应用。未连接时可复制草稿。",
        Some("ide") => "IDE 会话需在原窗口发送。可复制草稿，或带上下文新建。",
        Some("conflict") => "多个客户端有相同编号，已停止读取和发送。",
        Some("cli") if status(row) == "running" => {
            "原任务仍在运行，结束后可以连接。现在可以写草稿。"
        }
        Some("cli") => "原任务状态未确认。可复制草稿或新建独立会话。",
        _ => "暂时无法确认会话来源。可复制草稿，回原窗口发送。",
    }
}

pub(super) fn refresh(r: &mut Value, before: &Value, token: String) {
    if !matches!(
        r["agyOrigin"].as_str(),
        Some("cli" | "app" | "ide" | "conflict")
    ) {
        r["agyOrigin"] = json!("unknown");
    }
    let same = before["sourceId"] == r["sourceId"]
        && before["agyOrigin"] == r["agyOrigin"]
        && before["status"] == r["status"]
        && before["updated"] == r["updated"]
        && (before["cwd"] == r["cwd"] || r["cwd"] == "");
    if same
        && matches!(
            before["relay"].as_str(),
            Some("agyCheck" | "agyChecking" | "agyResume" | "agyUnsupported")
        )
    {
        for field in [
            "request",
            "relay",
            "readonly",
            "canReply",
            "canText",
            "replyHint",
            "verified",
            "verifyError",
            "sessionId",
            "cwd",
            "project",
        ] {
            if let Some(v) = before.get(field) {
                r[field] = v.clone()
            }
        }
        return;
    }
    r["verified"] = json!(false);
    r["verifyError"] = json!("");
    r["sessionId"] = json!("");
    let mode = channel(r);
    set_route(r, mode, token);
}

#[derive(Clone)]
struct Check {
    id: String,
    key: String,
    sid: String,
    nonce: String,
    epoch: u64,
}
fn reserve(h: &mut Hub, j: &Value) -> Result<Check, String> {
    let id = j["id"].as_str().ok_or("请选择会话。")?;
    if h.watch.is_none() || h.stopping || h.testing {
        return Err("请先开启本机观察并退出演示。".into());
    }
    if h.items
        .values()
        .filter(|e| e.row["relay"] == "agyChecking")
        .count()
        >= 2
    {
        return Err("已有两个会话正在核对，请稍候。".into());
    }
    let nonce = h.token();
    let entry = h.items.get(id).ok_or("会话已关闭。")?;
    let r = &entry.row;
    let key = entry.key.clone().ok_or("请选择本机已有的会话。")?;
    if r["agent"] != "Antigravity"
        || r["sourceId"] != key
        || r["relay"] != "agyCheck"
        || channel(r) != "agyCheck"
        || j["request"].as_str().is_none_or(str::is_empty)
        || j["request"] != r["request"]
        || h.items
            .values()
            .any(|e| e.sender.is_some() && e.row["sourceId"] == key)
    {
        return Err("无法连接此会话，请核对来源和最新状态。".into());
    }
    let job = Check {
        id: id.to_owned(),
        key,
        sid: sid(r).unwrap().to_owned(),
        nonce: nonce.clone(),
        epoch: h.epoch,
    };
    let r = &mut h.items.get_mut(id).unwrap().row;
    r["verifyError"] = json!("");
    set_route(r, "agyChecking", nonce);
    h.changed();
    Ok(job)
}
fn finish(h: &mut Hub, job: &Check, result: Result<String, String>) {
    if h.epoch != job.epoch || h.watch.is_none() || h.stopping || h.testing {
        return;
    }
    let nonce = h.token();
    let Some(e) = h.items.get_mut(&job.id) else {
        return;
    };
    let r = &mut e.row;
    if e.key.as_ref() != Some(&job.key)
        || r["sourceId"] != job.key
        || r["request"] != job.nonce
        || r["relay"] != "agyChecking"
        || channel(r) != "agyCheck"
    {
        return;
    }
    let path = result.and_then(|p| {
        let current = r["cwd"].as_str().unwrap_or("");
        if !std::path::Path::new(&p).is_absolute()
            || p.chars().count() > 4096
            || p.chars().any(char::is_control)
            || (!current.is_empty() && std::path::Path::new(current) != std::path::Path::new(&p))
        {
            Err("本地项目与 CLI 工作目录不同，未连接。".to_owned())
        } else {
            Ok(p)
        }
    });
    match path {
        Ok(path) => {
            r["cwd"] = json!(path);
            r["project"] = json!(std::path::Path::new(&path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Antigravity"));
            r["sessionId"] = json!(job.sid);
            r["verified"] = json!(true);
            set_route(r, "agyResume", nonce);
        }
        Err(reason) => {
            set_route(r, "agyCheck", nonce);
            r["verifyError"] = json!(short(&reason, 240));
            r["replyHint"] = r["verifyError"].clone();
        }
    }
    h.changed();
}
pub(super) fn begin(j: &Value) -> Result<(), String> {
    let job = mutate(|h| reserve(h, j))?;
    let ticket = job.clone();
    if thread::Builder::new()
        .name("agenthub-agy-check".into())
        .spawn(move || {
            let result = crate::acp::resolve_agy(&ticket.sid);
            mutate(|h| finish(h, &ticket, result));
        })
        .is_err()
    {
        let err = "无法启动连接检查，请重试。".to_string();
        mutate(|h| finish(h, &job, Err(err.clone())));
        return Err(err);
    }
    Ok(())
}
