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
        if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") { native_support(&out); }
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

// Use the SDK's UI Automation interfaces without introducing a runtime helper.
fn native_support(out: &std::path::Path) {
    println!("cargo:rerun-if-changed=src/windows/taskbar_probe.cpp");
    println!("cargo:rerun-if-changed=src/windows/draw/decode.cpp");
    let vswhere = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap())
        .join(r"Microsoft Visual Studio\Installer\vswhere.exe");
    let mut cmd = Command::new("cmd");
    let setup = Command::new(vswhere).args(["-latest", "-products", "*", "-requires",
        "Microsoft.VisualStudio.Component.VC.Tools.x86.x64", "-property", "installationPath", "-utf8"])
        .output().ok().and_then(|v|String::from_utf8(v.stdout).ok())
        .map(|s|PathBuf::from(s.trim()).join(r"VC\Auxiliary\Build\vcvars64.bat"))
        .filter(|p|p.is_file());
    let obj = out.join("probe.obj");
    let decode = out.join("decode.obj");
    let script = out.join("probe.cmd");
    let init = setup.map(|p| format!("call \"{}\" >nul\r\n",p.display())).unwrap_or_default();
    std::fs::write(&script,format!("{init}cl /nologo /c /O2 /MD /GR- /Fo\"{}\" src\\windows\\taskbar_probe.cpp || exit /b 1\r\ncl /nologo /c /O2 /MD /GR- /Fo\"{}\" src\\windows\\draw\\decode.cpp\r\n",obj.display(),decode.display())).unwrap();
    assert!(cmd.args(["/D","/C"]).arg(script).status().unwrap().success());
    println!("cargo:rustc-link-arg-bin=agenthub={}",obj.display());
    println!("cargo:rustc-link-arg-bin=agenthub={}",decode.display());
}
