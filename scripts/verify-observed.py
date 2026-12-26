#!/usr/bin/env python3
"""Offline observer regression on Windows, macOS and Linux. No installed agents required.

    python3 scripts/verify-observed.py --hub target/debug/agenthub
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import uuid


def check(ok, reason):
    if not ok:
        raise AssertionError(reason)


def sandbox(root):
    # Keep only native process prerequisites, never an existing client home or credential.
    env = {k: os.environ[k] for k in ("SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "SYSTEMDRIVE")
           if k in os.environ}
    for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME",
                "XDG_DATA_HOME", "XDG_CACHE_HOME", "TMP", "TEMP", "TMPDIR", "PATH"):
        env[key] = str(root)
    env.update(CODEX_HOME=str(root / ".codex"), CLAUDE_CONFIG_DIR=str(root / ".claude"))
    for agent in ("CODEX", "CLAUDE", "AGY", "ZCODE_ACP"):
        env["AGENTHUB_" + agent] = str(root / "missing.exe")
    return env


def fixture(root):
    project = root / "01_Code" / "01_Work" / "03_DataPlatform" / "remote-sensing-platform"
    project.mkdir(parents=True)
    logs = root / ".codex" / "sessions" / time.strftime("%Y/%m/%d")
    logs.mkdir(parents=True)
    threads = {}
    for i, expected in enumerate(("queue", "verify", "")):
        thread, turn = str(uuid.uuid4()), str(uuid.uuid4())
        # Valid segmented rollout, missing filename evidence, explicit conflict.
        suffix = (thread + "_" + str(uuid.uuid4()), "legacy", str(uuid.uuid4()))[i]
        path = logs / f"rollout-2026-12-15T11-31-4{i}-{suffix}.jsonl"
        user, assistant = f"检查项目 {i}", f"正在核对第 {i} 个任务"
        header = dict(id=thread, cwd=str(project), base_instructions="HEADER_SECRET" + "x" * (341 * 1024))
        records = [
            dict(type="session_meta", payload=header),
            dict(type="event_msg", payload=dict(type="task_started", turn_id=turn)),
            dict(type="event_msg", payload=dict(type="item_completed", thread_id=thread, turn_id=turn,
                 item=dict(type="UserMessage", content=[dict(type="text", text=user)]))),
            dict(type="response_item", payload=dict(type="message", role="assistant",
                 content=[dict(type="output_text", text=assistant)])),
            dict(type="response_item", payload=dict(type="reasoning", text="THOUGHT_SECRET")),
            dict(type="event_msg", payload=dict(type="token_count", rate_limits=dict(
                 primary=dict(window_minutes=300, used_percent=13),
                 secondary=dict(window_minutes=10080, used_percent=14)))),
            dict(type="response_item", payload=dict(type="function_call_output", output="TOOL_SECRET")),
        ]
        # Keep CRLF and actual UTF-8 bytes constant across hosts.
        path.write_bytes("".join(json.dumps(r, ensure_ascii=False) + "\r\n" for r in records).encode("utf8"))
        threads[thread] = (turn, user, assistant, expected)
        child = str(uuid.uuid4())
        header.update(id=child, session_id=thread, source=dict(subagent=dict(thread_spawn=dict(
            parent_thread_id=thread, depth=1))))
        path = logs / f"rollout-2026-12-15T11-31-5{i}-{child}.jsonl"
        path.write_bytes("".join(json.dumps(r) + "\n" for r in records[:2]).encode("utf8"))
    return project, threads


def verify(hub):
    if os.name == "nt" and hub.suffix.lower() != ".exe":
        hub = hub.with_suffix(".exe")
    program = str(hub.resolve(strict=True))
    with tempfile.TemporaryDirectory(prefix="ah-observe-") as tmp:
        root = Path(tmp).resolve()
        project, threads = fixture(root)
        with subprocess.Popen([program, "--stdio"], cwd=root, env=sandbox(root), text=True,
                              encoding="utf8", stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
            timer = threading.Timer(30, child.kill)
            timer.start()

            def call(op, **args):
                child.stdin.write(json.dumps(dict(op=op, **args)) + "\n")
                child.stdin.flush()
                line = child.stdout.readline()
                check(line, "AgentHub exited or timed out")
                check(not any(t in line for t in ("HEADER_SECRET", "TOOL_SECRET", "THOUGHT_SECRET")),
                      "Raw context or tool text appeared in a snapshot")
                result = json.loads(line)
                check(result["ok"], f"Unexpected failure of {op}")
                return result

            try:
                check(not call("snapshot")["sessions"], "Observation should start disabled")
                call("watch", enabled=True)
                for _ in range(150):
                    snapshot = call("snapshot")
                    if len(snapshot["sessions"]) >= 3:
                        break
                    time.sleep(0.05)
                rows = {r["sourceId"]: r for r in snapshot["sessions"]}
                check(len(rows) == len(snapshot["sessions"]) == 3, "Expected three separate threads")
                for thread, (turn, user, assistant, expected) in threads.items():
                    row = rows["codex:" + thread]
                    check(row["cwd"] == str(project) and row["project"] == project.name, "Wrong project")
                    check(row["status"] == "running" and row["turnId"] == turn, "Wrong turn")
                    check(row["lastUser"] == user and row["lastAssistant"] == assistant, "Mixed previews")
                    check((row["quota"], row["weekly"]) == (87, 86), "Missing quota windows")
                    check(row["relay"] == expected, "Unexpected delivery route")
                    check(row["identityProbe"] == (expected == "verify"), "Unexpected probe permission")
                    check(bool(row["identityHint"]) == (expected != "queue"), "Missing identity feedback")
                    check(row["sessionId"] == (thread if expected == "queue" else ""), "Wrong session")
                    check(row["canReply"] == (expected == "queue"), "Unverified thread is editable")
                codex = next(p for p in snapshot["providers"] if p["agent"] == "Codex")
                check((codex["quota"], codex["weekly"]) == (87, 86), "Incorrect HUD quotas")
                # A desktop async question remains pending after its tool acknowledgement
                # and unrelated background work. No request channel means no text route.
                thread = next(iter(threads))
                source = "codex:" + thread
                log = next((root / ".codex" / "sessions").rglob(f"rollout-*-{thread}_*.jsonl"))

                def append(*payloads):
                    with log.open("ab") as f:
                        for payload in payloads:
                            f.write((json.dumps(dict(type="response_item", payload=payload)) + "\n").encode())

                def wait_for(status, progress=None):
                    for _ in range(140):
                        row = next((r for r in call("snapshot")["sessions"] if r["sourceId"] == source), {})
                        if row.get("status") == status and (not progress or row.get("lastAssistant") == progress):
                            return row
                        time.sleep(0.05)
                    raise AssertionError(f"Expected {status}, got {row.get('status')}")

                append(dict(type="function_call", name="request_user_input_async", call_id="a1", arguments="TOOL_SECRET"),
                       dict(type="function_call_output", call_id="a1", output='{"accepted":true}'),
                       dict(type="function_call", name="exec_command", call_id="other"))
                row = wait_for("question")
                check(row["nativePending"] and row["readonly"] and not row["canReply"] and
                      not row["canText"] and not row["relay"] and not row["request"] and
                      "inputIds" not in row and "Codex" in row["replyHint"], "Unsafe desktop question")
                # Simulate delivery before later work overwrites the ordinary preview.
                question = "Export format?\n- PDF\n- HTML"
                notice = dict(type="AgentMessage", delivery="async", id="a1",
                              questions=[dict(title="TOOL_SECRET")], content=[dict(type="Text", text=question)])
                with log.open("ab") as f:
                    f.write((json.dumps(dict(type="event_msg", payload=dict(type="item_completed", item=notice))) + "\n").encode())
                append(dict(type="message", role="assistant", content=[dict(type="output_text", text="Progress")]))
                row = wait_for("question", "Progress")
                check(row.get("questionPreview") == question and "pendingInputs" not in row,
                      "Question lost behind progress or exposed internal metadata")
                append(dict(type="message", role="user", content=[dict(type="input_text", text="yes")]))
                resumed = wait_for("running")
                check(resumed["relay"] == "queue" and not resumed.get("questionPreview"),
                      "Answer did not restore the original route")
                call("watch", enabled=False)
                check(not call("snapshot")["sessions"], "Disabling observation should clear previews")
                call("shutdown")
                check(child.wait(timeout=6) == 0, "AgentHub shutdown failed")
            finally:
                if child.poll() is None:
                    child.kill()
                timer.cancel()
    print("PASS observed Codex fixtures: 3 threads, 341 KiB headers, segmented/unknown/conflicting "
          "filenames, turn identity, bounded message previews, dual quota windows and cleanup.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hub", type=Path, required=True)
    verify(parser.parse_args().hub)
