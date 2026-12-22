//! Explicit, per-user ZCode directory registration. ZCode alone manages
//! activation, session grants and marketplace installations.
use super::{setup, zconfig};
use crate::sidecar::config::{directory, encode, parse, private_copy, read, replace};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const NAME: &str = "agenthub-zcode";
const RECORD: &str = "zcode-inline.json";
const BAD: &str = "无法安全更新 ZCode 配置，请检查文件格式、目录权限或其他程序的改动。";
const CONFLICT: &str = "已有同名 ZCode 扩展，请在 ZCode 中检查原安装，避免重复接入。";
const OFF: &str = "ZCode 已停用插件或 AgentHub 扩展，请先在 ZCode 中检查启用状态。";

// Keep ownership and the original shape of config.json in AgentHub's
// private directory. A pre-existing entry without a receipt is never ours.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    version: String,
    config: PathBuf,
    created_plugins: bool,
    created_dirs: bool,
}

impl Registration {
    fn target(&self, root: &Path, config: &Path) -> Result<String, String> {
        if self.config != config
            || self.version.is_empty()
            || !self
                .version
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'+'))
        {
            return Err(BAD.into());
        }
        root.join(format!("ZCode-{}", self.version))
            .join("plugins")
            .join(NAME)
            .into_os_string()
            .into_string()
            .map_err(|_| BAD.into())
    }
}

fn validate_export(market: &Path) -> Result<(), String> {
    let plugins = market.join("plugins");
    let plugin = plugins.join(NAME);
    for dir in [market, &plugins, &plugin, &plugin.join(".zcode-plugin")] {
        directory(dir, false).map_err(|_| BAD)?;
    }
    for &(path, bytes) in setup::MARKET {
        if path.starts_with("plugins/")
            && read(&market.join(path)).map_err(|_| BAD)?.as_deref() != Some(bytes)
        {
            return Err("本地扩展文件不完整或已修改，请检查 AgentHub 导出的目录。".into());
        }
    }
    Ok(())
}

fn settings(file: &Path) -> Result<(Option<Vec<u8>>, Value), String> {
    let raw = read(file).map_err(|_| BAD)?;
    let doc = raw
        .as_deref()
        .map(parse)
        .transpose()
        .map_err(|_| BAD)?
        .unwrap_or_else(|| json!({}));
    if doc.get("plugins").is_some_and(|v| !v.is_object())
        || doc["plugins"].get("dirs").is_some_and(|v| {
            v.as_array()
                .is_none_or(|a| a.iter().any(|item| !item.is_string()))
        })
    {
        return Err(BAD.into());
    }
    Ok((raw, doc))
}

fn check_plugins(plugins: &Value) -> Result<(), String> {
    if plugins.get("enabled").is_some_and(|v| v != true) {
        return Err(OFF.into());
    }
    if let Some(enabled) = plugins.get("enabledPlugins") {
        for (id, active) in enabled.as_object().ok_or(BAD)? {
            if id == "agenthub-zcode@inline" {
                if active != true {
                    return Err(OFF.into());
                }
            } else if id.starts_with("agenthub-zcode@") && active != false {
                return Err(CONFLICT.into());
            }
        }
    }
    Ok(())
}

fn update(root: &Path, file: &Path, on: bool) -> Result<(), String> {
    let (before, mut doc) = settings(file)?;
    let receipt = root.join(RECORD);
    let saved = read(&receipt).map_err(|_| BAD)?;
    let old = saved
        .as_deref()
        .map(serde_json::from_slice::<Registration>)
        .transpose()
        .map_err(|_| BAD)?;
    let mut registration = old.unwrap_or_else(|| Registration {
        version: env!("CARGO_PKG_VERSION").into(),
        config: file.into(),
        created_plugins: doc.get("plugins").is_none(),
        created_dirs: doc["plugins"].get("dirs").is_none(),
    });
    let prior = registration.target(root, file)?;
    let mut rows = doc["plugins"]["dirs"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let initial = rows.len();
    if saved.is_some() {
        rows.retain(|item| item != &prior);
    }
    let had_entry = rows.len() < initial;
    if on {
        check_plugins(&doc["plugins"])?;
        if rows.iter().filter_map(Value::as_str).any(|path| {
            Path::new(path)
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(NAME))
        }) {
            return Err(CONFLICT.into());
        }
        if !had_entry {
            registration.created_plugins = doc.get("plugins").is_none();
            registration.created_dirs = doc["plugins"].get("dirs").is_none();
        }
        registration.version = env!("CARGO_PKG_VERSION").into();
        let current = registration.target(root, file)?;
        if prior == current && rows.len() + 1 == initial {
            return Ok(());
        }
        rows.push(Value::String(current));
    } else if !had_entry {
        // A user may already have removed the registered directory in ZCode.
        return replace(&receipt, saved.as_deref(), None).map_err(|_| BAD.into());
    }
    if rows.is_empty() && registration.created_dirs {
        let plugins = doc["plugins"].as_object_mut().ok_or(BAD)?;
        plugins.remove("dirs");
        if plugins.is_empty() && registration.created_plugins {
            doc.as_object_mut().ok_or(BAD)?.remove("plugins");
        }
    } else {
        doc["plugins"]["dirs"] = Value::Array(rows);
    }
    let after = encode(&doc).map_err(|_| BAD)?;
    let next = on
        .then(|| serde_json::to_vec(&registration))
        .transpose()
        .map_err(|_| BAD)?;
    if let Some(data) = &before {
        private_copy(file, data, "bak").map_err(|_| BAD)?;
    }
    // Reject concurrent config edits, restoring our private record on failure.
    replace(&receipt, saved.as_deref(), next.as_deref()).map_err(|_| BAD)?;
    if replace(file, before.as_deref(), Some(&after)).is_err() {
        replace(&receipt, next.as_deref(), saved.as_deref()).map_err(|_| BAD)?;
        return Err(BAD.into());
    }
    Ok(())
}

pub(in crate::bridge) fn installed() -> bool {
    let check = || -> Option<bool> {
        let (file, _) = zconfig::paths(false).ok()?;
        let root = crate::ipc::location().ok()?;
        let data = read(&root.join(RECORD)).ok()??;
        let record: Registration = serde_json::from_slice(&data).ok()?;
        let registered = record.target(&root, &file).ok()?;
        let (_, doc) = settings(&file).ok()?;
        Some(
            doc["plugins"]["dirs"]
                .as_array()?
                .iter()
                .any(|p| p == &registered),
        )
    };
    check().unwrap_or(false)
}

pub(super) fn configure(on: bool) -> Result<String, String> {
    let _lock = zconfig::LOCK.lock().map_err(|_| BAD)?;
    let root = crate::ipc::location().map_err(|_| BAD)?;
    directory(&root, false).map_err(|_| BAD)?;
    let (file, _) = zconfig::paths(on)?;
    if on {
        let market = setup::export()?;
        if market.parent() != Some(&root) {
            return Err(BAD.into());
        }
        validate_export(&market)?;
    }
    update(&root, &file, on)?;
    Ok(if on {
        "已登记本地扩展。请重启 ZCode，在「扩展」中确认激活并授权会话读写，再打开原任务。"
    } else {
        "已移除本地扩展登记。请重启 ZCode。市场安装和已有权限保持不变。"
    }
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture() -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(super::super::random_id().unwrap());
        fs::create_dir(&dir).unwrap();
        let file = dir.join("config.json");
        (dir, file)
    }

    #[test]
    fn user_initiated_registration_is_idempotent_and_reversible() {
        let (dir, file) = fixture();
        let before =
            br#"{"plugins":{"dirs":["other"],"options":{"user":true}},"hooks":{"enabled":false}}"#;
        fs::write(&file, before).unwrap();
        update(&dir, &file, true).unwrap();
        let first = fs::read(&file).unwrap();
        let mut doc = parse(&first).unwrap();
        assert_eq!(doc["plugins"]["dirs"][0], "other");
        assert_eq!(doc["plugins"]["dirs"].as_array().unwrap().len(), 2);
        assert!(fs::read_dir(&dir).unwrap().flatten().any(|entry| {
            entry.path().extension().is_some_and(|ext| ext == "bak")
                && fs::read(entry.path()).unwrap() == before
        }));
        update(&dir, &file, true).unwrap();
        assert_eq!(fs::read(&file).unwrap(), first);
        doc["plugins"]["enabled"] = json!(false);
        fs::write(&file, encode(&doc).unwrap()).unwrap();
        update(&dir, &file, false).unwrap();
        let mut expected = parse(before).unwrap();
        expected["plugins"]["enabled"] = json!(false);
        assert_eq!(settings(&file).unwrap().1, expected);
        assert!(!dir.join(RECORD).exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keep_unowned_entries_and_reject_conflicts_or_disabled_plugins() {
        let (dir, file) = fixture();
        for mut plugins in [
            json!({"dirs":["foreign/agenthub-zcode"]}),
            json!({"enabledPlugins":{"agenthub-zcode@market":true}}),
            json!({"enabledPlugins":{"agenthub-zcode@inline":false}}),
            json!({"enabled":false}),
        ] {
            plugins["options"] = json!({"keep":true});
            let original = encode(&json!({"plugins":plugins})).unwrap();
            fs::write(&file, &original).unwrap();
            assert!(update(&dir, &file, true).is_err());
            update(&dir, &file, false).unwrap();
            assert_eq!(fs::read(&file).unwrap(), original);
        }
        for raw in [
            r#"{"plugins":{"dirs":[4]}}"#,
            r#"{"plugins":{},"plugins":{}}"#,
        ] {
            fs::write(&file, raw).unwrap();
            assert!(update(&dir, &file, true).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), raw);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn existing_export_path_without_our_receipt_is_not_adopted() {
        let (dir, file) = fixture();
        update(&dir, &file, true).unwrap();
        let data = fs::read(&file).unwrap();
        update(&dir, &file, false).unwrap();
        assert_eq!(settings(&file).unwrap().1, json!({}));
        fs::write(&file, &data).unwrap();
        assert_eq!(update(&dir, &file, true), Err(CONFLICT.into()));
        update(&dir, &file, false).unwrap();
        assert_eq!(fs::read(&file).unwrap(), data);
        fs::remove_dir_all(dir).unwrap();
    }
}
