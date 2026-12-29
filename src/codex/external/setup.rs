use super::{hook_config, resume};
use crate::sidecar::config::{directory, encode, parse, private_copy, read, replace};
use serde_json::json;
use std::{
    env,
    path::{Path, PathBuf},
    sync::Mutex,
};

const INVALID: &str = "Codex hooks.json 格式不兼容，请检查原配置。";
const UNAVAILABLE: &str = "无法访问 Codex 用户目录，请检查 CODEX_HOME 和文件权限。";

fn home() -> Result<PathBuf, String> {
    let dir = env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|h| PathBuf::from(h).join(".codex"))
        })
        .ok_or(UNAVAILABLE)?;
    resume::local_dir(dir.to_str().ok_or(UNAVAILABLE)?).ok_or(UNAVAILABLE)?;
    Ok(dir)
}

fn update(dir: &Path, change: Option<bool>) -> Result<bool, String> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().map_err(|_| UNAVAILABLE)?;
    directory(dir, false).map_err(|_| UNAVAILABLE)?;
    let path = dir.join("hooks.json");
    let old = read(&path).map_err(|_| UNAVAILABLE)?;
    let mut doc = old
        .as_deref()
        .map(parse)
        .transpose()
        .map_err(|_| INVALID)?
        .unwrap_or_else(|| json!({}));
    let hooks = doc
        .as_object_mut()
        .ok_or(INVALID)?
        .entry("hooks")
        .or_insert_with(|| json!({}));
    let list = hooks
        .as_object_mut()
        .ok_or(INVALID)?
        .entry("PermissionRequest")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or(INVALID)?;
    let own = hook_config()["hooks"]["PermissionRequest"][0].clone();
    if !own.is_object() {
        return Err("无法生成审批命令，请检查 AgentHub 安装路径。".into());
    }
    let found = list.contains(&own);
    let Some(on) = change else { return Ok(found) };
    if on == found {
        return Ok(found);
    }
    if on {
        if list.iter().any(|v| v.to_string().contains(" hook codex")) {
            return Err("已存在其他 AgentHub 审批命令，请先核对旧路径。".into());
        }
        list.push(own);
    } else {
        list.retain(|v| v != &own);
    }
    let bytes = encode(&doc).map_err(|_| INVALID)?;
    if let Some(before) = &old {
        private_copy(&path, before, "bak").map_err(|_| "无法备份 Codex hooks.json，未修改。")?;
    }
    replace(&path, old.as_deref(), Some(&bytes))
        .map_err(|_| "写入 Codex hooks.json 失败，请检查文件权限或并发修改。")?;
    Ok(on)
}

pub(crate) fn installed() -> bool {
    home().and_then(|dir| update(&dir, None)).unwrap_or(false)
}

pub(crate) fn configure(on: bool) -> Result<String, String> {
    update(&home()?, Some(on))?;
    Ok(if on {
        "已配置。请开启本机观察，在 Codex 核对并信任审批命令，然后重载。仅支持 PermissionRequest。"
    } else {
        "已移除单次审批配置，请重载 Codex。"
    }
    .into())
}

#[test]
fn preserve_other_hooks_and_refuse_invalid_documents() {
    let root = env::temp_dir().join(format!("agenthub-codex-hook-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("hooks.json");
    let foreign = json!({"hooks":{"PermissionRequest":[{"matcher":"other"}],"Stop":[]}});
    std::fs::write(&path, foreign.to_string()).unwrap();
    assert!(update(&root, Some(true)).unwrap());
    assert!(update(&root, Some(true)).unwrap());
    assert!(update(&root, None).unwrap());
    assert!(!update(&root, Some(false)).unwrap());
    assert_eq!(parse(&std::fs::read(&path).unwrap()).unwrap(), foreign);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 3);
    std::fs::write(&path, "bad").unwrap();
    assert!(update(&root, Some(true)).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"bad");
    std::fs::remove_dir_all(root).unwrap();
}
