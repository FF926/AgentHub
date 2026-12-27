#!/usr/bin/env python3
"""Offline ACP fixture. No real agy account is needed.

Run python3 scripts/verify-agy-resume.py --hub target/debug/agenthub
"""
import argparse
import json
import os
import sqlite3
from pathlib import Path
import subprocess
import sys
import threading
import time

SID = "60e9d6a1-9261-441d-96fe-fc68291e5cad"
OTHER = "86866a18-28a2-426e-ad89-2900291e5cad"
BEFORE = ["上一轮检查了哪些图层？", "已核对底图和标注。"]
MESSAGES = ["沿用原上下文，补查道路。", "道路已核对。", "继续检查水系。", "水系已核对。"]
PENDING = ("permission_cancel", "form_disconnect", "form_end", "permission_ordered")


def check(ok, why):
    if not ok:
        raise AssertionError(why)


def serve(root):
    check(sys.argv[1:] == ["acp"], "Unexpected agy invocation")
    mode = (root / "mode").read_text()
    project = root / "测试项目"
    directory = root / "其他目录" if mode == "changed" else project

    def emit(**frame):
        print(json.dumps(dict(jsonrpc="2.0", **frame), ensure_ascii=False), flush=True)

    def receive():
        line = sys.stdin.readline()
        if not line:
            raise SystemExit
        frame = json.loads(line)
        with (root / "trace").open("a") as f:
            f.write(frame.get("method", "unsolicited reply") + "\n")
        check(frame["jsonrpc"] == "2.0", "Protocol version")
        return frame

    def request(method):
        frame = receive()
        check(frame.get("method") == method, f"Expected {method}, got {frame.get('method')}")
        return frame["id"], frame["params"]

    def say(session, body, kind="agent_message_chunk"):
        emit(method="session/update", params={"sessionId": session, "update": {
            "sessionUpdate": kind, "content": {"type": "text", "text": body}}})

    init, args = request("initialize")
    check(args["protocolVersion"] == 1, "Expected ACP 1")
    caps = {"list": {}}
    loading = mode in {"load", "load_raced"}
    if not loading:
        caps["resume"] = {}
    emit(id=init, result={"protocolVersion": 1, "agentCapabilities": {
        "loadSession": True, "sessionCapabilities": caps}})
    first, _ = request("session/list")
    emit(id=first, result={"sessions": [{"sessionId": OTHER, "cwd": str(project)}],
                           "nextCursor": "opaque-cursor-1"})
    second, params = request("session/list")
    check(params.get("cursor") == "opaque-cursor-1", "Lost list pagination")
    item = {"sessionId": SID, "cwd": str(directory), "title": "FORBIDDEN_SESSION_TITLE"}
    if mode == "busy":
        item["locked"] = True
    emit(id=second, result={"sessions": [] if mode == "absent" else [item]})

    # A probe must disconnect after listing. Only a confirmed send reaches here.
    restore, selected = request("session/load" if loading else "session/resume")
    check(selected == {"cwd": str(project), "sessionId": SID, "mcpServers": []},
          "Wrong thread, cwd or MCP servers")
    if mode == "missing":
        emit(id=restore, error={"code": -32002, "message": "Session not found"})
    elif mode == "mismatch":
        emit(id=restore, result={"sessionId": OTHER})
    elif mode == "permission":
        emit(id="restoring", method="session/request_permission", params={
            "sessionId": SID, "toolCall": {"title": "FORBIDDEN_TOOL", "rawInput": {}},
            "options": [{"kind": "allow_once", "optionId": "yes"},
                        {"kind": "reject_once", "optionId": "no"}]})
    else:
        if loading:
            say(SID, "FORBIDDEN_REPLAY_USER", "user_message_chunk")
            say(SID, "FORBIDDEN_REPLAY_REPLY")
        if mode == "load_raced":
            # The original CLI starts work while the successful load is pending.
            time.sleep(.05)
            log = root / "home/.gemini/antigravity-cli/brain" / SID / ".system_generated/logs/transcript.jsonl"
            with log.open("a", encoding="utf8") as stream:
                stream.write(json.dumps(dict(type="USER_INPUT", source="USER_EXPLICIT",
                                             content="原客户端已开启新任务")) + "\n")
        emit(id=restore, result={})
    # Each prompt reconnects to the exact same session in a fresh peer.
    i = (root / "trace").read_text().count("session/prompt")
    (root / "peer-pid").write_text(str(os.getpid()))
    prompt_id, body = request("session/prompt")
    check(body["sessionId"] == SID and body["prompt"] == [
        {"type": "text", "text": MESSAGES[2*i]}], "Wrong conversation or prompt")
    if mode in PENDING and i == 0:
        def ask():
            emit(id="q", method="elicitation/create", params={
                "sessionId": SID, "mode": "form", "message": "查询哪个图层？",
                "requestedSchema": {"type": "object", "properties": {"layer": {"type": "string"}}}})

        if mode.startswith("permission"):
            emit(id="p", method="session/request_permission", params={
                "sessionId": SID, "toolCall": {"title": "读取图层", "rawInput": {"path": "map.json"}},
                "options": [{"kind": "allow_once", "optionId": "yes"},
                            {"kind": "reject_once", "optionId": "no"}]})
        else:
            ask()
        if mode == "permission_ordered":
            ask()
        say(SID, MESSAGES[1][:2])
        if mode == "form_end":
            for _ in range(100):
                say(SID, "FORBIDDEN_THOUGHT", "agent_thought_chunk")
        say(OTHER, "FORBIDDEN_FOREIGN")
        say(SID, MESSAGES[1][2:])
        if mode == "permission_ordered":
            answer = receive()
            check(answer["id"] == "p" and answer["result"] == {
                "outcome": {"outcome": "selected", "optionId": "yes"}}, "Wrong permission")
            answer = receive()
            check(answer["id"] == "q" and answer["result"] == {
                "action": "accept", "content": {"layer": "道路"}}, "Wrong answer")
        else:
            end = time.monotonic() + 6
            while not (root / "release").exists() and time.monotonic() < end:
                time.sleep(.01)
            if mode == "form_disconnect":
                return
        emit(id=prompt_id, result={"stopReason": "cancelled" if mode == "permission_cancel" else "end_turn"})
        receive()
        raise AssertionError("Reply after prompt ended")
    say(OTHER, "FORBIDDEN_FOREIGN")
    say(SID, "FORBIDDEN_THOUGHT", "agent_thought_chunk")
    answer = MESSAGES[2*i+1]
    say(SID, answer[:2])
    say(SID, answer[2:])
    emit(id=prompt_id, result={"stopReason": "end_turn"})
    receive()
    raise AssertionError("Extra request")


def run(hub, root, mode):
    project = root / "测试项目"
    project.mkdir()
    (root / "其他目录").mkdir()
    home = root / "home"
    origin = {"app": "antigravity", "ide": "antigravity-ide"}.get(mode, "antigravity-cli")
    folder = home / ".gemini" / origin / "brain" / SID / ".system_generated" / "logs"
    folder.mkdir(parents=True)
    # No local cwd. Resolve the original project's exact path through session/list.
    entries = [dict(type="USER_INPUT", source="USER_EXPLICIT", content=BEFORE[0]),
               dict(type="PLANNER_RESPONSE", source="MODEL", status="DONE", content=BEFORE[1])]
    log = folder / "transcript.jsonl"
    log.write_text("".join(json.dumps(r) + "\n" for r in entries))
    from fixture_cli import isolated_env, make_peer
    env = isolated_env(home)
    env["AGENTHUB_AGY"] = make_peer(root / "agy", __file__)
    state = root / "mode"
    state.write_text("resume" if mode == "changed" else mode)
    trace = root / "trace"
    trace.touch()
    with subprocess.Popen([str(hub), "--stdio"], env=env, text=True, encoding="utf8",
                          cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        watchdog = threading.Timer(22, proc.kill)
        watchdog.start()

        def op(kind, success=True, **params):
            proc.stdin.write(json.dumps(dict(op=kind, **params)) + "\n")
            proc.stdin.flush()
            line = proc.stdout.readline()
            check(line and "FORBIDDEN_" not in line, f"{mode}: timeout or leaked metadata")
            result = json.loads(line)
            check(result["ok"] == success, f"{mode} {kind}: unexpected result {result.get('error')}")
            return result

        def act(kind, row, **kw):
            op(kind, id=row["id"], request=row["request"], **kw)

        def wait(condition, timeout=8):
            end = time.monotonic() + timeout
            while time.monotonic() < end:
                rows = op("snapshot")["sessions"]
                for row in rows:
                    if condition(row):
                        return row
                time.sleep(0.015)
            brief = [(r["status"], r.get("relay"), r.get("summary")) for r in rows]
            raise TimeoutError(f"{mode}: {brief} {trace.read_text()}")

        def history(row):
            op("history", id=row["id"], limit=32)
            data = wait(lambda r: r["id"] == row["id"] and r.get("historyLoading") is False)
            return [(v["role"], v["text"]) for v in data["history"]]

        try:
            op("watch", enabled=True)
            card = wait(lambda r: r.get("sourceId") == "antigravity:" + SID)
            if mode in {"app", "ide"}:
                check(card.get("relay") not in ("agyCheck", "agyResume"), f"{mode} exposed CLI restore")
                act("checkAgy", card, success=False)
                check(not trace.stat().st_size, f"{mode} triggered CLI")
                return
            check(card.get("relay") == "agyCheck", "CLI restore missing")
            act("send", card, success=False, text="unexpected")
            act("checkAgy", card)
            resolved = wait(lambda r: r.get("relay") == "agyResume" or r.get("verifyError"))
            check(trace.read_text().splitlines() == ["initialize", "session/list", "session/list"],
                  "Probe did anything besides exact listing")
            if mode in {"busy", "absent"}:
                check(resolved.get("relay") != "agyResume", "Busy/missing session accepted")
                return
            check(resolved["cwd"] == str(project) and resolved["relay"] == "agyResume",
                  "Did not confirm correct working folder")
            if mode == "changed":
                state.write_text("changed")
            act("send", resolved, text=MESSAGES[0])
            act("send", resolved, text=MESSAGES[0], success=False)
            if mode in PENDING:
                permission = mode.startswith("permission")
                expected = "approval" if permission else "question"
                pending = wait(lambda r: r["status"] == expected)
                if mode == "permission_ordered":
                    act("approve", pending, allow=True)
                    question = wait(lambda r: r["status"] == "question")
                    act("send", question, text="道路")
                else:
                    (root / "release").touch()
                if mode in {"form_end", "permission_ordered"}:
                    finished = wait(lambda r: r["status"] == "done" and r["detail"] == MESSAGES[1], 3)
                else:
                    wait(lambda r: r["id"] == card["id"] and r.get("relay") == "agyCheck", 3)
                if permission:
                    act("approve", pending, allow=True, success=False)
                else:
                    act("send", pending, text="道路", success=False)
                from fixture_cli import assert_peer_exited
                assert_peer_exited(root)
                if mode == "form_end":
                    act("send", finished, text=MESSAGES[2])
                    wait(lambda r: r["status"] == "done" and r["detail"] == MESSAGES[3])
                    assert_peer_exited(root)
                check(trace.read_text().count("unsolicited reply") == (2 if mode == "permission_ordered" else 0),
                      "Unexpected RPC reply")
                return
            if mode in {"changed", "missing", "mismatch", "permission", "load_raced"}:
                error = wait(lambda r: r["status"] == "error" or r.get("verifyError")
                             or "session/prompt" in trace.read_text())
                if mode == "missing":
                    check("找不到" in str(error), "Did not identify -32002")
                methods = trace.read_text()
                check("session/prompt" not in methods and "unsolicited reply" not in methods,
                      "Prompt or tool approval escaped a failed restore")
                if mode == "changed":
                    check("session/resume" not in methods, "Restored after cwd changed")
                if mode == "load_raced":
                    check(methods.count("session/load") == 1 and "正在使用" in str(error),
                          "Failed to detect new CLI activity during load")
                return
            active = wait(lambda r: r["status"] == "done" and r["detail"] == MESSAGES[1])
            check(active["sourceId"] == card["sourceId"], "Wrong restored identity")
            from fixture_cli import assert_peer_exited
            assert_peer_exited(root)
            act("send", active, text=MESSAGES[2])
            completed = wait(lambda r: r["status"] == "done" and r["detail"] == MESSAGES[3])
            assert_peer_exited(root)
            check(trace.read_text().count("session/load" if mode == "load" else "session/resume") == 2,
                  "A follow-up must recheck and restore the original session")
            check(completed["id"] == active["id"], "Second prompt changed session")
            expected = [("user" if i % 2 == 0 else "assistant", msg)
                        for i, msg in enumerate(BEFORE + MESSAGES)]
            actual = history(completed)
            check(actual == expected, f"{mode}: wrong history {actual}")
            check(trace.read_text().count("session/prompt") == 2, "Duplicate submission")
        finally:
            if proc.poll() is None:
                proc.stdin.close()
                proc.wait(timeout=4)
            watchdog.cancel()
            check("session/new" not in trace.read_text(), "Unexpected fallback to new session")
            if (root / "failure").exists():
                raise AssertionError((root / "failure").read_text())


def opencode_peer(root):
    check(sys.argv[1:] == ["acp"], "OpenCode must only be started in ACP mode")
    mode = (root / "mode").read_text()
    cwd = str(root / "work")
    sid = "ses_original"
    caps = {"sessionCapabilities": {"list": {}, "resume": {}}}
    for line in sys.stdin:
        rpc = json.loads(line)
        method = rpc["method"]
        args = rpc["params"]
        with (root / "trace").open("a") as f:
            f.write(method + "\n")
        if method == "initialize":
            result = {"protocolVersion": 1, "agentCapabilities": caps}
        elif method == "session/list":
            item = {"sessionId": sid, "cwd": str(root) if mode == "wrong" else cwd}
            if mode == "child":
                item["_meta"] = {"opencode/child-session": {"parentID": "ses_parent"}}
            result = {"sessions": [item]}
        elif method == "session/resume":
            check(args == {"sessionId": sid, "cwd": cwd, "mcpServers": []}, "inexact resume")
            if mode == "raced":
                with sqlite3.connect(root / ".local/share/opencode/opencode.db") as db:
                    db.execute("INSERT INTO message VALUES('msg_new',?,'{\"role\":\"user\"}',?)",
                               (sid, int(time.time()*1000)+1))
            result = {"sessionId": sid}
        elif method == "session/prompt":
            (root / "peer-pid").write_text(str(os.getpid()))
            turn = (root / "trace").read_text().count("session/prompt")
            prompt = "继续测试" if turn == 1 else "再次测试"
            check(mode == "ok" and args["sessionId"] == sid and
                  args["prompt"] == [{"type": "text", "text": prompt}], "wrong prompt")
            result = {"stopReason": "end_turn"}
        else:
            raise AssertionError("Unexpected method " + method)
        print(json.dumps(dict(jsonrpc="2.0", id=rpc["id"], result=result)), flush=True)


def run_opencode(hub, root, mode):
    work = root / "work"
    work.mkdir()
    directory = root / ".local/share/opencode"
    directory.mkdir(parents=True)
    db = sqlite3.connect(directory / "opencode.db")
    db.execute("CREATE TABLE session(id TEXT, directory TEXT, parent_id TEXT, time_updated INT, time_archived INT, revert TEXT)")
    db.execute("CREATE TABLE message(id TEXT, session_id TEXT, data TEXT, time_created INT)")
    now = int(time.time()*1000)
    db.execute("INSERT INTO session VALUES('ses_original',?,NULL,?,NULL,NULL)", (str(work), now))
    msg = dict(role="assistant", finish="stop", time=dict(created=now-1000, completed=now))
    db.execute("INSERT INTO message VALUES('msg_old','ses_original',?,?)", (json.dumps(msg), now-1000))
    db.commit()
    db.close()
    (root / "mode").write_text(mode)
    from fixture_cli import isolated_env, make_peer
    env = isolated_env(root)
    env["AGENTHUB_OPENCODE"] = make_peer(root / "opencode", __file__)
    trace = root / "trace"
    trace.touch()
    with subprocess.Popen([str(hub), "--stdio"], env=env, text=True, encoding="utf8",
                          cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        timer = threading.Timer(18, proc.kill)
        timer.start()

        def call(op, **kwargs):
            proc.stdin.write(json.dumps(dict(op=op, **kwargs)) + "\n")
            proc.stdin.flush()
            return json.loads(proc.stdout.readline())

        def wait_for(test):
            for _ in range(250):
                rows = [r for r in call("snapshot")["sessions"] if r["agent"] == "OpenCode"]
                if len(rows) == 1 and test(rows[0]):
                    return rows[0]
                time.sleep(.02)
            raise AssertionError((mode, trace.read_text(), [(r["status"], r["relay"], r["summary"]) for r in rows]))
        try:
            check(call("watch", enabled=True)["ok"], "enable local observation")
            first = wait_for(lambda r: r["relay"] == "resume" and r["canReply"])
            check(not trace.read_text(), "observation launched a CLI")
            send = dict(id=first["id"], request=first["request"], text="继续测试")
            check(call("send", **send)["ok"], "exact session submit")
            check(not call("send", **send)["ok"], "duplicate submit")
            if mode == "ok":
                current = wait_for(lambda r: r["id"] != first["id"] and r["status"] == "done" and r["canReply"])
                from fixture_cli import assert_peer_exited
                assert_peer_exited(root)
                check(call("send", id=current["id"], request=current["request"], text="再次测试")["ok"],
                      "follow-up rejected")
                wait_for(lambda r: r["id"] == current["id"] and r["status"] == "done" and
                         r["canReply"] and r["request"] != current["request"])
                assert_peer_exited(root)
                check(trace.read_text().count("session/resume") == 2, "second send did not reopen")
            else:
                wait_for(lambda r: r.get("verifyError"))
            events = trace.read_text().splitlines()
            check("session/new" not in events and events.count("session/prompt") == 2 * int(mode == "ok"),
                  (mode, events))
        finally:
            timer.cancel()
            proc.kill()


if __name__ == "__main__":
    if Path(__file__).name == "opencode":
        opencode_peer(Path(__file__).parent)
    elif Path(__file__).name == "agy":
        directory = Path(__file__).parent
        try:
            serve(directory)
        except Exception as exc:
            (directory / "failure").write_text(str(exc))
            raise
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--hub", type=Path, default=Path("target/debug/agenthub"))
        options = parser.parse_args()
        from fixture_cli import hub_path, workspace
        options.hub = hub_path(options.hub)
        for script in ("verify-native-resume.py", "verify-pi-rpc.py"):
            subprocess.run([sys.executable, str(Path(__file__).with_name(script)),
                            "--hub", str(options.hub)], check=True)
        for case in ("ok", "wrong", "raced", "child"):
            with workspace("ah-oc-") as test:
                run_opencode(options.hub, test, case)
        print("PASS OpenCode ACP exact resume, rejected mismatched directory, newer turn, subagent and duplicate.")
        for case in ("resume", "load", "load_raced", "missing", "mismatch", "changed", "busy", "absent",
                     "permission", "app", "ide", *PENDING):
            with workspace("ah-agy-") as test:
                run(options.hub, test, case)
        print("PASS offline Antigravity ACP fixture: exact paginated ID, restore, 2 turns, "
              "ordered replies, cancellation and EOF while waiting for input, merged history, "
              "no replay leaks, busy/changed/missing/App/IDE sessions rejected.")
