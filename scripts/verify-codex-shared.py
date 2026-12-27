#!/usr/bin/env python3
"""Optional real Codex app-server interoperability check. No login or remote model.

python scripts/verify-codex-shared.py --hub /path/to/agenthub --codex /path/to/codex
Add --async-notice to test a CLI whose model catalog supports asynchronous input.
"""
import argparse
import base64
import http.server
import json
import os
from pathlib import Path
import runpy
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

# Reuse the stdio driver with bounded reads from the managed Codex tests.
Peer = runpy.run_path(str(Path(__file__).with_name("verify-codex.py")))["Peer"]
MARKER = "agenthub-local-fixture-721"
ITEM = "call_local_721"
OPTIONS = ["replyA", "replyB"]


class Fixture(http.server.BaseHTTPRequestHandler):
    """One synthetic question. The only endpoint is 127.0.0.1."""
    def log_message(self, *_args):
        pass

    def do_POST(self):
        n = int(self.headers["Content-Length"])
        assert 0 < n < 8 * 1024 * 1024
        request = json.loads(self.rfile.read(n))
        assert MARKER in json.dumps(request["input"])
        results = [i for i in request["input"] if i["type"] == "function_call_output"]
        s = self.server
        if not results:
            assert not s.events
            s.events.append("asked")
            if s.notice:
                tool = "request_user_input_async"
                field = dict(title="Local question", options=OPTIONS)
            else:
                tool = "request_user_input"
                field = dict(header="Scope", id="scope", question="Local question",
                             options=[dict(label=v, description=v) for v in OPTIONS])
            item = dict(type="function_call", name=tool, call_id=ITEM,
                        arguments=json.dumps(dict(questions=[field])))
        else:
            assert len(results) == 1 and results[0]["call_id"] == ITEM
            value = json.loads(results[0]["output"])
            if s.notice:
                assert value == {"accepted": True}
                s.events.append("accepted")
                assert s.release.wait(22)
            else:
                assert value == {"answers": {"scope": {"answers": ["replyB"]}}}
                s.events.append("answered")
            item = dict(type="message", id="msg_local", role="assistant", status="completed",
                        content=[dict(type="output_text", text="complete")])
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        rid = "resp_local_" + str(len(s.events))
        for event in [
            dict(type="response.created", response=dict(id=rid)),
            dict(type="response.output_item.done", item=item),
            dict(type="response.completed", response=dict(id=rid, status="completed", output=[item],
                 usage=dict(input_tokens=8, output_tokens=4, total_tokens=12))),
        ]:
            self.wfile.write(("event: " + event["type"] + "\ndata: " + json.dumps(event) + "\n\n").encode())
            self.wfile.flush()


def local_client(path):
    # The peer is a test client, independent of the Rust WebSocket implementation.
    sock = socket.socket(1 if os.name == "nt" else socket.AF_UNIX, socket.SOCK_STREAM)
    if os.name == "nt":
        import ctypes
        ws = ctypes.WinDLL("ws2_32")
        raw = str(path).encode("utf-8")
        assert len(raw) < 108
        address = struct.pack("H108s", 1, raw)
        if ws.connect(ctypes.c_size_t(sock.fileno()), address, len(address)):
            raise ctypes.WinError(ws.WSAGetLastError())
    else:
        sock.connect(str(path))
    sock.settimeout(12)
    nonce = base64.b64encode(os.urandom(16))
    sock.sendall(b"GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                 b"Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: " + nonce + b"\r\n\r\n")
    return sock


class Original:
    def __init__(self, sock, reader):
        self.sock, self.reader = sock, reader
        assert b" 101 " in reader.readline()
        while reader.readline().strip():
            pass

    def send(self, obj):
        raw = json.dumps(obj).encode()
        prefix = bytes([len(raw) | 128]) if len(raw) < 126 else b"\xfe" + struct.pack(">H", len(raw))
        mask = os.urandom(4)
        self.sock.sendall(b"\x81" + prefix + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(raw)))

    def until(self, predicate):
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            first, size = self.reader.read(2)
            assert first == 129 and size < 128
            if size >= 126:
                size = int.from_bytes(self.reader.read(2 if size == 126 else 8), "big")
            assert size <= 2 * 1024 * 1024
            msg = json.loads(self.reader.read(size))
            assert "error" not in msg and msg.get("method") != "error", "Synthetic Codex request failed"
            if predicate(msg):
                return msg
            assert msg.get("method") != "turn/completed", "Turn ended before expected event"
        raise TimeoutError("Missing app-server event")

    def rpc(self, key, method, params):
        self.send(dict(id=key, method=method, params=params))
        return self.until(lambda m: m.get("id") == key and "method" not in m)["result"]


def isolated_env(root, server):
    env = {k: os.environ[k] for k in ("PATH", "SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT",
                                       "SystemDrive", "PROGRAMFILES") if k in os.environ}
    for k in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "TMPDIR", "CODEX_HOME"):
        env[k] = str(root)
    env.update(AGENTHUB_CODEX=str(root / "missing.exe"), HTTP_PROXY="http://127.0.0.1:1",
               HTTPS_PROXY="http://127.0.0.1:1", NO_PROXY="127.0.0.1,localhost",
               OPENAI_BASE_URL="http://127.0.0.1:1/v1")
    custom = ""
    if server.notice:
        catalog = root / "catalog.json"
        model = dict(slug="sample", display_name="Sample", base_instructions="Local synthetic test",
                     supported_reasoning_levels=[], shell_type="disabled", visibility="list",
                     supported_in_api=True, priority=1, support_verbosity=False, input_modalities=["text"],
                     truncation_policy=dict(mode="tokens", limit=2048),
                     experimental_supported_tools=["request_user_input_async"])
        catalog.write_text(json.dumps(dict(models=[model])), encoding="utf-8")
        custom = f'model_catalog_json = {json.dumps(catalog.as_posix())}\nexperimental_request_user_input_enabled = true'
    (root / "config.toml").write_text(f'''cli_auth_credentials_store = "file"
check_for_update_on_startup = false
model = "sample"
model_provider = "localtest"
project_doc_max_bytes = 0
{custom}
[model_providers.localtest]
name = "Synthetic model"
base_url = "http://127.0.0.1:{server.server_port}/v1"
wire_api = "responses"
request_max_retries = 0
stream_max_retries = 0
[features]
plugins = false
default_mode_request_user_input = true
skip_host_skill_discovery = true
[analytics]
enabled = false
''', encoding="utf-8")
    return env


def check(hub_exe, client, server, env, workspace):
    client.rpc(1, "initialize", dict(clientInfo=dict(name="agenthub_fixture", version="0.1.0"),
                                     capabilities=dict(experimentalApi=True, requiredHumanApproval=True)))
    client.send({"method": "initialized"})
    meta = client.rpc(2, "thread/start", dict(cwd=str(workspace), sandbox="read-only", environments=[],
                       modelProvider="localtest", model="sample", ephemeral=False, approvalPolicy="on-request"))["thread"]
    assert meta["modelProvider"] == "localtest"
    sid = meta["id"]
    turn = client.rpc(3, "turn/start", dict(threadId=sid, input=[
        dict(type="text", text=MARKER, text_elements=[])]))["turn"]["id"]
    if server.notice:
        event = client.until(lambda m: m.get("method") == "item/completed" and m["params"]["item"]["id"] == ITEM)
        item = event["params"]["item"]
        assert item["type"] == "agentMessage" and item["delivery"] == "async"
        assert item["questions"] == [dict(title="Local question", options=OPTIONS)]
        assert "id" not in event
    else:
        event = client.until(lambda m: m.get("method") == "item/tool/requestUserInput")
        assert event["params"]["itemId"] == ITEM and event["id"] is not None
    assert event["params"]["threadId"] == sid and event["params"]["turnId"] == turn

    # Deliberately connect late so a live answer requires the genuine server replay.
    with Peer([str(hub_exe), "--stdio"], env, workspace) as hub:
        hub.hub("watch", enabled=True)
        deadline = time.monotonic() + 12
        while time.monotonic() < deadline:
            state = hub.hub("snapshot")
            rows = state["sessions"]
            if state["desktop"]["codexLive"] == "connected" and len(rows) == 1:
                row = rows[0]
                assert row["sourceId"] == "codex:" + sid and row["turnId"] == turn
                if server.notice and row.get("inputSignal") and row.get("nativePending"):
                    break
                # The observed read-only card can arrive before the RPC replay.
                if (not server.notice and row.get("liveHook") and row["status"] == "question"
                        and row.get("options") == OPTIONS and row.get("request")):
                    break
            time.sleep(.05)
        else:
            raise TimeoutError("No matching question in isolated AgentHub")
        if server.notice:
            assert row["status"] == "question" and row["readonly"] and not row["canReply"]
            assert not row.get("liveHook") and not row.get("request") and not row.get("canText")
            if sys.platform in ("win32", "darwin"):
                assert row["canOpen"] and row["nativeKey"] == "codex:" + sid
            assert all(part in row.get("questionPreview", "") for part in ("Local question", *OPTIONS))
            assert "pendingInputs" not in row
            history = hub.timeline(row)
            preview = row.get("lastAssistant", "")
            messages = [preview, *(text for role, text in history if role == "assistant")]
            assert any(all(part in text for part in ("Local question", *OPTIONS)) for text in messages), \
                "The question and both options must be visible"
            visible = json.dumps([row, history])
            for token in (ITEM, "request_user_input_async", "function_call", "arguments", "accepted", '"questions"'):
                assert token not in visible, "Unexpected tool metadata in the question or transcript"
            server.release.set()
        else:
            assert not row["readonly"] and not row.get("nativePending")
            action = dict(id=row["id"], request=row["request"], text="replyB")
            hub.hub("send", **action)
            hub.hub("send", ok=False, **action)
            resolved = client.until(lambda m: m.get("method") == "serverRequest/resolved")["params"]
            assert resolved["threadId"] == sid and resolved["requestId"] == event["id"]
        done = client.until(lambda m: m.get("method") == "turn/completed")["params"]["turn"]
        assert done["id"] == turn and done["status"] == "completed"
        assert server.events == ["asked", "accepted" if server.notice else "answered"]
        hub.hub("watch", enabled=False)
        hub.hub("shutdown")


def run(hub, codex, notice):
    with tempfile.TemporaryDirectory(prefix="ah-cx-", dir="/tmp" if os.name == "posix" else None) as tmp, \
            http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        root = Path(tmp).resolve()
        workspace = root / "project"
        workspace.mkdir()
        server.notice, server.events, server.release = notice, [], threading.Event()
        env = isolated_env(root, server)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with subprocess.Popen([codex, "app-server", "--listen", "unix://"], cwd=workspace, env=env,
                              stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                              creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)) as cli:
            try:
                path = root / "app-server-control" / "app-server-control.sock"
                deadline = time.monotonic() + 10
                while not path.exists() and cli.poll() is None and time.monotonic() < deadline:
                    time.sleep(.05)
                assert path.exists(), "No default control socket in the temporary Codex home"
                with local_client(path) as sock, sock.makefile("rb") as reader:
                    check(hub, Original(sock, reader), server, env, workspace)
            finally:
                server.release.set()
                if cli.poll() is None:
                    cli.terminate()
                    try:
                        cli.wait(timeout=4)
                    except subprocess.TimeoutExpired:
                        cli.kill()
                server.shutdown()
    print("PASS real Codex app-server and loopback fixture, " +
          ("asynchronous message stayed read-only." if notice else "original request replayed and answered once."))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions must be enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hub", required=True, type=Path)
    parser.add_argument("--codex", required=True, type=Path)
    parser.add_argument("--async-notice", action="store_true")
    args = parser.parse_args()
    hub, codex = args.hub.resolve(strict=True), args.codex.resolve(strict=True)
    if os.name == "nt":
        assert codex.suffix.lower() == ".exe", "Use the actual codex.exe binary"
    run(hub, codex, False)
    if args.async_notice:
        run(hub, codex, True)
