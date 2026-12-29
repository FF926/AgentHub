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
    pub subscriptions: HashMap<String, Value>,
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
fn window(dest: &mut Value, src: &Value, now: u64, source: &str, allow_counts: bool) {
    for (key, at, reset) in usage::WINDOWS {
        let percent = src[key].as_f64().filter(|n| (0.0..=100.0).contains(n));
        let amount_key = if key == "quota" {
            "quotaAmount"
        } else {
            "weeklyAmount"
        };
        let amount = src[amount_key].as_i64().filter(|n| allow_counts && *n >= 0);
        // A slot has exactly one unit. Never paint a count as a percentage.
        let (field, number) = match (percent, amount) {
            (Some(q), None) => (key, q.round() as i64),
            (None, Some(n)) => (amount_key, n),
            _ => continue,
        };
        let measured = match value(src, at) {
            0 => value(src, "updated"),
            measured => measured,
        };
        let until = value(src, reset);
        if measured > now
            || (until > 0 && until <= now)
            || (until == 0
                && now.saturating_sub(measured) > if key == "quota" { 18000 } else { 604800 })
            || measured < value(dest, at)
        {
            continue;
        }
        dest[field] = json!(number);
        dest[at] = json!(measured);
        dest[reset] = json!(until);
        let current = dest["source"].as_str().unwrap_or("");
        if current.is_empty() || key == "quota" {
            dest["source"] = json!(source);
        }
    }
}
fn sampled(v: &Value) -> u64 {
    value(v, "quotaAt")
        .max(value(v, "weeklyAt"))
        .max(value(v, "detailAt"))
}

fn expired(v: &Value, now: u64) -> bool {
    let expiry = value(v, "expiresAt");
    expiry != 0 && now >= expiry
}

// Window resets are independent. A supplementary MCP reading can be the
// only available datum and can expire before the primary usage window.
fn copy_reading(dest: &mut Value, src: &Value, agent: &str, now: u64) {
    let source = src["source"].as_str().unwrap_or(agent);
    window(dest, src, now, source, agent == "Antigravity");
    for (field, stamp) in [("quotaLabel", "quotaAt"), ("weeklyLabel", "weeklyAt")] {
        if value(dest, stamp) > 0 {
            if let Some(label) = src[field].as_str() {
                dest[field] = json!(label);
            }
        }
    }
    let at = src["detailAt"].as_u64().unwrap_or_else(|| sampled(dest));
    let until = value(src, "detailExpiresAt");
    if let Some(detail) = src["usageDetail"].as_str().filter(|s| !s.trim().is_empty()) {
        if at > 0 && at <= now && (until == 0 || until > now) {
            dest["usageDetail"] = json!(detail);
            dest["source"] = json!(source);
            if src["detailAt"].is_u64() {
                dest["detailAt"] = json!(at);
            }
            if until > 0 {
                dest["detailExpiresAt"] = json!(until);
            }
        }
    }
    if sampled(dest) > 0 {
        if let Some(end) = src["expiresAt"].as_u64() {
            dest["expiresAt"] = json!(end);
        }
    }
}

// Desktop snapshots describe a single provider, plan and model. Never keep a
// missing weekly window from a different account, or splice two model groups.
fn desktop_account(row: &mut Value, delta: &Value, agent: &str, now: u64) {
    let mut fresh = json!({});
    if !expired(delta, now) {
        copy_reading(&mut fresh, delta, agent, now);
    }
    let at = sampled(&fresh);
    if at == 0 {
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
    fresh["usageError"] = json!(delta["usageError"].as_str().unwrap_or(""));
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
            false,
        );
        row["usageError"] = json!(delta["usageError"].as_str().unwrap_or(""));
    }
    pub fn render(&self, rows: &[&Value], demo: bool, watching: bool, now: u64) -> Vec<Value> {
        let mut result: Vec<Value> = AGENTS.into_iter().map(|agent|{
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
                if demo || !matches!(agent,"Antigravity"|"ZCode") {window(&mut item,t,now,if demo {"演示"}else if t["sessionId"].as_str().is_some_and(|s|!s.is_empty()){"本机日志"}else{"会话"},false);}
                count+=1;
            }
            for (v,c) in totals.values(){tokens=tokens.saturating_add(*v);if let Some(x)=c{costs=Some(costs.unwrap_or(0.)+x);}}
            if !demo {
                if let Some(account)=self.accounts.get(agent).filter(|a| !expired(a,now)){
                    copy_reading(&mut item, account, agent, now);
                    item["usageError"]=json!(account["usageError"].as_str().unwrap_or(""));
                }
            }
            if watching && !demo && sampled(&item)==0 {
                if let Some(plan)=self.subscriptions.get(agent).filter(|p| !expired(p,now)){
                    copy_reading(&mut item,plan,agent,now);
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
                "Codex"=>"未找到运行程序，请先检查或更新桌面版",
                "Claude Code"=>"请安装并登录 Claude Code CLI",
                "ZCode"=>"本机记录 · 新建需 zcode-acp server",
                _=>"本机记录 · 新建需安装并登录 agy"
            }};
            item["hint"]=json!(hint);
            if item["source"]=="" {
                item["source"]=json!(if demo{"演示"}else if costs.is_some(){"本机会话费用"}else if tokens>0{"本机日志"}else if !watching{"未开启观察"}else{"暂无读数"});
            }
            if sampled(&item)==0 && item["quota"]==-1 && item["weekly"]==-1 && item["usageError"]=="" && !demo {
                item["usageError"]=json!(match agent{
                    "ZCode"=>"在 ZCode 打开个人套餐，再点刷新用量",
                    "Antigravity"=>"登录 agy 后点刷新用量，或配置状态行",
                    _ if !watching=>"开启观察或点刷新读取本机用量",
                    _=>"暂无有效套餐数据"
                })
            }
            item
        }).collect();
        // Keep the launcher and quota refresh allowlists separate. Extra clients
        // may show a plan without a session, but never gain launch permissions.
        let mut extra: std::collections::BTreeMap<&str, u64> = Default::default();
        for row in rows {
            let agent = row["agent"].as_str().unwrap_or_default();
            if demo || agent.is_empty() || AGENTS.contains(&agent) || row["status"] == "stale" && row["inputSignal"] != true {
                continue;
            }
            let total = extra.entry(agent).or_default();
            *total = total.saturating_add(value(row, "tokens"));
        }
        if watching && !demo {
            for (agent, plan) in &self.subscriptions {
                if !AGENTS.contains(&agent.as_str()) && !expired(plan, now) {
                    extra.entry(agent).or_default();
                }
            }
        }
        for (agent, tokens) in extra {
            let mut item=json!({"agent":agent,"detected":true,"canStart":false,"available":false,
                "quota":-1,"weekly":-1,"costUsd":-1,"tokens":tokens,
                "source":if tokens>0 {"本机记录 · 近期用量"} else {"本机观察"},
                "hint":if agent=="OpenCode" || crate::acp::native::supports(agent) {"本机客户端可恢复的已完成会话支持回复。"} else {"仅显示原客户端提供的信息，请在原客户端回复。"}});
            if watching && !demo {
                if let Some(plan) = self.subscriptions.get(agent).filter(|p|!expired(p,now)) {
                    copy_reading(&mut item,plan,agent,now);
                }
            }
            result.push(item);
        }
        result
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

    #[test]
    fn raw_count_and_percentage_expire_separately() {
        let mut inv = Inventory::default();
        let agent = "Antigravity";
        let now = bridge::now();
        inv.account(
            agent,
            json!({"quotaAmount":0, "quotaAt":now, "resetAt":now+5,
            "weekly":76,"weeklyAt":now,"weeklyResetAt":now+20,
            "usageDetail":"Pro · 每日 剩余 10", "detailAt":now, "detailExpiresAt":now+2,
            "source":"Gemini · agy","expiresAt":now+60}),
        );
        let view = |n| inv.render(&[], false, true, now + n)[3].clone();
        let row = view(0);
        assert_eq!(row["quotaAmount"], 0);
        assert_eq!(row["quota"], -1);
        assert_eq!(row["weekly"], 76);
        assert_eq!(row["usageError"], "");
        assert_eq!(row["detailAt"], now);
        let row = view(2);
        assert!(row["usageDetail"].is_null());
        assert_eq!(row["quotaAmount"], 0);
        let row = view(5);
        assert!(row["quotaAmount"].is_null());
        assert_eq!(row["weekly"], 76);
        assert_eq!(view(20)["weekly"], -1);
        inv.account(
            agent,
            json!({"weeklyAmount":130,"weeklyAt":now,"source":"Argon · agy"}),
        );
        let row = inv.render(&[], false, true, now)[3].clone();
        assert_eq!(row["weeklyAmount"], 130);
        assert_eq!(row["quota"], -1);
        assert_eq!(row["weekly"], -1);
        assert_eq!(row["usageError"], "");
        assert_eq!(row["detected"], true);
    }

    #[test]
    fn zcode_detail_only_remains_visible_until_its_own_expiry() {
        let mut inv = Inventory::default();
        let agent = "ZCode";
        let now = bridge::now();
        let mut delta = json!({"source":"ZCode 本机缓存", "detailAt":now,
            "usageDetail":"MCP 剩余 0 次","expiresAt":now+20,"detailExpiresAt":now+5});
        inv.account(agent, delta.clone());
        let row = &inv.render(&[], false, true, now)[2];
        assert_eq!(row["quota"], -1);
        assert_eq!(row["weekly"], -1);
        assert_eq!(row["usageError"], "");
        assert_eq!(row["detected"], true);
        assert_eq!(row["source"], delta["source"]);
        assert_eq!(row["usageDetail"], delta["usageDetail"]);
        assert_eq!(row["detailAt"], now);
        let stale = &inv.render(&[], false, true, now + 5)[2];
        assert!(stale["usageDetail"].is_null() && stale["detailAt"].is_null());
        assert_eq!(stale["detected"], false);
        delta["quota"] = json!(54);
        delta["quotaAt"] = json!(now);
        inv.account(agent, delta.clone());
        let row = &inv.render(&[], false, true, now + 5)[2];
        assert_eq!(row["quota"], 54);
        assert!(row["usageDetail"].is_null());
        delta["detailAt"] = json!(now + 50);
        inv.account(agent, delta);
        let row = &inv.render(&[], false, true, now)[2];
        assert!(row["usageDetail"].is_null());
        assert_eq!(row["quota"], 54);
    }
}
