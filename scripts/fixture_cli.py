"""Run a synthetic ACP or RPC peer in a temporary user profile."""

import atexit
from contextlib import contextmanager
from functools import lru_cache
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time


def isolated_env(root):
    env = {k: os.environ[k] for k in ("SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "SYSTEMDRIVE")
           if k in os.environ}
    for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TMP", "TEMP", "TMPDIR", "PATH"):
        env[key] = str(root)
    env.update(PYTHONUTF8="1", PYTHONDONTWRITEBYTECODE="1", LANG="C.UTF-8")
    for name in ("CODEX", "CLAUDE", "AGY", "ZCODE_ACP", "OPENCODE", "MAGPIE"):
        env["AGENTHUB_" + name] = str(root / "missing.exe")
    return env


def assert_peer_exited(root):
    """The temporary peer must release the session before a follow-up or hub exit."""
    pid = int((root / "peer-pid").read_text())
    if os.name == "nt":
        import ctypes
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel.OpenProcess.restype = ctypes.c_void_p
        handle = ctypes.c_void_p(kernel.OpenProcess(0x00100000, False, pid))
        if not handle:
            if ctypes.get_last_error() == 87:  # no such process
                return
            raise ctypes.WinError(ctypes.get_last_error())
        try:
            if kernel.WaitForSingleObject(handle, 2000) == 0:
                return
        finally:
            kernel.CloseHandle(handle)
    else:
        try:
            os.kill(pid, 0)  # existence check only
        except ProcessLookupError:
            return
    raise AssertionError(f"Idle external ACP peer {pid} still holds the session")


def hub_path(path):
    path = Path(path)
    return (path.with_suffix(".exe") if os.name == "nt" else path).resolve(strict=True)


@contextmanager
def workspace(prefix):
    tmp = tempfile.TemporaryDirectory(prefix=prefix, dir="/tmp" if sys.platform == "darwin" else None)
    try:
        yield Path(tmp.name).resolve()
    finally:
        # On Windows the child can still hold its cwd after the bridge has
        # closed the transport. Wait briefly for its stdin reader to exit.
        deadline = time.monotonic() + 3
        while True:
            try:
                tmp.cleanup()
                break
            except PermissionError:
                if os.name != "nt" or time.monotonic() >= deadline:
                    raise
                time.sleep(.04)


def compile_peer(stub, exe):
    # A Windows toolchain may build the app with a different native ABI or
    # linker from rustc's default. Reuse the current Cargo target in that case.
    args = ["rustc", "--edition=2021", stub, "-o", exe]
    target = os.environ.get("CARGO_BUILD_TARGET", "")
    if os.name == "nt" and "-windows-" in target:
        args += ["--target", target]
        prefix = "CARGO_TARGET_" + target.upper().replace("-", "_")
        linker = os.environ.get(prefix + "_LINKER")
        if linker:
            args += ["-C", "linker=" + linker]
        args += os.environ.get(prefix + "_RUSTFLAGS", "").split()
    subprocess.run(args, check=True, cwd=stub.parent, timeout=60,
                   env=dict(os.environ, FIXTURE_PYTHON=sys.executable))


@lru_cache(maxsize=1)
def windows_launcher():
    # Claude and OpenCode require .exe files. Build once per test suite, then
    # copy beside each synthetic peer. No shell or real CLI is involved.
    tmp = tempfile.TemporaryDirectory(prefix="ah-launcher-")
    atexit.register(tmp.cleanup)
    root = Path(tmp.name)
    stub = root / "peer.rs"
    exe = root / "peer.exe"
    stub.write_text("""
use std::{env, process};
fn main() {
    let script = env::current_exe().unwrap().with_extension("");
    let status = process::Command::new(env!("FIXTURE_PYTHON"))
        .args(["-I", "-X", "utf8"]).arg(script).args(env::args_os().skip(1))
        .status().unwrap();
    process::exit(status.code().unwrap_or(1));
}
""", encoding="utf8")
    compile_peer(stub, exe)
    return exe


def make_peer(peer, script):
    peer.parent.mkdir(exist_ok=True)
    peer.write_text(f"#!{sys.executable}\n" + Path(script).read_text(encoding="utf8").split("\n", 1)[1],
                    encoding="utf8")
    if os.name == "nt":
        peer = peer.with_suffix(".exe")
        shutil.copyfile(windows_launcher(), peer)
    else:
        peer.chmod(0o700)
    return str(peer)


def peer_env(root, cli, script):
    env = isolated_env(root)
    env["AGENTHUB_" + cli.upper()] = make_peer(root / "bin" / cli, script)
    return env
