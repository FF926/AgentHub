#!/usr/bin/env python3
"""Local AgentHub + native IPC + simulated Antigravity App agentapi.

    python3 scripts/verify-sidecar.py --hub target/debug/agenthub
    python3 scripts/verify-sidecar.py --hub target/debug/agenthub --config-only

Only the IPC check requires a Unix socket or a Windows named pipe.
No Google client, account, user profile or model is used.
"""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from threading import Timer


APP = "18223fee-6a14-4250-8008-185ad1acf5d2"
IDE = "0a22a0ef-19a0-4510-9832-f22b0df8a572"
CLASH = "bac7f748-e91e-4561-808f-138ae2f9d790"
TEXT = '# 继续检查\n\n**坐标系统** 和 `投影`，保留 "EPSG" 及 $HOME、%USERPROFILE%、! & |。'
NAME = "agenthub-reply"


def check(value, note):
    if not value:
        raise AssertionError(note)


def client(hub, flag, env):
    p = subprocess.run([hub, flag], env=env, cwd=env["HOME"], timeout=10,
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    check(p.returncode == 0, f"{flag} failed")
    check(json.loads(p.stdout)["ok"], f"{flag} missing success response")


def launcher(root):
    # Compile a real executable so Windows exercises literal .exe arguments,
    # including newlines and double quotes, without invoking a shell.
    stub = root / "simulate.rs"
    stub.write_text(r"""
use std::io::Write;
fn main() {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    if cfg!(any(windows, target_os = "macos")) {
        assert_eq!(args.remove(0), "agentapi");
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true).append(true).open(std::env::var_os("TEST_TRACE").unwrap()).unwrap();
    writeln!(f, "{}", args.join("\0")).unwrap();
    assert_eq!(args.len(), 3);
    assert_eq!(args[0], "send-message");
    println!(r#"{{"response":{{"sendMessage":{{"recipientId":"{}"}}}}}}"#, args[1]);
}
""", encoding="utf-8")
    exe = root / ("test.exe" if os.name == "nt" else "test-api")
    subprocess.run(["rustc", "--edition=2021", stub, "-o", exe], check=True, cwd=root, timeout=60)
    if os.name == "nt":
        # Real Windows App releases generate this UTF-8 LF wrapper with
        # an absolute path. There is intentionally no agentapi.exe here.
        host = root / '程序 测试' / 'antigravity' / 'resources' / 'bin' / 'language_server.exe'
        host.parent.mkdir(parents=True)
        exe.rename(host)
        wrapper = root / '.gemini/antigravity/bin/agentapi.bat'
        wrapper.parent.mkdir(parents=True)
        return wrapper, f'@echo off\n"{host}" agentapi %*\n'.encode()
    if sys.platform == 'darwin':
        return root / 'language_server', exe
    return root / 'agentapi', exe


def fixture(root):
    for source, sid in [("antigravity", APP), ("antigravity-ide", IDE),
                        ("antigravity", CLASH), ("antigravity-cli", CLASH)]:
        folder = root / ".gemini" / source / "brain" / sid / ".system_generated" / "logs"
        folder.mkdir(parents=True)
        records = [
            dict(type="USER_INPUT", conversationId=sid, source="USER_EXPLICIT",
                 content="检查基本信息。", step_index=1),
            dict(type="PLANNER_RESPONSE", conversationId=sid, status="DONE",
                 source="MODEL", content="已检查。", step_index=2),
        ]
        (folder / "transcript.jsonl").write_text(
            "".join(json.dumps(row) + "\n" for row in records), encoding="utf-8")


def delivery(hub, root, env, manifest, manifest_path):
    fixture(root)
    client_path, activate = launcher(root)
    trace = root / "trace"
    with subprocess.Popen([hub, "--stdio"], env=env, cwd=root, text=True, encoding="utf-8",
                          stdout=subprocess.PIPE, stdin=subprocess.PIPE) as proc:
        watchdog = Timer(45, proc.kill)
        watchdog.start()

        def call(op, success=True, **args):
            proc.stdin.write(json.dumps(dict(op=op, **args)) + "\n")
            proc.stdin.flush()
            line = proc.stdout.readline()
            check(line, f"AgentHub closed during {op}")
            result = json.loads(line)
            check(result["ok"] == success, f"{op} unexpected result {result.get('error')}")
            return result

        def wait(predicate):
            end = time.monotonic() + 16
            while time.monotonic() < end:
                snap = call("snapshot")
                rows = {r["sourceId"].split(":", 1)[1]: r for r in snap["sessions"]
                        if r.get("sourceId", "").startswith("antigravity:")}
                if APP in rows and predicate(rows[APP]):
                    return rows
                time.sleep(0.05)
            raise TimeoutError(f"Sidecar state {snap.get('desktop')}, "
                               f"application relay {rows.get(APP, {}).get('relay')}")

        try:
            call("init")
            call("watch", enabled=True)
            before = wait(lambda row: row.get("agyOrigin") == "app")
            check(not before[APP]["canReply"], "App was writable without the Sidecar")
            child_env = dict(env, TEST_TRACE=str(trace), **manifest["env"])
            if sys.platform == 'darwin':
                child_env["ANTIGRAVITY_AGENTAPI_EXE"] = str(client_path)
            with subprocess.Popen([manifest["command"], *manifest["args"]], cwd=manifest_path.parent,
                                  env=child_env, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
                try:
                    # No writable relay may exist before discovery succeeds.
                    for _ in range(120):
                        info = call("snapshot")["desktop"]
                        if info.get("agyStatus") in ("apiMissing", "launcherUnsupported"):
                            break
                        time.sleep(.05)
                    check(info.get("agyStatus") in ("apiMissing", "launcherUnsupported"),
                          f"Missing launcher diagnostic {info}")
                    check(not info["agyConnected"], "Missing launcher reported online")
                    if isinstance(activate, bytes):
                        client_path.write_bytes(activate)
                    else:
                        activate.rename(client_path)
                    rows = wait(lambda row: row.get("relay") == "desktop" and row["canReply"])
                    info = call("snapshot")["desktop"]
                    check(info.get("agyStatus") == "online" and info["agyConnected"],
                          "Failed to recover from missing launcher")
                    original = rows[APP]
                    check(original["sessionId"] == APP and original["verified"], "Wrong target")
                    for other in (IDE, CLASH):
                        check(rows[other].get("relay") != "desktop", "IDE or copied ID is writable")
                    payload = dict(id=original["id"], request=original["request"], text=TEXT)
                    call("send", **payload)
                    call("send", success=False, **payload)
                    response = wait(lambda row: row.get("delivery") == "accepted")[APP]
                    check(response["id"] == original["id"], "Switched conversation after sending")
                    check(trace.read_bytes() == f"send-message\0{APP}\0{TEXT}\n".encode(),
                          "Unexpected recipient, extra command or changed Markdown")
                finally:
                    if child.poll() is None:
                        child.kill()
                    out, err = child.communicate(timeout=5)
                    check(not out and not err, "A Sidecar must not log prompts")
        finally:
            proc.stdin.close()
            proc.wait(timeout=5)
            watchdog.cancel()


def run(program, config_only):
    if os.name == "nt" and program.suffix.lower() != ".exe":
        program = program.with_suffix(".exe")
    hub = program.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="hub-", dir=None if os.name == "nt" else "/tmp") as tmp:
        root = Path(tmp).resolve()
        env = {k: os.environ[k] for k in ("SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "SYSTEMDRIVE")
               if k in os.environ}
        for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TMP", "TEMP", "TMPDIR", "PATH"):
            env[key] = str(root)
        for agent in ("CODEX", "CLAUDE", "AGY", "ZCODE_ACP"):
            env["AGENTHUB_" + agent] = str(root / "missing.exe")
        config = root / ".gemini" / "config" / "config.json"
        manifest_path = config.parent / "sidecars" / NAME / "sidecar.json"
        config.parent.mkdir(parents=True)
        original = b'{"theme":"auto", "sidecars":{"other":{"enabled":true}}}'
        config.write_bytes(original)
        for _ in range(2):
            client(hub, "--install-antigravity", env)
        manifest = json.loads(manifest_path.read_bytes())
        check(Path(manifest["command"]).samefile(hub), "Wrong launcher")
        check(manifest["args"] == ["--antigravity-sidecar"], "Wrong launcher flags")
        settings = json.loads(config.read_bytes())
        check(settings["sidecars"].pop(NAME) == {"enabled": True}, "Sidecar was not activated")
        check(settings == json.loads(original), "Lost other settings")
        backups = list(config.parent.glob("config.json.agenthub-*.bak"))
        check(len(backups) == 1 and backups[0].read_bytes() == original, "Missing or redundant backup")
        if not config_only:
            delivery(hub, root, env, manifest, manifest_path)
        client(hub, "--remove-antigravity", env)
        check(not manifest_path.exists() and json.loads(config.read_bytes()) == json.loads(original),
              "Uninstall affected unrelated data")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hub", type=Path, default=Path("target/debug/agenthub"))
    parser.add_argument("--config-only", action="store_true")
    options = parser.parse_args()
    run(options.hub, options.config_only)
    print("PASS Antigravity App Sidecar setup, backup, idempotent install and removal."
          + ("" if options.config_only else " Native IPC and simulated agentapi sent Markdown once to the App thread."))
