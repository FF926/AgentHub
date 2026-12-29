//! Shared interpretation of agy usage, the interactive CLI status line and
//! Agent HUD's quota-only snapshot. Never combine windows from different pools.
use super::{json, Reading, Value, FAILURE};
use crate::usage::{seconds, zcode, WINDOWS};
use std::collections::{btree_map::Entry, BTreeMap};

// A count has no denominator, and zero is a valid reading of either kind.
// Do not derive a percentage from an absolute allowance.
#[derive(Clone, Copy)]
enum Remaining {
    Percent(u64),
    Amount(u64),
}
type Group = BTreeMap<&'static str, (Remaining, u64)>;
#[derive(Default)]
pub(super) struct Sample {
    groups: BTreeMap<&'static str, Group>,
    conflict: bool,
}
const AMBIGUOUS: &str = "模型组的额度记录冲突，请在 agy 核对";
const EMPTY: &str = "agy 未提供可用额度，请在 /usage 核对模型组和重置时间";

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
        return Some(
            if has(key, "flash") || (has(group, "flash") && !has(group, "pro")) {
                "Flash"
            } else if has(key, "pro") || (has(group, "pro") && !has(group, "flash")) {
                "Pro"
            } else {
                "Gemini"
            },
        );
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

fn amount(v: &Value) -> Option<u64> {
    // A protobuf int64 can be JSON-encoded as a decimal string. Keep numbers
    // within the signed int64 contract even when parsing unsigned JSON.
    v.as_u64()
        .or_else(|| {
            let s = v.as_str()?;
            if s.len() > 19 || !s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            s.parse().ok()
        })
        .filter(|n| *n <= i64::MAX as u64)
}

fn remaining(bucket: &Value) -> Option<Remaining> {
    let nested = &bucket["remaining"];
    let mut found = None;
    for (name, alias, is_count) in [
        ("remaining_fraction", "remainingFraction", false),
        ("remaining_amount", "remainingAmount", true),
    ] {
        let tagged = if nested["case"] == alias || nested["case"] == name {
            &nested["value"]
        } else {
            &Value::Null
        };
        for v in [
            &bucket[name],
            &bucket[alias],
            &nested[name],
            &nested[alias],
            tagged,
        ] {
            if v.is_null() {
                continue;
            }
            // Malformed oneof payloads must not silently select another unit.
            if found.is_some() {
                return None;
            }
            found = Some(if is_count {
                {
                    let left = amount(v)?;
                    match (bucket.get("total_amount"), bucket.get("totalAmount")) {
                        (None, None) => Remaining::Amount(left),
                        (Some(t), None) | (None, Some(t)) => {
                            let total = amount(t)?;
                            if total == 0 || left > total { return None; }
                            Remaining::Percent((left as u128 * 100 / total as u128) as u64)
                        }
                        _ => return None,
                    }
                }
            } else {
                let fraction = v.as_f64().filter(|n| (0.0..=1.0).contains(n))?;
                Remaining::Percent((fraction * 100.0 + 1e-9).floor() as u64)
            });
        }
    }
    found
}

impl Sample {
    fn add(&mut self, key: &str, group: &str, bucket: &Value, at: u64) {
        if key.len() > 128 || group.len() > 256 || bucket["disabled"] == true {
            return;
        }
        let (Some(pool), Some(left)) = (category(key, group), remaining(bucket)) else {
            return;
        };
        let label = period(key, bucket["window"].as_str());
        let reset = field(bucket, &["reset_time", "resetTime"]);
        let delay = field(bucket, &["reset_in_seconds", "resetInSeconds"]);
        let deadline = if !reset.is_null() {
            let Some(deadline) = stamp(reset) else { return };
            deadline
        } else if !delay.is_null() {
            let Some(deadline) = delay.as_u64().and_then(|n| at.checked_add(n)) else {
                return;
            };
            deadline
        } else {
            0
        };
        if deadline > 0 && deadline <= at {
            return;
        }
        let values = match self.groups.entry(pool) {
            Entry::Vacant(slot) => slot.insert(Group::new()),
            // A previously ambiguous group stays invalid for this whole sample.
            Entry::Occupied(slot) if slot.get().is_empty() => return,
            Entry::Occupied(slot) => slot.into_mut(),
        };
        if values.insert(label, (left, deadline)).is_some() {
            self.conflict = true;
            values.clear();
        }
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
            let mut group = Self::default();
            for b in buckets.iter().take(64) {
                group.add(
                    field(b, &["id", "bucketId", "bucket_id"])
                        .as_str()
                        .unwrap_or(""),
                    field(g, &["name", "displayName", "display_name"])
                        .as_str()
                        .unwrap_or(""),
                    b,
                    at,
                );
            }
            sample.conflict |= group.conflict;
            for (pool, values) in group.groups {
                // Equal display names in separate CLI groups do not prove that
                // these windows belong to the same subscription.
                match sample.groups.entry(pool) {
                    Entry::Vacant(slot) => {
                        slot.insert(values);
                    }
                    Entry::Occupied(mut slot) => {
                        sample.conflict = true;
                        slot.get_mut().clear();
                    }
                }
            }
        }
        Ok(sample)
    }

    pub(super) fn status(v: &Value, at: u64) -> Option<Self> {
        let mut sample = Self::default();
        for (id, b) in v["quota"].as_object()?.iter().take(64) {
            sample.add(id, "", b, at);
        }
        Some(sample)
    }

    pub(super) fn encode(&self, at: u64) -> Value {
        let mut pools = json!({});
        for (&pool, windows) in &self.groups {
            for (&label, &(left, end)) in windows {
                // Retain the v0.6 percentage pair. An older binary cannot
                // misread the tagged object as a percentage.
                pools[pool][label] = match left {
                    Remaining::Percent(n) => json!([n, end]),
                    Remaining::Amount(n) => json!([{"amount":n}, end]),
                };
            }
        }
        let mut result = json!({"at":at, "pools":pools});
        if self.conflict {
            result["conflict"] = json!(true);
        }
        result
    }

    pub(super) fn decode(v: &Value) -> Option<Self> {
        let mut sample = Self {
            conflict: v["conflict"] == true,
            ..Self::default()
        };
        for &pool in POOLS {
            for &label in PERIODS {
                let Some(pair) = v["pools"][pool][label].as_array() else {
                    continue;
                };
                let raw = pair.first()?;
                let left = if raw.is_object() {
                    Remaining::Amount(amount(&raw["amount"])?)
                } else {
                    Remaining::Percent(raw.as_u64().filter(|n| *n <= 100)?)
                };
                let end = pair.get(1)?.as_u64()?;
                sample
                    .groups
                    .entry(pool)
                    .or_default()
                    .insert(label, (left, end));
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
            sample.add(
                key,
                "",
                &json!({"remaining_fraction":1.0-used/100.0, "reset_time":q["resetAt"]}),
                at,
            );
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
                (w["name"].as_str(), w["pool"].as_str(), crate::usage::subscriptions::used(w))
            else {
                continue;
            };
            if !w["resetsAt"].is_null() && stamp(&w["resetsAt"]).is_none() {
                continue;
            }
            sample.add(
                name,
                group,
                &json!({"remaining_fraction":1.0-used/100.0,"reset_time":w["resetsAt"]}),
                at,
            );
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
        let expiry = at.saturating_add(ttl);
        let mut detail_expiry = expiry;
        for &pool in POOLS {
            let Some(values) = self.groups.get(pool) else {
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
                    let (key, stamp, reset) = WINDOWS[slot];
                    match left {
                        Remaining::Percent(n) => out[key] = json!(n),
                        Remaining::Amount(n) => {
                            out[if slot == 0 {
                                "quotaAmount"
                            } else {
                                "weeklyAmount"
                            }] = json!(n)
                        }
                    }
                    out[stamp] = json!(at);
                    out[reset] = json!(end);
                    out[if slot == 0 {
                        "quotaLabel"
                    } else {
                        "weeklyLabel"
                    }] = json!(label);
                    out["source"] = json!(format!("{pool} · {source}"));
                    taken[slot] = true;
                } else {
                    line.push(match left {
                        Remaining::Percent(n) => format!("{label} 已用 {}% · 剩余 {n}%", 100 - n),
                        Remaining::Amount(n) => format!("{label} 剩余 {n}"),
                    });
                    if end > 0 {
                        detail_expiry = detail_expiry.min(end);
                    }
                }
            }
            selected |= taken[0] || taken[1];
            if !line.is_empty() {
                detail.push(format!("{pool} · {}", line.join(" · ")));
            }
        }
        if !selected {
            return Err(if self.conflict { AMBIGUOUS } else { EMPTY });
        }
        if self.conflict {
            out["usageError"] = json!(AMBIGUOUS);
        }
        if !detail.is_empty() {
            out["detailAt"] = json!(at);
            out["detailExpiresAt"] = json!(detail_expiry);
        }
        out["usageDetail"] = json!(detail.join("\n"));
        out["expiresAt"] = json!(expiry);
        Ok(out)
    }
}

#[test]
fn amount_requires_explicit_total_for_percent() {
    assert!(matches!(remaining(&json!({"remainingAmount":"3","totalAmount":"4"})), Some(Remaining::Percent(75))));
    assert!(matches!(remaining(&json!({"remaining_amount":3})), Some(Remaining::Amount(3))));
    assert!(remaining(&json!({"remainingAmount":3,"totalAmount":2})).is_none());
}
