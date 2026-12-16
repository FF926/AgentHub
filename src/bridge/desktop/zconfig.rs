//! User-initiated registration of the blocking ZCode process hook. No shell,
//! no plugin grant modifications and no rewrites of third-party matchers.
use super::*;
use crate::sidecar::config::{directory, encode, parse, private_copy, program, read, replace};
use std::{
    env,
    path::{Path, PathBuf},
    sync::Mutex,
};
const BAD: &str = "无法安全更新 ZCode 的 config.json，请检查文件格式、权限和路径。";
const BLOCKED: &str = "ZCode 已关闭其他钩子，未擅自重新启用。请先在 ZCode 中检查钩子设置。";
static LOCK: Mutex<()> = Mutex::new(());
fn paths(create: bool) -> Result<(PathBuf, PathBuf), String> {
    let root =
        PathBuf::from(env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok_or(BAD)?)
            .join(".zcode");
    let dir = root.join("cli");
    for p in [&root, &dir] {
        directory(p, create).map_err(|_| BAD)?;
    }
    Ok((dir.join("config.json"), program().map_err(|_| BAD)?))
}
fn group(exe: &Path) -> Value {
    json!({"hooks":[{"type":"process","command":exe,"args":["hook","zcode-review"],"timeoutMs":320000}]})
}
fn owned(item: &Value) -> bool {
    let exe = Path::new(string(&item["hooks"][0], "command"));
    exe.is_absolute()
        && exe.file_name().and_then(|v| v.to_str()).is_some_and(|v| {
            matches!(
                v.to_ascii_lowercase().as_str(),
                "agenthub.exe" | "agenthub" | "agenthub-cli"
            )
        })
        && item == &group(exe)
}
pub(crate) fn installed() -> bool {
    let Ok((file, exe)) = paths(false) else {
        return false;
    };
    let Ok(Some(raw)) = read(&file) else {
        return false;
    };
    let Ok(v) = parse(&raw) else {
        return false;
    };
    v["hooks"]["enabled"] == true
        && v["hooks"]["events"]["PermissionRequest"]
            .as_array()
            .is_some_and(|rows| rows.contains(&group(&exe)))
}
fn change(doc: &mut Value, exe: &Path, on: bool) -> Result<bool, String> {
    let old = doc.clone();
    let hooks = doc
        .as_object_mut()
        .ok_or(BAD)?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or(BAD)?;
    if hooks.get("enabled").is_some_and(|v| !v.is_boolean()) {
        return Err(BAD.into());
    }
    let off = hooks.get("enabled") == Some(&Value::Bool(false));
    let events = hooks
        .entry("events")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or(BAD)?;
    if on
        && off
        && events
            .values()
            .any(|v| v.as_array().is_none_or(|a| a.iter().any(|r| !owned(r))))
    {
        return Err(BLOCKED.into());
    }
    let rows = events
        .entry("PermissionRequest")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or(BAD)?;
    let target = group(exe);
    if on && rows.contains(&target) && !off && old["hooks"]["enabled"] == true {
        return Ok(false);
    }
    if !on && !rows.iter().any(|g| g == &target || owned(g)) {
        return Ok(false);
    }
    rows.retain(|r| r != &target && !owned(r));
    if on {
        rows.push(target);
        hooks.insert("enabled".into(), json!(true));
    } else if rows.is_empty() {
        events.remove("PermissionRequest");
    }
    Ok(*doc != old)
}
pub(super) fn configure(on: bool) -> Result<String, String> {
    let _lock = LOCK.lock().map_err(|_| BAD)?;
    let (file, exe) = paths(on)?;
    let raw = read(&file).map_err(|_| BAD)?;
    let mut obj = match &raw {
        Some(bytes) => parse(bytes).map_err(|_| BAD)?,
        None => json!({}),
    };
    if change(&mut obj, &exe, on)? {
        let bytes = encode(&obj).map_err(|_| BAD)?;
        if let Some(original) = &raw {
            private_copy(&file, original, "bak").map_err(|_| BAD)?;
        }
        replace(&file, raw.as_deref(), Some(&bytes)).map_err(|_| BAD)?;
    }
    Ok(if on {
        "ZCode 本机问答已配置。请开启本机观察，完全退出并重启 ZCode，再触发新问题。"
    } else {
        "已移除 AgentHub 的 ZCode 本机钩子。请重启 ZCode。已安装的插件可在 ZCode 内单独停用。"
    }
    .into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keep_foreign_hooks_and_do_not_revive_disabled_rules() {
        let exe = std::env::current_dir().unwrap().join("AgentHub.exe");
        let mut v =
            json!({"untouched":true,"hooks":{"enabled":false,"events":{"Stop":[{"hooks":[]}]}}});
        assert_eq!(change(&mut v, &exe, true), Err(BLOCKED.into()));
        v["hooks"]["enabled"] = json!(true);
        let old = v.clone();
        assert_eq!(change(&mut v, &exe, true), Ok(true));
        assert_eq!(change(&mut v, &exe, true), Ok(false));
        assert_eq!(change(&mut v, &exe, false), Ok(true));
        assert_eq!(v, old);
    }
}
