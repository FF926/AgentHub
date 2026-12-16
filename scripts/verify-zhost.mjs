// Run the real extension entry point against a deterministic host/IPC fixture.
// No installed ZCode, account, user profile, or live conversation is involved.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const json = async file => JSON.parse(await readFile(file, 'utf8'));
const root = new URL('../integrations/zcode/', import.meta.url);
const [entry] = (await json(new URL('.claude-plugin/marketplace.json', root))).plugins;
const plugin = new URL(entry.source + '/', root);
const manifest = await json(new URL('.zcode-plugin/plugin.json', plugin));
assert.equal(manifest.version, entry.version);
const { run, activate, deactivate } = await import(new URL(manifest.extension.main, plugin));
assert.equal(typeof activate, 'function');
assert.equal(typeof deactivate, 'function');

const sensitive = 'PRIVATE HOST ERROR';
const failure = code => Object.assign(new Error(sensitive), { code });
async function simulate({ list, consent, stopAt, legacy = false, offline = false, focus = [] }) {
    const controller = new AbortController();
    const events = [], logs = [], argumentsUsed = [];
    let listings = 0, writes = 0;
    const record = line => logs.push(line);
    const ctx = {
        log: { warn: record, info: record },
        grants: { request: async (...args) => {
            argumentsUsed.push(args);
            return consent?.();
        } },
        sessions: list && {
            listSessions: async () => list(++listings),
            readSession: async () => { throw new Error(sensitive); },
            sendToSession: async () => { writes++; },
        },
    };
    const attach = async () => async frame => {
        if (offline) {
            setImmediate(() => controller.abort());
            throw Object.assign(new Error(sensitive), { agentHubCode: 'IPC_AUTH' });
        }
        events.push(frame);
        if (stopAt(frame, listings)) controller.abort();
        const response = { ok: true };
        if (frame.event === 'ready' && !legacy) response.diagnostics = true;
        if (['ready', 'poll'].includes(frame.event)) response.focusSessionId = focus.shift();
        return response;
    };
    let timedOut = false;
    const deadline = setTimeout(() => {
        timedOut = true;
        controller.abort();
    }, 6000);
    try { await run(ctx, controller.signal, attach); }
    finally { clearTimeout(deadline); }
    const sequence = events.map(frame => frame.status ?? frame.event);
    assert.equal(timedOut, false, sequence.join(' '));
    assert.equal(writes, 0);
    assert.doesNotMatch(JSON.stringify([logs, events]), /PRIVATE HOST ERROR/);
    for (const frame of events) assert.equal(frame.version, manifest.version);
    for (const args of argumentsUsed) assert.deepEqual(args, []);
    return { events, sequence, logs, listings, prompts: argumentsUsed.length };
}

const denied = () => { throw failure('not-granted'); };
const available = () => ({ sessions: [] });
const onPoll = frame => frame.event === 'poll';
async function approval() {
    let confirmed = false;
    const { sequence, prompts } = await simulate({
        list: () => confirmed ? available() : denied(),
        consent: () => { confirmed = true; return { granted: ['sessions.write'] }; },
        stopAt: onPoll,
    });
    assert.deepEqual(sequence, ['ready', 'loading', 'grantRequired', 'ready', 'poll']);
    assert.equal(prompts, 1);
}

async function cancelled(consent) {
    const { sequence, prompts } = await simulate({
        list: denied, consent,
        stopAt: (frame, count) => frame.status === 'grantRequired' && count === 2,
    });
    assert.deepEqual(sequence, ['ready', 'loading', 'grantRequired', 'ready', 'grantRequired']);
    assert.equal(prompts, 1);
}

async function revoked() {
    const { sequence, prompts } = await simulate({
        list: count => count === 1 ? available() : denied(),
        stopAt: (frame, count) => frame.status === 'grantRequired' && count === 3,
    });
    assert.deepEqual(sequence, ['ready', 'loading', 'poll', 'grantRequired', 'ready', 'grantRequired']);
    assert.equal(prompts, 0);
}

async function incompatibleOrFailed(list, expected) {
    const { sequence, prompts } = await simulate({ list, stopAt: frame => frame.status === expected });
    assert.deepEqual(sequence, ['ready', 'loading', expected]);
    assert.equal(prompts, 0);
}

async function focusedLookup() {
    const { events } = await simulate({
        list: available, focus: ['sess_first', 'sess_second'],
        stopAt: (frame, count) => onPoll(frame) && count === 3,
    });
    const polls = events.filter(onPoll);
    assert.deepEqual(polls.map(frame => frame.seenCount), [1, 1, 0]);
    assert.deepEqual(polls.map(frame => frame.diagnostics), [
        [{ sessionId: 'sess_first', reason: 'unavailable' }],
        [{ sessionId: 'sess_second', reason: 'unavailable' }],
        undefined, // no retained focus after the original window closes
    ]);
    assert.ok(polls.every(frame => frame.sessions.length === 0));
}

await Promise.all([
    focusedLookup(),
    approval(),
    cancelled(() => ({ granted: [] })),
    cancelled(() => new Promise(() => {})), // unanswered dialog never blocks shutdown
    cancelled(() => ({ granted: ['sessions.write'] })), // only an actual listing permits a poll
    revoked(),
    incompatibleOrFailed(undefined, 'apiUnsupported'),
    incompatibleOrFailed(() => { throw failure('not-declared'); }, 'apiUnsupported'),
    incompatibleOrFailed(() => { throw failure('host-unavailable'); }, 'listFailed'),
    incompatibleOrFailed(() => { throw new DOMException(sensitive, 'TimeoutError'); }, 'listTimeout'),
]);
const legacy = await simulate({ legacy: true, list: available, stopAt: onPoll });
assert.deepEqual(legacy.sequence, ['ready', 'poll']);
assert.ok(!('diagnostics' in legacy.events.at(-1)) && !('seenCount' in legacy.events.at(-1)));
const offline = await simulate({ offline: true, list: denied });
assert.equal(offline.listings, 0);
assert.equal(offline.prompts, 0);
assert.match(offline.logs.join(' '), /IPC_AUTH/);
console.log('ZCode host entry, consent, diagnostics and legacy IPC checks passed.');
