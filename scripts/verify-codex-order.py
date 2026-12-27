#!/usr/bin/env python3
"""The last message and terminal event can precede turn/start's response."""
import argparse
import json
import os
from pathlib import Path
import runpy
import sys
import time

SID = "01a27951-4faf-7fe3-972e-62ff266fec40"
OLD = "01a27951-4faf-7fe3-972e-62ff266fec41"
NEW = "01a27951-4faf-7fe3-972e-62ff266fec42"


def peer():
    root = Path(os.environ["HOME"])
    meta = dict(id=SID, cwd=str(root / "project"), modelProvider="test", status=dict(type="idle"))
    for line in sys.stdin:
        rpc = json.loads(line)
        method = rpc["method"]
        if method == "initialized":
            continue
        if method == "initialize":
            result = {}
        elif method == "thread/read":
            result = dict(thread=meta)
        elif method == "thread/queue/list":
            print(json.dumps(dict(id=rpc["id"], error=dict(code=-32601, message="unsupported"))), flush=True)
            continue
        elif method == "thread/turns/list":
            result = dict(data=[dict(id=OLD, status="completed")])
        elif method == "thread/resume":
            result = dict(thread=meta, cwd=meta["cwd"], modelProvider="test", approvalPolicy="on-request",
                          approvalsReviewer="user", sandbox=dict(type="readOnly", networkAccess=False))
        elif method == "turn/start":
            assert rpc["params"]["threadId"] == SID and rpc["params"]["input"][0]["text"] == "next"
            (root / "peer-pid").write_text(str(os.getpid()))
            for tid, status in ((NEW, "completed"), (OLD, "failed")):
                item = dict(type="agentMessage", text="new answer" if tid == NEW else "not this")
                print(json.dumps(dict(method="item/completed", params=dict(threadId=SID, turnId=tid, item=item))))
                turn = dict(id=tid, status=status, durationMs=1234)
                print(json.dumps(dict(method="turn/completed", params=dict(threadId=SID, turn=turn))), flush=True)
            result = dict(turn=dict(id=NEW, status="inProgress"))
        else:
            raise AssertionError(method)
        print(json.dumps(dict(id=rpc["id"], result=result)), flush=True)


def check(hub, root):
    from fixture_cli import peer_env, assert_peer_exited
    scripts = Path(__file__).resolve().parent
    Peer = runpy.run_path(str(scripts / "verify-codex.py"))["Peer"]
    write = runpy.run_path(str(scripts / "verify-log-history.py"))["write"]
    project = root / "project"
    project.mkdir()
    env = peer_env(root, "codex", __file__)
    env["CODEX_HOME"] = str(root / ".codex")
    logs = root / ".codex" / "sessions" / time.strftime("%Y/%m/%d")
    write(logs / f"rollout-2026-12-15T11-31-40-{SID}.jsonl", [
        dict(type="session_meta", payload=dict(id=SID, cwd=str(project))),
        dict(type="event_msg", payload=dict(type="task_started", turn_id=OLD)),
        dict(type="event_msg", payload=dict(type="user_message", message="old")),
        dict(type="event_msg", payload=dict(type="agent_message", message="old answer")),
        dict(type="event_msg", payload=dict(type="task_complete", turn_id=OLD)),
    ])
    with Peer([str(hub), "--stdio"], env, root) as client:
        def wait(ready):
            until = time.monotonic() + 8
            while time.monotonic() < until:
                rows = client.hub("snapshot")["sessions"]
                if len(rows) == 1 and ready(rows[0]):
                    return rows[0]
                time.sleep(.02)
            raise AssertionError([(r.get("summary"), r.get("relay"), r.get("verifyError")) for r in rows])
        client.hub("watch", enabled=True)
        record = wait(lambda r: r.get("relay") == "resume")
        client.hub("send", id=record["id"], request=record["request"], text="next")
        done = wait(lambda r: r.get("lastAssistant") == "new answer" and r.get("relay") == "resume")
        assert done["id"] == record["id"] and done["turnId"] == NEW and done["status"] == "done"
        assert_peer_exited(root)
        client.hub("shutdown")
    print("PASS: an out-of-order turn ended with its own answer and released the external Codex peer.")


if __name__ == "__main__":
    if Path(__file__).name == "codex":
        peer()
    else:
        from fixture_cli import hub_path, workspace
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--hub", type=Path, required=True)
        with workspace("ah-order-") as tmp:
            check(hub_path(parser.parse_args().hub), tmp)
