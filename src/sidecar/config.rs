//! The owner marker lives in our own manifest. Do not claim someone else's
//! similarly named sidecar, or rewrite a partially parsed global config.
mod review;
pub use review::{install_review, remove_review, review_installed};
use serde_json::{json, Value};
use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

const NAME: &str = "agenthub-reply";
pub(super) const MARKER: &str = "reply-v1";
const CONFLICT: &str = "同名扩展或设置已被修改。为保留原配置，未覆盖。";
const MALFORMED: &str = "Antigravity 设置格式不兼容，未修改。请检查 config.json。";
const BLOCKED: &str = "无法安全访问 Antigravity 设置，请检查路径和权限。";
const CHANGED: &str = "Antigravity 设置正在变化，请稍后重试。";
const MAX_BYTES: u64 = 2 * 1024 * 1024;
static LOCK: Mutex<()> = Mutex::new(());

pub(super) fn home() -> Option<PathBuf> {
    env::var_os("GEMINI_CLI_HOME")
        .map(PathBuf::from)
        .filter(|v| v.is_absolute())
        .or_else(|| {
            env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|d| PathBuf::from(d).join(".gemini"))
        })
}

pub(crate) fn program() -> Result<PathBuf, String> {
    let path = env::current_exe().map_err(|_| BLOCKED)?;
    #[cfg(target_os = "macos")]
    let path = if path.parent().is_some_and(|p| p.ends_with("Contents/MacOS")) {
        path.with_file_name("agenthub-cli")
    } else {
        path
    };
    if !path.is_absolute() || !path.is_file() || path.to_str().is_none() {
        return Err("找不到 AgentHub 配套程序，请完整解压后重试。".into());
    }
    Ok(path)
}

fn manifest(program: &Path) -> Value {
    json!({
        "display_name":"AgentHub",
        "description":"将你在 AgentHub 确认发送的消息交给原 Antigravity App 会话。",
        "command":program,
        "args":["--antigravity-sidecar"],
        "restart_policy":"on-failure",
        "env":{"AGENTHUB_SIDECAR": MARKER}
    })
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>, String> {
    let meta = match path.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(BLOCKED.into()),
    };
    if meta.is_symlink() {
        return Err(BLOCKED.into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(BLOCKED.into());
        }
    }
    Ok(Some(meta))
}

pub(crate) fn directory(dir: &Path, create: bool) -> Result<(), String> {
    if !dir.is_absolute() || dir.components().any(|c| c == Component::ParentDir) {
        return Err(BLOCKED.into());
    }
    match metadata(dir)? {
        Some(m) if m.is_dir() => Ok(()),
        None if create => {
            let b = fs::DirBuilder::new();
            #[cfg(unix)]
            let mut b = b;
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            b.create(dir).map_err(|_| BLOCKED.into())
        }
        _ => Err(BLOCKED.into()),
    }
}

struct Files {
    global: PathBuf,
    own: PathBuf,
}
impl Files {
    fn open(base: &Path, create: bool) -> Result<Self, String> {
        let config = base.join("config");
        let sidecars = config.join("sidecars");
        let ours = sidecars.join(NAME);
        for dir in [base, &config, &sidecars, &ours] {
            directory(dir, create)?;
        }
        Ok(Self {
            global: config.join("config.json"),
            own: ours.join("sidecar.json"),
        })
    }
}

pub(crate) fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let Some(m) = metadata(path)? else {
        return Ok(None);
    };
    if !m.is_file() || m.len() > MAX_BYTES {
        return Err(BLOCKED.into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        libc::O_NOFOLLOW | libc::O_NONBLOCK,
    );
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0020_0000);
    let file = options.open(path).map_err(|_| BLOCKED)?;
    if !file.metadata().map_err(|_| BLOCKED)?.is_file() {
        return Err(BLOCKED.into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| BLOCKED)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(BLOCKED.into());
    }
    Ok(Some(bytes))
}

// Reject repeated JSON object keys, which Value would otherwise merge silently.
pub(crate) fn parse(bytes: &[u8]) -> Result<Value, String> {
    fn keys(v: &Value) -> usize {
        match v {
            Value::Object(m) => m.len() + m.values().map(keys).sum::<usize>(),
            Value::Array(a) => a.iter().map(keys).sum(),
            _ => 0,
        }
    }
    let value: Value = serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
        .map_err(|_| MALFORMED)?;
    let (mut quoted, mut slash, mut count) = (false, false, 0);
    for &c in bytes {
        if slash {
            slash = false;
        } else if quoted && c == b'\\' {
            slash = true;
        } else if c == b'"' {
            quoted = !quoted;
        } else if !quoted && c == b':' {
            count += 1;
        }
    }
    if !value.is_object() || keys(&value) != count {
        return Err(MALFORMED.into());
    }
    Ok(value)
}

pub(crate) fn encode(value: &Value) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|_| MALFORMED)?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_BYTES {
        return Err(MALFORMED.into());
    }
    Ok(bytes)
}

pub(crate) fn private_copy(path: &Path, bytes: &[u8], ext: &str) -> Result<PathBuf, String> {
    let name = path.with_extension(format!("json.agenthub-{}.{}", super::nonce()?, ext));
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut f = options.open(&name).map_err(|_| BLOCKED)?;
    if f.write_all(bytes).and_then(|_| f.sync_all()).is_err() {
        drop(f);
        let _ = fs::remove_file(&name);
        return Err(BLOCKED.into());
    }
    Ok(name)
}

/// Stage on the same filesystem. Recheck immediately before changing the name
/// so another editor's changes between reading and staging aren't overwritten.
pub(crate) fn replace(
    path: &Path,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
) -> Result<(), String> {
    if before == after {
        return if read(path)?.as_deref() == before {
            Ok(())
        } else {
            Err(CHANGED.into())
        };
    }
    let temp = after
        .map(|bytes| private_copy(path, bytes, "tmp"))
        .transpose()?;
    let result = (|| {
        if read(path)?.as_deref() != before {
            return Err(CHANGED.to_owned());
        }
        match &temp {
            Some(file) => fs::rename(file, path),
            None => fs::remove_file(path),
        }
        .map_err(|_| BLOCKED.to_owned())
    })();
    if let Some(name) = &temp {
        let _ = fs::remove_file(name);
    }
    result
}

fn update(base: &Path, executable: &Path, on: bool) -> Result<(), String> {
    let _lock = LOCK.lock().map_err(|_| CHANGED)?;
    let files = Files::open(base, on)?;
    let old_global = read(&files.global)?;
    let old_own = read(&files.own)?;
    let mut global = old_global
        .as_deref()
        .map(parse)
        .transpose()?
        .unwrap_or_else(|| json!({}));
    if global.get("sidecars").is_some_and(|v| !v.is_object()) {
        return Err(MALFORMED.into());
    }
    let previous = global["sidecars"].get(NAME);
    if let Some(old) = &old_own {
        let own = parse(old)?;
        let old_path = Path::new(own["command"].as_str().ok_or(CONFLICT)?);
        if !old_path.is_absolute() || own != manifest(old_path) {
            return Err(CONFLICT.into());
        }
    } else if previous.is_some()
        || !on
        || fs::read_dir(files.own.parent().ok_or(BLOCKED)?)
            .map_err(|_| BLOCKED)?
            .next()
            .is_some()
    {
        return Err(CONFLICT.into());
    }
    // App settings can attach the optional projectId field even for
    // send-only sidecars. Keep it on upgrade. Never change the target project.
    if let Some(entry) = previous {
        if !entry["enabled"].is_boolean()
            || entry.get("projectId").is_some_and(|p| !p.is_string())
            || entry
                .as_object()
                .is_none_or(|obj| obj.keys().any(|k| k != "enabled" && k != "projectId"))
        {
            return Err(CONFLICT.into());
        }
    }
    let config_changed = if on {
        let changed = previous.is_none_or(|v| v["enabled"] != true);
        global["sidecars"][NAME]["enabled"] = json!(true);
        changed
    } else if let Some(list) = global["sidecars"].as_object_mut() {
        let removed = list.remove(NAME).is_some();
        if list.is_empty() {
            global.as_object_mut().unwrap().remove("sidecars");
        }
        removed
    } else {
        false
    };
    let own = on.then(|| encode(&manifest(executable))).transpose()?;
    let next_global = if config_changed {
        Some(encode(&global)?)
    } else {
        old_global.clone()
    };
    if config_changed {
        if let Some(original) = &old_global {
            private_copy(&files.global, original, "bak")?;
        }
    }
    // Roll back our descriptor on a global-config race or failed write.
    replace(&files.own, old_own.as_deref(), own.as_deref())?;
    if let Err(err) = replace(&files.global, old_global.as_deref(), next_global.as_deref()) {
        replace(&files.own, own.as_deref(), old_own.as_deref())?;
        return Err(err);
    }
    if !on {
        let _ = fs::remove_dir(files.own.parent().unwrap());
    }
    Ok(())
}

fn enabled(base: &Path, executable: &Path) -> Result<bool, String> {
    let files = Files::open(base, false)?;
    let own = parse(&read(&files.own)?.ok_or(BLOCKED)?)?;
    let global = parse(&read(&files.global)?.ok_or(BLOCKED)?)?;
    let configured = Path::new(own["command"].as_str().ok_or(CONFLICT)?);
    if !configured.is_absolute()
        || own != manifest(configured)
        || global["sidecars"][NAME]["enabled"] != true
    {
        return Ok(false);
    }
    // The App can canonicalize paths before launch (macOS /private, Windows
    // verbatim paths). A different version's path must still require repair.
    Ok(configured == executable
        || fs::canonicalize(configured)
            .ok()
            .is_some_and(|path| fs::canonicalize(executable).is_ok_and(|current| current == path)))
}

pub(super) fn current() -> Result<bool, String> {
    enabled(&home().ok_or(BLOCKED)?, &program()?)
}

pub fn installed() -> bool {
    current().unwrap_or(false)
}

pub fn install() -> Result<String, String> {
    update(&home().ok_or(BLOCKED)?, &program()?, true)?;
    Ok("已启用原会话回复。请重启 Antigravity App，并保留 AgentHub 在当前目录。".into())
}

pub fn uninstall() -> Result<String, String> {
    update(&home().ok_or(BLOCKED)?, &program()?, false)?;
    Ok("已移除原会话回复扩展。请重启 Antigravity App。".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (PathBuf, Files, PathBuf) {
        let base = env::temp_dir().join(super::super::nonce().unwrap());
        let files = Files::open(&base, true).unwrap();
        let executable = base.join("Agent Hub").join("测试程序");
        (base, files, executable)
    }

    #[test]
    fn install_update_and_remove_preserve_other_clients_and_back_up_original() {
        let (base, files, path) = fixture();
        let original = br#"{ "hooks": {"test": 1}, "sidecars":{"other":{"enabled":true,"projectId":"demo:01"}}}"#;
        fs::write(&files.global, original).unwrap();
        update(&base, &path, true).unwrap();
        assert!(enabled(&base, &path).unwrap());
        let mut settings = parse(&fs::read(&files.global).unwrap()).unwrap();
        assert_eq!(settings["sidecars"][NAME], json!({"enabled":true}));
        settings["sidecars"].as_object_mut().unwrap().remove(NAME);
        assert_eq!(settings, parse(original).unwrap());
        update(&base, &path, true).unwrap();
        let new_path = base.join("update").join("AgentHub.exe");
        update(&base, &new_path, true).unwrap();
        assert!(enabled(&base, &new_path).unwrap());
        assert!(!enabled(&base, &path).unwrap());
        let copies = fs::read_dir(files.global.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|item| item.path())
            .filter(|p| p.extension().is_some_and(|e| e == "bak"))
            .collect::<Vec<_>>();
        assert_eq!(copies.len(), 1);
        assert_eq!(fs::read(&copies[0]).unwrap(), original);
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(
                &fs::metadata(&copies[0]).unwrap().permissions()
            ) & 0o777,
            0o600
        );
        update(&base, &new_path, false).unwrap();
        assert!(!files.own.exists());
        assert_eq!(
            parse(&fs::read(&files.global).unwrap()).unwrap(),
            parse(original).unwrap()
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn malformed_foreign_or_changed_config_is_never_overwritten() {
        let (base, files, path) = fixture();
        for raw in [
            "{",
            "null",
            r#"{"sidecars":[]}"#,
            r#"{"other":1,"other":2}"#,
            r#"{"sidecars":{"agenthub-reply":{"enabled":false}}}"#,
        ] {
            fs::write(&files.global, raw).unwrap();
            assert!(update(&base, &path, true).is_err());
            assert!(!files.own.exists());
            assert_eq!(fs::read_to_string(&files.global).unwrap(), raw);
        }
        fs::write(&files.global, "{}").unwrap();
        let foreign = r#"{"command":"third-party"}"#;
        fs::write(&files.own, foreign).unwrap();
        for on in [true, false] {
            assert!(update(&base, &path, on).is_err());
            assert_eq!(fs::read_to_string(&files.own).unwrap(), foreign);
        }
        assert!(replace(&files.global, Some(b"{ }"), Some(b"{\"new\":true}")).is_err());
        assert_eq!(fs::read_to_string(&files.global).unwrap(), "{}");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn upgrading_the_sidecar_path_preserves_the_app_project() {
        let (base, files, path) = fixture();
        update(&base, &path, true).unwrap();
        let mut global = parse(&fs::read(&files.global).unwrap()).unwrap();
        global["sidecars"][NAME] = json!({"enabled":false,"projectId":"selected-project"});
        fs::write(&files.global, encode(&global).unwrap()).unwrap();
        let new = base.join("new install").join("AgentHub");
        assert!(!enabled(&base, &new).unwrap());
        update(&base, &new, true).unwrap();
        assert!(enabled(&base, &new).unwrap());
        assert!(!enabled(&base, &path).unwrap());
        let global = parse(&fs::read(&files.global).unwrap()).unwrap();
        assert_eq!(global["sidecars"][NAME]["projectId"], "selected-project");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn first_install_and_removal_in_an_empty_profile() {
        let (base, files, path) = fixture();
        update(&base, &path, true).unwrap();
        assert!(enabled(&base, &path).unwrap());
        update(&base, &path, false).unwrap();
        assert_eq!(parse(&fs::read(&files.global).unwrap()).unwrap(), json!({}));
        assert!(!files.own.exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn refuse_linked_directory_or_config() {
        use std::os::unix::fs::symlink;
        let (base, files, path) = fixture();
        let unrelated = base.join("outside");
        fs::write(&unrelated, b"{}").unwrap();
        symlink(&unrelated, &files.global).unwrap();
        assert!(update(&base, &path, true).is_err());
        assert_eq!(fs::read(&unrelated).unwrap(), b"{}");
        fs::remove_file(&files.global).unwrap();
        let ours = files.own.parent().unwrap();
        fs::remove_dir(ours).unwrap();
        symlink(&base, ours).unwrap();
        assert!(update(&base, &path, true).is_err());
        assert!(!base.join("sidecar.json").exists());
        fs::remove_dir_all(base).unwrap();
    }
}
