use agenthub::{process_hook, request};
use serde_json::{json, Value};
use std::{
    thread,
    time::{Duration, Instant},
};

#[test]
fn desktop_assets_match_the_installed_version() {
    let version = env!("CARGO_PKG_VERSION");
    let market: Value = serde_json::from_str(include_str!(
        "../integrations/zcode/.claude-plugin/marketplace.json"
    ))
    .unwrap();
    let plugin: Value = serde_json::from_str(include_str!(
        "../integrations/zcode/plugins/agenthub-zcode/.zcode-plugin/plugin.json"
    ))
    .unwrap();
    assert_eq!(market["plugins"][0]["version"], version);
    assert_eq!(plugin["version"], version);
    assert!(
        include_str!("../integrations/zcode/plugins/agenthub-zcode/extension.mjs")
            .contains(&format!("const VERSION = '{version}';"))
    );
    let rc = include_str!("../assets/AgentHub.rc");
    let numeric = version.replace('.', ",");
    for field in ["FileVersion", "ProductVersion"] {
        assert!(rc.contains(&format!("{} {numeric},0", field.to_uppercase())));
        assert!(rc.contains(&format!(r#"VALUE "{field}", "{version}""#)));
    }
}

fn snap() -> Value {
    request(json!({"op":"snapshot"}))
}
fn set_mode(enabled: bool) {
    assert_eq!(request(json!({"op":"demo","enabled":enabled}))["ok"], true)
}
fn click(r: &Value, s: &str) -> Value {
    json!({"op":"send","id":r["id"],"request":r["request"],"text":s})
}
#[test]
fn same_project_never_redirects_or_repeats_an_answer() {
    let s = snap();
    assert_eq!(s["sessions"], json!([]));
    assert_eq!(s["watching"], false);
    assert_eq!(
        request(json!({"op":"start","cwd":"relative","text":"unsafe"}))["ok"],
        false
    );
    set_mode(true);
    let d = snap();
    let rows = &d["sessions"];
    assert_eq!(rows.as_array().unwrap().len(), 4);
    let q = &rows[0];
    let a = &rows[1];
    assert_eq!(q["project"], a["project"]);
    assert_ne!(q["id"], a["id"]);
    assert_eq!(request(json!({"op":"watch","enabled":true}))["ok"], false);
    assert_eq!(request(click(q, "  "))["ok"], false);
    assert_eq!(request(click(a, "yes"))["ok"], false);
    assert_eq!(request(click(&rows[2], "write"))["ok"], false);
    assert_eq!(request(click(&rows[3], "send"))["ok"], false);
    assert_eq!(
        request(json!({"op":"approve","request":a["request"],"id":a["id"]}))["ok"],
        false
    );
    assert_eq!(
        request(json!({"op":"approve","request":q["request"],"id":a["id"],"allow":true}))["ok"],
        false
    );
    assert_eq!(request(json!({"op":"dismiss","id":q["id"]}))["ok"], false);
    let cmd = click(q, "请保留缓存");
    let handles = (0..12)
        .map(|_| {
            let c = cmd.clone();
            thread::spawn(move || request(c)["ok"] == true)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        handles
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(|x| *x)
            .count(),
        1
    );
    let d2 = snap();
    let rows2 = d2["sessions"].as_array().unwrap();
    assert_eq!(rows2[0]["status"], "approval");
    assert_eq!(rows2[0]["id"], a["id"]);
    let t = rows2.iter().find(|r| r["id"] == q["id"]).unwrap();
    assert_eq!(t["canReply"], true);
    assert_ne!(q["request"], t["request"]);
    assert_eq!(request(click(t, "请继续"))["ok"], true);
    let reject = json!({"op":"approve","request":a["request"],"id":a["id"],"allow":false});
    assert_eq!(request(reject.clone())["ok"], true);
    assert_eq!(request(reject)["ok"], false);
    assert_eq!(
        process_hook(json!({"hook_event_name":"Stop","cwd":"/tmp","session_id":"ignored"})),
        json!({})
    );
    set_mode(false);
    assert_eq!(snap()["sessions"], json!([]));
    set_mode(true);
    assert_eq!(request(cmd)["ok"], false);
    set_mode(false);
    // Two real hook calls have the same cwd and different request channels.
    let hooks=["source-a","source-b"].map(|sid|thread::spawn(move||{
    process_hook(json!({"hook_event_name":"PermissionRequest","session_id":sid,"cwd":"/tmp/MindGIS","tool_name":"Read","tool_input":{"file_path":format!("/tmp/{}.csv",sid)}}))
 }));
    let now = Instant::now();
    let cards = loop {
        let data = snap();
        let s = data["sessions"].as_array().unwrap();
        if s.len() == 2 && s.iter().all(|r| r["status"] == "approval") {
            break s.to_owned();
        }
        assert!(now.elapsed() < Duration::from_secs(3), "{data}");
        thread::sleep(Duration::from_millis(10))
    };
    assert_eq!(request(json!({"op":"demo","enabled":true}))["ok"], false);
    for r in &cards {
        let allow = r["detail"].as_str().unwrap().contains("source-b.csv");
        let decision = json!({"op":"approve","request":r["request"],"id":r["id"],"allow":allow});
        assert_eq!(request(decision.clone())["ok"], true);
        assert_eq!(request(decision)["ok"], false)
    }
    for (h, want) in hooks.into_iter().zip(["deny", "allow"]) {
        let out = h.join().unwrap();
        assert_eq!(
            out["hookSpecificOutput"]["decision"]["behavior"], want,
            "{out}"
        )
    }
}
