#!/usr/bin/env python3
"""Feed synthetic Chromium WAL records through the native AgentHub quota pipeline."""
import argparse
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import threading
import time


def physical(kind, body):
    # A LevelDB physical record has a CRC32C of type + payload.
    crc = 0xffffffff
    for byte in bytes([kind]) + body:
        crc ^= byte
        for _ in range(8):
            crc = (crc >> 1) ^ (0x82f63b78 if crc & 1 else 0)
    crc ^= 0xffffffff
    masked = (((crc >> 15) | (crc << 17)) + 0xa282ead8) & 0xffffffff
    return struct.pack('<IHB', masked, len(body), kind) + body


def field(data):
    length = len(data)
    result = bytearray()
    while length >= 128:
        result.append((length & 127) | 128)
        length >>= 7
    return bytes(result) + bytes([length]) + data


def journal(plan, when, *, delete=False, **metadata):
    provider = 'team' if metadata.get('context', {}).get('scope') == 'team' else 'individual'
    name = f'_file://\0\x01zcode:usage-entitlement:subscription-v2:account:zai-{provider}-coding-plan:fixture'.encode()
    snapshot = dict(authenticated=True, generatedAt=when, quota=plan,
                    subscription=dict(identityMasked='private-identity'), **metadata)
    value = json.dumps(dict(cachedAt=when, snapshot=snapshot)).encode('utf-16-le')
    # A batch spanning two physical blocks, including a similarly named
    # unrelated key. No non-quota values may leak into the UI snapshot.
    unrelated = b'\x01' + field(b'_file://\0\x01other') + field(b'x' * 32512)
    batch = struct.pack('<QI', 1, 2) + unrelated + b'\x01' + field(name) + field(b'\x00' + value)
    boundary = 32768 - 7
    assert boundary < len(batch) < 2 * boundary
    data = physical(2, batch[:boundary]) + physical(4, batch[boundary:])
    if delete:
        data += physical(1, struct.pack('<QIB', 3, 1, 0) + field(name))
    return data


def verify(hub):
    if os.name == 'nt':
        hub = hub.with_suffix('.exe')
    with tempfile.TemporaryDirectory(prefix='ah-zcode-') as tmp:
        root = Path(tmp).resolve()
        config = root / '.config'
        app = root if os.name == 'nt' else (
            root / 'Library/Application Support' if sys.platform == 'darwin' else config)
        log = app / 'ZCode/session/Local Storage/leveldb/000007.log'
        log.parent.mkdir(parents=True)
        env = {k: os.environ[k] for k in ('SYSTEMROOT', 'WINDIR') if k in os.environ}
        for k in ('USERPROFILE', 'HOME', 'LOCALAPPDATA', 'APPDATA', 'TMPDIR', 'TEMP', 'TMP', 'PATH'):
            env[k] = str(root)
        env['XDG_CONFIG_HOME'] = str(config)
        for name in ('MAGPIE', 'CODEX', 'CLAUDE', 'AGY', 'ZCODE_ACP'):
            env['AGENTHUB_' + name] = str(root / 'missing' / name)
        with subprocess.Popen([str(hub.resolve()), '--stdio'], cwd=root, env=env,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              text=True, encoding='utf-8') as child:
            timer = threading.Timer(25, child.kill)
            timer.start()

            def call(op):
                child.stdin.write(json.dumps({'op': op}) + '\n')
                child.stdin.flush()
                response = json.loads(child.stdout.readline())
                assert response['ok'], response
                return response

            def sample(data, expected):
                log.write_bytes(data)
                call('refresh')
                for _ in range(200):
                    snap = call('snapshot')
                    if not snap['refreshing']:
                        break
                    time.sleep(0.025)
                assert not snap['refreshing'] and not snap['sessions']
                assert 'private-' not in json.dumps(snap)
                row = next(v for v in snap['providers'] if v['agent'] == 'ZCode')
                assert (row['quota'], row['weekly']) == expected, row
                assert log.read_bytes() == data
                return row

            try:
                now = int(time.time() * 1000)
                plan = dict(level='pro', limits=[
                    dict(type='TOKENS_LIMIT', unit=6, number=1, percentage=14),
                    dict(type='TIME_LIMIT', unit=5, number=1, percentage=57),
                    dict(type='TOKENS_LIMIT', unit=3, number=5, percentage=7.1)])
                assert 'ZCode' in sample(journal(plan, now), (92, 86))['source']
                context = dict(scope="team", organizationId="private-organization", projectId="private-project")
                mcp = dict(scope=dict(targetType='TEAM', organizationId="private-organization",
                                      projectId="private-project", providerFamily='zai'),
                           aggregate=dict(type='MCP_USAGE_LIMIT', currentValue=9, usage=9,
                                          remaining=0, nextResetTime=now+90000))
                team = dict(level='pro', limits=[
                    dict(type='CREDIT_LIMIT', unit=3, number=5, percentage=18),
                    dict(type='TOKENS_LIMIT', unit=3, number=5, percentage=18),
                    dict(type='CREDIT_LIMIT', unit=6, number=1, percentage=100)])
                row = sample(journal(team, now, context=context, mcpQuota=mcp), (82, 0))
                assert 'MCP 服务端剩余 0 次' in row['usageDetail']
                assert row['detailExpiresAt'] == now//1000+90
                row = sample(journal(None, now, context=context, mcpQuota=mcp), (-1, -1))
                assert 'MCP 服务端剩余 0 次' in row['usageDetail'] and not row['usageError']
                mcp['scope']['projectId'] = 'private-other-project'
                row = sample(journal(team, now, context=context, mcpQuota=mcp), (82, 0))
                assert not row.get('usageDetail')
                team['limits'][0]['percentage'] = 70
                row = sample(journal(team, now, context=context), (-1, -1))
                assert '冲突' in row['usageError']
                row = sample(journal(None, now, unavailableReason='no_plan'), (-1, -1))
                assert '没有有效套餐' in row['usageError']
                sample(journal(plan, now, delete=True), (-1, -1))
                trial = dict(level='Start', limits=[dict(
                    meter='model_usage', remaining=120, number=500,
                    usageDetails=[dict(modelCode='GLM-5.3')])])
                row = sample(journal(trial, now), (24, -1))
                assert 'GLM-5.3' in row['usageDetail'] and row['quotaLabel'] == '体验'
                assert '过期' in sample(journal(plan, now - 601000), (-1, -1))['usageError']
                sample(journal(plan, now)[:-1], (-1, -1))
                call('shutdown')
                assert child.wait(timeout=5) == 0
            finally:
                timer.cancel()
                if child.poll() is None:
                    child.kill()
    print('PASS ZCode desktop fixture: personal/team, MCP only, identity, conflict, Start, delete, expiry, torn write.')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--hub', type=Path, required=True)
    verify(parser.parse_args().hub)
