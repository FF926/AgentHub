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
fn agy_matches_replayed_step_numbers_but_keeps_identical_new_prompts() {
    let tmp = Fixture::new();
    let path = tmp.log("antigravity", "test");
    let mut f = File::create(&path).unwrap();
    for e in [
        json!({"type":"USER_INPUT","step_index":0,"content":"继续"}),
        json!({"type":"USER_INPUT","stepIndex":"0","content":"继续"}),
        json!({"type":"USER_INPUT","stepIndex":"1","content":"继续"}),
        json!({"type":"PLANNER_RESPONSE","step_index":"2","content":"收到"}),
        json!({"type":"PLANNER_RESPONSE","step_index":2,"content":"收到，已完成"}),
    ] {
        writeln!(f, "{e}").unwrap();
    }
    drop(f);
    let p = transcript_history(&path, "test", 3).unwrap();
    assert!(!p.more);
    assert_eq!(
        p.messages
            .iter()
            .map(|m| m["text"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["继续", "继续", "收到，已完成"]
    );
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
    let p = sqlite::read(&d, "a", 2, true).unwrap();
    assert_eq!(p.messages.len(), 2);
    assert_eq!(p.messages[0]["text"], "请检查");
    assert_eq!(p.messages[1]["text"], "分析\n结论");
    assert!(!json!(p.messages).to_string().contains("internal"));
    assert!(sqlite::read(&d, "a' OR '1'='1", 1, true).is_none());
    assert!(sqlite::read(&d, "a", 1, true).unwrap().more);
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
    let p = sqlite::read(&d, "a", 4, false).unwrap();
    assert_eq!(p.messages.len(), 2);
    assert_eq!(p.messages[0]["text"], "项目");
    assert_eq!(p.messages[1]["text"], "一\n二");
}

#[test]
fn app_requires_the_exact_local_directory_and_a_unique_valid_app_log() {
    let tmp = Fixture::new();
    let roots = [
        ("Antigravity", tmp.brain("antigravity")),
        ("Antigravity", tmp.brain("antigravity-ide")),
    ];
    let path = tmp.log("antigravity", "App-123");
    let row = json!({"type":"USER_INPUT","content":"核查火点"});
    fs::write(&path, row.to_string()).unwrap();
    assert!(antigravity::app_session(&roots, "App-123"));
    assert!(!antigravity::app_session(&roots, "app-123"));
    assert!(!antigravity::app_session(&roots, "../App-123"));
    fs::write(&path, "{}\n").unwrap();
    assert!(!antigravity::app_session(&roots, "App-123"));
    let wrong = json!({"type":"USER_INPUT","content":"另一会话","conversationId":"different"});
    fs::write(&path, wrong.to_string()).unwrap();
    assert!(!antigravity::app_session(&roots, "App-123"));
    fs::write(&path, row.to_string()).unwrap();
    fs::write(tmp.log("antigravity-ide", "App-123"), row.to_string()).unwrap();
    assert!(!antigravity::app_session(&roots, "App-123"));
}

#[test]
fn card_first_prompt_and_latest_prompt_match_history_filters() {
    let db = sql(&[
        "CREATE TABLE session(id TEXT, time_updated INT)",
        "INSERT INTO session VALUES('a',2000)",
        "CREATE TABLE message(id TEXT,session_id TEXT,data TEXT,sequence INTEGER,time_created INTEGER)",
        "CREATE TABLE part(message_id TEXT,session_id TEXT,data TEXT,sequence INTEGER)",
        r#"INSERT INTO message VALUES('first','a','{"role":"user"}',1,1),('last','a','{"role":"user","semantics":{"kind":"user_prompt","origin":"real_user","uiVisibility":"visible"}}',2,2),('sys','a','{"role":"user","semantics":{"kind":"system_reminder","uiVisibility":"hidden"}}',3,3)"#,
        r#"INSERT INTO part VALUES ('first','a','{"type":"text","text":"**核查项目**"}',0),('last','a','{"type":"text","text":"再给建议"}',2),('last','a','{"type":"text","text":"先分析"}',1),('last','other','{"type":"text","text":"internal"}',3),('last','a','{"type":"text","text":"internal","ignored":true}',4),('last','a','{"type":"tool","text":"internal"}',5),('sys','a','{"type":"text","text":"internal"}',0)"#
    ]);
    let chats = database(&db, true);
    assert_eq!(chats["a"].title, "核查项目");
    assert_eq!(chats["a"].last_user, "先分析\n再给建议");
}

#[test]
fn opencode_card_prefers_native_title_and_current_visible_user() {
    let db = sql(&[
        "CREATE TABLE session_v2(id TEXT, time_updated INT, title TEXT)",
        "INSERT INTO session_v2 VALUES('a',2000,'原生标题')",
        "CREATE TABLE session_message(id TEXT,session_id TEXT,data TEXT,seq INTEGER,type TEXT)",
        "CREATE TABLE session_part(message_id TEXT,session_id TEXT,data TEXT,ordinal INTEGER,type TEXT)",
        r#"INSERT INTO session_message VALUES('m1','a','{}',1,'user'),('m2','a','{}',2,'assistant')"#,
        r#"INSERT INTO session_part VALUES ('m1','a','{"text":"我发送的内容"}',0,'text'),('m2','a','{"text":"internal"}',0,'reasoning')"#,
    ]);
    let chats = database(&db, false);
    assert_eq!(chats["a"].title, "原生标题");
    assert_eq!(chats["a"].last_user, "我发送的内容");
}

#[test]
fn zcode_cards_and_history_use_the_same_sequence_and_visible_records() {
    let db = sql(&[
        "CREATE TABLE session(id TEXT, time_updated INTEGER)",
        "INSERT INTO session VALUES('a',1750000100000)",
        "CREATE TABLE message(id TEXT,session_id TEXT,data TEXT,sequence INTEGER,time_created INTEGER)",
        "CREATE TABLE part(message_id TEXT,session_id TEXT,data TEXT,sequence INTEGER)",
        r#"INSERT INTO message VALUES
            ('reply','a','{"role":"assistant","time":{"completed":1750000005000},"finish":"stop"}',2,1750000004000),
            ('a','a','{"role":"user","semantics":{"origin":"real_user"}}',1,1750000003000),
            ('b','a','{"role":"user"}',1,1750000002000),
            ('bad','a','not json',3,1750000006000),
            ('meta','a','{"role":"user","metadata":{"source":"subagent_message"}}',4,1750000007000),
            ('reminder','a','{"role":"user","anchor":{"origin":"goalContinuation"}}',5,1750000008000),
            ('runtime','a','{"role":"user"}',6,1750000009000),
            ('summary','a','{"role":"assistant","summary":true}',7,1750000010000),
            ('hidden','a','{"role":"user","semantics":{"origin":"real_user","uiVisibility":"visible","kind":"user_prompt","transcriptVisibility":"hidden"}}',8,1750000011000)"#,
        r#"INSERT INTO part VALUES
            ('a','a','{"type":"text","text":"first"}',0),
            ('b','a','{"type":"text","text":"two"}',2),
            ('b','a','{"type":"text","text":"one"}',1),
            ('b','a','{"type":"text","text":"three"}',2),
            ('b','a','{"type":"text","text":"four"}',NULL),
            ('reply','a','{"type":"text","text":"ok"}',0),
            ('bad','a','{',0),
            ('meta','a','{"type":"text","text":"internal"}',0),
            ('reminder','a','{"type":"text","text":"internal"}',0),
            ('runtime','a','{"type":"text","text":"internal","metadata":{"source":"background_task"}}',0),
            ('summary','a','{"type":"text","text":"internal"}',0),
            ('hidden','a','{"type":"text","text":"internal"}',0)"#,
    ]);
    let p = sqlite::read(&db, "a", 8, true).unwrap();
    assert_eq!(p.messages.len(), 3);
    assert_eq!(p.messages[0]["text"], "first");
    assert_eq!(p.messages[1]["text"], "one\ntwo\nthree\nfour");
    assert_eq!(p.messages[2]["text"], "ok");
    let cards = database(&db, true);
    let row = &cards["a"];
    assert_eq!(row.title, "first");
    assert_eq!(row.last_user, "one\ntwo\nthree\nfour");
    assert_eq!(row.status, "done");
    let (_, card) = row.row("ZCode", "a", 1750000101).unwrap();
    assert_eq!(card["zMessageAt"], 1750000005);
    assert_eq!(card["turnDurationSec"], 3);
    assert_eq!(card["updated"], 1750000100);
    assert!(row
        .row("OpenCode", "a", 1750000101)
        .unwrap()
        .1
        .get("zMessageAt")
        .is_none());
}

#[test]
fn zcode_old_and_mixed_databases_keep_real_prompts_without_timestamps_as_order() {
    let db = sql(&[
        "CREATE TABLE session(id TEXT, time_updated INTEGER)",
        "INSERT INTO session VALUES('s',20000)",
        "CREATE TABLE message(id TEXT,session_id TEXT,data TEXT,time_created INTEGER)",
        r#"INSERT INTO message VALUES
            ('m1','s','{"role":"user","text":"start"}',3000),
            ('m2','s','{"role":"assistant","text":"reply","time":{"completed":2500}}',2000),
            ('m3','s','{"role":"user","content":"next"}',1000),
            ('m4','s','{"role":"user","text":"<system-reminder source=\"goal-continuation\">internal"}',4000),
            ('m5','s','{"role":"user","synthetic":true,"text":"internal"}',5000)"#,
    ]);
    for migrated in [false, true] {
        if migrated {
            db.query("ALTER TABLE message ADD COLUMN sequence INTEGER", |_| {})
                .unwrap();
            db.query("UPDATE message SET sequence=rowid WHERE rowid<=2", |_| {})
                .unwrap();
        }
        let p = sqlite::read(&db, "s", 2, true).unwrap();
        assert!(p.more);
        assert_eq!(p.messages[0]["text"], "reply");
        assert_eq!(p.messages[1]["text"], "next");
        let cards = database(&db, true);
        assert_eq!(cards["s"].title, "start");
        assert_eq!(cards["s"].last_user, "next");
        assert_eq!(cards["s"].status, "running");
        assert_eq!(cards["s"].z_message_at, 1000);
        assert_eq!(cards["s"].turn_duration, 0);
    }
}
