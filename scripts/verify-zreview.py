"""Exercise the installed ZCode process and the actual desktop IPC in an isolated profile."""
import argparse
from contextlib import ExitStack
import json
import os
import sqlite3
from pathlib import Path
import subprocess
import sys
import tempfile
from threading import Timer
import time


def seed_clients(root):
    def lines(path, *rows):
        file = root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(''.join(json.dumps(r) + '\n' for r in rows), encoding='utf8')

    lines('.gemini/tmp/proj/chats/session-main.jsonl',
          dict(kind='main', sessionId='main'),
          dict(type='user', id='q', content='hello'),
          dict(type='gemini', id='a', content='answer', tokens={'total': 15}))
    lines('.pi/agent/sessions/proj/one.jsonl',
          dict(type='session', id='s', cwd=str(root)),
          dict(type='message', id='a', parentId=None, message=dict(role='user', content='hello')),
          dict(type='message', id='b', parentId='a', message=dict(role='assistant', stopReason='stop',
               content=[dict(type='thinking', text='PRIVATE'), dict(type='text', text='answer')])))
    lines('.cursor/projects/demo/agent-transcripts/same/same.jsonl',
          dict(role='user', message=dict(content=[dict(type='text', text='<user_query>hello</user_query>')])),
          dict(role='assistant', message=dict(content=[dict(type='text', text='answer')])),
          dict(type='turn_ended'))
    (root / '.hermes').mkdir()
    db = sqlite3.connect(root / '.hermes/state.db')
    try:
        db.execute('CREATE TABLE sessions(id TEXT PRIMARY KEY)')
        db.execute('CREATE TABLE messages(session_id TEXT,role TEXT,timestamp REAL,content TEXT)')
        db.execute("INSERT INTO sessions VALUES('s')")
        db.executemany("INSERT INTO messages VALUES('s',?,?,?)",
                       [('user', time.time()-1, 'hello'), ('assistant', time.time(), 'answer')])
        db.commit()
    finally:
        db.close()


def verify_clients(bin_path, root, request, start):
    for agent in ('Gemini CLI', 'Pi', 'Cursor', 'Hermes'):
        snap = request('snapshot')
        rows = [r for r in snap['sessions'] if r['agent'] == agent]
        assert len(rows) == 1 and rows[0]['lastUser'] == 'hello', (agent, len(rows))
        row = rows[0]
        assert row['readonly'] and not row.get('canReply') and 'PRIVATE' not in str(row), agent
        assert any(p['agent'] == agent and not p.get('canStart') for p in snap['providers']), agent
        request('send', False, id=row['id'], request=row.get('request', ''), text='must not send')
        request('history', id=row['id'])
        for _ in range(150):
            current = next(r for r in request('snapshot')['sessions'] if r['id'] == row['id'])
            if current.get('history'):
                break
            time.sleep(.02)
        assert [m['text'] for m in current.get('history', [])] == ['hello', 'answer'], agent
        request('historyClose', id=row['id'])
    key = 'hooks-traecli:client-48'
    seen = set()
    for kind, status in [('UserPromptSubmit', 'running'), ('PermissionRequest', 'question'), ('Stop', 'done')]:
        proc = start([bin_path, 'hook', 'traecli'])
        proc.stdin.write(json.dumps(dict(hook_event_name=kind, session_id='client-48', cwd=str(root),
                                         prompt='PRIVATE', tool_input=dict(command='PRIVATE'))))
        proc.stdin.close()
        assert json.loads(proc.stdout.readline()) == {} and proc.wait(timeout=4) == 0
        rows = [r for r in request('snapshot')['sessions'] if r.get('sourceId') == key]
        assert len(rows) == 1 and 'PRIVATE' not in str(rows), kind
        r = rows[0]
        seen.add(r['id'])
        assert r['status'] == status and r['readonly'] and not r.get('canReply'), (kind, r['status'])
    assert len(seen) == 1
    print('PASS local Gemini, Pi, Cursor and Hermes transcripts and read-only TRAE CLI hooks.')


def check(bin_path, root, offline):
    env = {k: os.environ[k] for k in ('SYSTEMROOT', 'WINDIR', 'SYSTEMDRIVE', 'COMSPEC', 'PATHEXT') if k in os.environ}
    env.update({k: str(root) for k in ('HOME', 'PATH', 'USERPROFILE', 'LOCALAPPDATA', 'APPDATA', 'TMPDIR', 'TEMP', 'TMP')})
    cfg = root / '.zcode/cli/config.json'
    cfg.parent.mkdir(parents=True)
    original = {'theme': 'dark', 'hooks': {'enabled': True, 'events': {'Stop': [{'hooks': []}]}}}
    cfg.write_text(json.dumps(original), encoding='utf8')
    with ExitStack() as stack:
        def start(args):
            proc = stack.enter_context(subprocess.Popen(args, cwd=root, env=env, stdin=subprocess.PIPE,
                                                        stdout=subprocess.PIPE, text=True, encoding='utf8'))
            timer = Timer(55, proc.kill)
            timer.daemon = True
            timer.start()
            stack.callback(timer.cancel)
            stack.callback(lambda: proc.kill() if proc.poll() is None else None)
            return proc

        hub = start([bin_path, '--stdio'])

        def request(op, ok=True, **kwargs):
            hub.stdin.write(json.dumps(dict(op=op, **kwargs)) + '\n')
            hub.stdin.flush()
            result = json.loads(hub.stdout.readline())
            assert result['ok'] == ok, (op, result.get('error'))
            return result

        def wait(kind=None):
            for _ in range(180):
                rows = [r for r in request('snapshot')['sessions'] if r.get('sourceId') == 'zcode:sess_ui.19']
                assert len(rows) <= 1
                if kind is None and not rows:
                    return
                if rows and rows[0]['status'] == kind:
                    return rows[0]
                time.sleep(0.04)
            raise AssertionError('ZCode state timed out for ' + str(kind))

        if not offline:
            # A clean profile can observe new local messages without installing
            # anything. Backdated history cannot grant a write channel.
            db_dir = cfg.parent / 'db'
            db_dir.mkdir()
            db = sqlite3.connect(db_dir / 'db.sqlite')
            stack.callback(db.close)
            db.execute('PRAGMA journal_mode=WAL')
            db.execute('CREATE TABLE session(id TEXT, directory TEXT, time_updated INTEGER)')
            db.execute('CREATE TABLE message(id TEXT, session_id TEXT, data TEXT, time_created INTEGER, sequence INTEGER)')
            db.execute('CREATE TABLE part(message_id TEXT, session_id TEXT, data TEXT, sequence INTEGER)')
            old = int(time.time()) - 60
            sid = 'sess_read.1'
            db.execute('INSERT INTO session VALUES(?,?,?)', (sid, str(root), old))
            db.execute('INSERT INTO message VALUES(?,?,?,?,1)', ('m1', sid, '{"role":"user"}', old))
            db.execute('INSERT INTO part VALUES(?,?,?,0)', ('m1', sid, '{"type":"text","text":"hello"}'))
            db.commit()
            seed_clients(root)
            request('watch', enabled=True)

            def read_row(predicate):
                row = None
                for _ in range(190):
                    rows = request('snapshot')['sessions']
                    row = next((r for r in rows if r.get('sourceId') == 'zcode:' + sid), None)
                    if row and predicate(row):
                        return row
                    time.sleep(.04)
                state = None if not row else (row.get('status'), row.get('zLocalActivity'),
                                               row.get('historyLoading'), len(row.get('history', [])))
                raise AssertionError(f'ZCode history did not refresh, state={state}')

            row = read_row(lambda r: r.get('lastUser') == 'hello')
            assert not row.get('zLocalActivity') and row['readonly']
            request('history', id=row['id'])
            read_row(lambda r: len(r.get('history', [])) == 1)
            time.sleep(1.05)
            now = int(time.time())
            answer = json.dumps(dict(role='assistant', time=dict(completed=now), finish='stop'))
            db.execute('INSERT INTO message VALUES(?,?,?,?,2)', ('m2', sid, answer, now))
            db.execute('INSERT INTO part VALUES(?,?,?,0)', ('m2', sid, '{"type":"text","text":"first"}'))
            db.commit()
            row = read_row(lambda r: r.get('zLocalActivity') and len(r.get('history', [])) == 2)
            assert row['readonly'] and not row.get('canReply') and row['history'][-1]['text'] == 'first'
            # Only the part changes. Even the message clock stays constant.
            db.execute('UPDATE part SET data=? WHERE message_id=?', ('{"type":"text","text":"final"}', 'm2'))
            db.commit()
            read_row(lambda r: len(r.get('history', [])) == 2 and r['history'][-1]['text'] == 'final')
            assert json.loads(cfg.read_bytes()) == original and not list(cfg.parent.glob('*.bak'))
            request('historyClose', id=row['id'])
            verify_clients(bin_path, root, request, start)
            request('watch', enabled=False)
            print('PASS ZCode read-only WAL updates and delayed parts without hooks or plugins.')

        for _ in range(2):
            request('desktopSetup', action='installZReview')
        assert request('snapshot')['desktop']['zReviewInstalled']
        assert request('snapshot')['desktop']['zReplyInstalled']
        events = json.loads(cfg.read_bytes())['hooks']['events']
        supplement = events['UserPromptSubmit'][0]['hooks'][0]
        assert supplement['args'] == ['hook', 'zcode-reply']
        assert supplement['type'] == 'process' and Path(supplement['command']).samefile(bin_path)
        assert events['Stop'] == original['hooks']['events']['Stop'] + events['UserPromptSubmit']
        assert len(list(cfg.parent.glob('*.bak'))) == 1
        entries = json.loads(cfg.read_bytes())['hooks']['events']['PermissionRequest']
        assert len(entries) == 1
        child = entries[0]['hooks'][0]
        assert child['type'] == 'process' and child['args'] == ['hook', 'zcode-review']
        assert Path(child['command']).samefile(bin_path)
        assert child['timeoutMs'] >= 300000
        q = dict(header='Codex 组件', question='更新后如何处理？',
                 options=[dict(label='保持现状', description='保留当前版本'), dict(label='稍后处理', description='稍后再确认')])
        other = dict(q, question='还有其他说明吗？')
        last = dict(q, question='需要通知吗？')

        def event(name, rid, payload, **kwargs):
            proc = start([child['command'], *child['args']])
            proc.stdin.write(json.dumps(dict(hookEventName='PermissionRequest', sessionId='sess_ui.19',
                                             requestId='perm_' + str(rid), toolCallId='call_' + str(rid),
                                             toolName=name, cwd=str(root), toolInput=payload, **kwargs)))
            proc.stdin.close()
            return proc

        def response(proc):
            output = json.loads(proc.stdout.readline())
            assert proc.wait(timeout=4) == 0
            return output

        def act(row, op, ok=True, **kw):
            request(op, ok=ok, id=row['id'], request=row['request'], **kw)

        assert response(event('AskUserQuestion', 0, dict(questions=[q]), isSubagent=True)) == {}
        if not offline:
            request('watch', enabled=True)
            def checkpoint(kind, turn='turn_42', **extra):
                p = start([supplement['command'], *supplement['args']])
                payload = dict(sessionId='sess_live.1', session_id='sess_live.1', cwd=str(root),
                               turnId=turn, hookEventName=kind, hook_event_name=kind,
                               prompt='private input', stopHookActive=False, stop_hook_active=False)
                payload.update(extra)
                p.stdin.write(json.dumps(payload))
                p.stdin.close()
                return response(p)

            def card():
                rows = request('snapshot')['sessions']
                return next(r for r in rows if r.get('sourceId') == 'zcode:sess_live.1')

            assert checkpoint('UserPromptSubmit') == {}
            r = card()
            assert r['relay'] == 'zHook' and r['canReply'] and 'private input' not in str(r)
            act(r, 'send', text='请先检查')
            queued = card()
            assert queued['relay'] == 'zPending' and not queued['canReply']
            act(r, 'send', False, text='重复')
            act(queued, 'cancelQueue')
            assert checkpoint('Stop') == {}
            assert checkpoint('UserPromptSubmit', 'turn_43') == {}
            act(card(), 'send', text='只补充一次')
            assert checkpoint('Stop', 'turn_41') == {}
            assert checkpoint('Stop', 'turn_43', session_id='sess_other') == {}
            assert checkpoint('Stop', 'turn_43') == {'decision':'block', 'reason':'只补充一次'}
            assert card()['delivery'] == 'handedOff'
            assert checkpoint('Stop', 'turn_43') == {}
            assert checkpoint('Stop', 'turn_43', stopHookActive=True, stop_hook_active=True) == {}
            assert checkpoint('UserPromptSubmit', 'turn_44') == {}
            assert card()['relay'] == 'zHook' and not card().get('delivery')
            assert checkpoint('Stop', 'turn_44') == {}
            for index, extra in enumerate([dict(isSecret=True), dict(sensitive=True), dict(nested=[dict(token='abc')])]):
                assert response(event('Bash', 100 + index, dict(command='echo demo', **extra))) == {}
                wait()
            # ZCode's configured runner sends both the original tool properties
            # and their hook aliases. Optional maps can be empty on first offer.
            joke = dict(header='选笑话', question='哪个更好笑？选完我接着往下编。', multiSelect=False,
                        options=[dict(label='笑话 1《AI 懂我》', description='AI 看家庭财政的眼神'),
                                 dict(label='笑话 2《稳定运行》', description='三年不敢重启的服务器')])
            form = dict(questions=[joke], answers={}, annotations={})
            p = event('AskUserQuestion', 10, form, session_id='sess_ui.19', tool_name='AskUserQuestion',
                      hook_event_name='PermissionRequest', tool_use_id='call_10', tool_input=form)
            row = wait('question')
            assert row['summary'] == joke['question'] and row['questionHeader'] == joke['header']
            assert row['options'] == [v['label'] for v in joke['options']]
            assert row['optionDescriptions'] == [v['description'] for v in joke['options']]
            choice = row['options'][1]
            act(row, 'send', text=choice)
            assert response(p) == {'hookSpecificOutput': {'hookEventName': 'PermissionRequest', 'decision': {
                'behavior': 'allow', 'updatedInput': dict(form, answers={joke['question']: choice})}}}
            wait()
            act(row, 'send', False, text=choice)
            assert response(event('AskUserQuestion', 11, dict(form, answers={joke['question']: choice}))) == {}
            assert response(event('AskUserQuestion', 12, form, tool_input=dict(questions=[q]))) == {}
            wait()
            # Simulate an early answer by the host. Its child exits immediately.
            lost = event('AskUserQuestion', 1, dict(questions=[q]))
            expired = wait('question')
            lost.kill()
            lost.wait(timeout=5)
            wait()
            act(expired, 'send', False, text='不可转发')
            packet = dict(questions=[q, other, last])
            p = event('AskUserQuestion', 2, packet)
            row = wait('question')
            assert row['questionCount'] == 3 and row['questionIndex'] == 1
            assert row['canReturn'] and row['canSkip'] and '全部跳过将拒绝' in row['skipHint']
            now_ms = int(time.time() * 1000)
            assert now_ms < row['deadlineMs'] <= now_ms + 75000
            assert wait('question')['deadlineMs'] == row['deadlineMs']
            assert row['optionDescriptions'][0] == '保留当前版本' and row['questionHeader'] == q['header']
            act(row, 'approve', False, allow=True)
            act(row, 'send', text=row['options'][0])
            act(row, 'send', False, text='重复')
            second = wait('question')
            assert second['questionIndex'] == 2 and second['request'] != row['request']
            act(second, 'send', text='**请保留中文**')
            act(wait('question'), 'skip')
            value = response(p)['hookSpecificOutput']
            assert value == {'hookEventName':'PermissionRequest','decision':{'behavior':'allow',
                            'updatedInput':dict(packet, answers={q['question']:'保持现状',other['question']:'**请保留中文**'})}}
            assert response(event('AskUserQuestion', 2, packet)) == {}
            for rid, allow in enumerate((False, True), 3):
                p = event('Bash', rid, dict(command='echo demo'))
                row = wait('approval')
                assert 'echo demo' in row['detail']
                assert row['approvalTarget'] == 'Bash · echo demo'
                assert row['canReturn'] and not row['canSkip']
                act(row, 'skip', False)
                act(row, 'send', False, text='yes')
                act(row, 'approve', allow=allow)
                d = response(p)['hookSpecificOutput']['decision']
                assert d['behavior'] == ('allow' if allow else 'deny') and 'updatedPermissions' not in d
            read = dict(file_path='文档/说明.md', limit=120, offset=8)
            p = event('Read', 6, read, reason='核对配置')
            approval = wait('approval')
            assert approval['approvalTarget'] == 'Read · 文档/说明.md'
            assert '核对配置' in approval['detail'] and json.loads(approval['detail'].split('\n', 2)[2]) == read
            act(approval, 'returnNative', False, allow=True)
            act(approval, 'returnNative')
            assert response(p) == {}
            act(approval, 'approve', False, allow=True)
            assert response(event('Read', 6, read, reason='核对配置')) == {}
            p = event('AskUserQuestion', 7, packet)
            act(wait('question'), 'send', text='保持现状')
            act(wait('question'), 'returnNative')
            assert response(p) == {}
            p = event('AskUserQuestion', 8, dict(questions=[q]))
            act(wait('question'), 'skip')
            assert response(p)['hookSpecificOutput']['decision']['behavior'] == 'deny'
            assert response(event('Bash', 9, dict(command='echo ' + '长' * 4096))) == {}
            p = event('AskUserQuestion', 5, dict(questions=[q]))
            row = wait('question')
            request('watch', enabled=False)
            assert response(p) == {}
            act(row, 'send', False, text='过期回答')
        request('desktopSetup', action='removeZReview')
        assert json.loads(cfg.read_bytes()) == original
        request('shutdown')
    print('PASS ZCode native hook configuration' if offline else
          'PASS ZCode process, original question IDs, custom MD, skip, approval, cancellation, stale and duplicate rejection.')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--hub', type=Path, required=True)
    parser.add_argument('--config-only', action='store_true')
    args = parser.parse_args()
    exe = args.hub.resolve()
    if os.name == 'nt' and exe.suffix != '.exe':
        exe = exe.with_suffix('.exe')
    with tempfile.TemporaryDirectory(prefix='az-', dir='/tmp' if sys.platform == 'darwin' else None) as tmp:
        # macOS /tmp is a symlink. Match verify-extra-history's canonical
        # profile so SQLite's read-only NOFOLLOW policy remains enforced.
        check(exe, Path(tmp).resolve(), args.config_only)
