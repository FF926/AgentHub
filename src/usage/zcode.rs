//! Separate allowance from per-request cost. The desktop cache and Magpie
//! both use *used percent* for Coding Plan, but ZCode's Start Plan uses a
//! remaining count per model bucket. Never add those buckets across models.
mod cache;
mod magpie;
pub(super) use magpie::{at as magpie_at, cached as magpie_cache};
#[cfg(test)]
mod tests;

use super::{bridge, seconds, window, work_dir, Reading};
use serde_json::{json, Value};
use std::{
    fs::File,
    path::{Component, Path, PathBuf},
};

const TTL: u64 = 600; // ZCode's USAGE_ENTITLEMENT_CACHE_TTL_MS
const MISSING: &str = "请打开 ZCode 套餐用量页后刷新，或在 Magpie 登录 ZCode";
const MULTI: &str = "检测到多份有效 ZCode 套餐，请在原客户端核对当前账号后稍后刷新";
const CONFLICT: &str = "同一 ZCode 周期有冲突读数，请在原客户端重新加载套餐";
const STALE: &str = "ZCode 套餐缓存已过期，请重新打开用量页再刷新";
const UNAVAILABLE: &str = "ZCode 暂未返回有效额度，请在用量页核对套餐";

fn user_dir() -> Option<PathBuf> {
    work_dir().ok()
}

fn checked_file(path: &Path, limit: u64) -> Option<File> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    for p in path.ancestors().take_while(|p| p.parent().is_some()) {
        let meta = p.symlink_metadata().ok()?;
        if meta.is_symlink() || p == path && (!meta.is_file() || meta.len() > limit) {
            return None;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return None;
            }
        }
    }
    File::open(path).ok()
}

fn fresh(at: u64, now: u64) -> bool {
    at != 0 && now.checked_sub(at).is_some_and(|age| age < TTL)
}

// Never forward raw client messages, account names or provider identifiers.
fn snapshot_error(snapshot: &Value) -> &'static str {
    match snapshot["unavailableReason"].as_str() {
        Some("not_authenticated") => "请先在 ZCode 登录账号，再刷新用量",
        Some("not_configured") => "请在 ZCode 中配置套餐连接，再刷新用量",
        Some("no_plan") => match snapshot["teamPlanUnavailableReason"].as_str() {
            Some("unassigned") => "ZCode 当前团队未分配额度，请核对所选项目",
            Some("expired") => "ZCode 团队套餐已过期，请核对所选项目",
            _ if snapshot["startPlanExpired"] == true => "ZCode 体验套餐已过期",
            _ => "ZCode 当前连接没有有效套餐",
        },
        None if snapshot["authenticated"] == false => "请先在 ZCode 登录账号，再刷新用量",
        _ => UNAVAILABLE,
    }
}

// ZCode has two different tool meters. A server aggregate is scoped to
// a personal or team connection. Its usage is the USED count, not the cap.
fn server_mcp(snapshot: &Value, now: u64) -> Option<(u64, Option<u64>)> {
    let context = &snapshot["context"];
    let mcp = &snapshot["mcpQuota"];
    let scope = &mcp["scope"];
    match (context["scope"].as_str()?, scope["targetType"].as_str()?) {
        ("personal", "PERSONAL") => {}
        ("team", "TEAM") => {
            for key in ["organizationId", "projectId"] {
                if context[key].as_str()?.trim().is_empty() || context[key] != scope[key] {
                    return None;
                }
            }
        }
        _ => return None,
    }
    let limit = &mcp["aggregate"];
    if limit["type"] != "MCP_USAGE_LIMIT" {
        return None;
    }
    let end = if limit["nextResetTime"].is_null() {
        None
    } else {
        Some(seconds(&limit["nextResetTime"]).filter(|t| *t > now)?)
    };
    Some((limit["remaining"].as_u64()?, end))
}

fn desktop(records: &[Value], now: u64) -> Reading {
    let mut failure = MISSING;
    let mut active = records.iter().filter_map(|row| {
        let cached = seconds(&row["cachedAt"])?;
        let snapshot = &row["snapshot"];
        let at = seconds(&snapshot["generatedAt"])?;
        if !fresh(cached, now) || !fresh(at, now) {
            if records.len() == 1 && at <= now && cached <= now {
                failure = STALE;
            }
            return None;
        }
        if snapshot["authenticated"] != true || !snapshot["unavailableReason"].is_null() {
            if records.len() == 1 {
                failure = snapshot_error(snapshot);
            }
            return None;
        }
        Some((snapshot, at.min(cached)))
    });
    let Some((snapshot, at)) = active.next() else {
        return Err(failure);
    };
    if active.next().is_some() {
        return Err(MULTI);
    }
    let plan = &snapshot["quota"];
    let start = plan["level"] == "Start";
    let mut result = Sample::new(at, now, "ZCode 本机缓存");
    for limit in plan["limits"].as_array().into_iter().flatten() {
        let reset = seconds(&limit["nextResetTime"]);
        if reset.is_none() && !limit["nextResetTime"].is_null() {
            continue;
        }
        if start {
            if limit["meter"].as_str().is_some_and(|m| m != "model_usage")
                || seconds(&limit["periodStart"]).is_some_and(|s| s > now)
            {
                continue;
            }
            let end = reset.into_iter().chain(seconds(&limit["periodEnd"])).min();
            let model = &limit["usageDetails"][0];
            result.gift(
                model["modelCode"]
                    .as_str()
                    .or_else(|| model["displayName"].as_str()),
                limit["remaining"].as_f64(),
                limit["number"].as_f64(),
                end,
            );
        } else if matches!(
            limit["type"].as_str(),
            Some("TOKENS_LIMIT" | "CREDIT_LIMIT")
        ) {
            // Z.ai team plans can omit the five-hour count. Do not infer
            // a period from array order or from a nonstandard duration.
            let index = match (limit["unit"].as_u64(), limit["number"].as_u64()) {
                (Some(3), Some(5)) => 0,
                (Some(3), None)
                    if limit["number"].is_null() && snapshot["context"]["scope"] == "team" =>
                {
                    0
                }
                (Some(6), Some(1)) => 1,
                (Some(6), None) if limit["number"].is_null() => 1,
                _ => continue,
            };
            let percentage = if limit["percentage"].is_null() {
                plan_percent(limit)
            } else {
                limit["percentage"].as_f64()
            };
            result.coding(index, percentage, reset)?;
        } else if limit["type"] == "TIME_LIMIT" && limit["unit"] == 5 && limit["number"] == 1 {
            result.monthly(limit["remaining"].as_u64(), reset)?;
        }
    }
    if !start {
        result.server = server_mcp(snapshot, now);
    }
    result.finish().map_err(|_| UNAVAILABLE)
}

fn cards(cards: &Value, now: u64, cached: bool) -> Reading {
    let mut active = cards.as_array().ok_or(MISSING)?.iter().filter_map(|card| {
        if !matches!(card["provider"].as_str(), Some("zcode" | "zcode-plugin")) {
            return None;
        }
        let at = if !card["asOf"].is_null() {
            magpie_at(&card["asOf"])?
        } else if !card["readAt"].is_null() {
            magpie_at(&card["readAt"])?
        } else if !cached {
            now
        } else {
            return None;
        };
        fresh(at, now).then_some((card, at))
    });
    let (card, at) = active.next().ok_or(MISSING)?;
    if active.next().is_some() {
        return Err(MULTI);
    }
    if !card["error"].as_str().unwrap_or("").is_empty() || card["readDeferred"] == true
        || !card["readError"].as_str().unwrap_or("").is_empty() {
        return Err(MISSING);
    }
    let source = if cached || !card["asOf"].is_null() {
        "Magpie 缓存"
    } else {
        "Magpie · ZCode"
    };
    let mut result = Sample::new(at, now, source);
    for w in card["windows"].as_array().ok_or(MISSING)? {
        if w["text"] == true
            || w["unlimited"] == true
            || !w["balance"].is_null()
            || !w["notReadSince"].is_null()
            || w["group"] == true
        {
            continue;
        }
        let Some(name) = w["name"].as_str() else {
            continue;
        };
        let reset = magpie_at(&w["resetsAt"]);
        if reset.is_none() && !w["resetsAt"].is_null() {
            continue;
        }
        let used = super::subscriptions::used(w);
        match name.to_ascii_lowercase().as_str() {
            "mcp · month" => {
                // Magpie reports amount USED and limit TOTAL. A percentage
                // alone cannot tell us how many tool calls are left.
                let remaining = w["limit"]
                    .as_u64()
                    .filter(|n| *n > 0)
                    .zip(w["amount"].as_u64())
                    .and_then(|(total, used)| total.checked_sub(used));
                result.monthly(remaining, reset)?;
            }
            _ if w["aside"] == true => continue,
            "5 hours" | "5h" | "5 小时" => result.coding(0, used, reset)?,
            "weekly" | "7 days" | "7d" | "每周" => result.coding(1, used, reset)?,
            _ if name.to_ascii_lowercase().contains("glm") => {
                let total = w["limit"].as_f64();
                let left = total.zip(used).map(|(n, used)| n * (100. - used) / 100.);
                result.gift(Some(name), left, total, reset);
            }
            _ => {}
        }
    }
    result.finish()
}

struct Sample {
    at: u64,
    now: u64,
    out: Value,
    gifts: Vec<(f64, u64)>,
    details: Vec<String>,
    windows: [Option<(f64, Option<u64>)>; 2],
    monthly: Option<(u64, Option<u64>)>,
    server: Option<(u64, Option<u64>)>,
}
impl Sample {
    fn new(at: u64, now: u64, source: &str) -> Self {
        Self {
            at,
            now,
            out: json!({"source":source,"expiresAt":at.saturating_add(TTL)}),
            gifts: Vec::new(),
            details: Vec::new(),
            windows: [None; 2],
            monthly: None,
            server: None,
        }
    }
    fn coding(
        &mut self,
        index: usize,
        used: Option<f64>,
        reset: Option<u64>,
    ) -> Result<(), &'static str> {
        if reset.is_some_and(|end| end <= self.now) {
            return Ok(());
        }
        let Some(used) = used.filter(|u| (0.0..=100.0).contains(u)) else {
            return Ok(());
        };
        // Compare the raw reading and reset, before rounding to a percent.
        let reading = (used, reset);
        if self.windows[index].is_some_and(|w| w != reading) {
            return Err(CONFLICT);
        }
        self.windows[index] = Some(reading);
        window(&mut self.out, index, self.at, Some(used), &json!(reset));
        Ok(())
    }
    fn monthly(&mut self, remaining: Option<u64>, end: Option<u64>) -> Result<(), &'static str> {
        if let Some(left) = remaining.filter(|_| end.is_none_or(|t| t > self.now)) {
            let reading = (left, end);
            if self.monthly.is_some_and(|w| w != reading) {
                return Err(CONFLICT);
            }
            self.monthly = Some(reading);
        }
        Ok(())
    }
    fn gift(
        &mut self,
        model: Option<&str>,
        left: Option<f64>,
        total: Option<f64>,
        end: Option<u64>,
    ) {
        let (Some(n), Some(total)) = (left, total) else {
            return;
        };
        if total <= 0.
            || !(0.0..=total).contains(&n)
            || end.is_some_and(|r| r <= self.now)
            || self.gifts.len() >= 8
        {
            return;
        }
        let label = model
            .and_then(|m| m.split_whitespace().next())
            .filter(|s| {
                s.to_ascii_lowercase().starts_with("glm")
                    && s.len() <= 32
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
            })
            .unwrap_or("体验额度");
        let p = (n / total * 100. + 1e-9).floor() as u64;
        self.details.push(format!("{label}  剩余 {n:.0} / {total:.0} · 已用 {}% · 剩余 {p}%", 100 - p));
        self.gifts.push((100. * (1. - n / total), end.unwrap_or(0)));
    }
    fn finish(mut self) -> Reading {
        if !self.out["quota"].is_number() && !self.out["weekly"].is_number() {
            if self.gifts.is_empty() && self.monthly.is_none() && self.server.is_none() {
                return Err(MISSING);
            }
            for (index, (used, end)) in self.gifts.iter().take(2).enumerate() {
                window(&mut self.out, index, self.at, Some(*used), &json!(end));
                let label = if self.gifts.len() == 1 {
                    "体验"
                } else if index == 0 {
                    "赠送 1"
                } else {
                    "赠送 2"
                };
                self.out[["quotaLabel", "weeklyLabel"][index]] = json!(label);
            }
        }
        let mut expires = self.at.saturating_add(TTL);
        for (label, reading) in [("MCP 月度", self.monthly), ("MCP 服务端", self.server)] {
            if let Some((remaining, reset)) = reading {
                self.details.push(format!("{label}剩余 {remaining} 次"));
                expires = expires.min(reset.unwrap_or(expires));
            }
        }
        if !self.details.is_empty() {
            if let Some(end) = self.gifts.iter().map(|e| e.1).filter(|s| *s != 0).min() {
                self.out["expiresAt"] = json!(end.min(self.at.saturating_add(TTL)));
                expires = expires.min(end);
            }
            self.out["usageDetail"] = json!(self.details.join("\n"));
            self.out["detailAt"] = json!(self.at);
            self.out["detailExpiresAt"] = json!(expires);
        }
        Ok(self.out)
    }
}

pub(super) fn query(manual: bool) -> Reading {
    let now = bridge::now();
    let reason = match desktop(&cache::read().unwrap_or_default(), now) {
        Err(msg) if !matches!(msg, MULTI | CONFLICT) => msg,
        result => return result,
    };
    // Each fallback is a complete reading. Do not combine a cached user's
    // second window with another account or discard a specific diagnosis.
    let sample = match manual.then(magpie::ask).flatten() {
        Some(data) => cards(&data, bridge::now(), false),
        None => {
            let data = magpie_cache(&["zcode", "zcode-plugin"]).ok_or(reason)?;
            cards(&data, bridge::now(), true)
        }
    };
    sample.map_err(|msg| if msg == MISSING { reason } else { msg })
}

fn plan_percent(row: &Value) -> Option<f64> {
    let total = row["limit"].as_f64().filter(|n| *n > 0.)?;
    let used = match (row.get("usage"), row.get("remaining")) {
        (Some(u), None) => u.as_f64()?,
        (None, Some(r)) => total - r.as_f64()?,
        (Some(u), Some(r)) if u.as_f64()? + r.as_f64()? == total => u.as_f64()?,
        _ => return None,
    };
    (0.0..=total).contains(&used).then_some(used / total * 100.)
}

#[test]
fn explicit_plan_totals_only() {
    assert_eq!(plan_percent(&serde_json::json!({"remaining":75,"limit":100})), Some(25.));
    assert_eq!(plan_percent(&serde_json::json!({"remaining":1,"number":5})), None);
    assert_eq!(plan_percent(&serde_json::json!({"remaining":75,"usage":20,"limit":100})), None);
}
