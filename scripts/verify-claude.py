#!/usr/bin/env python3
"""Test actual Claude Code hooks with AgentHub and a loopback-only Messages fixture.

python3 scripts/verify-claude.py --hub target/debug/agenthub --claude /path/to/claude

Run in isolated Linux CI. No account, model service or personal home is used.
The test driver submits synthetic UI actions to --hook-stdio. This verifies real
Claude tool results, but does not exercise GUI rendering or desktop IPC.
"""
import argparse
import http.server
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import uuid

ROOT = Path(__file__).resolve().parent.parent
QUESTION = {
    "header": "Layer", "question": "Which layer?", "multiSelect": False,
    "options": [{"label": "Terrain", "description": "A"},
                {"label": "Vector", "description": "B"}],
}
ANSWERS = {"choice": "Terrain", "custom": "卫星与地形"}
MODES = (*ANSWERS, "allow", "deny")


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def drive(case, mode, hub):
    """Test-only Claude command hook. No production configuration references it."""
    data = json.load(sys.stdin)
    event = data["hook_event_name"]
    check(Path.cwd().resolve() == case == Path(data["cwd"]).resolve(), "Wrong test cwd")
    check((case / "test-case").read_text() == mode, "Mismatched test case")
    if event == "Stop":
        op = None
    elif mode in ANSWERS:
        check(event == "PreToolUse" and data["tool_name"] == "AskUserQuestion"
              and data["tool_input"] == {"questions": [QUESTION]}, "Wrong question")
        op = {"op": "send", "text": ANSWERS[mode]}
    else:
        # Never allow a command, arbitrary path or non-fixture edit in this driver.
        target = case / "test-layer.txt"
        check(mode in ("allow", "deny") and not target.exists() and not target.is_symlink()
              and event == "PermissionRequest" and data["tool_name"] == "Write"
              and data["tool_input"] == {"file_path": str(target), "content": "layer-fixture"},
              "Wrong fixture operation")
        op = {"op": "approve", "allow": mode == "allow"}

    child = subprocess.Popen([hub, "--hook-stdio"], text=True, encoding="utf-8",
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    timer = threading.Timer(9, child.kill)
    timer.start()

    def send(obj):
        child.stdin.write(json.dumps(obj) + "\n")
        child.stdin.flush()

    try:
        send(data)
        sent = False
        while True:
            send({"op": "snapshot"})
            response = json.loads(child.stdout.readline())
            if "hookResponse" in response:
                result = response["hookResponse"]
                check((sent and result) if op else result == {}, "Missing hook response")
                (case / event).write_text("pass")
                print(json.dumps(result))
                break
            check(response["ok"], "Action failed")
            for row in response.get("sessions", []):
                if not op or sent or row["status"] not in ("question", "approval"):
                    continue
                check(row["sourceId"] == "claude:" + data["session_id"], "Wrong session")
                if mode in ANSWERS:
                    check(row["options"] == ["Terrain", "Vector"] and row["canText"],
                          "Question lost choices or custom input")
                else:
                    check(str(target) in row["detail"] and "layer-fixture" in row["detail"],
                          "Incomplete approval details")
                send(dict(op, id=row["id"], request=row["request"]))
                sent = True
            time.sleep(0.01)
    finally:
        child.stdin.close()
        child.wait()
        timer.cancel()


class Provider(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        if not self.path.startswith("/v1/messages") or not 0 < length <= 8 * 1024 * 1024:
            self.send_error(404)
            return
        body = json.loads(self.rfile.read(length))
        messages = body.get("messages", [])
        stream = body.get("stream", False)
        mode = self.server.mode
        tool = "AskUserQuestion" if mode in ANSWERS else "Write"
        if len(messages) == 1 and tool in {t["name"] for t in body.get("tools", [])}:
            params = ({"questions": [QUESTION]} if mode in ANSWERS else
                      {"file_path": str(self.server.case / "test-layer.txt"), "content": "layer-fixture"})
            block = dict(type="tool_use", name=tool, id="toolu_01Layer", input=params)
            begin = dict(block, input={})
            change = dict(type="input_json_delta", partial_json=json.dumps(params))
            reason = "tool_use"
        else:
            if len(messages) > 1:
                blocks = messages[-1].get("content", [])
                self.server.results.extend(b for b in blocks if isinstance(b, dict)
                                           and b.get("tool_use_id") == "toolu_01Layer")
            block = dict(type="text", text="complete")
            begin = dict(block, text="")
            change = dict(type="text_delta", text="complete")
            reason = "end_turn"
        msg = dict(id="msg_" + uuid.uuid4().hex, type="message", role="assistant",
                   content=[], model=body["model"], stop_reason=None, stop_sequence=None,
                   usage=dict(input_tokens=4, output_tokens=1, cache_creation_input_tokens=0,
                              cache_read_input_tokens=0))
        if stream:
            events = [
                dict(type="message_start", message=msg),
                dict(type="content_block_start", index=0, content_block=begin),
                dict(type="content_block_delta", index=0, delta=change),
                dict(type="content_block_stop", index=0),
                dict(type="message_delta", delta=dict(stop_reason=reason, stop_sequence=None),
                     usage=dict(output_tokens=10)),
                dict(type="message_stop"),
            ]
            raw = "".join(f"event: {e['type']}\ndata: {json.dumps(e)}\n\n" for e in events)
        else:
            raw = json.dumps(dict(msg, content=[block], stop_reason=reason))
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream" if stream else "application/json")
        self.send_header("Content-Length", str(len(raw.encode())))
        self.end_headers()
        self.wfile.write(raw.encode())


def run_case(hub, cli, case, mode, server):
    server.case, server.mode, server.results = case, mode, []
    home = case / "home"
    home.mkdir(parents=True)
    (case / "test-case").write_text(mode)
    config = json.loads((ROOT / "examples/claude-hooks.json").read_text(encoding="utf-8"))
    for section in config["hooks"].values():
        for rule in section:
            for hook in rule["hooks"]:
                check(hook["args"] == ["hook", "claude"], "Unexpected hook command")
                hook.update(command=sys.executable,
                            args=[str(Path(__file__).resolve()), "--driver", str(case), mode, hub])
    config["permissions"] = {"ask": ["Write"]}
    settings = case / "settings.json"
    settings.write_text(json.dumps(config))
    env = {
        "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8", "HOME": str(home),
        "CLAUDE_CONFIG_DIR": str(home / ".claude"),
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", "DISABLE_AUTOUPDATER": "1",
        "ANTHROPIC_API_KEY": "local-fixture-only",
        "ANTHROPIC_BASE_URL": f"http://127.0.0.1:{server.server_port}",
        "HTTP_PROXY": "http://127.0.0.1:1", "HTTPS_PROXY": "http://127.0.0.1:1",
        "NO_PROXY": "127.0.0.1,localhost",
    }
    args = [cli, "--settings", str(settings), "--strict-mcp-config",
            "--model", "claude-sonnet-4-6", "--no-session-persistence", "--output-format", "json"]
    if mode in ANSWERS:
        # Print mode only offers AskUserQuestion when there is a permission host.
        args.extend(["--permission-prompt-tool", "stdio"])
    proc = subprocess.run(args + ["-p", "check the map layer"], env=env, cwd=case, timeout=25,
                          capture_output=True)
    check(proc.returncode == 0 and len(server.results) == 1,
          f"{mode}: expected a single tool result, CLI exit {proc.returncode}")
    check((case / "Stop").exists(), "Missing Stop event")
    event = "PreToolUse" if mode in ANSWERS else "PermissionRequest"
    check((case / event).exists(), f"Missing {event} event")
    result = server.results[0]
    target = case / "test-layer.txt"
    if mode in ANSWERS:
        check(not result.get("is_error") and ANSWERS[mode] in result["content"], "Lost answer")
    elif mode == "allow":
        check(not result.get("is_error") and target.read_text() == "layer-fixture", "Write failed")
    else:
        check(result.get("is_error") and "AgentHub" in result["content"]
              and not target.exists(), "Denial did not reach Claude")
    print(f"PASS {mode}: {event}, matching tool result, Stop")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hub", default="target/debug/agenthub")
    parser.add_argument("--claude", default="claude")
    args = parser.parse_args()
    hub = str(Path(args.hub).resolve(strict=True))
    cli = shutil.which(args.claude)
    check(cli and sys.platform.startswith("linux"), "Use Linux and a native Claude Code executable")
    with tempfile.TemporaryDirectory(prefix="hub-fixture-") as folder, \
            http.server.ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            for mode in MODES:
                run_case(hub, str(Path(cli).resolve()), Path(folder).resolve() / mode, mode, server)
        finally:
            server.shutdown()


if __name__ == "__main__":
    if len(sys.argv) == 5 and sys.argv[1] == "--driver":
        drive(Path(sys.argv[2]), sys.argv[3], sys.argv[4])
    else:
        main()
