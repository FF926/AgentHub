//! Run the desktop JSON protocol in real child processes. Every profile,
//! including the optional IPC listener, is confined to a fresh test folder.
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
};

struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("ah-pet-{:016x}", getrandom::u64().unwrap()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn config(&self) -> PathBuf {
        self.0
            .join(if cfg!(windows) {
                "AgentHub"
            } else {
                ".agenthub"
            })
            .join("companion.json")
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Hub(Child, BufReader<ChildStdout>);
impl Hub {
    fn start(root: &Path) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_agenthub"));
        cmd.current_dir(root).arg("--stdio").env_clear();
        for key in ["SYSTEMROOT", "WINDIR", "SYSTEMDRIVE", "COMSPEC", "PATHEXT"] {
            if let Some(v) = std::env::var_os(key) {
                cmd.env(key, v);
            }
        }
        for key in [
            "HOME",
            "USERPROFILE",
            "LOCALAPPDATA",
            "APPDATA",
            "PATH",
            "TMPDIR",
            "TMP",
            "TEMP",
        ] {
            cmd.env(key, root);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut hub = Self(child, stdout);
        hub.call(json!({"op":"init"}), true);
        hub
    }
    fn call(&mut self, command: Value, ok: bool) -> Value {
        let stream = self.0.stdin.as_mut().unwrap();
        writeln!(stream, "{command}").unwrap();
        stream.flush().unwrap();
        let mut line = String::new();
        assert_ne!(
            self.1.read_line(&mut line).unwrap(),
            0,
            "no reply for {command}"
        );
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["ok"], ok, "{command} → {reply}");
        reply
    }
    fn pet(&mut self) -> Value {
        self.call(json!({"op":"snapshot"}), true)["pet"].take()
    }
    fn set(&mut self, key: &str, value: Value) {
        self.call(json!({"op":"petSettings",key:value}), true);
    }
    fn stop(mut self) {
        self.call(json!({"op":"shutdown"}), true);
        assert!(self.0.wait().unwrap().success());
    }
}
impl Drop for Hub {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
fn import_demo_reset_and_restart_keep_the_selected_copy() {
    let home = Home::new();
    let path = home.0.join("薄荷心.json");
    let mut bytes = include_bytes!("../examples/otter-mint.json").to_vec();
    bytes.resize(16 * 1024, b' ');
    fs::write(&path, bytes).unwrap(); // The size limit is inclusive.
    let mut hub = Hub::start(&home.0);
    let initial = hub.pet();
    assert_eq!(initial["theme"], "classic");
    assert_eq!(initial["mode"], "auto");
    assert_eq!(initial["hasCustom"], false);
    hub.set("theme", json!("ocean"));
    assert_eq!(hub.pet()["name"], "海洋");
    hub.set("mode", json!("eco"));
    hub.set("importPath", json!(path));
    let mint = hub.pet();
    assert_eq!(mint["theme"], "custom");
    assert_eq!(mint["name"], "薄荷心");
    assert_eq!(mint["mode"], "eco");
    assert_eq!(mint["hasCustom"], true);
    assert!(mint["revision"].as_u64().unwrap() > initial["revision"].as_u64().unwrap());
    fs::remove_file(&path).unwrap();
    let original = fs::read(home.config()).unwrap();
    assert!(!String::from_utf8_lossy(&original).contains("薄荷心.json"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            home.config().metadata().unwrap().permissions().mode() & 0o077,
            0
        );
    }
    hub.call(json!({"op":"demo","enabled":true}), true);
    assert_eq!(hub.pet()["name"], "薄荷心");
    hub.set("theme", json!("berry"));
    hub.set("mode", json!("reduced"));
    assert_eq!(hub.pet()["name"], "莓果");
    fs::write(&path, include_bytes!("../examples/otter-apricot.json")).unwrap();
    hub.set("importPath", json!(path));
    assert_eq!(hub.pet()["name"], "杏子花");
    assert_eq!(fs::read(home.config()).unwrap(), original);
    hub.call(json!({"op":"demo","enabled":false}), true);
    assert_eq!(hub.pet()["name"], "薄荷心");
    assert_eq!(hub.pet()["mode"], "eco");
    hub.stop();
    let mut hub = Hub::start(&home.0);
    assert_eq!(hub.pet()["name"], "薄荷心");
    assert_eq!(hub.pet()["mode"], "eco");
    hub.set("reset", json!(true));
    assert_eq!(hub.pet()["theme"], "classic");
    assert_eq!(hub.pet()["mode"], "auto");
    assert_eq!(hub.pet()["hasCustom"], true);
    hub.stop();
    let mut hub = Hub::start(&home.0);
    assert_eq!(hub.pet()["theme"], "classic");
    hub.set("theme", json!("custom"));
    assert_eq!(hub.pet()["name"], "薄荷心");
    hub.stop();
}

#[test]
fn invalid_imports_and_storage_failure_preserve_state() {
    let home = Home::new();
    let path = home.0.join("rejected.json");
    let mut hub = Hub::start(&home.0);
    hub.set("theme", json!("ocean"));
    let original = fs::read(home.config()).unwrap();
    let prior = hub.pet();
    for raw in [
        "{".into(),
        include_str!("../examples/otter-mint.json").replace("#8ED7C4", "#FF00FF"),
        include_str!("../examples/otter-mint.json").replacen('{', r#"{"cmd":"unsafe","#, 1),
        include_str!("../examples/otter-mint.json").replacen('{', r#"{"name":"duplicate","#, 1),
        {
            let sample = include_str!("../examples/otter-mint.json");
            format!("{}{}", sample, " ".repeat(16 * 1024 + 1 - sample.len()))
        },
    ] {
        fs::write(&path, raw).unwrap();
        hub.call(json!({"op":"petSettings","importPath":path}), false);
    }
    for v in [
        json!({"op":"petSettings","importPath":home.0}),
        json!({"op":"petSettings","importPath":"//server/share/not-local.json"}),
        json!({"op":"petSettings","theme":"custom"}),
        json!({"op":"petSettings","mode":"eco","reset":true}),
    ] {
        hub.call(v, false);
    }
    #[cfg(unix)]
    {
        let link = home.0.join("link.json");
        fs::write(&path, include_bytes!("../examples/otter-mint.json")).unwrap();
        std::os::unix::fs::symlink(&path, &link).unwrap();
        hub.call(json!({"op":"petSettings","importPath":link}), false);
        hub.call(json!({"op":"petSettings","importPath":"/dev/null"}), false);
    }
    assert_eq!(hub.pet()["revision"], prior["revision"]);
    assert_eq!(fs::read(home.config()).unwrap(), original);
    fs::remove_file(home.config()).unwrap();
    fs::create_dir(home.config()).unwrap();
    hub.call(json!({"op":"petSettings","mode":"reduced"}), false);
    assert_eq!(hub.pet()["mode"], prior["mode"]);
    assert_eq!(hub.pet()["theme"], prior["theme"]);
    assert!(home.config().is_dir());
    hub.stop();
    fs::remove_dir(home.config()).unwrap();
    fs::write(home.config(), b"{broken").unwrap();
    let mut hub = Hub::start(&home.0);
    assert_eq!(hub.pet()["theme"], "classic");
    assert_eq!(fs::read(home.config()).unwrap(), b"{broken");
    hub.stop();
}

#[test]
fn notification_settings_survive_restart_and_do_not_change_the_skin() {
    let home = Home::new();
    let mut hub = Hub::start(&home.0);
    hub.set("theme", json!("berry"));
    hub.stop();
    // Emulate the last version's on-disk format. Loading the file must not
    // silently reset the user's chosen palette.
    let mut saved: Value = serde_json::from_slice(&fs::read(home.config()).unwrap()).unwrap();
    saved.as_object_mut().unwrap().remove("notifications");
    fs::write(home.config(), serde_json::to_vec(&saved).unwrap()).unwrap();
    let mut hub = Hub::start(&home.0);
    assert_eq!(hub.pet()["theme"], "berry");
    let snapshot = |h: &mut Hub| h.call(json!({"op":"snapshot"}), true);
    let original = snapshot(&mut hub);
    assert_eq!(
        original["notifications"],
        json!({"effect":"breathe","banner":true,"popup":true,"sound":true,"popupWaiting":true,"popupDone":false,"showCounts":true,"showUsage":false,"island":true})
    );
    assert_eq!(original["alerts"], json!([]));
    let mut expected = original["notifications"].clone();
    for name in [
        "sound",
        "banner",
        "popup",
        "popupWaiting",
        "popupDone",
        "showCounts",
        "showUsage",
        "island",
    ] {
        let on = !expected[name].as_bool().unwrap();
        let mut edit = json!({"op":"notificationSettings"});
        edit[name] = json!(on);
        hub.call(edit, true);
        expected[name] = json!(on);
        assert_eq!(snapshot(&mut hub)["notifications"], expected);
    }
    for style in ["off", "breathe", "bounce"] {
        hub.call(json!({"op":"notificationSettings","effect":style}), true);
        expected["effect"] = json!(style);
        assert_eq!(snapshot(&mut hub)["notifications"], expected);
    }
    for j in [
        json!({"op":"notificationSettings","effect":"spin"}),
        json!({"op":"notificationSettings","effect":false}),
        json!({"op":"notificationSettings","popup":"false"}),
        json!({"op":"notificationSettings","banner":1}),
        json!({"op":"notificationSettings","sound":"yes"}),
        json!({"op":"notificationSettings","popupWaiting":true,"popupDone":false}),
        json!({"op":"notificationSettings","volume":true}),
    ] {
        hub.call(j, false);
    }
    assert_eq!(snapshot(&mut hub)["notifications"], expected);
    let disk = fs::read(home.config()).unwrap();
    hub.call(json!({"op":"demo","enabled":true}), true);
    hub.call(json!({"op":"notificationSettings","island":true}), true);
    assert_eq!(snapshot(&mut hub)["notifications"]["island"], true);
    hub.call(json!({"op":"notificationSettings","sound":true}), true);
    assert_eq!(snapshot(&mut hub)["notifications"]["sound"], true);
    hub.call(json!({"op":"demo","enabled":false}), true);
    assert_eq!(snapshot(&mut hub)["notifications"], expected);
    assert_eq!(fs::read(home.config()).unwrap(), disk);
    hub.stop();
    let mut hub = Hub::start(&home.0);
    assert_eq!(hub.pet()["theme"], "berry");
    assert_eq!(snapshot(&mut hub)["notifications"], expected);
    hub.set("reset", json!(true));
    assert_eq!(snapshot(&mut hub)["notifications"], expected);
    hub.stop();
}

#[test]
fn upgrade_from_partial_notification_profile_retains_opt_out() {
    let home = Home::new();
    let mut hub = Hub::start(&home.0);
    hub.set("theme", json!("berry"));
    hub.stop();
    let mut disk: Value = serde_json::from_slice(&fs::read(home.config()).unwrap()).unwrap();
    disk["notifications"] = json!({"sound":false,"popupWaiting":false,"popupDone":true,
        "island":false,"showCounts":false,"showUsage":true});
    fs::write(home.config(), serde_json::to_vec(&disk).unwrap()).unwrap();
    let mut hub = Hub::start(&home.0);
    let opts = hub.call(json!({"op":"snapshot"}), true)["notifications"].clone();
    assert_eq!(opts["popup"], true);
    assert_eq!(opts["banner"], true);
    assert_eq!(opts["effect"], "breathe");
    for (k, v) in disk["notifications"].as_object().unwrap() {
        assert_eq!(&opts[k], v);
    }
    assert_eq!(hub.pet()["theme"], "berry");
    hub.stop();
}

#[test]
fn display_options_validate_and_survive_restart() {
    let home = Home::new();
    let mut hub = Hub::start(&home.0);
    let mut display = hub.pet()["display"].take();
    assert_eq!(display["notch"], 1);
    assert_eq!(display["system"], 0);
    assert_eq!(display["breath_size"], 1);
    assert_eq!(display["breath_when"], 1);
    for (key, value) in [
        ("character", 4),
        ("action", 2),
        ("material", 1),
        ("breath_size", 2),
        ("breath_when", 3),
        ("dots", 0),
        ("notch", 0),
        ("enter", 3),
        ("leave", 2),
        ("dismiss", 3),
        ("system", 1),
    ] {
        hub.call(json!({"op":"displaySettings",key:value}), true);
        display[key] = json!(value);
    }
    for (key, value) in [
        ("character", 5),
        ("material", 3),
        ("breath_size", 3),
        ("breath_when", 4),
        ("system", 2),
        ("leave", -1),
        ("unknown", 0),
    ] {
        hub.call(json!({"op":"displaySettings",key:value}), false);
    }
    assert_eq!(hub.pet()["display"], display);
    hub.stop();
    let mut hub = Hub::start(&home.0);
    assert_eq!(hub.pet()["display"], display);
    hub.stop();
}
