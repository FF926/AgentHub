use super::*;

fn seed(h: &mut Hub, id: &str, agent: &str, key: &str, observed: bool) {
    let mut row = empty(id);
    merge(
        &mut row,
        &json!({"agent":agent,"sourceId":key,"cwd":"/work/gis","project":"gis","title":"校验影像",
            "lastUser":"继续","status":"done","updated":11,"tokens":360}),
        String::new(),
        true,
    );
    h.items.insert(
        id.into(),
        Entry {
            key: observed.then(|| key.into()),
            sender: None,
            row,
        },
    );
}
fn notice(h: &mut Hub, agent: &str, key: &str) {
    h.notice_card(
        agent,
        "/work/gis",
        "gis",
        &json!({
            "sourceId":key,"status":"done","liveHook":true,"summary":"本轮完成"
        }),
    );
}
fn only(h: &Hub) -> Value {
    let mut snap = h.snapshot();
    let rows = snap["sessions"].as_array_mut().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = rows.pop().unwrap();
    assert!(h.visible(text(&row, "id")));
    row
}

#[test]
fn repeated_stop_keeps_one_read_only_card_and_no_pending_channel() {
    for (agent, key) in [
        ("ZCode", "zcode:sess_a"),
        ("Antigravity", "antigravity:a"),
        ("Claude Code", "claude:a"),
    ] {
        let mut h = Hub::default();
        notice(&mut h, agent, key);
        let before = only(&h);
        let revision = h.revision;
        notice(&mut h, agent, key);
        assert_eq!(h.items.len(), 1);
        assert_eq!(h.revision, revision);
        assert_eq!(only(&h), before);
        assert_eq!(before["readonly"], true);
        assert_eq!(before["request"], "");
        assert!(before["hookAt"].is_u64());
        assert!(h.items.values().all(|e| e.sender.is_none()));

        seed(&mut h, "disk", agent, key, true);
        let merged = only(&h);
        assert_eq!(merged["id"], "disk");
        assert_eq!(merged["title"], "校验影像");
        assert_eq!(merged["hookAt"], before["hookAt"]);
        assert_eq!(merged["lastUser"], "继续");
        let snap = h.snapshot();
        let inventory = snap["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["agent"] == agent)
            .unwrap();
        assert_eq!(inventory["sessions"], 1);
        assert_eq!(inventory["tokens"], 360);
        h.apply(&json!({"id":"disk","op":"dismiss"})).unwrap();
        assert!(h.items.is_empty());
        if agent != "Claude Code" {
            assert!(h.desktop.suppressed(key, &json!({"updated":11})));
            assert!(!h.desktop.suppressed(key, &json!({"updated":now()+10})));
        }
    }
}

#[test]
fn only_a_full_source_id_can_match_even_for_identical_titles_and_prompts() {
    let mut h = Hub::default();
    for (id, source) in [
        ("left", "codex:1234abcd11111111"),
        ("right", "codex:abcd123411111111"),
        ("first-empty", ""),
        ("second-empty", ""),
        ("first-partial", "codex:ab…"),
        ("second-partial", "codex:ab…"),
    ] {
        seed(&mut h, id, "Codex", source, false);
    }
    seed(
        &mut h,
        "different-client",
        "Claude Code",
        "claude:1234abcd11111111",
        true,
    );
    assert_eq!(h.cards().len(), 7);
    seed(
        &mut h,
        "old-connection",
        "Codex",
        "codex:1234abcd11111111",
        false,
    );
    assert_eq!(h.cards().len(), 7);
}

#[test]
fn live_resume_then_exit_keeps_the_verified_native_card_with_its_own_nonce() {
    let mut h = Hub::default();
    let source = "codex:12340000-0000-7000-8000-000000000001";
    seed(&mut h, "local", "Codex", source, true);
    set_route(
        &mut h.items.get_mut("local").unwrap().row,
        "resume",
        "native-nonce".into(),
    );
    let native = only(&h);
    seed(&mut h, "client", "Codex", source, false);
    let (tx, _rx) = mpsc::channel();
    let live = h.items.get_mut("client").unwrap();
    live.sender = Some(tx);
    live.row["title"] = json!("");
    live.row["tokens"] = json!(100);
    live.row["request"] = json!("client-nonce");
    let during = only(&h);
    assert_eq!(during["id"], "client");
    assert_eq!(during["request"], "client-nonce");
    assert_eq!(during["title"], "校验影像");
    assert_eq!(during["tokens"], 360);
    assert!(!h.visible("local"));
    h.close_connection("client");
    assert_eq!(only(&h), native);
    assert!(h
        .submit(&json!({"id":"client","op":"send","request":"client-nonce","text":"继续"}))
        .is_err());
    h.apply(&json!({"id":"local","op":"dismiss"})).unwrap();
    assert!(h.cards().is_empty());
}

#[test]
fn concurrent_actions_are_serialized_without_sharing_answers() {
    let mut h = Hub::default();
    let key = "claude:session";
    seed(&mut h, "local", "Claude Code", key, true);
    let [one, two] = [("b", 1), ("a", 2)].map(|(id, time)| {
        seed(&mut h, id, "Claude Code", key, false);
        let e = h.items.get_mut(id).unwrap();
        let (tx, rx) = mpsc::channel();
        e.sender = Some(tx);
        e.row["updated"] = json!(time);
        e.row["request"] = json!(id);
        e.row["status"] = json!("approval");
        e.row["liveHook"] = json!(true);
        e.row["readonly"] = json!(false);
        rx
    });
    assert_eq!(only(&h)["id"], "b");
    let approve = |id: &str| json!({"op":"approve","id":id,"request":id,"allow":false});
    assert!(h.apply(&approve("a")).is_err());
    h.apply(&approve("b")).unwrap();
    assert!(h.apply(&approve("b")).is_err());
    assert_eq!(
        one.try_recv().unwrap(),
        Action::Approve {
            request: "b".into(),
            allow: false
        }
    );
    assert!(two.try_recv().is_err());
    assert_eq!(only(&h)["id"], "a");
    h.apply(&approve("a")).unwrap();
    assert_eq!(
        two.try_recv().unwrap(),
        Action::Approve {
            request: "a".into(),
            allow: false
        }
    );
    h.close_connection("b");
    h.close_connection("a");
    assert_eq!(only(&h)["id"], "local");
}

#[test]
fn late_child_metadata_removes_existing_cards_and_blocks_later_notices() {
    let mut h = Hub::default();
    let key = "zcode:sess_child";
    seed(&mut h, "child", "ZCode", key, true);
    seed(&mut h, "parent", "ZCode", "zcode:sess_parent", true);
    notice(&mut h, "ZCode", key);
    h.hide_child(key);
    notice(&mut h, "ZCode", key);
    assert_eq!(h.items.len(), 1);
    assert_eq!(only(&h)["id"], "parent");
    h.stop_watch();
    assert!(h.hidden_children.is_empty());
}

#[test]
fn late_child_filtering_does_not_interrupt_an_active_managed_process() {
    let mut h = Hub::default();
    let key = "codex:other";
    seed(&mut h, "client", "Codex", key, false);
    let (tx, rx) = mpsc::channel();
    h.items.get_mut("client").unwrap().sender = Some(tx);
    h.hide_child(key);
    assert!(h.cards().is_empty());
    assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Empty));
    h.stop_watch();
    assert!(h.cards().is_empty());
    h.close_connection("client");
    assert!(h.items.is_empty());
}

#[test]
fn failed_resume_reports_the_problem_on_the_retryable_card() {
    let mut h = Hub::default();
    let source = "antigravity:session-1";
    seed(&mut h, "local", "Antigravity", source, true);
    h.items.get_mut("local").unwrap().row["agyOrigin"] = json!("cli");
    seed(&mut h, "client", "Antigravity", source, false);
    let (tx, _rx) = mpsc::channel();
    let child = h.items.get_mut("client").unwrap();
    child.sender = Some(tx);
    child.row["status"] = json!("error");
    child.row["summary"] = json!("找不到原会话");
    h.close_connection("client");
    let row = only(&h);
    assert_eq!(row["id"], "local");
    assert_eq!(row["relay"], "agyCheck");
    assert_eq!(row["verifyError"], "找不到原会话");
    assert_eq!(row["canReply"], false);
}

#[test]
fn ordinary_notification_and_failure_never_turn_an_old_done_card_into_a_new_completion() {
    let mut h = Hub::default();
    let mut alerts = crate::bridge::alerts::Stream::default();
    let source = "claude:q";
    seed(&mut h, "log", "Claude Code", source, true);
    let mut snapshot = h.snapshot();
    alerts.decorate(&mut snapshot, 1);
    assert_eq!(snapshot["alertSeq"], 0);
    for status in ["stale", "error"] {
        h.notice_card(
            "Claude Code",
            "/work/gis",
            "gis",
            &json!({"sourceId":source,"status":status,"liveHook":true,"summary":"普通通知"}),
        );
        let mut snapshot = h.snapshot();
        alerts.decorate(&mut snapshot, 1);
        assert_eq!(snapshot["alertSeq"], 0);
        assert!(snapshot["sessions"][0]["hookAt"].is_null());
    }
    h.notice_card("Claude Code","/work/gis","gis",&json!({"sourceId":source,"status":"stale","inputSignal":true,"liveHook":true,"summary":"等待输入"}));
    let mut snapshot = h.snapshot();
    alerts.decorate(&mut snapshot, 1);
    assert_eq!(snapshot["alerts"][0]["kind"], "waiting");
    let row = &snapshot["sessions"][0];
    assert_eq!(row["status"], "question");
    assert_eq!(row["nativePending"], true);
    assert_eq!(row["request"], "");
    assert_eq!(row["readonly"], true);
    assert!(!review::actionable(row));
}
