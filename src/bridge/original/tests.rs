use super::*;
const SID: &str = "8debe729-0043-4ef0-a017-b1611b72e723";
const TURN: &str = "e2442dd9-bf39-44c5-8ee9-ef31f29b101d";

fn entry() -> Hub {
    let mut hub = Hub::default();
    let (stop, _) = mpsc::channel();
    let (timer, _) = mpsc::channel();
    hub.watch = Some(Watch {
        stop,
        join: thread::spawn(|| {}),
        _timer: timer,
    });
    let key = format!("codex:{SID}");
    let mut row = json!({"id":"original","agent":"Codex","cwd":std::env::current_dir().unwrap(),
        "sourceId":key,"sessionId":"","turnId":TURN,"identityProbe":true,"status":"running"});
    assert_eq!(route(&row), "verify");
    set_route(&mut row, "verify", "open".into());
    hub.items.insert(
        "original".into(),
        Entry {
            row,
            key: Some(key),
            sender: None,
        },
    );
    hub
}
fn req(h: &Hub) -> Value {
    json!({"id":"original","request":h.items["original"].row["request"]})
}
fn check(h: &mut Hub) -> Ticket {
    let j = req(h);
    reserve(h, &j, false).unwrap()
}
fn evidence(t: &Ticket) -> VerifiedThread {
    VerifiedThread {
        cwd: t.cwd.clone(),
        session_id: SID.into(),
        turn_id: TURN.into(),
        status: "running",
        live_turn: false,
        native_queue: true,
        writer_open: true,
    }
}

fn borrowed() -> (Hub, Connection, String) {
    let mut h = entry();
    let t = check(&mut h);
    let mut v = evidence(&t);
    v.status = "done";
    v.writer_open = false;
    finish(&mut h, &t, Ok(Receipt::Checked(v)));
    let row = &mut h.items.get_mut("original").unwrap().row;
    let c = claim(row, "original", "hello".into());
    h.timeline.select("original", 32);
    assert!(borrow(&mut h, &c.id, "different directory", SID).is_err());
    let (live, shadow) = borrow(&mut h, &c.id, &c.cwd, SID).unwrap();
    assert_eq!(live.id, "original");
    assert_eq!(h.cards().len(), 1);
    assert!(h.visible(&live.id) && !h.visible(&shadow));
    assert_eq!(h.items[&live.id].row["sessionId"], SID);
    assert!(h.items[&live.id].row["verified"].is_null());
    assert!(borrow(&mut h, &c.id, &c.cwd, SID).is_err());
    (h, live, shadow)
}

#[test]
fn borrowed_writer_returns_only_its_current_turn_and_expires_old_grants() {
    const NEXT: &str = "e2442dd9-bf39-44c5-8ee9-ef31f29b101e";
    let (mut h, live, shadow) = borrowed();
    let patch = json!({"status":"done","previousTurn":TURN,"turnId":NEXT,
                      "lastAssistant":"answer","readonly":true});
    restore(&mut h, &live.id, &shadow, patch.clone()).unwrap();
    assert!(matches!(
        live.rx.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
    assert_eq!(h.items.len(), 1);
    let row = &h.items[&live.id].row;
    assert_eq!(row["id"], "original");
    assert_eq!(row["lastAssistant"], "answer");
    assert_eq!(row["turnId"], NEXT);
    assert_eq!(row["relay"], "resume");
    assert!(row["verified"].is_null() && row["verifiedTurn"].is_null());
    assert_eq!(h.timeline.focused_id(), Some("original"));
    assert!(restore(&mut h, &live.id, &shadow, patch.clone()).is_none());

    let (mut h, live, shadow) = borrowed();
    let row = &mut h.items.get_mut(&shadow).unwrap().row;
    row["turnId"] = json!("a-newer-turn");
    row["status"] = json!("running");
    restore(&mut h, &live.id, &shadow, patch).unwrap();
    let row = &h.items[&live.id].row;
    assert_eq!(row["turnId"], "a-newer-turn");
    assert_eq!(row["relay"], "queue");
    assert!(row["lastAssistant"].is_null());
}

#[test]
fn timeout_and_interruption_drop_the_writer_without_replaying_the_send() {
    for patch in [
        json!({"status":"error","summary":"timeout"}),
        json!({"status":"cancelled","summary":"interrupted"}),
        Value::Null,
    ] {
        let (mut h, live, shadow) = borrowed();
        restore(&mut h, &live.id, &shadow, patch).unwrap();
        assert!(matches!(
            live.rx.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        let row = &h.items[&live.id].row;
        assert_eq!(row["relay"], "verify");
        assert_eq!(row["canReply"], false);
        assert!(row["verified"].is_null());
        assert!(nonempty(row, "verifyError").is_some());
        assert!(h.queued.is_empty());
    }
}

#[test]
fn disabling_observation_keeps_the_active_turn_without_reviving_a_log_card() {
    let (mut h, live, shadow) = borrowed();
    h.stop_watch();
    assert!(matches!(live.rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    let patch = json!({"status":"done","readonly":true,"summary":"finished"});
    assert!(restore(&mut h, &live.id, &shadow, patch).is_none());
    assert_eq!(h.items.len(), 1);
    assert!(h.items[&live.id].key.is_none() && h.items[&live.id].sender.is_none());
    assert_eq!(h.items[&live.id].row["canReply"], false);
}

#[test]
fn verification_and_submission_require_distinct_one_shot_actions() {
    let mut h = entry();
    let first = req(&h);
    assert!(reserve(&mut h, &first, true).is_err());
    let t = check(&mut h);
    assert!(reserve(&mut h, &first, false).is_err());
    finish(&mut h, &t, Ok(Receipt::Checked(evidence(&t))));
    assert_eq!(h.items["original"].row["relay"], "enqueue");
    assert!(reserve(&mut h, &first, true).is_err());
    let next = req(&h);
    let send = reserve(&mut h, &next, true).unwrap();
    assert_eq!(send.turn.as_deref(), Some(TURN));
    assert!(reserve(&mut h, &next, true).is_err());
    finish(
        &mut h,
        &send,
        Ok(Receipt::Submitted(Submission::Queued("receipt".into()))),
    );
    assert_eq!(h.items["original"].row["relay"], "delivered");
    let again = req(&h);
    assert!(reserve(&mut h, &next, true).is_err());
    assert!(reserve(&mut h, &again, false).is_err());
    let follow = reserve(&mut h, &again, true).unwrap();
    assert!(reserve(&mut h, &again, true).is_err());
    finish(
        &mut h,
        &follow,
        Ok(Receipt::Submitted(Submission::Steered("next".into()))),
    );
    let row = &h.items["original"].row;
    assert_eq!(row["canReply"], true);
    assert_eq!(row["canText"], true);
    assert_eq!(row["readonly"], false);
    assert_eq!(row["relay"], "delivered");
    assert_eq!(row["replyHint"], "");
    assert_eq!(row["verifiedTurn"], TURN);
    assert_eq!(row["submissionId"], "next");
}
#[test]
fn validation_rejects_wrong_cwd_wrong_thread_and_invalid_turn() {
    for key in ["session", "cwd", "turn"] {
        let mut h = entry();
        let t = check(&mut h);
        let mut v = evidence(&t);
        match key {
            "session" => v.session_id = "another-thread".into(),
            "cwd" => v.cwd = "another-project".into(),
            _ => v.turn_id = "a-new-turn".into(),
        }
        finish(&mut h, &t, Ok(Receipt::Checked(v)));
        let r = &h.items["original"].row;
        assert_eq!(r["relay"], "verify");
        assert_eq!(r["canReply"], false);
        assert!(!r["verifyError"].as_str().unwrap().is_empty());
    }
}
#[test]
fn quota_updates_keep_drafts_but_new_turns_invalidate_them() {
    let mut h = entry();
    let t = check(&mut h);
    finish(&mut h, &t, Ok(Receipt::Checked(evidence(&t))));
    let original = &h.items["original"].row;
    let mut row = original.clone();
    invalidate(&mut row);
    row["sessionId"] = json!("");
    row["weekly"] = json!(86);
    assert!(reconcile(&mut row, original));
    assert_eq!(row["request"], original["request"]);
    assert_eq!(row["sessionId"], SID);
    row["turnId"] = json!("different");
    invalidate(&mut row);
    assert!(!reconcile(&mut row, original));
    assert!(row["verified"].is_null());
    assert_eq!(row["canReply"], false);
}
#[test]
fn closed_observers_and_conflicting_transcripts_never_gain_authority() {
    let mut h = entry();
    let t = check(&mut h);
    h.stop_watch();
    finish(&mut h, &t, Ok(Receipt::Checked(evidence(&t))));
    assert!(h.items.is_empty());
    let mut h = entry();
    let r = &mut h.items.get_mut("original").unwrap().row;
    r["sessionId"] = json!("conflict");
    assert_eq!(route(r), "");
    assert_eq!(target(r), None);
}
#[test]
fn only_a_live_writer_can_own_the_official_queue() {
    for (supported, writer, phase, expected) in [
        (true, false, "done", "resume"),
        (true, true, "done", "enqueue"),
        (false, true, "running", "queue"),
    ] {
        let mut h = entry();
        let t = check(&mut h);
        let mut v = evidence(&t);
        v.writer_open = writer;
        v.native_queue = supported;
        v.status = phase;
        finish(&mut h, &t, Ok(Receipt::Checked(v)));
        assert_eq!(h.items["original"].row["relay"], expected);
    }
}

#[test]
fn writer_owned_queue_remains_selected_when_same_turn_finishes() {
    let mut h = entry();
    let t = check(&mut h);
    finish(&mut h, &t, Ok(Receipt::Checked(evidence(&t))));
    let original = &h.items["original"].row;
    let mut row = original.clone();
    invalidate(&mut row);
    row["status"] = json!("done");
    assert!(reconcile(&mut row, original));
    assert_eq!(row["relay"], "enqueue");
    assert_eq!(row["request"], original["request"]);
}

#[test]
fn live_owner_does_not_need_a_separate_queue_or_writer_lock() {
    let mut h = entry();
    let t = check(&mut h);
    let mut v = evidence(&t);
    v.native_queue = false;
    v.writer_open = false;
    v.live_turn = true;
    finish(&mut h, &t, Ok(Receipt::Checked(v)));
    let j = req(&h);
    let ticket = reserve(&mut h, &j, true).unwrap();
    assert_eq!(ticket.turn.as_deref(), Some(TURN));
    finish(&mut h, &ticket, Err("no receipt".into()));
    let row = &h.items["original"].row;
    assert_eq!(row["relay"], "verify");
    assert_eq!(row["verifyError"], "no receipt");
    assert!(h.queued.is_empty());
}

#[test]
fn ordinary_reply_tracks_new_turn_but_never_another_target_or_request() {
    const NEXT: &str = "e2442dd9-bf39-44c5-8ee9-ef31f29b101e";
    let mut h = entry();
    let t = check(&mut h);
    let mut v = evidence(&t);
    v.turn_id = NEXT.into();
    finish(&mut h, &t, Ok(Receipt::Checked(v)));
    assert_eq!(h.items["original"].row["verifiedTurn"], NEXT);
    let j = req(&h);
    let t = reserve(&mut h, &j, true).unwrap();
    assert!(!bind_write(&mut h, &t, "unknown", "running"));
    assert!(!bind_write(&mut h, &t, TURN, "approval"));
    assert!(bind_write(&mut h, &t, TURN, "running"));
    assert_eq!(h.items["original"].row["verifiedTurn"], TURN);
    h.items.get_mut("original").unwrap().row["cwd"] = json!("other");
    assert!(!bind_write(&mut h, &t, TURN, "running"));
    h.items.get_mut("original").unwrap().row["cwd"] = json!(t.cwd);
    h.items.get_mut("original").unwrap().row["request"] = json!("replaced");
    assert!(!bind_write(&mut h, &t, TURN, "running"));
}

#[test]
fn sending_and_queued_are_visible_before_the_log_advances_without_fake_completion() {
    let mut h = entry();
    let t = check(&mut h);
    let mut v = evidence(&t);
    v.status = "done";
    finish(&mut h, &t, Ok(Receipt::Checked(v)));
    h.items.get_mut("original").unwrap().row["turnDurationSec"] = json!(174);
    let j = req(&h);
    let send = reserve(&mut h, &j, true).unwrap();
    let mut view = h.items["original"].row.clone();
    decorate_activity(&mut view);
    assert_eq!(view["liveActivity"], "正在发送消息");
    assert!(view.get("turnDurationSec").is_none());
    finish(&mut h, &send, Ok(Receipt::Submitted(Submission::Queued("ok".into()))));
    let mut view = h.items["original"].row.clone();
    decorate_activity(&mut view);
    assert_eq!(view["status"], "done");
    assert_eq!(view["liveActivity"], "已排队，等待原会话开始");
    assert_eq!(view["request"], h.items["original"].row["request"]);
    assert_eq!(h.items["original"].row["turnDurationSec"], 174);
}

#[test]
fn log_work_time_survives_receipt_for_the_same_turn() {
    let (mut h, live, shadow) = borrowed();
    let row = &mut h.items.get_mut(&shadow).unwrap().row;
    row["turnId"] = json!("e2442dd9-bf39-44c5-8ee9-ef31f29b101e");
    row["status"] = json!("done");
    row["turnDurationSec"] = json!(174);
    let patch = json!({"status":"done","turnId":row["turnId"],"previousTurn":TURN,"turnDurationSec":184});
    restore(&mut h, &live.id, &shadow, patch).unwrap();
    assert_eq!(h.items[&live.id].row["turnDurationSec"], 174);
}

#[test]
fn search_is_exclusive_to_the_open_running_chat() {
    for state in ["done", "stale", "question", "approval", "running", "error"] {
        let mut row = json!({"status":state,"agent":"Codex","liveActivity":"正在搜索网页 · 样例"});
        let mut closed = row.clone();
        decorate_activity(&mut closed);
        assert!(closed.get("liveActivity").is_none());
        row["history"] = json!([]);
        decorate_activity(&mut row);
        assert_eq!(row["liveActivity"].is_string(), state == "running");
        row["inputSignal"] = json!(true);
        decorate_activity(&mut row);
        assert!(row.get("liveActivity").is_none());
    }
}
