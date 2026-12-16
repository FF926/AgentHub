#!/usr/bin/env python3
"""Isolated Antigravity status-line to desktop test with a synthetic report."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time


def verify(hub, live):
    binary = str((hub.with_suffix('.exe') if os.name == 'nt' else hub).resolve(strict=True))
    with tempfile.TemporaryDirectory(prefix='ah-q-', dir=None if os.name == 'nt' else '/tmp') as tmp:
        root = Path(tmp).resolve()
        env = {k: os.environ[k] for k in ('SYSTEMROOT', 'WINDIR') if k in os.environ}
        for k in ('USERPROFILE', 'HOME', 'LOCALAPPDATA', 'APPDATA', 'TMPDIR', 'TEMP', 'TMP', 'PATH'):
            env[k] = str(root)
        for name in ('MAGPIE', 'CODEX', 'CLAUDE', 'AGY', 'ZCODE_ACP'):
            env['AGENTHUB_' + name] = str(root / 'missing' / name)
        report = root / ('AgentHub' if os.name == 'nt' else '.agenthub') / 'antigravity-quota.json'
        with subprocess.Popen([binary, '--stdio'], cwd=root, env=env, text=True, encoding='utf-8',
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
            timer = threading.Timer(20, child.kill)
            timer.start()

            def call(op, **kw):
                child.stdin.write(json.dumps(dict(op=op, **kw))+'\n')
                child.stdin.flush()
                r = json.loads(child.stdout.readline())
                assert r['ok'], r
                return r

            def emit(fraction):
                data = dict(email='private@example.invalid', transcript_path='/hidden/dialogue',
                            quota={'gemini-5h': dict(remaining_fraction=fraction),
                                   'gemini-weekly': dict(remaining_fraction=.76)})
                result = subprocess.run([binary, '--antigravity-statusline'], env=env, cwd=root,
                                        input=json.dumps(data), text=True, encoding='utf-8',
                                        capture_output=True, check=True, timeout=6)
                output = result.stdout + report.read_text(encoding='utf-8')
                assert 'private@' not in output and '/hidden/' not in output
                assert '76%' in result.stdout

            def values():
                s = call('snapshot')
                assert not s['sessions']
                a = next(row for row in s['providers'] if row['agent'] == 'Antigravity')
                return a['quota'], a['weekly']

            try:
                call('watch', enabled=True)
                assert values() == (-1, -1)
                emit(0)
                if not live:
                    call('refresh')
                for _ in range(125):
                    if values() == (0, 76):
                        break
                    time.sleep(.04)
                assert values() == (0, 76), values()
                call('watch', enabled=False)
                before = values()
                # The status-line process debounces multiple writes in one second.
                while time.time() < json.loads(report.read_text())['at'] + 1.05:
                    time.sleep(.05)
                emit(.97)
                assert values() == before
                call('shutdown')
                assert child.wait(timeout=4) == 0
            finally:
                timer.cancel()
                if child.poll() is None:
                    child.kill()
                    child.wait()
    print('PASS Antigravity status line, redaction, 0% and weekly, observation off, ' +
          ('authenticated IPC' if live else 'cached fallback'))


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--hub', type=Path, required=True)
    parser.add_argument('--live', action='store_true')
    args = parser.parse_args()
    verify(args.hub, args.live)
