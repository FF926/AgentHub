// Mirror the per-launch challenge/response protocol in src/ipc.rs. No TCP,
// shell commands, external service or token in the plugin configuration.
import { createHmac, randomBytes, timingSafeEqual } from 'node:crypto';
import { constants } from 'node:fs';
import { lstat, open } from 'node:fs/promises';
import { createConnection } from 'node:net';
import { isAbsolute, join } from 'node:path';

const MAX = 256 * 1024;
const windows = process.platform === 'win32';
const invalid = () => new Error('AgentHub local channel unavailable');

function privateOwner(meta) {
    return windows || (meta.uid === process.geteuid() && (meta.mode & 0o077) === 0);
}

async function channel() {
    const base = windows ? process.env.LOCALAPPDATA : process.env.HOME;
    if (!base || !isAbsolute(base)) throw invalid();
    const dir = join(base, windows ? 'AgentHub' : '.agenthub');
    const folder = await lstat(dir);
    if (!folder.isDirectory() || !privateOwner(folder)) throw invalid();

    const path = join(dir, 'channel');
    if (!(await lstat(path)).isFile()) throw invalid();
    const file = await open(path, constants.O_RDONLY |
        (windows ? 0 : constants.O_NOFOLLOW | constants.O_NONBLOCK));
    try {
        const info = await file.stat();
        if (!info.isFile() || info.size !== 32 || !privateOwner(info)) throw invalid();
        const key = Buffer.alloc(32);
        if ((await file.read(key, 0, key.length, 0)).bytesRead !== 32) throw invalid();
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
    const message = Buffer.from(JSON.stringify(payload));
    const deadline = setTimeout(() => stream.destroy(invalid()), 22_000);
    const stop = () => stream.destroy();
    const mac = (role, a, b) => createHmac('sha256', key).update(role).update(a).update(b).digest();
    try {
        if (message.length > MAX || signal.aborted) throw invalid();
        signal.addEventListener('abort', stop, { once: true });
        const iter = stream[Symbol.asyncIterator]();
        let chunk = Buffer.alloc(0);
        const read = async (n) => {
            const out = Buffer.alloc(n);
            let offset = 0;
            while (offset < n) {
                if (!chunk.length) {
                    const part = await iter.next();
                    if (part.done || signal.aborted) throw invalid();
                    chunk = part.value;
                }
                const len = Math.min(chunk.length, n - offset);
                chunk.copy(out, offset, 0, len);
                offset += len;
                chunk = chunk.subarray(len);
            }
            return out;
        };
        const a = await read(32);
        const b = randomBytes(32);
        stream.write(Buffer.concat([b, mac('client', a, b)]));
        if (!timingSafeEqual(await read(32), mac('server', a, b)) || signal.aborted) throw invalid();
        const size = Buffer.alloc(4);
        size.writeUInt32BE(message.length);
        stream.write(Buffer.concat([size, message]));
        const length = (await read(4)).readUInt32BE(0);
        if (length < 2 || length > MAX) throw invalid();
        const response = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(await read(length)));
        if (signal.aborted || response?.ok !== true) throw invalid();
        return response;
    } finally {
        signal.removeEventListener('abort', stop);
        clearTimeout(deadline);
        stream.destroy();
    }
}

export async function connect(signal) {
    // Keep this launch's key for the entire ready / poll / ack cycle. A new
    // desktop instance must opt in again before seeing any session data.
    const { key, socket } = await channel();
    return value => {
        signal.throwIfAborted();
        return exchange(createConnection(socket), key, value, signal);
    };
}
