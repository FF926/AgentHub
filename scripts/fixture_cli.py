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
    subprocess.run(["rustc", "--edition=2021", stub, "-o", exe], check=True, cwd=root,
                   env=dict(os.environ, FIXTURE_PYTHON=sys.executable), timeout=60)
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
