// ZCode's process hook is a separate, one-shot responder. No stdin data goes
// on the command line; the host kills this process if its UI responds first.
import { isAbsolute } from 'node:path';
import { cardsFor, contentFor, answerFor, sensitive, unanswered } from './interactions.mjs';
import { connect } from './transport.mjs';

const object = x => x && typeof x === 'object' && !Array.isArray(x);
const result = decision => ({ hookSpecificOutput: { hookEventName: 'PermissionRequest', decision } });
const nonempty = s => typeof s === 'string' && s.trim();
const fields = (obj, a, b) => {
    const x = obj[a], y = obj[b];
    if (x !== undefined && y !== undefined && JSON.stringify(x) !== JSON.stringify(y)) {
        throw new Error('inconsistent event');
    }
    return x ?? y;
};

function allowedTool(name, input) {
    switch (name) {
        case 'Read': return nonempty(input.file_path);
        case 'Write': return nonempty(input.file_path) && typeof input.content === 'string';
        case 'Edit': return nonempty(input.file_path) && typeof input.old_string === 'string' &&
            typeof input.new_string === 'string';
        case 'Bash': case 'PowerShell': return nonempty(input.command);
        default: return false;
    }
}

export async function review(data, attach = connect) {
    try {
        if (!object(data) || fields(data, 'hookEventName','hook_event_name') !== 'PermissionRequest' ||
            data.origin || data.parentSessionId || data.parent_session_id || data.parentId ||
            data.isSubagent || data.isSubAgent ||
            data.is_subagent || data.mcp_server || data.sensitive || data.isSecret || data.approvalMode === 'user-once' ||
            data.agent_type || data.agentName || !isAbsolute(data.cwd)) return {};
        const sessionId = fields(data, 'sessionId', 'session_id');
        const requestId = fields(data, 'requestId', 'request_id');
        const toolCallId = fields(data, 'toolCallId', 'tool_use_id');
        const toolName = fields(data, 'toolName', 'tool_name');
        const input = fields(data, 'toolInput', 'tool_input');
        if (typeof sessionId !== 'string' || sessionId.length > 128 || sessionId.includes('..') ||
            !/^(?:sess|session)_[A-Za-z0-9._-]+$/.test(sessionId) || !object(input) || sensitive(input)) return {};
        const ask = toolName === 'AskUserQuestion';
        // No MCP forms, plan-mode transitions, full-access grants, edits of
        // existing answers, or approval of an operation we cannot render.
        if (ask ? !unanswered(input) || input.sensitive ||
            Object.keys(input).some(k => !['questions','metadata','answers','annotations'].includes(k)) :
            !allowedTool(toolName, input)) return {};
        const payload = ask ? { kind: 'userInput', toolName, questions: input.questions } :
            { kind: 'permission', toolName, summary: toolName + ' 请求本次授权', detail: input, reason: data.reason };
        const cards = cardsFor(sessionId, requestId, toolCallId, payload);
        if (!cards) return {};
        const signal = AbortSignal.timeout(78_000 * cards.length);
        const send = await attach(signal);
        const answers = [];
        for (const interaction of cards) {
            const event = { sessionId, cwd: data.cwd, requestId: interaction.id, interaction };
            const reply = await send({ provider: 'zcode-review', event });
            if (!reply?.ok || reply.requestId !== event.requestId || signal.aborted) return {};
            const value = answerFor(interaction, reply);
            if (value === undefined) return {};
            if (!ask) return result(value ? { behavior: 'allow' } :
                { behavior: 'deny', message: '用户拒绝了本次请求。' });
            answers.push(value);
        }
        if (!answers.some(Boolean)) return result({ behavior: 'deny', message: '用户跳过了本次提问。' });
        // hookSpecificOutput.updatedInput is checked by the strict tool schema:
        // unlike resolveInteraction it must not include answer_0 or answer.
        const decision = result({ behavior: 'allow',
            updatedInput: { ...input, answers: contentFor(input.questions, answers).answers } });
        // Do not let a truncated stdout be mistaken for a decision.
        return Buffer.byteLength(JSON.stringify(decision)) <= 32000 ? decision : {};
    } catch { return {}; } // Original client remains responsible.
}

async function main() {
    try {
        const parts = [];
        let size = 0;
        for await (const chunk of process.stdin) {
            size += chunk.length;
            if (size > 256 * 1024) return {};
            parts.push(chunk);
        }
        const raw = new TextDecoder('utf8', { fatal: true }).decode(Buffer.concat(parts));
        return await review(JSON.parse(raw));
    } catch { return {}; }
}
if (process.argv[2] === '--permission-request') {
    process.stdout.on('error', () => { process.exitCode = 1; });
    process.stdout.write(JSON.stringify(await main()) + '\n');
}
