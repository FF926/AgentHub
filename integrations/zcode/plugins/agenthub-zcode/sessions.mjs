// ZCode extension API 1.3+, sessions protocol 1. The host owns the session
// and enforces permissions. We never open, clone, resume or approve a session.
import { createHash } from 'node:crypto';
import { posix, win32 } from 'node:path';

const SECRET = /bearer |authorization:|cookie:|api[_-]?key|passw(?:or)?d|access_token|refresh_token|client_secret|token[=:]|private key-----|ghp_|github_pat_|sk-proj-|sk-ant-|xoxb-|sk-[a-z0-9_-]{10}|[a-z0-9_-]{49}|密钥|私钥|密码|验证码/i;
const SID = /^(?:sess|session)_[A-Za-z0-9_-]+$/;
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

function usable(row) {
    const ref = row?.session;
    const task = row?.taskType ?? row?.task_type ?? ref?.taskType ?? ref?.task_type;
    return ref?.kind === 'app' && typeof ref.sessionId === 'string' &&
        ref.sessionId.length <= 128 && SID.test(ref.sessionId) &&
        typeof ref.workspacePath === 'string' && ref.workspacePath.length <= 4096 &&
        !/[\0-\x1f\u202a-\u202e\u2066-\u2069]/.test(ref.workspacePath) &&
        (posix.isAbsolute(ref.workspacePath) || win32.isAbsolute(ref.workspacePath)) &&
        !delegated(row, ref.sessionId, task) && !delegated(ref, ref.sessionId, task) &&
        !row.archived && Array.isArray(row.availableActions) &&
        row.availableActions.includes('readSession') && row.availableActions.includes('sendToSession');
}

function checked(condition) {
    if (!condition) throw new Error('ZCode target unavailable');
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

export function adapter(ctx, owner) {
    const api = ctx.sessions;
    const previews = new Map();
    const used = new Set();
    let offered = new Map();

    async function snapshot(signal = owner) {
        signal.throwIfAborted();
        const { sessions } = await api.listSessions({ limit: 64 });
        checked(Array.isArray(sessions));
        const projects = new Map();
        if (api.listProjects) {
            try {
                const result = await api.listProjects({});
                for (const row of result.projects) {
                    const { sourceServerId, projectId } = row.project;
                    projects.set(JSON.stringify([sourceServerId, projectId]), display(row.title, 100));
                }
            } catch { /* directory name is still available */ }
        }
        const counts = new Map();
        for (const { session: ref } of sessions) {
            counts.set(ref.sessionId, (counts.get(ref.sessionId) || 0) + 1);
        }
        const targets = new Map();
        const rows = [];
        let budget = MAX_PAYLOAD;
        let reads = 4;
        for (const item of sessions) {
            signal.throwIfAborted();
            const ref = item.session;
            if (!usable(item) || counts.get(ref.sessionId) !== 1) continue;
            const { sessionId, workspacePath: cwd } = ref;
            const revision = JSON.stringify([identity(ref), item.updatedAt, item.status]);
            // Read only a few changed previews per poll. Detailed history is
            // fetched separately when the user opens a specific conversation.
            if (previews.get(sessionId)?.revision !== revision && reads > 0) {
                reads--;
                let value = {};
                try { value = preview((await tail(api, ref, 12, signal, 3)).messages); }
                catch { /* listing and sending can work without a transcript */ }
                previews.set(sessionId, { revision, value });
            }
            const row = {
                sessionId, cwd, targetKey: targetKey(ref),
                title: display(item.title, 160),
                project: projects.get(JSON.stringify([ref.sourceServerId, ref.project?.projectId])) ||
                    display(win32.basename(cwd), 100) || 'ZCode',
                updated: Math.max(0, Math.floor(Date.parse(item.updatedAt) / 1000) || 0),
                status: ['running', 'needs_attention'].includes(item.status) ? 'running' : 'done',
                ...(previews.get(sessionId)?.revision === revision ? previews.get(sessionId).value : {}),
            };
            if (size(row) > budget) break;
            budget -= size(row);
            rows.push(row);
            targets.set(sessionId, ref);
            if (rows.length >= MAX_ROWS) break;
        }
        for (const id of previews.keys()) if (!targets.has(id)) previews.delete(id);
        offered = targets;
        return rows;
    }

    async function handle(job, signal = owner) {
        const { kind, sessionId, requestId, text } = job;
        const ref = offered.get(sessionId);
        const response = { sessionId, requestId, status: 'rejected' };
        if (!ref || job.targetKey !== targetKey(ref) || !['send', 'history'].includes(kind) || typeof requestId !== 'string' ||
            !requestId.trim() || requestId.length > 256 || used.has(requestId)) return response;
        used.add(requestId);
        if (used.size > 512) used.delete(used.values().next().value);
        try {
            signal.throwIfAborted();
            // Re-resolve by the host's ID, compare origin and workspace, then
            // pass the complete immutable reference to the native operation.
            const result = await api.readSession({ sessionId, view: 'summary' });
            checked(result.view === 'summary' && usable(result.summary) && same(result.summary.session, ref));
            signal.throwIfAborted();
            if (kind === 'history') {
                const n = Number.isInteger(job.limit) ? Math.min(256, Math.max(1, job.limit)) : 32;
                const page = await tail(api, ref, n, signal, 24);
                const cached = previews.get(sessionId);
                if (cached && n >= 12) cached.value = preview(page.messages);
                return { ...response, status: 'accepted', ...page };
            }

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

    return { snapshot, handle };
}
