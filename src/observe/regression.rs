//! Regressions for observing an external desktop Codex in its original project.
use super::*;
use serde_json::json;

const THREAD: &str = "01a0fdc1-6ed0-7cf0-a598-909c75581085";
const SEGMENT: &str = "01a10216-a179-7500-b703-d6808442b07f";
const TURN: &str = "01a27972-f160-7f81-9384-8f555f7038fd";

#[test]
fn codex_segment_uses_original_id_and_turn_after_large_header() {
    let project = std::env::temp_dir();
    for size in [MAX_LINE + 10, TAIL as usize + 2000] {
        let path = project.join(format!(
            "rollout-test-{}-{size}-{THREAD}_{SEGMENT}.jsonl",
            std::process::id()
        ));
        let meta = json!({"type":"session_meta","payload":{"id":THREAD.to_ascii_uppercase(),"cwd":project,"base_instructions":"x".repeat(size)}});
        let start = json!({"type":"event_msg","payload":{"type":"task_started","turn_id":TURN}});
        let user = json!({"type":"event_msg","payload":{"type":"item_completed","thread_id":THREAD,"turn_id":TURN,"item":{"type":"UserMessage","content":[{"type":"text","text":"检查项目"}]}}});
        let tool = json!({"type":"response_item","payload":{"type":"function_call_output","output":"private output"}});
        fs::write(
            &path,
            format!("\u{feff}{meta}\r\n{start}\r\n{user}\r\n{tool}\r\n"),
        )
        .unwrap();
        let mut cursor = Cursor::default();
        let result = cursor.refresh(&path, Source::Codex);
        fs::remove_file(&path).unwrap();
        result.unwrap();
        let mut reader = Reader::default();
        reader.files.insert(path, (Source::Codex, cursor));
        let mut rows = vec![];
        reader.emit(seconds(SystemTime::now()), |_, v| rows.push(v));
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(r["sessionId"], THREAD);
        assert_eq!(r["turnId"], TURN);
        assert_eq!(r["lastUser"], "检查项目");
        assert_eq!(r["status"], "running");
        assert_eq!(r["summary"], "已收到工具结果");
        assert_eq!(r["identityHint"], "");
        assert!(!r.to_string().contains("private output"));
    }
}

fn feed(record: &mut Record, v: Value, at: u64) {
    record.line(Source::Codex, v.to_string().as_bytes(), at, false);
}

#[test]
fn compact_only_is_silent_and_does_not_replace_the_answer_or_following_turn() {
    let mut r = Record::default();
    let row = |r: &Record| r.snapshot(Source::Codex, 1020).unwrap().1;
    let start = json!({"type":"event_msg","payload":{"type":"task_started","turn_id":TURN}});
    let compact = json!({"type":"response_item","metadata":{"compaction_output":true},
        "payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"## Active task\ninternal"}]}});
    let end = json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":TURN,"last_agent_message":null}});
    feed(
        &mut r,
        json!({"type":"session_meta","payload":{"id":THREAD}}),
        1000,
    );
    feed(
        &mut r,
        json!({"type":"event_msg","payload":{"type":"agent_message","message":"更新完成"}}),
        1001,
    );
    feed(&mut r, start.clone(), 1002);
    feed(&mut r, compact.clone(), 1003);
    assert_eq!(row(&r)["maintenance"], true);
    assert!(!row(&r).to_string().contains("internal"));
    feed(
        &mut r,
        json!({"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":42}}}}),
        1004,
    );
    feed(&mut r, end.clone(), 1005);
    let previous = row(&r);
    assert_eq!(previous["maintenance"], true);
    assert_eq!(previous["tokens"], 42);
    assert_eq!(previous["lastAssistant"], "更新完成");
    assert_eq!(previous["turnId"], TURN);
    for before in [true, false] {
        feed(&mut r, start.clone(), 1006);
        if before {
            feed(&mut r, compact.clone(), 1007);
        }
        feed(
            &mut r,
            json!({"type":"event_msg","payload":{"type":"user_message","message":"Active task 是什么意思？"}}),
            1008,
        );
        feed(&mut r, compact.clone(), 1009);
        assert_eq!(row(&r)["maintenance"], false);
        feed(
            &mut r,
            json!({"type":"event_msg","payload":{"type":"agent_message","message":"## Active task\n当前任务"}}),
            1010,
        );
        feed(&mut r, end.clone(), 1011);
        let next = row(&r);
        assert_eq!(next["maintenance"], false);
        assert_eq!(next["status"], "done");
        assert_eq!(next["lastUser"], "Active task 是什么意思？");
        assert_eq!(next["lastAssistant"], "## Active task\n当前任务");
    }
}

#[test]
fn late_completion_and_error_cannot_release_the_wrong_turn() {
    let mut r = Record::default();
    feed(
        &mut r,
        json!({"type":"session_meta","payload":{"session_id":THREAD,"cwd":std::env::temp_dir()}}),
        1000,
    );
    feed(
        &mut r,
        json!({"type":"event_msg","payload":{"type":"task_started","turn_id":TURN}}),
        1001,
    );
    feed(
        &mut r,
        json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":SEGMENT}}),
        1002,
    );
    let (id, v) = r.snapshot(Source::Codex, 1003).unwrap();
    assert_eq!(id, format!("codex:{THREAD}"));
    assert_eq!(v["turnId"], TURN);
    assert_eq!(v["status"], "running");
    feed(
        &mut r,
        json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":TURN,"error":"private error"}}),
        1004,
    );
    let (_, v) = r.snapshot(Source::Codex, 1005).unwrap();
    assert_eq!(v["status"], "error");
    assert!(!v.to_string().contains("private error"));
}

#[test]
fn joins_live_windows_only_for_segments_of_same_account() {
    for (account, short) in [("account1", 80), ("account2", -1)] {
        let mut reader = Reader::default();
        for (suffix, account, at, period) in [
            (String::new(), "account1", 2000, 300),
            (format!("_{SEGMENT}"), account, 2100, 10080),
        ] {
            let mut c = Cursor::default();
            let path = PathBuf::from(format!(
                "rollout-2026-12-15T10-00-00-{THREAD}{suffix}.jsonl"
            ));
            feed(
                &mut c.record,
                json!({"type":"session_meta","payload":{"id":THREAD,"cwd":std::env::temp_dir(),"creator_account_id":account}}),
                at,
            );
            feed(
                &mut c.record,
                json!({"type":"event_msg","payload":{"type":"task_started","turn_id":TURN}}),
                at,
            );
            feed(
                &mut c.record,
                json!({"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"window_minutes":period,"used_percent":20,"resets_at":at+150}}}}),
                at,
            );
            reader.files.insert(path, (Source::Codex, c));
        }
        let mut rows = vec![];
        reader.emit(2110, |_, v| rows.push(v));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["weekly"], 80);
        assert_eq!(rows[0]["quota"], short);
        if short > 0 {
            reader.emit(2160, |_, v| rows.push(v));
            assert_eq!(rows[1]["weekly"], 80);
            assert_eq!(rows[1]["quota"], -1);
        }
    }
}

#[test]
fn codex_segment_title_does_not_change_on_follow_up_or_account_switch() {
    for (account, expected) in [("author", "最初的问题"), ("other", "继续")] {
        let mut reader = Reader::default();
        for (suffix, name, account, at) in [
            (String::new(), "最初的问题", "author", 1000),
            (format!("_{SEGMENT}"), "继续", account, 1100),
        ] {
            let mut c = Cursor::default();
            let path = PathBuf::from(format!(
                "rollout-2026-12-15T10-00-00-{THREAD}{suffix}.jsonl"
            ));
            feed(
                &mut c.record,
                json!({"type":"session_meta","payload":{"id":THREAD,"creator_account_id":account,"cwd":std::env::temp_dir()}}),
                at,
            );
            feed(
                &mut c.record,
                json!({"type":"event_msg","payload":{"type":"user_message","message":name}}),
                at,
            );
            reader.files.insert(path, (Source::Codex, c));
        }
        let mut rows = vec![];
        reader.emit(1100, |_, v| rows.push(v));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["title"], expected);
        assert_eq!(rows[0]["lastUser"], "继续");
    }
}
