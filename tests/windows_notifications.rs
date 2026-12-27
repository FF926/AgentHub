//! Real Win32 policy with synthetic core snapshots. No OS sound or message APIs.
#![allow(dead_code)]
#[path = "../src/windows/model.rs"]
mod model;
use model::*;
use serde_json::{json, Value};

fn frame(seq: u64, kind: &str, row: &Value) -> Value {
    json!({"demo":false,"alertSeq":seq,"alerts":[{
        "id":row["id"],"request":row["request"],"kind":kind,"seq":seq
    }],"sessions":[row]})
}

#[test]
fn passive_messages_and_stale_or_impossible_alerts_stay_silent() {
    let mut inbox = Alerts::default();
    let mut row = json!({"id":"z","agent":"ZCode","readonly":true,"request":"","status":"done","sourceId":"zcode:one"});
    assert!(
        inbox.observe(&frame(5, "done", &row), false).is_none(),
        "initial snapshot is a baseline"
    );
    for (n, status) in ["running", "stale", "error", "question", "approval"]
        .into_iter()
        .enumerate()
    {
        row["status"] = json!(status);
        let event = frame(
            n as u64 + 6,
            if pending(&row) { "waiting" } else { "done" },
            &row,
        );
        assert!(inbox.observe(&event, false).is_none());
        assert_eq!(inbox.badge(&event), (0, false));
    }
    let mut q =
        json!({"id":"z","status":"question","canText":true,"request":"q", "readonly":false});
    let mut stale = frame(11, "waiting", &q);
    stale["alerts"][0]["request"] = json!("previous");
    assert!(inbox.observe(&stale, false).is_none());
    q["deadlineMs"] = json!(1);
    assert!(inbox.observe(&frame(12, "waiting", &q), false).is_none());
    assert_eq!(inbox.badge(&frame(12, "waiting", &q)), (0, false));
    let progress = json!({"id":"z","request":"turn","status":"running","step":4,"total":7});
    assert!(inbox
        .observe(&frame(13, "progress", &progress), false)
        .is_none());
    let pending_delivery = json!({"id":"z","status":"done","delivery":"pending","request":"old"});
    assert!(inbox
        .observe(&frame(14, "done", &pending_delivery), false)
        .is_none());
}

#[test]
fn real_waiting_form_replaces_native_preview_without_another_chime() {
    let mut inbox = Alerts::default();
    inbox.observe(&json!({"alertSeq":0}), false);
    let preview = json!({"id":"z","agent":"ZCode","sourceId":"zcode:one","cwd":"D:/maps","request":"","readonly":true,"status":"question","nativePending":true});
    let hint = frame(1, "waiting", &preview);
    let waiting = inbox.observe(&hint, false).unwrap();
    assert_eq!(
        waiting,
        Alert {
            key: target(&preview),
            waiting: true,
            sound: true,
            popup: true
        }
    );
    assert_eq!(inbox.badge(&hint), (1, true));
    assert!(!can_draft(&preview) && !actionable(&preview));
    assert!(submitted(&preview, "笑话 2").is_none());
    let record = json!({"id":"hook","agent":"ZCode","sourceId":"zcode:one","cwd":"D:/maps","request":"q","readonly":false,"status":"question","options":["笑话 1（AI 懂我）","笑话 2（稳定运行）"]});
    let form = frame(1, "waiting", &record);
    assert_eq!(
        follow_notice(&hint, &form, &waiting.key),
        Some(target(&record))
    );
    assert_eq!(
        follow_waiting_preview(&hint, &form, &waiting.key),
        Some(target(&record))
    );
    assert_eq!(
        follow_waiting_preview(&hint, &frame(2, "waiting", &record), &waiting.key),
        None,
        "a subsequent question may not redirect the first toast"
    );
    assert!(inbox.observe(&form, false).is_none());
    assert!(actionable(&record));
    assert_eq!(
        submitted(&record, "笑话 2（稳定运行）").unwrap()["request"],
        "q"
    );
    for field in ["agent", "sourceId", "cwd"] {
        let mut alien = form.clone();
        alien["sessions"][0][field] = json!("different");
        assert!(follow_notice(&hint, &alien, &waiting.key).is_none());
        assert!(follow_waiting_preview(&hint, &alien, &waiting.key).is_none());
    }
    let mut ambiguous = form.clone();
    ambiguous["sessions"]
        .as_array_mut()
        .unwrap()
        .push(record.clone());
    assert_eq!(follow_notice(&hint, &ambiguous, &waiting.key), None);
}

#[test]
fn direct_reads_settings_and_mute_never_replay_notifications() {
    let mut inbox = Alerts::default();
    let event = json!({"id":"q","agent":"Codex","request":"p","readonly":false,"status":"approval","detail":"read file"});
    let mut current = frame(1, "waiting", &event);
    inbox.observe(&json!({"alertSeq":0}), false);
    current["notifications"] = json!({"sound":false,"popupWaiting":false,"popupDone":true});
    let first = inbox.observe(&current, false).unwrap();
    assert!(first.waiting && !first.sound && !first.popup);
    current["notifications"]["sound"] = json!(true);
    for _ in 0..1000 {
        assert!(inbox.observe(&current, false).is_none());
    }
    let done = json!({"id":"q","request":"","status":"done","sourceId":"codex:q"});
    let mut complete = frame(2, "done", &done);
    assert!(inbox.observe(&complete, true).is_none());
    assert!(inbox.observe(&complete, false).is_none());
    assert_eq!(inbox.badge(&complete), (1, false));
    inbox.read(&target(&event), &complete);
    assert_eq!(inbox.latest_unread(&complete), Some(target(&done)));
    inbox.read(&target(&done), &complete);
    assert!(inbox.latest_unread(&complete).is_none());
    let another = frame(3, "done", &done);
    let default = inbox.observe(&another, false).unwrap();
    assert!(default.sound && default.popup && !default.waiting);
    complete = frame(4, "done", &done);
    complete["notifications"] = json!({"popupDone":true});
    let popup = inbox.observe(&complete, false).unwrap();
    assert!(popup.sound && popup.popup && !popup.waiting);
    assert_eq!(inbox.badge(&complete), (1, false));
    let mut demo = complete.clone();
    demo["demo"] = json!(true);
    assert!(inbox.observe(&demo, false).is_none());
    assert!(inbox.observe(&complete, false).is_none());
    assert_eq!(inbox.badge(&complete), (0, false));
}

#[test]
fn simultaneous_requests_use_one_toast_and_unread_badges_follow_live_cards() {
    let mut inbox = Alerts::default();
    inbox.observe(&json!({"alertSeq":0}), false);
    let mut batch = json!({"alertSeq":3,"sessions":[
        {"id":"a","request":"a","status":"question","readonly":false,"canText":true},
        {"id":"b","request":"b","status":"done","sourceId":"Z:b"},
        {"id":"c","request":"c","status":"done","sourceId":"Z:c"}
    ],"alerts":[
        {"seq":1,"id":"a","request":"a","kind":"waiting"},
        {"seq":3,"id":"c","request":"c","kind":"done"},
        {"seq":2,"id":"b","request":"b","kind":"done"}
    ]});
    batch["sessions"][0]["agent"] = json!("Codex");
    batch["sessions"][1]["agent"] = json!("ZCode");
    batch["sessions"][2]["agent"] = json!("ZCode");
    assert_eq!(inbox.observe(&batch, false).unwrap().key.id, "a");
    assert_eq!(inbox.agent_badge(&batch, "Codex"), (1, true));
    assert_eq!(inbox.agent_badge(&batch, "ZCode"), (2, false));
    assert_eq!(inbox.agent_badge(&batch, "Claude"), (0, false));
    assert_eq!(inbox.badge(&batch), (1, true));
    assert_eq!(inbox_target(&batch, &inbox).unwrap().id, "a");
    batch["sessions"][0]["status"] = json!("running");
    assert!(inbox.observe(&batch, false).is_none());
    assert_eq!(inbox.badge(&batch), (2, false));
    assert_eq!(inbox_target(&batch, &inbox).unwrap().id, "c");
    inbox.read(&target(&batch["sessions"][2]), &batch);
    assert_eq!(inbox.latest_unread(&batch).unwrap().id, "b");
    assert_eq!(inbox.agent_badge(&batch, "Codex"), (0, false));
    assert_eq!(inbox.agent_badge(&batch, "ZCode"), (1, false));
    batch["sessions"][1]["sourceId"] = json!("Z:replacement");
    assert!(inbox.observe(&batch, false).is_none());
    assert_eq!(inbox.badge(&batch), (0, false));
    assert!(inbox_target(&batch, &inbox).is_none());
}

#[test]
fn hiding_strip_numbers_does_not_remove_tools_or_hide_usage_detail() {
    let row = json!({"agent":"ZCode","quota":87,"detected":true});
    let mut snapshot = json!({"providers":[row]});
    let alerts = Alerts::default();
    assert!(strip_agents(&snapshot, &alerts).is_empty(), "cached usage is not a connection");
    snapshot["desktop"]=json!({"zcodeConnected":true});
    assert_eq!(strip_agents(&snapshot, &alerts), vec!["ZCode"]);
    assert!(show_badge(&snapshot));
    assert!(strip_value(&snapshot, &row, 40).is_empty());
    snapshot["notifications"]=json!({"showUsage":true});
    assert_eq!(strip_value(&snapshot, &row, 40), "87%");
    snapshot["notifications"] = json!({"showUsage":false,"showCounts":false});
    assert!(!show_badge(&snapshot));
    assert!(strip_value(&snapshot, &row, 40).is_empty());
    assert_eq!(strip_agents(&snapshot, &alerts), vec!["ZCode"]);
    assert_eq!(pill_value(&row, 40), "87%");
}

#[test]
fn automatic_dialog_and_fallback_banner_have_independent_gates() {
    for waiting in [true, false] {
        for bits in 0..32 {
            let mut inbox = Alerts::default();
            inbox.observe(&json!({"alertSeq":0}), false);
            let row = if waiting {
                json!({"id":"a","status":"approval","readonly":false,"request":"aa","detail":"读取项目文件"})
            } else {
                json!({"id":"a","status":"done","request":""})
            };
            let mut view = frame(1, if waiting { "waiting" } else { "done" }, &row);
            view["notifications"] = json!({"popup":bits&1!=0, "popupWaiting":bits&2!=0,
                "popupDone":bits&4!=0, "banner":bits&8!=0,"sound":bits&16!=0});
            let event = inbox.observe(&view, false).unwrap();
            assert_eq!(
                event.popup,
                bits & 1 != 0 && bits & if waiting { 2 } else { 4 } != 0
            );
            assert_eq!(event.sound, bits & 16 != 0);
            assert_eq!(notice_option(&view, "banner"), bits & 8 != 0);
            assert!(inbox.observe(&view, false).is_none());
            assert_eq!(inbox.badge(&view), (1, waiting));
        }
    }
}

#[test]
fn cue_uses_a_single_impulse_or_a_periodic_waiting_light() {
    for dpi in [72, 96, 120, 144, 192, 240] {
        assert_eq!(notice_motion("off", 0, dpi, true), None);
        assert_eq!(notice_motion("bounce", 0, dpi, true), Some((0, 0)));
        assert!(notice_motion("bounce", 55, dpi, false).unwrap().0 > 1);
        assert_eq!(notice_motion("bounce", 550, dpi, true), None);
        assert_eq!(notice_motion("breathe", 500, dpi, false), Some((0, 255)));
        assert_eq!(notice_motion("breathe", 3500, dpi, true), Some((0, 255)));
        assert_eq!(notice_motion("breathe", 90000, dpi, true), Some((0, 115)));
        assert_eq!(notice_motion("breathe", 3000, dpi, false), None);
        assert_eq!(notice_motion("breathe", u128::MAX, dpi, false), None);
    }
}

#[test]
fn a_sustained_glow_belongs_to_one_live_request() {
    let row =
        json!({"id":"test","status":"question","request":"q","readonly":false,"canText":true});
    let mut view = frame(4, "waiting", &row);
    assert_eq!(waiting_seq(&view, &target(&row)), Some(4));
    assert!(live_pulse(&view, 4));
    assert!(!live_pulse(&view, 3));
    view["sessions"][0]["request"] = json!("new");
    assert!(!live_pulse(&view, 4));
    view["alerts"][0]["request"] = json!("new");
    assert!(live_pulse(&view, 4));
    view["sessions"][0]["deadlineMs"] = json!(1);
    assert!(!live_pulse(&view, 4));
    assert!(!live_pulse(&frame(4, "done", &row), 4));
}
