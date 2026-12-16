//! Independent, explicitly opt-in hook and stdio tool. Do not grant the tool
//! permission in the client, install rules, or modify project configuration.
use super::*;

const HOOK: &str = "agenthub-review";
const SERVER: &str = "agenthub";
const MARK: &str = "AGENTHUB_ASK";
const MALFORMED_REVIEW: &str = "Antigravity 钩子或 MCP 配置格式不兼容，请检查配置文件。";
const INVALID_PATH: &str = "当前路径含有命令解释器特殊字符，请将程序解压到普通路径后重试。";

fn command(exe: &Path, windows: bool) -> Result<String, String> {
    let plain = exe.to_str().ok_or(INVALID_PATH)?;
    if plain.chars().any(char::is_control) {
        return Err(INVALID_PATH.into());
    }
    let quoted = if windows {
        let path = plain.strip_prefix(r"\\?\").unwrap_or(plain);
        if !path
            .as_bytes()
            .get(1..3)
            .is_some_and(|part| matches!(part, b":\\" | b":/"))
            || path.contains(['"', '%', '!', '^', '&', '|', '<', '>'])
        {
            return Err(INVALID_PATH.into());
        }
        format!("\"{path}\"")
    } else {
        format!("'{}'", plain.replace('\'', "'\\''"))
    };
    Ok(format!("{quoted} hook antigravity-review"))
}

fn hook(exe: &Path) -> Result<Value, String> {
    // No arbitrary commands. A review only happens before these built-ins.
    Ok(json!({
        "enabled":true, "PreToolUse":[{
            "matcher":"^(run_command|ask_question)$",
            "hooks":[{"type":"command","command":command(exe,cfg!(windows))?,"timeout":95}]
        }]
    }))
}

fn server(exe: &Path) -> Value {
    json!({"command":exe,"args":["--ask-mcp"],"env":{(MARK):"v1"},
           "tools":{"agenthub_ask":{"eager":true}}})
}

struct Settings {
    hooks: PathBuf,
    mcp: PathBuf,
    old_hooks: Option<Vec<u8>>,
    old_mcp: Option<Vec<u8>>,
    handlers: Value,
    servers: Value,
}
fn object(bytes: Option<&[u8]>) -> Result<Value, String> {
    bytes
        .map(parse)
        .transpose()
        .map(|o| o.unwrap_or_else(|| json!({})))
        .map_err(|_| MALFORMED_REVIEW.to_owned())
}
impl Settings {
    fn open(base: &Path, create: bool) -> Result<Self, String> {
        let dir = base.join("config");
        directory(base, create)?;
        directory(&dir, create)?;
        let hooks = dir.join("hooks.json");
        let mcp = dir.join("mcp_config.json");
        let old_hooks = read(&hooks)?;
        let old_mcp = read(&mcp)?;
        let handlers = object(old_hooks.as_deref())?;
        let servers = object(old_mcp.as_deref())?;
        if servers
            .get("mcpServers")
            .is_some_and(|obj| !obj.is_object())
        {
            return Err(MALFORMED_REVIEW.into());
        }
        Ok(Self {
            hooks,
            mcp,
            old_hooks,
            old_mcp,
            handlers,
            servers,
        })
    }
    fn live(&self, exe: &Path) -> bool {
        let Some(path) = self.servers["mcpServers"][SERVER]["command"]
            .as_str()
            .map(Path::new)
        else {
            return false;
        };
        let same = path == exe
            || fs::canonicalize(path).is_ok_and(|p| fs::canonicalize(exe).is_ok_and(|q| p == q));
        same && self.servers["mcpServers"][SERVER] == server(path)
            && hook(path).is_ok_and(|v| v == self.handlers[HOOK])
    }
    fn save(mut self, exe: &Path, enable: bool) -> Result<(), String> {
        let previous = self.servers["mcpServers"].get(SERVER);
        let previous_hook = self.handlers.get(HOOK);
        let save_hooks = previous_hook.is_some() || enable;
        let save_mcp = previous.is_some() || enable;
        if previous.is_none() && previous_hook.is_none() && !enable {
            return Ok(());
        }
        if let Some(old) = previous {
            let path = Path::new(old["command"].as_str().ok_or(CONFLICT)?);
            let mut descriptor = old.clone();
            if descriptor["disabled"].is_boolean() {
                descriptor
                    .as_object_mut()
                    .ok_or(CONFLICT)?
                    .remove("disabled");
            }
            if !path.is_absolute() || descriptor != server(path) {
                return Err(CONFLICT.into());
            }
            if let Some(mut installed) = previous_hook.cloned() {
                if installed["enabled"] == false {
                    installed["enabled"] = json!(true);
                }
                if installed != hook(path)? {
                    return Err(CONFLICT.into());
                }
            }
        } else if previous_hook.is_some_and(|old| hook(exe).as_ref() != Ok(old)) {
            return Err(CONFLICT.into());
        }
        if enable {
            if self.live(exe) {
                return Ok(());
            }
            self.handlers[HOOK] = hook(exe)?;
            self.servers["mcpServers"][SERVER] = server(exe);
        } else {
            self.handlers.as_object_mut().ok_or(CONFLICT)?.remove(HOOK);
            if let Some(obj) = self.servers["mcpServers"].as_object_mut() {
                obj.remove(SERVER);
            }
        }
        let next_hooks = if save_hooks {
            Some(encode(&self.handlers)?)
        } else {
            self.old_hooks.clone()
        };
        let next_mcp = if save_mcp {
            Some(encode(&self.servers)?)
        } else {
            self.old_mcp.clone()
        };
        for (path, old, next) in [
            (&self.hooks, &self.old_hooks, &next_hooks),
            (&self.mcp, &self.old_mcp, &next_mcp),
        ] {
            if old != next {
                if let Some(bytes) = old {
                    private_copy(path, bytes, "bak")?;
                }
            }
        }
        // Validate both before changing either. On a race, restore only the
        // file we wrote and only when no one has changed it in the meantime.
        replace(&self.mcp, self.old_mcp.as_deref(), next_mcp.as_deref())?;
        if let Err(e) = replace(
            &self.hooks,
            self.old_hooks.as_deref(),
            next_hooks.as_deref(),
        ) {
            replace(&self.mcp, next_mcp.as_deref(), self.old_mcp.as_deref())?;
            return Err(e);
        }
        Ok(())
    }
}

pub fn review_installed() -> bool {
    home()
        .zip(program().ok())
        .is_some_and(|(base, exe)| Settings::open(&base, false).is_ok_and(|cfg| cfg.live(&exe)))
}
pub fn install_review() -> Result<String, String> {
    let _lock = LOCK.lock().map_err(|_| CHANGED)?;
    Settings::open(&home().ok_or(BLOCKED)?, true)?.save(&program()?, true)?;
    Ok("已启用命令复核和 agenthub_ask。请重启反重力，要求智能体调用 agenthub_ask 提问。内置问卷请在原窗口回答。".into())
}
pub fn remove_review() -> Result<String, String> {
    let _lock = LOCK.lock().map_err(|_| CHANGED)?;
    Settings::open(&home().ok_or(BLOCKED)?, false)?.save(&program()?, false)?;
    Ok("已移除 AgentHub 命令复核和问答工具，请重启反重力。".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_hook_commands() {
        assert_eq!(
            command(Path::new("/opt/Agent Hub's/app"), false).unwrap(),
            r#"'/opt/Agent Hub'\''s/app' hook antigravity-review"#
        );
        assert_eq!(
            command(Path::new(r"\\?\C:\地图 测试\agenthub.exe"), true).unwrap(),
            r#""C:\地图 测试\agenthub.exe" hook antigravity-review"#
        );
        for p in [
            r"C:\%TEMP%\agenthub.exe",
            r"C:\!x!\Agenthub.exe",
            "C:/bad\npath.exe",
            r"C:\a&b\agenthub.exe",
        ] {
            assert!(command(Path::new(p), true).is_err());
        }
    }
    #[test]
    fn preserve_user_configuration_and_detect_conflicts() {
        let root = env::temp_dir().join(format!(
            "ah-review-{}",
            super::super::super::nonce().unwrap()
        ));
        let cfg = Settings::open(&root, true).unwrap();
        let original_hooks = json!({"application":{"enabled":false}});
        let original_mcp = json!({"mcpServers":{"unrelated":{"command":"other"}}});
        fs::write(&cfg.hooks, original_hooks.to_string()).unwrap();
        fs::write(&cfg.mcp, original_mcp.to_string()).unwrap();
        let exe = root.join("agenthub");
        let settings = || Settings::open(&root, false).unwrap();
        settings().save(&exe, true).unwrap();
        assert!(settings().live(&exe));
        settings().save(&exe, true).unwrap();
        let next = root.join("agenthub2");
        settings().save(&next, true).unwrap();
        assert!(settings().live(&next));
        assert!(!settings().live(&exe));
        settings().save(&next, false).unwrap();
        assert_eq!(settings().handlers, original_hooks);
        assert_eq!(settings().servers, original_mcp);
        fs::write(
            &cfg.mcp,
            json!({"mcpServers":{"agenthub":{"command":"thirdparty"}}}).to_string(),
        )
        .unwrap();
        assert!(settings().save(&exe, true).is_err());
        assert_eq!(settings().handlers, original_hooks);
        fs::write(&cfg.hooks, br#"{"foo":true,"foo":false}"#).unwrap();
        assert!(Settings::open(&root, false).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
