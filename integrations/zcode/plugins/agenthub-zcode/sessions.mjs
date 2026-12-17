// ZCode extension API 1.3+, sessions protocol 1. The host owns the session
// and enforces permissions. Navigation is independent of submitting any answer.
import { createHash } from 'node:crypto';
import { basename, isAbsolute } from 'node:path';
import { subscriptions } from './interactions.mjs';

const SECRET = /bearer |authorization:|cookie:|api[_-]?key|passw(?:or)?d|access_token|refresh_token|client_secret|token[=:]|private key-----|ghp_|github_pat_|sk-proj-|sk-ant-|xoxb-|sk-[a-z0-9_-]{10}|[a-z0-9_-]{49}|密钥|私钥|密码|验证码/i;
const SID = /^(?:sess|session)_[A-Za-z0-9._-]+$/;
const validId = id => typeof id === 'string' && id.length <= 128 && SID.test(id) && !id.includes('..');
const MAX_ROWS = 32;
const MAX_PAYLOAD = 246 * 1024; // leave space for the IPC envelope
const size = obj => Buffer.byteLength(JSON.stringify(obj)) + 1;
const identity = r => JSON.stringify([r.kind, r.sourceServerId, r.sessionId,
    r.workspacePath, r.workspaceIdentity, r.project?.projectId, r.project?.sourceServerId]);
const targetKey = ref => createHash('sha256').update(identity(ref)).digest('hex').slice(0, 32);
const same = (current, expected) => current?.kind === 'app' && identity(current) === identity(expected);

function display(raw, max) {
    if (typeof raw !== 'string' || !raw.length) return '';
    if (SECRET.test(raw)) return '已隐藏可能含有敏感信息的消息';
    const s = raw.replace(/[\0-\x08\x0b-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]/g, '').trim();
    if (s.length <= max) return s;
    const chars = Array.from(s.slice(0, 2 * max + 2));
    return chars.length <= max ? s : chars.slice(0, max - 1).join('') + '…';
}

// The current App session catalog normally contains only top-level tasks.
// If a host also exposes descendants, check ancestry on both the list and
// the fresh summary used immediately before dispatch. Forks are independent.
function delegated(item, id, task) {
    if (item.isSubagent || item.isSubAgent || item.is_subagent) return true;
    if (['subagent_child', 'workflow_child', 'nested_workflow_child', 'selection_side_chat'].includes(task)) return true;
    if (['fork', 'interactive', 'workflow_parent'].includes(task)) return false;
    return ['parentId', 'parentID', 'parent_id', 'parentSessionId', 'parentSessionID',
        'parent_session_id', 'rootSessionId', 'rootSessionID', 'root_session_id']
        .some(k => typeof item[k] === 'string' && item[k].trim() && item[k] !== id);
}

// Do not register paths from another OS. In particular win32.isAbsolute('/tmp')
// accepts a drive-relative path which the native listener rejects.
function workspace(cwd) {
    return typeof cwd === 'string' && cwd.length <= 4096 && isAbsolute(cwd) &&
        !/[\0-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]/.test(cwd) &&
        (process.platform !== 'win32' || /^(?:[A-Za-z]:[\\/]|[\\/]{2}[^\\/]+[\\/][^\\/]+)/.test(cwd));
}

function restriction(row) {
    const ref = row?.session;
    if (ref?.kind !== 'app' || !validId(ref.sessionId)) return 'unsupportedId';
    const task = row?.taskType ?? row?.task_type ?? ref?.taskType ?? ref?.task_type;
    if (delegated(row, ref.sessionId, task) || delegated(ref, ref.sessionId, task)) return 'child';
    if (row.archived) return 'archived';
    // App discovery advertises remote sources with an empty action list.
    if (Array.isArray(row.availableActions) && !row.availableActions.length) return 'remote';
    if (!Array.isArray(row.availableActions) || !row.availableActions.includes('readSession') ||
        !row.availableActions.includes('sendToSession')) return 'readonly';
    if (!workspace(ref.workspacePath)) return 'workspace';
    return '';
}

function checked(condition) {
    if (!condition) throw new Error('ZCode target unavailable');
}

// Slow optional reads must not cost every other session its writable lease.
async function within(ms, promise) {
    let timer;
    const timeout = new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error('ZCode lookup timed out')), ms);
    });
    try { return await Promise.race([promise, timeout]); }
    finally { clearTimeout(timer); }
}

// Messages are paginated oldest first. A first page alone is not a preview
// of the current conversation. Keep the newest bounded tail across pages.
async function tail(sessions, ref, limit, signal, pages) {
    let cursor;
    const cursors = new Set();
    const messages = [];
    let more = false;
    let bytes = 0;
    for (let i = 0; i < pages; i++) {
        signal.throwIfAborted();
        const result = await sessions.readSession({ session: ref, view: 'messages', limit: 160,
            ...(cursor ? { cursor } : {}) });
        signal.throwIfAborted();
        checked(result.view === 'messages' && same(result.session, ref) &&
            Array.isArray(result.messages) && result.messages.length <= 160);
        for (const m of result.messages) {
            if (m?.role !== 'user' && m?.role !== 'assistant') continue;
            const text = display(m.text, 8192);
            if (!text || /^<(?:think(?:ing)?|system-reminder)>/i.test(text)) continue;
            const row = { role: m.role, text, at: 0 }; // no per-message time in protocol 1
            bytes += size(row);
            messages.push(row);
            while (messages.length > limit || bytes > MAX_PAYLOAD) {
                bytes -= size(messages.shift());
                more = true;
            }
        }
        if (!result.nextCursor) return { messages, more };
        cursor = result.nextCursor;
        checked(typeof cursor === 'string' && !cursors.has(cursor));
        cursors.add(cursor);
    }
    // Never pass a truncated prefix off as recent history.
    throw new Error('ZCode history exceeds read budget');
}

function preview(messages) {
    const lastUser = messages.findLast(m => m.role === 'user');
    const lastAssistant = messages.findLast(m => m.role === 'assistant');
    return {
        lastUser: display(lastUser?.text, 280),
        lastAssistant: display(lastAssistant?.text, 280),
    };
}

export function adapter(ctx, owner, wake = () => {}) {
    const api = ctx.sessions;
    const reviews = subscriptions(api, wake);
    const canOpen = item => typeof api.openSession === 'function' &&
        item.availableActions.includes('openSession');
    const previews = new Map();
    const used = new Set();
    let offered = new Map();
    let report = { seenCount: 0, diagnostics: [] };

    async function snapshot(signal = owner, focusSessionId) {
        signal.throwIfAborted();
        const { sessions } = await api.listSessions({ limit: 128 });
        checked(Array.isArray(sessions));
        signal.throwIfAborted();
        const catalog = new Map();
        for (const item of sessions) {
            const id = item?.session?.sessionId;
            if (!validId(id)) continue;
            // Duplicate IDs from different sources cannot be resolved by ID.
            // Keep descendants hidden even in a duplicate group.
            const previous = catalog.get(id);
            if (previous?.reason === 'child') continue;
            const reason = restriction(item);
            catalog.set(id, { item, reason: previous && reason !== 'child' ? 'ambiguous' : reason });
        }
        const diagnostics = [];
        const candidates = [];
        let skipped = 0;
        const diagnose = (sessionId, reason) => {
            if (reason === 'child') return;
            skipped++;
            if (diagnostics.length < 128) diagnostics.push({ sessionId, reason });
        };
        const consider = (id, { item, reason }) => {
            if (reason) diagnose(id, reason);
            else if (candidates.length >= MAX_ROWS) diagnose(id, 'limit');
            else candidates.push(item);
        };
        // The user may be reading an older task from local history. Prioritize
        // that exact ID, even outside the discovery page. Never retry a denied,
        // ambiguous or delegated catalog entry through a different selector.
        if (validId(focusSessionId)) {
            if (catalog.has(focusSessionId)) {
                consider(focusSessionId, catalog.get(focusSessionId));
                catalog.delete(focusSessionId);
            } else {
                try {
                    const result = await within(1500, api.readSession({ sessionId: focusSessionId, view: 'summary' }));
                    if (result?.view !== 'summary' || result.summary?.session?.sessionId !== focusSessionId) {
                        diagnose(focusSessionId, 'missing');
                    } else consider(focusSessionId, { item: result.summary, reason: restriction(result.summary) });
                } catch (error) {
                    if (error?.code === 'not-granted') throw error;
                    diagnose(focusSessionId, error?.code === 'forbidden' ? 'permission' : 'unavailable');
                }
            }
        }
        signal.throwIfAborted();
        // A synchronous list snapshot can immediately promote a pending task
        // beyond the 32-item preview cap. Asynchronous events wake the poll.
        reviews.watchList();
        // Don't let the 32-item preview cap suppress a new pending question.
        for (const [id, entry] of catalog) {
            if (reviews.status(entry.item) === 'needs_attention') {
                consider(id, entry);
                catalog.delete(id);
            }
        }
        for (const [id, entry] of catalog) consider(id, entry);
        reviews.sync(candidates, targetKey);

        const projects = new Map();
        const optional = [];
        if (candidates.length && api.listProjects) {
            optional.push((async () => {
                const result = await api.listProjects({});
                for (const row of result.projects) {
                    const { sourceServerId, projectId } = row.project;
                    projects.set(JSON.stringify([sourceServerId, projectId]), display(row.title, 100));
                }
            })());
        }
        const previewSignal = AbortSignal.any([signal, AbortSignal.timeout(1000)]);
        let reads = 4;
        for (const item of candidates) {
            const ref = item.session;
            const revision = JSON.stringify([identity(ref), item.updatedAt, reviews.status(item)]);
            const cached = previews.get(ref.sessionId);
            if (cached?.revision === revision) continue;
            previews.delete(ref.sessionId);
            if (!reads) continue;
            reads--;
            // A late read can only update this revision, never another target.
            const entry = { revision, value: {} };
            previews.set(ref.sessionId, entry);
            optional.push(tail(api, ref, 12, previewSignal, 3).then(page => {
                entry.value = preview(page.messages);
            }));
        }
        if (optional.length) {
            // Ordinary preview failures do not invalidate the catalog. A
            // revoked host grant does, even if the catalog was just read.
            const batch = optional.map(p => p.catch(error => {
                if (error?.code === 'not-granted') throw error;
            }));
            try { await within(250, Promise.all(batch)); }
            catch (error) { if (error?.code === 'not-granted') throw error; }
        }
        signal.throwIfAborted();
        const targets = new Map();
        const rows = [];
        let budget = MAX_PAYLOAD;
        for (const item of candidates) {
            const ref = item.session;
            const { sessionId, workspacePath: cwd } = ref;
            const state = reviews.status(item);
            const row = {
                sessionId, cwd, targetKey: targetKey(ref),
                title: display(item.title, 160),
                project: projects.get(JSON.stringify([ref.sourceServerId, ref.project?.projectId])) ||
                    display(basename(cwd), 100) || 'ZCode',
                updated: Math.max(0, Math.floor(Date.parse(item.updatedAt) / 1000) || 0),
                status: ['idle', 'done', 'completed', 'finished'].includes(state) ? 'done' :
                    ['error', 'failed'].includes(state) ? 'error' :
                    ['cancelled', 'canceled', 'aborted', 'interrupted'].includes(state) ? 'stale' : 'running',
                ...previews.get(sessionId)?.value,
            };
            if (canOpen(item)) row.canOpen = true;
            const interaction = reviews.card(sessionId);
            if (interaction) row.interaction = interaction;
            if (interaction || reviews.status(item) === 'needs_attention') {
                row.needsAttention = true;
                row.status = 'running';
                if (!interaction) row.interactionState = reviews.reason(sessionId);
            }
            const bytes = size(row);
            if (bytes > budget) {
                diagnose(sessionId, 'limit');
                continue;
            }
            budget -= bytes;
            rows.push(row);
            targets.set(sessionId, { ref, canOpen: !!row.canOpen, waiting: !!row.needsAttention });
        }
        for (const id of previews.keys()) if (!targets.has(id)) previews.delete(id);
        report = { seenCount: targets.size + skipped, diagnostics };
        offered = targets;
        return rows;
    }

    async function handle(job, signal = owner) {
        const { kind, sessionId, requestId, text } = job;
        const target = offered.get(sessionId);
        const ref = target?.ref;
        const response = { sessionId, requestId, status: 'rejected' };
        if (!ref || job.targetKey !== targetKey(ref) || !['send', 'history', 'answer', 'open'].includes(kind) || typeof requestId !== 'string' ||
            !requestId.trim() || requestId.length > 256 || used.has(requestId)) return response;
        used.add(requestId);
        if (used.size > 512) used.delete(used.values().next().value);
        try {
            signal.throwIfAborted();
            // Re-resolve by the host's ID, compare origin and workspace, then
            // pass the complete immutable reference to the native operation.
            const result = await api.readSession({ sessionId, view: 'summary' });
            checked(result.view === 'summary' && !restriction(result.summary) && same(result.summary.session, ref));
            signal.throwIfAborted();
            if (kind === 'open') {
                // App-control navigation accepts a full session reference.
                // No generated prompt, no window IDs and no permission answer.
                checked(target.canOpen && canOpen(result.summary) && offered.get(sessionId) === target &&
                    !['text', 'allow', 'skip', 'returnNative', 'offerId', 'interactionId'].some(k => Object.hasOwn(job, k)));
                response.status = 'unknown'; // A lost ack must not replay navigation.
                const receipt = await api.openSession({ session: ref });
                response.status = receipt?.status === 'opened' ? 'accepted' :
                    receipt?.status === 'unavailable' ? 'rejected' : 'unknown';
                return response;
            }
            if (kind === 'history') {
                const n = Number.isInteger(job.limit) ? Math.min(256, Math.max(1, job.limit)) : 32;
                const page = await tail(api, ref, n, signal, 24);
                const cached = previews.get(sessionId);
                if (cached && n >= 12) previews.set(sessionId, { ...cached, value: preview(page.messages) });
                return { ...response, status: 'accepted', ...page };
            }

            if (kind === 'answer') {
                checked(['running', 'needs_attention'].includes(result.summary.status));
                response.status = await reviews.answer(job);
                return response;
            }
            // Never put a pending form answer into the normal message queue.
            checked(!target.waiting && result.summary.status !== 'needs_attention' && !reviews.waiting(ref) &&
                !reviews.card(sessionId));
            checked(typeof text === 'string' && text.trim() && !text.includes('\0') &&
                Buffer.byteLength(text) <= 32768);
            response.status = 'unknown'; // an exception now may mean a lost acknowledgement
            previews.delete(sessionId);
            const receipt = await api.sendToSession({ session: ref, requestId, prompt: text });
            if (receipt.requestId === requestId && same(receipt.session, ref) &&
                same(receipt.operation?.session, ref) && receipt.operation.sessionId === sessionId) {
                if (receipt.admission === 'accepted') response.status = 'accepted';
                if (receipt.admission === 'rejected') response.status = 'rejected';
            }
        } catch { /* never echo host errors or prompts, never reroute a request */ }
        return response;
    }

    return { snapshot, handle, close: reviews.close, report: () => report };
}
