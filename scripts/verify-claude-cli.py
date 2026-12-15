#!/usr/bin/env python3
"""Integration test using the installed Claude binary, isolated HOME and local Messages server."""
import argparse
import http.server
import importlib.util
import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import time

sys.dont_write_bytecode = True
module = importlib.util.spec_from_file_location("hook_fixture", Path(__file__).with_name("verify-claude.py"))
fixture = importlib.util.module_from_spec(module)
module.loader.exec_module(fixture)
check = fixture.check


class Provider(fixture.Provider):
    def do_POST(self):
        raw = self.rfile.read(int(self.headers.get("Content-Length", "0")))
        self.rfile = io.BytesIO(raw)
        self.server.requests.append(json.loads(raw))
        super().do_POST()


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--hub", default="target/debug/agenthub")
    args.add_argument("--claude", default="claude")
    opts = args.parse_args()
    hub = Path(opts.hub).resolve(strict=True)
    cli = shutil.which(opts.claude)
    check(cli and sys.platform.startswith("linux"), "Expected Linux with a native Claude executable")
    with tempfile.TemporaryDirectory(prefix="agenthub-cc-") as tmp, \
            http.server.ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
        server.mode = "custom"
        server.requests, server.results = [], []
        server.case = Path(tmp) / "map project"
        server.case.mkdir()
        server.home = Path(tmp) / "home"
        server.home.mkdir()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        env = {
            "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8", "HOME": str(server.home),
            "CLAUDE_CONFIG_DIR": str(server.home / ".claude"),
            "AGENTHUB_CLAUDE": str(Path(cli).resolve()),
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", "DISABLE_AUTOUPDATER": "1",
            "ANTHROPIC_API_KEY": "local-fixture-only", "ANTHROPIC_MODEL": "claude-sonnet-4-6",
            "ANTHROPIC_BASE_URL": f"http://127.0.0.1:{server.server_port}",
            "HTTP_PROXY": "http://127.0.0.1:1", "HTTPS_PROXY": "http://127.0.0.1:1",
            "NO_PROXY": "127.0.0.1,localhost",
        }
        proc = subprocess.Popen([hub, "--stdio"], text=True, encoding="utf-8", env=env,
                                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        timer = threading.Timer(40, proc.kill)
        timer.start()

        def op(kind, **params):
            proc.stdin.write(json.dumps(dict(op=kind, **params)) + "\n")
            proc.stdin.flush()
            return json.loads(proc.stdout.readline())

        def wait(status):
            end = time.monotonic() + 14
            last = None
            while time.monotonic() < end:
                for row in op("snapshot")["sessions"]:
                    if row["agent"] != "Claude Code":
                        continue
                    check(row["status"] != "error", f"Unexpected CLI error: {row['summary']}")
                    if row["status"] == status:
                        return row
                    last = row["status"]
                time.sleep(0.04)
            raise RuntimeError(f"Expected {status}, last was {last}")

        def answer(row, text):
            return op("send", id=row["id"], request=row["request"], text=text)["ok"]

        def timeline(record):
            key = record["id"]
            check(op("history", id=key, limit=32)["ok"], "Could not open Claude conversation")
            end = time.monotonic() + 10
            while time.monotonic() < end:
                for row in op("snapshot")["sessions"]:
                    if row["id"] == key and "history" in row and not row["historyLoading"]:
                        check(op("historyClose", id=key)["ok"], "Could not close Claude conversation")
                        return [(m["role"], m["text"]) for m in row["history"]]
                time.sleep(.04)
            raise TimeoutError("Claude transcript did not load")

        try:
            prompt = "请选择一个图层。"
            check(op("start", agent="Claude Code", cwd=str(server.case), text=prompt)["ok"], "Start failed")
            question = wait("question")
            check(question["options"] == ["Terrain", "Vector"] and question["canText"], "Options missing")
            check(answer(question, "卫星与地形"), "Chinese answer failed")
            check(not answer(question, "Vector"), "Duplicate accepted")
            first = wait("done")
            check(first["summary"] == "complete" and first["canReply"] and first["tokens"] == 28,
                  "Lost reply or wrong token delta")
            check(len(server.results) == 1 and "卫星与地形" in server.results[0]["content"], "Server lost answer")
            sid = first["sourceId"].removeprefix("claude:")
            check(len(sid) == 36 and first["sourceId"] == question["sourceId"], "Unexpected source ID")
            followup = "--resume latest\n继续解析 $(touch unsafe-marker)"
            check(answer(first, followup), "Follow-up not accepted")
            check(not answer(first, "ignored"), "Duplicate follow-up accepted")
            second = wait("done")
            check(second["tokens"] == 42 and second["sourceId"] == first["sourceId"], "Wrong session or tokens")
            check(not (server.case / "unsafe-marker").exists(), "Unexpected shell command")
            transcript = list(server.home.rglob(f"{sid}.jsonl"))
            check(len(transcript) == 1, "Expected exactly one saved conversation")
            history = json.dumps(server.requests[-1]["messages"], ensure_ascii=False)
            check(prompt in history and "继续解析" in history and "ignored" not in history,
                  "Provider did not see earlier and current turns")
            check(all(t["name"] in ("AskUserQuestion", "DeferredToolPlaceholder")
                      for r in server.requests for t in r.get("tools", [])), "Unexpected tool exposure")
            # Tool answers are shown while live, but never read from raw tool results.
            saved = [("user", prompt), ("assistant", "complete"), ("user", followup), ("assistant", "complete")]
            live = saved[:1] + [("assistant", "Which layer?"), ("user", "卫星与地形")] + saved[1:]
            check(timeline(second) == live, "Missing or duplicate live Claude message")
            revision = op("snapshot")["revision"]
            check(op("watch", enabled=True)["ok"], "Observer did not start")
            end = time.monotonic() + 10
            while op("snapshot")["revision"] <= revision + 1:
                check(time.monotonic() < end, "No observer publication after enabling local logs")
                time.sleep(.04)
            check(timeline(second) == live, "Lost a question or duplicated persisted Claude turns")
            # Simulate closing AgentHub, then discover the completed external
            # conversation using only Claude's own persisted JSONL and metadata.
            proc.stdin.close()
            proc.wait(timeout=8)
            timer.cancel()
            proc = subprocess.Popen([hub, "--stdio"], text=True, encoding="utf-8", env=env,
                                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            timer = threading.Timer(40, proc.kill)
            timer.start()
            check(op("watch", enabled=True)["ok"], "Observer did not start")
            external = wait("done")
            check(external["sourceId"] == first["sourceId"] and external["relay"] == "resume",
                  "Expected a resumable completed Claude transcript")
            check(timeline(external) == saved, "Missing chat or leaked tool data after restart")
            check(answer(external, "重启后继续"), "Could not answer from observed transcript")
            check(not answer(external, "ignored"), "Duplicate observer message accepted")
            third = wait("done")
            check(third["tokens"] == 56 and third["sourceId"] == first["sourceId"]
                  and third["canReply"] and third["summary"] == "complete"
                  and third["costUsd"] > 0, "Resumed row lost its source, response, spend or token usage")
            history = json.dumps(server.requests[-1]["messages"], ensure_ascii=False)
            check(prompt in history and "继续解析" in history and "重启后继续" in history
                  and "ignored" not in history, "Resuming from disk lost history")
            check(timeline(third) == saved + [("user", "重启后继续"), ("assistant", "complete")],
                  "Wrong merged transcript after resuming Claude")
            print("PASS Claude Code real CLI: Chinese question + answer, duplicate rejection, "
                  "same-session follow-up, merged chat, external resume after restart, 28→42→56 tokens, "
                  "no shell execution.")
        finally:
            proc.stdin.close()
            proc.wait(timeout=8)
            timer.cancel()
            server.shutdown()


if __name__ == "__main__":
    main()
