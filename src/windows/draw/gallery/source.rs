//! Restrict the manifest and every image to fixed HTTPS origins. Never open
//! URLs or local paths supplied by metadata. The sprite endpoint resolves
//! community PNGs and WebP packs without trusting an extension in the feed.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    sync::atomic::AtomicUsize,
};

const PRIMARY_FEED: &str = "https://pets.thenightwatcher.online/manifest.json";
const BACKUP_FEED: &str = "https://agentpet.thenightwatcher.online/api/pets.json";
const SPRITE: &str = "https://agentpet.thenightwatcher.online/api/sprite/";
const MAX: u64 = 16 * 1024 * 1024;
const LIMIT: usize = 2;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

fn fetch(url: &str) -> Option<Vec<u8>> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemDirectoryW(buf: *mut u16, len: u32) -> u32;
    }
    let mut buf = [0u16; 512];
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), 512) } as usize;
    if len == 0 || len >= 512 {
        return None;
    }
    let tool = std::path::PathBuf::from(String::from_utf16(&buf[..len]).ok()?).join("curl.exe");
    let mut proc = Command::new(tool)
        .args([
            "-q",
            "--fail",
            "--silent",
            "--connect-timeout",
            "5",
            "--max-time",
            "17",
            "--max-filesize",
            "16777216",
            "--proto",
            "=https",
            "--globoff",
        ])
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    let result = proc.stdout.take()?.take(MAX + 1).read_to_end(&mut bytes);
    let ok = proc.wait().ok()?.success();
    (result.is_ok() && ok && bytes.len() <= MAX as usize && !bytes.is_empty()).then_some(bytes)
}

fn label(p: &Value, keys: &[&str], default: &str) -> String {
    let field = keys
        .iter()
        .find_map(|k| p[*k].as_str().map(str::trim).filter(|v| !v.is_empty()))
        .unwrap_or(default);
    field
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(64)
        .collect()
}

fn parse(bytes: &[u8]) -> Vec<Entry> {
    let Ok(feed) = serde_json::from_slice::<Value>(bytes) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    feed["pets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let slug = p["slug"].as_str()?;
            if slug.len() > 81
                || slug.contains("..")
                || !slug.as_bytes().first()?.is_ascii_alphanumeric()
                || !slug
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                || !seen.insert(slug)
            {
                return None;
            }
            let name = label(p, &["displayName", "name"], slug);
            let author = label(p, &["submittedBy"], "community");
            let category = match p["kind"].as_str() {
                Some("character") => 1,
                Some("creature") => 2,
                Some("object") => 3,
                _ => 0,
            };
            Some(Entry {
                slug: slug.to_owned(),
                search: format!("{slug} {name} {author}").to_lowercase(),
                name,
                author,
                category,
                installed: None,
            })
        })
        .take(20000)
        .collect()
}

// A global guard also bounds outstanding workers after the window closes.
// Each worker owns a single request, never a speculative queue of pages.
struct Permit;
impl Drop for Permit {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}
pub(super) fn start<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<Receiver<T>> {
    ACTIVE
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (n < LIMIT).then_some(n + 1)
        })
        .ok()?;
    let token = Permit;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("pet-gallery".into())
        .spawn(move || {
            let _guard = token;
            let _ = tx.send(work());
        })
        .ok()?;
    Some(rx)
}

pub(super) fn community() -> Vec<Entry> {
    fetch(BACKUP_FEED).map_or_else(Vec::new, |data| parse(&data))
}

pub(super) fn manifest() -> Index {
    let mut entries = fetch(PRIMARY_FEED).map_or_else(Vec::new, |data| parse(&data));
    let supplement = !entries.is_empty();
    if !supplement {
        entries = community();
    }
    // The upstream feed starts with over a thousand entries tagged only
    // by region. Surface pets with a real category first, retaining both.
    entries.sort_by_key(|entry| entry.category == 0);
    let local = packs::discover()
        .into_iter()
        .filter_map(|p| {
            let id = p.path.parent()?.file_name()?.to_str()?.to_owned();
            (id.starts_with("agenthub-") && id.len() == 33).then_some((id, p))
        })
        .collect();
    Index {
        entries,
        local,
        supplement,
    }
}

pub(super) fn load(
    entry: Entry,
    cached: Option<Arc<Vec<u8>>>,
    purpose: Purpose,
    stale: &AtomicBool,
) -> Result<Asset, &'static str> {
    let bytes = cached
        .or_else(|| {
            entry
                .installed
                .as_ref()
                .and_then(|pack| bounded_bytes(&pack.path))
                .map(Arc::new)
        })
        .or_else(|| {
            let direct = format!(
                "https://pets.thenightwatcher.online/pets/{}/spritesheet.webp",
                entry.slug
            );
            fetch(&direct)
                .or_else(|| {
                    if stale.load(Ordering::Relaxed) {
                        return None;
                    }
                    fetch(&format!("{SPRITE}{}", entry.slug))
                })
                .map(Arc::new)
        })
        .ok_or("图集加载失败，请重试。")?;
    if stale.load(Ordering::Relaxed) {
        return Err("已取消");
    }
    let pixels = decode_sheet(&bytes).ok_or("无法读取此图集。")?;
    let cells = SheetFrames::scan(&pixels);
    let icon = cells.tile(&pixels, 0, 0).ok_or("没有可用的预览。")?;
    let hash = format!("{:x}", Sha256::digest(&*bytes));
    let id = format!("agenthub-{}", &hash[..24]);
    if stale.load(Ordering::Relaxed) {
        return Err("已取消");
    }
    let pack = if purpose == Purpose::Get {
        Some(match entry.installed {
            Some(p) => p,
            None => packs::create(&entry.name, &bytes)?,
        })
    } else {
        None
    };
    let frames = (purpose == Purpose::Inspect).then_some(cells);
    Ok(Asset {
        bytes,
        icon,
        id,
        pack,
        frames,
        pixels: if purpose == Purpose::Thumb {
            vec![]
        } else {
            pixels
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_feeds_support_metadata_and_only_valid_ids() {
        let feed = json!({"pets":[
            {"slug":"a.bc","displayName":"蓝鲸","submittedBy":"Annie","kind":"creature","spritesheetUrl":"file:///bad"},
            {"slug":"a.bc"},{"slug":"../escape"},{"slug":"%2e"},{"slug":"?a"},
            {"slug":"b-2","name":"Hero","kind":"character","source":"OpenPets"},
            {"slug":"c","kind":"object","submittedBy":" "},{"slug":"other"}]});
        let pets = parse(feed.to_string().as_bytes());
        assert_eq!(pets.len(), 4);
        assert_eq!(pets[0].name, "蓝鲸");
        assert!(pets[0].search.contains("annie"));
        assert_eq!(pets[1].author, "community");
        assert_eq!(pets[2].author, "community");
        assert_eq!(
            pets.iter().map(|p| p.category).collect::<Vec<_>>(),
            [2, 1, 3, 0]
        );
        assert!(parse(b"invalid").is_empty());
    }
}
