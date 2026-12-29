//! Additional read-only plan windows. Never infer account usage from chat tokens.
use super::{
    window,
    zcode::{magpie_at, magpie_cache},
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const SOURCES: &[(&str, &str)] = &[
    ("OpenCode", "opencode"),
    ("MiMo Code", "mimo-code"),
    ("Gajae Code", "gajae-code"),
    ("CodeWhale", "codewhale"),
    ("Gemini CLI", "gemini-cli"),
    ("Qwen Code", "qwen-code"),
    ("Cursor", "cursor"),
    ("Copilot CLI", "copilot-cli"),
    ("CodeBuddy", "codebuddy"),
    ("WorkBuddy", "workbuddy"),
    ("WorkBuddy AI", "workbuddy-ai"),
    ("Pi", "pi"),
    ("Oh My Pi", "oh-my-pi"),
    ("OpenClaw", "openclaw"),
    ("Droid", "droid"),
    ("Grok Build", "grok-build"),
    ("Kimi Code", "kimi-code"),
    ("Auggie", "auggie"),
    ("Kilo Code", "kilo-code"),
    ("MiniMax Code", "minimax-code"),
    ("Goose", "goose"),
    ("Qoder", "qoder"),
    ("Qoder CN", "qoder-cn"),
    ("Step Code", "step-code"),
    ("Raft", "raft"),
    ("Cindy", "cindy"),
    ("Hermes", "hermes"),
    ("Amp", "amp"),
    ("Mistral Vibe", "mistral-vibe"),
    ("Cline", "cline"),
    ("Roo Code", "roo-code"),
    ("DeepSeek Harness", "deepseek-harness"),
    ("TRAE", "trae"),
    ("TRAE CN", "trae-cn"),
    ("TRAE CLI", "trae-cli"),
    ("Kiro CLI", "kiro-cli"),
    ("Devin CLI", "devin-cli"),
    ("iFlow CLI", "iflow-cli"),
    ("QoderWork", "qoderwork"),
    ("QwenWork", "qwenwork"),
];

pub(super) fn used(w: &Value) -> Option<f64> {
    if !w["used"].is_null() {
        return w["used"].as_f64().filter(|p| (0.0..=100.0).contains(p));
    }
    let total = w["limit"].as_f64().filter(|v| *v > 0.)?;
    let amount = w["amount"].as_f64().filter(|v| (0.0..=total).contains(v))?;
    Some(amount / total * 100.)
}

fn client(id: &str) -> Option<&'static str> {
    match id {
        "codex" => Some("Codex"),
        "claude" | "claude-code" => Some("Claude Code"),
        "copilot" | "github-copilot" => Some("Copilot CLI"),
        "gemini" => Some("Gemini CLI"),
        "kimi" => Some("Kimi Code"),
        "qwen" => Some("Qwen Code"),
        "kiro" => Some("Kiro CLI"),
        _ => SOURCES.iter().find(|p| p.1 == id).map(|p| p.0),
    }
}

pub(crate) fn read(now: u64) -> HashMap<String, Value> {
    let mut ids: Vec<_> = SOURCES.iter().map(|v| v.1).collect();
    ids.extend([
        "codex",
        "claude",
        "claude-code",
        "copilot",
        "github-copilot",
        "gemini",
        "kimi",
        "qwen",
        "kiro",
    ]);
    parse(&magpie_cache(&ids).unwrap_or_default(), now)
}

fn parse(cards: &Value, now: u64) -> HashMap<String, Value> {
    let mut output = HashMap::new();
    let mut seen = HashSet::new();
    for card in cards.as_array().into_iter().flatten() {
        let Some(agent) = card["provider"].as_str().and_then(client) else {
            continue;
        };
        let Some(at) = magpie_at(&card["asOf"]).filter(|t| *t <= now && now - *t < 600) else {
            continue;
        };
        if !seen.insert(agent) {
            output.remove(agent);
            continue;
        }
        if card["readDeferred"] == true
            || !card["readError"].as_str().unwrap_or("").is_empty()
            || !card["error"].as_str().unwrap_or("").is_empty()
        {
            continue;
        }
        let mut data = json!({"source":"Magpie 缓存","expiresAt":at+600});
        let mut periods = std::collections::BTreeMap::new();
        let mut conflict = false;
        for w in card["windows"].as_array().into_iter().flatten().take(256) {
            if ["aside", "unlimited", "text", "disabled", "group"]
                .iter()
                .any(|k| w[*k] == true)
                || w["lane"].as_str().is_some_and(|s| !s.is_empty())
                || !w["balance"].is_null()
                || !w["notReadSince"].is_null()
                || w["model"].as_str().is_some_and(|s| !s.is_empty())
            {
                continue;
            }
            let period = match w["name"]
                .as_str()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str()
            {
                "5 hours" | "5h" | "5 小时" => (0, "5 小时"),
                "daily" | "day" | "24h" | "每日" => (1, "每日"),
                "weekly" | "7d" | "7 days" | "每周" => (2, "每周"),
                "monthly" | "month" | "每月" => (3, "每月"),
                "premium requests" => (4, "高级请求"),
                "credits" => (5, "积分"),
                "30 days" | "30d" => (6, "30 天"),
                "1 hour" | "1h" => (7, "1 小时"),
                _ => continue,
            };
            let reset = magpie_at(&w["resetsAt"]);
            if !w["resetsAt"].is_null() && reset.is_none_or(|end| end <= now) {
                continue;
            }
            let Some(p) = used(w) else { continue };
            if periods.insert(period, (p, reset)).is_some() {
                conflict = true;
            }
        }
        if conflict || periods.is_empty() {
            continue;
        }
        let mut details = Vec::new();
        for (i, ((_, label), (p, end))) in periods.into_iter().enumerate() {
            if i < 2 {
                window(&mut data, i, at, Some(p), &json!(end));
                data[["quotaLabel", "weeklyLabel"][i]] = json!(label);
            } else {
                let left = (100. - p + 1e-9).floor() as u64;
                details.push(format!("{label} 已用 {}% · 剩余 {left}%", 100 - left));
                if let Some(end) = end {
                    data["detailExpiresAt"] =
                        json!(end.min(data["detailExpiresAt"].as_u64().unwrap_or(u64::MAX)));
                }
            }
        }
        if !details.is_empty() {
            data["usageDetail"] = json!(details.join("\n"));
            data["detailAt"] = json!(at);
        }
        output.insert(agent.to_string(), data);
    }
    output
}

#[test]
fn every_extra_source_uses_only_current_unambiguous_plan_data() {
    let now = 1735689600;
    for &(name, id) in SOURCES {
        let c = json!({"provider":id,"asOf":"2025-01-01T00:00:00Z","windows":[
            {"name":"daily","limit":200,"amount":50},{"name":"weekly","used":100},
            {"name":"monthly","used":0},{"name":"5h","used":10,"unlimited":true}]});
        let one = json!([c]);
        let data = parse(&one, now);
        let mut inventory = crate::providers::Inventory::default();
        inventory.subscriptions = data.clone();
        let rows = inventory.render(&[], false, true, now);
        let plan = rows.iter().find(|v| v["agent"] == name).unwrap();
        assert_eq!(plan["canStart"], false);
        assert_eq!(plan["quota"], 75);
        assert_eq!(plan["weekly"], 0);
        assert_eq!(inventory.render(&[], false, false, now).len(), 4);
        assert_eq!(inventory.render(&[], false, true, now + 600).len(), 4);
        assert_eq!(data[name]["quota"], 75);
        assert_eq!(data[name]["weekly"], 0);
        assert!(data[name]["usageDetail"]
            .as_str()
            .unwrap()
            .contains("剩余 100%"));
        assert!(parse(&one, now + 600).is_empty());
        assert!(parse(&json!([c, c]), now).is_empty());
    }
    assert_eq!(used(&json!({"amount":1,"limit":0})), None);
    assert_eq!(used(&json!({"used":110})), None);
}
