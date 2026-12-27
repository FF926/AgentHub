#!/usr/bin/env python3
"""Verify native log pagination and isolation in a clean home. No installed clients needed."""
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
    env = {k: os.environ[k] for k in ("SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "SYSTEMDRIVE")
           if k in os.environ}
    for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME",
                "XDG_DATA_HOME", "XDG_CACHE_HOME", "TMP", "TEMP", "TMPDIR", "PATH"):
        env[key] = str(root)
    env.update(CODEX_HOME=str(root / ".codex"), CLAUDE_CONFIG_DIR=str(root / ".claude"))
    for agent in ("CODEX", "CLAUDE", "AGY", "ZCODE_ACP"):
        env["AGENTHUB_" + agent] = str(root / "missing.exe")
    return env


def write(path, events, ago=0):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes("".join(json.dumps(e, ensure_ascii=False) + "\r\n" for e in events).encode())
    stamp = time.time() - ago
    os.utime(path, (stamp, stamp))


def fixture(root):
    project = root / "project"
    project.mkdir()
    thread, sid = str(uuid.uuid4()), str(uuid.uuid4())
    logs = root / ".codex" / "sessions" / time.strftime("%Y/%m/%d")
    expected = []
    for start, end in ((0, 22), (22, 40)):
        name = thread if not start else thread + "_" + str(uuid.uuid4())
        meta = dict(id=thread, cwd=str(project), base_instructions="HEADER_SECRET" + "x" * (341 * 1024))
        records = [dict(type="session_meta", payload=meta)]
        for i in range(start, end):
            user, answer = f"第 {i} 个问题", f"回答 {i}"
            expected.extend([("user", user), ("assistant", answer)])
            turn = str(uuid.uuid4())
            records.extend([
                dict(type="event_msg", payload=dict(type="task_started", turn_id=turn)),
                dict(type="event_msg", payload=dict(type="user_message", message=user)),
                dict(type="response_item", payload=dict(type="message", role="user",
                     content=[dict(type="input_text", text=user)])),
                dict(type="response_item", payload=dict(type="function_call", name="exec_command", arguments="ARG_SECRET")),
                dict(type="response_item", payload=dict(type="function_call_output", output="TOOL_SECRET")),
                dict(type="response_item", payload=dict(type="message", role="assistant",
                     content=[dict(type="output_text", text=answer)])),
                dict(type="event_msg", payload=dict(type="agent_message", message=answer)),
                dict(type="event_msg", payload=dict(type="task_complete", turn_id=turn, duration_ms=(i + 1) * 1000)),
            ])
        # Same envelope as the real CLI's thread/compact/start. The title
        # itself is arbitrary model output, not a reliable classification.
        turn = str(uuid.uuid4())
        records.extend([
            dict(type="event_msg", payload=dict(type="task_started", turn_id=turn)),
            dict(type="response_item", metadata=dict(compaction_output=True),
                 payload=dict(type="message", role="assistant", content=[
                     dict(type="output_text", text="## Active task\nFix two visual issues COMPACT_SECRET")])),
            dict(type="compacted", payload=dict(message="CONTEXT_SECRET")),
            dict(type="event_msg", payload=dict(type="item_completed", thread_id=thread, turn_id=turn,
                 item=dict(type="ContextCompaction"))),
            dict(type="event_msg", payload=dict(type="task_complete", turn_id=turn, last_agent_message=None)),
        ])
        write(logs / f"rollout-2026-12-15T11-31-40-{name}.jsonl", records, 40 - end)
    write(root / ".codex" / "session_index.jsonl", [
        dict(id=str(uuid.uuid4()), thread_name="TITLE_SECRET"),
        dict(id=thread, thread_name="旧名称"),
        dict(id=thread, thread_name="重命名的任务"),
    ])
    common = dict(sessionId=sid, cwd=str(project))
    write(root / ".claude" / "projects" / "shared" / (sid + ".jsonl"), [
        dict(**common, type="user", uuid=str(uuid.uuid4()), message=dict(role="user", content="第二个会话")),
        dict(type="custom-title", sessionId=sid, customTitle="地图项目检查"),
        dict(**common, type="assistant", uuid=str(uuid.uuid4()), message=dict(role="assistant",
             content=[dict(type="thinking", thinking="THOUGHT_SECRET"),
                      dict(type="text", text="另一个回复")], stop_reason="end_turn")),
    ])
    return "codex:" + thread, "claude:" + sid, expected


def verify(hub):
    if os.name == "nt" and hub.suffix.lower() != ".exe":
        hub = hub.with_suffix(".exe")
    program = str(hub.resolve(strict=True))
    with tempfile.TemporaryDirectory(prefix="ah-history-") as tmp:
        root = Path(tmp).resolve()
        codex, claude, expected = fixture(root)
        with subprocess.Popen([program, "--stdio"], cwd=root, env=sandbox(root), text=True,
                              encoding="utf8", stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
            timer = threading.Timer(30, child.kill)
            timer.start()

            def call(op, **args):
                child.stdin.write(json.dumps(dict(op=op, **args)) + "\n")
                child.stdin.flush()
                line = child.stdout.readline()
                check(line, "AgentHub exited or timed out")
                check("_SECRET" not in line, "Raw context, tool or thought text leaked")
                result = json.loads(line)
                check(result["ok"], f"Unexpected failure of {op}")
                return result

            def snapshot():
                return {r["sourceId"]: r for r in call("snapshot")["sessions"]}

            def page(key, limit, messages, more):
                call("history", id=rows[key]["id"], limit=limit)
                for _ in range(150):
                    current = snapshot()
                    row = current[key]
                    check(all("history" not in v for k, v in current.items() if k != key),
                          "The inactive card retained a transcript")
                    if "history" in row and not row["historyLoading"]:
                        break
                    time.sleep(.02)
                else:
                    raise AssertionError("Transcript load timed out")
                check(row["historyMore"] == more, "Wrong pagination state")
                for msg in row["history"]:
                    if key == codex and msg["role"] == "assistant":
                        check(msg.get("workSeconds") == int(msg["text"].split()[-1]) + 1 and
                              msg.get("workSummary") == "执行了 1 条命令", "Wrong work attachment")
                    else:
                        check("workSeconds" not in msg and "workSummary" not in msg, "Work crossed a boundary")
                got = [(m["role"], m["text"]) for m in row["history"]]
                check(got == messages, f"Wrong {key} timeline ({len(got)} vs {len(messages)} messages)")

            try:
                call("watch", enabled=True)
                for _ in range(150):
                    rows = snapshot()
                    if codex in rows and claude in rows:
                        break
                    time.sleep(.05)
                check(set(rows) == {codex, claude}, "Missing or unexpected external thread")
                check(all("history" not in r for r in rows.values()), "Read history before selection")
                check(rows[codex].get("maintenance") and rows[codex]["lastAssistant"] == expected[-1][1],
                      "Standalone compaction replaced the last reply or appeared as a job")
                for key, title, user in ((codex, "重命名的任务", "第 39 个问题"), (claude, "地图项目检查", "第二个会话")):
                    item = rows[key]
                    check(item["project"] == "project" and item.get("title") == title
                          and item["lastUser"] == user, "Wrong external project, title or prompt")
                page(codex, 32, expected[-32:], True)
                page(codex, 128, expected, False)
                page(claude, 32, [("user", "第二个会话"), ("assistant", "另一个回复")], False)
                call("historyClose", id=rows[codex]["id"])
                check(len(snapshot()[claude]["history"]) == 2, "A stale close cleared the selected card")
                call("historyClose", id=rows[claude]["id"])
                check(all("history" not in r for r in snapshot().values()), "History survived close")
                page(codex, 32, expected[-32:], True)
                call("watch", enabled=False)
                check(not snapshot(), "External history survived watch disable")
                call("shutdown")
                check(child.wait(timeout=6) == 0, "AgentHub shutdown failed")
            finally:
                if child.poll() is None:
                    child.kill()
                timer.cancel()
    print("PASS history: 32/80 Codex messages, no internal compaction output, Claude switch and close.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hub", type=Path, required=True)
    verify(parser.parse_args().hub)
