#!/usr/bin/env python3
"""Offline stdio test for Antigravity, ZCode and OpenCode on all three OSes.

    python3 scripts/verify-extra-history.py --hub target/debug/agenthub
"""
import argparse
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import threading
import time


def check(ok, reason):
    if not ok:
        raise AssertionError(reason)


def db_session(agent):
    return "session_legacy.594e9b9d" if agent == "zcode" else "test"


def fixture(root):
    now = int(time.time() * 1000)
    for folder, sid in (("antigravity", "app"), ("antigravity-cli", "cli"), ("antigravity-ide", "ide"),
                        ("antigravity-cli", "conflict"), ("antigravity", "conflict")):
        logs = root / ".gemini" / folder / "brain" / sid / ".system_generated" / "logs"
        logs.mkdir(parents=True)
        records = []
        for n in range(40):
            prompt = dict(step_index=n*3, type="USER_INPUT", source="USER_EXPLICIT", created_at=now,
                          content=f"<USER_REQUEST>{sid}问题{n}</USER_REQUEST><ADDITIONAL_METADATA>HIDDEN</ADDITIONAL_METADATA>")
            if n == 0:
                prompt["cwd"] = str(root / "海洋工程")
                if sid == "app":
                    prompt["conversationTitle"] = "海洋巡检"
            records.append(prompt)
            records.append(dict(type="TOOL_RESPONSE", step_index=n*3+1, content="HIDDEN"))
            answer = dict(type="PLANNER_RESPONSE", status="DONE", source="MODEL", step_index=n*3+2,
                          content=f"{sid}回答{n}", thinking="HIDDEN", created_at=now)
            records.extend([answer, answer])
        (logs / "transcript.jsonl").write_bytes(
            "".join(json.dumps(r, ensure_ascii=False)+"\r\n" for r in records).encode("utf8"))
    brain = root / ".gemini" / "antigravity" / "brain"
    subagents = brain / "app" / ".system_generated" / "subagents"
    subagents.mkdir()
    (subagents / "child.json").write_text('{"conversationId":"child","subagentDescriptor":{}}', encoding="utf8")
    for ident, meta in (("child", {}), ("nested", {"rootConversationId": "app"})):
        logs = brain / ident / ".system_generated" / "logs"
        logs.mkdir(parents=True)
        (logs / "transcript.jsonl").write_text(
            json.dumps(dict(type="USER_INPUT", content="HIDDEN", **meta))+"\n", encoding="utf8")
    for agent, file in (("zcode", ".zcode/cli/db/db.sqlite"), ("opencode", ".local/share/opencode/opencode.db")):
        path = root / file
        path.parent.mkdir(parents=True, exist_ok=True)
        sid = db_session(agent)
        db = sqlite3.connect(path)
        try:
            db.executescript("""
                CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT, time_updated INT, title TEXT);
                CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT, time_created INT, data TEXT, sequence INT);
                CREATE TABLE part(message_id TEXT, session_id TEXT, data TEXT, sequence INT);
            """)
            db.execute("INSERT INTO session VALUES(?,?,?,?)", (sid, str(root / "海洋工程"), now, agent+"巡检"))
            db.execute("ALTER TABLE session ADD COLUMN parent_id TEXT")
            db.execute("INSERT INTO session VALUES(?,?,?,?,?)", ("child", str(root), now, "HIDDEN", sid))
            for n, role in enumerate(("user", "assistant")):
                mid = "mid_" + str(n)
                data = dict(role=role, finish="stop", time=dict(created=now, completed=now))
                db.execute("INSERT INTO message VALUES(?,?,?,?,?)", (mid, sid, now, json.dumps(data), n))
                for kind, label in (("text", agent+role), ("reasoning", "HIDDEN"), ("tool", "HIDDEN")):
                    db.execute("INSERT INTO part VALUES(?,?,?,?)",
                               (mid, sid, json.dumps(dict(type=kind, text=label)), 0))
            db.commit()
        finally:
            db.close()


def verify(hub):
    if os.name == "nt" and hub.suffix.lower() != ".exe":
        hub = hub.with_suffix(".exe")
    program = str(hub.resolve(strict=True))
    with tempfile.TemporaryDirectory(prefix="hub-log-") as tmp:
        root = Path(tmp).resolve()
        fixture(root)
        env = {k: os.environ[k] for k in ("SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "SYSTEMDRIVE")
               if k in os.environ}
        for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TMP", "TEMP", "TMPDIR", "PATH"):
            env[key] = str(root)
        for agent in ("CODEX", "CLAUDE", "AGY", "ZCODE_ACP"):
            env["AGENTHUB_" + agent] = str(root / "missing.exe")
        with subprocess.Popen([program, "--stdio"], cwd=root, env=env, text=True,
                              encoding="utf8", stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
            timer = threading.Timer(35, child.kill)
            timer.start()

            def call(op, **args):
                child.stdin.write(json.dumps(dict(op=op, **args)) + "\n")
                child.stdin.flush()
                line = child.stdout.readline()
                check(line and "HIDDEN" not in line, "Exited unexpectedly or exposed hidden text")
                response = json.loads(line)
                check(response["ok"], f"Command failed {op}")
                return response

            def snapshot():
                return {r["sourceId"]: r for r in call("snapshot")["sessions"]}

            def history(key, limit):
                call("history", id=rows[key]["id"], limit=limit)
                for _ in range(150):
                    page = snapshot()
                    check(all(k == key or "history" not in r for k, r in page.items()), "Leaked another page")
                    if page[key].get("historyLoading") is False:
                        return page[key]
                    time.sleep(0.025)
                raise TimeoutError("No page returned")

            try:
                call("watch", enabled=True)
                for _ in range(150):
                    rows = snapshot()
                    if len(rows) >= 6:
                        break
                    time.sleep(0.05)
                check(len(rows) == 6, f"Expected 6 distinct rows, got {list(rows)}")
                check(all("history" not in v for v in rows.values()), "Preloaded chat body")
                for origin in ("app", "cli", "ide", "conflict"):
                    key = "antigravity:" + origin
                    check(rows[key]["agyOrigin"] == origin, "Incorrect Antigravity origin")
                    page = history(key, 12)
                    if origin == "conflict":
                        check(not page["history"] and not page.get("lastUser") and not page.get("title"),
                              "Mixed clients sharing an id")
                        continue
                    check(page["project"] == "海洋工程"
                          and page.get("title") == ("海洋巡检" if origin == "app" else origin+"问题0")
                          and page.get("lastUser") == origin+"问题39", "Wrong Antigravity list preview")
                    check(len(page["history"]) == 12 and page["historyMore"], "Expected earlier turns")
                    check(page["history"][0]["text"] == origin + "问题34", "Wrong start")
                    full = history(key, 100)
                    check(not full["historyMore"] and len(full["history"]) == 80, "Wrong history length")
                    check(full["history"][-1]["text"] == origin + "回答39", "Wrong last reply")
                    if origin in ("app","ide"):
                        check(full["relay"] == "agyUnsupported", "Original app is not a writable CLI thread")
                        excerpt = call("historyDraft", id=full["id"])
                        check(excerpt["count"] == 8 and origin + "问题36" in excerpt["draft"]
                              and origin + "问题35" not in excerpt["draft"]
                              and "引用结束" in excerpt["draft"], "Context exceeded selected window")
                        check(len(snapshot()) == 6, "Preparing a draft must not start a new session")
                for agent in ("opencode", "zcode"):
                    key = agent + ":" + db_session(agent)
                    check(rows[key]["project"] == "海洋工程" and rows[key].get("title") == agent+"巡检"
                          and rows[key].get("lastUser") == agent+"user", "Wrong database list preview")
                    page = history(key, 10)
                    check([m["text"] for m in page["history"]] == [agent+"user", agent+"assistant"],
                          "Wrong SQLite text")
                call("historyClose", id=rows[key]["id"])
                check(all("history" not in v for v in snapshot().values()), "History remained after close")
                call("watch", enabled=False)
                check(not snapshot(), "History remained after disabling observation")
                call("shutdown")
                check(child.wait(timeout=6) == 0, "Shutdown failed")
            finally:
                if child.poll() is None:
                    child.kill()
                timer.cancel()
    print("PASS offline Antigravity App/CLI/IDE history (80 messages each), paging, collisions, "
          "ZCode/OpenCode databases, tool and metadata filtering, cleanup.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hub", type=Path, required=True)
    verify(parser.parse_args().hub)
