//! Public stdio/FFI contract. Isolate the process-wide hub from other tests.
use agenthub::request;
use serde_json::json;

#[test]
fn only_the_current_view_can_skip_a_snapshot() {
    let initial = request(json!({"op":"snapshot"}));
    let read = |revision| request(json!({"op":"snapshot","ifRevision":revision}));
    assert!(request(json!({"op":"demo","enabled":true}))["ok"] == true);
    let full = read(initial["revision"].clone());
    assert_eq!(full["demo"], true);
    let ask = full["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["status"] == "question")
        .unwrap();
    assert_eq!(full["pet"]["state"], "question");
    assert_eq!(full["pet"]["id"], ask["id"]);
    assert_eq!(full["pet"]["request"], ask["request"]);
    let version = full["revision"].clone();
    let short = json!({"ok":true,"unchanged":true});
    for _ in 0..100 {
        assert_eq!(read(version.clone()), short);
    }
    let normal = request(json!({"op":"snapshot"}));
    assert_eq!(normal["sessions"], full["sessions"]);
    assert_eq!(read(json!("unknown"))["sessions"], full["sessions"]);
    println!(
        "demo snapshot = {} bytes, same revision = {} bytes",
        full.to_string().len(),
        short.to_string().len()
    );
    assert_eq!(
        request(json!({"op":"send","id":ask["id"],"text":"重试 3 次","request":ask["request"]}))
            ["ok"],
        true
    );
    let changed = read(version);
    assert!(changed["revision"].as_u64().unwrap() > full["revision"].as_u64().unwrap());
    assert!(changed["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["request"] != ask["request"]));
    assert_eq!(changed["pet"]["state"], "approval");
    assert_eq!(changed["pet"]["pose"], 7);
    let approval = &changed["pet"];
    assert_eq!(
        request(
            json!({"op":"approve", "id":approval["id"],"request":approval["request"],"allow":true})
        )["ok"],
        true
    );
    let done = read(changed["revision"].clone());
    assert_eq!(done["pet"]["state"], "done");
    assert_eq!(done["pet"]["pose"], 5);
    assert_eq!(done["pet"]["id"], approval["id"]);
    assert_eq!(done["pet"]["running"], 1);
    assert_eq!(read(done["revision"].clone()), short);
    // Expiry must wake a coalescing client without a provider update.
    let start = std::time::Instant::now();
    let restored = loop {
        let r = read(done["revision"].clone());
        if r["unchanged"] != true {
            break r;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(12));
        std::thread::sleep(std::time::Duration::from_millis(40));
    };
    assert!(start.elapsed() >= std::time::Duration::from_secs(5));
    assert_eq!(restored["pet"]["state"], "running");
    assert_eq!(restored["pet"]["pose"], 1);
    assert_eq!(restored["alertSeq"], done["alertSeq"]);
    assert_eq!(request(json!({"op":"demo","enabled":false}))["ok"], true);
    assert_eq!(read(changed["revision"].clone())["sessions"], json!([]));
    assert_eq!(
        request(json!({"op":"refresh","agent":"not-a-provider"}))["ok"],
        false
    );
}
