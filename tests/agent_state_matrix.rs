//! Platform-independent checks of the Windows view model. A synthetic state
//! is not evidence that the corresponding client emits that state.
#![allow(dead_code)]
#[path = "../src/windows/model.rs"]
mod model;

use model::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;

const SOURCES: [&str; 44] = [
    "Codex",
    "Claude Code",
    "Antigravity",
    "ZCode",
    "OpenCode",
    "Gemini CLI",
    "Qwen Code",
    "CodeBuddy",
    "TRAE CLI",
    "Kiro CLI",
    "Devin CLI",
    "Cursor",
    "Copilot CLI",
    "Kimi Code",
    "Mistral Vibe",
    "Cline",
    "Qoder",
    "Qoder CN",
    "CodeWhale",
    "Droid",
    "Oh My Pi",
    "Gajae Code",
    "DeepSeek Harness",
    "Grok Build",
    "Kilo Code",
    "Auggie",
    "MiniMax Code",
    "MiMo Code",
    "Goose",
    "Hermes",
    "Pi",
    "Step Code",
    "WorkBuddy",
    "WorkBuddy AI",
    "OpenClaw",
    "Raft",
    "Cindy",
    "Roo Code",
    "Amp",
    "TRAE",
    "TRAE CN",
    "QoderWork",
    "QwenWork",
    "iFlow CLI",
];

fn row(agent: &str, status: &str) -> Value {
    json!({
        "id":"s", "sourceId":format!("{agent}:same"), "agent":agent, "project":"same",
        "request":"q", "status":status, "readonly":true, "liveHook":true, "detail":"map",
        "canText":true, "options":["yes"], "canReply":true,
    })
}

#[test]
fn strip_registers_each_supported_source_exactly_once() {
    let actual: BTreeSet<_> = AGENTS
        .into_iter()
        .chain(OBSERVED.iter().map(|p| p.0))
        .collect();
    assert_eq!(actual, SOURCES.into_iter().collect());
    assert_eq!(actual.len(), AGENTS.len() + OBSERVED.len());
}

#[test]
fn all_sources_filter_readonly_cards_and_remove_disconnected_rows() {
    for agent in SOURCES {
        for status in [
            "idle", "running", "question", "approval", "done", "error", "stale",
        ] {
            let card = row(agent, status);
            let view = json!({"sessions":[card]});
            let visible = status != "stale";
            let waiting = matches!(status, "question" | "approval");
            assert_eq!(
                filtered(&view, 0).len(),
                usize::from(visible),
                "{agent}/{status}"
            );
            assert_eq!(
                filtered(&view, 1).len(),
                usize::from(waiting),
                "{agent}/{status}"
            );
            assert_eq!(
                filtered(&view, 2).len(),
                usize::from(status == "running"),
                "{agent}/{status}"
            );
            assert_eq!(
                strip_agents(&view, &Alerts::default()).contains(&agent),
                visible && status != "done",
                "{agent}/{status}"
            );
            if status == "done" {
                let mut alerts = Alerts::default();
                alerts.observe(&view, false);
                let next = json!({"sessions":[card], "alertSeq":1,
                    "alerts":[{"seq":1,"id":"s","request":"q","kind":"done"}]});
                alerts.observe(&next, false);
                assert!(strip_agents(&next, &alerts).contains(&agent), "{agent} unread");
                alerts.read(&target(&card), &next);
                assert!(strip_agents(&next, &alerts).is_empty(), "{agent} read");
            }
            assert!(!actionable(&card), "{agent}/{status}");
            assert!(submitted(&card, "yes").is_none(), "{agent}/{status}");
            assert!(prompt_queue(&view).is_empty(), "{agent}/{status}");
        }
    }
}

#[test]
fn all_sources_suppress_duplicate_and_replayed_notifications_after_reconnect() {
    for agent in SOURCES {
        let card = row(agent, "done");
        let frame = json!({"sessions":[card], "alertSeq":1,
            "alerts":[{"seq":1,"id":"s","request":"q","kind":"done"}]});
        let mut alerts = Alerts::default();
        alerts.observe(&json!({"alertSeq":0}), false);
        assert_eq!(alerts.observe(&frame, false).unwrap().key, target(&card));
        assert!(alerts.is_unread(&card), "{agent}");
        assert!(alerts.observe(&frame, false).is_none(), "{agent}");
        alerts.observe(&json!({"alertSeq":1,"sessions":[]}), false);
        assert!(!alerts.is_unread(&card), "{agent}");
        assert!(alerts.observe(&frame, false).is_none(), "{agent}");
        let mut next = frame.clone();
        next["sessions"][0]["request"] = json!("new");
        assert!(resolve(&next, &target(&card)).is_none(), "{agent}");
        next["alertSeq"] = json!(2);
        next["alerts"][0]["seq"] = json!(2);
        assert!(alerts.observe(&next, false).is_none(), "{agent}");
        next["alertSeq"] = json!(3);
        next["alerts"][0]["seq"] = json!(3);
        next["alerts"][0]["request"] = json!("new");
        assert!(alerts.observe(&next, false).is_some(), "{agent}");
    }
}
