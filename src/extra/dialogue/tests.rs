use super::*;
use std::io::Write;
struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let mut marker = [0u8; 12];
        getrandom::fill(&mut marker).unwrap();
        let p = env::temp_dir().join(format!("agenthub-extra-{:x?}", marker));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn brain(&self, name: &str) -> PathBuf {
        let path = self.0.join(name).join("brain");
        fs::create_dir_all(&path).unwrap();
        path
    }
    fn log(&self, name: &str, id: &str) -> PathBuf {
        let path = self.brain(name).join(id).join(".system_generated/logs");
        fs::create_dir_all(&path).unwrap();
        path.join("transcript.jsonl")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sql(stmts: &[&str]) -> Db {
    let d = Db::connect(":memory:", 6).unwrap();
    for query in stmts {
        d.query(query, |_| {}).unwrap();
    }
    d
}
#[test]
fn agy_history_orders_filtered_steps_and_strips_private_context() {
    let tmp = Fixture::new();
    let path = tmp.log("antigravity", "my-session");
    let mut f = File::create(&path).unwrap();
    for e in [
        json!({"type":"USER_INPUT","source":"USER_EXPLICIT","step_index":0,"created_at":"2026-01-01T00:00:00Z","content":"<USER_REQUEST>检查任务</USER_REQUEST><ADDITIONAL_METADATA>internal</ADDITIONAL_METADATA>"}),
        json!({"type":"USER_INPUT","source":"SYSTEM","step_index":1,"content":"internal"}),
        json!({"type":"PLANNER_RESPONSE","step_index":2,"source":"MODEL","content":"旧版","thinking":"internal"}),
        json!({"type":"TOOL_RESPONSE","step_index":3,"content":"internal"}),
        json!({"type":"PLANNER_RESPONSE","step_index":2,"source":"MODEL","content":"回答一","thinking":"internal","tool_calls":[{"name":"internal"}]}),
        json!({"type":"USER_INPUT","source":"USER_EXPLICIT","step_index":4,"content":"继续<CONTEXT_SUMMARY>internal</CONTEXT_SUMMARY>"}),
        json!({"type":"PLANNER_RESPONSE","step_index":5,"content":"完成","status":"DONE","timestamp":1767225604000u64}),
    ] {
        writeln!(f, "{e}\r").unwrap();
    }
    drop(f);
    let p = transcript_history(&path, "my-session", 3).unwrap();
    assert!(p.more);
    let p = transcript_history(&path, "my-session", 12).unwrap();
    assert!(!p.more);
    assert_eq!(p.messages[0]["at"], 1767225600);
    assert_eq!(p.messages[3]["at"], 1767225604);
    assert_eq!(
        p.messages
            .iter()
            .map(|i| i["text"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["检查任务", "回答一", "继续", "完成"]
    );
    assert!(!json!(p.messages).to_string().contains("internal"));
}

#[test]
fn agy_handles_window_boundaries_and_ambiguous_ids() {
    let tmp = Fixture::new();
    let roots = [
        ("Antigravity", tmp.brain("antigravity")),
        ("Antigravity", tmp.brain("antigravity-cli")),
    ];
    let first = tmp.log("antigravity-cli", "target");
    let mut f = File::create(&first).unwrap();
    for e in [
        json!({"type":"USER_INPUT","content":"早先消息"}),
        json!({"type":"TOOL_RESPONSE","content":"A".repeat(1170000)}),
        json!({"type":"USER_INPUT","content":"用户的消息","other":"B".repeat(260000)}),
        json!({"type":"PLANNER_RESPONSE","status":"DONE","content":"最后的回答"}),
    ] {
        writeln!(f, "{e}").unwrap();
    }
    drop(f);
    assert_eq!(
        antigravity::unique(&roots, "target"),
        Some(("cli", first.clone()))
    );
    assert!(antigravity::unique(&roots, "../target").is_none());
    let p = transcript_history(&first, "target", 256).unwrap();
    assert_eq!(p.messages.len(), 3);
    assert!(!p.hint.is_empty());
    fs::write(tmp.log("antigravity", "target"), "{}").unwrap();
    assert!(antigravity::unique(&roots, "target").is_none());
    fs::write(
        &first,
        r#"{"type":"PLANNER_RESPONSE","status":"DONE","conversationId":"other","content":"no"}"#,
    )
    .unwrap();
    assert!(transcript_history(&first, "target", 256).is_none());
    assert!(transcript(&first, 1, "target").is_none());
}

#[cfg(unix)]
#[test]
fn agy_never_follows_a_link_to_another_log() {
    let tmp = Fixture::new();
    let root = tmp.brain("antigravity");
    let path = tmp.log("antigravity", "target");
    let target = tmp.0.join("actual");
    fs::write(&target, "{}").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(antigravity::unique(&[("Antigravity", root)], "target").is_none());
    assert!(transcript_history(&path, "target", 256).is_none());
}
#[test]
fn zcode_semantics_and_parts_are_scoped_to_a_single_chat() {
    let d=sql(&[
        "CREATE TABLE message(id TEXT,session_id TEXT,data TEXT,sequence INTEGER,time_created INTEGER)",
        "CREATE TABLE part(message_id TEXT,session_id TEXT,data TEXT,sequence INTEGER)",
        r#"INSERT INTO message VALUES ('m2','a','{"role":"assistant","semantics":{"kind":"assistant_response","uiVisibility":"visible"}}',2,900),('m0','a','{"role":"user","semantics":{"kind":"user_prompt","uiVisibility":"visible","origin":"real_user"}}',0,500),('m1','a','{"role":"user","semantics":{"kind":"system_reminder","uiVisibility":"hidden"}}',1,600)"#,
        r#"INSERT INTO part VALUES ('m2','a','{"type":"text","text":"结论"}',2),('m2','a','{"type":"reasoning","text":"internal"}',1),('m2','a','{"type":"text","text":"分析"}',0),('m0','a','{"type":"text","text":"请检查"}',0),('m1','a','{"type":"text","text":"internal"}',0),('m2','other','{"type":"text","text":"internal"}',3),('m2','a','{"type":"text","text":"internal","synthetic":true}',4),('m0','a','{"type":"text","metadata":{"visibility":"model-only"},"text":"internal"}',2)"#,
    ]);
    let p = sqlite::read(&d, "a", 2).unwrap();
    assert_eq!(p.messages.len(), 2);
    assert_eq!(p.messages[0]["text"], "请检查");
    assert_eq!(p.messages[1]["text"], "分析\n结论");
    assert!(!json!(p.messages).to_string().contains("internal"));
    assert!(sqlite::read(&d, "a' OR '1'='1", 1).is_none());
    assert!(sqlite::read(&d, "a", 1).unwrap().more);
}
#[test]
fn opencode_current_parts_follow_ordinals_without_migration_overlap() {
    let d=sql(&[
        "CREATE TABLE session_message(id TEXT,session_id TEXT,data TEXT,seq INTEGER,type TEXT,time_created INTEGER)",
        "CREATE TABLE session_part(message_id TEXT,session_id TEXT,data TEXT,ordinal INTEGER,type TEXT)",
        "CREATE TABLE message(id TEXT,session_id TEXT,data TEXT)",
        "CREATE TABLE part(message_id TEXT,session_id TEXT,data TEXT)",
        r#"INSERT INTO message VALUES ('old','a','{"role":"user"}')"#,
        r#"INSERT INTO part VALUES ('old','a','{"type":"text","text":"legacy"}')"#,
        r#"INSERT INTO session_message VALUES ('a2','a','{}',2,'assistant',111),('a1','a','{}',1,'user',110)"#,
        r#"INSERT INTO session_part VALUES ('a1','a','{"text":"项目"}',0,'text'),('a2','a','{"text":"二"}',2,'text'),('a2','a','{"text":"一"}',1,'text'),('a2','a','{"text":"internal"}',0,'reasoning')"#,
    ]);
    let p = sqlite::read(&d, "a", 4).unwrap();
    assert_eq!(p.messages.len(), 2);
    assert_eq!(p.messages[0]["text"], "项目");
    assert_eq!(p.messages[1]["text"], "一\n二");
}
