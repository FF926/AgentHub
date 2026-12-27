#!/usr/bin/env python3
"""Offline native ACP restore checks. No client installation or credentials needed."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import threading
import time

SID = "60e9d6a1-9261-441d-96fe-fc68291e5cad"
OTHER = "86866a18-28a2-426e-ad89-2900291e5cad"
PROMPT = "沿用原会话继续检查"
ANSWER = "已检查完毕"
FOLLOWUP = "再检查一次"
CLIENTS = {
    "gemini": ("Gemini CLI", ["--acp"]),
    "qwen": ("Qwen Code", ["--acp"]),
    "codebuddy": ("CodeBuddy", ["--acp"]),
    "traecli": ("TRAE CLI", ["acp", "serve"]),
    "kiro": ("Kiro CLI", ["acp", "--agent-engine=v3", "--workspace-trust=untrusted"]),
    "devin": ("Devin CLI", ["acp"]),
    "cursor": ("Cursor", ["acp"]),
    "copilot": ("Copilot CLI", ["--acp", "--stdio"]),
    "kimi": ("Kimi Code", ["acp"]),
    "vibe": ("Mistral Vibe", []),
    "cline": ("Cline", ["--acp"]),
    "qoder": ("Qoder", ["--acp"]),
    "qodercn": ("Qoder CN", ["--acp"]),
    "codewhale": ("CodeWhale", ["serve", "--acp"]),
    "droid": ("Droid", ["exec", "--output-format", "acp"]),
    "omp": ("Oh My Pi", ["acp"]),
    "gjc": ("Gajae Code", ["acp"]),
    "dsh": ("DeepSeek Harness", ["--profile", "acp"]),
    "grok": ("Grok Build", ["agent", "stdio"]),
    "kilo": ("Kilo Code", ["acp"]),
    "auggie": ("Auggie", ["--acp"]),
    "mcode": ("MiniMax Code", ["acp"]),
    "mimo": ("MiMo Code", ["acp"]),
    "goose": ("Goose", ["acp"]),
    "hermes": ("Hermes", ["acp"]),
}
HOOKS = {"traecli", "kiro", "devin"}


def check(ok, reason):
    if not ok:
        raise AssertionError(reason)


def seed(root, cli):
    def write(path, *records):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("".join(json.dumps(row) + "\n" for row in records), encoding="utf8")

    cwd = str(root / "work")
    meta = dict(sessionId=SID, cwd=cwd)
    query = dict(role="user", content=[dict(type="text", text="hello")])
    answer = dict(role="assistant", content=[dict(type="text", text="world")])
    if cli in HOOKS:
        return
    if cli == "auggie":
        path = root / ".augment/sessions" / f"{SID}.json"
        folders = [dict(folder_root=cwd, repository_root=cwd)]
        exchange = dict(request_id="r", request_message="hello", response_text="world",
                        request_nodes=[dict(ide_state_node=dict(workspace_folders=folders))],
                        response_nodes=[dict(type=10, token_usage=dict(input_tokens=1, output_tokens=2))])
        write(path, dict(sessionId=SID, chatHistory=[dict(completed=True, exchange=exchange)]))
        return
    if cli in {"mimo", "goose", "hermes", "mcode", "kilo"}:
        from native_dbs import seed_db
        seed_db(root, cli, "ses_" + SID if cli == "kilo" else SID)
        return
    if cli == "gemini":
        folder = root / ".gemini/tmp/work"
        folder.mkdir(parents=True)
        (folder / ".project_root").write_text(cwd, encoding="utf8")
        path = folder / "chats" / f"session-2026-01-01T00-00-{SID[:8]}.jsonl"
        rows = [dict(sessionId=SID, kind="main", projectHash=hashlib.sha256(cwd.encode()).hexdigest()),
                dict(id="q", type="user", content="hello"), dict(id="a", type="gemini", content="world")]
    elif cli == "qwen":
        path = root / ".qwen/projects/work/chats" / f"{SID}.jsonl"
        rows = [dict(**meta, type="user", uuid="q", message=dict(parts=[dict(text="hello")])),
                dict(**meta, type="assistant", uuid="a", parentUuid="q", message=dict(parts=[dict(text="world")])),
                dict(**meta, type="system", subtype="turn_result", systemPayload=dict(state="completed"))]
    elif cli == "codebuddy":
        path = root / ".codebuddy/projects/work" / f"{SID}.jsonl"
        rows = [dict(**meta, type="message", role="user", content="hello"),
                dict(**meta, type="message", role="assistant", content="world")]
    elif cli == "cursor":
        slug = re.sub("[^a-zA-Z0-9]+", "-", cwd).strip("-")
        path = root / ".cursor/projects" / slug / "agent-transcripts" / SID / f"{SID}.jsonl"
        rows = [dict(role="user", message=query), dict(role="assistant", message=answer),
                dict(type="turn_ended")]
    elif cli == "copilot":
        path = root / ".copilot/session-state" / SID / "events.jsonl"
        rows = [dict(type="session.start", data=dict(sessionId=SID, context=dict(cwd=cwd))),
                dict(type="user.message", data=dict(content="hello")),
                dict(type="assistant.message", data=dict(content="world"))]
    elif cli == "kimi":
        folder = root / ".kimi-code/sessions/wd_work" / SID
        path = folder / "agents/main/wire.jsonl"
        write(root / ".kimi-code/session_index.jsonl", dict(sessionId=SID, sessionDir=str(folder), workDir=cwd))
        rows = [dict(type="turn.prompt", origin=dict(kind="user"), input=query["content"]),
                dict(type="context.append_loop_event", event=dict(type="content.part", part=answer["content"][0])),
                dict(type="context.append_loop_event", event=dict(type="step.end", finishReason="end_turn")),
                dict(type="agent.turn.ended", outcome="done")]
    elif cli == "vibe":
        path = root / ".vibe/logs/session/2026-01-01/messages.jsonl"
        write(path.with_name("meta.json"), dict(session_id=SID, environment=dict(working_directory=cwd)))
        rows = [query, answer]
    elif cli == "cline":
        path = root / ".cline/data/sessions" / SID / f"{SID}.messages.json"
        write(path.with_name(f"{SID}.json"), dict(version=1, session_id=SID, source="cli", cwd=cwd,
                                                status="completed", messages_path=str(path)))
        rows = [dict(version=1, agent="lead", sessionId=SID,
                     messages=[query, dict(answer, metrics=dict(inputTokens=3, outputTokens=2))])]
    elif cli in {"qoder", "qodercn"}:
        profile = ".qoder" if cli == "qoder" else ".qoder-cn"
        path = root / profile / "projects/work" / f"{SID}.jsonl"
        rows = [dict(**meta, type="user", message=query),
                dict(**meta, type="assistant", message=dict(answer, stop_reason="end_turn"))]
    elif cli == "codewhale":
        path = root / ".codewhale/sessions" / f"{SID}.json"
        rows = [dict(metadata=dict(id=SID, workspace=cwd, mode="agent"), messages=[query, answer])]
    elif cli == "droid":
        path = root / ".factory/sessions/work" / f"{SID}.jsonl"
        rows = [dict(type="session_start", id=SID, cwd=cwd), dict(type="message", message=query),
                dict(type="message", message=dict(answer, stop_reason="end_turn"))]
    elif cli in {"omp", "gjc"}:
        path = root / f".{cli}/agent/sessions/v2-work/2026-01-01_{SID}.jsonl"
        rows = [dict(type="session", id=SID, version=4, cwd=cwd),
                dict(type="message", id="q", parentId=None, message=query),
                dict(type="message", id="a", parentId="q", message=dict(answer, stopReason="stop"))]
    elif cli == "dsh":
        path = root / ".dsh/sessions/work" / SID / "session.jsonl"
        rows = [dict(type="session", id=SID, version=4, cwd=cwd, delegationDepth=0),
                dict(type="user/message", data=dict(query, source=dict(kind="user"))),
                dict(type="assistant/message", data=dict(message=answer)),
                dict(type="turn/end", data=dict(reason=dict(kind="completed")))]
    elif cli == "grok":
        path = root / ".grok/sessions/work" / SID / "updates.jsonl"
        write(path.with_name("summary.json"), dict(info=dict(id=SID, cwd=cwd)))
        updates = [dict(sessionUpdate="user_message_chunk", content=query["content"][0]),
                   dict(sessionUpdate="agent_message_chunk", content=answer["content"][0]),
                   dict(sessionUpdate="turn_completed")]
        rows = [dict(params=dict(sessionId=SID, update=u)) for u in updates]
    else:
        raise AssertionError("No fixture for " + cli)
    write(path, *rows)


def serve(root, cli):
    # Any launch, even with wrong arguments or without stdin, leaves a trace.
    def record(name):
        with (root / "trace").open("a", encoding="utf8") as out:
            print(name, file=out)

    def emit(**frame):
        print(json.dumps(dict(jsonrpc="2.0", **frame)), flush=True)

    def chunk(text, kind="agent_message_chunk"):
        emit(method="session/update", params={"sessionId": SID, "update": {
            "sessionUpdate": kind, "content": {"type": "text", "text": text}}})

    record("launch")
    check(sys.argv[1:] == CLIENTS[cli][1], f"{cli} arguments: {sys.argv[1:]}")
    cwd = str(root / "work")
    mode = (root / "mode").read_text()
    for line in sys.stdin:
        req = json.loads(line)
        method = req.get("method", "unexpected")
        record(method)
        args = req["params"]
        if method == "initialize":
            check(args["protocolVersion"] == 1, "Wrong ACP protocol")
            if mode == "disconnect":
                return
            # Gemini advertises loadSession without session/list.
            caps = {"loadSession": True} if cli == "gemini" else {"sessionCapabilities": {"list": {}}}
            if mode == "load":
                caps["loadSession"] = True
            elif cli != "gemini" and mode != "unsupported":
                caps["sessionCapabilities"]["resume"] = {}
            result = {"protocolVersion": 1, "agentCapabilities": caps}
        elif method == "session/list":
            check(cli != "gemini", "Requested unavailable session list")
            item = {"sessionId": OTHER if mode == "absent" else SID,
                    "cwd": str(root) if mode == "directory" else cwd}
            if mode == "busy":
                item["busy"] = True
            if mode == "waiting":
                item["status"] = "waiting"
            result = {"sessions": [item]}
        elif method in {"session/load", "session/resume"}:
            check(args == {"sessionId": SID, "cwd": cwd, "mcpServers": []}, "Wrong restore payload")
            if method == "session/load":
                chunk("FORBIDDEN_PRIOR_PROMPT", "user_message_chunk")
                chunk("FORBIDDEN_REPLAY")
            if mode == "raced":
                path = root / ".qwen/projects/work/chats" / f"{SID}.jsonl"
                with path.open("a", encoding="utf8") as log:
                    print(json.dumps(dict(type="user", sessionId=SID, cwd=cwd, uuid="q2",
                                          message=dict(parts=[dict(text="another turn")]))), file=log)
            result = {"sessionId": OTHER} if mode == "mismatch" else {}
            if mode in {"waiting", "busy"}:
                result["status"] = mode
        elif method == "session/prompt":
            check(mode in {"resume", "load"}, "Prompt after failure")
            if (root / "peer-pid").exists():
                check(args["sessionId"] == SID and args["prompt"] == [{"type": "text", "text": FOLLOWUP}],
                      "Wrong follow-up or ID")
                (root / "peer-pid").write_text(str(os.getpid()))
                chunk("复查完毕")
                emit(id=req["id"], result={"stopReason": "end_turn"})
                continue
            check(args["sessionId"] == SID and args["prompt"] == [{"type": "text", "text": PROMPT}],
                  "Wrong prompt or ID")
            for rid, risky, expected in ((41, True, "no"), (42, False, "yes")):
                emit(id=rid, method="session/request_permission", params=dict(
                    sessionId=SID, toolCall=dict(toolCallId=str(rid), title="Read map.txt",
                        highRisk=risky, kind="read", status="pending", rawInput=dict(path="map.txt")),
                    options=[dict(optionId="yes", name="Allow once", kind="allow_once"),
                             dict(optionId="no", name="Reject once", kind="reject_once")]))
                decision = json.loads(next(sys.stdin))
                check(decision["id"] == rid and decision["result"]["outcome"] ==
                      {"outcome": "selected", "optionId": expected}, "Incorrect permission reply")
            emit(id="layer", method="elicitation/create", params=dict(
                sessionId=SID, mode="form", message="请指定一个图层",
                requestedSchema=dict(type="object", properties=dict(layer=dict(type="string")), required=["layer"])))
            answer = json.loads(next(sys.stdin))
            check(answer["id"] == "layer" and answer["result"] ==
                  dict(action="accept", content=dict(layer="地图")), "Incorrect form reply")
            (root / "peer-pid").write_text(str(os.getpid()))
            chunk(ANSWER)
            result = {"stopReason": "end_turn"}
        else:
            raise AssertionError("Unexpected ACP operation " + method)
        emit(id=req["id"], result=result)


def run(hub, root, cli, mode):
    agent = CLIENTS[cli][0]
    (root / "work").mkdir()
    seed(root, cli)
    (root / "mode").write_text(mode)
    trace = root / "trace"
    trace.touch()
    from fixture_cli import peer_env
    env = peer_env(root, cli, __file__)
    label = f"{agent}/{mode}"
    with subprocess.Popen([str(hub), "--stdio"], cwd=root, env=env, text=True, encoding="utf8",
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        timer = threading.Timer(23, proc.kill)
        timer.start()

        def call(op, success=True, **params):
            proc.stdin.write(json.dumps(dict(op=op, **params)) + "\n")
            proc.stdin.flush()
            line = proc.stdout.readline()
            check(line and "FORBIDDEN_" not in line, (label, "timeout or replay leak", trace.read_text()))
            reply = json.loads(line)
            check(reply["ok"] == success, (label, op, reply.get("error")))
            return reply

        def wait_for(predicate):
            deadline = time.monotonic() + 8
            while time.monotonic() < deadline:
                rows = [r for r in call("snapshot")["sessions"] if r["agent"] == agent]
                for row in rows:
                    if predicate(row):
                        return row
                time.sleep(.02)
            raise TimeoutError((label, trace.read_text(), [(r["status"], r.get("relay"), r["summary"]) for r in rows]))

        try:
            call("watch", enabled=True)
            if cli in HOOKS:
                for kind, status in (("UserPromptSubmit", "running"), ("Stop", "done")):
                    data = dict(hook_event_name=kind, session_id=SID, cwd=str(root / "work"),
                                prompt="FORBIDDEN_HOOK_BODY")
                    result = subprocess.run([str(hub), "hook", cli], cwd=root, env=env, input=json.dumps(data),
                                            text=True, capture_output=True, check=True, timeout=4)
                    check(json.loads(result.stdout) == {}, "Unexpected hook action")
                    observed = wait_for(lambda r: r.get("sourceId") == f"hooks-{cli}:{SID}" and r["status"] == status)
                    if status == "running":
                        check(not observed.get("canReply"), "Running task became writable")
            first = wait_for(lambda r: r.get("relay") == "resume" and r.get("canReply"))
            check(not trace.stat().st_size, (label, "Discovery launched the CLI"))
            send = dict(id=first["id"], request=first["request"], text=PROMPT)
            call("send", **send)
            call("send", success=False, **send)
            if mode in {"resume", "load"}:
                for risky in (True, False):
                    row = wait_for(lambda r: r["status"] == "approval" and r.get("highRisk", False) == risky)
                    decision = dict(id=row["id"], request=row["request"], allow=not risky)
                    call("approve", **decision)
                    call("approve", success=False, **decision)
                row = wait_for(lambda r: r["status"] == "question")
                response = dict(id=row["id"], request=row["request"], text="地图")
                call("send", **response)
                call("send", success=False, **response)
                current = wait_for(lambda r: r["status"] == "done" and r.get("detail") == ANSWER)
                from fixture_cli import assert_peer_exited
                assert_peer_exited(root)
                check(current.get("canReply"), (label, "Restored session closed"))
                call("history", id=current["id"], limit=32)
                wait_for(lambda r: r["id"] == current["id"] and r.get("historyLoading") is False
                         and any(item["text"] == ANSWER for item in r.get("history", [])))
                call("send", id=current["id"], request=current["request"], text=FOLLOWUP)
                again = wait_for(lambda r: r["status"] == "done" and r.get("detail") == "复查完毕")
                check(again["sourceId"] == first["sourceId"] and again["request"] != current["request"],
                      (label, "Wrong session or stale follow-up token"))
                assert_peer_exited(root)
            else:
                wait_for(lambda r: r.get("verifyError"))
        finally:
            if proc.poll() is None:
                proc.stdin.close()
                proc.wait(timeout=5)
            timer.cancel()
            if (root / "failure").exists():
                raise AssertionError((root / "failure").read_text())
        methods = trace.read_text().splitlines()
        expected = ["launch", "initialize"]
        if cli != "gemini" and mode not in {"unsupported", "disconnect"}:
            expected.append("session/list")
        if mode in {"load", "resume", "mismatch", "raced"} or (cli == "gemini" and mode in {"busy", "waiting"}):
            expected.append("session/load" if mode == "load" or cli == "gemini" else "session/resume")
        if mode in {"resume", "load"}:
            expected.append("session/prompt")
            expected *= 2
        check(methods == expected, (label, methods, expected))


if __name__ == "__main__":
    script = Path(__file__).resolve()
    if script.name in CLIENTS:
        if script.name == "kilo":
            SID = "ses_" + SID
        try:
            serve(script.parent.parent, script.name)
        except Exception as exc:
            (script.parent.parent / "failure").write_text(str(exc), encoding="utf8")
            raise
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--hub", type=Path, required=True)
        options = parser.parse_args()
        from fixture_cli import hub_path, workspace
        hub = hub_path(options.hub)
        total = 0
        for cli in CLIENTS:
            restore = "load" if cli in {"gemini", "auggie", "codebuddy", "cursor", "devin"} else "resume"
            modes = [restore, "mismatch", "busy", "waiting", "disconnect"]
            if cli == "qwen":
                modes.extend(["absent", "directory", "unsupported", "raced"])
            for mode in modes:
                with workspace("ah-native-") as folder:
                    run(hub, folder, cli, mode)
                    total += 1
            print("PASS", CLIENTS[cli][0], *modes, flush=True)
        print(f"PASS {total} native ACP cases across {len(CLIENTS)} profiles.")
