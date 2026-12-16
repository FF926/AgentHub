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

// One in-flight long poll. The listener is AgentHub, never this extension.
export async function run(ctx, signal, attach = connect) {
    const client = randomBytes(16).toString('hex');
    const base = { provider: 'desktop', agent: 'ZCode', client };
    let pause = 1000;
    while (!signal.aborted) {
        try {
            const call = await attach(signal);
            await call({ ...base, event: 'ready' });
            // A new authenticated desktop must opt into watching before even
            // titles or previews are acquired. Cache lifetime = connection.
            const bridge = adapter(ctx, signal);
            while (!signal.aborted) {
                const sessions = await bounded(signal, 9000, s => bridge.snapshot(s));
                const response = await call({ ...base, event: 'poll', sessions });
                pause = 1000;
                if (response.job) {
                    const ms = response.job.kind === 'history' ? 8000 : 35000;
                    const ack = await bounded(signal, ms, s => bridge.handle(response.job, s));
                    await call({ ...base, event: 'ack', ...ack });
                } else {
                    await delay(150, null, { signal });
                }
            }
        } catch {
            if (signal.aborted) break;
            // Also covers disabled observation, missing grants and restarts.
            // Never retry a prompt, ask for elevated access or log content.
            await delay(pause, null, { signal }).catch(() => {});
            pause = Math.min(10000, pause * 2);
        }
    }
}

let worker;
export function activate(ctx) {
    worker?.abort();
    worker = new AbortController();
    void run(ctx, worker.signal).catch(() => ctx.log?.warn('AgentHub 本地连接已关闭。'));
}

export function deactivate() {
    worker?.abort();
    worker = undefined;
}
