//! Shared interpretation of agy usage, the interactive CLI status line and
//! Agent HUD's quota-only snapshot. Never combine windows from different pools.
use super::{json, Reading, Value, FAILURE};
use crate::usage::{seconds, window, zcode};
use std::collections::BTreeMap;

type Group = BTreeMap<&'static str, (u64, u64)>;
#[derive(Default)]
pub(super) struct Sample(BTreeMap<&'static str, Group>);

// Allowlisted display strings are the only strings stored in AgentHub's
// report. Even a malformed status line cannot write an email, path or prompt.
const POOLS: &[&str] = &[
    "Gemini",
    "Carbon",
    "Argon",
    "Neon",
    "Pro",
    "Flash",
    "Claude/GPT",
    "全部模型",
];
const PERIODS: &[&str] = &["5 小时", "本周", "每日", "每月", "剩余额度"];

fn category(key: &str, group: &str) -> Option<&'static str> {
    let has = |s: &str, token: &str| {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w.eq_ignore_ascii_case(token))
    };
    for label in ["Carbon", "Argon", "Neon"] {
        if has(key, label) || has(group, label) {
            return Some(label);
        }
    }
    if has(key, "3p") || has(key, "claude") || has(key, "gpt") {
        return Some("Claude/GPT");
    }
    if has(key, "gemini") || has(group, "gemini") {
        return Some(if has(key, "flash") {
            "Flash"
        } else if has(key, "pro") {
            "Pro"
        } else {
            "Gemini"
        });
    }
    if has(group, "claude") || has(group, "gpt") {
        return Some("Claude/GPT");
    }
    (has(key, "all") || has(group, "all") || has(key, "shared")).then_some("全部模型")
}

fn period(key: &str, explicit: Option<&str>) -> &'static str {
    let suffix = key.rsplit(['-', '_']).next().unwrap_or_default();
    match explicit
        .filter(|p| !p.is_empty())
        .unwrap_or(suffix)
        .to_ascii_lowercase()
        .as_str()
    {
        "5h" | "5 hours" | "five_hour" | "five_hours" => "5 小时",
        "weekly" | "week" | "7d" | "7 days" | "seven_days" => "本周",
        "daily" | "day" | "24h" => "每日",
        "monthly" | "month" => "每月",
        _ => "剩余额度",
    }
}

// agy may return local UTC offsets. Keep reset boundaries in epoch seconds
// so the host timezone and daylight-saving transitions do not change them.
pub(super) fn stamp(v: &Value) -> Option<u64> {
    seconds(v).or_else(|| zcode::magpie_at(v))
}

fn field<'a>(v: &'a Value, names: &[&str]) -> &'a Value {
    names
        .iter()
        .find_map(|key| v.get(*key))
        .unwrap_or(&Value::Null)
}

fn fraction(bucket: &Value) -> Option<f64> {
    let names = ["remaining_fraction", "remainingFraction"];
    let remaining = &bucket["remaining"];
    let n = field(bucket, &names)
        .as_f64()
        .or_else(|| field(remaining, &names).as_f64())
        .or_else(|| {
            if remaining["case"] == "remainingFraction" {
                remaining["value"].as_f64()
            } else {
                None
            }
        });
    n.filter(|n| (0.0..=1.0).contains(n))
}

impl Sample {
    fn add(&mut self, key: &str, group: &str, bucket: &Value, at: u64) -> Result<(), &'static str> {
        if key.len() > 128 || group.len() > 256 || bucket["disabled"] == true {
            return Ok(());
        }
        let Some(pool) = category(key, group) else {
            return Ok(());
        };
        let label = period(key, bucket["window"].as_str());
        let Some(fraction) = fraction(bucket) else {
            // remaining_amount is a count, never a percentage.
            return Ok(());
        };
        let reset = field(bucket, &["reset_time", "resetTime"]);
        let deadline = stamp(reset)
            .or_else(|| {
                field(bucket, &["reset_in_seconds", "resetInSeconds"])
                    .as_u64()
                    .filter(|n| *n > 0)
                    .and_then(|n| at.checked_add(n))
            })
            .unwrap_or_default();
        if deadline > 0 && deadline <= at {
            return Ok(());
        }
        let percent = (fraction * 100.0 + 1e-9).floor() as u64;
        if self
            .0
            .entry(pool)
            .or_default()
            .insert(label, (percent, deadline))
            .is_some()
        {
            return Err("同一组有多条额度，请在 Antigravity 中核对");
        }
        Ok(())
    }

    pub(super) fn cli(v: &Value, at: u64) -> Result<Self, &'static str> {
        if v["status"] != "SUCCESS"
            || v["command"]["name"] != "usage"
            || v.get("num_turns").is_some_and(|n| n.as_u64() != Some(0))
        {
            return Err(FAILURE);
        }
        let mut sample = Self::default();
        let groups = v["command"]["data"]["groups"].as_array().ok_or(FAILURE)?;
        for g in groups.iter().take(32) {
            let Some(buckets) = g["buckets"].as_array() else {
                continue;
            };
            for b in buckets.iter().take(64) {
                sample.add(
                    field(b, &["id", "bucketId", "bucket_id"])
                        .as_str()
                        .unwrap_or(""),
                    field(g, &["name", "displayName", "display_name"])
                        .as_str()
                        .unwrap_or(""),
                    b,
                    at,
                )?;
            }
        }
        Ok(sample)
    }

    pub(super) fn status(v: &Value, at: u64) -> Option<Self> {
        let mut sample = Self::default();
        for (id, b) in v["quota"].as_object()?.iter().take(64) {
            sample.add(id, "", b, at).ok()?;
        }
        Some(sample)
    }

    pub(super) fn encode(&self, at: u64) -> Value {
        json!({"at":at, "pools":self.0})
    }

    pub(super) fn decode(v: &Value) -> Option<Self> {
        let mut sample = Self::default();
        for &pool in POOLS {
            for &label in PERIODS {
                let Some(pair) = v["pools"][pool][label].as_array() else {
                    continue;
                };
                let n = pair.first()?.as_u64().filter(|n| *n <= 100)?;
                let end = pair.get(1)?.as_u64()?;
                sample.0.entry(pool).or_default().insert(label, (n, end));
            }
        }
        Some(sample)
    }

    pub(super) fn hud(v: &Value, at: u64) -> Option<Self> {
        let mut sample = Self::default();
        let mut account = None;
        for q in v["quotas"].as_array()?.iter().take(64) {
            let id = q["accountId"].as_str()?;
            if q["vendor"] != "antigravity" || account.replace(id).is_some_and(|old| old != id) {
                return None;
            }
            let Some(key) = q["windowKey"]
                .as_str()
                .and_then(|s| s.strip_prefix("antigravity:"))
            else {
                continue;
            };
            let Some(used) = q["usedPercent"].as_f64() else {
                continue;
            };
            sample
                .add(
                    key,
                    "",
                    &json!({"remaining_fraction":1.0-used/100.0, "reset_time":q["resetAt"]}),
                    at,
                )
                .ok()?;
        }
        Some(sample)
    }

    pub(super) fn magpie(card: &Value, at: u64) -> Option<Self> {
        let mut sample = Self::default();
        for w in card["windows"].as_array()?.iter().take(256) {
            // Magpie also emits one derived percentage per model. Use only
            // the pool's own windows and never the synthesized model rows.
            if w["aside"] != true
                || w["disabled"] == true
                || w["unlimited"] == true
                || !w["notReadSince"].is_null()
                || w["model"].as_str().is_some_and(|s| !s.is_empty())
            {
                continue;
            }
            let (Some(name), Some(group), Some(used)) =
                (w["name"].as_str(), w["pool"].as_str(), w["used"].as_f64())
            else {
                continue;
            };
            if !w["resetsAt"].is_null() && stamp(&w["resetsAt"]).is_none() {
                continue;
            }
            sample
                .add(
                    name,
                    group,
                    &json!({"remaining_fraction":1.0-used/100.0,"reset_time":w["resetsAt"]}),
                    at,
                )
                .ok()?;
        }
        Some(sample)
    }

    pub(super) fn render(&self, at: u64, now: u64, ttl: u64, source: &str) -> Reading {
        if at > now || now - at >= ttl {
            return Err(FAILURE);
        }
        let mut out = json!({"usageError":""});
        let mut detail = Vec::new();
        let mut selected = false;
        let mut expiry = at.saturating_add(ttl);
        for &pool in POOLS {
            let Some(values) = self.0.get(pool) else {
                continue;
            };
            let mut line = Vec::new();
            let mut taken = [false; 2];
            for &label in PERIODS {
                let Some(&(left, end)) = values.get(label) else {
                    continue;
                };
                if end > 0 && end <= now {
                    continue;
                }
                let slot = match label {
                    "本周" => 1,
                    _ if !taken[0] => 0,
                    _ => 1,
                };
                if !selected && !taken[slot] {
                    window(&mut out, slot, at, Some((100 - left) as f64), &json!(end));
                    out[if slot == 0 {
                        "quotaLabel"
                    } else {
                        "weeklyLabel"
                    }] = json!(label);
                    out["source"] = json!(format!("{pool} · {source}"));
                    taken[slot] = true;
                } else {
                    line.push(format!("{label} {left}%"));
                    if end > 0 {
                        expiry = expiry.min(end);
                    }
                }
            }
            selected |= taken[0] || taken[1];
            if !line.is_empty() {
                detail.push(format!("{pool} · {}", line.join(" · ")));
            }
        }
        if !selected {
            return Err(FAILURE);
        }
        out["usageDetail"] = json!(detail.join("\n"));
        out["expiresAt"] = json!(expiry);
        Ok(out)
    }
}
