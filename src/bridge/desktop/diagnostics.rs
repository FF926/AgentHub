// Diagnostics never grant access or contain a title, directory or chat text.
// The agent and its authenticated, live identity are rechecked at dispatch.
use super::*;
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Default, PartialEq)]
struct Details {
    state: &'static str,
    version: String,
    seen_count: usize,
    skipped: HashMap<String, &'static str>,
}
pub(super) struct Report {
    details: Details,
    sampled: Instant,
}

fn allowed(agent: &str, state: &str) -> Option<&'static str> {
    let options: &[&str] = match agent {
        ZC => &[
            "loading",
            "grantRequired",
            "listTimeout",
            "listFailed",
            "apiUnsupported",
            "badList",
        ],
        AG => &["apiMissing", "launcherUnsupported"],
        _ => &[],
    };
    options.iter().copied().find(|v| *v == state)
}

fn version(data: &Value) -> String {
    let v = string(data, "version");
    if v.len() <= 24 && v.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        v.into()
    } else {
        String::new()
    }
}

fn reason(code: &str) -> &'static str {
    match code {
        "archived" => "此任务已归档。请在 ZCode 恢复原任务。",
        "permission" => "此任务不在 ZCode 当前主机可访问的范围内。请在本机打开原任务并检查授权。",
        "noPermission" => "请在 ZCode 插件详情的「权限」中允许会话读写。",
        "unsupportedId" => "当前 ZCode 不支持此记录的编号。请打开原任务检查。",
        "workspace" | "noWorkspace" => "ZCode 未提供本机工作目录。请在原项目打开此任务。",
        "ambiguous" => "多个工作区有相同编号。为避免发错，已暂停回复。",
        "remote" => "此任务属于远端工作区。请在原客户端处理。",
        "limit" => "此任务不在近期列表中。请在 ZCode 打开它，再点重新核对。",
        "missing" => "ZCode 未找到这个任务。请在 ZCode 打开原对话，再点重新核对。",
        "readonly" => "ZCode 将此任务标为只读。请检查原任务是否可继续。",
        "unavailable" => "ZCode 暂时不能读取此任务。请打开原任务后重新核对。",
        _ => "",
    }
}

fn remember(h: &mut Hub, agent: &str, details: Details) {
    if let Some(prev) = h.desktop.reports.get_mut(agent) {
        prev.sampled = Instant::now();
        if prev.details == details {
            return;
        }
        prev.details = details;
    } else {
        h.desktop.reports.insert(
            agent.to_owned(),
            Report {
                details,
                sampled: Instant::now(),
            },
        );
    }
    h.changed();
}

pub(super) fn problem(h: &mut Hub, agent: &str, client: &str, v: &Value, state: &str) -> bool {
    let Some(state) = allowed(agent, state) else {
        return false;
    };
    if !permitted(h) || h.desktop.online(agent).is_some_and(|p| p.client != client) || !monitor(h) {
        return false;
    }
    // A host may stay running after revoking its permissions. Take it off
    // the writable path right away. Never resume an old unclaimed job.
    if h.desktop.peers.remove(agent).is_some() {
        expire(h);
        h.changed();
    }
    remember(
        h,
        agent,
        Details {
            state,
            version: version(v),
            ..Default::default()
        },
    );
    true
}

pub(super) fn online(h: &mut Hub, agent: &str, v: &Value) {
    let mut info = Details {
        state: "online",
        version: version(v),
        ..Default::default()
    };
    if agent == ZC {
        info.seen_count = v["seenCount"].as_u64().unwrap_or(0).min(9999) as usize;
        for row in v["diagnostics"].as_array().into_iter().flatten().take(128) {
            let sid = string(row, "sessionId");
            let note = reason(string(row, "reason"));
            if valid_zid(sid) && !note.is_empty() {
                info.skipped.insert(sid.into(), note);
            }
        }
    }
    remember(h, agent, info);
}

pub(super) fn expire_reports(h: &mut Hub) {
    let before = h.desktop.reports.len();
    h.desktop.reports.retain(|_, r| r.sampled.elapsed() < LEASE);
    if h.desktop.reports.len() != before {
        h.changed();
    }
}

fn local_issue(h: &Hub) -> Option<(&'static str, &'static str)> {
    if h.testing {
        return Some(("demo", "请先退出演示模式。"));
    }
    if !permitted(h) {
        return Some(("watchOff", "请在 AgentHub 设置中开启本机观察。"));
    }
    match crate::ipc::status() {
        "busy" => Some((
            "busy",
            "本机通道已被占用。请从托盘退出旧版 AgentHub 后重开。",
        )),
        "invalid" => Some((
            "invalid",
            "本机通道无法启动。请检查当前用户的 AgentHub 配置目录权限。",
        )),
        "retrying" => Some(("retrying", "正在恢复本机通信，请稍候。")),
        "offline" if h.initialized => {
            Some(("offline", "本机通道未启动，请退出 AgentHub 后重新打开。"))
        }
        _ => None,
    }
}
fn state(h: &Hub, agent: &str) -> (&'static str, String) {
    if let Some((code, text)) = local_issue(h) {
        return (code, text.into());
    }
    let report = h.desktop.reports.get(agent).map(|r| &r.details);
    if let Some(p) = h.desktop.online(agent) {
        if agent == AG {
            return (
                "online",
                "已连接 Antigravity App。仅可回复归属明确的 App 原会话。".into(),
            );
        }
        let n = p.sessions.len();
        let total = report.map_or(0, |r| r.seen_count).max(n);
        let pending = p
            .sessions
            .values()
            .filter(|row| row["needsAttention"] == true && row["interaction"].is_null())
            .count();
        return if n == 0 {
            (
                "online",
                "ZCode 已连接，暂未返回可写任务。请在 ZCode 打开原会话并核对读写授权。".into(),
            )
        } else if pending > 0 {
            (
                "online",
                format!("ZCode 已连接，已核对 {n}/{total} 条任务，{pending} 条正在等待确认，插件暂未提供表单。"),
            )
        } else {
            (
                "online",
                format!("ZCode 已连接，已检查 {total} 条任务，{n} 条可直接回复。"),
            )
        };
    }
    let stage = report.map_or("", |r| r.state);
    let note =
        match stage {
            "loading" => "已连接 ZCode 扩展，正在核对授权和原任务。",
            "grantRequired" => "ZCode 缺少会话权限。在插件详情的「权限」中允许会话读写。",
            "listTimeout" => "ZCode 返回任务列表超时，正在重试。请确认原项目已加载。",
            "listFailed" => "ZCode 扩展已启动，读取任务列表失败。请在 ZCode 重新加载扩展。",
            "apiUnsupported" => "当前 ZCode 缺少会话接口。请更新客户端并重新加载扩展。",
            "badList" => "ZCode 扩展返回的任务格式无法识别。请更新插件并重新加载。",
            "apiMissing" => "反重力扩展已启动，未找到 agentapi。请更新并重启 Antigravity App。",
            "launcherUnsupported" => "反重力扩展已启动，但无法识别官方启动器。请检查 App 安装。",
            _ if agent == ZC => return (
                "offline",
                if h.desktop.z_inline {
                    "请重启 ZCode，在「扩展」确认激活并授权会话读写。"
                } else if h.desktop.z_reply {
                    "可在新任务运行时补充消息。空闲会话可从官方远控继续。"
                } else {
                    "启用免插件接入即可答题、审批和在运行中补充消息。"
                }.into(),
            ),
            _ if h.desktop.installed => {
                return (
                    "offline",
                    "已配置扩展，尚未收到连接。请完全退出并重启 Antigravity App。".into(),
                )
            }
            _ => {
                return (
                    "notInstalled",
                    "请在设置中启用当前版本的反重力扩展并重启 Antigravity App。".into(),
                )
            }
        };
    (stage, note.into())
}

pub(super) fn decorate(h: &Hub, desktop: &mut Value) {
    let (a, ah) = state(h, AG);
    let (z, zh) = state(h, ZC);
    let version_label = |agent: &str| match h.desktop.reports.get(agent) {
        Some(r) if !r.details.version.is_empty() => r.details.version.as_str(),
        Some(_) => "旧版或未知版本",
        None => "未收到版本",
    };
    let ipc = crate::ipc::status();
    let ipc_label = match ipc {
        "ready" => "正常",
        "retrying" => "重试中",
        "busy" => "已占用",
        "invalid" => "目录或权限异常",
        "starting" => "启动中",
        _ => "未启动",
    };
    desktop["version"] = json!(VERSION);
    desktop["ipc"] = json!(ipc);
    desktop["agyStatus"] = json!(a);
    desktop["zcodeStatus"] = json!(z);
    desktop["agyHint"] = json!(ah);
    desktop["zcodeHint"] = json!(zh);
    desktop["zcodeWritable"] = json!(h.desktop.online(ZC).map_or(0, |p| p.sessions.len()));
    desktop["diagnosis"]=json!(format!(
        "AgentHub {VERSION} · 本机通道{ipc_label}\n本机观察{}\n\nAntigravity App · {}\n{ah}\n\nZCode · {}\n{zh}",
        if permitted(h){"已开启"}else{"已关闭"},version_label(AG),version_label(ZC)));
}

pub(super) fn unavailable(h: &Hub, id: &str, row: &Value) -> Option<String> {
    if h.testing || row["readonly"] != true || waiting(row) {
        return None;
    }
    let agent = string(row, "agent");
    if !(agent == ZC || (agent == AG && row["agyOrigin"] == "app")) {
        return None;
    }
    let e = h.items.get(id)?;
    let key = e.key.as_deref()?;
    if !permitted(h) || h.desktop.online(agent).is_none() {
        return Some(state(h, agent).1);
    }
    if agent == ZC {
        let sid = key.strip_prefix("zcode:")?;
        if !valid_zid(sid) {
            return Some(reason("unsupportedId").into());
        }
        if let Some(live) = h.desktop.live_zcode(key) {
            if !string(row, "cwd").is_empty()
                && !crate::extra::same_workspace(string(row, "cwd"), string(live, "cwd"))
            {
                return Some("同一编号的工作目录不一致。请核对原任务，已暂停发送。".into());
            }
        } else if let Some(reason) = h
            .desktop
            .reports
            .get(ZC)
            .and_then(|r| r.details.skipped.get(sid))
        {
            return Some((*reason).into());
        } else {
            return Some(
                "插件已连接，尚未匹配当前任务。请在 ZCode 打开原对话，再点重新核对。".into(),
            );
        }
    }
    Some("原会话暂不可写。请检查原客户端是否正在等待审批或已切换工作区。".into())
}
