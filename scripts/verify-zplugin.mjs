// Node 20+; no package installation, network service or live ZCode account.
// With --hub, exercise actual Unix-domain / Windows named-pipe IPC in a temp profile.
import assert from 'node:assert/strict';
import { randomBytes, createHmac } from 'node:crypto';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { Duplex } from 'node:stream';
import { createInterface } from 'node:readline';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { tmpdir } from 'node:os';
import { spawn } from 'node:child_process';
import { setTimeout as sleep } from 'node:timers/promises';

import { adapter } from '../integrations/zcode/plugins/agenthub-zcode/sessions.mjs';
import { run } from '../integrations/zcode/plugins/agenthub-zcode/extension.mjs';
import { exchange } from '../integrations/zcode/plugins/agenthub-zcode/transport.mjs';

const root = new URL('../integrations/zcode/', import.meta.url);
const load = async path => JSON.parse(await readFile(new URL(path, root), 'utf8'));
const marketplace = await load('.claude-plugin/marketplace.json');
const plugin = await load(marketplace.plugins[0].source + '/.zcode-plugin/plugin.json');
assert.equal(plugin.name, marketplace.plugins[0].name);
assert.deepEqual(plugin.extension.grants, ['sessions.write']);
assert.deepEqual(plugin.extension.protocols, { sessions: 1 });
assert.deepEqual(plugin.extension.activationEvents, ['onAvailable']);

const sessionId = 'sess_d0e21559-769f-4d6a-a05c-7d5272291f93';
const text = '汇总地块变化，**保留中文**。\n- 重点区域';
const title = '分区统计';
const project = '湖区研判';
const user = '地图上增加湿地范围';
const reply = '## 面积\n\n**湿地** 占 23%。';
const userRow = text => ({ role: 'user', text });
const replyRow = text => ({ role: 'assistant', text });
let targetKey;
const message = (requestId, body = text) => ({ kind: 'send', targetKey, requestId, sessionId, text: body });
const history = (requestId, limit) => ({ kind: 'history', targetKey, requestId, sessionId, limit });
const encode = obj => Buffer.from(JSON.stringify(obj));

function fixture(cwd = process.cwd()) {
    const projectRef = { kind: 'app', projectId: 'p1', sourceServerId: 'owner' };
    const ref = { kind: 'app', sourceServerId: 'owner', sessionId, workspacePath: cwd, project: projectRef };
    const summary = {
        session: ref, title, status: 'idle', archived: false,
        availableActions: ['readSession', 'sendToSession'],
        updatedAt: new Date().toISOString(),
    };
    const control = {
        visible: [summary], sent: [], reads: 0, ref, summary,
        rows: [
            userRow(user), { role: 'tool', text: 'TOOL_OUTPUT' },
            { role: 'system', text: 'SYSTEM_PROMPT' }, replyRow(reply),
        ],
    };
    const sessions = {
        listProjects: async () => ({ projects: [{ project: projectRef, title: project }] }),
        listSessions: async () => ({ sessions: structuredClone(control.visible) }),
        readSession: async input => {
            control.reads++;
            if (input.view === 'summary') {
                assert.equal(input.sessionId, sessionId);
                return { view: 'summary', summary: structuredClone(summary) };
            }
            assert.equal(input.view, 'messages');
            assert.deepEqual(input.session, ref);
            const start = Number(input.cursor || 0);
            const messages = control.rows.slice(start, start + input.limit);
            const end = start + messages.length;
            return { view: 'messages', session: ref, messages,
                ...(end < control.rows.length ? { nextCursor: String(end) } : {}) };
        },
        sendToSession: async input => {
            assert.deepEqual(input.session, ref);
            control.sent.push(input);
            const op = { session: ref, sessionId, commandId: 'cmd-1' };
            const response = { admission: 'accepted', delivery: 'queued', requestId: input.requestId,
                session: ref, operation: op };
            if (control.override) return control.override(response);
            control.rows.push(userRow(input.prompt), replyRow('**已更新**'));
            return response;
        },
    };
    return { ctx: { sessions }, control };
}

async function mockApi() {
    const stop = new AbortController();
    const { ctx, control } = fixture();
    const bridge = adapter(ctx, stop.signal);
    const [row] = await bridge.snapshot();
    assert.equal(row.sessionId, sessionId);
    assert.match(row.targetKey, /^[a-f0-9]{32}$/);
    targetKey = row.targetKey;
    assert.equal(row.project, project);
    assert.equal(row.title, title);
    assert.equal(row.lastUser, user);
    assert.equal(row.lastAssistant, reply);
    assert.equal((await bridge.handle(message('one'))).status, 'accepted');
    assert.equal((await bridge.handle(message('one'))).status, 'rejected');
    assert.equal(control.sent.length, 1);
    assert.equal(control.sent[0].prompt, text);
    const page = await bridge.handle(history('read', 32));
    assert.equal(page.status, 'accepted');
    assert.deepEqual(page.messages.map(m => m.text), [user, reply, text, '**已更新**']);
    assert.equal(page.more, false);
    control.rows = Array.from({ length: 335 }, (_, i) => userRow(String(i)));
    control.rows.push(userRow('api_key=hidden'), replyRow('<thinking>ignore'), replyRow('地图'.repeat(6000)));
    const many = await bridge.handle(history('tail', 32));
    assert.equal(many.messages.length, 32);
    assert.equal(many.messages[0].text, '305');
    assert.equal(many.messages.at(-2).text, '已隐藏可能含有敏感信息的消息');
    assert.equal(many.messages.at(-1).text.length, 8192);
    assert.ok(many.more);
    control.rows = Array.from({ length: 46 }, () => replyRow('长消息'.repeat(2600)));
    const limited = await bridge.handle(history('page-limit', 256));
    assert.ok(limited.more && limited.messages.length && encode(limited).length < 256 * 1024);

    control.override = r => ({ ...r, operation: { ...r.operation, sessionId: 'sess_wrong' } });
    assert.equal((await bridge.handle(message('mismatch'))).status, 'unknown');
    control.override = () => { throw new Error('lost response'); };
    assert.equal((await bridge.handle(message('lost'))).status, 'unknown');
    assert.equal((await bridge.handle(message('lost'))).status, 'rejected');
    control.override = r => ({ ...r, admission: 'rejected', delivery: 'none' });
    assert.equal((await bridge.handle(message('deny'))).status, 'rejected');
    const count = control.sent.length;
    const notSent = async job => {
        assert.equal((await bridge.handle(job)).status, 'rejected');
        assert.equal(control.sent.length, count);
    };
    await notSent({ ...message('unlisted'), sessionId: 'sess_new' });
    await notSent({ ...message('bad-key'), targetKey: '0'.repeat(32) });
    await notSent({ ...message('action'), kind: 'approve' });
    await notSent(message('blank', ' '));
    control.summary.parentSessionId = 'sess_root';
    await notSent(message('child'));
    assert.deepEqual(await bridge.snapshot(), []);
    delete control.summary.parentSessionId;
    control.visible.push({ ...control.summary, session: { ...control.ref, sessionId: 'sess_work', rootSessionId: sessionId } });
    control.summary.forkedFromSessionId = 'sess_previous';
    control.summary.rootSessionId = sessionId;
    assert.deepEqual((await bridge.snapshot()).map(s => s.sessionId), [sessionId]);
    control.visible.pop();
    control.summary.archived = true;
    await notSent(message('archived'));
    control.summary.archived = false;
    control.summary.session = { ...control.ref, sourceServerId: 'other' };
    await notSent(message('bad-host'));
    control.summary.session = { ...control.ref, workspacePath: resolve('other') };
    await notSent(message('bad-path'));
    control.summary.session = control.ref;
    control.visible.push({ ...control.summary, session: { ...control.ref, sourceServerId: 'other' } });
    assert.deepEqual(await bridge.snapshot(), []);
    await notSent(message('ambiguous'));
    control.visible = [{ ...control.summary, availableActions: [] }];
    assert.deepEqual(await bridge.snapshot(), []);
    stop.abort();
}

async function focusedCatalog() {
    const stop = new AbortController();
    const { ctx, control } = fixture();
    const bridge = adapter(ctx, stop.signal);
    const item = (id, changes = {}) => ({
        ...control.summary, session: { ...control.ref, sessionId: id }, ...changes,
    });
    const other = Array.from({ length: 36 }, (_, i) => item('session_old.' + i));
    const read = ctx.sessions.readSession;
    let lookups = 0;
    ctx.sessions.readSession = async input => {
        if (input.view === 'summary') lookups++;
        if (input.view === 'messages' && input.session.sessionId !== sessionId) {
            return { view: 'messages', session: input.session, messages: [] };
        }
        return read(input);
    };
    control.visible = [...other, control.summary];
    const list = await bridge.snapshot();
    assert.equal(list.length, 32);
    assert.equal(list[0].sessionId, 'session_old.0');
    assert.ok(bridge.report().diagnostics.some(d => d.sessionId === sessionId && d.reason === 'limit'));
    assert.equal((await bridge.handle(message('outside'))).status, 'rejected');
    const focus = () => bridge.snapshot(stop.signal, sessionId);
    assert.equal((await focus())[0].sessionId, sessionId);
    assert.equal(lookups, 0, 'In-page focus should reuse discovery');
    assert.equal((await bridge.handle(message('prioritized'))).status, 'accepted');

    // An old task outside the discovery page must resolve by the full ID
    // through the host. A different ID in the same project is never a match.
    control.visible = other;
    const [focused] = await focus();
    assert.equal(focused.sessionId, sessionId);
    assert.equal(lookups, 2);
    assert.equal((await bridge.handle(message('older'))).status, 'accepted');
    assert.equal(lookups, 3, 'Dispatch must re-read the current summary');
    control.summary.session = { ...control.ref, sessionId: 'session_other' };
    assert.ok(!(await focus()).some(item => item.sessionId === sessionId));
    assert.deepEqual(bridge.report().diagnostics[0], { sessionId, reason: 'missing' });
    assert.equal((await bridge.handle(message('mismatch'))).status, 'rejected');
    control.summary.session = control.ref;
    control.summary.taskType = 'subagent_child';
    assert.ok(!(await focus()).some(item => item.sessionId === sessionId));
    assert.ok(!JSON.stringify(bridge.report()).includes(sessionId));
    delete control.summary.taskType;

    const invalidCwd = process.platform === 'win32' ? '/remote/project' : 'C:\\remote\\project';
    const seen = lookups;
    control.visible = [
        item(sessionId, { availableActions: ['readSession'] }),
        item('sess_dup'), item('sess_dup'),
        item('sess_archived', { archived: true }),
        item('sess_remote', { availableActions: [] }),
        item('sess_nested', { parentSessionId: sessionId }), item('sess_nested'),
        item('sess_unsafe..id'), item('session_has/path'),
        item('sess_bad', { session: { ...control.ref, sessionId: 'sess_bad', workspacePath: invalidCwd } }),
        item('sess_ok'),
    ];
    assert.deepEqual((await focus()).map(s => s.sessionId), ['sess_ok']);
    assert.deepEqual(bridge.report(), { seenCount: 6, diagnostics: [
        { sessionId, reason: 'readonly' }, { sessionId: 'sess_dup', reason: 'ambiguous' },
        { sessionId: 'sess_archived', reason: 'archived' }, { sessionId: 'sess_remote', reason: 'remote' },
        { sessionId: 'sess_bad', reason: 'workspace' },
    ] });
    assert.equal(lookups, seen);
    assert.equal((await bridge.handle(message('readonly'))).status, 'rejected');
    assert.equal(control.sent.length, 2);
    control.visible = [];
    ctx.sessions.readSession = async () => { throw Object.assign(new Error('private'), { code: 'forbidden' }); };
    assert.deepEqual(await focus(), []);
    assert.deepEqual(bridge.report().diagnostics, [{ sessionId, reason: 'permission' }]);
    const grant = Object.assign(new Error('grant'), { code: 'not-granted' });
    ctx.sessions.readSession = async () => { throw grant; };
    await assert.rejects(focus(), error => error === grant);
    control.visible = [control.summary];
    await assert.rejects(bridge.snapshot(), error => error === grant);
    stop.abort();
}

async function slowPreviews() {
    const stop = new AbortController();
    const { ctx, control } = fixture();
    const bridge = adapter(ctx, stop.signal);
    const read = ctx.sessions.readSession;
    const stuck = () => new Promise(() => {});
    ctx.sessions.listProjects = stuck;
    ctx.sessions.readSession = input => input.view === 'messages' ? stuck() : read(input);
    const [row] = await bridge.snapshot();
    assert.equal(row.sessionId, sessionId);
    assert.equal(row.lastUser, undefined);
    assert.equal((await bridge.handle(message('no-preview'))).status, 'accepted');
    assert.equal(control.sent.length, 1);
    stop.abort();
}

async function mockPoll() {
    const { ctx, control } = fixture();
    const stop = new AbortController();
    let client;
    const events = [];
    let err;
    const attach = async () => async request => {
        try {
            events.push(request.event);
            client ??= request.client;
            assert.equal(client, request.client);
            assert.equal(request.agent, 'ZCode');
            assert.equal(request.provider, 'desktop');
            assert.equal(request.event, ['ready','poll','ack'][events.length - 1]);
            if (request.event === 'ready') assert.equal(control.reads, 0);
            if (request.event === 'poll') {
                assert.equal(request.sessions[0].lastUser, user);
                return { ok: true, job: message('test-1') };
            }
            if (request.event === 'ack') {
                assert.equal(request.status, 'accepted');
                assert.equal(request.requestId, 'test-1');
                assert.equal(request.sessionId, sessionId);
                assert.equal(request.text, undefined);
                stop.abort();
            }
            return { ok: true };
        } catch (error) { err = error; stop.abort(); throw error; }
    };
    await run(ctx, stop.signal, attach);
    if (err) throw err;
    assert.deepEqual(events, ['ready', 'poll', 'ack']);
    assert.equal(control.sent.length, 1);
}

async function mockFrame(forge = false) {
    const key = randomBytes(32);
    const a = randomBytes(32);
    const auth = (role, b) => createHmac('sha256', key).update(role).update(a).update(b).digest();
    const challenge = { provider: 'desktop', event: 'poll', sessions: [{ title }] };
    const reply = { ok: true, job: message('test-channel') };
    let writes = 0;
    const stream = new Duplex({
        read() {},
        write(chunk, _, cb) {
            writes++;
            if (writes === 1) {
                const b = chunk.subarray(0, 32);
                assert.deepEqual(chunk.subarray(32), auth('client', b));
                this.push(forge ? Buffer.alloc(32) : auth('server', b));
            } else {
                assert.equal(chunk.readUInt32BE(0), chunk.length - 4);
                assert.deepEqual(JSON.parse(chunk.subarray(4).toString()), challenge);
                const len = Buffer.alloc(4);
                len.writeUInt32BE(encode(reply).length);
                this.push(len.subarray(0, 2));
                this.push(Buffer.concat([len.subarray(2), encode(reply)]));
            }
            cb();
        },
    });
    stream.push(a.subarray(0, 7));
    process.nextTick(() => stream.push(a.subarray(7)));
    const call = exchange(stream, key, challenge, new AbortController().signal);
    if (forge) await assert.rejects(call, { agentHubCode: 'IPC_AUTH' });
    else assert.deepEqual(await call, reply);
    assert.equal(writes, forge ? 1 : 2);
}

await mockApi();
await focusedCatalog();
await slowPreviews();
await mockPoll();
await mockFrame();
await mockFrame(true);
console.log('PASS ZCode extension fixture: authenticated IPC framing, exact focus, diagnostics, slow previews, workspace/identity checks, native send, duplicate protection, history paging, private content filtering.');

async function integrated(hub) {
    const windows = process.platform === 'win32';
    const home = await mkdtemp(join(process.platform === 'darwin' ? '/tmp' : tmpdir(), 'ah-zplug-'));
    const vars = ['HOME', 'USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'TMP', 'TEMP', 'TMPDIR'];
    const env = { PATH: home };
    for (const key of ['SYSTEMROOT', 'WINDIR', 'SYSTEMDRIVE', 'COMSPEC', 'PATHEXT']) {
        if (process.env[key]) env[key] = process.env[key];
    }
    const saved = { ...process.env };
    // Both peers must use the same isolated profile. No real user data,
    // symlinks, installed desktop clients or account tokens are passed.
    for (const key of vars) process.env[key] = env[key] = home;
    const executable = resolve(windows && !hub.endsWith('.exe') ? hub + '.exe' : hub);
    const child = spawn(executable, ['--stdio'], {
        cwd: home, env, stdio: ['pipe', 'pipe', 'inherit'], windowsHide: true,
    });
    const exited = new Promise(resolve => child.once('exit', resolve));
    const timeout = setTimeout(() => child.kill(), 45_000);
    const lines = createInterface({ input: child.stdout, crlfDelay: Infinity })[Symbol.asyncIterator]();
    const { ctx, control } = fixture(home);
    const call = async (op, args = {}) => {
        child.stdin.write(JSON.stringify({ op, ...args }) + '\n');
        const line = (await lines.next()).value;
        assert.ok(line, 'Hub did not return a response');
        assert.doesNotMatch(line, /TOOL_OUTPUT|SYSTEM_PROMPT/);
        const data = JSON.parse(line);
        assert.equal(data.ok, true, data.error);
        return data;
    };
    const wait = async (condition, label) => {
        const deadline = Date.now() + 12000;
        while (Date.now() < deadline) {
            const snap = await call('snapshot');
            const row = snap.sessions.find(s => s.sourceId === 'zcode:' + sessionId);
            if (row && condition(row)) return row;
            await sleep(40);
        }
        throw new Error('Timed out waiting for ' + label);
    };
    let exported;
    try {
        const setup = await call('desktopSetup', { action: 'exportZcode' });
        const exportedRoot = join(home, windows ? 'AgentHub' : '.agenthub', 'ZCode-' + plugin.version);
        assert.equal(setup.path, exportedRoot);
        assert.equal((await call('desktopSetup', { action: 'exportZcode' })).path, exportedRoot);
        for (const rel of ['.claude-plugin/marketplace.json',
            ...['.zcode-plugin/plugin.json', 'extension.mjs', 'sessions.mjs', 'transport.mjs']
                .map(name => marketplace.plugins[0].source + '/' + name)]) {
            assert.deepEqual(await readFile(join(exportedRoot, rel)), await readFile(new URL(rel, root)));
        }
        exported = await import(pathToFileURL(join(exportedRoot, marketplace.plugins[0].source, plugin.extension.main)).href);
        await call('watch', { enabled: true });
        exported.activate(ctx);
        const target = await wait(row => row.relay === 'desktop', 'plugin session');
        assert.equal(target.project, project);
        assert.equal(target.title, title);
        assert.equal(target.lastUser, user);
        assert.equal(target.canReply, true);
        await call('send', { id: target.id, request: target.request, text });
        await wait(row => row.delivery === 'accepted', 'delivery receipt');
        assert.equal(control.sent.length, 1);
        assert.equal(control.sent[0].prompt, text);
        await call('history', { id: target.id, limit: 32 });
        const page = await wait(row => row.historyLoading === false && row.history?.length, 'native history');
        assert.deepEqual(page.history.map(m => m.text), [user, reply, text, '**已更新**']);
        assert.ok(page.history[1].md, 'Expected formatted Markdown on the assistant response');
        await call('historyClose', { id: target.id });
        await call('watch', { enabled: false });
        assert.equal((await call('snapshot')).sessions.some(s => s.sourceId === 'zcode:' + sessionId), false);
        exported?.deactivate();
        await call('shutdown');
        assert.equal(await exited, 0);
        console.log('PASS ZCode Node extension ↔ Rust desktop IPC in isolated profile, with simulated ZCode session API.');
    } finally {
        exported?.deactivate();
        clearTimeout(timeout);
        if (child.exitCode === null) child.kill();
        await exited;
        for (const key of vars) {
            if (saved[key] === undefined) delete process.env[key];
            else process.env[key] = saved[key];
        }
        await rm(home, { force: true, recursive: true, maxRetries: 3 });
    }
}

const arg = process.argv.indexOf('--hub');
if (arg >= 0) await integrated(process.argv[arg + 1]);
