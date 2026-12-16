use super::*;
const ID: &str = "sess_z01";
const CLIENT: &str = "zcode-desktop-live";
pub(super) fn fixture() -> Hub {
    let (stop, _) = mpsc::channel();
    let (timer, _) = mpsc::channel();
    let mut h = Hub {
        watch: Some(Watch {
            stop,
            join: thread::spawn(|| {}),
            _timer: timer,
        }),
        ..Hub::default()
    };
    h.desktop.timer = true;
    let cwd = std::env::current_dir().unwrap();
    assert!(register(&mut h,ZC,CLIENT,ztargets(&json!([
        {"sessionId":ID,"cwd":cwd,"targetKey":"a".repeat(32),"title":"地图任务","project":"底图","lastUser":"第一条","updated":now()-120,"status":"running"},
        {"sessionId":"sess_z02","cwd":cwd,"targetKey":"b".repeat(32),"title":"地图任务","project":"底图","updated":now()-300,"status":"done"}
    ])).unwrap()).is_some());
    h
}
fn send(h: &Hub) -> Value {
    let s = h.snapshot();
    let row = &s["sessions"][0];
    assert_eq!(row["sessionId"], ID);
    json!({"id":row["id"],"op":"send","request":row["request"],"text":"**下一步**\n请保留中文注释。"})
}
#[test]
fn delivery_uses_the_original_identity_and_is_never_replayed() {
    let mut h = fixture();
    let command = send(&h);
    let mut wrong = command.clone();
    wrong["id"] = h.snapshot()["sessions"][1]["id"].clone();
    assert!(h.submit(&wrong).is_err());
    assert!(h.submit(&command).is_ok());
    assert!(h.submit(&command).is_err());
    assert_eq!(h.snapshot()["sessions"][0]["delivery"], "pending");
    assert!(take(&mut h, ZC, "zcode-other")["job"].is_null());
    let j = &take(&mut h, ZC, CLIENT)["job"];
    assert_eq!(j["sessionId"], ID);
    assert_eq!(j["text"], command["text"]);
    assert!(take(&mut h, ZC, CLIENT)["job"].is_null());
    let mut acked = json!({"status":"accepted","requestId":j["requestId"],"sessionId":"sess_z02"});
    assert!(!ack(&mut h, ZC, CLIENT, &acked));
    acked["sessionId"] = json!(ID);
    assert!(ack(&mut h, ZC, CLIENT, &acked));
    assert!(!ack(&mut h, ZC, CLIENT, &acked));
    let r = &h.snapshot()["sessions"][0];
    assert_eq!(r["delivery"], "accepted");
    assert_eq!(r["lastUser"], command["text"]);
    assert!(h.submit(&command).is_err());
}
#[test]
fn changed_workspace_and_stop_watch_reject_unclaimed_jobs() {
    let mut h = fixture();
    let command = send(&h);
    assert!(h.submit(&command).is_ok());
    h.desktop
        .peers
        .get_mut(ZC)
        .unwrap()
        .sessions
        .get_mut(ID)
        .unwrap()["targetKey"] = json!("c".repeat(32));
    assert!(take(&mut h, ZC, CLIENT)["job"].is_null());
    assert_eq!(h.snapshot()["sessions"][0]["delivery"], "rejected");
    assert!(h.submit(&command).is_err());
    let another = send(&h);
    assert!(h.submit(&another).is_ok());
    assert!(h.select_demo(true).is_err());
    h.stop_watch();
    assert!(!h.desktop.sending());
    assert_eq!(take(&mut h, ZC, CLIENT)["ok"], false);
}
#[test]
fn missing_ack_remains_unknown_not_retried_or_counted_as_a_sent_message() {
    let mut h = fixture();
    let j = send(&h);
    h.submit(&j).unwrap();
    let sent = take(&mut h, ZC, CLIENT);
    h.desktop.jobs.front_mut().unwrap().until = Instant::now();
    expire(&mut h);
    let row = &h.snapshot()["sessions"][0];
    assert_eq!(row["delivery"], "unknown");
    assert_eq!(row["lastUser"], "第一条");
    assert!(!ack(&mut h, ZC, CLIENT, &sent["job"]));
    assert!(take(&mut h, ZC, CLIENT)["job"].is_null());
    assert!(h.submit(&j).is_err());
}
#[test]
fn connection_cannot_send_to_ide_or_ambiguous_transcript() {
    let mut h = fixture();
    assert!(register(&mut h, AG, "antigravity-host", HashMap::new()).is_some());
    let mut row = empty("obs");
    let key = "antigravity:local-ID";
    merge(
        &mut row,
        &json!({"sourceId":key,"status":"done","agent":"Antigravity","agyOrigin":"app"}),
        String::new(),
        true,
    );
    h.items.insert(
        "obs".into(),
        Entry {
            row,
            sender: None,
            key: Some(key.into()),
        },
    );
    assert!(target(&h, "obs").is_some());
    h.items.get_mut("obs").unwrap().row["status"] = json!("stale");
    assert!(target(&h, "obs").is_some());
    for origin in ["ide", "conflict", "unknown", "cli"] {
        h.items.get_mut("obs").unwrap().row["agyOrigin"] = json!(origin);
        assert!(target(&h, "obs").is_none());
    }
}

#[test]
fn stale_db_does_not_replace_a_verified_zcode_task_or_its_reply_target() {
    let mut h = fixture();
    let command = send(&h);
    let id = string(&command, "id");
    let initial = &h.items[id].row;
    let key = string(initial, "sourceId");
    let stale = json!({
        "agent": ZC, "sourceId": key, "cwd": initial["cwd"],
        "updated": now() - 660, "status": "stale", "readonly": true,
        "summary": "近期会话", "title": "旧标题", "lastUser": "旧提问",
        "tokens": 143, "costUsd": 0.35, "detail": "请在原客户端回复。"
    });
    let live = h.desktop.prefer_live(key, stale);
    assert_eq!(live["status"], "running");
    assert_eq!(live["lastUser"], "第一条");
    assert_eq!(live["title"], "地图任务");
    assert_eq!(live["updated"], initial["updated"]);
    assert!(live.get("targetKey").is_none());
    let row = &mut h.items.get_mut(id).unwrap().row;
    merge(row, &live, String::new(), true);
    set_route(row, "", String::new());
    let card = &h.snapshot()["sessions"][0];
    assert_eq!(card["tokens"], 143);
    assert_eq!(card["costUsd"], 0.35);
    assert_eq!(card["detail"], "");
    assert_eq!(card["relay"], "desktop");
    assert_eq!(card["request"], command["request"]);
    h.submit(&command).unwrap();
    assert_eq!(take(&mut h, ZC, CLIENT)["job"]["sessionId"], ID);
}

#[test]
fn zcode_workspace_conflicts_and_expired_peers_cannot_authorize_a_reply() {
    let mut h = fixture();
    let key = format!("zcode:{ID}");
    let stale = json!({"status":"stale", "sourceId":key, "cwd":"other-project"});
    assert_eq!(h.desktop.prefer_live(&key, stale.clone()), stale);
    let incomplete = h
        .desktop
        .prefer_live(&key, json!({"status":"stale", "sourceId":key, "cwd":""}));
    assert!(incomplete.get("cwd").is_none());
    let command = send(&h);
    h.desktop.peers.get_mut(ZC).unwrap().seen = Instant::now() - LEASE;
    let stale = json!({"status":"stale", "sourceId":key, "cwd":""});
    assert_eq!(h.desktop.prefer_live(&key, stale.clone()), stale);
    assert!(h.submit(&command).is_err());
}

#[test]
fn closed_or_child_rows_are_not_reintroduced_by_the_same_desktop_sample() {
    let mut h = fixture();
    let rows = h.desktop.peers[ZC].sessions.clone();
    let key = format!("zcode:{ID}");
    let second = "zcode:sess_z02";
    h.hidden_children.insert(key, now());
    h.desktop.dismiss("unrelated", &rows["sess_z02"]);
    h.items.clear();
    sync_rows(&mut h, &rows);
    assert!(h.items.is_empty());
    assert!(!h.desktop.suppressed(second, &json!({"updated":now()})));
    for key in ["antigravity:source", "opencode:source"] {
        h.desktop
            .dismiss("id", &json!({"sourceId":key,"updated":10}));
        assert!(h.desktop.suppressed(key, &json!({"updated":10})));
        assert!(!h.desktop.suppressed(key, &json!({"updated":11})));
    }
}

#[test]
fn one_bad_workspace_does_not_erase_other_tasks_but_an_ambiguous_id_is_blocked() {
    let cwd = std::env::current_dir().unwrap();
    let record = |id: &str, dir: &str| json!({"sessionId":id,"cwd":dir,"targetKey":"f".repeat(32)});
    let local = cwd.to_str().unwrap();
    let rows = ztargets(&json!([
        record(ID, local),
        record("sess_secondary", "relative"),
        record("sess_z.03", local),
        record("session_old.3", local),
        record(ID, "invalid"),
        record("sess_x..y", local)
    ]))
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.contains_key("sess_z.03") && rows.contains_key("session_old.3"));
}

#[test]
fn revocation_blocks_unclaimed_sends_and_diagnostics_are_sanitized() {
    let mut h = fixture();
    let cmd = send(&h);
    let data = json!({"version":"0.5.2","title":"PRIVATE","status":"grantRequired"});
    let before = h.desktop.peers[ZC].sessions.clone();
    h.submit(&cmd).unwrap();
    assert!(!diagnostics::problem(
        &mut h,
        ZC,
        "another-desktop",
        &data,
        "grantRequired"
    ));
    assert!(!diagnostics::problem(&mut h, ZC, CLIENT, &data, "PRIVATE"));
    assert!(diagnostics::problem(
        &mut h,
        ZC,
        CLIENT,
        &data,
        "grantRequired"
    ));
    let snap = h.snapshot();
    assert_eq!(snap["desktop"]["zcodeStatus"], "grantRequired");
    assert_eq!(snap["desktop"]["zcodeWritable"], 0);
    let note = string(&snap["desktop"], "diagnosis");
    for needle in [
        "PRIVATE",
        "地图任务",
        "第一条",
        ID,
        std::env::current_dir().unwrap().to_str().unwrap(),
    ] {
        assert!(!note.contains(needle));
    }
    assert_eq!(snap["sessions"][0]["delivery"], "rejected");
    assert!(snap["sessions"][0]["readonly"] == true);
    assert!(register(&mut h, ZC, CLIENT, before).is_some());
    diagnostics::online(&mut h, ZC, &data);
    assert!(take(&mut h, ZC, CLIENT)["job"].is_null());
    assert!(h.submit(&cmd).is_err());
    assert_eq!(h.snapshot()["desktop"]["zcodeWritable"], 2);
}

#[test]
fn focus_is_only_sent_to_zcode_and_does_not_itself_authorize_a_reply() {
    let mut h = fixture();
    let cmd = send(&h);
    let id = string(&cmd, "id");
    let signal = register(&mut h, ZC, CLIENT, HashMap::new()).unwrap();
    assert!(focus(&h).is_none());
    h.timeline.select(id, 32);
    refocus(&mut h);
    assert!(signal.try_recv().is_ok());
    assert_eq!(reply(&h, ZC, json!({"ok":true}))["focusSessionId"], ID);
    assert!(reply(&h, ZC, json!({"ok":false}))["focusSessionId"].is_null());
    assert!(reply(&h, AG, json!({"ok":true}))["focusSessionId"].is_null());
    diagnostics::online(
        &mut h,
        ZC,
        &json!({"diagnostics":[{"sessionId":ID,"reason":"archived"}]}),
    );
    let snap = h.snapshot();
    assert!(string(&snap["sessions"][0], "replyHint").contains("已归档"));
    assert!(h.submit(&cmd).is_err());
    h.stop_watch();
    assert!(focus(&h).is_none());
}

#[test]
fn original_zcode_question_never_becomes_a_plain_message() {
    let mut h = fixture();
    let ordinary = send(&h);
    let id = string(&ordinary, "id");
    let interaction = json!({"id":"f".repeat(32),"kind":"question","detail":"选一个","summary":"选一个","questionHeader":"选择",
        "options":["A","B"],"optionDescriptions":["第一项","第二项"],"canSkip":true,
        "canReturn":true,"deadlineMs":123,"skipHint":"无影响"});
    let rows = ztargets(&json!([{"sessionId":ID,"targetKey":"a".repeat(32),
        "cwd":std::env::current_dir().unwrap(),"interaction":interaction,"updated":now()}]))
    .unwrap();
    register(&mut h, ZC, CLIENT, rows).unwrap();
    let snap = h.snapshot();
    let q = &snap["sessions"][0];
    assert_eq!(q["id"], id);
    assert_eq!(q["status"], "question");
    assert_eq!(q["optionDescriptions"][0], "第一项");
    assert_eq!(q["relay"], "interaction");
    assert_ne!(q["canReturn"], true);
    assert!(q["deadlineMs"].is_null());
    assert!(string(q, "skipHint").contains("全部跳过将拒绝"));
    assert!(h
        .submit(&json!({"op":"returnNative","id":id,"request":q["request"]}))
        .is_err());
    assert!(h.submit(&ordinary).is_err());
    let mut answer = json!({"op":"send","id":id,"request":q["request"],"text":"C"});
    assert!(h.submit(&answer).is_err());
    answer["text"] = json!("B");
    assert!(h.submit(&answer).is_ok());
    assert!(h.submit(&answer).is_err());
    let issued = take(&mut h, ZC, CLIENT);
    let job = &issued["job"];
    assert_eq!(job["kind"], "answer");
    assert_eq!(job["interactionId"], interaction["id"]);
    assert_eq!(job["text"], "B");
    let acked = json!({"sessionId":ID,"requestId":job["requestId"],"status":"accepted"});
    assert!(ack(&mut h, ZC, CLIENT, &acked));
    let now = h.snapshot();
    assert_ne!(now["sessions"][0]["status"], "question");
    assert_ne!(now["sessions"][0]["lastUser"], "B");
    assert!(h.submit(&answer).is_err());
}

#[test]
fn zcode_sensitive_offer_is_never_actionable() {
    let mut card = json!({"id":"e".repeat(32),"kind":"approval","detail":"Read README.md","summary":"允许读取？"});
    assert!(interactions::card(&card).is_some());
    card["isSecret"] = json!(true);
    assert!(interactions::card(&card).is_none());
}

#[test]
fn zcode_resubscription_rotates_the_offer_even_for_the_same_request() {
    let mut h = fixture();
    let old = send(&h);
    let id = string(&old, "id");
    let show = |h: &mut Hub, offer: &str| {
        let rows = ztargets(&json!([{
            "sessionId":ID, "targetKey":"a".repeat(32), "status":"running",
            "cwd":std::env::current_dir().unwrap(), "updated":1,
            "interaction":{"id":"e".repeat(32),"offerId":offer,
                "kind":"approval","detail":"Read README.md","summary":"允许读取？"}
        }]))
        .unwrap();
        register(h, ZC, CLIENT, rows).unwrap();
        let row = &h.snapshot()["sessions"][0];
        json!({"op":"approve","id":id,"request":row["request"],"allow":true})
    };
    let first = show(&mut h, &"b".repeat(32));
    let second = show(&mut h, &"c".repeat(32));
    assert_ne!(first["request"], second["request"]);
    assert!(h.submit(&first).is_err());
    h.submit(&second).unwrap();
    let job = take(&mut h, ZC, CLIENT);
    assert_eq!(job["job"]["offerId"], "c".repeat(32));
    assert_eq!(job["job"]["interactionId"], "e".repeat(32));
    show(&mut h, &"d".repeat(32));
    assert!(!matches_target(&h, &h.desktop.jobs[0]));
    assert!(take(&mut h, ZC, CLIENT)["job"].is_null());
}

#[test]
fn zcode_attention_without_an_offer_preserves_native_confirmation() {
    let mut h = fixture();
    let ordinary = send(&h);
    let info = h
        .desktop
        .peers
        .get_mut(ZC)
        .unwrap()
        .sessions
        .get_mut(ID)
        .unwrap();
    info["needsAttention"] = json!(true);
    let snap = h.snapshot();
    assert_eq!(snap["sessions"][0]["readonly"], true);
    assert!(string(&snap["sessions"][0], "replyHint").contains("等待确认"));
    assert!(h.submit(&ordinary).is_err());
}
