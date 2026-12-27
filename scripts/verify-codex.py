#!/usr/bin/env python3
"""Exercise AgentHub and a real Codex CLI, using isolated homes + a local synthetic Responses API.

    python scripts/verify-codex.py --hub target/release/agenthub [--codex /path/to/codex]

The only model is a loopback fixture. It never emits commands or requests file changes.
No third-party Python packages, API key or existing chat data required.
"""
import argparse
import http.server
import json
import os
from pathlib import Path
import queue
import shutil
import subprocess
import tempfile
import threading
import time
import uuid

TRIALS = {"probe-M-821": "replyB", "probe-N-394": "replyA"}
FOLLOW = "follow-up-749"
RESUME = "resume-184"
STEER = "steer-287"
NEXT = "next-450"
FAILED = "fail-636"
EXTERNAL = "external-627"
QUEUED = "queued-702"
CANCELLED = "cancelled-331"
NATIVE = "native-original-451"
TO_ACTIVE = "原会话正在运行·143"
TO_IDLE = "同一窗口再追问·572"


def check(ok, msg):
    if not ok:
        raise RuntimeError(msg)


class Fixture(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def do_POST(self):
        try:
            size = int(self.headers.get("Content-Length", 0))
            check(0 < size <= 8 * 1024 * 1024, "Invalid local request length")
            items = json.loads(self.rfile.read(size))["input"]
            body = json.dumps(items, ensure_ascii=False)
            hits = [marker for marker in (*TRIALS, EXTERNAL, NATIVE) if marker in body]
            check(len(hits) == 1, "Model saw mixed or missing conversation markers")
            marker = hits[0]
            follow = FOLLOW in body
            check(not follow or marker == "probe-M-821", "New turn targeted the wrong thread")
            answers = [i["output"] for i in items if i.get("type") == "function_call_output"]
            check(CANCELLED not in body, "A cancelled message was submitted")
            if FAILED in body:
                check(marker == "probe-N-394" and body.count(FAILED) == 1, "Failure was misrouted")
                self.server.failed.set()
                self.send_error(400, "Synthetic model rejected this turn")
                return
            if marker == NATIVE and "CONTEXT CHECKPOINT COMPACTION" in body:
                stage = "compact"
                item = dict(type="message", id="msg_" + uuid.uuid4().hex, role="assistant",
                            status="completed", content=[dict(type="output_text",
                            text="## Active task\nFix two visual issues in the Portal. INTERNAL_CHECKPOINT")])
            elif marker == NATIVE:
                check(QUEUED not in body, "Local queue crossed into the native test thread")
                if TO_ACTIVE not in body:
                    check(TO_IDLE not in body, "Missing first native submission")
                    self.server.native_started.set()
                    check(self.server.native_release.wait(35), "Native task was not released")
                    stage = "original"
                else:
                    check(self.server.native_release.is_set(), "Submission ran into an unfinished turn")
                    check(body.count(TO_ACTIVE) == 1 and body.count(TO_IDLE) <= 1, "Duplicate native submission")
                    stage = "native-idle" if TO_IDLE in body else "native-active"
                item = dict(type="message", id="msg_" + uuid.uuid4().hex, role="assistant",
                            status="completed", content=[dict(type="output_text", text=stage + " " + marker)])
            elif marker == EXTERNAL:
                if QUEUED not in body:
                    self.server.external_started.set()
                    check(self.server.external_release.wait(35), "External task was not released")
                    stage = "external"
                else:
                    check(self.server.external_release.is_set(), "Message sent into an active external turn")
                    stage = "queued"
                item = dict(type="message", id="msg_" + uuid.uuid4().hex, role="assistant",
                            status="completed", content=[dict(type="output_text", text=stage + " " + marker)])
            elif not answers:
                check(not follow, "Lost tool output on continuation")
                question = dict(header="选项", id=marker, question="choose " + marker,
                                options=[dict(label="replyA", description="first"),
                                         dict(label="replyB", description="second")])
                questions = [question]
                if marker == "probe-N-394":
                    # One RPC on an existing turn, not three assistant messages.
                    questions.extend([dict(question, id="other", question="选项以外的意见？"),
                                      dict(question, id="skip", question="补充说明？")])
                item = dict(type="function_call", name="request_user_input",
                            arguments=json.dumps({"questions": questions}), call_id="call_" + marker)
                stage = "ask"
            else:
                expected = {"answers": {marker: {"answers": [TRIALS[marker]]}}}
                if marker == "probe-N-394":
                    expected["answers"].update(other={"answers": ["中文自定义回答"]}, skip={"answers": []})
                check(len(answers) == 1 and json.loads(answers[0]) == expected, "Answer mismatch")
                stage = "follow" if follow else "answered"
                if RESUME in body:
                    check(marker == "probe-N-394", "Resumed the wrong thread")
                    if NEXT in body:
                        check(STEER in body, "Steering message missing on the next turn")
                        stage = "next"
                    elif STEER in body:
                        stage = "steered"
                    else:
                        stage = "resume"
                        self.server.started.set()
                        check(self.server.release.wait(20), "No steering acknowledgement")
                item = dict(type="message", id="msg_" + uuid.uuid4().hex, role="assistant",
                            status="completed", content=[dict(type="output_text", text=stage + " " + marker)])
            self.server.observed.put((marker, stage))
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            response_id = "resp_" + uuid.uuid4().hex
            for event in [
                dict(type="response.created", response=dict(id=response_id)),
                dict(type="response.output_item.done", item=item),
                dict(type="response.completed", response=dict(id=response_id, status="completed",
                     output=[item], usage=dict(input_tokens=8, output_tokens=4, total_tokens=12))),
            ]:
                data = "event: " + event["type"] + "\ndata: " + json.dumps(event) + "\n\n"
                self.wfile.write(data.encode("utf-8"))
            self.wfile.flush()
        except Exception as exc:
            self.server.failures.put(str(exc))
            self.send_error(400, "Unexpected test traffic")


class Peer:
    """One JSON record per line with bounded waits on every platform."""
    def __init__(self, argv, env, cwd):
        self.p = subprocess.Popen(argv, env=env, cwd=cwd, text=True, encoding="utf-8",
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.messages = queue.Queue()

        def drain():
            try:
                for line in self.p.stdout:
                    self.messages.put(json.loads(line))
            finally:
                self.messages.put(None)
        self.reader = threading.Thread(target=drain, daemon=True)
        self.reader.start()

    def __enter__(self):
        return self

    def __exit__(self, *_args):
        try:
            self.p.stdin.close()
        except BrokenPipeError:
            pass
        try:
            self.p.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.p.kill()
            self.p.wait(timeout=5)
        self.reader.join(1)
        self.p.stdout.close()

    def write(self, data):
        self.p.stdin.write(json.dumps(data) + "\n")
        self.p.stdin.flush()

    def read(self):
        msg = self.messages.get(timeout=20)
        check(msg is not None, "Child closed stdout before replying")
        return msg

    def hub(self, op, ok=True, **data):
        self.write(dict(op=op, **data))
        msg = self.read()
        check(msg.get("ok") is ok, f"Unexpected result for {op}: {msg.get('error', 'missing rejection')}")
        return msg

    def timeline(self, record):
        key = record["id"]
        self.hub("history", id=key, limit=32)
        end = time.monotonic() + 10
        while time.monotonic() < end:
            for row in self.hub("snapshot")["sessions"]:
                if row["id"] == key and "history" in row and not row["historyLoading"]:
                    self.hub("historyClose", id=key)
                    return [(m["role"], m["text"]) for m in row["history"]]
            time.sleep(.04)
        raise TimeoutError("Codex transcript did not load")

    def rpc(self, key, method, params):
        self.write(dict(id=key, method=method, params=params))
        end = time.monotonic() + 25
        while time.monotonic() < end:
            msg = self.read()
            if msg.get("id") == key and "method" not in msg:
                check("result" in msg, f"Codex RPC failed: {method}: {msg.get('error')}")
                return msg["result"]
        raise TimeoutError(method)


def run(hub_path, codex, root, fixture):
    workspace = root / "same project"
    workspace.mkdir()
    cfg = root / "cli"
    cfg.mkdir()
    # Never inherit a developer's CODEX_HOME, API keys, login or model provider.
    env = {k: os.environ[k] for k in ("PATH", "SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT",
                                       "SystemDrive", "PROGRAMFILES") if k in os.environ}
    env.update(HOME=str(root), USERPROFILE=str(root), CODEX_HOME=str(cfg),
               AGENTHUB_CODEX=codex, AGENTHUB_CLAUDE=str(root / "missing.exe"), LANG="C.UTF-8", TEMP=str(root), TMP=str(root),
               APPDATA=str(root), LOCALAPPDATA=str(root), TMPDIR=str(root),
               HTTP_PROXY="http://127.0.0.1:1", HTTPS_PROXY="http://127.0.0.1:1",
               NO_PROXY="localhost,127.0.0.1", OPENAI_BASE_URL="http://127.0.0.1:1/v1")
    (cfg / "config.toml").write_text(f'''model = "sample"
model_provider = "localtest"
# The fixture is an empty temporary project with no project instructions.
project_doc_max_bytes = 0
cli_auth_credentials_store = "file"
[features]
plugins = false
[model_providers.localtest]
name = "Synthetic model"
base_url = "http://127.0.0.1:{fixture.server_port}/v1"
wire_api = "responses"
request_max_retries = 0
stream_max_retries = 0
[analytics]
enabled = false
''', encoding="utf-8")

    with Peer([hub_path, "--stdio"], env, workspace) as hub:
        def wait_for(predicate):
            deadline = time.monotonic() + 40
            while time.monotonic() < deadline:
                if not fixture.failures.empty():
                    raise RuntimeError(fixture.failures.get())
                rows = hub.hub("snapshot")["sessions"]
                for row in rows:
                    check(row["status"] not in ("error", "stale"), "Adapter stopped: " + row["summary"])
                if len(rows) == 2 and predicate(rows):
                    return rows
                time.sleep(0.05)
            raise TimeoutError("Did not observe expected paired state")

        for marker in TRIALS:
            hub.hub("start", cwd=str(workspace), text=marker)
        pending = wait_for(lambda rs: all(r["status"] == "question" for r in rs))
        check(all(r["options"] == ["replyA", "replyB"] for r in pending), "Unexpected choices")
        check(all(r.get("questionHeader") == "选项" and r.get("optionDescriptions") == ["first", "second"]
                  and r.get("questionIndex") == 1 and r.get("canSkip") for r in pending),
              "Question metadata not exposed")
        by_marker = {r["summary"].split()[-1]: r for r in pending}
        check(set(by_marker) == set(TRIALS), "Missing question")
        first = by_marker["probe-M-821"]
        second = by_marker["probe-N-394"]
        check(first["id"] != second["id"] and first["sourceId"] != second["sourceId"],
              "Overlapping sessions share an identity")
        hub.hub("send", ok=False, id=first["id"], request=second["request"], text="replyA")
        for marker, answer in TRIALS.items():
            r = by_marker[marker]
            check(r["sourceId"].startswith("codex:"), "Missing source thread ID")
            submit = dict(id=r["id"], request=r["request"], text=answer)
            hub.hub("send", **submit)
            hub.hub("send", ok=False, **submit)
        def next_field(index):
            def selected(row):
                return (row["id"] == second["id"] and row["status"] == "question"
                        and row.get("questionIndex") == index)
            rows = wait_for(lambda rs: any(map(selected, rs)))
            row = next(filter(selected, rows))
            check(row["sourceId"] == second["sourceId"] and row["questionCount"] == 3
                  and row["request"] != second["request"], "Question changed target or reused request")
            return dict(id=row["id"], request=row["request"])

        custom = next_field(2)
        hub.hub("send", **custom, text="中文自定义回答")
        skipped = next_field(3)
        hub.hub("skip", ok=False, **custom)
        hub.hub("skip", **skipped)
        hub.hub("skip", ok=False, **skipped)
        completed = wait_for(lambda rs: all(r["status"] == "done" and r["canReply"] for r in rs))
        check(all(r["tokens"] > 0 for r in completed), "Missing token usage")
        done = next(row for row in completed if row["id"] == first["id"])
        hub.hub("send", id=done["id"], request=done["request"], text=FOLLOW)
        latest = wait_for(lambda rs: any(r["status"] == "done" and r["summary"] == "follow probe-M-821" for r in rs))
        check({r["id"]: r["sourceId"] for r in latest} == {r["id"]: r["sourceId"] for r in pending},
              "Thread changed while sending the next turn")

        # The CLI persists the question and reply as tool records. Keep them
        # in this process without duplicating the turns also read from disk.
        expected_chat = [("user", "probe-M-821"), ("assistant", "choose probe-M-821"),
                         ("user", "replyB"), ("assistant", "answered probe-M-821"),
                         ("user", FOLLOW), ("assistant", "follow probe-M-821")]
        check(hub.timeline(first) == expected_chat, "Wrong live conversation or cross-thread reply")
        revision = hub.hub("snapshot")["revision"]
        hub.hub("watch", enabled=True)
        # Watching changes the revision once. Wait for a subsequent observer publication.
        wait_for(lambda _: hub.hub("snapshot")["revision"] > revision + 1)
        check(hub.timeline(first) == expected_chat, "Lost a question or duplicated persisted Codex turns")

        # Read back from a separate official CLI instance, do not inspect private DB files.
        with Peer([codex, "app-server"], env, workspace) as reader:
            reader.rpc(1, "initialize", dict(clientInfo=dict(name="agenthub_verify", version="0.1.0")))
            reader.write({"method": "initialized"})
            for i, (marker, row) in enumerate(by_marker.items(), 2):
                thread_id = row["sourceId"].split(":", 1)[1]
                history = reader.rpc(i, "thread/read", dict(threadId=thread_id, includeTurns=True))["thread"]
                turns = history["turns"]
                follows = marker == "probe-M-821"
                check(history["id"] == thread_id, "Readback returned another thread")
                check(len(turns) == (2 if follows else 1) and all(t["status"] == "completed" for t in turns),
                      "Wrong turn count or incomplete history")
                serialized = json.dumps(turns)
                check(marker in serialized and (FOLLOW in serialized) == follows, "Wrong history content")
                check(not any(m in serialized for m in TRIALS if m != marker), "Mixed thread history")
        expected = [(m, stage) for m in TRIALS for stage in ("ask", "answered")] + [("probe-M-821", "follow")]
        actual = [fixture.observed.get_nowait() for _ in range(fixture.observed.qsize())]
        check(sorted(actual) == sorted(expected), "Duplicate or missing model responses")
        hub.hub("shutdown")
    print("PASS: real Codex CLI, local synthetic provider, 2 concurrent threads, 4 questions including custom text and skip, "
          "cross-thread and duplicate replies rejected, merged chat, token counts, 2/1 turns read back.")

    # Start with no managed sessions. Select a completed rollout by the thread UUID,
    # resume via the card, steer its new turn, then start a second turn on that card.
    with Peer([hub_path, "--stdio"], env, workspace) as hub:
        hub.hub("watch", enabled=True)
        origin = second["sourceId"]

        def reopen():
            # A fresh official app-server must be able to acquire the writer
            # immediately, while AgentHub is still running and watching.
            tid = origin.split(":", 1)[1]
            with Peer([codex, "app-server"], env, workspace) as other:
                other.rpc(1, "initialize", dict(clientInfo=dict(name="agenthub_reopen", version="0.1.0"),
                                                  capabilities=dict(experimentalApi=True)))
                other.write({"method": "initialized"})
                resumed = other.rpc(2, "thread/resume", dict(threadId=tid, excludeTurns=True))
                check(resumed["thread"]["id"] == tid, "Reopened wrong Codex thread")
                other.rpc(3, "thread/unsubscribe", dict(threadId=tid))

        def find(predicate, *, rejected_id=None):
            until = time.monotonic() + 30
            rows = []
            while time.monotonic() < until:
                if not fixture.failures.empty():
                    raise RuntimeError(fixture.failures.get())
                rows = hub.hub("snapshot")["sessions"]
                for row in rows:
                    if row.get("sourceId") != origin:
                        continue
                    check(row["status"] != "error" or row["id"] == rejected_id,
                          "Resume error: " + row["summary"])
                    if predicate(row):
                        return row
                time.sleep(0.05)
            raise TimeoutError("Resume state missing: " + str([
                (r["status"], r["summary"], r.get("lastAssistant"), r.get("relay"), r.get("verifyError"))
                for r in rows if r.get("sourceId") == origin]))

        row = find(lambda r: r["status"] == "done" and r["request"])
        check(hub.timeline(row) == [("user", "probe-N-394"), ("assistant", "answered probe-N-394")],
              "Restarted Codex transcript includes tool data or another thread")
        hub.hub("history", id=row["id"], limit=32)
        hub.hub("verifyThread", id=row["id"], request=row["request"])
        row = find(lambda r: r.get("verified") and r.get("relay") == "resume")
        reopen()
        print("PASS: opening history and verifying a finished thread leave its writer available.")
        request = dict(id=row["id"], request=row["request"], text=RESUME)
        hub.hub("send", **request)
        hub.hub("send", ok=False, **request)
        check(fixture.started.wait(15), "Resumed turn did not reach model")
        active = find(lambda r: r["status"] == "running" and r["canReply"] and r["request"])
        check(active["id"] == row["id"], "Resuming a thread replaced the selected card")
        action = dict(id=active["id"], request=active["request"], text=STEER)
        hub.hub("send", **action)
        hub.hub("send", ok=False, **action)
        try:
            find(lambda r: r["id"] == active["id"] and "已接收本轮补充" in r["summary"])
        finally:
            fixture.release.set()
        done = find(lambda r: r["id"] == active["id"] and r["status"] == "done" and r["canReply"]
                    and r.get("relay") == "resume")
        check(done.get("lastAssistant") == "steered probe-N-394", "Steering did not reach the provider")
        check(done.get("turnId") != row["turnId"] and done["request"] != action["request"]
              and "history" in done, "Lost timeline, reused sender or restored stale turn")
        hub.hub("send", ok=False, **action)
        reopen()
        done = find(lambda r: r["id"] == active["id"] and r["status"] == "done" and r.get("relay") == "resume")
        hub.hub("send", id=done["id"], request=done["request"], text=NEXT)
        latest = find(lambda r: r["id"] == active["id"] and r.get("lastAssistant") == "next probe-N-394"
                      and r["status"] == "done" and r.get("relay") == "resume")
        reopen()
        hub.hub("historyClose", id=latest["id"])
        print("PASS: two resumed turns returned the writer immediately, keeping card id and history focus.")
        with Peer([codex, "app-server"], env, workspace) as reader:
            reader.rpc(1, "initialize", dict(clientInfo=dict(name="agenthub_check", version="0.1.0")))
            reader.write({"method": "initialized"})
            for i, source in enumerate((origin, first["sourceId"]), 2):
                thread_id = source.split(":", 1)[1]
                history = reader.rpc(i, "thread/read", dict(threadId=thread_id, includeTurns=True))["thread"]
                check(history["id"] == thread_id, "Unexpected thread")
                turns = history["turns"]
                check(len(turns) == (3 if source == origin else 2), "Wrong number of turns after resume")
                for marker in [RESUME, STEER, NEXT]:
                    check(json.dumps(turns).count(marker) == int(source == origin), "Lost or duplicated text " + marker)
                check(all(t["status"] == "completed" for t in turns), "Incomplete turn after resume")

        # Keep a separate client active. Exercise both cancellation and a
        # successful, exactly-once dispatch after an observed completion.
        with Peer([codex, "app-server"], env, workspace) as original:
            original.rpc(1, "initialize", dict(clientInfo=dict(name="agenthub_probe", version="0.2.0"),
                                                capabilities=dict(experimentalApi=True)))
            original.write({"method": "initialized"})
            thread = original.rpc(2, "thread/start", dict(cwd=str(workspace), sandbox="read-only",
                                  environments=[], ephemeral=False, approvalPolicy="on-request"))["thread"]
            tid = thread["id"]
            origin = "codex:" + tid
            original.rpc(3, "turn/start", dict(threadId=tid,
                         input=[dict(type="text", text=EXTERNAL, text_elements=[])]))
            check(fixture.external_started.wait(15), "External thread was not started")
            try:
                active = find(lambda r: r.get("relay") == "queue")
                hub.hub("send", id=active["id"], request=active["request"], text=CANCELLED)
                staged = find(lambda r: r.get("relay") == "queued")
                hub.hub("cancelQueue", id=staged["id"], request=staged["request"])
                active = find(lambda r: r.get("relay") == "queue")
                action = dict(id=active["id"], request=active["request"], text=QUEUED)
                hub.hub("send", **action)
                hub.hub("send", ok=False, **action)
                find(lambda r: r.get("relay") == "queued")
            finally:
                fixture.external_release.set()
            # Recent Codex versions hold the writer lease until the original
            # client closes. No writer may be displaced, even on a finished turn.
            find(lambda r: "原客户端占用会话" in r["summary"] or r.get("lastAssistant") == "queued " + EXTERNAL)
        find(lambda r: r.get("lastAssistant") == "queued " + EXTERNAL and r["status"] == "done")
        reopen()
        with Peer([codex, "app-server"], env, workspace) as reader:
            reader.rpc(1, "initialize", dict(clientInfo=dict(name="agenthub_check", version="0.2.0")))
            reader.write({"method": "initialized"})
            turns = reader.rpc(2, "thread/read", dict(threadId=tid, includeTurns=True))["thread"]["turns"]
            check(len(turns) == 2 and json.dumps(turns[1]).count(QUEUED) == 1 and
                  CANCELLED not in json.dumps(turns), "Queued turn missing, duplicated or misrouted")
        # A different Codex still owns this thread. Check active AND idle
        # submissions through the original client's real shared queue. The
        # original app-server must never be stopped or replaced by AgentHub.
        with Peer([codex, "app-server"], env, workspace) as original:
            original.rpc(1, "initialize", dict(clientInfo=dict(name="agenthub_queue", version="0.3.0"),
                                               capabilities=dict(experimentalApi=True)))
            original.write({"method": "initialized"})
            thread = original.rpc(2, "thread/start", dict(cwd=str(workspace), sandbox="read-only",
                                  environments=[], ephemeral=False, approvalPolicy="on-request"))["thread"]
            tid = thread["id"]
            origin = "codex:" + tid
            original.rpc(3, "turn/start", dict(threadId=tid,
                         input=[dict(type="text", text=NATIVE, text_elements=[])]))
            check(fixture.native_started.wait(15), "Original native turn did not start")

            def verify_and_send(row, text):
                hub.hub("verifyThread", ok=False, id=row["id"], request="outdated")
                hub.hub("verifyThread", id=row["id"], request=row["request"])
                verified = find(lambda r: r["id"] == row["id"] and r.get("relay") == "enqueue")
                check(verified["status"] == row["status"], "Wrong external status")
                cmd = dict(id=verified["id"], request=verified["request"], text=text)
                hub.hub("send", **cmd)
                hub.hub("send", ok=False, **cmd)

            def completed(turn_count):
                deadline = time.monotonic() + 20
                while time.monotonic() < deadline:
                    history = original.rpc(10 + turn_count, "thread/read",
                                           dict(threadId=tid, includeTurns=True))["thread"]
                    check(history["id"] == tid, "Wrong original thread")
                    turns = history["turns"]
                    if len(turns) == turn_count and all(t["status"] == "completed" for t in turns):
                        return json.dumps(turns, ensure_ascii=False)
                    time.sleep(0.1)
                raise TimeoutError("Original Codex did not execute the queued turn")

            try:
                active = find(lambda r: r.get("relay") == "queue" and r["status"] == "running")
                verify_and_send(active, TO_ACTIVE)
                find(lambda r: r.get("relay") == "delivered")
                queued = original.rpc(4, "thread/queue/list", dict(threadId=tid))["data"]
                check(len(queued) == 1 and queued[0]["input"][0]["text"] == TO_ACTIVE,
                      "Original client did not receive exactly one native submission")
            finally:
                fixture.native_release.set()
            check(completed(2).count(TO_ACTIVE) == 1, "Lost native submission to running client")
            idle = find(lambda r: r.get("relay") == "resume" and r["status"] == "done")
            verify_and_send(idle, TO_IDLE)
            history = completed(3)
            check(history.count(TO_ACTIVE) == history.count(TO_IDLE) == 1, "Duplicate or missing native turn")
            latest = find(lambda r: r["status"] == "done" and r.get("lastAssistant") == "native-idle " + NATIVE)
            replies = [
                ("user", NATIVE), ("assistant", "original " + NATIVE),
                ("user", TO_ACTIVE), ("assistant", "native-active " + NATIVE),
                ("user", TO_IDLE), ("assistant", "native-idle " + NATIVE)
            ]
            check(hub.timeline(latest) == replies, "The original Codex window and the observed timeline differ")
            check(not original.rpc(5, "thread/queue/list", dict(threadId=tid))["data"],
                  "Leftover submission after original client processed both messages")
            original.rpc(6, "thread/compact/start", dict(threadId=tid))
            compact = find(lambda r: r.get("maintenance") and r["status"] == "done")
            check(any(b"INTERNAL_CHECKPOINT" in path.read_bytes()
                      for path in (cfg / "sessions").rglob("*.jsonl")), "No local compaction output")
            check(compact.get("lastAssistant") == latest["lastAssistant"] and hub.timeline(compact) == replies,
                  "Compaction output appeared in user-visible chat")
            check(not any(a["id"] == compact["id"] for a in hub.hub("snapshot").get("alerts", [])),
                  "Compaction generated a completion notice")
            check(fixture.failures.empty(), "Unexpected native fixture error")
        origin = second["sourceId"]
        idle = find(lambda r: r["status"] == "done" and r.get("relay") == "resume")
        hub.hub("send", id=idle["id"], request=idle["request"], text=FAILED)
        check(fixture.failed.wait(15), "Failed turn did not reach the synthetic model")
        # When the CLI persists the failed turn before the observer handoff,
        # the same card is already a read-only error, not a verification hint.
        def rejected(row):
            if row["id"] != idle["id"]:
                return False
            if row["status"] == "error":
                check(row["readonly"] and not row["canReply"] and not row.get("request"),
                      "Rejected turn retained a writable action")
                return True
            return row.get("verifyError") or row.get("relay") in ("queue", "verify", "resume")

        find(rejected, rejected_id=idle["id"])
        hub.hub("send", ok=False, id=idle["id"], request=idle["request"], text=FAILED)
        reopen()
        print("PASS: original client could immediately reopen a rejected turn.")
        hub.hub("shutdown")
    print("PASS: external running CLI, queue, cancel and exact-once continuation after completion.")
    print("PASS: CLI thread/compact/start recorded a checkpoint without a new chat message or completion alert.")
    print("PASS: verified original thread and workspace, native queue accepted exactly one Chinese message "
          "each while running and idle; original Codex processed all three turns without releasing the writer.")
    print("PASS: restarted AgentHub, resumed observed thread, steered exact active turn, "
          "rejected duplicate actions, sent next turn and verified 3/2 persisted turns via Codex.")



def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hub", required=True, type=Path)
    parser.add_argument("--codex", default=os.environ.get("AGENTHUB_CODEX") or shutil.which("codex"))
    args = parser.parse_args()
    check(args.codex is not None, "Provide --codex with the real CLI executable")
    codex = Path(args.codex).resolve(strict=True)
    if os.name == "nt":
        check(codex.suffix.lower() == ".exe", "Use the codex.exe binary, not an npm shell launcher")
    hub = args.hub.resolve(strict=True)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.observed = queue.Queue()
        server.failures = queue.Queue()
        server.external_started = threading.Event()
        server.external_release = threading.Event()
        server.native_started = threading.Event()
        server.native_release = threading.Event()
        server.started = threading.Event()
        server.failed = threading.Event()
        server.release = threading.Event()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            with tempfile.TemporaryDirectory(prefix="ah-turn-", dir="/tmp" if os.name == "posix" else None) as tmp:
                run(str(hub), str(codex), Path(tmp).resolve(), server)
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
