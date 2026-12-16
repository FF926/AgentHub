//! The HUD and the pet consume the same queue head. A click never submits an action.
#![allow(dead_code)]
#[path = "../src/windows/model.rs"]
mod model;
use model::*;
use serde_json::{json, Value};

fn view(state: &str) -> Value {
    json!({
        "sessions":[
            {"id":"other","request":"123","status":"done","agent":"Claude Code"},
            {"id":"selected","request":"456","status":state,"agent":"Codex",
             "readonly":false,"canText":true,"detail":"read README.md"}
        ],
        "pet":{"id":"selected","request":"456","state":state}
    })
}

#[test]
fn chip_follows_the_cores_exact_live_target_and_retains_quota_access() {
    for state in ["question", "approval", "running", "done"] {
        let mut v = view(state);
        let ids = strip_agents(&v, 0);
        let row = island_row(&v).expect("default is active");
        assert_eq!(row["id"], "selected");
        v["notifications"] = json!({"showUsage":false,"showCounts":false,"sound":false});
        assert_eq!(island_row(&v).unwrap()["request"], "456");
        v["notifications"]["island"] = json!(false);
        assert!(island_row(&v).is_none());
        assert_eq!(activity_row(&v).unwrap()["id"], "selected");
        assert_eq!(strip_agents(&v, 0), ids);
        v["notifications"]["island"] = json!(true);
        assert_eq!(island_row(&v).unwrap()["status"], state);
        v["pet"]["request"] = json!("old");
        assert!(island_row(&v).is_none());
    }
}

#[test]
fn activity_does_not_infer_completion_or_approval_from_old_messages() {
    for state in ["idle", "stale", "error", "paused", ""] {
        assert!(island_row(&view(state)).is_none());
    }
    let mut v = view("question");
    v["sessions"][1]["readonly"] = json!(true);
    assert!(island_row(&v).is_none());
    v["sessions"][1]["nativePending"] = json!(true);
    assert!(island_row(&v).is_some());
    v["sessions"][1]["deadlineMs"] = json!(1);
    assert!(island_row(&v).is_none());
    v["sessions"][1]["status"] = json!("done");
    assert!(island_row(&v).is_none());
    v["pet"] = json!({"state":"idle"});
    assert!(island_row(&v).is_none());
}

#[test]
fn progress_is_bounded_measured_and_never_inferred_from_time() {
    let mut row = json!({"status":"running","total":5,"updated":1000});
    assert_eq!(island_progress(&row), None);
    for (step, total, want) in [
        (0, 0, None),
        (0, 5, Some(0)),
        (3, 5, Some(60)),
        (10, 9, None),
        (u64::MAX, u64::MAX, Some(100)),
    ] {
        row["step"] = json!(step);
        row["total"] = json!(total);
        assert_eq!(island_progress(&row), want);
    }
    row["status"] = json!("approval");
    assert_eq!(island_progress(&row), None);
}
