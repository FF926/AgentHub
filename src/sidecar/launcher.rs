//! Resolve the App-supplied agent API without ever invoking a Windows shell.
//! The App's Windows distribution creates a batch forwarder rather than an
//! agentapi.exe. See https://github.com/backnotprop/plannotator/issues/4128
//! and https://discuss.ai.google.dev/t/203313 for the native argv contract.
use std::{
    env,
    path::{Component, Path, PathBuf},
    process::Command,
};

#[derive(Debug, PartialEq)]
pub(super) struct Launcher {
    path: PathBuf,
    // The App host's language_server is a multicall executable.
    multicall: bool,
}

impl Launcher {
    pub(super) fn command(&self) -> Command {
        let mut cmd = Command::new(&self.path);
        if self.multicall {
            cmd.arg("agentapi");
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
        cmd
    }

    #[cfg(all(test, unix))]
    pub(super) fn test(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            multicall: false,
        }
    }
}

fn app_path(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    path.components().all(|c| match c {
        Component::ParentDir => false,
        #[cfg(windows)]
        Component::Prefix(p) => matches!(
            p.kind(),
            std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
        ),
        Component::Normal(s) => !matches!(
            s.to_string_lossy().to_ascii_lowercase().as_str(),
            "antigravity-cli" | "antigravity-ide" | "antigravity ide" | "antigravity ide.app"
        ),
        _ => true,
    })
}

fn native(path: PathBuf) -> Option<Launcher> {
    if !app_path(&path) {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    let multicall = if name.eq_ignore_ascii_case(if cfg!(windows) {
        "language_server.exe"
    } else {
        "language_server"
    }) {
        true
    } else if name.eq_ignore_ascii_case(if cfg!(windows) {
        "agentapi.exe"
    } else {
        "agentapi"
    }) {
        false
    } else {
        return None;
    };
    let meta = path.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    if std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 == 0 {
        return None;
    }
    Some(Launcher { path, multicall })
}

// Only recognize a literal App forwarding instruction. Do not interpret
// variables, escapes, calls, redirects or any other batch language.
#[cfg(any(windows, test))]
fn windows_target(text: &str) -> Option<&str> {
    let mut lines = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let mut line = lines.next()?;
    if line
        .trim_start_matches('@')
        .eq_ignore_ascii_case("echo off")
    {
        line = lines.next()?;
    }
    if lines.next().is_some() {
        return None;
    }
    let line = line.strip_prefix('@').unwrap_or(line).trim_start();
    let (path, args) = if let Some(s) = line.strip_prefix('"') {
        s.split_once('"')?
    } else {
        line.split_once(char::is_whitespace)?
    };
    let mut args = args.split_ascii_whitespace();
    if !args.next()?.eq_ignore_ascii_case("agentapi")
        || args.next()? != "%*"
        || args.next().is_some()
    {
        return None;
    }
    let bytes = path.as_bytes();
    if !bytes.first()?.is_ascii_alphabetic()
        || bytes.get(1) != Some(&b':')
        || !matches!(bytes.get(2), Some(b'\\' | b'/'))
        || path[2..].contains(['%', '"', '<', '>', '|', '*', '?', ':'])
        || path.chars().any(char::is_control)
    {
        return None;
    }
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    if !normalized.ends_with("/resources/bin/language_server.exe")
        || normalized.split('/').any(|s| {
            matches!(
                s,
                "." | ".." | "antigravity ide" | "antigravity-cli" | "antigravity-ide"
            )
        })
    {
        return None;
    }
    Some(path)
}

#[cfg(windows)]
fn from_wrapper(path: &Path) -> Option<Launcher> {
    use std::io::Read;
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 8192 {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(8193)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() > 8192 {
        return None;
    }
    native(PathBuf::from(windows_target(&text)?))
}

fn in_directory(dir: &Path, error: &mut &'static str) -> Option<Launcher> {
    if !app_path(dir) {
        return None;
    }
    let name = if cfg!(windows) {
        "agentapi.exe"
    } else {
        "agentapi"
    };
    let binary = dir.join(name);
    if let Some(exe) = native(binary.clone()) {
        return Some(exe);
    }
    if binary.is_file() {
        *error = "launcherUnsupported";
    }
    #[cfg(windows)]
    for name in ["agentapi.bat", "agentapi.cmd"] {
        let wrapper = dir.join(name);
        if wrapper.is_file() {
            if let Some(exe) = from_wrapper(&wrapper) {
                return Some(exe);
            }
            *error = "launcherUnsupported";
        }
    }
    None
}

pub(super) fn discover() -> Result<Launcher, &'static str> {
    let mut failure = "apiMissing";
    // Some App builds supply the native target directly to subprocesses.
    // Do not inspect credentials or derive a launch environment from daemons.
    if let Some(path) = env::var_os("ANTIGRAVITY_AGENTAPI_EXE").filter(|s| !s.is_empty()) {
        if let Some(exe) = native(path.into()) {
            return Ok(exe);
        }
        failure = "launcherUnsupported";
    }
    if let Some(dir) = super::config::home() {
        if let Some(exe) = in_directory(&dir.join("antigravity/bin"), &mut failure) {
            return Ok(exe);
        }
    }
    if let Some(path) = env::var_os("PATH") {
        for dir in env::split_paths(&path) {
            if let Some(exe) = in_directory(&dir, &mut failure) {
                return Ok(exe);
            }
        }
    }
    // A freshly installed App can start the Sidecar before writing its
    // first wrapper. Use only the App's own native client in that case.
    #[cfg(not(target_os = "macos"))]
    if env::var_os("ANTIGRAVITY_EXECUTABLE_DATA_DIR").is_none() {
        return Err(failure);
    }
    #[cfg(windows)]
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        if let Some(exe) = native(
            PathBuf::from(local).join("Programs/antigravity/resources/bin/language_server.exe"),
        ) {
            return Ok(exe);
        }
    }
    #[cfg(target_os = "macos")]
    for dir in [
        env::var_os("HOME").map(|s| PathBuf::from(s).join("Applications")),
        Some(PathBuf::from("/Applications")),
    ]
    .into_iter()
    .flatten()
    {
        let bin = dir.join("Antigravity.app/Contents/Resources/bin");
        for name in ["agentapi", "language_server"] {
            if let Some(exe) = native(bin.join(name)) {
                return Ok(exe);
            }
        }
    }
    Err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognize_windows_app_forwarder_only() {
        let exe = r"C:\Users\李 示例\AppData\Local\Programs\antigravity\resources\bin\language_server.exe";
        for s in [
            format!("@echo off\n\"{exe}\" agentapi %*\n"),
            format!("\u{feff}@ECHO OFF\r\n@\"{exe}\"  agentapi  %*\r\n"),
        ] {
            assert_eq!(windows_target(&s), Some(exe));
        }
        for s in [
            format!("\"{exe}\" agentapi %*\necho test"),
            format!("\"{exe}\" agentapi %* > out"),
            format!("\"{exe}\" agentapi --foo %*"),
            format!("\"{exe}\" %*"),
            r"C:\other\agentapi.exe agentapi %*".into(),
            r"..\resources\bin\language_server.exe agentapi %*".into(),
            r"C:\..\resources\bin\language_server.exe agentapi %*".into(),
            r"C:\%variable%\resources\bin\language_server.exe agentapi %*".into(),
            r"C:\antigravity-ide\resources\bin\language_server.exe agentapi %*".into(),
            r"\\host\app\resources\bin\language_server.exe agentapi %*".into(),
        ] {
            assert!(windows_target(&s).is_none(), "{s}");
        }
    }
    #[test]
    fn native_multicall_builds_an_argv_without_a_shell() {
        let dir = env::temp_dir().join(super::super::nonce().unwrap());
        std::fs::create_dir(&dir).unwrap();
        let name = if cfg!(windows) {
            "language_server.exe"
        } else {
            "language_server"
        };
        let path = dir.join(name);
        std::fs::write(&path, []).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        let exe = native(path.clone()).unwrap();
        let cmd = exe.command();
        assert_eq!(cmd.get_program(), path.as_os_str());
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["agentapi"]);
        assert!(native(dir.join("antigravity-ide").join(name)).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
