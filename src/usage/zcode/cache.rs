//! Read only ZCode's short-lived usage snapshots, without opening, locking or
//! repairing its running Chromium database. Only the newest LevelDB journal is
//! eligible. After compaction an absent entry needs a visit to ZCode's Usage tab.
//! See ZCode packages/ui/src/lib/usageEntitlementCache.ts and LevelDB doc/log_format.md.
use super::{checked_file, user_dir};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, env, fs, io::Read, path::PathBuf};

const PREFIX: &str = "zcode:usage-entitlement:subscription-v2:";
const MAX_LOG: u64 = 8 * 1024 * 1024;
const BLOCK: usize = 32768;
type Snapshots = HashMap<[u8; 32], Value>;

fn location() -> Option<PathBuf> {
    let path = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let dir = path("ZCODE_DESKTOP_SESSION_DATA_DIR").or_else(|| {
        let base = path("ZCODE_DESKTOP_USER_DATA_DIR").or_else(|| {
            let home = user_dir()?;
            #[cfg(windows)]
            let app = path("APPDATA").unwrap_or_else(|| home.join("AppData/Roaming"));
            #[cfg(target_os = "macos")]
            let app = home.join("Library/Application Support");
            #[cfg(not(any(target_os = "macos", windows)))]
            let app = path("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
            Some(app.join("ZCode"))
        })?;
        Some(base.join("session"))
    })?;
    Some(dir.join("Local Storage/leveldb"))
}

pub(super) fn read() -> Option<Vec<Value>> {
    let dir = location()?;
    let log = fs::read_dir(dir)
        .ok()?
        .take(512)
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension()? != "log" {
                return None;
            }
            let number = p.file_stem()?.to_str()?.parse::<u64>().ok()?;
            Some((number, p))
        })
        .max_by_key(|e| e.0)?
        .1;
    let mut file = checked_file(&log, MAX_LOG)?;
    let size = file.metadata().ok()?.len();
    let mut block = [0u8; BLOCK];
    let mut snapshots = Snapshots::new();
    let mut pending = None;
    let mut remaining = size as usize;
    while remaining > 0 {
        let n = remaining.min(BLOCK);
        file.read_exact(&mut block[..n]).ok()?;
        records(&block[..n], &mut pending, &mut snapshots)?;
        remaining -= n;
    }
    if pending.is_some() || file.metadata().ok()?.len() != size {
        return None;
    }
    Some(snapshots.into_values().collect())
}

// Masked CRC32C covers the record type and body. Never publish a partially
// appended or damaged record as a current allowance.
fn checksum(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut t = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut n = i as u32;
            let mut j = 0;
            while j < 8 {
                n = if n & 1 == 1 {
                    (n >> 1) ^ 0x82f63b78
                } else {
                    n >> 1
                };
                j += 1;
            }
            t[i] = n;
            i += 1;
        }
        t
    };
    let crc = bytes
        .iter()
        .fold(u32::MAX, |c, &b| (c >> 8) ^ TABLE[((c as u8) ^ b) as usize]);
    (!crc).rotate_right(15).wrapping_add(0xa282ead8)
}

fn records(mut bytes: &[u8], pending: &mut Option<Vec<u8>>, out: &mut Snapshots) -> Option<()> {
    while bytes.len() >= 7 {
        let stored = u32::from_le_bytes(bytes[..4].try_into().ok()?);
        let len = u16::from_le_bytes(bytes[4..6].try_into().ok()?) as usize;
        if stored == 0 && bytes.iter().all(|&b| b == 0) {
            return Some(());
        }
        let rec = bytes.get(6..7 + len)?;
        if checksum(rec) != stored {
            return None;
        }
        let (kind, body) = rec.split_first()?;
        match *kind {
            1 if pending.is_none() => batch(body, out)?,
            2 if pending.is_none() => *pending = Some(body.to_vec()),
            3 | 4 => {
                let buffer = pending.as_mut()?;
                if buffer.len() + body.len() > MAX_LOG as usize {
                    return None;
                }
                buffer.extend_from_slice(body);
                if *kind == 4 {
                    batch(buffer, out)?;
                    *pending = None;
                }
            }
            _ => return None,
        }
        bytes = &bytes[7 + len..];
    }
    bytes.iter().all(|&b| b == 0).then_some(())
}

fn field<'a>(raw: &mut &'a [u8]) -> Option<&'a [u8]> {
    let mut n = 0;
    for shift in (0..35).step_by(7) {
        let (&b, rest) = raw.split_first()?;
        *raw = rest;
        n |= ((b & 127) as usize) << shift;
        if b < 128 {
            let (value, rest) = raw.split_at_checked(n)?;
            *raw = rest;
            return Some(value);
        }
    }
    None
}

fn decode(bytes: &[u8]) -> Option<String> {
    let (&encoding, raw) = bytes.split_first()?;
    match encoding {
        1 => Some(raw.iter().copied().map(char::from).collect()),
        0 if raw.len() % 2 == 0 => char::decode_utf16(
            raw.as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_le_bytes([p[0], p[1]])),
        )
        .collect::<Result<_, _>>()
        .ok(),
        _ => None,
    }
}

fn batch(data: &[u8], out: &mut Snapshots) -> Option<()> {
    let count = u32::from_le_bytes(data.get(8..12)?.try_into().ok()?);
    let mut bytes = &data[12..];
    for _ in 0..count {
        let (&tag, rest) = bytes.split_first()?;
        bytes = rest;
        let k = field(&mut bytes)?;
        let value = match tag {
            0 => None,
            1 => Some(field(&mut bytes)?),
            _ => return None,
        };
        if k.len() > 4096 {
            continue;
        }
        let Some(pos) = k.iter().position(|&b| b == 0) else {
            continue;
        };
        let (origin, key) = (&k[..pos], &k[pos + 1..]);
        if !matches!(origin, b"_file://" | b"_file:///") {
            continue;
        }
        if !key.starts_with(b"\x01zcode:usage-entitlement:")
            && !key.starts_with(b"\x00z\0c\0o\0d\0e\0:")
        {
            continue;
        }
        let Some(key) = decode(key).filter(|k| k.starts_with(PREFIX)) else {
            continue;
        };
        let id: [u8; 32] = Sha256::digest(key.as_bytes()).into();
        out.remove(&id);
        if let Some(v) = value.filter(|v| v.len() <= 128 * 1024) {
            if let Some(snapshot) = decode(v).and_then(|s| serde_json::from_str(&s).ok()) {
                out.insert(id, snapshot);
                if out.len() > 16 {
                    return None;
                }
            }
        }
    }
    bytes.is_empty().then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(buf: &mut Vec<u8>, field: &[u8]) {
        let mut len = field.len();
        while len >= 128 {
            buf.push(len as u8 | 128);
            len >>= 7;
        }
        buf.push(len as u8);
        buf.extend(field);
    }

    fn row(key: &str, value: Option<Vec<u8>>) -> Vec<u8> {
        let mut buf = vec![0u8; 8];
        buf.extend(1u32.to_le_bytes());
        buf.push(u8::from(value.is_some()));
        bytes(&mut buf, key.as_bytes());
        if let Some(v) = value {
            bytes(&mut buf, &v);
        }
        buf
    }

    fn physical(body: &[u8], kind: u8) -> Vec<u8> {
        let mut chunk = vec![kind];
        chunk.extend(body);
        let mut result = checksum(&chunk).to_le_bytes().to_vec();
        result.extend((body.len() as u16).to_le_bytes());
        result.extend(chunk);
        result
    }

    #[test]
    fn journal_reads_only_scoped_chromium_records_and_honors_deletes() {
        assert_eq!(
            checksum(b"123456789"),
            0xe3069283u32.rotate_right(15).wrapping_add(0xa282ead8)
        );
        let mut found = Snapshots::new();
        let mut pending = None;
        let key = format!("_file://\0\x01{PREFIX}provider:scope");
        let unrelated = format!("_https://other\0\x01{PREFIX}provider:scope");
        for k in [&unrelated, &key] {
            let raw = row(k, Some(b"\x01{\"test\":1}".to_vec()));
            records(&physical(&raw, 1), &mut pending, &mut found).unwrap();
        }
        assert_eq!(found.len(), 1);
        let mut text = vec![0];
        text.extend(r#"{"test":"小计"}"#.encode_utf16().flat_map(u16::to_le_bytes));
        let raw = row(&key, Some(text));
        records(&physical(&raw[..15], 2), &mut pending, &mut found).unwrap();
        records(&physical(&raw[15..20], 3), &mut pending, &mut found).unwrap();
        records(&physical(&raw[20..], 4), &mut pending, &mut found).unwrap();
        assert_eq!(found.values().next().unwrap()["test"], "小计");
        let mut del = physical(&row(&key, None), 1);
        records(&del, &mut pending, &mut found).unwrap();
        assert!(found.is_empty());
        del[0] ^= 0x80;
        assert!(records(&del, &mut pending, &mut found).is_none());
        assert!(records(&del[..del.len() - 2], &mut pending, &mut found).is_none());
    }
}
