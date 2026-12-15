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

#[test]
fn providers_never_substitute_aggregate_tokens_for_quota() {
    let view = json!({"providers":[
        {"agent":"ZCode", "costUsd":3.73, "tokens":15, "quota":-1},
        {"agent":"Codex","tokens":3_392_570_000u64,"quota":89,"weekly":63,"resetAt":1500,"weeklyResetAt":10_000}
    ]});
    let c = provider(&view, "Codex");
    assert_eq!(remaining(c, false, 999), Some(89));
    assert_eq!(remaining(c, true, 999), Some(63));
    assert_eq!(remaining(c, false, 1500), None);
    assert_eq!(remaining(c, true, 1500), Some(63));
    assert_eq!(remaining(&json!({"quota":0}), false, 999), Some(0));
    assert_eq!(remaining(&json!({"quota":101}), false, 999), None);
    let z = provider(&view, "ZCode");
    assert_eq!(remaining(z, false, 999), None);
    assert_eq!(cost(z).as_deref(), Some("$3.73"));
    assert!(cost(&json!({"costUsd":-1})).is_none());
    assert_eq!(remaining(provider(&view, "Claude Code"), false, 999), None);
    assert_eq!(AGENTS.len(), 4);
}

#[test]
fn only_selected_startable_agent_gets_a_new_prompt() {
    let mut view = json!({"providers":[
        {"agent":"Antigravity","canStart":false},
        {"agent":"Claude Code","canStart":true},
        {"agent":"ZCode","canStart":true}
    ]});
    assert_eq!(default_agent(&view), "Claude Code");
    let cmd = start_command(&view, "ZCode", "D:\\任务", "检查进度").unwrap();
    assert_eq!(
        cmd,
        json!({"op":"start","agent":"ZCode","cwd":"D:\\任务","text":"检查进度"})
    );
    assert!(start_command(&view, "Antigravity", "D:\\任务", "测试").is_none());
    assert!(start_command(&view, "Codex", "D:\\任务", "测试").is_none());
    view["demo"] = json!(true);
    assert!(start_command(&view, "ZCode", "D:\\任务", "测试").is_none());
}

#[test]
fn continuation_and_one_shot_queue_bind_to_an_exact_request() {
    for (status, relay, label) in [
        ("running", "queue", "排队回复"),
        ("running", "steer", "追加指令"),
        ("done", "resume", "继续对话"),
    ] {
        let mut task = json!({"status":status,"relay":relay,"id":"id","request":"nonce","canReply":true,"readonly":false});
        assert_eq!(card_action(&task), label);
        assert_eq!(
            submitted(&task, "中文").unwrap(),
            json!({"op":"send","id":"id","request":"nonce","text":"中文"})
        );
        assert!(cancel_queue(&task).is_none());
        task["canReply"] = json!(false);
        assert!(submitted(&task, "拒绝").is_none());
    }
    let q = json!({"id":"id","request":"nonce2","status":"running","canReply":true,"relay":"queued","readonly":false});
    assert!(submitted(&q, "重复").is_none());
    assert_eq!(
        cancel_queue(&q).unwrap(),
        json!({"op":"cancelQueue","id":"id","request":"nonce2"})
    );
    assert!(cancel_queue(&json!({"id":"id","relay":"queued"})).is_none());
}

#[test]
fn short_list_uses_less_space() {
    assert_eq!(panel_height(4, 0), 507);
    assert_eq!(panel_height(10, 8), 301);
    assert_eq!(panel_height(1, 0), 198);
    assert_eq!(panel_height(15, 12), 404);
}
