#!/usr/bin/env python3
"""Offline Pi/Step Code RPC smoke test for the Linux --stdio bridge."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

SID = "91223344-89ab-4cde-8fab-0123456789ab"
CLIENTS = {"pi": ("Pi", ".pi"), "step": ("Step Code", ".stepcode")}
PROMPT = "继续原任务\n只需说明结果"
ANSWER = "已核对原会话"


def check(ok, reason):
    if not ok:
        raise AssertionError(reason)


def transcript(root, cli):
    profile = root / CLIENTS[cli][1] / "agent"
    return profile / "sessions" / "work" / f"2026-01-01T00-00-00Z_{SID}.jsonl"


def append(path, *rows):
    with path.open("a", encoding="utf8") as out:
        for row in rows:
            print(json.dumps(row), file=out)


def turn(q, a, parent, prompt, answer):
    return [dict(type="message", id=q, parentId=parent, message=dict(role="user", content=prompt)),
            dict(type="message", id=a, parentId=q, message=dict(
                role="assistant", content=[dict(type="text", text=answer)], stopReason="stop"))]


def serve(root, cli):
    def emit(**frame):
        print(json.dumps(frame), flush=True)

    def record(name):
        with (root / "trace").open("a") as out:
            print(name, file=out)

    record("launch")
    mode = (root / "mode").read_text()
    path = transcript(root, cli)
    profile = str(path.parents[2])
    args = ["--mode", "rpc", "--no-tools", "--no-extensions", "--no-prompt-templates",
            "--no-skills", "--no-context-files", "--no-approve"]
    if cli == "pi":
        args += ["--no-mcp", "--agent-dir", profile]
    else:
        check(os.environ["STEP_CODING_AGENT_DIR"] == profile, "wrong Step profile")
        args += ["--no-update-check"]
    check(sys.argv[1:] == args + ["--session", str(path)], "wrong CLI flags or session")
    check(Path.cwd() == root / "work tree", "wrong workspace")
    for line in sys.stdin:
        req = json.loads(line)
        record(req.get("type"))
        if req["type"] == "get_state":
            check(req == {"id": "verify", "type": "get_state"}, "wrong state request")
            if mode == "raced":
                append(path, *turn("q2", "a2", "a", "different", "new reply"))
            emit(type="response", command="get_state", id=req["id"], success=True, data=dict(
                sessionId="other" if mode == "id" else SID,
                sessionFile=str(path.parent / "other.jsonl" if mode == "file" else path),
                isStreaming=mode == "busy", isCompacting=False, pendingMessageCount=0, messageCount=2))
            continue
        check(mode == "ok" and req == {"id": "reply", "type": "prompt", "message": PROMPT},
              "unexpected, duplicate or misdirected prompt")
        emit(type="response", command="prompt", id=req["id"], success=True,
             **({"data": {"disposition": "started"}} if cli == "pi" else {}))
        emit(type="message_update", assistantMessageEvent=dict(type="thinking_delta", delta="FORBIDDEN_"))
        emit(type="message_update", assistantMessageEvent=dict(type="text_delta", delta=ANSWER[:2]))
        rows = turn("q2", "a2", "a", PROMPT, ANSWER)
        append(path, *rows)
        emit(type="message_end", message=rows[-1]["message"])
        emit(type="agent_end", willRetry=False)
        emit(type="agent_settled", **({"aborted": False} if cli == "pi" else {}))


def run(hub, root, cli, mode):
    agent = CLIENTS[cli][0]
    work = root / "work tree"
    work.mkdir()
    path = transcript(root, cli)
    path.parent.mkdir(parents=True)
    append(path, dict(type="session", id=SID, cwd=str(work)), *turn("q", "a", None, "hi", "hello"))
    (root / "mode").write_text(mode)
    trace = root / "trace"
    trace.touch()
    peer = root / cli
    peer.write_text(f"#!{sys.executable}\n" + Path(__file__).read_text(encoding="utf8").split("\n", 1)[1],
                    encoding="utf8")
    peer.chmod(0o700)
    env = dict(HOME=str(root), PATH="/usr/bin:/bin", LANG="C.UTF-8", PYTHONUTF8="1")
    env["AGENTHUB_" + cli.upper()] = str(peer)
    with subprocess.Popen([str(hub), "--stdio"], cwd=root, env=env, text=True, encoding="utf8",
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        timer = threading.Timer(25, proc.kill)
        timer.start()

        def call(op, **data):
            print(json.dumps(dict(op=op, **data)), file=proc.stdin, flush=True)
            line = proc.stdout.readline()
            check(line and "FORBIDDEN_" not in line, (agent, mode, "no response or thought leak"))
            reply = json.loads(line)
            check(reply["ok"], (agent, mode, op, reply.get("error")))
            return reply

        def wait(predicate):
            deadline = time.monotonic() + 9
            while time.monotonic() < deadline:
                for row in call("snapshot")["sessions"]:
                    if row["agent"] == agent and predicate(row):
                        return row
                time.sleep(.03)
            raise TimeoutError((agent, mode, trace.read_text()))

        try:
            call("watch", enabled=True)
            card = wait(lambda r: r.get("relay") == "resume" and r.get("canReply"))
            check(not trace.stat().st_size, "Discovery launched CLI")
            call("send", id=card["id"], request=card["request"], text=PROMPT)
            if mode == "ok":
                wait(lambda r: r["status"] == "done" and ANSWER in (r.get("detail"), r.get("lastAssistant")))
            else:
                wait(lambda r: r.get("verifyError") or r["status"] == "error")
        finally:
            if proc.poll() is None:
                proc.stdin.close()
                proc.wait(timeout=5)
            timer.cancel()
            if (root / "failure").exists():
                raise AssertionError((root / "failure").read_text())
        actual = trace.read_text().splitlines()
        expected = ["launch", "get_state"] + (["prompt"] if mode == "ok" else [])
        check(actual == expected, (agent, mode, actual, expected))


if __name__ == "__main__":
    script = Path(__file__).resolve()
    if script.name in CLIENTS:
        try:
            serve(script.parent, script.name)
        except Exception as exc:
            (script.parent / "failure").write_text(str(exc))
            raise
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--hub", required=True, type=Path)
        hub = parser.parse_args().hub.resolve(strict=True)
        check(sys.platform.startswith("linux"), "This fixture uses Linux executables")
        for cli in CLIENTS:
            for mode in ("ok", "id", "file", "busy", "raced"):
                with tempfile.TemporaryDirectory(prefix="agenthub-pi-") as tmp:
                    run(hub, Path(tmp).resolve(), cli, mode)
        print("PASS Pi and Step Code RPC restore, exact targeting and refusal cases.")
