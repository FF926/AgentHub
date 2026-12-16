//! Titles are for display only. They are never used to choose a reply target.
//! Keep a bounded tail of Codex's append-only name index in scope.
use super::*;
use preview::{snippet, Role};
const TITLES: usize = MAX_FILES * 4;

/// Convert a visible title or the first prompt to one bounded, redacted line.
/// Redact before slicing so a secret that spans lines cannot end up on a card.
pub(crate) fn caption(text: &str) -> String {
    let safe = snippet(text, 95);
    safe.lines()
        .map(|s| s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '#' | '*' | '`' | '>')))
        .find(|s| !s.is_empty())
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Default)]
pub(super) struct Title {
    // Prefer manual renames over automatic names, even after a resume.
    rank: u8,
    text: String,
}
impl Title {
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn explicit(&self) -> bool {
        self.rank != 0
    }
    pub fn first(&mut self, text: &str) {
        if self.text.is_empty() {
            self.text = caption(text);
        }
    }
    pub fn inspect(&mut self, source: Source, v: &Value) {
        let p = &v["payload"];
        let (rank, value) = match (source, v["type"].as_str()) {
            (Source::Claude, Some("custom-title")) => (2, &v["customTitle"]),
            (Source::Claude, Some("ai-title")) => (1, &v["aiTitle"]),
            (Source::Codex, Some("session_meta")) => {
                (1, p.get("thread_name").unwrap_or(&p["title"]))
            }
            (Source::Codex, Some("event_msg")) if p["type"] == "thread_name_updated" => {
                (2, &p["thread_name"])
            }
            _ => return,
        };
        if let Some(s) = value.as_str().filter(|_| rank >= self.rank) {
            let name = caption(s);
            if !name.is_empty() {
                self.text = name;
                self.rank = rank;
            }
        }
    }
    pub fn head(&mut self, source: Source, v: &Value) {
        self.inspect(source, v);
        if self.text.is_empty() {
            if let Some((Role::User, text)) = preview::visible(source, v) {
                self.first(&text);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Names {
    stamp: Option<(u64, SystemTime)>,
    titles: HashMap<String, String>,
}
impl Names {
    pub fn get(&self, id: &str) -> Option<&String> {
        self.titles.get(id)
    }

    /// Codex keeps names in session_index.jsonl, alongside sessions/. Read
    /// once per change, never once per card. Only known UUIDs can match.
    pub fn refresh(&mut self, root: &Path) {
        let path = root.join("session_index.jsonl");
        let stamp = || {
            if !plain(root)?.is_dir() {
                return None;
            }
            let m = plain(&path)?;
            m.is_file().then_some((m.len(), m.modified().ok()?))
        };
        let now = stamp();
        if self.stamp == now {
            return;
        }
        *self = Self::default();
        let Some((len, _)) = now else { return };
        let mut opts = fs::OpenOptions::new();
        opts.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.custom_flags(0x00200000);
        }
        let Ok(mut file) = opts.open(path.as_path()) else {
            return;
        };
        let start = len.saturating_sub(TAIL);
        let mut bytes = vec![0; (len - start) as usize];
        if file.seek(SeekFrom::Start(start)).is_err()
            || file.read_exact(&mut bytes).is_err()
            || stamp() != now
        {
            return;
        }
        self.stamp = now;
        let mut lines = bytes.split(|b| *b == b'\n');
        if start != 0 {
            lines.next();
        }
        for line in lines.rev() {
            if line.len() > 8192 {
                continue;
            }
            let Ok(v) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            let (Some(id), Some(text)) = (
                v["id"].as_str().filter(|s| identity::uuid(s)),
                v["thread_name"].as_str(),
            ) else {
                continue;
            };
            self.titles
                .entry(id.to_ascii_lowercase())
                .or_insert_with(|| caption(text));
            if self.titles.len() >= TITLES {
                break;
            }
        }
    }
}
