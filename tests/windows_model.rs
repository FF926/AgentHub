#![allow(dead_code)]
#[path = "../src/windows/kinetics.rs"]
mod kinetics;
#[path = "../src/windows/model.rs"]
mod model;
#[path = "../src/windows/scroll.rs"]
mod scroll;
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
fn active_actions_before_readonly_events_even_on_the_waiting_tab() {
    let mut view = json!({"sessions":[
        {"id":"log","request":"x","status":"question","readonly":true},
        {"id":"stale","request":"","status":"approval","readonly":false,"detail":"old"},
        {"id":"q","request":"q1","status":"question","readonly":false,"canText":true},
        {"id":"a","request":"a1","status":"approval","readonly":false,"detail":"test"},
        {"id":"job","status":"running"}
    ]});
    for tab in [0, 1] {
        let rows = filtered(&view, tab);
        assert_eq!(
            rows.iter().take(4).map(|r| s(r, "id")).collect::<Vec<_>>(),
            ["q", "a", "log", "stale"]
        );
    }
    assert_eq!(first_pending(&view).unwrap().id, "q");
    view["sessions"][2]["delivery"] = json!("pending");
    assert_eq!(first_pending(&view).unwrap().id, "a");
    view["sessions"][3]["readonly"] = json!(true);
    assert_eq!(first_pending(&view).unwrap().id, "log");
    assert!(first_pending(&json!({})).is_none());
}

#[test]
fn usage_actions_remain_scoped_when_a_background_refresh_is_busy() {
    let mut view = json!({"refreshing":true,"refreshingAgent":"","refreshingAll":false});
    for name in AGENTS {
        assert_eq!(
            refresh_command(&view, Some(name)),
            Some(json!({"op":"refresh","agent":name}))
        );
    }
    assert_eq!(refresh_command(&view, None), Some(json!({"op":"refresh"})));
    assert_eq!(refresh_command(&view, Some("unknown")), None);
    view["refreshingAgent"] = json!("ZCode");
    assert!(refresh_command(&view, Some("ZCode")).is_none());
    assert!(refresh_command(&view, Some("Codex")).is_some());
    assert!(refresh_command(&view, None).is_some());
    view["refreshingAll"] = json!(true);
    assert!(refresh_command(&view, None).is_none());
    for name in AGENTS {
        assert!(refresh_command(&view, Some(name)).is_none());
    }
    view["refreshingAll"] = json!(false);
    view["demo"] = json!(true);
    assert!(refresh_command(&view, None).is_none());
    assert!(refresh_command(&view, Some("Antigravity")).is_none());
}

#[test]
fn amounts_are_not_percentages_and_expire_per_window() {
    let data = json!({"agent":"Antigravity","quotaAmount":0,"resetAt":600,
        "weeklyAmount":450,"weeklyResetAt":720,"expiresAt":850});
    assert_eq!(remaining(&data, false, 599), None);
    assert_eq!(reading(&data, false, 599), Some(Reading::Amount(0)));
    assert_eq!(reading(&data, true, 599), Some(Reading::Amount(450)));
    assert_eq!(pill_value(&data, 599), "余0");
    assert_eq!(pill_value(&data, 600), "周余450");
    assert_eq!(pill_value(&data, 720), "");
    let large = json!({"quotaAmount":3456789,"expiresAt":900});
    assert_eq!(reading(&large, false, 899).unwrap().label(), "3456789");
    assert_eq!(pill_value(&large, 899), "余9999+");
    assert_eq!(pill_value(&large, 900), "");
    for bad in [
        json!({"quotaAmount":1.5}),
        json!({"quotaAmount":-1}),
        json!({"quotaAmount":451,"quota":15}),
    ] {
        assert_eq!(reading(&bad, false, 0), None);
    }
}

#[test]
fn quota_colors_follow_displayed_remaining_including_expiry_and_exhaustion() {
    use QuotaWarning::{Critical, Low};
    for (pct, label, warning) in [
        (0., "0%", Some(Critical)),
        (10., "10%", Some(Critical)),
        (10.99, "10%", Some(Critical)),
        (11., "11%", Some(Low)),
        (20., "20%", Some(Low)),
        (21., "21%", Some(Low)),
        (25.99, "25%", Some(Low)),
        (26., "26%", None),
        (40., "40%", None),
        (41., "41%", None),
        (100., "100%", None),
        (101., "", None),
        (-1., "", None),
    ] {
        let row = json!({"quota":pct});
        assert_eq!(pill_value(&row, 10), label);
        assert_eq!(reading(&row, false, 10).and_then(Reading::warning), warning);
    }
    assert_eq!(Reading::Amount(0).warning(), Some(Critical));
    assert_eq!(Reading::Amount(1).warning(), None);
    let price =
        json!({"quota":1,"expiresAt":20,"costUsd":0.03,"tokens":10,"usageDetail":"MCP 剩余 0 次"});
    assert_eq!(pill_value(&price, 20), "$0.03");
    assert_eq!(reading(&price, false, 20), None);
}

#[test]
fn more_urgent_quota_drives_the_meter_even_if_numbers_are_hidden() {
    use QuotaWarning::{Critical, Low};
    let hidden = json!({"notifications":{"showUsage":false}});
    for (row, weekly, label, warning) in [
        (
            json!({"quota":89,"weekly":10}),
            true,
            "周 10%",
            Some(Critical),
        ),
        (json!({"quota":25,"weekly":11}), true, "周 11%", Some(Low)),
        (json!({"quota":25,"weekly":25}), false, "25%", Some(Low)),
        (json!({"quota":9,"weekly":10}), false, "9%", Some(Critical)),
        (json!({"quota":87,"weekly":26}), false, "87%", None),
        (
            json!({"quota":87,"weekly":0,"weeklyResetAt":10}),
            false,
            "87%",
            None,
        ),
        (
            json!({"quota":0,"resetAt":10,"weekly":67}),
            true,
            "周 67%",
            None,
        ),
        (
            json!({"quotaAmount":1,"weekly":16,"weeklyLabel":"每月"}),
            true,
            "每月 16%",
            Some(Low),
        ),
        (
            json!({"quota":3,"weeklyAmount":0}),
            true,
            "周余0",
            Some(Critical),
        ),
        (
            json!({"quotaAmount":0,"weekly":3}),
            false,
            "余0",
            Some(Critical),
        ),
    ] {
        let (second, lead) = meter_reading(reading(&row, false, 10), reading(&row, true, 10));
        assert_eq!(second, weekly);
        assert_eq!(lead.and_then(Reading::warning), warning);
        assert_eq!(strip_value(&json!({"notifications":{"showUsage":true}}), &row, 10), label);
        assert_eq!(strip_value(&hidden, &row, 10), "");
    }
}

#[test]
fn independent_tool_reading_and_one_shot_expiry_ignore_old_deadlines() {
    let snapshot = json!({"providers":[
        {"agent":"ZCode","usageDetail":"MCP 剩余 0 次","detailAt":100,"detailExpiresAt":120,"expiresAt":250},
        {"agent":"Antigravity","quotaAmount":11,"resetAt":140,"weekly":72,"weeklyResetAt":200}
    ]});
    let z = provider(&snapshot, "ZCode");
    assert!(pill_value(z, 119).is_empty());
    assert_eq!(usage_detail(z, 119), "MCP 剩余 0 次");
    assert!(strip_agents(&snapshot, &Alerts::default()).is_empty());
    assert_eq!(usage_detail(z, 120), "");
    let newer_detail =
        json!({"usageDetail":"MCP","detailAt":100,"expiresAt":110,"detailExpiresAt":120});
    assert_eq!(usage_detail(&newer_detail, 119), "MCP");
    assert_eq!(usage_detail(&newer_detail, 120), "");
    assert!(strip_agents(&snapshot, &Alerts::default()).is_empty());
    for (now, next) in [
        (119, Some(120)),
        (120, Some(140)),
        (140, Some(200)),
        (200, Some(250)),
        (250, None),
    ] {
        assert_eq!(next_expiry(&snapshot, now), next);
    }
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
    assert_eq!(panel_height(4), 510);
    assert_eq!(panel_height(10), 510);
    assert_eq!(panel_height(1), 198);
    assert_eq!(panel_height(15), 510);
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
fn cached_readings_and_installation_alone_are_not_connections() {
    let snapshot = json!({"providers":[{"agent":"Codex","weekly":86},{"agent":"ZCode","costUsd":3.73},{"agent":"Claude Code","detected":true},{"agent":"Antigravity","detected":false}]});
    assert!(strip_agents(&snapshot, &Alerts::default()).is_empty());
    assert_eq!(pill_value(provider(&snapshot, "Codex"), 0), "周 86%");
    assert_eq!(pill_value(provider(&snapshot, "ZCode"), 0), "$3.73");
    assert_eq!(pill_value(provider(&snapshot, "Claude Code"), 0), "");
    assert!(strip_agents(&json!({}), &Alerts::default()).is_empty());
}

#[test]
fn disconnected_rows_are_hidden_but_drafts_and_live_work_survive() {
    let mut view = json!({
        "desktop":{"zcodeConnected":false,"agyConnected":false},
        "providers":[
            {"agent":"Codex","available":false,"weekly":96},
            {"agent":"Claude Code","detected":true,"available":true,"canStart":true},
            {"agent":"ZCode","detected":true,"sessions":1},
            {"agent":"Antigravity","canStart":true}
        ],
        "sessions":[
            {"id":"ok","agent":"Codex","status":"done","readonly":true},
            {"id":"z","agent":"ZCode","status":"stale","sourceId":"zcode:old"},
            {"id":"ag","agent":"Antigravity","agyOrigin":"app","status":"done","readonly":true},
            {"id":"cl","agent":"Claude Code","status":"stale","liveHook":true}
        ],
        "pet":{"id":"ag","request":"","state":"done"}
    });
    let alerts = Alerts::default();
    assert_eq!(account_agents(&view), ["Codex"]);
    assert!(strip_agents(&view, &alerts).is_empty());
    assert_eq!(filtered(&view, 0), [&view["sessions"][0]]);
    assert!(island_row(&view).is_none());
    let disconnected = target(&view["sessions"][1]);
    assert!(resolve(&view, &disconnected).is_some());
    view["desktop"]["agyConnected"] = json!(true);
    assert_eq!(account_agents(&view), ["Codex", "Antigravity"]);
    assert!(strip_agents(&view, &alerts).is_empty());
    assert_eq!(island_row(&view), Some(&view["sessions"][2]));
    view["sessions"][1]["status"] = json!("question");
    view["sessions"][1]["nativePending"] = json!(true);
    assert_eq!(filtered(&view, 1), [&view["sessions"][1]]);
    assert_eq!(account_agents(&view), ["Codex", "ZCode", "Antigravity"]);
    assert_eq!(strip_agents(&view, &alerts), ["ZCode"]);
    view["demo"] = json!(true);
    assert_eq!(account_agents(&view), AGENTS);
    assert_eq!(strip_agents(&view, &alerts), ["Claude Code", "ZCode"]);
    assert_eq!(filtered(&view, 0).len(), 4);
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

#[test]
fn observed_antigravity_drafts_do_not_imply_permission_to_reply() {
    let mut t = json!({"id":"one","request":"r1","agent":"Antigravity","sourceId":"antigravity:abc",
        "status":"done","relay":"agyUnsupported","agyOrigin":"app","cwd":"","readonly":true,
        "historyHint":"请在原客户端查看","replyHint":"请在原窗口发送"});
    assert!(can_draft(&t));
    assert_eq!(project_agent(&t), Some("Antigravity"));
    assert!(verify_command(&t).is_none());
    assert!(submitted(&t, "测试草稿").is_none());
    assert_eq!(disclosure(&t), "请在原客户端查看");
    t["relay"] = json!("agyCheck");
    assert!(verify_command(&t).is_none());
    t["agyOrigin"] = json!("cli");
    assert_eq!(
        verify_command(&t),
        Some(json!({"op":"checkAgy","id":"one","request":"r1"}))
    );
    let initial = t.clone();
    t["relay"] = json!("agyChecking");
    t["request"] = json!("r2");
    assert!(follows_thread(&initial, &t));
    assert!(can_draft(&t));
    assert!(verify_command(&t).is_none());
    assert!(submitted(&t, "测试草稿").is_none());

    t["relay"] = json!("agyResume");
    t["request"] = json!("r3");
    t["readonly"] = json!(false);
    t["canReply"] = json!(true);
    t["cwd"] = json!(r"D:\目录");
    assert!(follows_thread(&initial, &t));
    assert!(submitted(&t, "测试草稿").is_none());
    t["verified"] = json!(true);
    assert_eq!(
        submitted(&t, "测试草稿"),
        Some(json!({"op":"send","id":"one","request":"r3","text":"测试草稿"}))
    );
    for (field, value) in [
        ("cwd", ""),
        ("agent", "Codex"),
        ("agyOrigin", "ide"),
        ("status", "running"),
        ("request", ""),
    ] {
        let mut altered = t.clone();
        altered[field] = json!(value);
        assert!(submitted(&altered, "测试草稿").is_none());
    }
    for (field, value) in [
        ("id", "two"),
        ("sourceId", "antigravity:def"),
        ("agyOrigin", "app"),
        ("cwd", r"D:\另一个目录"),
        ("status", "approval"),
    ] {
        let mut altered = t.clone();
        altered[field] = json!(value);
        assert!(!follows_thread(&t, &altered));
    }
}

#[test]
fn history_pages_are_bounded_and_loading_never_requests_another_page() {
    let mut row = json!({"id":"one","historyMore":true,"historyLimit":32});
    assert_eq!(
        history_request(&row, false),
        Some(json!({"op":"history","id":"one","limit":32}))
    );
    assert_eq!(
        history_request(&row, true),
        Some(json!({"op":"history","id":"one","limit":64}))
    );
    row["historyLoading"] = json!(true);
    assert!(history_request(&row, true).is_none());
    row["historyLoading"] = json!(false);
    row["historyLimit"] = json!(250);
    assert_eq!(history_request(&row, true).unwrap()["limit"], 256);
    row["historyLimit"] = json!(256);
    assert!(history_request(&row, true).is_none());
    assert!(history_request(&json!({"id":"one"}), true).is_none());
}

#[test]
fn context_is_for_an_explicit_local_preview_with_the_same_client() {
    let mut t = json!({"agent":"Antigravity","relay":"agyUnsupported","agyOrigin":"app",
        "history":[{"role":"user","text":"归档内容"}]});
    let view = json!({"providers":[{"agent":"Antigravity","canStart":true}]});
    assert!(can_copy_context(&view, &t));
    assert!(!can_copy_context(
        &json!({"providers":[{"agent":"Codex","canStart":true}]}),
        &t
    ));
    t["historyLoading"] = json!(true);
    assert!(!can_copy_context(&view, &t));
    t["historyLoading"] = json!(false);
    t["history"] = json!([]);
    assert!(!can_copy_context(&view, &t));
    assert_eq!(
        with_history("背景\n我的请求\n", "核对\r\n进度").as_deref(),
        Some("背景\r\n我的请求\r\n\r\n核对\r\n进度")
    );
    assert!(with_history("", "核对").is_none());
    assert!(with_history("背景\0隐藏", "核对").is_none());
    assert!(with_history("背景", &"字".repeat(32768)).is_none());
}

#[test]
fn precision_wheel_accumulates_small_deltas_and_discards_opposite_remainders() {
    let mut remainder = 0;
    for expected in [0, 0, 0, -1] {
        assert_eq!(wheel_lines(&mut remainder, 10), expected);
    }
    assert_eq!(wheel_lines(&mut remainder, 120), -3);
    assert_eq!(wheel_lines(&mut remainder, 25), 0);
    assert_eq!(wheel_lines(&mut remainder, -40), 1);
    assert_eq!(remainder, 0);
}

fn desktop_row(agent: &str) -> serde_json::Value {
    let mut row = json!({"agent":agent,"id":"card","request":"n1","relay":"desktop",
        "sessionId":"one","sourceId":format!("{}:one",agent.to_ascii_lowercase()),
        "status":"done","readonly":false,"verified":true,"canText":true,"canReply":true,
        "cwd":"D:\\maps"});
    if agent == "Antigravity" {
        row["agyOrigin"] = json!("app");
    }
    row
}

#[test]
fn desktop_reply_requires_a_live_matching_original_thread() {
    for agent in ["Antigravity", "ZCode"] {
        let row = desktop_row(agent);
        let prompt = "## 请补充\n\n- **示例**";
        assert_eq!(
            submitted(&row, prompt),
            Some(json!({"op":"send","id":"card","request":"n1","text":prompt}))
        );
        for (field, value) in [
            ("verified", json!(false)),
            ("sessionId", json!("another")),
            ("sourceId", json!("")),
            ("canReply", json!(false)),
            ("canText", json!(false)),
            ("readonly", json!(true)),
            ("status", json!("question")),
            ("status", json!("approval")),
        ] {
            let mut unsafe_target = row.clone();
            unsafe_target[field] = value;
            assert!(!can_edit(&unsafe_target));
            assert_eq!(submitted(&unsafe_target, prompt), None);
        }
    }
    let mut agy = desktop_row("Antigravity");
    agy["agyOrigin"] = json!("ide");
    assert!(!can_edit(&agy));
}

#[test]
fn desktop_pending_locks_submission_until_receipt_and_keeps_draft_bound_to_the_same_source() {
    for agent in ["Antigravity", "ZCode"] {
        let old = desktop_row(agent);
        let mut row = old.clone();
        row["request"] = json!("n2");
        row["delivery"] = json!("pending");
        assert!(follows_thread(&old, &row));
        assert!(!can_draft(&row));
        assert!(submitted(&row, "again").is_none());
        row["delivery"] = json!("rejected");
        row["status"] = json!("error");
        assert!(can_draft(&row));
        assert_eq!(submitted(&row, "retry").unwrap()["request"], "n2");
        row["cwd"] = json!("D:\\unrelated");
        assert!(!follows_thread(&old, &row));
        row["cwd"] = old["cwd"].clone();
        row["sessionId"] = json!("two");
        assert!(!follows_thread(&old, &row));
    }
}

#[test]
fn task_and_export_use_title_latest_activity_and_original_markdown_separately() {
    let mut row = json!({"title":"水面变化","project":"地图","lastUser":"再核对一下","status":"done",
        "lastAssistant":"## 水面变化汇总","summary":"工具已返回","history":[
            {"role":"assistant","text":"旧版"},
            {"role":"assistant","text":"## 水面变化汇总\n\n**1.2 km²**","md":{"text":"水面变化汇总\n\n1.2 km²"}},
            {"role":"user","text":"再核对一下"}]});
    assert_eq!(headline(&row), "水面变化");
    assert_eq!(latest_reply(&row), Some("## 水面变化汇总\n\n**1.2 km²**"));
    assert_eq!(task_summary(&row), "水面变化汇总");
    row["title"] = json!("");
    row["status"] = json!("running");
    assert_eq!(headline(&row), "地图");
    assert_eq!(task_summary(&row), "工具已返回");
    row["delivery"] = json!("pending");
    row["deliveryHint"] = json!("等待确认");
    assert_eq!(task_summary(&row), "等待确认");
}

#[test]
fn disconnected_desktop_composer_can_copy_but_cannot_send() {
    for (agent, relay) in [("Antigravity", "agyUnsupported"), ("ZCode", "")] {
        let online = desktop_row(agent);
        let mut offline = online.clone();
        offline["relay"] = json!(relay);
        offline["verified"] = json!(false);
        offline["readonly"] = json!(true);
        offline["canReply"] = json!(false);
        offline["canText"] = json!(false);
        offline["request"] = json!("disconnected");
        assert!(follows_thread(&online, &offline));
        assert!(local_composer(&offline));
        assert!(can_draft(&offline));
        assert!(!can_edit(&offline));
        assert!(submitted(&offline, "never send this").is_none());
    }
}

#[test]
fn show_the_reported_period_and_hide_expired_or_duplicate_labels() {
    let trial =
        json!({"agent":"ZCode","quota":0,"quotaLabel":"体验","expiresAt":1024,"costUsd":2.34});
    assert_eq!(period(&trial, false), "体验");
    assert_eq!(pill_value(&trial, 1023), "0%");
    assert_eq!(pill_value(&trial, 1024), "$2.34");
    let month = json!({"agent":"Antigravity","weeklyLabel":"每月","weekly":54});
    assert_eq!(pill_value(&month, 1023), "每月 54%");
    let same = json!({"agent":"Codex","project":"卫星","title":"开始处理","lastUser":"开始处理"});
    assert_ne!(headline(&same), "开始处理");
}

#[test]
fn prompts_require_a_live_owner_and_a_complete_approval() {
    let row = json!({"id":"a","request":"q1","status":"question","options":["重试"],"canSkip":true,"readonly":false});
    let mut snap = json!({"sessions":[row.clone()]});
    let none = json!({"sessions":[]});
    assert_eq!(new_prompt(&snap, &none), Some(target(&row)));
    assert!(new_prompt(&snap, &snap).is_none());
    assert_eq!(
        skip_request(&row),
        Some(json!({"op":"skip","id":"a","request":"q1"}))
    );
    snap["sessions"][0]["request"] = json!("q2");
    assert!(new_prompt(&snap, &json!({"sessions":[row.clone()]})).is_some());
    for (k, v) in [
        ("readonly", json!(true)),
        ("request", json!("")),
        ("id", json!("")),
        ("delivery", json!("pending")),
        ("status", json!("approval")),
    ] {
        let mut bad = row.clone();
        bad[k] = v;
        assert!(!actionable(&bad) && skip_request(&bad).is_none());
    }
    snap["sessions"][0]["canSkip"] = json!(false);
    assert!(skip_request(&snap["sessions"][0]).is_none());
    let approve = json!({"id":"b","request":"a1","status":"approval","detail":"允许执行 tests?","readonly":false});
    assert!(actionable(&approve));
    assert!(skip_request(&approve).is_none());
    let combined = json!({"sessions":[row.clone(),{"id":"r","readonly":true,"status":"question","request":"qr"},approve.clone()]});
    assert_eq!(
        next_prompt(&combined, &target(&row)),
        Some(target(&approve))
    );
    assert_eq!(
        next_prompt(&combined, &target(&approve)),
        Some(target(&row))
    );
    assert!(next_prompt(&snap, &target(&row)).is_none());
}

#[test]
fn question_choices_never_submit_a_hidden_draft() {
    let mut q = json!({"id":"a","request":"q","status":"question","readonly":false,"canText":true,
        "options":["重试","退出"],"optionDescriptions":["再试一次","保留现有文件"],
        "summary":"怎么处理？","detail":"怎么处理？\n• 重试　再试一次\n• 退出　保留现有文件"});
    assert_eq!(prompt_body(&q), "怎么处理？");
    assert_eq!(option_description(&q, 1), "保留现有文件");
    assert_eq!(answer_text(&q, Some(1), "草稿"), Some("退出"));
    assert!(answer_text(&q, Some(2), "草稿").is_none());
    assert_eq!(answer_text(&q, None, "草稿"), Some("草稿"));
    q["canText"] = false.into();
    assert!(answer_text(&q, None, "草稿").is_none());
    let long = "要先保留文件".repeat(60);
    q["optionDescriptions"][0] = json!(long);
    assert!(prompt_body(&q).contains(&long));
}

#[test]
fn handoff_is_a_capability_and_desktop_questions_use_the_original_request() {
    let mut a = json!({"agent":"Antigravity","status":"approval","detail":"执行本次命令","id":"a","request":"ag-original","readonly":false,"canSkip":true});
    // A legacy "skip" bit on a permission must never enable either action.
    assert!(skip_request(&a).is_none() && return_request(&a).is_none());
    a["canReturn"] = true.into();
    assert_eq!(
        return_request(&a),
        Some(json!({"op":"returnNative","id":"a","request":"ag-original"}))
    );
    assert!(skip_request(&a).is_none());
    for (field, value) in [
        ("canReturn", json!(false)),
        ("readonly", json!(true)),
        ("delivery", json!("pending")),
        ("request", json!("")),
        ("detail", json!("")),
    ] {
        let mut stale = a.clone();
        stale[field] = value;
        assert!(return_request(&stale).is_none());
    }
    let mut z = json!({"agent":"ZCode","relay":"interaction","status":"question","summary":"继续吗？","id":"z","request":"z-native","options":["继续","取消"],"canText":false,"readonly":false});
    assert!(actionable(&z));
    assert_eq!(
        submitted(&z, "继续"),
        Some(json!({"op":"send","id":"z","request":"z-native","text":"继续"}))
    );
    assert!(submitted(&z, "任意消息").is_none());
    z["canReturn"] = true.into();
    z["skipHint"] = json!("跳过会留空此题");
    assert!(!prompt_body(&z).contains("留空"));
    assert!(skip_request(&z).is_none());
    z["canSkip"] = true.into();
    assert!(prompt_body(&z).ends_with("\r\n跳过会留空此题"));
    assert_eq!(return_request(&z).unwrap()["op"], "returnNative");
    assert_eq!(skip_request(&z).unwrap()["op"], "skip");
    z["canText"] = true.into();
    assert!(submitted(&z, "先保存").is_some());
    z["readonly"] = true.into();
    assert!(submitted(&z, "继续").is_none());
    let c = json!({"status":"question","summary":"哪一个？","detail":"上下文\n\n哪一个？\n1. A  说明 1\n2. B  说明 2","options":["A","B"],"optionDescriptions":["说明 1","说明 2"]});
    assert_eq!(prompt_body(&c), "哪一个？\r\n上下文");
    let mut z = c;
    z["detail"] = json!("哪一个？\n可多选\nA  说明 1\nB  说明 2");
    assert_eq!(prompt_body(&z), "哪一个？\r\n可多选");
}

#[test]
fn prompt_queue_order_survives_same_second_updates_and_read_only_rows() {
    let a = json!({"id":"same","request":"a","status":"approval","readonly":false,
        "detail":"运行单元测试","updated":42,"queueOrder":3});
    let b = json!({"id":"same","request":"b","status":"question","readonly":false,
        "options":["稍后"],"updated":42,"queueOrder":4});
    let hint = json!({"id":"log","request":"hint","status":"approval","readonly":true,
        "detail":"只读","queueOrder":1});
    let mut snapshot = json!({"sessions":[hint, b, a]});
    let expected = vec![target(&a), target(&b)];
    for now in [42, 99] {
        snapshot["sessions"][2]["updated"] = now.into();
        assert_eq!(prompt_queue(&snapshot), expected);
        assert_eq!(new_prompt(&snapshot, &json!({})), Some(target(&a)));
        assert_eq!(first_pending(&snapshot), Some(target(&a)));
        assert_eq!(next_prompt(&snapshot, &target(&a)), Some(target(&b)));
        assert_eq!(next_prompt(&snapshot, &target(&b)), Some(target(&a)));
        for tab in [0, 1] {
            let rows = filtered(&snapshot, tab);
            assert_eq!(
                rows.iter().map(|r| target(r)).collect::<Vec<_>>(),
                vec![target(&a), target(&b), target(&hint)]
            );
        }
    }
    let prior = json!({"sessions":[a]});
    assert_eq!(new_prompt(&snapshot, &prior), Some(target(&b)));
    assert_eq!(new_prompt(&snapshot, &snapshot), None);
}

#[test]
fn decision_delay_tracks_visible_request_and_cannot_be_bypassed_by_a_stale_timer() {
    use std::time::{Duration, Instant};
    let a = target(&json!({"id":"same","request":"A"}));
    let b = target(&json!({"id":"same","request":"B"}));
    let start = Instant::now();
    let mut gate = PromptGate::default();
    assert!(!gate.ready(&a, start));
    gate.show(Some(&a), start);
    let last_tick = start + Duration::from_millis(359);
    assert!(!gate.ready(&a, last_tick));
    // Repainting, typing and countdown ticks must not restart the delay.
    gate.show(Some(&a), last_tick);
    let ready = start + Duration::from_millis(360);
    assert!(gate.ready(&a, ready));
    gate.show(Some(&b), ready);
    assert!(!gate.ready(&a, ready + PROMPT_DELAY));
    assert!(!gate.ready(&b, ready));
    assert!(!gate.ready(&b, ready + Duration::from_millis(359)));
    assert!(gate.ready(&b, ready + PROMPT_DELAY));
    gate.show(None, ready + PROMPT_DELAY);
    assert!(!gate.ready(&b, ready + PROMPT_DELAY));
    gate.show(Some(&b), ready + PROMPT_DELAY);
    assert!(!gate.ready(&b, ready + PROMPT_DELAY));
}

#[test]
fn native_approval_disclosure_preserves_target_and_complete_parameters() {
    let mut row = json!({"id":"a","request":"one","status":"approval","readonly":false,
        "cwd":"D:\\项目\\地图","summary":"请求编辑","approvalTarget":"编辑 · 地图.ts",
        "detail":format!("{{\n    \"内容\": \"{}\"\n}}", "参".repeat(4075))});
    let full = prompt_body(&row);
    assert!(full.contains("操作对象　编辑 · 地图.ts"));
    assert!(full.contains("工作目录　D:\\项目\\地图"));
    assert!(full.ends_with(&s(&row, "detail").replace('\n', "\r\n")));
    row["detail"] = json!("范围　仅允许本次执行\n目录　D:\\项目\\地图\n参数\n一\r\n二\u{0000}三");
    let codex = prompt_body(&row);
    assert_eq!(codex.matches("D:\\项目\\地图").count(), 1);
    assert!(codex.ends_with("参数\r\n一\r\n二␀三"));
    row["approvalTarget"] = json!(null);
    assert!(prompt_body(&row).contains("操作对象　请求编辑"));
}

#[test]
fn deadline_display_rounds_up_and_only_ticks_when_needed() {
    use std::time::Duration;
    let row = json!({"deadlineMs": 5001});
    assert_eq!(
        deadline_label(deadline_left(&json!({}), 4000)),
        "以原端为准"
    );
    assert_eq!(deadline_label(deadline_left(&row, 4000)), "剩余 2 秒");
    assert_eq!(deadline_label(deadline_left(&row, 4001)), "剩余 1 秒");
    assert_eq!(deadline_label(deadline_left(&row, 5000)), "剩余 1 秒");
    assert_eq!(deadline_label(deadline_left(&row, 5001)), "已到期");
    assert_eq!(deadline_label(deadline_left(&row, 9999)), "已到期");
    assert_eq!(prompt_tick(PROMPT_DELAY, Some(9000)), Some(360));
    assert_eq!(prompt_tick(PROMPT_DELAY, Some(1095)), Some(95));
    assert_eq!(prompt_tick(Duration::ZERO, Some(9000)), Some(1000));
    assert_eq!(prompt_tick(Duration::ZERO, Some(1)), Some(10));
    assert_eq!(prompt_tick(Duration::ZERO, Some(0)), None);
    assert_eq!(prompt_tick(PROMPT_DELAY, Some(0)), None);
    assert_eq!(prompt_tick(Duration::ZERO, None), None);
}
