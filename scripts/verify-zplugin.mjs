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
import { subscriptions } from '../integrations/zcode/plugins/agenthub-zcode/interactions.mjs';
import { review } from '../integrations/zcode/plugins/agenthub-zcode/review.mjs';
import { exchange } from '../integrations/zcode/plugins/agenthub-zcode/transport.mjs';

const root = new URL('../integrations/zcode/', import.meta.url);
const load = async path => JSON.parse(await readFile(new URL(path, root), 'utf8'));
const marketplace = await load('.claude-plugin/marketplace.json');
const plugin = await load(marketplace.plugins[0].source + '/.zcode-plugin/plugin.json');
assert.equal(plugin.name, marketplace.plugins[0].name);
assert.deepEqual(plugin.extension.grants, ['sessions.write']);
assert.deepEqual(plugin.extension.protocols, { sessions: 1, rows: 4 });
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

// Sessions 1.4 / rows 4 event and the matching PermissionRequest hook.
// Keep fixtures independent of the card parser and of any user settings.
const decisionQ = {
    question: '配置更新后要怎么处理？', header: '更新方案',
    options: [{ label: '保持现状', description: '先不改变当前设置' },
        { label: '手动处理', description: '之后自行处理' }],
};
const barrier = {
    kind: 'userInput', interactionId: 'perm_sample_1', payload: {
        kind: 'userInput', toolName: 'AskUserQuestion', toolCallId: 'call-Q',
        prompt: '请选择', freeText: true, questions: [decisionQ],
    },
};
const approve = {
    kind: 'permission', interactionId: 'perm_sample_2', payload: {
        kind: 'permission', toolName: 'Read', toolCallId: 'call-P', summary: '读取项目说明',
        detail: { file_path: 'README.md' }, options: [
            { optionId: 'persist', label: '始终允许', kind: 'allowAlways' },
            { optionId: 'one', label: '允许一次', kind: 'allowOnce' },
            { optionId: 'no', label: '拒绝', kind: 'deny' }],
    },
};
const hookInput = (cwd, item = barrier) => ({
    hookEventName: 'PermissionRequest', sessionId, requestId: item.interactionId,
    toolName: item.payload.toolName, toolCallId: item.payload.toolCallId, cwd,
    toolInput: item.kind === 'userInput' ? { questions: item.payload.questions } : item.payload.detail,
});
function subscriptionHost(ctx, control) {
    let list, watch, errorHandler, event, revision = 0;
    const accepted = [], api = ctx.sessions;
    function update(pending) {
        control.summary.status = pending ? 'needs_attention' : 'idle';
        event = { sessionId, logEpoch: 'epoch-A', revision: ++revision,
            interactions: pending ? [structuredClone(pending)] : [] };
        watch?.(event);
        list?.({ kind: 'delta', rev: revision, upserted: [control.summary], removed: [] });
    }
    api.onDidChangeList = callback => {
        list = callback;
        callback({ kind: 'snapshot', rev: revision, sessions: [control.summary] });
        return { dispose() { list = undefined; } };
    };
    api.onDidChangeInteractions = (target, callback, error) => {
        assert.deepEqual(target, { sessionId });
        watch = callback;
        errorHandler = error;
        if (control.deny) error({ code: 'forbidden' });
        else if (event) callback(event);
        return { dispose() { watch = undefined; } };
    };
    api.resolveInteraction = async cmd => {
        accepted.push(cmd);
        if (control.lost) throw new Error('lost');
        if (control.stale) return { status: 'stale' };
        update(null);
        return { status: 'accepted' };
    };
    return { accepted, update, disconnect: () => errorHandler({ code: 'unavailable' }), stopped: () => !watch && !list };
}

async function mockQuestions() {
    const { ctx, control } = fixture();
    const host = subscriptionHost(ctx, control);
    const abort = new AbortController();
    const bridge = adapter(ctx, abort.signal);
    const prompt = async item => {
        host.update(item);
        const [row] = await bridge.snapshot();
        assert.equal(row.needsAttention, true);
        return row.interaction;
    };
    let seq = 0;
    const answer = (card, fields) => bridge.handle({ sessionId, targetKey,
        kind: 'answer', interactionId: card.id, offerId: card.offerId, requestId: 'test-' + ++seq, ...fields });
    const first = await prompt(barrier);
    assert.equal(first.questionHeader, decisionQ.header);
    assert.equal(first.optionDescriptions[0], decisionQ.options[0].description);
    assert.equal((await bridge.handle(message('as-text'))).status, 'rejected');
    assert.equal((await answer(first, { allow: true })).status, 'rejected');
    // The summary changed before its list and interaction events arrived.
    control.summary.status = 'idle';
    assert.equal((await answer(first, { text: '过期' })).status, 'rejected');
    host.update(null);
    assert.equal((await answer(first, { text: '保持现状' })).status, 'rejected');
    const next = await prompt(approve);
    assert.equal(next.approvalTarget, 'Read · README.md');
    assert.ok(next.detail.includes('"file_path": "README.md"'));
    assert.equal(next.canReturn, undefined);
    assert.equal(next.deadlineMs, undefined);
    assert.equal((await answer(next, { returnNative: true, allow: true })).status, 'rejected');
    assert.equal((await answer(next, { text: 'yes' })).status, 'rejected');
    assert.equal((await answer(next, { allow: true })).status, 'accepted');
    assert.deepEqual(host.accepted[0].answer, { optionId: 'one' });
    assert.equal((await answer(next, { allow: true })).status, 'rejected');
    const other = { ...approve, interactionId: 'perm_deny' };
    assert.equal((await answer(await prompt(other), { allow: false })).status, 'accepted');
    assert.deepEqual(host.accepted[1].answer, { optionId: 'no' });
    const secondQ = { ...decisionQ, question: '第二项决定', multiSelect: true };
    const multiple = { ...barrier, interactionId: 'perm_multi', payload: {
        ...barrier.payload, questions: [decisionQ, secondQ] } };
    const q1 = await prompt(multiple);
    assert.equal(q1.questionCount, 2);
    assert.equal((await answer(q1, { skip: true })).status, 'accepted');
    assert.equal(host.accepted.length, 2);
    const q2 = (await bridge.snapshot())[0].interaction;
    assert.notEqual(q1.id, q2.id);
    assert.equal(q2.questionIndex, 2);
    assert.equal((await answer(q2, { text: '保持现状，手动处理' })).status, 'accepted');
    assert.equal(host.accepted[2].interactionId, multiple.interactionId);
    assert.equal(host.accepted[2].answer.content.answers[secondQ.question], '保持现状, 手动处理');
    assert.deepEqual(host.accepted[2].answer.content.answer_1, ['保持现状', '手动处理']);
    assert.ok(!('answer_0' in host.accepted[2].answer.content));
    const skipped = await prompt({ ...barrier, interactionId: 'perm_skip' });
    assert.equal((await answer(skipped, { skip: true })).status, 'accepted');
    assert.deepEqual(host.accepted[3].answer, { action: 'decline' });
    const stale = await prompt({ ...barrier, interactionId: 'perm_stale' });
    control.stale = true;
    assert.equal((await answer(stale, { text: '其他' })).status, 'rejected');
    assert.equal((await answer(stale, { text: '其他' })).status, 'rejected');
    control.lost = true;
    const uncertain = await prompt({ ...barrier, interactionId: 'perm_lost' });
    assert.equal((await answer(uncertain, { text: '其他' })).status, 'unknown');
    assert.equal((await answer(uncertain, { text: '其他' })).status, 'rejected');
    for (const payload of [{ ...barrier.payload, sensitive: true },
        { ...barrier.payload, input: { answers: { [decisionQ.question]: '已回答' } } },
        { ...barrier.payload, input: { annotations: { [decisionQ.question]: '原窗口草稿' } } },
        { ...barrier.payload, answerDrafts: { [decisionQ.question]: '原窗口草稿' } },
        { ...barrier.payload, toolName:'ExitPlanMode' },
        { ...barrier.payload, questions: [{ ...decisionQ, options: [{ label: 'A', isSecret: true }] }] },
        { ...approve.payload, detail: { file_path: 'private', isSecret: true } },
        { ...approve.payload, detail: { nested: [{ token: 'abc' }] } },
        { ...approve.payload, detail: { nested: [{ accessToken: 'abc' }] } },
        { ...approve.payload, detail: '{"cookie": "abc"}' },
        { ...approve.payload, detail: { command: '{"secret": "abc"}' } },
        { ...approve.payload, detail: { file_path: '文'.repeat(4096) } },
        { ...approve.payload, options: [approve.payload.options[0], approve.payload.options[2]] },
        { ...approve.payload, detail: { file_path: 'private', token: 'Bearer secret' } }]) {
        assert.equal(await prompt({ kind: payload.kind, payload, interactionId:'perm_blocked' }), undefined);
        assert.equal((await bridge.snapshot())[0].interactionState, 'incompatible');
    }
    assert.equal(control.sent.length, 0);
    assert.equal(host.accepted.length, 6);
    host.update(null);
    await bridge.snapshot();
    control.deny = true;
    assert.equal(await prompt(barrier), undefined);
    bridge.close();
    assert.ok(host.stopped());
    assert.equal(plugin.hooks.PermissionRequest[0].hooks[0].type, 'process');

    const frame = [];
    const run = async (data, response) => review(data, async () => async body => {
        frame.push(body);
        const { requestId } = body.event;
        return { ok: true, requestId, ...response };
    });
    const input = hookInput(process.cwd());
    const original = structuredClone(input);
    const reply = await run(input, { text: '自定义选择' });
    assert.equal(frame[0].provider, 'zcode-review');
    assert.equal(frame[0].event.requestId, first.id);
    assert.deepEqual(input, original);
    assert.deepEqual(JSON.parse(JSON.stringify(reply)), { hookSpecificOutput: {
        hookEventName: 'PermissionRequest', decision: { behavior:'allow',
            updatedInput: { ...original.toolInput, answers: { [decisionQ.question]: '自定义选择' } } } } });
    assert.equal((await run(input, { skip: true })).hookSpecificOutput.decision.behavior, 'deny');
    assert.deepEqual(await run(input, { returnNative: true }), {});
    assert.deepEqual(await run(input, { returnNative: true, skip: true }), {});
    let page = 0;
    assert.deepEqual(await review(hookInput(process.cwd(), multiple), async () => async ({ event }) => ({
        ok: true, requestId: event.requestId, ...(page++ ? { returnNative: true } : { text: '手动处理' }),
    })), {});
    assert.equal(page, 2, 'later handoff must discard earlier answers');
    const read = { ...hookInput(process.cwd(), approve), reason: '核对配置' };
    assert.deepEqual(await run(read, { returnNative: true, allow: true }), {});
    assert.equal(frame.at(-1).event.interaction.approvalTarget, 'Read · README.md');
    assert.ok(frame.at(-1).event.interaction.detail.includes(read.reason));
    const command = 'echo ' + '参数 '.repeat(1280) + '最后一项';
    assert.deepEqual(await run({ ...read, toolName: 'Bash',
        toolInput: { command, file_path: '无关项' } }, { returnNative: true }), {});
    const full = frame.at(-1).event.interaction;
    assert.ok(full.approvalTarget.startsWith('Bash · echo'));
    assert.ok(full.detail.includes(command) && full.detail.includes('无关项'));
    for (const [allow, expected] of [[false, 'deny'], [true, 'allow']]) {
        const decision = (await run(hookInput(process.cwd(), approve), { allow })).hookSpecificOutput.decision;
        assert.equal(decision.behavior, expected);
        assert.ok(!decision.permissionUpdates && !decision.updatedPermissions);
    }
    const initialized = { ...input, toolInput: { ...input.toolInput, answers: {}, annotations: {} } };
    const complete = await run(initialized, { text: '手动处理' });
    assert.equal(complete.hookSpecificOutput.decision.updatedInput.answers[decisionQ.question], '手动处理');
    const empty = [ { ...input, requestId: null }, { ...input, agent_type: 'child' },
        { ...input, hookEventName: 'Stop' }, { ...input, session_id: 'sess_other' },
        { ...input, toolName: 'ExitPlanMode' }, { ...input, toolInput: { ...input.toolInput, answers: { field: '回复' } } },
        { ...input, toolInput: { ...input.toolInput, annotations: { field: { notes: '已填' } } } },
        { ...input, toolInput: { ...input.toolInput, answers: [] } } ];
    const bash = { ...input, toolName: 'Bash', toolInput: { command: 'echo demo' } };
    empty.push({ ...bash, isSecret: true });
    for (const part of [{ isSecret: true }, { sensitive: true }, { nested: [{ token: 'abc' }] },
        { command: 'sk-abcdefghij' }, { command: 'echo ' + '长'.repeat(4096) },
        { nested: { privateKey: 'abc' } }, { command: '{"cookie": "abc"}' }, { longId: 'a'.repeat(49) }]) {
        empty.push({ ...bash, toolInput: { ...bash.toolInput, ...part } });
    }
    const before = frame.length;
    for (const event of empty) assert.deepEqual(await run(event, { text: 'one' }), {});
    assert.equal(frame.length, before);
    for (const result of [{ allow:true }, { requestId: 'wrong', text:'test' }, { ok:false }, {}]) {
        assert.deepEqual(await run(input, result), {});
    }
    assert.deepEqual(await review(input, async () => { throw new Error('offline'); }), {});
    console.log('PASS ZCode 1.4 questions, pages, approval/denial, stale responses, one-shot permission hook and fallthrough.');
}

// No wall-clock sleeps: each timer only requests a new authenticated scan.
async function mockReconnect() {
    const { control } = fixture();
    const pending = new Map(), watches = [], lists = [], submitted = [];
    const timers = {
        setTimeout(fn, delay) { pending.set(fn, delay); return fn; },
        clearTimeout(fn) { pending.delete(fn); },
    };
    let wakes = 0;
    function tick(ms) {
        assert.deepEqual([...pending.values()], [ms]);
        const [fn] = pending.keys();
        pending.delete(fn);
        const before = wakes;
        fn();
        assert.ok(wakes > before);
    }
    const observe = (collection, update, fail) => {
        const watch = { update, fail, closed: false, dispose() { this.closed = true; } };
        collection.push(watch);
        return watch;
    };
    const api = {
        onDidChangeInteractions: (_, update, fail) => observe(watches, update, fail),
        onDidChangeList: (update, fail) => observe(lists, update, fail),
        resolveInteraction: async job => { submitted.push(job); return { status: 'accepted' }; },
    };
    const bridge = subscriptions(api, () => wakes++, timers);
    const sync = () => bridge.sync([control.summary], row => row.workspacePath);
    const event = (item, revision = 1) => ({ sessionId, logEpoch: 'first', revision, interactions: [item] });
    const answer = c => bridge.answer({ sessionId, interactionId: c.id, offerId: c.offerId,
        requestId: 'job', text: '新选项' });
    control.summary.status = 'needs_attention';
    sync();
    watches[0].update(event(barrier));
    const old = bridge.card(sessionId);
    watches[0].fail({ code: 'unavailable' });
    assert.ok(watches[0].closed);
    assert.equal(bridge.card(sessionId), undefined);
    sync();
    assert.equal(watches.length, 1);
    tick(1000);
    assert.equal(watches.length, 1);
    sync();
    watches[1].update(event(barrier));
    const fresh = bridge.card(sessionId);
    assert.equal(old.id, fresh.id);
    assert.notEqual(old.offerId, fresh.offerId);
    watches[0].update(event(approve, 50));
    watches[0].fail({ code: 'forbidden' });
    assert.equal(bridge.card(sessionId), fresh);
    assert.equal(await answer(old), 'rejected');
    assert.equal(await answer(fresh), 'accepted');
    assert.equal(await answer(fresh), 'rejected');
    watches[1].update(event(approve, 2));
    watches[1].fail({ code: 'unavailable' });
    tick(1000);
    sync();
    watches[2].update(event(barrier));
    assert.equal(bridge.card(sessionId), undefined); // already answered
    watches[2].update(event(approve, 2));
    const permission = bridge.card(sessionId);
    control.ref.workspacePath = join(control.ref.workspacePath, 'other');
    sync();
    assert.ok(watches[2].closed);
    watches[2].update(event(approve, 3));
    assert.equal(bridge.card(sessionId), undefined);
    watches[3].update(event(approve));
    assert.notEqual(bridge.card(sessionId).offerId, permission.offerId);
    // A host may classify the exact same payload as sensitive on a later revision.
    watches[3].update(event({ ...approve, isSecret: true }, 2));
    assert.equal(bridge.card(sessionId), undefined);
    watches[3].update(event(approve, 3));
    assert.equal(bridge.card(sessionId).kind, 'approval');
    lists[0].update({ kind: 'delta', rev: 2, upserted: [{ ...control.summary, status: 'idle' }] });
    assert.equal(bridge.card(sessionId), undefined);
    assert.ok(watches[3].closed);
    lists[0].fail({ code: 'unavailable' });
    tick(1000);
    control.summary.status = 'idle';
    sync();
    assert.equal(lists.length, 2);
    lists[0].update({ kind: 'delta', rev: 3, upserted: [{ ...control.summary, status: 'needs_attention' }] });
    assert.equal(bridge.waiting(control.ref), false);
    assert.equal(watches.length, 4);
    control.summary.status = 'running';
    sync();
    for (const delay of [1000, 2000, 4000, 8000]) {
        watches.at(-1).fail({ code: 'unavailable' });
        tick(delay);
        sync();
    }
    watches.at(-1).fail({ code: 'unavailable' });
    sync();
    assert.equal(watches.length, 9);
    assert.equal(pending.size, 0);
    control.summary.status = 'idle';
    sync();
    control.summary.status = 'needs_attention';
    sync();
    watches.at(-1).update(event(approve));
    watches.at(-1).fail({ code: 'not-granted' });
    sync();
    assert.equal(watches.length, 10);
    assert.equal(bridge.card(sessionId), undefined);
    assert.equal(pending.size, 0);
    assert.equal(submitted.length, 1);
    control.summary.status = 'idle';
    sync();
    control.summary.status = 'running';
    sync();
    watches.at(-1).update(event(approve));
    assert.equal(bridge.card(sessionId).kind, 'approval');
    lists[1].fail({ code: 'not-granted' });
    assert.equal(bridge.card(sessionId), undefined);
    sync();
    assert.equal(lists.length, 2);
    assert.equal(watches.length, 11);
    assert.equal(pending.size, 0);
    bridge.close();
    assert.equal(pending.size, 0);
    assert.ok([...watches, ...lists].every(w => w.closed));
    console.log('PASS ZCode subscription backoff, stale callbacks, workspace change, idle, denied and no answer replay.');
}

// Reproduce ZCode's listSessions (storage) vs onDidChangeList (live
// controller) disagreement. In 0.8 the UI said "completed" while waiting.
async function questionOnIdleCatalog() {
    const joke = {
        header: '选笑话', question: '哪个更好笑？选完我接着往下编。', multiSelect: false,
        options: [
            { label: '笑话 1《AI 懂我》', description: 'AI 看穿家庭财政，丈夫输给了一个视频模型' },
            { label: '笑话 2《稳定运行》', description: '三年不重启的服务器，最稳定的部件是怂' },
        ],
    };
    const { ctx, control } = fixture();
    const host = subscriptionHost(ctx, control);
    const stored = structuredClone(control.summary);
    const ask = { ...barrier, interactionId: 'req_joke', payload: { ...barrier.payload,
        input: { questions: [joke], answers: {}, annotations: {} }, schema: { toolName: 'AskUserQuestion' },
        questions: [{ ...joke, options: joke.options.map(opt => ({ ...opt, value: opt.label })) }] } };
    const live = { ...control.ref };
    delete live.project; // Real sessionListPump omits project.
    let changed, revision = 0;
    const snapshot = (address, status = 'needs_attention') => changed({
        kind: 'snapshot', rev: ++revision, sessions: [{ session: address, status }] });
    ctx.sessions.onDidChangeList = fn => {
        changed = fn; snapshot(live);
        return { dispose() {} };
    };
    let opened = [], receipt = { status: 'opened', uiTarget: 'window:1' };
    ctx.sessions.openSession = async input => { opened.push(input); return receipt; };
    control.summary.availableActions.push('openSession');
    stored.availableActions.push('openSession');
    control.visible = [...Array.from({ length: 36 }, (_, i) => ({ ...stored,
        session: { ...control.ref, sessionId: 'sess_older' + i } })), stored];
    host.update(ask);
    const bridge = adapter(ctx, new AbortController().signal);
    const current = async () => (await bridge.snapshot())[0];
    const row = await current();
    assert.equal(row.sessionId, sessionId);
    assert.equal(row.canOpen, true);
    assert.equal(row.status, 'running');
    assert.equal(row.needsAttention, true);
    assert.equal(row.interaction.summary, joke.question);
    assert.deepEqual(row.interaction.options, joke.options.map(x => x.label));
    assert.deepEqual(row.interaction.optionDescriptions, joke.options.map(x => x.description));
    const answer = id => bridge.handle({ kind: 'answer', sessionId, requestId: id, targetKey: row.targetKey,
        interactionId: row.interaction.id, offerId: row.interaction.offerId, text: row.interaction.options[1] });
    assert.equal((await answer('select')).status, 'accepted');
    assert.equal(host.accepted.length, 1);
    assert.equal(host.accepted[0].interactionId, 'req_joke');
    assert.equal(host.accepted[0].answer.content.answers[joke.question], joke.options[1].label);
    assert.equal((await answer('again')).status, 'rejected');
    assert.equal((await bridge.handle(message('stale-as-text'))).status, 'rejected');

    // Same persisted ID in another source/workspace must not wake this task.
    control.visible = [stored];
    for (const patch of [{ workspacePath: resolve('other') }, { sourceServerId: 'other' },
        { workspaceIdentity: 'another-id' }]) {
        snapshot({ ...live, ...patch });
        const stale = await current();
        assert.equal(stale.needsAttention, undefined);
        assert.equal(stale.status, 'done');
    }
    stored.status = 'unknown';
    host.update({ ...ask, interactionId: 'req_denied' });
    control.deny = true;
    snapshot(live);
    const restricted = await current();
    assert.equal(restricted.interaction, undefined);
    assert.equal(restricted.interactionState, 'projectRestricted');
    assert.equal(restricted.needsAttention, true);
    assert.equal(restricted.status, 'running');
    const open = (requestId, extras = {}) => bridge.handle({ kind: 'open', sessionId,
        targetKey: restricted.targetKey, requestId, ...extras });
    assert.equal((await bridge.handle(message('as-text'))).status, 'rejected');
    assert.equal((await open('jump')).status, 'accepted');
    assert.deepEqual(opened, [{ session: control.ref }]);
    assert.equal((await open('jump')).status, 'rejected');
    for (const extras of [{ allow: true }, { text: 'no' }, { skip: true },
        { returnNative: true }, { interactionId: 'req_denied' }, { targetKey: 'deadbeef' }]) {
        assert.equal((await open('mixed-' + Object.keys(extras)[0], extras)).status, 'rejected');
    }
    control.summary.session = { ...control.ref, workspacePath: resolve('other') };
    assert.equal((await open('moved')).status, 'rejected');
    control.summary.session = control.ref;
    control.summary.availableActions.pop();
    assert.equal((await open('revoked')).status, 'rejected');
    assert.equal(opened.length, 1);
    control.summary.availableActions.push('openSession');
    receipt = { status: 'unavailable' };
    assert.equal((await open('missing')).status, 'rejected');
    receipt = undefined;
    assert.equal((await open('no-ack')).status, 'unknown');
    assert.equal((await open('no-ack')).status, 'rejected');
    assert.equal(opened.length, 3);
    assert.equal(host.accepted.length, 1);
    assert.equal(control.sent.length, 0);
    bridge.close();

    delete ctx.sessions.resolveInteraction;
    const oldClient = adapter(ctx, new AbortController().signal);
    const [old] = await oldClient.snapshot();
    assert.equal(old.interactionState, 'unsupported');
    assert.equal(old.status, 'running');
    assert.equal(old.needsAttention, true);
    oldClient.close();
    console.log('PASS ZCode idle catalog plus live waiting, original Chinese choices, scope restriction and verified navigation.');
}

await mockApi();
await questionOnIdleCatalog();
await mockReconnect();
await mockQuestions();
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
    const timeout = setTimeout(() => child.kill(), 65_000);
    const lines = createInterface({ input: child.stdout, crlfDelay: Infinity })[Symbol.asyncIterator]();
    const { ctx, control } = fixture(home);
    const host = subscriptionHost(ctx, control);
    const opened = [];
    control.summary.availableActions.push('openSession');
    ctx.sessions.openSession = async input => { opened.push(input); return { status: 'opened' }; };
    const call = async (op, args = {}, expected = true) => {
        child.stdin.write(JSON.stringify({ op, ...args }) + '\n');
        const line = (await lines.next()).value;
        assert.ok(line, 'Hub did not return a response');
        assert.doesNotMatch(line, /TOOL_OUTPUT|SYSTEM_PROMPT/);
        const data = JSON.parse(line);
        assert.equal(data.ok, expected, data.error);
        return data;
    };
    const wait = async (condition, label) => {
        // Allow a full 12 s long poll plus reconnect and process scheduling.
        const deadline = Date.now() + 17000;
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
            ...['.zcode-plugin/plugin.json', 'extension.mjs', 'sessions.mjs', 'transport.mjs', 'interactions.mjs', 'review.mjs']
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

        // The list and interaction subscriptions must wake an outstanding
        // desktop poll. Simulate the user clicking a question, then explicitly
        // rejecting an unrelated tool operation in the same original thread.
        // Keep listSessions idle like the persisted task in ZCode. Only the
        // live controller and the summary read reflect this question.
        control.visible = [structuredClone(control.summary)];
        host.update(barrier);
        const q = await wait(row => row.status === 'question' && !row.readonly, 'live ZCode question');
        assert.equal(q.id, target.id);
        assert.equal(q.relay, 'interaction');
        assert.equal(q.canOpen, true);
        assert.ok(q.nativeKey);
        await call('openOriginal', { id: q.id, nativeKey: q.nativeKey, text: 'not a reply' }, false);
        await call('openOriginal', { id: q.id, nativeKey: q.nativeKey });
        const navigated = await wait(row => row.nativeOpen === 'accepted', 'navigation to the original task');
        assert.equal(navigated.request, q.request);
        assert.deepEqual(opened, [{ session: control.ref }]);
        assert.equal(host.accepted.length, 0);
        assert.equal(control.sent.length, 1);
        console.log('PASS ZCode openSession authenticated IPC during a live question, no reply or prompt.');
        assert.equal(q.canSkip, true);
        assert.match(q.skipHint, /全部跳过将拒绝/);
        assert.ok(!q.canReturn && !q.deadlineMs);
        await call('returnNative', { id: q.id, request: q.request }, false);
        assert.equal(q.questionHeader, decisionQ.header);
        assert.deepEqual(q.options, decisionQ.options.map(o => o.label));
        assert.deepEqual(q.optionDescriptions, decisionQ.options.map(o => o.description));
        host.disconnect();
        const recovered = await wait(row => row.status === 'question' && !row.readonly &&
            row.request !== q.request, 'fresh ZCode offer after a dropped subscription');
        assert.equal(recovered.id, q.id);
        assert.equal(host.accepted.length, 0);
        await call('send', { id: q.id, request: q.request, text: '过期' }, false);
        await call('send', { id: recovered.id, request: recovered.request, text: recovered.options[0] });
        await wait(row => host.accepted.length && row.relay === 'desktop' && row.canReply, 'question resolved');
        assert.equal(host.accepted[0].interactionId, barrier.interactionId);
        assert.equal(host.accepted[0].answer.action, 'accept');
        assert.equal(host.accepted[0].answer.content.answers[decisionQ.question], '保持现状');
        host.update(approve);
        const approval = await wait(row => row.status === 'approval' && !row.readonly, 'live ZCode permission');
        assert.equal(approval.id, target.id);
        assert.notEqual(approval.request, q.request);
        assert.equal(approval.approvalTarget, 'Read · README.md');
        assert.ok(!approval.canSkip && !approval.canReturn && !approval.deadlineMs);
        await call('returnNative', { id: approval.id, request: approval.request }, false);
        await call('approve', { id: approval.id, request: approval.request, allow: false });
        await wait(row => host.accepted.length === 2 && row.relay === 'desktop' && row.canReply, 'permission answered');
        assert.equal(host.accepted[1].interactionId, approve.interactionId);
        assert.deepEqual(host.accepted[1].answer, { optionId: 'no' });
        assert.equal(control.sent.length, 1, 'answers must never be sent as normal prompts');
        console.log('PASS authenticated native ZCode interaction wake, question and denial with original request IDs.');
        // Run the actual process hook exported by the Rust binary. Native
        // extension callbacks may be unavailable in a normal user project.
        const pluginRoot = join(exportedRoot, marketplace.plugins[0].source);
        const processHook = plugin.hooks.PermissionRequest[0].hooks[0];
        const hook = spawn(process.execPath, processHook.args.map(arg =>
            arg.replace('${ZCODE_PLUGIN_ROOT}', () => pluginRoot)), {
            cwd: home, env, stdio: ['pipe', 'pipe', 'inherit'], windowsHide: true,
        });
        let raw = '';
        hook.stdout.setEncoding('utf8');
        hook.stdout.on('data', s => { raw += s; });
        const stopped = new Promise(resolve => hook.once('close', resolve));
        try {
            hook.stdin.end(JSON.stringify(hookInput(home, { ...barrier, interactionId: 'perm_hook_3' })) + '\n');
            const card = await wait(row => row.status === 'question' && !row.readonly && row.liveHook,
                'exported JS process hook');
            assert.deepEqual(card.options, decisionQ.options.map(o => o.label));
            assert.ok(card.canReturn && card.canSkip);
            assert.match(card.skipHint, /全部跳过将拒绝/);
            assert.ok(card.deadlineMs > Date.now() && card.deadlineMs <= Date.now() + 75000);
            const again = await wait(row => row.request === card.request, 'same JS hook page');
            assert.equal(again.deadlineMs, card.deadlineMs);
            await call('send', { id: card.id, request: card.request, text: '自定义回复' });
            assert.equal(await stopped, 0);
            const decision = JSON.parse(raw).hookSpecificOutput.decision;
            assert.equal(decision.behavior, 'allow');
            assert.deepEqual(decision.updatedInput.answers, { [decisionQ.question]: '自定义回复' });
            assert.equal(control.sent.length, 1);
            assert.equal(host.accepted.length, 2);
            console.log('PASS exported JS permission process via authenticated IPC; exact updatedInput reply.');
        } finally {
            if (hook.exitCode === null) hook.kill();
            await stopped;
        }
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
