#!/usr/bin/env python3
"""Offline account-window smoke test on Unix. No tokens, model prompts or external APIs."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time


def run_cli():
    name = Path(sys.argv[0]).name
    if name == 'codex':
        assert sys.argv[1:] == ['app-server']
        init = json.loads(input())
        assert init['method'] == 'initialize'
        print(json.dumps(dict(id=init['id'], result={})), flush=True)
        assert json.loads(input())['method'] == 'initialized'
        query = json.loads(input())
        assert query['method'] == 'account/rateLimits/read'
        result = dict(rateLimitsByLimitId=dict(codex=dict(
            primary=dict(windowDurationMins=300, usedPercent=11),
            secondary=dict(windowDurationMins=10080, usedPercent=22))))
        return dict(id=query['id'], result=result)
    if name == 'claude':
        assert '--safe-mode' in sys.argv and '--strict-mcp-config' in sys.argv
        query = json.loads(input())
        assert query['request']['subtype'] == 'get_usage'
        response = dict(rate_limits_available=True, rate_limits=dict(
            five_hour=dict(utilization=37), seven_day=dict(utilization=8)))
        return dict(type='control_response', response=dict(
            request_id=query['request_id'], subtype='success', response=response))
    if name == 'agy':
        if sys.argv[1:] == ['--version']:
            print('1.5.22')
            raise SystemExit(0)
        assert sys.argv[1:] == ['usage', '--json']
        (Path.home() / 'usage-ran').touch()
        groups = [dict(name='Gemini Models', buckets=[
            dict(id='gemini-carbon-5h', remaining_fraction=.83),
            dict(id='gemini-carbon-weekly', remaining_fraction=.79),
            dict(id='gemini-argon-weekly', remaining_fraction=.47)]),
            dict(name='Claude and GPT models', buckets=[dict(id='3p-5h', remaining_fraction=.24)])]
        return dict(status='SUCCESS', num_turns=0, command=dict(name='usage', data=dict(groups=groups)))
    raise AssertionError('unknown fixture')


def verify(hub):
    with tempfile.TemporaryDirectory(prefix='agenthub-usage-') as tmp:
        root = Path(tmp)
        for name in ('codex', 'claude', 'agy'):
            target = root / name
            target.write_text('#!' + sys.executable + '\n' + Path(__file__).read_text(encoding='utf8'),
                              encoding='utf8')
            target.chmod(0o700)
        cache = root / '.config/magpie/quotas.json'
        cache.parent.mkdir(parents=True)
        cache.write_text(json.dumps({'zcode/ZCode': dict(
            at=time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()),
            quota=dict(provider='zcode', windows=[
                dict(name='5 hours', used=26), dict(name='MCP · Month', used=60, aside=True),
                dict(name='Weekly', used=81)]))}), encoding='utf8')
        env = dict(HOME=tmp, PATH=tmp, AGENTHUB_CODEX=str(root / 'codex'),
                   AGENTHUB_CLAUDE=str(root / 'claude'), AGENTHUB_AGY=str(root / 'agy'))
        status = dict(email='private@example.invalid', quota={
            'gemini-5h':dict(remaining_fraction=.38), 'gemini-weekly':dict(remaining_fraction=.61)})
        subprocess.run([str(hub.resolve()), '--antigravity-statusline'], input=json.dumps(status),
                       text=True, capture_output=True, timeout=5, cwd=tmp, env=env, check=True)
        report = (root / '.agenthub/antigravity-quota.json').read_text(encoding='utf8')
        assert 'private@example.invalid' not in report
        with subprocess.Popen([str(hub.resolve()), '--stdio'], text=True, encoding='utf8',
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, cwd=tmp, env=env) as child:
            timer = threading.Timer(16, child.kill)
            timer.start()

            def call(op, **kwargs):
                child.stdin.write(json.dumps(dict(op=op, **kwargs)) + '\n')
                child.stdin.flush()
                result = json.loads(child.stdout.readline())
                assert result['ok'], result
                return result

            try:
                call('init')
                call('watch', enabled=True)
                for _ in range(90):
                    snapshot = call('snapshot')
                    if not snapshot['refreshing']:
                        break
                    time.sleep(.1)
                got = {a['agent']: (a['quota'], a['weekly']) for a in snapshot['providers']}
                assert not snapshot['refreshing']
                assert got['Antigravity'] == (38, 61), got
                assert not (root / 'usage-ran').exists(), 'background called a live quota endpoint'
                assert got['ZCode'] == (74, 19), got
                call('refresh')
                for _ in range(90):
                    snapshot = call('snapshot')
                    if not snapshot['refreshing']:
                        break
                    time.sleep(.1)
                assert not snapshot['refreshing']
                assert not snapshot['sessions'], 'usage must not create model turns'
                got = {a['agent']: (a['quota'], a['weekly']) for a in snapshot['providers']}
                assert got['Codex'] == (89, 78) and got['Claude Code'] == (63, 92), got
                assert got['Antigravity'] == (83, 79) and got['ZCode'] == (74, 19), got
                items = {a['agent']: a for a in snapshot['providers']}
                assert 'Argon' in items['Antigravity']['usageDetail']
                assert 'Magpie' in items['ZCode']['source']
                assert (root / 'usage-ran').is_file()
                print('PASS (synthetic CLI responses)', got)
            finally:
                if child.poll() is None:
                    call('shutdown')
                timer.cancel()


if __name__ == '__main__':
    if Path(sys.argv[0]).name in ('codex', 'claude', 'agy'):
        print(json.dumps(run_cli()), flush=True)
    else:
        parser = argparse.ArgumentParser()
        parser.add_argument('--hub', type=Path, required=True)
        verify(parser.parse_args().hub)
