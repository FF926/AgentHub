#!/usr/bin/env python3
"""Offline AgentHub ACP integration check. Both provider processes are fixtures.

    python3 scripts/verify-acp.py --hub target/debug/agenthub

Uses only local stdin/stdout, synthetic projects and test binaries. Neither
credentials nor a real agy/zcode-acp installation are needed.
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

CLIENTS = {
    "Antigravity": ("AGENTHUB_AGY", "agy", "acp"),
    "ZCode": ("AGENTHUB_ZCODE_ACP", "zcode-acp", "server"),
}
FOREIGN = "wrong-session-must-never-appear"
ANSWERS = {"Antigravity": "矢量图", "ZCode": "城区边界"}


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def prompt(agent, turn):
    return f"{agent} 第{turn}轮，请核对图层名称" if turn == 1 else f"{agent} 第二轮，继续 $(touch unexpected)"


def reply(agent, turn):
    return f"{agent} 第{turn}轮回执"


def serve(agent):
    """An independent JSON-RPC peer. No commands or actual tools run here."""
    path = Path(__file__).resolve()
    project = path.parent / "map project"
    check(sys.argv[1:] == [CLIENTS[agent][2]], "Unexpected ACP command arguments")
    sid = f"test-{agent}-session-001"

    def emit(**fields):
        print(json.dumps(dict(jsonrpc="2.0", **fields), ensure_ascii=False), flush=True)

    def receive():
        for line in sys.stdin:
            frame = json.loads(line)
            check(frame.get("jsonrpc") == "2.0", "Missing JSON-RPC version")
            if "id" in frame:
                return frame
        raise RuntimeError("Hub disconnected early")

    def request(method):
        frame = receive()
        check(frame.get("method") == method, f"Expected {method}, got {frame.get('method')}")
        return frame["id"], frame["params"]

    def update(session, kind, **fields):
        emit(method="session/update",
             params=dict(sessionId=session, update=dict(sessionUpdate=kind, **fields)))

    init_id, init = request("initialize")
    check(init["protocolVersion"] == 1, "Expected ACP v1")
    check("form" in init["clientCapabilities"]["elicitation"], "Missing form capability")
    emit(id=init_id, result=dict(protocolVersion=1, authMethods=[],
                                 agentCapabilities=dict(loadSession=False, promptCapabilities={}),
                                 agentInfo=dict(name=agent, version="0.0.1")))
    create_id, create = request("session/new")
    check(Path(create["cwd"]).resolve() == project and create.get("mcpServers", []) == [],
          "Unrelated project or unexpected MCP servers")
    emit(id=create_id, result=dict(sessionId=sid))

    for turn in (1, 2):
        turn_id, params = request("session/prompt")
        check(params["sessionId"] == sid, "Changed the conversation identity")
        text = "".join(block["text"] for block in params["prompt"] if block["type"] == "text")
        check(text == prompt(agent, turn), "Message crossed sessions or changed in transit")
        if turn == 1:
            # Use the same RPC id for both processes. The response belongs only
            # to the corresponding peer, and must select a non-persistent deny.
            emit(id=173, method="session/request_permission", params=dict(
                sessionId=sid,
                toolCall=dict(toolCallId="test-read", title="Read map.txt", kind="read", status="pending",
                              rawInput=dict(path="map.txt")),
                options=[dict(optionId="yes", name="Allow once", kind="allow_once"),
                         dict(optionId="no", name="Reject once", kind="reject_once")]))
            decision = receive()
            check(decision["id"] == 173 and decision["result"]["outcome"] ==
                  {"outcome": "selected", "optionId": "no"}, "Incorrect permission reply")
            field = dict(type="string", description="图层")
            if agent == "Antigravity":
                field["enum"] = ["矢量图", "卫星图"]
            emit(id="layer", method="elicitation/create", params=dict(
                sessionId=sid, mode="form", message="请指定一个图层",
                requestedSchema=dict(type="object", properties=dict(layer=field), required=["layer"])))
            answer = receive()
            check(answer["id"] == "layer" and answer["result"] ==
                  dict(action="accept", content=dict(layer=ANSWERS[agent])), "Incorrect form reply")
            props = {
                "analysis": {"type": "string", "title": "类型", "oneOf": [
                    {"const": "ndvi", "title": "植被", "description": "计算植被指数"},
                    {"const": "ndwi", "title": "水体", "description": "计算水体指数"}]},
                "comment": {"type": "string", "title": "备注"},
                "enabled": {"type": "boolean", "title": "显示"}
            }
            emit(id="fields", method="elicitation/create", params=dict(
                sessionId=sid, mode="form", message="分析设置",
                requestedSchema=dict(type="object", properties=props, required=["analysis", "enabled"])))
            answer = receive()
            check(answer["id"] == "fields" and answer["result"] ==
                  dict(action="accept", content=dict(analysis="ndwi", enabled=False)), "Incomplete form")
            if agent == "Antigravity":
                pair = dict(type="object", properties={
                    "base": {"type": "string", "title": "底图", "oneOf": [
                        {"const": "satellite", "title": "影像"}, {"const": "vector", "title": "矢量"}]},
                    "base_other": {"type": "string", "title": "其他"}})
                for number, expected in enumerate([dict(base="vector"), dict(base_other="**自定义图层**"), None]):
                    emit(id=f"pair-{number}", method="elicitation/create", params=dict(
                        sessionId=sid, mode="form", message="选择底图", requestedSchema=pair))
                    answer = receive()
                    result = dict(action="accept", content=expected) if expected else dict(action="cancel")
                    check(answer == dict(jsonrpc="2.0", id=f"pair-{number}", result=result),
                          "Paired answer lost its field, type or RPC identity")
            emit(id="skip", method="elicitation/create", params=dict(
                sessionId=sid, mode="form", message="是否需要补充？",
                requestedSchema=dict(type="object", properties=dict(note=field), required=["note"])))
            answer = receive()
            check(answer["id"] == "skip" and answer["result"] == dict(action="cancel"), "Skip lost")
        else:
            # Leave time for snapshots to expose transient cross-session leaks.
            update("different-session", "agent_message_chunk", content=dict(type="text", text=FOREIGN))
            update("different-session", "usage_update", used=999, size=1024,
                   cost=dict(amount=91.5, currency="USD"))
            time.sleep(0.1)
        update(sid, "usage_update", used=137, size=8192, cost=dict(amount=0.13, currency="USD"))
        for part in (agent, reply(agent, turn)[len(agent):]):
            update(sid, "agent_message_chunk", content=dict(type="text", text=part))
        emit(id=turn_id, result=dict(stopReason="end_turn",
                                     usage=dict(totalTokens=137, inputTokens=123, outputTokens=14)))
    # Keep this server resident so the Hub can support a further follow-up.
    for _ in sys.stdin:
        pass


def run(hub, root):
    project = root / "map project"
    project.mkdir()
    home = root / "home"
    home.mkdir()
    env = {"HOME": str(home), "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8",
           "PYTHONUTF8": "1", "PYTHONDONTWRITEBYTECODE": "1"}
    body = Path(__file__).read_text(encoding="utf-8").split("\n", 1)[1]
    for variable, command, _ in CLIENTS.values():
        script = root / command
        script.write_text(f"#!{sys.executable}\n" + body, encoding="utf-8")
        script.chmod(0o700)
        env[variable] = str(script)
    proc = subprocess.Popen([hub, "--stdio"], text=True, encoding="utf-8", env=env, cwd=root,
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    watchdog = threading.Timer(30, proc.kill)
    watchdog.start()

    def op(kind, **params):
        proc.stdin.write(json.dumps(dict(op=kind, **params)) + "\n")
        proc.stdin.flush()
        line = proc.stdout.readline()
        check(line, "AgentHub disconnected or timed out")
        check(FOREIGN not in line, "A foreign session leaked into the UI")
        return json.loads(line)

    def wait(status):
        end = time.monotonic() + 8
        while time.monotonic() < end:
            snap = op("snapshot")
            rows = {v["agent"]: v for v in snap["sessions"]}
            for agent, row in rows.items():
                check(row["status"] != "error", f"{agent} failed: {row['summary']}")
                check(row.get("costUsd", -1) < 1, "Foreign session spend leaked into a real row")
            if set(rows) == set(CLIENTS) and all(v["status"] == status for v in rows.values()):
                check(len(snap["sessions"]) == 2, "Unexpected duplicate conversation")
                return rows, {v["agent"]: v for v in snap["providers"]}
            time.sleep(0.015)
        raise RuntimeError(f"Timeout waiting for {status}. Last state: {rows}")

    def act(kind, row, **params):
        return op(kind, id=row["id"], request=row["request"], **params)["ok"]

    try:
        for agent in CLIENTS:
            result = op("start", agent=agent, cwd=str(project), text=prompt(agent, 1))
            check(result["ok"], f"{agent} could not start: {result}")
        cards, _ = wait("approval")
        check(not op("approve", id=cards["ZCode"]["id"], request=cards["Antigravity"]["request"],
                     allow=True)["ok"], "Cross-agent authorization accepted")
        for card in cards.values():
            check(json.loads(card["detail"])["rawInput"] == {"path": "map.txt"}, "Incomplete tool arguments")
            check("map.txt" in card["approvalTarget"], "Missing approval object")
            check(0 < card["deadlineMs"] - time.time() * 1000 <= 121000, "Wrong ACP deadline")
            check(not act("skip", card) and not act("returnNative", card), "Unsupported ACP decision accepted")
            check(act("approve", card, allow=False), "Denial not submitted")
            check(not act("approve", card, allow=True), "Stale approval accepted")
        forms, _ = wait("question")
        check(forms["ZCode"]["canText"] and not forms["Antigravity"]["canText"],
              "Expected one free-text question and one single-choice question")
        check(not act("send", forms["Antigravity"], text="未列出的选项"), "Invalid form choice accepted")
        for agent, row in forms.items():
            check(act("send", row, text=ANSWERS[agent]), "Form submission failed")
        deadlines = {}
        for i, field_title in enumerate(["类型", "备注", "显示"], 1):
            rows, _ = wait("question")
            for agent, row in rows.items():
                check(row["questionIndex"] == i and row["questionCount"] == 3 and row["questionHeader"] == field_title
                      and row["sourceId"] == forms[agent]["sourceId"], "Changed form or wrong field")
                check(deadlines.setdefault(agent, row["deadlineMs"]) == row["deadlineMs"],
                      "Form deadline reset on page turn")
                if i == 1:
                    check(row["optionDescriptions"] == ["计算植被指数", "计算水体指数"], "Descriptions missing")
                    check(not act("skip", row), "Required field skipped")
                    check(act("send", row, text="水体"), "Titled enum failed")
                elif i == 2:
                    check(act("skip", row), "Optional field skip failed")
                else:
                    check(act("send", row, text="否"), "Boolean failed")
                check(not act("skip", row), "Duplicate accepted")
        for answer in ("矢量", "**自定义图层**", None):
            rows, _ = wait("question")
            row = rows["Antigravity"]
            check(row["questionHeader"] == "底图" and row["questionCount"] == 1 and row["canText"]
                  and row["canSkip"] and row["options"] == ["影像", "矢量"], "Expected paired AGY fields")
            check(act("skip", row) if answer is None else act("send", row, text=answer), "AGY reply failed")
            check(not act("send", row, text="late"), "Answered the same question twice")
        rows, _ = wait("question")
        for row in rows.values():
            check(row["canSkip"] and "取消" in row["skipHint"] and act("skip", row), "Standalone skip failed")
        for turn in (1, 2):
            rows, providers = wait("done")
            for agent, row in rows.items():
                check(row["id"] == cards[agent]["id"] and row["canReply"] and row["request"],
                      "Lost follow-up capability on the original card")
                check(not row.get("approvalTarget") and not row.get("deadlineMs"), "Stale approval metadata")
                check(row["detail"] == reply(agent, turn), f"{agent} lost streamed text")
                check(providers[agent]["costUsd"] == 0.13, f"{agent} lost or duplicated USD usage")
                if turn == 1:
                    check(act("send", row, text=prompt(agent, 2)), "Follow-up failed")
                    check(not act("send", row, text="duplicate"), "Duplicate follow-up accepted")
        check(not (project / "unexpected").exists(), "Prompt was interpreted by a shell")
        print("PASS offline ACP fixtures: agy acp + zcode-acp server, concurrent sessions, "
              "permission denial, typed questionnaires, paired AGY choices, skip, follow-up, USD usage, "
              "stale and foreign session rejection.")
    finally:
        proc.stdin.close()
        proc.wait(timeout=6)
        watchdog.cancel()
        for error in root.glob("*.failure"):
            print(error.read_text(), file=sys.stderr)


if __name__ == "__main__":
    active = next((agent for agent, (_, cmd, _) in CLIENTS.items() if Path(__file__).name == cmd), None)
    if active:
        try:
            serve(active)
        except Exception as exc:
            Path(__file__).with_suffix(".failure").write_text(f"{active}: {exc}", encoding="utf-8")
            raise
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--hub", default="target/debug/agenthub")
        opts = parser.parse_args()
        check(sys.platform.startswith("linux"), "Run this fixture on Linux")
        with tempfile.TemporaryDirectory(prefix="agenthub-acp-") as folder:
            run(Path(opts.hub).resolve(strict=True), Path(folder).resolve())
