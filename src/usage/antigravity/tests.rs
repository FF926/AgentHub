use super::*;

fn report(buckets: Value) -> Value {
    json!({"status":"SUCCESS", "num_turns":0, "command":{"name":"usage", "data":{"groups":[{"name":"Gemini Models","buckets":buckets}]}}})
}

#[test]
fn select_cli_subcommand_only_if_supported() {
    for old in ["", "1.5.2", "1.5.21", "Electron 1", "1.5.22-beta"] {
        assert!(!standalone(old.as_bytes()));
    }
    for new in ["1.5.22\n", "agy v1.6.0", "2.0.0"] {
        assert!(standalone(new.as_bytes()));
    }
}

#[test]
fn preserves_distinct_model_limits_without_a_generic_gemini_group() {
    let data = report(json!([
        {"id":"gemini-argon-weekly","remaining_fraction":0.27},
        {"id":"gemini-carbon-5h","remaining_fraction":0.83},
        {"id":"gemini-carbon-weekly","remaining_fraction":0.79},
        {"id":"3p_5h","remaining_fraction":0.24},
        {"id":"3p-weekly","remaining_fraction":0.0}
    ]));
    let row = gemini_buckets(&data, 1000).unwrap();
    assert_eq!(row["quota"], 83);
    assert_eq!(row["weekly"], 79);
    assert_eq!(row["source"], "Carbon · agy");
    assert_eq!(
        row["usageDetail"],
        "Argon · 本周 27%\nClaude/GPT · 5 小时 24% · 本周 0%"
    );
    let data = report(json!([
        {"id":"gemini-carbon-5h","remaining_fraction":0.94},
        {"id":"gemini-argon-weekly","remaining_fraction":0.26}
    ]));
    let row = gemini_buckets(&data, 1000).unwrap();
    assert_eq!(row["quota"], 94);
    assert!(row["weekly"].is_null());
    assert_eq!(row["usageDetail"], "Argon · 本周 26%");
}

#[test]
fn other_periods_and_regional_offsets_are_not_five_hour_limits() {
    let data = report(json!([
        {"id":"gemini-day","window":"daily","remaining_fraction":0.268,"reset_time":"1970-01-02T08:30:00+08:00"},
        {"id":"gemini-month","window":"monthly","remaining_fraction":1,"reset_time":"1970-01-02T02:30:00-01:30"}
    ]));
    let row = gemini_buckets(&data, 1000).unwrap();
    assert_eq!(row["quota"], 26);
    assert_eq!(row["quotaLabel"], "每日");
    assert_eq!(row["weeklyLabel"], "每月");
    assert_eq!(row["resetAt"], 88_200);
    assert_eq!(row["weeklyResetAt"], 100_800);
    assert!(buckets::stamp(&json!("1970-01-02T02:30:00-24:30")).is_none());
}

#[test]
fn disabled_amount_invalid_and_expired_windows_are_not_remaining_percentages() {
    let data = report(json!([
        {"id":"gemini-weekly","remaining_fraction":0.09,"disabled":true},
        {"id":"gemini-5h","remaining_amount":150},
        {"id":"gemini-carbon-5h","remaining_fraction":1.1},
        {"id":"gemini-argon-5h","remaining_fraction":0.44,"reset_time":998}
    ]));
    assert!(gemini_buckets(&data, 1000).is_err());
    let ambiguous = report(json!([
        {"id":"gemini-5h","remaining_fraction":0.8},
        {"id":"gemini-5h","remaining_fraction":0.7}
    ]));
    assert!(gemini_buckets(&ambiguous, 1000).is_err());
}

#[test]
fn private_fields_never_reach_status_report_and_cached_samples_age() {
    let value = json!({"email":"private@example.com", "cwd":"/private", "transcript_path":"private.jsonl",
       "quota":{"gemini-5h":{"remaining_fraction":0.63,"reset_in_seconds":30, "extra":"private"},
                "gemini-weekly":{"remaining_fraction":0.921},
                "private":{"remaining_fraction":0.12}}});
    let sample = Sample::status(&value, 1000).unwrap();
    let safe = sample.encode(1000);
    assert_eq!(
        safe,
        json!({"at":1000,"pools":{"Gemini":{"5 小时":[63,1030],"本周":[92,0]}}})
    );
    let kept = Sample::decode(&safe).unwrap();
    let row = kept.render(1000, 1030, FRESH, "状态行").unwrap();
    assert!(row["quota"].is_null());
    assert_eq!(row["weekly"], 92);
    assert_eq!(row["weeklyAt"], 1000);
    assert!(kept.render(1000, 1000 + FRESH, FRESH, "状态行").is_err());
    assert!(kept.render(1000, 900, FRESH, "状态行").is_err());
}

#[test]
fn hud_reports_require_one_account_and_an_explicit_quota_key() {
    let mut memo = json!({"at":"1970-01-01T00:16:40+00:00","quotas":[
        {"accountId":"a","vendor":"antigravity","windowKey":"antigravity:gemini-5h","usedPercent":11},
        {"accountId":"a","vendor":"antigravity","windowKey":"antigravity:gemini-weekly","usedPercent":37.5}
    ]});
    let at = buckets::stamp(&memo["at"]).unwrap();
    let row = Sample::hud(&memo, at)
        .unwrap()
        .render(at, 1050, FRESH, "Agent HUD 缓存")
        .unwrap();
    assert_eq!(row["quota"], 89);
    assert_eq!(row["weekly"], 62);
    assert_eq!(row["quotaAt"], 1000);
    memo["quotas"][1]["accountId"] = json!("b");
    assert!(Sample::hud(&memo, at).is_none());
}

#[test]
fn status_reports_are_throttled_and_replaced_without_partial_writes() {
    let root = std::env::temp_dir().join(format!("agenthub-status-test-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let save = |at: u64| {
        store(
            root.clone(),
            &json!({"at":at,"pools":{"Gemini":{"5 小时":[60,1800]}}}),
        )
        .unwrap()
    };
    assert!(save(1000));
    assert!(!save(1000));
    assert!(!save(1059));
    assert!(save(1060));
    assert_eq!(read(&root.join(LOCAL)).unwrap()["at"], 1060);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn cli_accepts_case_variants_and_nested_fraction_but_not_counts() {
    let data = report(json!([
        {"bucket_id":"gemini-5h","remaining":{"remainingFraction":0.6},"resetTime":"1970-01-02T00:00:00Z"},
        {"bucketId":"gemini-weekly","remaining":{"case":"remainingFraction","value":0.51}},
        {"bucketId":"3p-weekly","remaining":{"case":"remainingAmount","value":1}}
    ]));
    let row = gemini_buckets(&data, 1000).unwrap();
    assert_eq!(row["quota"], 60);
    assert_eq!(row["resetAt"], 86400);
    assert_eq!(row["weekly"], 51);
    assert_eq!(row["usageDetail"], "");
}

#[test]
fn magpie_uses_pool_windows_only_and_rejects_ambiguous_or_stale_samples() {
    let cards = json!([{"provider":"agy-cli","asOf":"1970-01-01T00:16:40Z","windows":[
        {"pool":"Gemini","name":"Gemini 4","model":"gemini-4","used":80},
        {"pool":"Gemini","name":"5 hours","aside":true,"used":22.5},
        {"pool":"Gemini","name":"7 days","aside":true,"used":37},
        {"pool":"Claude & GPT","name":"7 days","aside":true,"used":100}
    ]}]);
    let row = magpie(&cards, 1050).unwrap();
    assert_eq!(row["quota"], 77);
    assert_eq!(row["weekly"], 63);
    assert_eq!(row["source"], "Gemini · Magpie 缓存");
    assert_eq!(row["usageDetail"], "Claude/GPT · 本周 0%");
    assert!(magpie(&json!([cards[0], cards[0]]), 1050).is_none());
    assert!(magpie(&cards, 1900).is_none());
}
