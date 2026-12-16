//! Narrow RFC 6455 client for the local Codex control socket. There is no
//! HTTP server, remote URL, cookie, compression, or auth-token handling.
use serde_json::Value;
use std::io::{self, BufRead, Read, Write};
const MAX: usize = 2 * 1024 * 1024;
fn require(v: bool) -> io::Result<()> {
    if v {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}
fn b64(v: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(32);
    for chunk in v.chunks(3) {
        let mut bytes = [0; 4];
        bytes[1..chunk.len() + 1].copy_from_slice(chunk);
        let n = u32::from_be_bytes(bytes);
        for i in 0..4 {
            s.push(if i > chunk.len() {
                '='
            } else {
                A[(n >> (18 - 6 * i) & 63) as usize] as char
            });
        }
    }
    s
}

// RFC 6455 §4.2.2 requires the SHA-1 digest of a fixed 60-byte handshake
// string. This is only a protocol upgrade check, never an access check.
fn accept(nonce: &str) -> String {
    debug_assert_eq!(nonce.len(), 24);
    let mut data = [0u8; 128];
    data[..24].copy_from_slice(nonce.as_bytes());
    data[24..60].copy_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    data[60] = 0x80;
    data[120..].copy_from_slice(&480u64.to_be_bytes());
    let mut state = [
        0x67452301u32,
        0xefcdab89,
        0x98badcfe,
        0x10325476,
        0xc3d2e1f0,
    ];
    for block in data.as_chunks::<64>().0 {
        let mut words = [0u32; 80];
        for (i, bytes) in block.as_chunks::<4>().0.iter().enumerate() {
            words[i] = u32::from_be_bytes(*bytes);
        }
        for i in 16..80 {
            words[i] = (words[i - 3] ^ words[i - 8] ^ words[i - 14] ^ words[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (i, w) in words.into_iter().enumerate() {
            let (k, f) = match i {
                0..=19 => (0x5a827999, (b & c) | (!b & d)),
                20..=39 => (0x6ed9eba1, b ^ c ^ d),
                40..=59 => (0x8f1bbcdc, (b & c) | (b & d) | (c & d)),
                _ => (0xca62c1d6, b ^ c ^ d),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(k)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(w);
            [a, b, c, d, e] = [next, a, b.rotate_left(30), c, d];
        }
        for (word, delta) in state.iter_mut().zip([a, b, c, d, e]) {
            *word = word.wrapping_add(delta);
        }
    }
    b64(&state.map(u32::to_be_bytes).concat())
}

pub(super) fn start(w: &mut impl Write) -> io::Result<String> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| io::ErrorKind::Other)?;
    let key = b64(&random);
    write!(w, "GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n\r\n")?;
    w.flush()?;
    Ok(accept(&key))
}

pub(super) fn handshake(input: &mut impl BufRead, expected: &str) -> io::Result<()> {
    let mut limited = input.take(8192);
    let mut line = String::new();
    limited.read_line(&mut line)?;
    require(line.starts_with("HTTP/1.1 101 "))?;
    let (mut accepted, mut upgraded, mut connection) = (false, false, false);
    loop {
        line.clear();
        limited.read_line(&mut line)?;
        if line == "\r\n" {
            break;
        }
        let (k, v) = line.split_once(':').ok_or(io::ErrorKind::InvalidData)?;
        let v = v.trim();
        match k.to_ascii_lowercase().as_str() {
            "sec-websocket-accept" => {
                require(!accepted && v == expected)?;
                accepted = true;
            }
            "upgrade" => upgraded = v.eq_ignore_ascii_case("websocket"),
            "connection" => {
                connection = v
                    .split(',')
                    .any(|s| s.trim().eq_ignore_ascii_case("upgrade"))
            }
            "sec-websocket-extensions" | "sec-websocket-protocol" => {
                return Err(io::ErrorKind::InvalidData.into())
            }
            _ => {}
        }
    }
    require(accepted && upgraded && connection)
}

pub(super) fn send(out: &mut impl Write, opcode: u8, mut data: Vec<u8>) -> io::Result<()> {
    require(data.len() <= MAX)?;
    out.write_all(&[0x80 | opcode])?;
    match data.len() {
        n @ 0..=125 => out.write_all(&[0x80 | n as u8])?,
        n @ 126..=65535 => {
            out.write_all(&[0xfe])?;
            out.write_all(&(n as u16).to_be_bytes())?;
        }
        n => {
            out.write_all(&[0xff])?;
            out.write_all(&(n as u64).to_be_bytes())?;
        }
    }
    let mut mask = [0; 4];
    getrandom::fill(&mut mask).map_err(|_| io::ErrorKind::Other)?;
    out.write_all(&mask)?;
    for (i, byte) in data.iter_mut().enumerate() {
        *byte ^= mask[i % 4];
    }
    out.write_all(&data)?;
    out.flush()
}

pub(super) enum Frame {
    Ready,
    Json(Value),
    Ping(Vec<u8>),
}
pub(super) fn read(
    mut input: impl Read,
    mut post: impl FnMut(Frame) -> io::Result<()>,
) -> io::Result<()> {
    let mut body = Vec::new();
    let mut continuing = false;
    loop {
        let mut h = [0u8; 2];
        input.read_exact(&mut h)?;
        require(h[0] & 0x70 == 0 && h[1] & 0x80 == 0)?;
        let last = h[0] & 0x80 != 0;
        let op = h[0] & 15;
        let size = match h[1] {
            126 => {
                let mut n = [0; 2];
                input.read_exact(&mut n)?;
                u16::from_be_bytes(n) as u64
            }
            127 => {
                let mut n = [0; 8];
                input.read_exact(&mut n)?;
                u64::from_be_bytes(n)
            }
            n => n as u64,
        };
        if op >= 8 {
            require(last && size <= 125)?;
            let mut payload = vec![0; size as usize];
            input.read_exact(&mut payload)?;
            match op {
                8 => return Ok(()),
                9 => post(Frame::Ping(payload))?,
                10 => {}
                _ => return Err(io::ErrorKind::InvalidData.into()),
            }
            continue;
        }
        require((if continuing { op == 0 } else { op == 1 }) && size <= (MAX - body.len()) as u64)?;
        let old = body.len();
        body.resize(old + size as usize, 0);
        input.read_exact(&mut body[old..])?;
        continuing = !last;
        if last {
            let value: Value = serde_json::from_slice(&body)?;
            require(value.is_object())?;
            post(Frame::Json(value))?;
            body = Vec::new();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rfc_handshake_and_strict_headers() {
        let nonce = b64(b"the sample nonce");
        let digest = accept(&nonce);
        assert_eq!(digest, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        let data=format!("HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {digest}\r\n\r\n");
        handshake(&mut data.as_bytes(), &digest).unwrap();
        assert!(handshake(&mut data.as_bytes(), "different").is_err());
    }
    #[test]
    fn reassemble_interrupted_text_and_refuse_unbounded_lengths() {
        let input = [1, 1, b'{', 0x89, 1, b'x', 0x80, 1, b'}', 0x88, 0];
        let mut seen = 0;
        read(&input[..], |frame| {
            seen += 1;
            match frame {
                Frame::Json(v) => assert!(v.is_object()),
                Frame::Ping(v) => assert_eq!(v, b"x"),
                _ => panic!("unexpected"),
            };
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, 2);
        let bomb = [0x81, 127, 0, 0, 0, 0, 255, 255, 255, 255];
        assert!(read(&bomb[..], |_| panic!("unexpected")).is_err());
    }
}
