#!/usr/bin/env python3
"""Check the embedded marketplace and the same JSON view model used by both shells."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time


def main(executable):
    if os.name == 'nt':
        executable = executable.with_suffix('.exe')
    with tempfile.TemporaryDirectory(prefix='ah-doc-',dir=None if os.name=='nt' else '/tmp') as home:
        env = dict(os.environ)
        for k in ('HOME','USERPROFILE','LOCALAPPDATA','APPDATA','TMPDIR','TEMP','TMP'):
            env[k]=home
        p = subprocess.Popen([str(executable.resolve()), '--stdio'], env=env,
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
        def call(op, **params):
            p.stdin.write(json.dumps(dict(op=op, **params))+'\n')
            p.stdin.flush()
            return json.loads(p.stdout.readline())
        try:
            result=call('desktopSetup',action='exportZcode')
            assert result['ok'],result
            dest=Path(result['path'])
            src=Path(__file__).resolve().parents[1]/'integrations'/'zcode'
            files=[path for path in src.rglob('*') if path.is_file()]
            assert len(files)==7
            for path in files:
                assert path.read_bytes()==(dest/path.relative_to(src)).read_bytes(),path
            assert call('desktopSetup',action='exportZcode')==result
            config=Path(home)/'.zcode'/'cli'/'config.json'
            for _ in range(2):
                installed=call('desktopSetup',action='installZInline')
                assert installed['ok'],installed
                assert call('snapshot')['desktop']['zcodeInline']
                assert json.loads(config.read_text(encoding='utf-8')) == {
                    'plugins':{'dirs':[str(dest/'plugins'/'agenthub-zcode')]}}
            assert call('desktopSetup',action='removeZInline')['ok']
            assert not call('snapshot')['desktop']['zcodeInline']
            assert json.loads(config.read_text(encoding='utf-8')) == {}
            foreign=dest/'plugins'/'agenthub-zcode'/'extension.mjs'
            foreign.write_bytes(b'existing user file')
            assert not call('desktopSetup',action='exportZcode')['ok']
            assert not call('desktopSetup',action='installZInline')['ok']
            assert foreign.read_bytes()==b'existing user file'
            assert call('demo',enabled=True)['ok']
            assert not call('desktopSetup',action='installAgy')['ok']
            rows=call('snapshot')['sessions']
            assert all(r['title'] and r['lastUser'] and r['project'] for r in rows)
            assert len(set(r['title'] for r in rows))==4
            assert call('history',id='demo-4')['ok']
            for _ in range(100):
                r=next(x for x in call('snapshot')['sessions'] if x['id']=='demo-4')
                if not r['historyLoading']:
                    break
                time.sleep(0.02)
            last=r['history'][-1]
            assert last['text'].startswith('## ') and '**' in last['text']
            doc=last['md']
            assert '##' not in doc['text'] and '**' not in doc['text']
            raw=doc['text'].encode('utf-16-le')
            bits=end=0
            for span in doc['runs']:
                start=span['start']
                assert start>=end
                end=start+span['len']
                assert start<end and end<=len(raw)//2
                raw[start*2:end*2].decode('utf-16-le')
                bits|=span['style']
            assert bits&16 and bits&1 and bits&4 and bits&32
            link, = doc['links']
            assert link['kind']=='web' and link['target']=='https://github.com/FF926/AgentHub'
            assert '[项目主页]('+link['target']+')' in last['text']
            assert raw[link['start']*2:(link['start']+link['len'])*2].decode('utf-16-le')=='项目主页'
            assert call('historyClose',id='demo-4')['ok']
            assert all('history' not in r for r in call('snapshot')['sessions'])
            assert call('shutdown')['ok']
            assert p.wait(timeout=5)==0
        finally:
            if p.poll() is None:
                p.kill()
                p.wait()
    print("PASS packaged ZCode marketplace, preserved local edits, list metadata, formatted Markdown and raw source.")


if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument('--hub',type=Path,required=True)
    main(parser.parse_args().hub)
