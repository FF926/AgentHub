#!/usr/bin/env python3
"""Isolated Antigravity PreToolUse and MCP stdio contract tests.

The host input is simulated. The AgentHub processes, protocol, config, IPC,
cancellation and GUI-bound request state are real. No installed client used.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from threading import Timer


def verify(exe, root, config_only):
    env = {k: os.environ[k] for k in ('SYSTEMROOT', 'WINDIR', 'SYSTEMDRIVE', 'COMSPEC',
                                     'PATHEXT') if k in os.environ}
    env.update({k: str(root) for k in ('PATH', 'HOME', 'USERPROFILE', 'APPDATA', 'LOCALAPPDATA',
                                       'TMPDIR', 'TMP', 'TEMP')})
    cfg = root / '.gemini' / 'config'
    cfg.mkdir(parents=True)
    hooks = cfg / 'hooks.json'
    mcp = cfg / 'mcp_config.json'
    other_hook = {'other': {'enabled': False}}
    other_tools = {'mcpServers': {'unrelated': {'command': 'dummy'}}}
    hooks.write_text(json.dumps(other_hook), encoding='utf8')
    mcp.write_text(json.dumps(other_tools), encoding='utf8')
    sid = 'ec33ebf9-0cba-4100-8142-c61503f6c587'
    with ExitStack() as stack:
        def start(args, extra=None):
            proc = stack.enter_context(subprocess.Popen(
                args, cwd=root, env=dict(env, **(extra or {})), stdin=subprocess.PIPE,
                stdout=subprocess.PIPE, text=True, encoding='utf8'))
            timer = Timer(60, proc.kill)
            timer.daemon = True
            timer.start()
            stack.callback(timer.cancel)
            stack.callback(lambda: proc.kill() if proc.poll() is None else None)
            return proc

        def submit(proc, packet):
            proc.stdin.write(json.dumps(packet) + '\n')
            proc.stdin.flush()

        def receive(proc):
            data = proc.stdout.readline()
            assert data and 'PRIVATE' not in data
            return json.loads(data)

        hub = start([exe, '--stdio'])

        def call(op, ok=True, **fields):
            submit(hub, dict(op=op, **fields))
            reply = receive(hub)
            assert reply['ok'] == ok, (op, reply.get('error'))
            return reply

        def wait(predicate):
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                rows = call('snapshot')['sessions']
                if result := predicate(rows):
                    return result
                time.sleep(0.04)
            raise AssertionError('Timed out waiting for hook or tool state')

        def select(summary):
            return wait(lambda rows: next((r for r in rows if r['summary'] == summary), None))

        def answer(row, op, ok=True, **fields):
            call(op, ok, id=row['id'], request=row['request'], **fields)

        call('desktopSetup', action='installAgyReview')
        call('desktopSetup', action='installAgyReview')
        assert len(list(cfg.glob('*.bak'))) == 2
        h = json.loads(hooks.read_bytes())['agenthub-review']['PreToolUse'][0]
        assert 'run_command' in h['matcher'] and 'ask_question' in h['matcher']
        assert h['hooks'][0]['command'].endswith(' hook antigravity-review')
        server = json.loads(mcp.read_bytes())['mcpServers']['agenthub']
        assert server['args'] == ['--ask-mcp'] and server['tools']['agenthub_ask']['eager']
        client = start([server['command'], *server['args']], server['env'])

        def rpc(method, number=None, **params):
            packet = dict(jsonrpc='2.0', method=method, params=params)
            if number is not None:
                packet['id'] = number
            submit(client, packet)

        def tool(n, prompt, **fields):
            rpc('tools/call', n, name='agenthub_ask', arguments=dict(question=prompt, **fields))

        def reply(n):
            data = receive(client)
            assert data['id'] == n and not data['result']['isError']
            return json.loads(data['result']['content'][0]['text'])

        rpc('initialize', 1, protocolVersion='2025-11-25', capabilities={},
            clientInfo={'name': 'fixture', 'version': '1'})
        assert receive(client)['result']['protocolVersion'] == '2025-11-25'
        rpc('notifications/initialized')
        rpc('tools/list', 2)
        assert receive(client)['result']['tools'][0]['name'] == 'agenthub_ask'
        tool(3, '输入密码')
        assert receive(client)['error']['code'] == -32602
        tool(4, '伪造路由', sessionId='other')
        assert receive(client)['error']['code'] == -32602
        if not config_only:
            def event(name, i, child=False):
                hook = start([exe, 'hook', 'antigravity-review'])
                submit(hook, dict(hookEventName='PreToolUse', conversationId=sid,
                                  rootConversationId='other' if child else sid,
                                  lastUserInput='PRIVATE', transcriptPath='PRIVATE',
                                  cwd=str(root), toolCall=dict(name=name, id='tool_' + str(i),
                                  args=dict(CommandLine='npm test', WaitMsBeforeAsync=5000))))
                hook.stdin.close()
                return hook

            call('watch', enabled=True)
            assert receive(event('run_command', 0, True)) in [{}, {'decision': 'allow'}]
            assert receive(event('ask_question', 1)) == {'decision': 'allow'}
            for i, choice in enumerate([True, False, None], 2):
                process = event('run_command', i)
                row = wait(lambda rows: next((r for r in rows if r['status'] == 'approval'), None))
                assert row['sourceId'] == 'antigravity:' + sid and 'npm test' in row['detail']
                assert 'npm test' in row['approvalTarget'] and row['canReturn'] and not row.get('canSkip')
                assert 0 < row['deadlineMs'] - time.time() * 1000 <= 76000
                answer(row, 'skip', False)
                target = dict(id=row['id'], request='not-current', allow=True)
                call('approve', False, **target)
                if choice is None:
                    answer(row, 'returnNative')
                    answer(row, 'returnNative', False)
                    assert receive(process) == {'decision': 'allow'}
                else:
                    answer(row, 'approve', allow=choice)
                    assert receive(process)['decision'] == ('auto_approve' if choice else 'deny')
                answer(row, 'approve', False, allow=True)
                assert receive(event('run_command', i)) == {'decision': 'allow'}
            tool('a', '选择底图', header='底图', options=[
                dict(label='影像', description='卫星影像'), dict(label='矢量')])
            tool('b', '日期范围')
            a = select('选择底图')
            b = select('日期范围')
            assert a['optionDescriptions'][0] == '卫星影像'
            assert 0 < a['deadlineMs'] - time.time() * 1000 <= 76000
            assert a['canSkip'] and not a.get('canReturn')
            answer(a, 'returnNative', False)
            assert a['id'] != b['id'] and a['request'] != b['request']
            call('send', False, id=b['id'], request=a['request'], text='矢量')
            answer(b, 'send', text='**12月**\n第二周')
            assert reply('b') == {'status': 'answered', 'answer': '**12月**\n第二周'}
            answer(a, 'send', text='矢量')
            assert reply('a') == {'status': 'answered', 'answer': '矢量'}
            answer(a, 'send', False, text='影像')
            tool(9, '是否继续')
            answer(select('是否继续'), 'skip')
            assert reply(9) == {'status': 'skipped'}
            tool(10, '取消此题')
            old = select('取消此题')
            rpc('notifications/cancelled', requestId=10)
            rpc('ping', 11)
            assert receive(client)['id'] == 11
            wait(lambda rows: not any(r['id'] == old['id'] for r in rows))
            answer(old, 'send', False, text='不应投递')
            tool(12, '关闭观察')
            select('关闭观察')
            call('watch', enabled=False)
            assert receive(client)['result']['isError']
        client.stdin.close()
        assert client.wait(timeout=8) == 0
        call('desktopSetup', action='removeAgyReview')
        assert json.loads(mcp.read_bytes()) == other_tools
        assert json.loads(hooks.read_bytes()) == other_hook
        call('shutdown')
        assert hub.wait(timeout=8) == 0


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--hub', type=Path, required=True)
    parser.add_argument('--config-only', action='store_true')
    args = parser.parse_args()
    binary = args.hub.resolve()
    if os.name == 'nt' and not binary.suffix:
        binary = binary.with_suffix('.exe')
    with tempfile.TemporaryDirectory(prefix='ah-ask-', dir='/tmp' if sys.platform == 'darwin' else None) as tmp:
        verify(binary, Path(tmp), args.config_only)
    print('PASS Antigravity opt-in settings and MCP stdio.' if args.config_only else
          'PASS Antigravity isolated PreToolUse, exact MCP RPC answers, concurrent choices, skip, cancellation and revocation.')
