use super::*;

const NOW: u64 = 1_800_000_000;
fn entry(plan: Value) -> Value {
    json!({"cachedAt":NOW*1000,"snapshot":{"generatedAt":NOW*1000,"authenticated":true,"quota":plan}})
}

#[test]
fn desktop_reads_coding_only_inverts_used_and_ignores_tools() {
    let row = entry(json!({"level":"pro","limits":[
        {"type":"TIME_LIMIT","unit":5,"number":1,"percentage":95},
        {"type":"TOKENS_LIMIT","unit":6,"percentage":17},
        {"type":"TOKENS_LIMIT","unit":3,"number":4,"percentage":99},
        {"type":"TOKENS_LIMIT","unit":3,"number":5,"percentage":24.3,"nextResetTime":(NOW+30)*1000}]}));
    let v = desktop(std::slice::from_ref(&row), NOW).unwrap();
    assert_eq!(v["quota"], 75);
    assert_eq!(v["weekly"], 83);
    assert_eq!(v["resetAt"], NOW + 30);
    assert_eq!(v["expiresAt"], NOW + 600);
    assert!(desktop(std::slice::from_ref(&row), NOW + 33).unwrap()["quota"].is_null());
    assert!(desktop(std::slice::from_ref(&row), NOW + 600).is_err());
    assert!(desktop(std::slice::from_ref(&row), NOW - 1).is_err());
    assert_eq!(desktop(&[row.clone(), row], NOW), Err(MULTI));
}
#[test]
fn desktop_never_shows_stale_or_missing_allowances() {
    let mut e =
        entry(json!({"limits":[{"type":"TOKENS_LIMIT","unit":3,"number":5,"percentage":100}]}));
    assert_eq!(desktop(&[e.clone()], NOW).unwrap()["quota"], 0);
    e["snapshot"]["unavailableReason"] = json!("no_plan");
    assert!(desktop(&[e.clone()], NOW).is_err());
    e["snapshot"]["unavailableReason"] = Value::Null;
    e["snapshot"]["authenticated"] = json!(false);
    assert!(desktop(&[e], NOW).is_err());
    assert!(desktop(
        &[entry(
            json!({"limits":[{"type":"TIME_LIMIT","unit":5,"number":1,"percentage":95}]})
        )],
        NOW
    )
    .is_err());
}

#[test]
fn start_plan_keeps_models_separate_and_counts_only_active_periods() {
    let row = entry(json!({"level":"Start","limits":[
        {"number":500,"remaining":0,"periodEnd":NOW*1000},
        {"number":150,"remaining":150,"periodStart":(NOW+20)*1000},
        {"number":100,"remaining":90,"meter":"tools"},
        {"number":1000,"remaining":200,"meter":"model_usage","percentage":0.2,"nextResetTime":(NOW+20)*1000,"usageDetails":[{"modelCode":"GLM-5.3"}]},
        {"number":50,"remaining":45,"usageDetails":[{"modelCode":"GLM-Flash"}]}]}));
    let value = desktop(&[row], NOW).unwrap();
    assert_eq!(value["quota"], 20);
    assert_eq!(value["weekly"], 90);
    assert_eq!(value["quotaLabel"], "赠送 1");
    assert_eq!(value["weeklyLabel"], "赠送 2");
    assert_eq!(value["expiresAt"], NOW + 20);
    assert_eq!(
        value["usageDetail"],
        "GLM-5.3  剩余 200 / 1000 · 已用 80% · 剩余 20%\nGLM-Flash  剩余 45 / 50 · 已用 10% · 剩余 90%"
    );
    assert!(value["balanceUsd"].is_null());
}

#[test]
fn magpie_accepts_zcode_plugin_only_and_rejects_unread_cards() {
    let mut card = json!({"provider":"zcode","user":"alice","windows":[
        {"name":"5 hours","used":13.9,"resetsAt":"2027-01-15T18:00:00+08:00"},
        {"name":"MCP · Month","used":60,"aside":true},
        {"name":"Weekly","used":23},
        {"name":"Gift plans to claim in the ZCode app","used":0,"text":true}]});
    let v = cards(&json!([card]), NOW, false).unwrap();
    assert_eq!(v["quota"], 86);
    assert_eq!(v["weekly"], 77);
    assert_eq!(v["resetAt"], NOW + 7200);
    assert!(!v.to_string().contains("alice"));
    assert!(cards(&json!([card]), NOW, true).is_err());
    card["asOf"] = json!("2027-01-15T16:00:00.123456+08:00");
    card["provider"] = json!("zcode-plugin");
    assert_eq!(
        cards(&json!([card]), NOW + 1, true).unwrap()["quotaAt"],
        NOW
    );
    assert!(cards(&json!([card]), NOW + 600, true).is_err());
    assert_eq!(cards(&json!([card, card]), NOW, true), Err(MULTI));
    card["provider"] = json!("not-zcode");
    assert!(cards(&json!([card]), NOW, false).is_err());
}

#[test]
fn gift_window_counts_are_not_dollars_and_unread_is_not_hundred_percent() {
    let v = cards(
        &json!([{"provider":"zcode","windows":[
        {"name":"Weekly","used":0,"notReadSince":"2027-01-15T00:00:00Z"},
        {"name":"5h","used":0,"unlimited":true},
        {"name":"GLM-5.3 · Start Plan","used":30,"amount":300,"limit":1000}]}]),
        NOW,
        false,
    )
    .unwrap();
    assert_eq!(v["quota"], 70);
    assert_eq!(v["quotaLabel"], "体验");
    assert_eq!(v["usageDetail"], "GLM-5.3  剩余 700 / 1000 · 已用 30% · 剩余 70%");
    assert!(v["balanceUsd"].is_null() && v["weekly"].is_null());
}

#[test]
fn credit_limit_is_equivalent_only_for_the_same_period_and_raw_reading() {
    let limit =
        json!({"type":"CREDIT_LIMIT","unit":3,"number":5,"percentage":18.1,"nextResetTime":NOW+50});
    let mut other = limit.clone();
    other["type"] = json!("TOKENS_LIMIT");
    let mut e = entry(json!({"limits":[limit,other,
        {"type":"CREDIT_LIMIT","unit":6,"percentage":100}]}));
    let result = desktop(std::slice::from_ref(&e), NOW).unwrap();
    assert_eq!(result["quota"], 81);
    assert_eq!(result["weekly"], 0);
    e["snapshot"]["quota"]["limits"][1]["percentage"] = json!(18.2);
    assert_eq!(desktop(std::slice::from_ref(&e), NOW), Err(CONFLICT));
    e["snapshot"]["quota"]["limits"][1]["percentage"] = json!(18.1);
    e["snapshot"]["quota"]["limits"][1]["nextResetTime"] = json!(NOW + 55);
    assert_eq!(desktop(&[e], NOW), Err(CONFLICT));
}

#[test]
fn only_team_plans_may_omit_the_five_hour_count() {
    let mut e = entry(json!({"limits":[
        {"type":"CREDIT_LIMIT","unit":3,"percentage":18},
        {"type":"CREDIT_LIMIT","unit":3,"number":3,"percentage":50},
        {"type":"CREDIT_LIMIT","unit":6,"number":2,"percentage":36},
        {"type":"CREDIT_LIMIT","unit":6,"number":"1","percentage":58},
        {"type":"CREDIT_LIMIT","unit":6,"percentage":81,"nextResetTime":"bad"},
        {"type":"CREDIT_LIMIT","unit":6,"percentage":81,"nextResetTime":NOW}]}));
    assert!(desktop(std::slice::from_ref(&e), NOW).is_err());
    e["snapshot"]["context"] = json!({"scope":"team"});
    let row = desktop(&[e], NOW).unwrap();
    assert_eq!(row["quota"], 82);
    assert!(row["weekly"].is_null());
}

fn mcp_only() -> Value {
    let mut e = entry(Value::Null);
    e["snapshot"]["context"] =
        json!({"scope":"team","organizationId":"secret-team","projectId":"secret-project"});
    e["snapshot"]["mcpQuota"] = json!({
        "scope":{"targetType":"TEAM","organizationId":"secret-team","projectId":"secret-project"},
        "aggregate":{"type":"MCP_USAGE_LIMIT","usage":3,"currentValue":3,"remaining":17,
        "percentage":15,"nextResetTime":(NOW+30)*1000}
    });
    e
}

#[test]
fn mcp_remaining_is_an_independent_count_and_never_a_model_limit() {
    let mut e = mcp_only();
    let got = desktop(std::slice::from_ref(&e), NOW).unwrap();
    assert!(got["quota"].is_null() && got["weekly"].is_null());
    assert_eq!(got["detailAt"], NOW);
    assert_eq!(got["detailExpiresAt"], NOW + 30);
    assert_eq!(got["usageDetail"], "MCP 服务端剩余 17 次");
    assert!(!got.to_string().contains("secret"));
    assert!(desktop(std::slice::from_ref(&e), NOW + 30).is_err());
    e["snapshot"]["quota"] = json!({"limits":[
        {"type":"TIME_LIMIT","unit":5,"number":1,"remaining":0},
        {"type":"CREDIT_LIMIT","unit":3,"number":5,"percentage":18} ]});
    let got = desktop(std::slice::from_ref(&e), NOW).unwrap();
    assert_eq!(
        got["usageDetail"],
        "MCP 月度剩余 0 次\nMCP 服务端剩余 17 次"
    );
    assert_eq!(got["expiresAt"], NOW + TTL);
    assert_eq!(got["quota"], 82);
    let after_reset = desktop(&[e], NOW + 31).unwrap();
    assert_eq!(after_reset["usageDetail"], "MCP 月度剩余 0 次");
    assert_eq!(after_reset["quota"], 82);
}

#[test]
fn mcp_ignores_foreign_or_incomplete_buckets() {
    for path in [
        "/context/projectId",
        "/context/organizationId",
        "/context/scope",
        "/mcpQuota/scope/targetType",
        "/mcpQuota/aggregate/type",
        "/mcpQuota/aggregate/remaining",
        "/mcpQuota/aggregate/nextResetTime",
    ] {
        let mut e = mcp_only();
        *e["snapshot"].pointer_mut(path).unwrap() = json!("invalid");
        assert!(desktop(&[e], NOW).is_err(), "{path}");
    }
    let mut e = mcp_only();
    e["snapshot"]["context"] = json!({"scope":"personal"});
    e["snapshot"]["mcpQuota"]["scope"] = json!({"targetType":"PERSONAL"});
    e["snapshot"]["mcpQuota"]["aggregate"]["remaining"] = json!(0);
    assert_eq!(
        desktop(&[e], NOW).unwrap()["usageDetail"],
        "MCP 服务端剩余 0 次"
    );
}

#[test]
fn unavailable_errors_are_specific_safe_and_do_not_mask_valid_snapshots() {
    let mut bad = mcp_only();
    for (reason, hint) in [
        ("not_authenticated", "登录"),
        ("no_plan", "没有有效套餐"),
        ("not_configured", "配置套餐"),
        ("private-error", "暂未返回"),
    ] {
        bad["snapshot"]["unavailableReason"] = json!(reason);
        let msg = desktop(std::slice::from_ref(&bad), NOW).unwrap_err();
        assert!(msg.contains(hint) && !msg.contains("private"));
    }
    assert_eq!(desktop(std::slice::from_ref(&bad), NOW + TTL), Err(STALE));
    assert_eq!(desktop(&[], NOW), Err(MISSING));
    assert!(desktop(&[bad, mcp_only()], NOW).is_ok());
}

#[test]
fn magpie_tool_counts_are_exact_and_uncapped_asides_never_fill_the_ring() {
    let mut card = json!({"provider":"zcode","windows":[
        {"name":"MCP · Month","used":25,"amount":4,"limit":16,"aside":true},
        {"name":"5 hours","used":0,"aside":true},
        {"name":"Weekly","used":0,"aside":true}]});
    let got = cards(&json!([card]), NOW, false).unwrap();
    assert_eq!(got["usageDetail"], "MCP 月度剩余 12 次");
    assert!(got["quota"].is_null() && got["weekly"].is_null());
    card["windows"][0]["amount"] = json!(17);
    assert!(cards(&json!([card]), NOW, false).is_err());
}
