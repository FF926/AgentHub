// Mirror the per-launch challenge/response protocol in src/ipc.rs. No TCP,
// shell commands, external service or token in the plugin configuration.
import { createHmac, randomBytes, timingSafeEqual } from 'node:crypto';
import { constants } from 'node:fs';
import { lstat, open } from 'node:fs/promises';
import { createConnection } from 'node:net';
import { homedir } from 'node:os';
import { isAbsolute, join } from 'node:path';

const MAX = 256 * 1024;
const windows = process.platform === 'win32';
// Never forward a system error that can contain paths or pipe names to
// the host's log. Only this fixed stage code may leave the transport.
const invalid = agentHubCode => Object.assign(new Error('AgentHub local channel unavailable'), { agentHubCode });

function privateOwner(meta) {
    return windows || (meta.uid === process.geteuid() && (meta.mode & 0o077) === 0);
}

function profile() {
    // Some child hosts supply the current user's home but strip LOCALAPPDATA.
    // Do not probe other profiles, or fall back from a custom location.
    let base = windows ? process.env.LOCALAPPDATA : process.env.HOME;
    if (base == null) {
        const home = homedir();
        base = windows ? join(home, 'AppData', 'Local') : home;
    }
    if (!base || !isAbsolute(base)) throw invalid('IPC_PROFILE');
    return join(base, windows ? 'AgentHub' : '.agenthub');
}

async function channel(dir) {
    const folder = await lstat(dir);
    if (!folder.isDirectory() || !privateOwner(folder)) throw invalid('IPC_KEY');

    const path = join(dir, 'channel');
    if (!(await lstat(path)).isFile()) throw invalid('IPC_KEY');
    const file = await open(path, constants.O_RDONLY |
        (windows ? 0 : constants.O_NOFOLLOW | constants.O_NONBLOCK));
    try {
        const info = await file.stat();
        if (!info.isFile() || info.size !== 32 || !privateOwner(info)) throw invalid('IPC_KEY');
        const key = Buffer.alloc(32);
        if ((await file.read(key, 0, key.length, 0)).bytesRead !== 32) throw invalid('IPC_KEY');
        const socket = windows
            ? '\\\\.\\pipe\\AgentHub-' + createHmac('sha256', key).update('pipe name').digest('hex')
            : join(dir, 'hub.sock');
        return { key, socket };
    } finally {
        await file.close();
    }
}

// Four fixed-size reads. A named pipe or Unix socket may split any read.
export async function exchange(stream, key, payload, signal) {
    let stage = 'IPC_FRAME';
    const deadline = setTimeout(() => {
        stage = 'IPC_TIMEOUT';
        stream.destroy();
    }, payload.provider === 'zcode-review' ? 77_000 : 22_000);
    const stop = () => stream.destroy();
    const mac = (role, a, b) => createHmac('sha256', key).update(role).update(a).update(b).digest();
    try {
        const message = Buffer.from(JSON.stringify(payload));
        if (message.length > MAX || signal.aborted) throw invalid(stage);
        signal.addEventListener('abort', stop, { once: true });
        const iter = stream[Symbol.asyncIterator]();
        let chunk = Buffer.alloc(0);
        const read = async (n) => {
            const out = Buffer.alloc(n);
            let offset = 0;
            while (offset < n) {
                if (!chunk.length) {
                    const part = await iter.next();
                    if (part.done || signal.aborted) throw invalid(stage);
                    chunk = part.value;
                }
                const len = Math.min(chunk.length, n - offset);
                chunk.copy(out, offset, 0, len);
                offset += len;
                chunk = chunk.subarray(len);
            }
            return out;
        };
        stage = 'IPC_CONNECT';
        const a = await read(32);
        stage = 'IPC_AUTH';
        const b = randomBytes(32);
        stream.write(Buffer.concat([b, mac('client', a, b)]));
        if (!timingSafeEqual(await read(32), mac('server', a, b)) || signal.aborted) throw invalid(stage);
        stage = 'IPC_FRAME';
        const size = Buffer.alloc(4);
        size.writeUInt32BE(message.length);
        stream.write(Buffer.concat([size, message]));
        const length = (await read(4)).readUInt32BE(0);
        if (length < 2 || length > MAX) throw invalid(stage);
        const response = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(await read(length)));
        if (response?.ok === false) stage = 'IPC_DENIED';
        if (signal.aborted || response?.ok !== true) throw invalid(stage);
        return response;
    } catch {
        throw invalid(stage);
    } finally {
        signal.removeEventListener('abort', stop);
        clearTimeout(deadline);
        stream.destroy();
    }
}

export async function connect(signal) {
    // Keep this launch's key for the entire ready / poll / ack cycle. A new
    // desktop instance must opt in again before seeing any session data.
    const dir = profile();
    const { key, socket } = await channel(dir).catch(() => { throw invalid('IPC_KEY'); });
    return value => {
        signal.throwIfAborted();
        let stream;
        try { stream = createConnection(socket); }
        catch { throw invalid('IPC_CONNECT'); }
        return exchange(stream, key, value, signal);
    };
}
