//! Cross-platform checks of Win32 click policy. The actual window
//! callback and native menu are exercised in --ui-smoke on Windows.
#![allow(dead_code)]
#[path = "../src/windows/model.rs"]
mod model;
use model::*;
use serde_json::{json, Value};

fn native() -> Value {
    json!({
      "id":"a","sourceId":"zcode:desktop","agent":"ZCode","title":"ComfyUI 详细介绍",
      "status":"question","nativePending":true,"readonly":true,"request":"",
      "canOpen":true,"nativeKey":"open:7:a:project","canReply":false
    })
}

#[test]
fn open_is_never_a_reply_approval_or_handoff() {
    let row = native();
    let snapshot = json!({"sessions":[row]});
    let link = native_link(&row).unwrap();
    let cmd = navigation_request(&snapshot, &link).unwrap();
    assert_eq!(
        cmd,
        json!({"op":"openOriginal","id":"a","nativeKey":"open:7:a:project"})
    );
    assert!(submitted(&row, "选第二个").is_none());
    assert!(return_request(&row).is_none());
    assert!(skip_request(&row).is_none());
    assert!(!can_draft(&row));
    assert!(!actionable(&row));
    assert!(notification_link(&snapshot, &target(&row), Some(&link)).is_some());
}

#[test]
fn stale_native_link_cannot_select_another_session_or_workspace() {
    let row = native();
    let mut other = row.clone();
    other["id"] = json!("b");
    other["nativeKey"] = json!("open:7:b:other");
    let mut snapshot = json!({"sessions":[other,row]});
    let link = native_link(&row).unwrap();
    assert!(notification_link(&snapshot, &target(&other), Some(&link)).is_none());
    assert!(navigation_request(&snapshot, &link).is_some());
    for (k, v) in [
        ("nativeKey", json!("open:8:a:project")),
        ("nativeKey", json!("")),
        ("id", json!("c")),
        ("request", json!("new-form")),
        ("nativeOpen", json!("pending")),
        ("canOpen", json!(false)),
    ] {
        snapshot["sessions"][1] = row.clone();
        snapshot["sessions"][1][k] = v;
        assert!(navigation_request(&snapshot, &link).is_none());
        assert!(notification_link(&snapshot, &target(&row), Some(&link)).is_none());
    }
    assert!(native_link(&json!({"id":"a","verified":true,"sourceId":"zcode:desktop"})).is_none());
    assert!(navigation_request(&json!({"demo":true,"sessions":[row]}), &link).is_none());
}

#[test]
fn bubble_and_notification_distinguish_a_live_question_from_a_completion() {
    let mut alerts = Alerts::default();
    let mut done = native();
    done["id"] = json!("done");
    done["status"] = json!("done");
    done["nativePending"] = json!(false);
    done["nativeKey"] = json!("open:7:done:project");
    let native = native();
    let q = json!({"id":"pending","request":"1","status":"question","options":["一","二"],"readonly":false,"canOpen":true,"nativeKey":"session"});
    let mut snapshot = json!({"demo":false,"desktop":{"zcodeConnected":true},"sessions":[done,native,q],"alertSeq":0});
    alerts.observe(&snapshot, false);
    snapshot["alertSeq"] = json!(1);
    snapshot["alerts"] = json!([{"id":"done","request":"","seq":1,"kind":"done"}]);
    alerts.observe(&snapshot, false);
    assert_eq!(inbox_target(&snapshot, &alerts).unwrap(), target(&q));
    assert!(notification_link(&snapshot, &target(&q), native_link(&q).as_ref()).is_none());
    assert!(notification_link(&snapshot, &target(&done), native_link(&done).as_ref()).is_some());
    snapshot["sessions"] = json!([done, native]);
    assert_eq!(inbox_target(&snapshot, &alerts).unwrap(), target(&native));
    snapshot["sessions"] = json!([done,{"id":"log","status":"approval","readonly":true}]);
    assert_eq!(inbox_target(&snapshot, &alerts).unwrap(), target(&done));
    snapshot["desktop"]["zcodeConnected"] = json!(false);
    assert!(inbox_target(&snapshot, &alerts).is_none());
    snapshot["desktop"]["zcodeConnected"] = json!(true);
    assert_eq!(inbox_target(&snapshot, &alerts).unwrap(), target(&done));
    alerts.read(&target(&done), &snapshot);
    assert!(inbox_target(&snapshot, &alerts).is_none());
}
