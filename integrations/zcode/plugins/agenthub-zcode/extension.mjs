import { randomBytes } from 'node:crypto';
import { setTimeout as delay } from 'node:timers/promises';
import { connect } from './transport.mjs';
import { adapter } from './sessions.mjs';

// Host reload or a single stalled session must not leave an old worker
// making late calls. Cancellation cannot undo a send already handed off.
async function bounded(parent, ms, work) {
    const signal = AbortSignal.any([parent, AbortSignal.timeout(ms)]);
    let abort;
    const end = new Promise((_, reject) => {
        abort = () => reject(signal.reason);
        signal.addEventListener('abort', abort, { once: true });
    });
    try {
        signal.throwIfAborted();
        return await Promise.race([end, work(signal)]);
    } finally {
        signal.removeEventListener('abort', abort);
    }
}

const VERSION = '0.13.0';
const CHANNEL = new Set(['IPC_PROFILE', 'IPC_KEY', 'IPC_CONNECT', 'IPC_AUTH',
    'IPC_TIMEOUT', 'IPC_FRAME', 'IPC_DENIED']);
const STATES = {
    grantRequired: '请在 ZCode 确认会话读写权限。取消后可从启动页的扩展区重新授权。',
    apiUnsupported: '此 ZCode 未提供所需会话接口，请检查扩展版本和授权声明。',
    listFailed: '暂时无法读取 ZCode 会话列表，稍后重试。',
    listTimeout: 'ZCode 会话列表响应超时，稍后重试。',
    loading: '正在核对会话权限和可写任务。',
    online: '已连接，可查看 AgentHub 中的任务接入状态。',
    offline: '尚未连上 AgentHub。请确认已启动并打开本机观察。',
};

function reporter(ctx) {
    let last;
    return (state, code = '') => {
        if (last === state + code) return;
        last = state + code;
        // Never log a raw exception, workspace, title, session ID or prompt.
        const method = ['loading', 'online'].includes(state) ? 'info' : 'warn';
        ctx.log?.[method]?.('AgentHub ' + VERSION + ' ' + code + ' ' + STATES[state]);
    };
}

function listStatus(error) {
    if (error?.code === 'not-granted') return 'grantRequired';
    if (['not-declared', 'incompatible'].includes(error?.code)) return 'apiUnsupported';
    if (error?.name === 'TimeoutError') return 'listTimeout';
    return 'listFailed';
}

// ZCode exposes two independent switches: installation/activation, then the
// user grant. The host alone presents and answers its own consent dialog.
// Only the first ungranted snapshot per activation may ask. Reconnecting,
// declining, or revoking after a successful listing must never trigger it.
async function requestConsent(ctx, signal, wake) {
    if (typeof ctx.grants?.request !== 'function') return;
    // Consent may take minutes. Do not hold up activate(), a poll, or
    // deactivate(). The next snapshot independently rechecks the real grant.
    try {
        signal.throwIfAborted();
        const result = await ctx.grants.request();
        // Only shorten the reconnect delay. A fresh authenticated handshake
        // and successful listSessions are still required before publishing.
        if (!signal.aborted && result?.granted?.includes('sessions.write')) wake.abort();
    } catch {
        // Older or headless hosts can still grant access from their own UI.
    }
}

// One in-flight long poll. The listener is AgentHub, never this extension.
export async function run(ctx, signal, attach = connect) {
    const client = randomBytes(16).toString('hex');
    const base = { provider: 'desktop', agent: 'ZCode', client };
    const report = reporter(ctx);
    let mayAsk = true;
    let retrySignal = signal;
    let pause = 1000;
    let startup = true;
    while (!signal.aborted) {
        let bridge, wakeTimer, polling = false, dirty = false;
        try {
            const call = await attach(signal);
            const ready = await call({ ...base, event: 'ready', version: VERSION });
            const status = async value => {
                report(value);
                if (ready.diagnostics === true && !signal.aborted) {
                    await call({ ...base, event: 'status', status: value, version: VERSION });
                }
            };
            if (startup) {
                startup = false;
                await status('loading');
            }
            // Don't inspect a workspace or request a grant before AgentHub
            // authenticates this launch and accepts observation.
            signal.throwIfAborted();
            // Prompt changes wake the outstanding poll, not a new global scan.
            // A callback may arrive between preparing a row and starting I/O.
            const wake = () => {
                dirty = true;
                if (!polling || wakeTimer || signal.aborted) return;
                wakeTimer = setTimeout(() => {
                    wakeTimer = undefined;
                    if (polling && dirty && !signal.aborted) {
                        void call({ ...base, event: 'wake' }).catch(() => {});
                    }
                }, 45);
            };
            bridge = adapter(ctx, signal, wake);
            let focus = ready.focusSessionId;
            while (!signal.aborted) {
                let sessions;
                dirty = false;
                try {
                    if (['listSessions', 'readSession', 'sendToSession']
                        .some(name => typeof ctx.sessions?.[name] !== 'function')) {
                        throw Object.assign(new Error(), { code: 'incompatible' });
                    }
                    sessions = await bounded(signal, 9000, s => bridge.snapshot(s, focus));
                } catch (error) {
                    if (signal.aborted) break;
                    const reason = listStatus(error);
                    await status(reason);
                    if (reason === 'grantRequired' && mayAsk && !signal.aborted) {
                        mayAsk = false;
                        const wake = new AbortController();
                        retrySignal = AbortSignal.any([signal, wake.signal]);
                        void requestConsent(ctx, signal, wake);
                    }
                    break;
                }
                mayAsk = false;
                signal.throwIfAborted();
                const poll = { ...base, event: 'poll', version: VERSION, sessions };
                if (ready.diagnostics === true) {
                    const { seenCount, diagnostics } = bridge.report?.() ?? {};
                    if (Number.isSafeInteger(seenCount) && seenCount >= 0) poll.seenCount = seenCount;
                    if (Array.isArray(diagnostics) && diagnostics.length) {
                        // Bound by encoded bytes as well as row count. Never
                        // evict a writable session to make room for diagnostics.
                        let room = 255 * 1024 - Buffer.byteLength(JSON.stringify(poll)) - 32;
                        poll.diagnostics = [];
                        for (const { sessionId, reason } of diagnostics.slice(0, 128)) {
                            const item = { sessionId, reason };
                            room -= Buffer.byteLength(JSON.stringify(item)) + 1;
                            if (room < 0) break;
                            poll.diagnostics.push(item);
                        }
                    }
                }
                polling = true;
                if (dirty) wake();
                const response = await call(poll);
                polling = false;
                report('online');
                pause = 1000;
                focus = response.focusSessionId;
                if (response.job) {
                    const ms = response.job.kind === 'history' ? 8000 : 35000;
                    const ack = await bounded(signal, ms, s => bridge.handle(response.job, s));
                    await call({ ...base, event: 'ack', ...ack });
                } else {
                    await delay(150, null, { signal });
                }
            }
        } catch (error) {
            if (signal.aborted) break;
            report('offline', CHANNEL.has(error?.agentHubCode) ? error.agentHubCode : '');
        } finally {
            clearTimeout(wakeTimer);
            bridge?.close();
        }
        if (signal.aborted) break;
        // Retrying a listing rechecks grants. Never retry a prompt.
        await delay(pause, null, { signal: retrySignal }).catch(() => {});
        if (retrySignal.aborted) {
            retrySignal = signal;
            pause = 1000;
        } else pause = Math.min(10000, pause * 2);
    }
}

let worker;
export function activate(ctx) {
    worker?.abort();
    worker = new AbortController();
    void run(ctx, worker.signal).catch(() => ctx.log?.warn?.('AgentHub 本地连接已关闭。'));
}

export function deactivate() {
    worker?.abort();
    worker = undefined;
}
