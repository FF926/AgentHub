use super::*;
use serde_json::json;
use std::{fs::OpenOptions, io::Write};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("agenthub-obs-{}-{ns}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn feed(record: &mut Record, source: Source, lines: &[Value]) {
    for line in lines {
        record.line(source, line.to_string().as_bytes(), 2000000000, false);
    }
}
fn header(id: &str) -> Value {
    json!({"type":"session_meta","payload":{"id":id,"cwd":"C:\\work\\测试地图","base_instructions":"private prompt"}})
}
fn codex_event(kind: &str) -> Value {
    json!({"type":"event_msg","payload":{"type":kind}})
}
fn codex_log(id: &str, event: &str) -> String {
    format!("{}\n{}\n", header(id), codex_event(event))
}

#[test]
fn delegated_codex_sources_and_later_segments_never_create_cards() {
    for marker in [
        json!({"thread_source":"subagent"}),
        json!({"source":{"subagent":"review"}}),
        json!({"source":{"subagent":{"thread_spawn":{"parent_thread_id":"root","depth":1}}}}),
        json!({"parent_thread_id":"root"}),
        json!({"agent_nickname":"worker"}),
        json!({"agent_path":"/root/research"}),
    ] {
        let mut record = Record::default();
        let mut meta = header("child");
        meta["payload"]
            .as_object_mut()
            .unwrap()
            .extend(marker.as_object().unwrap().clone());
        feed(
            &mut record,
            Source::Codex,
            &[meta, codex_event("task_started")],
        );
        assert!(record.snapshot(Source::Codex, 0).is_none());
        let mut reader = Reader::default();
        reader.files.insert(
            "older".into(),
            (
                Source::Codex,
                Cursor {
                    record,
                    ..Cursor::default()
                },
            ),
        );
        let mut newer = Cursor::default();
        feed(
            &mut newer.record,
            Source::Codex,
            &[header("child"), codex_event("task_complete")],
        );
        reader.files.insert("newer".into(), (Source::Codex, newer));
        reader.emit(0, |_, _| panic!("child segment published"));
    }
    let mut visible = Record::default();
    feed(
        &mut visible,
        Source::Codex,
        &[
            json!({"type":"session_meta","payload":{"id":"fork","forked_from_id":"root","thread_source":"user","agent_path":"/root"}}),
            json!({"type":"session_meta","payload":{"id":"inherited","parent_thread_id":"root"}}),
            codex_event("task_started"),
        ],
    );
    assert_eq!(visible.snapshot(Source::Codex, 0).unwrap().0, "codex:fork");
}

#[test]
fn claude_subagents_do_not_replace_a_shared_root_preview() {
    let mut record = Record::default();
    let root = json!({"sessionId":"main","agent_type":"named","type":"user","message":{"content":"primary"}});
    feed(&mut record, Source::Claude, &[root]);
    for key in ["agentId", "agent_id"] {
        let mut child = json!({"sessionId":"main","type":"user","message":{"content":"child"}});
        child[key] = json!("agent-1");
        assert!(preview::visible(Source::Claude, &child).is_none());
        feed(&mut record, Source::Claude, &[child]);
    }
    assert_eq!(
        record.snapshot(Source::Claude, 0).unwrap().1["lastUser"],
        "primary"
    );
}

#[test]
fn codex_cumulative_usage_plans_and_recent_quota() {
    let mut r = Record::default();
    let counter = json!({"type":"event_msg","timestamp":"2024-02-29T00:00:00.001Z","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":40,"cached_input_tokens":20,"output_tokens":30,"reasoning_output_tokens":10}},"rate_limits":{"primary":{"window_minutes":300,"used_percent":25,"resets_at":1709164850}}}});
    feed(
        &mut r,
        Source::Codex,
        &[
            header("A"),
            codex_event("task_started"),
            json!({"type":"response_item","payload":{"type":"function_call","name":"update_plan","arguments":json!({"plan":[{"status":"completed","step":"private prompt"},{"status":"pending"}]}).to_string()}}),
            counter.clone(),
            counter,
            json!({"timestamp":"2024-02-29T00:00:00Z","type":"event_msg","payload":{"type":"task_complete","last_agent_message":"private prompt"}}),
        ],
    );
    let (key, row) = r.snapshot(Source::Codex, 1709164810).unwrap();
    assert_eq!(key, "codex:A");
    assert_eq!(row["status"], "done");
    assert_eq!(row["quota"], 75);
    assert_eq!(row["tokens"], 70);
    assert_eq!(row["step"], 1);
    assert_eq!(row["total"], 2);
    assert_eq!(row["updated"], 1709164800);
    assert_eq!(row["project"], "测试地图");
    assert!(!row.to_string().contains("private prompt"));
    assert_eq!(
        r.snapshot(Source::Codex, 1709164850).unwrap().1["quota"],
        -1
    );
    feed(&mut r, Source::Codex, &[codex_event("task_started")]);
    let row = r.snapshot(Source::Codex, 2000000301).unwrap().1;
    assert_eq!(row["total"], 0);
    assert_eq!(row["status"], "running");
    let old = r.snapshot(Source::Codex, 2000086401).unwrap().1;
    assert_eq!(old["status"], "stale");
}

#[test]
fn claude_uses_per_message_maxima_and_excludes_copies() {
    let mut r = Record::default();
    let mut v = json!({"type":"assistant","sessionId":"b1","cwd":"/workspace/地图","message":{"id":"msg_1","content":[{"type":"tool_use","name":"Bash","input":{"command":"private prompt"}}],"usage":{"input_tokens":80,"output_tokens":10,"cache_creation_input_tokens":5,"cache_read_input_tokens":8}}});
    feed(&mut r, Source::Claude, &[v.clone(), v.clone()]);
    v["message"]["usage"]["output_tokens"] = json!(13);
    v["message"]["usage"]["input_tokens"] = json!(0);
    v["message"]["stop_reason"] = json!("end_turn");
    feed(&mut r, Source::Claude, &[v.clone()]);
    v["message"]["id"] = json!("other");
    v["isSidechain"] = json!(true);
    feed(
        &mut r,
        Source::Claude,
        &[
            v,
            json!({"type":"api-request-blob","sessionId":"b1","cwd":"private prompt"}),
        ],
    );
    let (key, row) = r.snapshot(Source::Claude, 2000000001).unwrap();
    assert_eq!(key, "claude:b1");
    assert_eq!(row["tokens"], 106);
    assert_eq!(row["status"], "done");
    assert_eq!(row["project"], "地图");
    assert!(!row.to_string().contains("private prompt"));
}

#[test]
fn claude_dedup_window_stays_bounded() {
    let mut r = Record::default();
    for i in 0..500 {
        feed(
            &mut r,
            Source::Claude,
            &[
                json!({"type":"assistant","sessionId":"b1","message":{"id":i.to_string(),"usage":{"input_tokens":1}}}),
            ],
        );
    }
    let row = r.snapshot(Source::Claude, 2000000001).unwrap().1;
    assert_eq!(row["tokens"], 256);
    assert!(row["detail"].as_str().unwrap().contains("节选"));
}

#[test]
fn partial_write_rotation_and_truncation() {
    let t = Temp::new();
    let p = t.0.join("rollout-demo.jsonl");
    let mut c = Cursor::default();
    let log = codex_log("A", "task_started");
    let partial = format!(
        "{}\n",
        json!({"type":"event_msg","payload":{"type":"task_complete","text":"地图"}})
    );
    let split = partial.find('地').unwrap() + 1;
    fs::write(&p, [log.as_bytes(), &partial.as_bytes()[..split]].concat()).unwrap();
    c.refresh(&p, Source::Codex).unwrap();
    assert_eq!(c.offset, log.len() as u64);
    assert_eq!(
        c.record.snapshot(Source::Codex, 0).unwrap().1["status"],
        "running"
    );
    OpenOptions::new()
        .append(true)
        .open(&p)
        .unwrap()
        .write_all(&partial.as_bytes()[split..])
        .unwrap();
    c.refresh(&p, Source::Codex).unwrap();
    assert_eq!(
        c.record.snapshot(Source::Codex, 0).unwrap().1["status"],
        "done"
    );
    let rotated = format!("{}{}\n", codex_log("B", "task_started"), " ".repeat(300));
    fs::write(&p, rotated).unwrap();
    c.refresh(&p, Source::Codex).unwrap();
    assert_eq!(c.record.snapshot(Source::Codex, 0).unwrap().0, "codex:B");
    fs::write(&p, codex_log("C", "turn_aborted")).unwrap();
    c.refresh(&p, Source::Codex).unwrap();
    assert_eq!(c.record.snapshot(Source::Codex, 0).unwrap().0, "codex:C");
}

#[test]
fn large_logs_skip_huge_lines_without_losing_metadata_or_next_record() {
    let t = Temp::new();
    let p = t.0.join("rollout-test.jsonl");
    fs::write(
        &p,
        format!(
            "{}\n{}\nnot-a-record\n{}\n",
            header("demo"),
            "x".repeat(TAIL as usize * 3),
            codex_event("task_complete")
        ),
    )
    .unwrap();
    let mut c = Cursor::default();
    c.refresh(&p, Source::Codex).unwrap();
    let (key, row) = c.record.snapshot(Source::Codex, 0).unwrap();
    assert_eq!(key, "codex:demo");
    assert_eq!(row["status"], "done");
    assert!(c.record.partial);
}

#[test]
fn no_write_access_from_logged_user_question() {
    let mut r = Record::default();
    feed(
        &mut r,
        Source::Codex,
        &[
            header("A"),
            json!({"type":"response_item","payload":{"type":"function_call","name":"request_user_input","arguments":"private prompt"}}),
        ],
    );
    let a = r.snapshot(Source::Codex, 0).unwrap().1;
    assert_eq!(a["readonly"], true);
    assert_eq!(a["canReply"], false);
    assert_eq!(a["canText"], false);
    assert!(a["options"].as_array().unwrap().is_empty());
    assert!(!a.to_string().contains("private prompt"));
}

#[test]
fn discovery_is_scoped_and_repeated_snapshots_do_not_notify() {
    let t = Temp::new();
    let dir = t.0.join("2026/12/15");
    fs::create_dir_all(&dir).unwrap();
    let p = dir.join("rollout-test.jsonl");
    fs::write(&p, codex_log("abc", "task_started")).unwrap();
    fs::write(
        dir.join("unrelated.jsonl"),
        codex_log("ignored", "task_started"),
    )
    .unwrap();
    fs::write(
        dir.join("rollout-test2.jsonl"),
        codex_log("abc", "task_started"),
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&p, dir.join("rollout-link.jsonl")).unwrap();
    let mut candidates = Candidates::new();
    discover(Source::Codex, &t.0, &t.0, 0, &mut 100, &mut candidates);
    assert_eq!(candidates.len(), 2);
    let (_tx, rx) = mpsc::channel();
    let mut reader = Reader::default();
    let now = seconds(SystemTime::now());
    let mut emitted = Vec::new();
    for _ in 0..2 {
        assert!(reader.apply(candidates.clone(), true, now, &rx));
        reader.emit(now, |key, v| emitted.push((key.to_owned(), v)));
    }
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted[0].0, "codex:abc");
    assert_eq!(emitted[0].1["status"], "running");
    assert!(reader.apply(Candidates::new(), true, now, &rx));
    reader.emit(now, |key, v| emitted.push((key.to_owned(), v)));
    assert_eq!(emitted[1].1["status"], "stale");
}

#[test]
fn cancelled_observer_does_not_even_open_directories() {
    let (tx, rx) = mpsc::channel();
    tx.send(()).unwrap();
    run(rx);
}

#[test]
fn duplicate_path_burst_wakes_only_once() {
    let mut batch = Batch::default();
    let event = |name: &str| Ok(Event::new(EventKind::Any).add_path(PathBuf::from(name)));
    assert!(!batch.enqueue(event("ignore.txt")));
    assert!(batch.enqueue(event("session.jsonl")));
    for _ in 0..300 {
        assert!(!batch.enqueue(event("session.jsonl")));
    }
    assert_eq!(batch.paths.len(), 1);
    assert!(!batch.rescan);
    for n in 0..200 {
        assert!(!batch.enqueue(event(&format!("session-{n}.jsonl"))));
    }
    assert!(batch.rescan);
    assert_eq!(batch.paths.len(), 128);
}

#[test]
fn token_only_tail_reports_unknown_activity_and_accepts_secondary_window() {
    let mut r = Record::default();
    feed(
        &mut r,
        Source::Codex,
        &[
            header("x1"),
            json!({"type":"event_msg","payload":{
                "type":"token_count","info":{"total_token_usage":{"total_tokens":11}},
                "rate_limits":{"primary":{"window_minutes":10080,"used_percent":30},
                    "secondary":{"window_minutes":300,"used_percent":90}}
            }}),
        ],
    );
    let row = r.snapshot(Source::Codex, 2000000001).unwrap().1;
    assert_eq!(row["status"], "stale");
    assert_eq!(row["quota"], 10);
    assert_eq!(row["tokens"], 11);
}

#[test]
fn custom_title_wins_and_secrets_are_filtered_on_cards() {
    let mut r = Record::default();
    feed(
        &mut r,
        Source::Claude,
        &[
            json!({"type":"user","sessionId":"a","message":{"role":"user","content":"密码 secret"}}),
            json!({"type":"custom-title","sessionId":"b","customTitle":"secret"}),
            json!({"type":"user","sessionId":"a","isMeta":true,"message":{"role":"user","content":"secret"}}),
        ],
    );
    let (_, v) = r.snapshot(Source::Claude, 2000000000).unwrap();
    assert!(!v.to_string().contains("secret"));
    feed(
        &mut r,
        Source::Claude,
        &[
            json!({"type":"custom-title","sessionId":"a","customTitle":"检查项目"}),
            json!({"type":"ai-title","sessionId":"a","aiTitle":"不应覆盖手工改名"}),
            json!({"type":"user","sessionId":"a","message":{"role":"user","content":"继续检查"}}),
        ],
    );
    let (_, v) = r.snapshot(Source::Claude, 2000000000).unwrap();
    assert_eq!(v["title"], "检查项目");
    assert_eq!(v["lastUser"], "继续检查");
}

#[test]
fn codex_long_log_keeps_first_prompt_and_last_visible_user() {
    let dir = Temp::new();
    let p = dir.0.join("rollout-test.jsonl");
    let user =
        |msg: &str| json!({"type":"event_msg","payload":{"type":"user_message","message":msg}});
    let tool = json!({"type":"response_item","payload":{"type":"function_call_output","output":"x".repeat(TAIL as usize * 2)}});
    fs::write(
        &p,
        format!(
            "{}\n{}\n{}\n{}\n{}\n",
            header("x"),
            user("# 遥感数据处理\n检查地图"),
            tool,
            user("下一步"),
            codex_event("task_started")
        ),
    )
    .unwrap();
    let mut c = Cursor::default();
    c.refresh(&p, Source::Codex).unwrap();
    let (_, v) = c.record.snapshot(Source::Codex, 0).unwrap();
    assert_eq!(v["title"], "遥感数据处理");
    assert_eq!(v["lastUser"], "下一步");
}

#[test]
fn latest_event_wins_over_an_older_segment_touched_within_the_same_second() {
    let mut reader = Reader::default();
    let id = "e2442dd9-bf39-44c5-8ee9-ef31f29b101e";
    for (name, ms, kind, touched) in [("older", "110", "task_complete", 4), ("newer", "720", "task_started", 1)] {
        let mut cursor = Cursor {
            modified: Some(UNIX_EPOCH + Duration::from_secs(touched)),
            ..Default::default()
        };
        for line in [
            serde_json::json!({"type":"session_meta","payload":{"id":id}}),
            serde_json::json!({"timestamp":format!("2026-01-01T00:00:01.{ms}Z"),"type":"event_msg","payload":{"type":kind}}),
        ] {
            cursor.record.line(Source::Codex, line.to_string().as_bytes(), 1800000000, false);
        }
        reader.files.insert(PathBuf::from(name), (Source::Codex, cursor));
    }
    let mut rows = Vec::new();
    reader.emit(1767225601, |_, row| rows.push(row));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["status"], "running");
    assert_eq!(rows[0]["updated"], 1767225601);
}
