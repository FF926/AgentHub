use super::*;
const ID: &str = "sess_z01";
const CLIENT: &str = "zcode-desktop-live";
fn fixture() -> Hub {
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
    for origin in ["ide", "conflict", "unknown", "cli"] {
        h.items.get_mut("obs").unwrap().row["agyOrigin"] = json!(origin);
        assert!(target(&h, "obs").is_none());
    }
}
