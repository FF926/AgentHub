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
    assert_eq!(request(json!({"op":"demo","enabled":false}))["ok"], true);
    assert_eq!(read(changed["revision"].clone())["sessions"], json!([]));
    assert_eq!(
        request(json!({"op":"refresh","agent":"not-a-provider"}))["ok"],
        false
    );
}
