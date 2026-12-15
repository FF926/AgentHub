// Embed the icon and version in the GUI executable, without C/C++ runtime dependencies.
use std::{env, path::PathBuf, process::Command};
fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=assets/agenthub.ico");
    println!("cargo:rerun-if-changed=assets/AgentHub.rc");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let (cmd, obj) = if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let mut candidates = Vec::new();
        if let Some(base) = env::var_os("ProgramFiles(x86)") {
            let bin = PathBuf::from(base).join(r"Windows Kits\10\bin");
            if let Ok(dirs) = std::fs::read_dir(bin) {
                candidates.extend(
                    dirs.flatten()
                        .map(|e| e.path().join("x64/rc.exe"))
                        .filter(|f| f.is_file()),
                )
            }
        }
        candidates.sort();
        let obj = out.join("AgentHub.res");
        let mut cmd = Command::new(candidates.pop().unwrap_or_else(|| "rc.exe".into()));
        cmd.arg("/nologo")
            .arg("/fo")
            .arg(&obj)
            .arg("assets/AgentHub.rc");
        (cmd, obj)
    } else {
        let obj = out.join("AgentHub.o");
        let mut cmd = Command::new("x86_64-w64-mingw32-windres");
        cmd.args(["-i", "assets/AgentHub.rc", "-O", "coff", "-o"])
            .arg(&obj);
        (cmd, obj)
    };
    let mut cmd = cmd;
    assert!(
        cmd.status()
            .expect("Windows resource compiler unavailable")
            .success(),
        "Could not embed app icon"
    );
    println!("cargo:rustc-link-arg-bin=agenthub={}", obj.display());
}
