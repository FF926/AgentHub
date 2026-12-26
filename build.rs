// Embed the icon and version in the GUI executable, without C/C++ runtime dependencies.
use std::{env, path::PathBuf, process::Command};
fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=assets/agenthub.ico");
    println!("cargo:rerun-if-changed=assets/AgentHub.rc");
    println!("cargo:rerun-if-env-changed=AGENTHUB_ZIG");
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
    } else if let Some(zig) = env::var_os("AGENTHUB_ZIG")
        .filter(|_| env::var("CARGO_CFG_TARGET_ABI").as_deref() == Ok("llvm"))
    {
        // The LLVM linker accepts .res directly, including on machines without the SDK.
        let obj = out.join("AgentHub.res");
        let mut cmd = Command::new(zig);
        cmd.args(["rc", "/nologo", "/fo"]).arg(&obj).arg("assets/AgentHub.rc");
        (cmd, obj)
    } else {
        let obj = out.join("AgentHub.o");
        let tool = ["x86_64-w64-mingw32-windres", "windres"]
            .into_iter()
            .find(|name| Command::new(name).arg("--version").output().is_ok());
        let Some(tool) = tool else {
            println!("cargo:warning=Windows resource compiler (windres) unavailable; skipping embedded .ico resource");
            return;
        };
        let mut cmd = Command::new(tool);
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
    println!("cargo:rerun-if-changed=src/windows/glass_brush.cpp");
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
    let glass = out.join("glass.obj");
    let mut commands = init;
    for (source, dest, extra) in [
        ("taskbar_probe.cpp", &obj, "/GR-"),
        ("draw/decode.cpp", &decode, "/GR-"),
        ("glass_brush.cpp", &glass, "/EHsc /std:c++20"),
    ] {
        commands.push_str(&format!(
            "cl /nologo /c /O2 /MD {extra} /Fo\"{}\" src/windows/{source} || exit /b 1\r\n",
            dest.display()
        ));
    }
    std::fs::write(&script, commands).unwrap();
    assert!(cmd.args(["/D","/C"]).arg(script).status().unwrap().success());
    println!("cargo:rustc-link-arg-bin=agenthub={}",obj.display());
    println!("cargo:rustc-link-arg-bin=agenthub={}",decode.display());
    println!("cargo:rustc-link-arg-bin=agenthub={}",glass.display());
}
