#!/usr/bin/env python3
"""Isolated native Codex hook + simulated shared control socket, no user profile or model."""
import argparse
import base64
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import select
import socket
import struct
import subprocess
import tempfile
import time

SID = "019ba000-0000-7000-8888-afaafbfcfdfe"
CHILD = "019ba000-0000-7000-8888-afaafbfcfdf0"


def control_socket(path):
    if os.name == "nt":
        # Python on Windows lacks the sockaddr_un codec. Bind a real local
        # AF_UNIX endpoint through Winsock and keep socket ownership in Python.
        import ctypes
        ws = ctypes.WinDLL("ws2_32")
        listener = socket.socket(1, socket.SOCK_STREAM)
        encoded = str(path).encode("utf-8")
        assert len(encoded) < 108, "Choose a shorter temporary directory for AF_UNIX"
        addr = struct.pack("H108s", 1, encoded)
        if ws.bind(ctypes.c_size_t(listener.fileno()), addr, len(addr)):
            raise ctypes.WinError(ws.WSAGetLastError())
    else:
        listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        listener.bind(str(path))
        path.chmod(0o600)
    listener.listen(4)
    return listener


def accept_local(listener):
    if not select.select([listener], [], [], 15)[0]:
        raise TimeoutError("No connection to the isolated Codex control socket")
    if os.name == "nt":
        import ctypes
        ws = ctypes.WinDLL("ws2_32")
        ws.accept.restype = ctypes.c_size_t
        fd = ws.accept(ctypes.c_size_t(listener.fileno()), None, None)
        if fd == ctypes.c_size_t(-1).value:
            raise ctypes.WinError(ws.WSAGetLastError())
        return socket.socket(1, socket.SOCK_STREAM, fileno=fd)
    return listener.accept()[0]


def read_rpc(file):
    first, size = file.read(2)
    assert first == 0x81 and size & 128
    size &= 127
    if size in (126, 127):
        length = 2 if size == 126 else 8
        size = int.from_bytes(file.read(length), "big")
    assert size < 65536
    mask = file.read(4)
    return json.loads(bytes(b ^ mask[i % 4] for i, b in enumerate(file.read(size))))


@contextmanager
def mock_rpc(listener):
    sock = accept_local(listener)
    with sock, sock.makefile("rb") as file:
        sock.settimeout(10)
        assert file.readline().startswith(b"GET / HTTP/")
        headers = {}
        while (line := file.readline().strip()):
            k, v = line.split(b":", 1)
            headers[k.lower()] = v.strip()
        digest = hashlib.sha1(headers[b"sec-websocket-key"] + b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11").digest()
        sock.sendall(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                     b"Sec-WebSocket-Accept: " + base64.b64encode(digest) + b"\r\n\r\n")

        def emit(data):
            raw = json.dumps(data).encode()
            size = len(raw)
            prefix = bytes([size]) if size < 126 else b"\x7e" + struct.pack(">H", size)
            sock.sendall(b"\x81" + prefix + raw)

        def reply(method, result):
            req = read_rpc(file)
            assert req["method"] == method, req
            emit(dict(id=req["id"], result=result))
            return req.get("params")

        reply("initialize", dict(userAgent="codex test"))
        assert read_rpc(file)["method"] == "initialized"
        yield file, emit, reply


LIVE_SID = "019ba000-0000-7000-8888-afaafbfcfdd3"
LIVE_TURN = "019ba000-0000-7000-8888-afaafbfcfdd4"
WORK_SID = "019ba000-0000-7000-8888-afaafbfcfdd6"
WORK_TURN = "019ba000-0000-7000-8888-afaafbfcfdd7"


def session_event(sid, turn, when, kind, **fields):
    return dict(type="event_msg", timestamp=time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(when)),
                payload=dict(type=kind, thread_id=sid, turn_id=turn, **fields))


def seed_session(root, sid, turn, begin):
    # Seed before the observer's initial scan. A later FSEvents notification
    # under /tmp can arrive with the canonical /private/tmp prefix on macOS.
    logs = root / "sessions" / time.strftime("%Y/%m/%d")
    logs.mkdir(parents=True, exist_ok=True)
    path = logs / f"rollout-2026-12-22T12-00-00-{sid}.jsonl"
    events = [
        dict(type="session_meta", payload=dict(id=sid, cwd=str(root))),
        session_event(sid, turn, begin, "task_started", started_at=begin),
        session_event(sid, turn, begin, "item_completed",
                      item=dict(type="UserMessage", content=[dict(type="text", text="本轮问题")])),
    ]
    path.write_text("".join(json.dumps(r) + "\n" for r in events))
    return path


def check_work_activity(call, path, begin):
    sid, turn = WORK_SID, WORK_TURN
    query = "湖区遥感样例"
    search = dict(type="Extension", kind="web.search", id="search-1",
                  action=dict(type="search", query=query))
    answer = dict(type="AgentMessage", phase="final_answer", id="answer-1",
                  content=[dict(type="Text", text="本轮结果")])
    timings = []

    def observed(phase, ready):
        until = time.monotonic() + 9
        row = None
        while time.monotonic() < until:
            row = next((r for r in call("snapshot")["sessions"] if r.get("sourceId") == "codex:" + sid), None)
            if row and not row.get("historyLoading") and ready(row):
                return row
            time.sleep(.01)
        raise TimeoutError((phase, row))

    def append(phase, record, ready):
        with path.open("a") as output:
            output.write(json.dumps(record) + "\n")
        start = time.monotonic()
        row = observed(phase, ready)
        timings.append("%s %.0f ms" % (phase, (time.monotonic() - start) * 1000))
        return row

    def transcript(row):
        return [(m["role"], m["text"]) for m in row.get("history", [])]

    row = observed("seed", lambda r: r.get("turnId") == turn and r["status"] == "running")
    session = row["id"]
    expected = [("user", "本轮问题")]
    call("history", id=session)
    observed("open", lambda r: transcript(r) == expected)
    # Identical event seconds and identical transcript. Only the activity changes.
    for kind, label in [("item_started", "正在搜索网页"), ("item_completed", "已搜索网页")]:
        row = append(kind, session_event(sid, turn, begin, kind, item=search),
                     lambda r: r.get("liveActivity") == label + " · " + query)
        assert row["updated"] == begin and row["status"] == "running"
        assert transcript(row) == expected
    call("historyClose", id=session)
    closed = call("snapshot")
    assert query not in json.dumps(closed, ensure_ascii=False)
    assert any(r["id"] == session and "history" not in r and "liveActivity" not in r for r in closed["sessions"])
    call("history", id=session)
    observed("reopen", lambda r: transcript(r) == expected)
    expected.append(("assistant", "本轮结果"))
    final = session_event(sid, turn, begin + 182, "item_completed", item=answer,
                          started_at_ms=begin * 1000 + 174925, completed_at_ms=begin * 1000 + 182925)
    row = append("answer", final, lambda r: transcript(r) == expected)
    assert row["status"] == "running" and query not in row.get("liveActivity", "")
    done = session_event(sid, turn, begin + 184, "task_complete", started_at=begin,
                         completed_at=begin + 184, duration_ms=184120, time_to_first_token_ms=4210)
    row = append("complete", done, lambda r: r["status"] == "done" and transcript(r) == expected)
    assert "liveActivity" not in row and row["lastAssistant"] == "本轮结果"
    assert row["turnDurationSec"] == row["history"][-1]["workSeconds"] == 174
    call("historyClose", id=session)
    print("PASS Codex focused search and final work time 174 s, write-to-snapshot: " + ", ".join(timings))


def check_steering(listener, call, root):
    sid, turn = LIVE_SID, LIVE_TURN

    def observed(phase, transcript=None):
        until = time.monotonic() + 9
        state = "missing"
        while time.monotonic() < until:
            for row in call("snapshot")["sessions"]:
                if row.get("sourceId") == "codex:" + sid:
                    state = row.get("relay"), row.get("verifyError")
                    if row.get("relay") == phase:
                        if transcript is None or (not row.get("historyLoading") and
                                [m["text"] for m in row.get("history", [])] == transcript):
                            return row
                        state = [m["text"] for m in row.get("history", [])]
            time.sleep(.03)
        raise TimeoutError((phase, state))

    def active(reply):
        meta = dict(id=sid, cwd=str(root), source="appServer", ephemeral=False,
                    status=dict(type="active", activeFlags=[]))
        assert reply("thread/read", dict(thread=meta))["threadId"] == sid
        page = reply("thread/turns/list", dict(data=[dict(id=turn, status="inProgress")]))
        assert page["threadId"] == sid and page["limit"] == 1 and page["sortDirection"] == "desc"

    row = observed("queue")
    assert row["turnId"] == turn and row["status"] == "running"
    call("history", id=row["id"])
    expected = ["本轮问题"]
    observed("queue", expected)
    call("verifyThread", id=row["id"], request=row["request"])
    with mock_rpc(listener) as (_, _, reply):
        active(reply)
    row = observed("enqueue")
    assert row["verified"] and row["verifiedTurn"] == turn
    ids = set()
    path, = (root / "sessions").rglob(f"rollout-*-{sid}.jsonl")
    for i, text in enumerate(["你好", "你好", "继续", "未确认"]):
        if i == 2:
            # The client has advanced, but the observer still has the previous turn.
            turn = "019ba000-0000-7000-8888-afaafbfcfdd5"
        receipt = "different" if i == 3 else turn
        send = dict(id=row["id"], request=row["request"], text=text)
        call("send", **send)
        call("send", ok=False, **send)
        pending = observed("sending")
        assert [m["text"] for m in pending["history"]] == expected + [text]
        with mock_rpc(listener) as (_, _, reply):
            active(reply)
            params = reply("turn/steer", dict(turnId=receipt))
            assert params["threadId"] == sid and params["expectedTurnId"] == turn
            assert params["input"] == [dict(type="text", text=text, text_elements=[])]
            assert params["clientUserMessageId"] not in ids
            ids.add(params["clientUserMessageId"])
        if receipt == turn:
            expected.append(text)
            row = observed("delivered", expected)
            assert row["verifiedTurn"] == turn
            assert row["canReply"] and row["canText"] and row["request"] != send["request"]
            assert not row.get("replyHint")
            if i == 1:
                start = time.monotonic()
                with path.open("a") as f:
                    for _ in range(2):
                        payload = dict(type="item_completed", thread_id=sid, turn_id=turn,
                                       item=dict(type="UserMessage", content=[dict(type="text", text="你好")]))
                        f.write(json.dumps(dict(type="event_msg", payload=payload)) + "\n")
                    msg = dict(type="message", role="assistant", content=[dict(type="output_text", text="收到")])
                    f.write(json.dumps(dict(type="response_item", payload=msg)) + "\n")
                expected.append("收到")
                row = observed("delivered", expected)
                print("PASS Codex echo before RPC, identical inputs and synchronized answer in %.0f ms" %
                      ((time.monotonic() - start) * 1000))
        else:
            assert observed("verify", expected)["verifyError"]
    call("historyClose", id=row["id"])
    print("PASS Codex new turn before write and failed echo rollback.")
    print("PASS Codex consecutive inputs on the same active turn, duplicate suppression and mismatched receipt rejection.")


def check_async(call, wait, root, file, emit, reply):
    sid, turn, item = LIVE_SID, LIVE_TURN, "call_async"
    path, = (root / "sessions").rglob(f"rollout-*-{sid}.jsonl")
    start = dict(type="function_call", name="request_user_input_async", call_id=item,
                 arguments='{"private":"log only"}')
    ack = dict(type="function_call_output", call_id=item, output='{"accepted":true}')

    def append_signal(searching=False):
        with path.open("a") as output:
            for payload in (start, ack):
                output.write(json.dumps(dict(type="response_item", payload=payload)) + "\n")
            if searching:
                search = dict(type="WebSearch", action=dict(type="search", query="问卷期间检索"))
                record = session_event(sid, turn, time.time(), "item_started", item=search)
                output.write(json.dumps(record) + "\n")

    def observed():
        return next(r for r in call("snapshot")["sessions"] if r["sourceId"] == "codex:" + sid)

    call("history", id=observed()["id"])
    append_signal(searching=True)
    meta = dict(id=sid, cwd=str(root), source="appServer", ephemeral=False,
                status=dict(type="active", activeFlags=[]))
    read = read_rpc(file)
    assert read["method"] == "thread/read" and read["params"] == dict(threadId=sid, includeTurns=False)
    notice = observed()
    assert notice["inputSignal"] and not notice.get("canReply") and not notice.get("liveHook")
    assert "history" in notice and "liveActivity" not in notice
    assert "log only" not in json.dumps(notice)
    call("historyClose", id=notice["id"])
    emit(dict(id=read["id"], result=dict(thread=meta)))
    page = reply("thread/turns/list", dict(data=[dict(id=turn, status="inProgress")]))
    assert page == dict(threadId=sid, sortDirection="desc", limit=1, itemsView="notLoaded")
    join = read_rpc(file)
    assert join["method"] == "thread/resume" and join["params"] == dict(threadId=sid, excludeTurns=True)
    question = dict(threadId=sid, turnId=turn, itemId=item, isBlocking=False,
                    questions=[dict(id="async-1", question="是否继续？")])
    # None of these invalid requests may produce a live card.
    emit(dict(id=100, method="item/tool/requestUserInput", params=dict(question, turnId="stale")))
    emit(dict(id=101, method="item/tool/requestUserInput", params=dict(question, isBlocking=True)))
    emit(dict(id=102, method="item/commandExecution/requestApproval",
              params=dict(threadId=sid, turnId=turn, itemId="cmd", command="echo hi", cwd=str(root))))
    event = dict(id=103, method="item/tool/requestUserInput", params=question)
    emit(event)
    wait(None)
    emit(dict(id=join["id"], result=dict(thread=meta)))
    emit(event)
    emit(dict(method="item/completed", params=dict(threadId=sid, turnId=turn, item=dict(id=item))))
    emit(dict(method="thread/status/changed", params=dict(threadId=sid, status=meta["status"])))
    row = wait("question")
    assert row["turnId"] == turn and row["summary"] == "是否继续？" and row["canText"]
    assert "liveActivity" not in row
    send = dict(id=row["id"], request=row["request"], text="继续")
    call("send", **send)
    call("send", ok=False, **send)
    assert read_rpc(file) == dict(id=103, result={"answers": {"async-1": {"answers": ["继续"]}}})
    emit(dict(method="serverRequest/resolved", params=dict(threadId=sid, requestId=103)))
    assert reply("thread/unsubscribe", dict(status="unsubscribed")) == dict(threadId=sid)
    wait(None)
    assert not observed().get("inputSignal")
    before = observed()["transcriptRevision"]
    append_signal()
    with path.open("a") as output:
        marker = dict(type="message", role="assistant", content=[dict(type="output_text", text="下一步")])
        output.write(json.dumps(dict(type="response_item", payload=marker)) + "\n")
    until = time.monotonic() + 6
    while observed()["transcriptRevision"] == before and time.monotonic() < until:
        time.sleep(.05)
    assert observed()["transcriptRevision"] != before and not observed().get("inputSignal")
    print("PASS Codex non-blocking questionnaire RPC, metadata-only discovery, early replay, exact resolution and stale log suppression.")


def mock_control(listener, call, wait, root):
    with mock_rpc(listener) as (file, emit, reply):
        reply("thread/loaded/list", dict(data=[SID, CHILD], nextCursor=None))
        meta = dict(id=SID, cwd=str(root), source="appServer", ephemeral=False,
                    status=dict(type="active", activeFlags=["waitingOnUserInput"]))
        assert reply("thread/read", dict(thread=meta))["threadId"] == SID
        child = dict(meta, id=CHILD, parentThreadId=SID)
        assert reply("thread/read", dict(thread=child))["threadId"] == CHILD
        field = dict(header="范围", id="q", question="选择任务？", isOther=True,
                     options=[dict(label="当前", description="只处理这个项目")])
        event = dict(threadId=SID, turnId="turn", itemId="call", questions=[field])
        # While resume is in flight, its turn ends and the next turn asks a
        # question. The old per-thread subscription must be gone before rejoin.
        old = read_rpc(file)
        assert old["method"] == "thread/resume" and old["params"]["threadId"] == SID
        emit(dict(method="turn/completed", params=dict(threadId=SID, turnId="old")))
        emit(dict(method="thread/status/changed", params=dict(threadId=SID, status=meta["status"])))
        emit(dict(id=old["id"], result=dict(thread=meta)))
        emit(dict(id=93, method="item/tool/requestUserInput", params=dict(event, turnId="old")))
        assert reply("thread/unsubscribe", dict(status="unsubscribed")) == dict(threadId=SID)
        assert reply("thread/read", dict(thread=meta))["threadId"] == SID
        wait(None)
        assert reply("thread/resume", dict(thread=meta)) == dict(threadId=SID, excludeTurns=True)
        emit(dict(id=old["id"], result=dict(thread=meta)))
        emit(dict(id=94, method="item/tool/requestUserInput", params=dict(event, threadId=CHILD)))
        emit(dict(id=95, method="item/tool/requestUserInput", params=event))
        row = wait("question")
        assert row["options"] == ["当前"] and row["sourceId"] == "codex:" + SID
        assert row["questionHeader"] == "范围" and row["canSkip"] and row["canReturn"]
        send = dict(id=row["id"], request=row["request"], text="原问题")
        call("send", **send)
        call("send", ok=False, **send)
        assert read_rpc(file) == dict(id=95, result={"answers": {"q": {"answers": ["原问题"]}}})
        emit(dict(method="serverRequest/resolved", params=dict(threadId=SID, requestId=95)))
        emit(dict(id=96, method="item/tool/requestUserInput", params=dict(event, itemId="call2")))
        row = wait("question")
        emit(dict(method="serverRequest/resolved", params=dict(threadId=SID, requestId=96)))
        wait(None)
        call("send", ok=False, id=row["id"], request=row["request"], text="失效")
        # Returning a subscribed approval leaves the native server request
        # open. Any synthesized permission reply would precede unsubscribe.
        approval = dict(id=97, method="item/commandExecution/requestApproval",
                        params=dict(threadId=SID, turnId="turn", itemId="cmd", command="echo ok", cwd=str(root)))
        emit(approval)
        row = wait("approval")
        assert row["canReturn"] and not row.get("canSkip") and not row.get("deadlineMs")
        assert "echo ok" in row["approvalTarget"]
        call("returnNative", id=row["id"], request=row["request"])
        wait(None)
        emit(approval)
        emit(dict(method="serverRequest/resolved", params=dict(threadId=SID, requestId=97)))
        call("approve", ok=False, id=row["id"], request=row["request"], allow=True)
        emit(dict(method="thread/status/changed", params=dict(threadId=SID, status=dict(type="idle"))))
        assert reply("thread/unsubscribe", dict(status="unsubscribed")) == dict(threadId=SID)
        check_steering(listener, call, root)
        assert call("snapshot")["desktop"]["codexLive"] == "connected"
        check_async(call, wait, root, file, emit, reply)
        print("PASS Codex late subscription cleanup, pending replay, exact reply, duplicate/child/stale suppression.")


def check(hub, root):
    env = {k: os.environ[k] for k in ("PATH", "SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT",
                                       "SystemDrive", "PROGRAMFILES") if k in os.environ}
    for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "TMPDIR", "CODEX_HOME"):
        env[key] = str(root)
    env["AGENTHUB_CODEX"] = str(root / "missing.exe")
    seed_session(root, LIVE_SID, LIVE_TURN, int(time.time()))
    begin = int(time.time()) - 184
    work_log = seed_session(root, WORK_SID, WORK_TURN, begin)
    directory = root / "app-server-control"
    directory.mkdir(mode=0o700)
    listener = control_socket(directory / "app-server-control.sock")
    config = json.loads(subprocess.check_output([hub, "--codex-hook"], env=env, cwd=root, timeout=6))
    cmd = config["hooks"]["PermissionRequest"][0]["hooks"][0]
    assert cmd["command"].endswith(" hook codex") and cmd["timeout"] == 90
    with subprocess.Popen([hub, "--stdio"], env=env, cwd=root,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        def call(op, ok=True, **fields):
            proc.stdin.write(json.dumps(dict(op=op, **fields)).encode() + b"\n")
            proc.stdin.flush()
            result = json.loads(proc.stdout.readline())
            assert result.get("ok") is ok, result.get("error")
            return result

        def wait(status):
            until = time.monotonic() + 8
            while time.monotonic() < until:
                rows = [r for r in call("snapshot")["sessions"] if r.get("liveHook")]
                if status is None and not rows:
                    return
                if len(rows) == 1 and rows[0]["status"] == status:
                    return rows[0]
                time.sleep(.025)
            raise TimeoutError(status)

        try:
            call("watch", enabled=True)
            call("desktopSetup", action="installCodexHook")
            assert call("snapshot")["desktop"]["codexHookInstalled"]
            assert json.loads((root / "hooks.json").read_text()) == config
            call("desktopSetup", action="removeCodexHook")
            assert not call("snapshot")["desktop"]["codexHookInstalled"]
            with listener:
                mock_control(listener, call, wait, root)
            until = time.monotonic() + 3
            while call("snapshot")["desktop"]["codexLive"] != "unavailable" and time.monotonic() < until:
                time.sleep(.03)
            assert call("snapshot")["desktop"]["codexLive"] == "unavailable"
            check_work_activity(call, work_log, begin)
            event = dict(hook_event_name="PermissionRequest", session_id=SID, turn_id="t1",
                         tool_name="Bash", tool_input={"command": "echo hello"}, cwd=str(root))
            wait(None)
            for allow in (True, False, "native", None):
                with subprocess.Popen([hub, "hook", "codex"], env=env, cwd=root,
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE) as cli:
                    try:
                        cli.stdin.write(json.dumps(event).encode())
                        cli.stdin.close()
                        row = wait("approval")
                        assert "echo hello" in row["detail"] and "echo hello" in row["approvalTarget"]
                        assert row["canReturn"] and not row.get("canSkip")
                        assert 0 < row["deadlineMs"] - time.time() * 1000 <= 76000
                        fields = dict(id=row["id"], request=row["request"])
                        call("skip", ok=False, **fields)
                        if allow is None:
                            call("watch", enabled=False)
                            assert call("snapshot")["desktop"]["codexLive"] == "disabled"
                        elif allow == "native":
                            call("returnNative", **fields)
                            call("returnNative", ok=False, **fields)
                            call("approve", ok=False, allow=True, **fields)
                        else:
                            fields = dict(id=row["id"], request=row["request"], allow=allow)
                            call("approve", **fields)
                            call("approve", ok=False, **fields)
                        assert cli.wait(timeout=8) == 0
                        response = json.loads(cli.stdout.read())
                        if allow is None or allow == "native":
                            assert response == {}
                        else:
                            decision = response["hookSpecificOutput"]["decision"]
                            assert decision["behavior"] == ("allow" if allow else "deny")
                        wait(None)
                    finally:
                        if cli.poll() is None:
                            cli.kill()
            print("PASS Codex native hook allow/deny/return, skip rejected, deadline and fall-through verified.")
            call("shutdown")
        finally:
            if proc.poll() is None:
                proc.stdin.close()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hub", required=True, type=Path)
    binary = parser.parse_args().hub
    if os.name == "nt":
        binary = binary.with_suffix(".exe")
    with tempfile.TemporaryDirectory(prefix="ah-cx-", dir="/tmp" if os.name == "posix" else None) as tmp:
        check(binary.resolve(strict=True), Path(tmp))
