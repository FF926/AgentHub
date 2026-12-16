#!/usr/bin/env python3
"""Check the external Claude reply route on Linux with an isolated, simulated CLI."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import uuid


def check(condition, reason):
    if not condition:
        raise AssertionError(reason)


def serve():
    """Record every invocation, including rejected or accidental fresh starts."""
    args = sys.argv[1:]
    prompt = json.loads(input())["message"]["content"]
    with (Path.home() / "trace.jsonl").open("a", encoding="utf8") as out:
        out.write(json.dumps([args, str(Path.cwd()), prompt]) + "\n")
    sid = args[args.index("--resume") + 1]
    if prompt == "模拟返回其他会话":
        sid = os.environ["OTHER_SESSION"]
    print(json.dumps(dict(type="system", subtype="init", cwd=str(Path.cwd()), session_id=sid,
                          permissionMode="default", tools=["AskUserQuestion"])), flush=True)
    if prompt == "第一条":
        choices = [dict(label="A", description="第一项"), dict(label="B", description="第二项")]
        questions = [dict(header="选择", question="底图", options=choices),
                     dict(header="选择", question="颜色", options=choices)]
        tool_input = dict(questions=questions, metadata=dict(source="test"))
        request = dict(subtype="can_use_tool", tool_name="AskUserQuestion", input=tool_input)
        print(json.dumps(dict(type="control_request", request_id="request-1",
                              session_id=sid, request=request)), flush=True)
        msg = json.loads(input())
        expected = dict(tool_input, answers={"底图": "A", "颜色": "自定义"})
        check(msg["type"] == "control_response" and msg["response"] ==
              dict(subtype="success", request_id="request-1",
                   response=dict(behavior="allow", updatedInput=expected)), "Form response mismatch")
    print(json.dumps(dict(type="result", subtype="success", is_error=False,
                          session_id=sid, result="收到 " + prompt)), flush=True)
    sys.stdin.read()


def run(hub, root):
    project = root / "测试 项目"
    project.mkdir()
    target, other = str(uuid.uuid4()), str(uuid.uuid4())
    logs = root / ".claude" / "projects" / "shared"
    logs.mkdir(parents=True)
    for sid in [target, other]:
        # Matching project, title and text must never stand in for the original ID.
        with (logs / (sid + ".jsonl")).open("w", encoding="utf8") as out:
            for role, text in [("user", "核对投影"), ("assistant", "已核对")]:
                message = dict(role=role, content=[dict(type="text", text=text)], stop_reason="end_turn")
                row = dict(sessionId=sid, cwd=str(project), type=role,
                           uuid=str(uuid.uuid4()), message=message)
                out.write(json.dumps(row) + "\n")

    cli = root / "claude"
    cli.write_text(f"#!{sys.executable}\n" + Path(__file__).read_text(encoding="utf8"), encoding="utf8")
    cli.chmod(0o700)
    env = dict(HOME=str(root), PATH=str(root), PYTHONUTF8="1", CLAUDE_CONFIG_DIR=str(root / ".claude"),
               AGENTHUB_CLAUDE=str(cli), OTHER_SESSION=other)
    with subprocess.Popen([str(hub), "--stdio"], cwd=root, env=env, text=True, encoding="utf8",
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
        watchdog = threading.Timer(30, child.kill)
        watchdog.start()

        def call(op, ok=True, **params):
            child.stdin.write(json.dumps(dict(op=op, **params)) + "\n")
            child.stdin.flush()
            result = json.loads(child.stdout.readline())
            check(result["ok"] == ok, f"{op} unexpected status: {result.get('error')}")
            return result

        def wait_for(predicate):
            until = time.monotonic() + 6
            while time.monotonic() < until:
                rows = call("snapshot")["sessions"]
                keys = {r["sourceId"] for r in rows}
                check(len(keys) == len(rows), "Duplicate card for the same thread")
                check(keys <= {"claude:" + target, "claude:" + other}, "Unexpected thread")
                if len(keys) == 2:
                    row = next(r for r in rows if r["sourceId"] == "claude:" + target)
                    if predicate(row):
                        return row
                time.sleep(.03)
            raise TimeoutError("No matching original-session state")

        try:
            call("watch", enabled=True)
            card = wait_for(lambda r: r["relay"] == "resume" and r["canReply"])
            prompts = ["第一条", "第二条\n**继续**", "模拟返回其他会话"]
            for prompt in prompts:
                packet = dict(id=card["id"], request=card["request"], text=prompt)
                call("send", **packet)
                call("send", ok=False, **packet)
                if prompt == prompts[0]:
                    for i, answer in enumerate(["A", "自定义"], 1):
                        page = wait_for(lambda row: row["status"] == "question" and row["questionIndex"] == i)
                        check(page["questionHeader"] == "选择" and page["questionCount"] == 2
                              and page["optionDescriptions"] == ["第一项", "第二项"],
                              "Questionnaire metadata lost")
                        packet = dict(id=page["id"], request=page["request"])
                        call("skip", ok=False, **packet)
                        call("send", **packet, text=answer)
                        call("send", ok=False, **packet, text=answer)
                if prompt == prompts[-1]:
                    card = wait_for(lambda r: r.get("verifyError"))
                    check(card["relay"] == "resume", "Lost original card after refusal")
                else:
                    card = wait_for(lambda r: r["status"] == "done" and r["canReply"]
                                             and r["summary"] == "收到 " + prompt)
            call("shutdown")
            check(child.wait(timeout=5) == 0, "Shutdown failed")
        finally:
            watchdog.cancel()
            if child.poll() is None:
                child.kill()

    calls = (root / "trace.jsonl").read_text(encoding="utf8").splitlines()
    check(len(calls) == len(prompts), "Unexpected extra, missing or retried invocation")
    for line, expected in zip(calls, prompts):
        args, cwd, prompt = json.loads(line)
        check(args.count("--resume") == 1 and args[args.index("--resume") + 1] == target,
              "Incorrect resume ID")
        check(not {"--session-id", "--fork-session", "--continue", "-c"}.intersection(args),
              "Attempt to start, fork or select the latest thread")
        check(cwd == str(project) and prompt == expected, "Workspace or message changed")


if __name__ == "__main__":
    if Path(sys.argv[0]).name == "claude":
        serve()
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--hub", type=Path, default=Path("target/debug/agenthub"))
        with tempfile.TemporaryDirectory(prefix="agenthub-claude-resume-") as tmp:
            run(parser.parse_args().hub.resolve(strict=True), Path(tmp).resolve())
        print("PASS simulated Claude CLI: same-project sessions, multi-question reply, exact UUID resume, duplicate and "
              "foreign responses rejected, one card per thread, no new thread or fork.")
