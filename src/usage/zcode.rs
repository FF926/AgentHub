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
const MULTI: &str = "有多个有效 ZCode 账户，请在 ZCode 打开当前套餐并稍后刷新";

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

fn desktop(records: &[Value], now: u64) -> Reading {
    let mut active = records.iter().filter_map(|row| {
        let cached = seconds(&row["cachedAt"])?;
        let snapshot = &row["snapshot"];
        let at = seconds(&snapshot["generatedAt"])?.min(cached);
        (fresh(cached, now)
            && fresh(at, now)
            && snapshot["authenticated"] == true
            && snapshot["unavailableReason"].is_null())
        .then_some((snapshot, at))
    });
    let (snapshot, at) = active.next().ok_or(MISSING)?;
    if active.next().is_some() {
        return Err(MULTI);
    }
    let plan = &snapshot["quota"];
    let start = plan["level"] == "Start";
    let mut result = Sample::new(at, now, "ZCode 本机缓存");
    for limit in plan["limits"].as_array().ok_or(MISSING)? {
        let reset = seconds(&limit["nextResetTime"]);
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
        } else if limit["type"] == "TOKENS_LIMIT" {
            let index = match (limit["unit"].as_u64(), limit["number"].as_u64()) {
                (Some(3), Some(5)) => 0,
                (Some(6), None | Some(1)) => 1,
                _ => continue,
            };
            result.coding(index, limit["percentage"].as_f64(), reset)?;
        }
    }
    result.finish()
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
    if !card["error"].as_str().unwrap_or("").is_empty() || card["readDeferred"] == true {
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
        let used = w["used"].as_f64();
        match name.to_ascii_lowercase().as_str() {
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
}
impl Sample {
    fn new(at: u64, now: u64, source: &str) -> Self {
        Self {
            at,
            now,
            out: json!({"source":source,"expiresAt":at.saturating_add(TTL)}),
            gifts: Vec::new(),
            details: Vec::new(),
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
        if self.out[super::WINDOWS[index].0].is_number() {
            return Err(MULTI);
        }
        window(&mut self.out, index, self.at, used, &json!(reset));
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
        self.details
            .push(format!("{label}  剩余 {n:.0} / {total:.0}"));
        self.gifts.push((100. * (1. - n / total), end.unwrap_or(0)));
    }
    fn finish(mut self) -> Reading {
        if !self.out["quota"].is_number() && !self.out["weekly"].is_number() {
            if self.gifts.is_empty() {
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
        if !self.details.is_empty() {
            self.out["usageDetail"] = json!(self.details.join("\n"));
            if let Some(end) = self.gifts.iter().map(|e| e.1).filter(|s| *s != 0).min() {
                self.out["expiresAt"] = json!(end.min(self.at.saturating_add(TTL)));
            }
        }
        Ok(self.out)
    }
}

pub(super) fn query(manual: bool) -> Reading {
    let now = bridge::now();
    match desktop(&cache::read().unwrap_or_default(), now) {
        Err(MISSING) => {}
        result => return result,
    }
    if manual {
        if let Some(data) = magpie::ask() {
            return cards(&data, bridge::now(), false);
        }
    }
    cards(
        &magpie_cache(&["zcode", "zcode-plugin"]).ok_or(MISSING)?,
        bridge::now(),
        true,
    )
}
