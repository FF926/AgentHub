// ZCode sessions API 1.4, rows protocol 4. The host only exposes interactions
// in this extension's own projects. Ordinary ZCode projects may instead offer
// their *own* PermissionRequest hook (review.mjs). Never answer with a prompt.
import { createHash, randomBytes } from 'node:crypto';

const hidden = /[\u0000-\u0009\u000b-\u001f\u007f-\u009f\u061c\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]/;
const privateText = /bearer |(?:authorization|cookie|token|secret|access_?key|private_?key)[\\'"\s]*[=:]|api[_-]?key|passw(?:or)?d|access_token|refresh_token|client_secret|private key-----|ghp_|github_pat_|sk-proj-|sk-ant-|xoxb-|\bsk-[a-z0-9_-]{10}|[a-z0-9_-]{49}|密钥|私钥|密码|验证码/i;
const plain = (value, max) => typeof value === 'string' && value.trim().length > 0 &&
    value.length <= max && !hidden.test(value) && !privateText.test(value);
const identifier = s => typeof s === 'string' && s.length > 0 && s.length <= 200 && !/[\s\u0000-\u001f]/.test(s);
const record = x => x && typeof x === 'object' && !Array.isArray(x);
// The list pump does not include project. Compare the entire host/task
// address here; a submission must still match the catalog's full project.
const address = ref => JSON.stringify([ref.kind, ref.sourceServerId, ref.workspacePath,
    ref.workspaceIdentity, ref.sessionId]);
const hash = value => createHash('sha256').update(JSON.stringify(value)).digest('hex').slice(0, 32);

// Never forward a nested secret, including fields serialized as JSON where
// the quotes would otherwise mask key names from the plain-text detector.
export function sensitive(value, depth = 0) {
    if (!value || typeof value !== 'object') return false;
    if (depth > 16) return true;
    return Object.entries(value).some(([key, child]) =>
        /^(?:sensitive|isSecret)$/i.test(key) && child != null && child !== false ||
        /^(?:authorization|cookie|token|secret|api[_-]?key|password|passwd|access_?token|refresh_?token|client_?secret|access_?key|private_?key)$/i.test(key) ||
        sensitive(child, depth + 1));
}

export function unanswered(input) {
    return record(input) && ['answers','annotations'].every(k =>
        input[k] == null || (record(input[k]) && Object.keys(input[k]).length === 0));
}

// Use the host request identity, never the title or text, so both ways of
// observing the very same question yield a single actionable notification.
export function cardsFor(sessionId, requestId, toolCallId, payload) {
    if (!identifier(requestId) || !identifier(toolCallId) || !record(payload) ||
        sensitive(payload) || payload.origin) return;
    const id = index => hash([sessionId, requestId, toolCallId, index]);
    if (payload.kind === 'permission') {
        if (!plain(payload.toolName, 96) || !plain(payload.summary, 400) ||
            /^(AskUserQuestion|ExitPlanMode|EnterPlanMode)$/i.test(payload.toolName) ||
            !record(payload.detail) && typeof payload.detail !== 'string') return;
        const args = typeof payload.detail === 'string' ? payload.detail :
            JSON.stringify(payload.detail, null, 2);
        // Only the target caption may be abbreviated, by the receiving UI.
        // Keep the exact parameters together or leave the decision in ZCode.
        if (!plain(args, 4096)) return;
        const reason = payload.reason;
        if (reason != null && reason !== '' && !plain(reason, 4096)) return;
        const detail = [payload.toolName, payload.summary, reason, args].filter(Boolean).join('\n\n');
        if (detail.length > 4096) return;
        const field = /^(Bash|PowerShell)$/i.test(payload.toolName) ? 'command' : 'file_path';
        const object = payload.detail[field];
        const target = typeof object === 'string' && object.trim() ? object : payload.summary;
        return [{ id: id(1), kind: 'approval', summary: payload.summary, detail,
            approvalTarget: payload.toolName + ' · ' + target,
            questionHeader: payload.toolName, options: [], optionDescriptions: [],
            canText: false, canSkip: false, questionIndex: 1, questionCount: 1 }];
    }
    if (payload.kind !== 'userInput' || payload.toolName !== 'AskUserQuestion') return;
    // An unanswered form can contain empty annotation/answer objects.
    // Do not overwrite prefilled answers or native per-question drafts.
    if (payload.input && !unanswered(payload.input) || payload.answerDrafts &&
        (!record(payload.answerDrafts) || Object.keys(payload.answerDrafts).length)) return;
    const { questions } = payload;
    if (!Array.isArray(questions) || !questions.length || questions.length > 4 ||
        new Set(questions.map(q => q?.question)).size !== questions.length) return;
    const cards = [];
    for (const q of questions) {
        if (!plain(q?.question, 460) || !plain(q.header, 96) || !Array.isArray(q.options) ||
            !q.options.length || q.options.length > 8 || q.sensitive || q.isSecret ||
            ['__proto__', 'constructor', 'prototype'].includes(q.question)) return;
        const options = [], optionDescriptions = [];
        for (const opt of q.options) {
            if (!plain(opt?.label, 96) || opt.label.trim() !== opt.label ||
                opt.label.includes('\n') || options.includes(opt.label) ||
                (opt.value !== undefined && opt.value !== opt.label)) return;
            const description = [opt.description, opt.preview].filter(Boolean).join('\n');
            if (description && !plain(description, 1024)) return;
            options.push(opt.label);
            optionDescriptions.push(description);
        }
        const detail = [q.question, ...(q.multiSelect ? ['可多选，在其他回答中用逗号分隔各项。'] : []),
            ...options.map((label, i) => label + '  ' + optionDescriptions[i])].join('\n');
        if (detail.length > 4000) return;
        const index = cards.length + 1;
        cards.push({ id: id(index), kind: 'question', summary: q.question, detail,
            options, optionDescriptions, questionHeader: q.header, canText: true,
            canSkip: true, questionIndex: index, questionCount: questions.length });
    }
    return cards;
}

// Match ZCode's ElicitationDialog. AskUserQuestion is optional. Don't
// manufacture a preference for a skipped question.
export function contentFor(questions, answers) {
    const content = { answers: Object.create(null) };
    for (const [i, q] of questions.entries()) {
        const text = answers[i];
        if (!text) continue;
        const selected = q.multiSelect && !q.options.some(o => o.label === text)
            ? text.split(/[,，]/).map(x => x.trim()).filter(Boolean) : [text];
        const values = selected.length ? selected : [text];
        content.answers[q.question] = values.join(', ');
        content['answer_' + i] = q.multiSelect ? values : text;
        if (questions.length === 1) content.answer = content.answer_0;
    }
    return content;
}

export function answerFor(card, reply) {
    // Only the process hook can hand off ({}). resolveInteraction must
    // never receive a command, even from a mixed or stale response.
    if (Object.hasOwn(reply, 'returnNative')) return;
    if (card.kind === 'approval') {
        if (typeof reply.allow !== 'boolean' || reply.skip || reply.text) return;
        return reply.allow;
    }
    if (reply.allow != null) return;
    if (reply.skip === true && !reply.text) return null;
    if (reply.skip || typeof reply.text !== 'string' || !reply.text.trim() ||
        Buffer.byteLength(reply.text) > 32768 || reply.text.includes('\0')) return;
    return reply.text.trim();
}

function nativeReview(sessionId, item) {
    const p = item?.payload;
    if (!p || p.kind !== item.kind || item.sensitive || item.isSecret) return;
    const cards = cardsFor(sessionId, item.interactionId, p.toolCallId, p);
    if (!cards) return;
    // Keep the stable card id for cross-channel deduplication. A separate
    // offer id binds a click to this exact subscription and form revision.
    const offerId = randomBytes(16).toString('hex');
    for (const card of cards) card.offerId = offerId;
    const review = { cards, interactionId: item.interactionId, question: 0, answers: [] };
    if (p.kind === 'permission') {
        const choices = p.options;
        if (!Array.isArray(choices)) return;
        const find = kind => choices.filter(c => c?.kind === kind);
        const yes = find('allowOnce'), no = find('deny');
        if (yes.length !== 1 || no.length !== 1) return;
        const ids = [yes[0].optionId, no[0].optionId];
        if (ids.some(id => !identifier(id) || ['fullAccess','allowAndSwitchGuarded'].includes(id) ||
            choices.filter(c => c?.optionId === id).length !== 1)) return;
        review.options = ids;
    } else review.questions = p.questions;
    return review;
}

// This is an event subscription, never a poll of all the chat histories.
// Stay within ZCode's limit of eight live session mirrors per plugin.
export function subscriptions(api, wake, timers = globalThis) {
    const active = new Map(), answered = new Set(), live = new Map();
    const canReview = typeof api?.onDidChangeInteractions === 'function' &&
        typeof api.resolveInteraction === 'function';
    const status = item => item.status === 'needs_attention' ? item.status :
        live.get(address(item.session)) ?? item.status;
    const waiting = ref => live.get(address(ref)) === 'needs_attention';
    const list = {};
    let closed = false;
    const dispose = sub => { try { sub?.dispose(); } catch { /* already disposed */ } };
    function stop(state) {
        const current = state.current;
        state.current = undefined;
        state.review = undefined;
        if (state.timer !== undefined) timers.clearTimeout(state.timer);
        dispose(current?.subscription);
    }
    // Only retry a subscription. Wake the existing authenticated poll so a
    // fresh catalog confirms workspace, rights and liveness before reattaching.
    function subscribe(state, attach, update) {
        if (closed || state.current || state.ended || state.timer !== undefined) return;
        const lease = {};
        state.current = lease;
        const valid = () => !closed && state.current === lease;
        const fail = reason => {
            if (!valid()) return;
            stop(state);
            if (state === list) live.clear();
            else state.reason = reason?.code === 'forbidden' ? 'projectRestricted' :
                ['not-declared', 'incompatible'].includes(reason?.code) ? 'unsupported' :
                reason?.code === 'invalid-input' ? 'incompatible' : 'unavailable';
            // Permission failures and bad protocol events need user or host
            // action. In particular, normal projects can return 'forbidden'.
            const attempt = state.attempt ?? 0;
            const permanent = ['forbidden', 'not-granted', 'not-declared', 'incompatible',
                'invalid-input', 'permission-denied', 'unauthorized'].includes(reason?.code);
            if (permanent && state === list) close(); // no catalog authorization
            if (permanent || attempt >= 4) {
                state.ended = true;
            } else {
                state.attempt = attempt + 1;
                state.timer = timers.setTimeout(() => {
                    state.timer = undefined;
                    if (!closed) wake();
                }, 1000 * 2 ** attempt);
                state.timer.unref?.();
            }
            wake();
        };
        const receive = event => {
            if (!valid()) return;
            if (!update(event, lease)) return fail({ code: 'invalid-input' });
            // A snapshot immediately followed by a disconnect must not
            // create an infinite loop of first-attempt retries.
            if (lease.received) state.attempt = 0;
            lease.received = true;
        };
        try {
            lease.subscription = attach(receive, fail);
            if (!valid()) dispose(lease.subscription); // synchronous failure
        } catch (err) { fail(err); }
    }
    function remove(ref) {
        const id = ref.sessionId;
        const state = active.get(id);
        if (state?.address === address(ref)) {
            active.delete(id);
            stop(state);
            wake();
        }
        live.delete(address(ref));
    }
    function changed(event, lease) {
        if (!event || !['snapshot', 'delta'].includes(event.kind)) return false;
        if (Number.isSafeInteger(event.rev)) {
            if (event.rev <= lease.revision) return true;
            lease.revision = event.rev;
        }
        const previous = new Map(live);
        if (event.kind === 'snapshot') live.clear();
        for (const ref of event.removed ?? []) if (ref?.sessionId) remove(ref);
        for (const row of (event.sessions ?? event.upserted ?? [])) {
            const ref = row?.session;
            if (ref?.kind !== 'app' || !ref.sessionId) continue;
            if (row.archived || !['running', 'needs_attention'].includes(row.status)) remove(ref);
            else live.set(address(ref), row.status);
        }
        if (live.size !== previous.size || [...live].some(([k,v]) => previous.get(k) !== v)) wake();
        return true;
    }
    function observe(id, state) {
        subscribe(state, (update, fail) => api.onDidChangeInteractions({ sessionId: id }, update, fail),
            (event, lease) => {
                if (event?.sessionId !== id || typeof event.logEpoch !== 'string' ||
                    !Number.isSafeInteger(event.revision) || !Array.isArray(event.interactions)) return false;
                if (event.logEpoch === lease.epoch && event.revision <= lease.revision) return true;
                const old = state.review;
                const incoming = event.interactions[0];
                const fingerprint = incoming && hash([event.logEpoch, incoming.interactionId, incoming.kind,
                    incoming.sensitive, incoming.isSecret, incoming.payload]);
                lease.epoch = event.logEpoch;
                lease.revision = event.revision;
                if (fingerprint === lease.fingerprint && !state.reason) return true;
                lease.fingerprint = fingerprint;
                const oldReason = state.reason;
                state.review = incoming && nativeReview(id, incoming);
                state.reason = incoming && !state.review ? 'incompatible' : undefined;
                if (state.review && answered.has(state.review.cards[0].id)) state.review = undefined;
                if (old || state.review || oldReason !== state.reason) wake();
                return true;
            });
    }
    function watchList() {
        if (closed) return;
        if (typeof api.onDidChangeList === 'function') {
            subscribe(list, (update, fail) => api.onDidChangeList(update, fail), changed);
        }
    }
    function sync(candidates, targetKey) {
        watchList();
        if (closed || !canReview) return;
        // listSessions reports persisted task state (often idle/unknown while
        // the host is blocked). onDidChangeList is the live controller view.
        // Treat its waiting signal as a reason to subscribe, never as an answer.
        const priority = row => status(row) === 'needs_attention';
        const desired = new Map(candidates.filter(row => ['running', 'needs_attention'].includes(status(row)))
            .sort((a,b) => Number(priority(b)) - Number(priority(a))).slice(0, 8)
            .map(row => [row.session.sessionId, row.session]));
        for (const [id, state] of active) {
            if (!desired.has(id) || state.key !== targetKey(desired.get(id))) {
                active.delete(id);
                stop(state);
            }
        }
        for (const [id,ref] of desired) {
            if (!active.has(id)) active.set(id, { key: targetKey(ref), address: address(ref) });
            observe(id, active.get(id));
        }
    }
    const card = id => {
        const current = active.get(id)?.review;
        return current?.cards[current.question];
    };
    async function answer(job) {
        const id = job.sessionId;
        const review = active.get(id)?.review;
        const question = card(id);
        if (!question || question.id !== job.interactionId || question.offerId !== job.offerId) return 'rejected';
        const choice = answerFor(question, job);
        if (choice === undefined) return 'rejected';
        let answer;
        if (review.options) {
            answer = { optionId: review.options[choice ? 0 : 1] };
        } else {
            review.answers.push(choice);
            review.question++;
            if (review.question < review.cards.length) {
                wake();
                return 'accepted'; // one page recorded; only the final page resolves the request
            }
            answer = review.answers.some(Boolean) ?
                { action: 'accept', content: contentFor(review.questions, review.answers) } :
                { action: 'decline' };
        }
        active.get(id).review = undefined;
        answered.add(review.cards[0].id);
        if (answered.size > 512) answered.delete(answered.values().next().value);
        try {
            const result = await api.resolveInteraction({ sessionId: id, requestId: job.requestId,
                interactionId: review.interactionId, answer });
            // 'accepted' means the host accepted the command. ZCode may have
            // already settled the question from another surface.
            if (result?.status === 'accepted') return 'accepted';
            if (result?.status === 'stale') return 'rejected';
        } catch { /* never auto-resend after a lost reply */ }
        return 'unknown';
    }
    function close() {
        closed = true;
        stop(list);
        for (const state of active.values()) stop(state);
        active.clear();
        live.clear();
    }
    const reason = id => !canReview ? 'unsupported' :
        active.has(id) ? active.get(id).reason ?? 'waiting' : 'unavailable';
    return { sync, watchList, card, answer, close, waiting, status, reason };
}
