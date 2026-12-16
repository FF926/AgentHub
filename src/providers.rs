//! One quota sample per provider and billing window. Session token counters
//! never substitute for account percentages or money.
use crate::{bridge, usage};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    env,
    path::PathBuf,
};

pub const AGENTS: [&str; 4] = ["Codex", "Claude Code", "ZCode", "Antigravity"];

pub fn cli(agent: &str) -> bool {
    match agent {
        "Codex" => crate::codex::available(),
        "Claude Code" => crate::claude_cli::available(),
        "Antigravity" | "ZCode" => crate::acp::executable(agent).is_some(),
        _ => false,
    }
}

#[derive(Default)]
pub struct Inventory {
    pub ready: HashSet<String>,
    pub detected: HashSet<String>,
    pub accounts: HashMap<String, Value>,
    pub scanned: bool,
}
pub fn detect() -> Inventory {
    let mut state = Inventory {
        scanned: true,
        ..Inventory::default()
    };
    for agent in AGENTS {
        if cli(agent) {
            state.ready.insert(agent.into());
        }
    }
    state.detected.extend(crate::extra::detected());
    state
}
fn value(t: &Value, k: &str) -> u64 {
    t[k].as_u64().unwrap_or(0)
}
fn window(dest: &mut Value, src: &Value, now: u64, source: &str) {
    for (key, at, reset) in usage::WINDOWS {
        let Some(q) = src[key].as_f64().filter(|n| (0.0..=100.0).contains(n)) else {
            continue;
        };
        let measured = value(src, at).max(if value(src, at) == 0 {
            value(src, "updated")
        } else {
            0
        });
        let until = value(src, reset);
        if (until > 0 && until <= now)
            || (until == 0
                && now.saturating_sub(measured) > if key == "quota" { 18000 } else { 604800 })
            || measured < value(dest, at)
        {
            continue;
        }
        dest[key] = json!(q.round() as i64);
        dest[at] = json!(measured);
        dest[reset] = json!(until);
        let current = dest["source"].as_str().unwrap_or("");
        if current.is_empty() || key == "quota" {
            dest["source"] = json!(source);
        }
    }
}
fn sampled(v: &Value) -> u64 {
    value(v, "quotaAt").max(value(v, "weeklyAt"))
}

fn expired(v: &Value, now: u64) -> bool {
    let expiry = value(v, "expiresAt");
    expiry != 0 && now >= expiry
}

// Desktop snapshots describe a single provider, plan and model. Never keep a
// missing weekly window from a different account, or splice two model groups.
fn desktop_account(row: &mut Value, delta: &Value, agent: &str, now: u64) {
    let at = sampled(delta);
    let mut fresh = json!({});
    if at > 0 && at <= now && !expired(delta, now) {
        window(
            &mut fresh,
            delta,
            now,
            delta["source"].as_str().unwrap_or(agent),
        );
    }
    if sampled(&fresh) == 0 {
        // A background cache miss should not evict a still-valid on-demand
        // CLI reading. A failed explicit query can indicate an account change.
        if agent == "Antigravity"
            && delta["manual"] != true
            && !expired(row, now)
            && sampled(row) > 0
        {
            return;
        }
        *row = json!({"usageError":delta["usageError"].as_str().unwrap_or("")});
        return;
    }
    if sampled(row) > at && !expired(row, now) {
        return;
    }
    let max_age = if agent == "Antigravity" { 1800 } else { 600 };
    let end = at.saturating_add(max_age);
    let limit = value(delta, "expiresAt");
    fresh["expiresAt"] = json!(if limit > 0 { end.min(limit) } else { end });
    for key in ["quotaLabel", "weeklyLabel", "usageDetail", "usageError"] {
        if let Some(label) = delta[key].as_str() {
            fresh[key] = json!(label);
        }
    }
    *row = fresh;
}

impl Inventory {
    pub fn account(&mut self, agent: &str, delta: Value) {
        let row = self
            .accounts
            .entry(agent.to_owned())
            .or_insert_with(|| json!({}));
        if matches!(agent, "ZCode" | "Antigravity") {
            desktop_account(row, &delta, agent, bridge::now());
            return;
        }
        window(
            row,
            &delta,
            bridge::now(),
            delta["source"].as_str().unwrap_or("CLI"),
        );
        row["usageError"] = json!(delta["usageError"].as_str().unwrap_or(""));
    }
    pub fn render(&self, rows: &[&Value], demo: bool, watching: bool, now: u64) -> Vec<Value> {
        AGENTS.into_iter().map(|agent|{
            let mut item=json!({"agent":agent,"available":false,"canStart":false,"detected":false,
             "quota":-1,"weekly":-1,"tokens":0,"costUsd":-1.0,"resetAt":0,"weeklyResetAt":0,
             "quotaAt":0,"weeklyAt":0,"usageError":"","hint":"","source":"","sessions":0});
            let mut tokens=0u64;
            let mut costs=None;
            let mut count=0;
            let mut totals:HashMap<&str,(u64,Option<f64>)>=HashMap::new();
            for t in rows.iter().filter(|t|t["agent"]==agent){
                let k=t["sourceId"].as_str().filter(|v|!v.is_empty()).unwrap_or(t["id"].as_str().unwrap_or(""));
                let entry=totals.entry(k).or_default();
                entry.0=entry.0.max(value(t,"tokens"));
                if let Some(x)=t["costUsd"].as_f64().filter(|x|x.is_finite()&&*x>=0.){entry.1=Some(entry.1.unwrap_or(0.).max(x))}
                if demo || !matches!(agent,"Antigravity"|"ZCode") {window(&mut item,t,now,if demo {"演示"}else if t["sessionId"].as_str().is_some_and(|s|!s.is_empty()){"本机日志"}else{"会话"});}
                count+=1;
            }
            for (v,c) in totals.values(){tokens=tokens.saturating_add(*v);if let Some(x)=c{costs=Some(costs.unwrap_or(0.)+x);}}
            if !demo {
                if let Some(account)=self.accounts.get(agent).filter(|a| !expired(a,now)){
                    window(&mut item,account,now,account["source"].as_str().unwrap_or("CLI"));
                    if sampled(&item) > 0 {
                        for key in ["quotaLabel","weeklyLabel","usageDetail","expiresAt"] {
                            if let Some(v) = account.get(key) { item[key] = v.clone() }
                        }
                    }
                    item["usageError"]=json!(account["usageError"].as_str().unwrap_or(""));
                }
            }
            let ready=!demo&&self.ready.contains(agent);
            item["available"]=json!(ready);
            item["canStart"]=json!(ready);
            item["detected"]=json!(count>0||sampled(&item)>0||ready||(!demo&&self.detected.contains(agent)));
            item["sessions"]=json!(count);
            item["tokens"]=json!(tokens);
            item["costUsd"]=json!(costs.unwrap_or(-1.));
            let hint=if demo {"本地演示数据"}else if !self.scanned{"正在检测本机客户端"}else if ready {
                match agent {
                    "Codex"=>"可新建、续聊或补充消息",
                    "Claude Code"=>"可新建、续聊和处理提问",
                    "Antigravity"=>"点击刷新用量读取 agy 套餐",
                    _=>"ZCode ACP · 支持新建和追问"
                }
            }else {match agent {
                "Codex"=>"需安装并登录 Codex CLI 才能续聊",
                "Claude Code"=>"请安装并登录 Claude Code CLI",
                "ZCode"=>"本机记录 · 新建需 zcode-acp server",
                _=>"本机记录 · 新建需安装并登录 agy"
            }};
            item["hint"]=json!(hint);
            if item["source"]=="" {
                item["source"]=json!(if demo{"演示"}else if costs.is_some(){"本机会话费用"}else if tokens>0{"本机日志"}else if !watching{"未开启观察"}else{"暂无读数"});
            }
            if item["quota"]==-1 && item["weekly"]==-1 && item["usageError"]=="" && !demo {
                item["usageError"]=json!(match agent{
                    "ZCode"=>"在 ZCode 打开个人套餐，再点刷新用量",
                    "Antigravity"=>"登录 agy 后点刷新用量，或配置状态行",
                    _ if !watching=>"开启观察或点刷新读取本机用量",
                    _=>"暂无有效套餐数据"
                })
            }
            item
        }).collect()
    }
}

// A presence marker only. Do not store paths, message bodies, or account data.
fn marker() -> Option<PathBuf> {
    let base = PathBuf::from(env::var_os(if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    })?);
    if !base.is_absolute() {
        return None;
    }
    Some(
        base.join(if cfg!(windows) {
            "AgentHub"
        } else {
            ".agenthub"
        })
        .join("observe.enabled"),
    )
}
pub fn saved() -> bool {
    marker().is_some_and(|p| {
        p.symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == 0)
    })
}
pub fn remember(enabled: bool) -> Result<(), String> {
    let p = marker().ok_or("找不到偏好设置目录")?;
    if enabled {
        let dir = p.parent().ok_or("偏好目录无效")?;
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("本地通道目录未就绪，无法记住设置".into());
        }
        if saved() {
            return Ok(());
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(p)
            .map_err(|_| "无法保存本机观察设置")?;
    } else if saved() {
        std::fs::remove_file(p).map_err(|_| "无法移除本机观察设置")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn billing_windows_are_not_token_totals() {
        let inventory = Inventory::default();
        let a = json!({"agent":"Codex","sourceId":"codex:id","tokens":3392570000u64,"updated":510,"quota":-1});
        let b = json!({"agent":"Codex","sourceId":"codex:id","tokens":3400,"quotaAt":300,"quota":89,"resetAt":600,"weeklyAt":300,"weekly":63,"weeklyResetAt":900,"sessionId":"id"});
        let v = inventory.render(&[&a, &b], false, true, 520);
        assert_eq!(v[0]["tokens"], 3392570000u64);
        assert_eq!(v[0]["quota"], 89);
        assert_eq!(v[0]["weekly"], 63);
        assert_eq!(v[1]["quota"], -1);
        assert_eq!(v[2]["costUsd"], -1.0);
        let v = inventory.render(&[&b, &a], false, true, 601);
        assert_eq!(v[0]["quota"], -1);
        assert_eq!(v[0]["weekly"], 63);
    }
    #[test]
    fn desktop_samples_bind_windows_to_the_same_plan() {
        let mut inv = Inventory::default();
        let now = bridge::now();
        for (idx, name) in [(2, "ZCode"), (3, "Antigravity")] {
            inv.account(name,json!({"source":"plan A","quotaAt":now-90,"quota":47,"weeklyAt":now-90,"weekly":85}));
            inv.account(name,json!({"source":"plan B","quotaAt":now,"quota":0,"quotaLabel":"体验","usageDetail":"剩余 0 次","expiresAt":now+125}));
            inv.account(name, json!({"source":"older","quotaAt":now-5,"quota":97}));
            let v = inv.render(&[], false, true, now);
            assert_eq!(v[idx]["quota"], 0);
            assert_eq!(v[idx]["weekly"], -1);
            assert_eq!(v[idx]["source"], "plan B");
            assert_eq!(v[idx]["quotaLabel"], "体验");
            assert_eq!(v[idx]["usageDetail"], "剩余 0 次");
            assert_eq!(v[idx]["detected"], true);
            let expired = inv.render(&[], false, true, now + 125);
            assert_eq!(expired[idx]["quota"], -1);
            assert!(expired[idx]["usageDetail"].is_null());
            inv.account(name, json!({"manual":false,"usageError":"未找到缓存"}));
            assert_eq!(
                inv.render(&[], false, true, now)[idx]["quota"],
                if name == "ZCode" { -1 } else { 0 }
            );
            inv.account(name, json!({"manual":true,"usageError":"已退出"}));
            assert_eq!(inv.render(&[], false, true, now)[idx]["quota"], -1);
        }
    }

    #[test]
    fn refresh_errors_preserve_previously_verified_data() {
        let mut inv = Inventory::default();
        let now = bridge::now();
        inv.account("Codex", json!({"quota":0,"quotaAt":now,"resetAt":now+500}));
        inv.account("Codex", json!({"usageError":"offline"}));
        let rows = inv.render(&[], false, true, now);
        assert_eq!(rows[0]["quota"], 0);
        assert_eq!(rows[0]["usageError"], "offline");
        assert_eq!(inv.render(&[], true, true, now)[0]["quota"], -1);
    }
}
