#!/usr/bin/env python3
"""Offline --stdio and native IPC tests for read-only sources and notifications."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import threading
import time

from fixture_cli import hub_path, isolated_env, workspace

LOGS = ("WorkBuddy", "WorkBuddy AI", "OpenClaw", "Raft", "Cindy", "Roo Code", "Amp")
PI_LOGS = {"OpenClaw", "Raft", "Cindy"}
HOOKS = {"trae": "TRAE", "traecn": "TRAE CN", "traecli": "TRAE CLI", "kiro": "Kiro CLI",
         "devin": "Devin CLI", "iflow": "iFlow CLI", "qoderwork": "QoderWork", "qwenwork": "QwenWork"}
SID = "T-identical"


def check(ok, reason):
    if not ok:
        raise AssertionError(reason)


def write_logs(root, status):
    config = root if os.name == "nt" else root / ("Library/Application Support" if sys.platform == "darwin" else ".config")
    paths = {
        "WorkBuddy": root / f".workbuddy/projects/work/{SID}.jsonl",
        "WorkBuddy AI": root / f".workbuddy-ai/projects/work/{SID}.jsonl",
        "OpenClaw": root / f".openclaw/agents/main/sessions/{SID}.jsonl",
        "Raft": root / f".slock/agents/work/.pi-sessions/{SID}.jsonl",
        "Cindy": config / f"Cindy/pi-agent-home/sessions/{SID}.jsonl",
        "Roo Code": config / f"Code/User/globalStorage/rooveterinaryinc.roo-cline/tasks/{SID}/api_conversation_history.json",
        "Amp": root / f".local/share/amp/threads/{SID}.json",
    }
    for agent, path in paths.items():
        if status in {"error", "idle"} and agent not in PI_LOGS and agent != "Amp":
            continue
        path.parent.mkdir(parents=True, exist_ok=True)
        user = dict(role="user", content="hello")
        answer = dict(role="assistant", content=[dict(type="text", text=agent)])
        messages = [user] if status == "running" else [user, answer]
        if agent == "Amp":
            answer["state"] = dict(type={"done": "complete", "idle": "cancelled"}.get(status, status))
            rows = [dict(id=SID, v=1, messages=messages)]
        elif agent == "Roo Code":
            rows = [messages]
        elif agent in PI_LOGS:
            answer["stopReason"] = {"done": "stop", "idle": "aborted"}.get(status, status)
            answer["content"].insert(0, dict(type="thinking", text="FORBIDDEN_THOUGHT"))
            rows = [dict(type="session", id=SID, cwd=str(root))]
            rows += [dict(type="message", id=str(i), parentId="0" if i else None, message=m)
                     for i, m in enumerate(messages)]
        else:
            rows = [dict(**m, type="message", cwd=str(root), sessionId=SID) for m in messages]
        path.write_text("".join(json.dumps(m) + "\n" for m in rows), encoding="utf8")


def verify(hub, root):
    env = isolated_env(root)
    write_logs(root, "running")
    with subprocess.Popen([str(hub), "--stdio"], cwd=root, env=env, text=True, encoding="utf8",
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        timer = threading.Timer(85, proc.kill)
        timer.start()

        def call(op, ok=True, **args):
            print(json.dumps(dict(op=op, **args)), file=proc.stdin, flush=True)
            line = proc.stdout.readline()
            check(line and "FORBIDDEN_" not in line, (op, "timeout or private content"))
            data = json.loads(line)
            check(data["ok"] == ok, (op, data.get("error", "unexpected success")))
            return data

        def wait_for(expected, history=False):
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                rows = [r for r in call("snapshot")["sessions"] if r["agent"] in expected]
                actual = {r["agent"]: r["status"] for r in rows}
                check(len(actual) == len(rows), ("duplicate session", actual))
                if actual == expected and (not history or all(r.get("history") for r in rows)):
                    return {r["agent"]: r for r in rows}
                time.sleep(.04)
            raise TimeoutError((expected, actual))

        def readonly(row):
            check(row["readonly"] and not row.get("canReply"), (row["agent"], row["status"], "writable"))
            dest = dict(id=row["id"], request=row.get("request", ""))
            call("send", False, **dest, text="must not send")
            call("approve", False, **dest, allow=True)

        def hook(cli, event, **data):
            payload = dict(hook_event_name=event, session_id=SID, cwd=str(root),
                           prompt="FORBIDDEN_PROMPT", tool_input=dict(command="FORBIDDEN_COMMAND"), **data)
            result = subprocess.run([str(hub), "hook", cli], cwd=root, env=env, input=json.dumps(payload),
                                    text=True, encoding="utf8", capture_output=True, check=True, timeout=5)
            check(json.loads(result.stdout) == {}, (cli, event, "unexpected hook action"))

        def verify_logs():
            call("watch", enabled=True)
            running = wait_for(dict.fromkeys(LOGS, "running"))
            for row in running.values():
                readonly(row)
            for status in ("done", "error", "idle", "done"):
                call("watch", enabled=False)
                check(not any(r["agent"] in LOGS for r in call("snapshot")["sessions"]), "watch disabled")
                write_logs(root, status)
                call("watch", enabled=True)
                expected = {agent: status if agent in PI_LOGS or agent == "Amp" else "done" for agent in LOGS}
                rows = wait_for(expected)
                check(len({r["id"] for r in rows.values()}) == len(LOGS), "cross-provider collision")
                for agent, row in rows.items():
                    readonly(row)
                    check(row["lastUser"] == "hello" and row["lastAssistant"] == agent, agent)
                    call("history", id=row["id"])
                    current = wait_for({agent: expected[agent]}, history=True)[agent]
                    check([m["text"] for m in current["history"]] == ["hello", agent], (agent, "history"))
                    call("historyClose", id=row["id"])
            print("PASS seven read-only histories, watch off/on, isolated IDs, error and cancellation", flush=True)

        def verify_hooks():
            expected = {}
            seen = set()
            for cli, agent in HOOKS.items():
                hook(cli, "UserPromptSubmit")
                expected[agent] = "running"
                row = wait_for(expected)[agent]
                readonly(row)
                check(row["id"] not in seen and row["sourceId"] == f"hooks-{cli}:{SID}", agent)
                seen.add(row["id"])
                hook(cli, "Stop", is_subagent=True)
                hook(cli, "Unknown")
                check(wait_for(expected)[agent]["id"] == row["id"], (agent, "child or invalid event"))
                if cli in {"trae", "traecn"}:
                    kinds = ["permission_prompt", "ask_user_question", "document_review", "browser_interaction"]
                elif cli in {"traecli", "kiro"}:
                    kinds = ["PermissionRequest"]
                elif cli in {"qoderwork", "qwenwork"}:
                    kinds = ["permission"]
                else:
                    hook(cli, "PermissionRequest")
                    wait_for(expected)
                    kinds = []
                for kind in kinds:
                    if kind == "PermissionRequest":
                        hook(cli, kind)
                    else:
                        hook(cli, "Notification", notification_type=kind)
                    expected[agent] = "question"
                    pending = wait_for(expected)[agent]
                    check(pending.get("nativePending") and pending["id"] == row["id"], (agent, kind))
                    readonly(pending)
                    hook(cli, "UserPromptSubmit")
                    expected[agent] = "running"
                    wait_for(expected)
                for _ in range(2):
                    hook(cli, "Stop")
                    expected[agent] = "done"
                    done = wait_for(expected)[agent]
                    check(done["id"] == row["id"] and not done.get("nativePending"), (agent, "completion"))
                    readonly(done)
            print("PASS eight native hooks, deduplication, child filtering and pending input", flush=True)

        try:
            verify_logs()
            verify_hooks()
        finally:
            if proc.poll() is None:
                proc.stdin.close()
                proc.wait(timeout=5)
            timer.cancel()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hub", type=Path, default=Path("target/debug/agenthub"))
    binary = parser.parse_args().hub
    with workspace("ah-matrix-") as tmp:
        verify(hub_path(binary), tmp)
