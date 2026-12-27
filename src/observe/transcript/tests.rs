use super::*;
use serde_json::json;
const ID: &str = "01a0fdc1-6ed0-7cf0-a598-909c75581085";
const OTHER: &str = "01a10216-a179-7500-b703-d6808442b07f";

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = env::temp_dir().join(format!(
            "ah-chat-{}-{}",
            std::process::id(),
            getrandom::u64().unwrap()
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn codex(&self, suffix: &str, updated: u64, records: &[Value]) -> Segment {
        let dir = self.0.join("2026/12/15");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("rollout-2026-12-15T11-12-13-{ID}{suffix}.jsonl"));
        let mut all = vec![
            json!({"type":"session_meta","payload":{"id":ID,"base_instructions":"X".repeat(341*1024)}}),
        ];
        all.extend_from_slice(records);
        self.write(file, updated, &all)
    }
    fn write(&self, path: PathBuf, updated: u64, records: &[Value]) -> Segment {
        let text = records
            .iter()
            .map(|v| format!("{v}\r\n"))
            .collect::<String>();
        fs::write(&path, format!("\u{feff}{text}")).unwrap();
        Segment {
            path,
            account: None,
            updated,
            modified: None,
        }
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn user(text: &str) -> Value {
    json!({"type":"event_msg","payload":{"type":"user_message","message":text}})
}
fn assistant(text: &str) -> Value {
    json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}})
}
fn bodies(page: &Page) -> Vec<(&str, &str)> {
    page.messages
        .iter()
        .map(|v| (v["role"].as_str().unwrap(), v["text"].as_str().unwrap()))
        .collect()
}

#[test]
fn codex_work_stops_at_the_final_answer_even_after_a_question_and_mirrored_reply() {
    let temp = Temp::new();
    let event = |p: Value| json!({"type":"event_msg","payload":p});
    let begin = 1_800_000_000u64;
    let agent = |phase: &str, delivery: &str, offset: u64, content: &str| {
        event(json!({"type":"item_completed","turn_id":ID,
            "started_at_ms":begin*1000+offset,"completed_at_ms":begin*1000+offset+8000,
            "item":{"type":"AgentMessage","phase":phase,"delivery":delivery,
                "content":[{"type":"Text","text":content}]}}))
    };
    let log = temp.codex(
        "",
        1,
        &[
            event(json!({"type":"task_started","turn_id":ID,"started_at":begin})),
            user("request"),
            agent("commentary", "async", 8000, "question"),
            user("answer"),
            agent("commentary", "normal", 63000, "progress"),
            agent("final_answer", "normal", 174_925, "result"),
            assistant("result"),
            event(
                json!({"type":"task_complete","turn_id":ID,"started_at":begin,
            "completed_at":begin+184,"duration_ms":184_120,"time_to_first_token_ms":4_210}),
            ),
        ],
    );
    let page = read(&temp.0, Source::Codex, ID, vec![log], 32).unwrap();
    assert_eq!(page.messages.len(), 5);
    assert!(page.messages[..4]
        .iter()
        .all(|m| m.get("workSeconds").is_none()));
    assert_eq!(page.messages[4]["text"], "result");
    assert_eq!(page.messages[4]["workSeconds"], 174);
}

#[test]
fn codex_work_rejects_nonfinal_items_and_impossible_timestamps() {
    let item = json!({"type":"item_completed","started_at_ms":24_950,"completed_at_ms":26_000,
        "item":{"type":"AgentMessage","phase":"final_answer"}});
    assert_eq!(final_answer_ms(&item), Some(24_950));
    for (key, value) in [
        ("phase", json!("commentary")),
        ("delivery", json!("async")),
        ("questions", json!([{}])),
        ("type", json!("UserMessage")),
    ] {
        let mut p = item.clone();
        p["item"][key] = value;
        assert_eq!(final_answer_ms(&p), None);
    }
    let mut broken = item;
    broken["started_at_ms"] = json!(27_000);
    assert_eq!(final_answer_ms(&broken), None);
    let work = |answer| codex_work_seconds(Some(20_000), answer, Some(26_000), Some(6_821));
    assert_eq!(work(Some(24_950)), Some(4));
    assert_eq!(work(Some(26_900)), Some(6)); // End rounded down to Unix seconds.
    for stale in [None, Some(19_000), Some(27_000), Some(u64::MAX)] {
        assert_eq!(work(stale), Some(7));
    }
    assert_eq!(
        codex_work_seconds(Some(20_000), Some(24_950), None, None),
        Some(4)
    );
    assert_eq!(codex_work_seconds(None, Some(24_950), None, None), None);
}

#[test]
fn only_confirmed_compaction_is_hidden_from_history_and_preview() {
    let t = Temp::new();
    let heading = "## Active task\nFix two visual issues";
    let checkpoint = |text: &str| {
        json!({"type":"compacted","payload":{"message":
        format!("Another language model started to solve this problem…\n{text}")}})
    };
    let mut generated = assistant("交接用的摘要，不依赖英文标题");
    generated["metadata"] = json!({"compaction_output":true});
    let records = [
        user(heading),
        assistant(heading),
        checkpoint("unrelated"),
        generated,
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"internal"}],
            "internal_chat_message_metadata_passthrough":{"content_item_kinds":["compaction.summary"]}}}),
        assistant("older checkpoint"),
        json!({"type":"event_msg","payload":{"type":"token_count"}}),
        checkpoint("older checkpoint"),
    ];
    let segment = t.codex("", 1, &records);
    let page = read(&t.0, Source::Codex, ID, vec![segment], 32).unwrap();
    assert_eq!(
        bodies(&page),
        vec![("user", heading), ("assistant", heading)]
    );
    let mut p = preview::Preview::default();
    for event in &records {
        p.update(Source::Codex, event);
    }
    assert_eq!(p.assistant, heading);
    assert_eq!(p.user, heading);
}

#[test]
fn codex_mirrors_use_native_newlines_and_keep_repeated_submissions() {
    let t = Temp::new();
    let segment = t.codex("", 1, &[
        user("继续"), user("继续"),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"继续"}]}}),
        assistant("第一段\n第二段"),
        json!({"type":"event_msg","payload":{"type":"agent_message","message":"第一段\r\n第二段"}}),
        json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"第一段\n第二段"}]}}}),
    ]);
    let page = read(&t.0, Source::Codex, ID, vec![segment], 32).unwrap();
    assert_eq!(
        bodies(&page),
        vec![
            ("user", "继续"),
            ("user", "继续"),
            ("assistant", "第一段\n第二段")
        ]
    );
}
#[test]
fn copied_codex_turns_keep_their_order_and_legitimate_repeated_prompts() {
    let t = Temp::new();
    let turn = |id: &str| {
        vec![
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":id}}),
            user("继续"),
            user("继续"),
            assistant("完成"),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":id}}),
        ]
    };
    let first = t.codex("", 1, &turn(ID));
    let second = t.codex(&format!("_{OTHER}"), 2, &[turn(ID), turn(OTHER)].concat());
    let page = read(&t.0, Source::Codex, ID, vec![first, second], 32).unwrap();
    assert_eq!(
        bodies(&page),
        [("user", "继续"), ("user", "继续"), ("assistant", "完成")].repeat(2)
    );
}
#[test]
fn claude_replayed_uuid_keeps_only_the_newest_visible_revision() {
    let t = Temp::new();
    let dir = t.0.join("project");
    fs::create_dir(&dir).unwrap();
    let reply = |id: &str, s: &str| json!({"type":"assistant","uuid":id,"sessionId":ID,"message":{"content":[{"type":"text","text":s}]}});
    let segment = t.write(
        dir.join(format!("{ID}.jsonl")),
        1,
        &[
            reply("x", "第一"),
            reply("x", "第一段"),
            reply("y", "第一段"),
        ],
    );
    let page = read(&t.0, Source::Claude, ID, vec![segment], 32).unwrap();
    assert_eq!(
        bodies(&page),
        vec![("assistant", "第一段"), ("assistant", "第一段")]
    );
}

#[test]
fn segmented_codex_prefers_visible_text_and_excludes_other_accounts() {
    let t = Temp::new();
    let mut foreign = t.codex(&format!("_{ID}"), 0, &[user("another account")]);
    foreign.account = Some(9);
    let first=t.codex("",1,&[
        user("<environment_context>secret</environment_context>"),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"context only"},{"type":"input_text","text":"第一问"}],"internal_chat_message_metadata_passthrough":{"content_item_kinds":["additional_content","user.text"]}}}),
        user("第一问"),
        json!({"type":"event_msg","payload":{"type":"item_completed","thread_id":ID,"item":{"type":"UserMessage","content":[{"type":"text","text":"第一问"}]}}}),
        json!({"type":"event_msg","payload":{"type":"item_completed","thread_id":OTHER,"item":{"type":"AgentMessage","content":[{"type":"Text","text":"not mine"}]}}}),
        json!({"type":"response_item","payload":{"type":"reasoning","content":[{"type":"output_text","text":"secret"}]}}),
        assistant("第一答"),
        json!({"type":"event_msg","payload":{"type":"agent_message","message":"第一答"}})
    ]);
    let second=t.codex(&format!("_{OTHER}"),2,&[
        user("第二问"),
        json!({"type":"response_item","payload":{"type":"function_call_output","output":"secret"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"第二答"},{"type":"output_text","text":"附录"}]}}),
    ]);
    let windows = vec![second, first, foreign];
    let page = read(&t.0, Source::Codex, ID, windows.clone(), 2).unwrap();
    assert!(page.more);
    assert_eq!(
        bodies(&page),
        vec![("user", "第二问"), ("assistant", "第二答\n附录")]
    );
    let page = read(&t.0, Source::Codex, ID, windows, 32).unwrap();
    assert!(!page.more);
    assert_eq!(
        bodies(&page),
        vec![
            ("user", "第一问"),
            ("assistant", "第一答"),
            ("user", "第二问"),
            ("assistant", "第二答\n附录")
        ]
    );
}
#[test]
fn pagination_preserves_order_and_message_boundaries() {
    use std::io::Write;
    let t = Temp::new();
    let mut records = vec![];
    for n in 0..300 {
        records.push(user(&format!("对话 {n}")));
        records.push(json!({"type":"response_item","payload":{"type":"function_call_output","output":"hidden".repeat(950)}}));
    }
    let segment = t.codex("", 1, &records);
    fs::OpenOptions::new()
        .append(true)
        .open(&segment.path)
        .unwrap()
        .write_all(user("unfinished").to_string().as_bytes())
        .unwrap();
    for count in [32usize, 64, 128, 256, 1000] {
        let page = read(&t.0, Source::Codex, ID, vec![segment.clone()], count).unwrap();
        assert_eq!(page.more, count < 256);
        assert_eq!(page.messages.len(), count.min(256));
        for (k, v) in page.messages.iter().rev().enumerate() {
            assert_eq!(v["text"], format!("对话 {}", 299 - k));
        }
    }
}
#[test]
fn claude_requires_a_matching_session_and_filters_non_chat_blocks() {
    let t = Temp::new();
    let dir = t.0.join("project");
    fs::create_dir(&dir).unwrap();
    let msg = json!({"type":"assistant","uuid":"assistant-id","sessionId":ID,"message":{"content":[{"type":"thinking","thinking":"secret"},{"type":"text","text":"结果"}]}});
    let s=t.write(dir.join(format!("{ID}.jsonl")),1,&[
        json!({"type":"user","sessionId":OTHER,"message":{"content":"wrong"}}),
        json!({"type":"user","sessionId":ID,"isSidechain":true,"message":{"content":"secret"}}),
        json!({"type":"user","sessionId":ID,"isMeta":true,"message":{"content":"secret"}}),
        json!({"type":"user","sessionId":ID,"isCompactSummary":true,"message":{"content":"secret"}}),
        json!({"type":"user","sessionId":ID,"message":{"role":"system","content":"secret"}}),
        json!({"type":"user","sessionId":ID,"timestamp":"2024-02-29T00:00:00.001Z","message":{"content":"检查数据"}}),
        json!({"type":"user","sessionId":ID,"message":{"content":[{"type":"tool_result","content":"secret"},{"type":"text","text":"secret"}]}}),
        msg.clone(),msg,
        json!({"type":"user","sessionId":ID,"message":{"content":"api_key=secret"}}),
    ]);
    let rows = read(&t.0, Source::Claude, ID, vec![s], 32).unwrap();
    assert_eq!(rows.messages.len(), 3);
    assert_eq!(rows.messages[0]["at"], 1709164800u64);
    assert_eq!(rows.messages[0]["text"], "检查数据");
    assert_eq!(rows.messages[1]["text"], "结果");
    assert!(rows.messages[2]["text"].as_str().unwrap().contains("隐藏"));
    assert!(!format!("{:?}", rows.messages).contains("secret"));
}
#[test]
fn reject_wrong_source_after_rollout_replacement() {
    let t = Temp::new();
    let s = t.codex("", 1, &[user("old")]);
    assert!(read(&t.0, Source::Codex, OTHER, vec![s.clone()], 32).is_none());
    let swapped = t.write(
        s.path,
        2,
        &[
            json!({"type":"session_meta","payload":{"id":OTHER}}),
            user("wrong"),
        ],
    );
    assert!(read(&t.0, Source::Codex, ID, vec![swapped.clone()], 32).is_none());
    let child = t.write(
        swapped.path,
        3,
        &[
            json!({"type":"session_meta","payload":{"id":ID,"thread_source":"subagent"}}),
            user("delegated work"),
        ],
    );
    assert!(read(&t.0, Source::Codex, ID, vec![child], 32).is_none());
}
#[cfg(unix)]
#[test]
fn reject_symlinks_replacing_discovered_log() {
    let t = Temp::new();
    let s = t.codex("", 1, &[user("old")]);
    let target = t.0.join("another.jsonl");
    fs::rename(&s.path, &target).unwrap();
    std::os::unix::fs::symlink(target, &s.path).unwrap();
    assert!(read(&t.0, Source::Codex, ID, vec![s], 32).is_none());
}
