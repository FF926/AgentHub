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
