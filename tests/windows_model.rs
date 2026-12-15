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
    assert_eq!(panel_height(4, 0), 398);
    assert_eq!(panel_height(10, 8), 246);
    assert_eq!(panel_height(1, 0), 170);
    assert_eq!(panel_height(15, 12), 322);
}

#[test]
fn connect_and_submit_are_separate_actions_with_their_own_nonce() {
    let mut t = json!({"id":"one","request":"r1","agent":"Codex","sourceId":"codex:demo","cwd":r"D:\project","status":"running","relay":"verify","readonly":true});
    assert_eq!(
        verify_command(&t).unwrap(),
        json!({"op":"verifyThread","id":"one","request":"r1"})
    );
    assert!(can_draft(&t));
    assert!(submitted(&t, "测试草稿").is_none());
    let initial = t.clone();
    t["request"] = json!("r2");
    t["relay"] = json!("verifying");
    assert!(verify_command(&t).is_none());
    assert!(can_draft(&t));
    assert!(submitted(&t, "测试草稿").is_none());
    assert!(follows_thread(&initial, &t));
    t["request"] = json!("r3");
    t["relay"] = json!("enqueue");
    t["readonly"] = json!(false);
    t["canReply"] = json!(true);
    assert!(submitted(&t, "测试草稿").is_none());
    t["verified"] = json!(true);
    assert_eq!(submitted(&t, "测试草稿").unwrap()["request"], "r3");
    assert!(follows_thread(&initial, &t));
    assert!(verify_command(&t).is_none());
    t["relay"] = json!("sending");
    assert!(follows_thread(&initial, &t));
    assert!(!can_draft(&t));
    assert!(submitted(&t, "测试草稿").is_none());
    t["relay"] = json!("delivered");
    assert!(submitted(&t, "测试草稿").is_none());
}

#[test]
fn draft_never_moves_to_a_different_thread_directory_agent_or_approval() {
    let a = json!({"id":"one","agent":"Codex","sourceId":"codex:example","cwd":r"D:\project","status":"running","relay":"verify"});
    for (key, value) in [
        ("id", "two"),
        ("sourceId", "codex:other"),
        ("agent", "Claude Code"),
        ("cwd", r"D:\other"),
        ("status", "approval"),
        ("status", "question"),
    ] {
        let mut b = a.clone();
        b[key] = json!(value);
        assert!(!follows_thread(&a, &b));
    }
    let mut b = a.clone();
    b["status"] = json!("question");
    assert_eq!(project_agent(&a), Some("Codex"));
    assert!(project_agent(&b).is_none());
    b["status"] = json!("done");
    b["cwd"] = json!("");
    assert!(project_agent(&b).is_none());
}

#[test]
fn compact_strip_hides_empty_slots_and_shows_only_available_readings() {
    let snapshot = json!({"providers":[{"agent":"Codex","weekly":86},{"agent":"ZCode","costUsd":3.73},{"agent":"Claude Code","detected":true},{"agent":"Antigravity","detected":false}]});
    assert_eq!(
        strip_agents(&snapshot, 0),
        ["Codex", "Claude Code", "ZCode"]
    );
    assert_eq!(pill_value(provider(&snapshot, "Codex"), 0), "周 86%");
    assert_eq!(pill_value(provider(&snapshot, "ZCode"), 0), "$3.73");
    assert_eq!(pill_value(provider(&snapshot, "Claude Code"), 0), "");
    assert_eq!(strip_agents(&json!({}), 0), AGENTS);
}

#[test]
fn detail_shows_context_without_duplicate_identity_and_keeps_pending_tool_arguments() {
    let mut t = json!({"id":"internal","agent":"Codex","cwd":"D:\\project","lastUser":"核对","lastAssistant":"已检查","status":"running","summary":"工具结果","detail":"原始命令","replyHint":"连接会话"});
    let text = disclosure(&t);
    assert!(text.contains("核对") && text.contains("已检查"));
    for hidden in ["internal", "D:\\project", "工具结果", "连接会话"] {
        assert!(!text.contains(hidden));
    }
    t["status"] = json!("approval");
    let prompt = disclosure(&t);
    assert!(prompt.contains("原始命令") && prompt.contains("D:\\project"));
    assert!(!prompt.contains("已检查"));
}
#[test]
fn no_carry_across_turn_boundaries_or_missing_receipt() {
    let a = json!({"id":"one","agent":"Codex","sourceId":"codex:demo","cwd":r"D:\project","status":"running","verifiedTurn":"t1","relay":"sending"});
    let mut b = a.clone();
    b["relay"] = json!("verify");
    b["verifiedTurn"] = json!("");
    b["turnId"] = json!("t1");
    assert!(follows_thread(&a, &b));
    b["turnId"] = json!("t2");
    assert!(!follows_thread(&a, &b));
    b["turnId"] = json!("");
    b["relay"] = json!("queue");
    assert!(!follows_thread(&a, &b));
}
