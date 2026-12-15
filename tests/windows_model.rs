#![allow(dead_code)]
#[path = "../src/windows/model.rs"]
mod model;
use model::*;
use serde_json::json;
#[test]
fn same_name_reordering_cannot_redirect_an_answer() {
    let q = json!({"id":"one","request":"r1","project":"MindGIS","status":"question","options":["重试","略过"],"readonly":false});
    let r =
        json!({"id":"two","request":"r2","project":"MindGIS","status":"approval","readonly":false});
    let view = json!({"sessions":[r,q]});
    let key = target(&q);
    let actual = resolve(&view, &key).unwrap();
    assert_eq!(submitted(actual, "重试").unwrap()["id"], "one");
    assert!(submitted(actual, "任意输入").is_none());
    let mut changed = view;
    changed["sessions"][1]["request"] = json!("r3");
    assert!(resolve(&changed, &key).is_none());
}
#[test]
fn read_only_never_submits_and_full_details_are_disclosed() {
    let a = json!({"id":"one","request":"r","status":"done","readonly":true,"canReply":true,"detail":"a\0b\nc","options":["很长的选项".repeat(600)]});
    assert!(submitted(&a, "continue").is_none());
    let visible = disclosure(&a);
    assert!(visible.contains("a␀b\r\nc") && visible.contains(&"很长的选项".repeat(600)));
    assert!(!can_edit(&a));
}
#[test]
fn priorities_are_stable() {
    let data = json!({"sessions":[{"id":"a","status":"done"},{"id":"b","status":"running"},{"id":"c","status":"approval"},{"id":"d","status":"question"}]});
    assert_eq!(
        filtered(&data, 0)
            .iter()
            .map(|t| s(t, "id"))
            .collect::<Vec<_>>(),
        ["c", "d", "b", "a"]
    );
    assert_eq!(filtered(&data, 1).len(), 2);
    assert_eq!(filtered(&data, 2).len(), 1);
}
