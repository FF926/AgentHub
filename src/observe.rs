//! Opt-in, local-only observer. Native change notifications are hints, not a ledger.
//! A periodic, bounded reconciliation covers startup, missed events and clock changes.
#[path = "observe/record.rs"]
mod record;
use crate::bridge;
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use record::Record;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    env,
    fs::{self, File, Metadata},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    sync::{
        mpsc::{self, Receiver},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_FILES: usize = 48;
const MAX_AGE: u64 = 7 * 24 * 3600;
const TAIL: u64 = 256 * 1024;
const MAX_LINE: usize = 128 * 1024;
const DEBOUNCE: Duration = Duration::from_millis(175);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Source {
    Codex,
    Claude,
}

fn hash(v: &impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}
fn seconds(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn roots() -> Vec<(Source, PathBuf)> {
    let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    [
        (Source::Codex, "CODEX_HOME", ".codex", "sessions"),
        (Source::Claude, "CLAUDE_CONFIG_DIR", ".claude", "projects"),
    ]
    .into_iter()
    .filter_map(|(source, key, def, logs)| {
        let base = env::var_os(key)
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|home| home.join(def)))?;
        if !base.is_absolute() || base.components().any(|c| c == Component::ParentDir) {
            return None;
        }
        Some((source, base.join(logs)))
    })
    .collect()
}

fn plain(path: &Path) -> Option<Metadata> {
    let md = path.symlink_metadata().ok()?;
    if md.is_symlink() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return None;
        } // junction or other reparse point
    }
    Some(md)
}

fn valid_directory(dir: &Path) -> bool {
    plain(dir).is_some_and(|m| m.is_dir())
        && dir.parent().and_then(plain).is_some_and(|m| m.is_dir())
}

fn valid_file(source: Source, root: &Path, path: &Path) -> Option<(SystemTime, Source, PathBuf)> {
    let relative = path.strip_prefix(root).ok()?;
    let depth = if source == Source::Codex { 3 } else { 1 };
    if relative.components().count() != depth + 1 {
        return None;
    }
    let mut dir = root.to_path_buf();
    for (i, part) in relative.components().enumerate() {
        let Component::Normal(name) = part else {
            return None;
        };
        let s = name.to_str()?;
        if i == depth {
            if !s.ends_with(".jsonl")
                || s.starts_with('.')
                || s.starts_with("agent-")
                || (source == Source::Codex && !s.starts_with("rollout-"))
            {
                return None;
            }
        } else {
            if !valid_name(source, i, s) {
                return None;
            }
            dir.push(name);
            if !plain(&dir)?.is_dir() {
                return None;
            }
        }
    }
    let md = plain(path)?;
    if !md.is_file() {
        return None;
    }
    Some((md.modified().ok()?, source, path.to_path_buf()))
}

fn valid_name(src: Source, level: usize, name: &str) -> bool {
    if src == Source::Claude {
        return !name.starts_with('.');
    }
    name.len() == [4, 2, 2][level] && name.bytes().all(|b| b.is_ascii_digit())
}

type Candidates = BTreeSet<(SystemTime, Source, PathBuf)>;

fn discover(
    src: Source,
    root: &Path,
    dir: &Path,
    level: usize,
    budget: &mut usize,
    out: &mut Candidates,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut children = BTreeSet::new();
    let is_leaf = level == if src == Source::Codex { 3 } else { 1 };
    for item in entries.flatten() {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let p = item.path();
        if is_leaf {
            if item.file_type().is_ok_and(|v| v.is_file()) {
                if let Some(hit) = valid_file(src, root, &p) {
                    out.insert(hit);
                    if out.len() > MAX_FILES {
                        out.pop_first();
                    }
                }
            }
        } else if item
            .file_name()
            .to_str()
            .is_some_and(|n| valid_name(src, level, n))
            && plain(&p).is_some_and(|m| m.is_dir())
        {
            // Dated Codex directories sort lexically. Claude folders sort by last creation.
            let rank = if src == Source::Claude {
                item.metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(UNIX_EPOCH)
            } else {
                UNIX_EPOCH
            };
            children.insert((rank, p));
            let limit = if src == Source::Claude {
                128
            } else {
                [2, 2, 8][level]
            };
            if children.len() > limit {
                children.pop_first();
            }
        }
    }
    for (_, path) in children.into_iter().rev() {
        if *budget == 0 {
            break;
        }
        discover(src, root, &path, level + 1, budget, out);
    }
}

#[derive(Default)]
struct Cursor {
    len: u64,
    modified: Option<SystemTime>,
    offset: u64,
    fingerprint: u64,
    skip: bool,
    record: Record,
}

fn boundary(file: &mut File, len: u64) -> io::Result<u64> {
    let mut sample = [0u8; 128];
    let n = len.min(64) as usize;
    file.rewind()?;
    file.read_exact(&mut sample[..n])?;
    file.seek(SeekFrom::Start(len - n as u64))?;
    file.read_exact(&mut sample[64..64 + n])?;
    Ok(hash(&sample))
}

impl Cursor {
    fn refresh(&mut self, path: &Path, src: Source) -> io::Result<()> {
        let Some(md) = plain(path).filter(|m| m.is_file()) else {
            return Err(io::ErrorKind::NotFound.into());
        };
        let (len, modified) = (md.len(), md.modified()?);
        if self.modified == Some(modified) && self.len == len {
            return Ok(());
        }
        let mut file = File::open(path)?;
        let reset = self.modified.is_none()
            || len <= self.len
            || len.saturating_sub(self.offset) > TAIL
            || boundary(&mut file, self.len)? != self.fingerprint;
        let fingerprint = boundary(&mut file, len)?;
        if reset {
            *self = Self::default();
            if len > TAIL {
                // Rollouts keep session id and cwd in their first line. Never read an
                // entire startup history to locate its tail.
                let mut head = Vec::new();
                file.rewind()?;
                file.by_ref().take(MAX_LINE as u64).read_to_end(&mut head)?;
                if let Some(end) = head.iter().position(|b| *b == b'\n') {
                    self.record.line(src, &head[..end], seconds(modified), true);
                }
                self.record.partial = true;
                self.offset = len - TAIL;
                file.seek(SeekFrom::Start(self.offset - 1))?;
                let mut byte = [0];
                file.read_exact(&mut byte)?;
                self.skip = byte[0] != b'\n';
            }
        }
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(self.offset))?;
        file.take(len - self.offset).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != len - self.offset {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        for part in bytes.split_inclusive(|b| *b == b'\n') {
            if part.len() > MAX_LINE {
                self.record.partial = true;
                self.skip = true;
            }
            if !part.ends_with(b"\n") {
                // Keep an incomplete line on disk; a writer may be splitting UTF-8 bytes.
                if self.skip {
                    self.offset += part.len() as u64;
                }
                break;
            }
            if !self.skip && part.len() > 1 {
                self.record.line(src, part, seconds(modified), false);
            }
            self.skip = false;
            self.offset += part.len() as u64;
        }
        self.len = len;
        self.modified = Some(modified);
        self.fingerprint = fingerprint;
        Ok(())
    }
}

#[derive(Default)]
struct Reader {
    files: HashMap<PathBuf, (Source, Cursor)>,
    sent: HashMap<String, (u64, bool)>,
}

// A text field from the transcript alone cannot grant a continuation. Require
// independent evidence of the exact id from the canonical client filename.
fn session_id<'a>(key: &'a str, source: Source, path: &Path, cwd: &str) -> Option<&'a str> {
    let (prefix, id) = key.split_once(':')?;
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    match source {
        Source::Codex
            if prefix == "codex"
                && stem.starts_with("rollout-")
                && stem.strip_suffix(id).is_some_and(|v| v.ends_with('-')) => {}
        Source::Claude if prefix == "claude" && stem == id => {}
        _ => return None,
    }
    let p = Path::new(cwd);
    if !p.is_absolute()
        || p.components().any(|c| matches!(c, Component::ParentDir))
        || cwd
            .chars()
            .any(|c| matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return None;
    }
    // Never touch a network share because a log names it as the working folder.
    #[cfg(windows)]
    if !matches!(p.components().next(),Some(Component::Prefix(prefix)) if matches!(prefix.kind(),std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_)))
    {
        return None;
    }
    p.is_dir().then_some(id)
}

impl Reader {
    fn apply(&mut self, recent: Candidates, full: bool, now: u64, stop: &Receiver<()>) -> bool {
        let changed: HashSet<_> = recent.iter().map(|(_, _, p)| p.clone()).collect();
        let mut candidates = BTreeSet::new();
        if !full {
            for (path, (source, cursor)) in &self.files {
                if let Some(time) = cursor.modified {
                    candidates.insert((time, *source, path.clone()));
                }
            }
        }
        for c in recent {
            if now.saturating_sub(seconds(c.0)) <= MAX_AGE {
                candidates.retain(|(_, _, path)| path != &c.2);
                candidates.insert(c);
            }
        }
        // Keep a few slots for each active client even when another has dozens
        // of more recent rollouts. Unused slots remain available to either.
        let mut active = HashMap::new();
        for agent in [Source::Codex, Source::Claude] {
            for (_, src, path) in candidates
                .iter()
                .rev()
                .filter(|(_, s, _)| *s == agent)
                .take(6)
            {
                active.insert(path.clone(), *src);
            }
        }
        for (_, src, path) in candidates.into_iter().rev() {
            if active.len() == MAX_FILES {
                break;
            }
            active.insert(path, src);
        }
        self.files
            .retain(|path, (src, _)| active.get(path) == Some(src));
        for (path, src) in active {
            if !full && !changed.contains(&path) {
                continue;
            }
            if stopped(stop) {
                return false;
            }
            let entry = self
                .files
                .entry(path.clone())
                .or_insert_with(|| (src, Cursor::default()));
            if entry.1.refresh(&path, src).is_err() {
                self.files.remove(&path);
            }
        }
        true
    }

    fn emit(&mut self, now: u64, mut send: impl FnMut(&str, Value)) {
        // Logs may be copied, resumed, or split into segments. Publish at most one
        // read-only snapshot per actual session, preferring its newest activity.
        type RankedRow<'a> = ((u64, Option<SystemTime>, &'a Path), Value);
        let mut rows: HashMap<String, RankedRow> = HashMap::new();
        for (path, (src, c)) in &self.files {
            if let Some((id, mut v)) = c.record.snapshot(*src, now) {
                v["sessionId"] = Value::from(
                    session_id(&id, *src, path, v["cwd"].as_str().unwrap_or_default())
                        .unwrap_or(""),
                );
                let rank = (
                    v["updated"].as_u64().unwrap_or_default(),
                    c.modified,
                    path.as_path(),
                );
                if rows.get(&id).is_none_or(|(current, _)| *current < rank) {
                    rows.insert(id, (rank, v));
                }
            }
        }
        for (key, (_, running)) in &self.sent {
            if *running && !rows.contains_key(key) {
                send(
                    key,
                    serde_json::json!({"status":"stale","summary":"日志已移出观察范围","readonly":true,"quota":-1,"sessionId":""}),
                );
            }
        }
        self.sent.retain(|id, _| rows.contains_key(id));
        for (id, (_, v)) in rows {
            let state = (hash(&v), v["status"] == "running" || v["sessionId"] != "");
            if self.sent.insert(id.clone(), state) != Some(state) {
                send(&id, v);
            }
        }
    }
}

fn stopped(stop: &Receiver<()>) -> bool {
    !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty))
}

// Coalesce paths on the notification thread. Only the first change in one burst
// wakes the reader; switching to a rescan bounds memory if many different files change.
#[derive(Default)]
struct Batch {
    due: Option<Instant>,
    paths: HashSet<PathBuf>,
    rescan: bool,
}

impl Batch {
    fn enqueue(&mut self, event: notify::Result<Event>) -> bool {
        if self.rescan {
            return false;
        }
        match event {
            Ok(ev) if matches!(ev.kind, EventKind::Access(_)) => return false,
            Ok(ev) if !ev.need_rescan() => {
                for p in ev.paths {
                    if p.extension().is_some_and(|ext| ext == "jsonl") {
                        if self.paths.len() >= 128 {
                            self.rescan = true;
                            break;
                        }
                        self.paths.insert(p);
                    }
                }
            }
            _ => self.rescan = true,
        }
        if self.due.is_none() && (!self.paths.is_empty() || self.rescan) {
            self.due = Some(Instant::now() + DEBOUNCE);
            return true;
        }
        false
    }
}

/// Called on a single dedicated thread after explicit opt-in. On stop, the owner
/// sends on the channel then unparks this thread, so idle observation needs no timer loop.
pub fn run(stop: Receiver<()>) {
    if stopped(&stop) {
        return;
    }
    let roots = roots();
    let owner = thread::current();
    let queue = Arc::new(Mutex::new(Batch::default()));
    let events = queue.clone();
    let mut watcher = RecommendedWatcher::new(
        move |e: notify::Result<Event>| {
            if events.lock().unwrap_or_else(|p| p.into_inner()).enqueue(e) {
                owner.unpark();
            }
        },
        Config::default().with_follow_symlinks(false),
    )
    .ok();
    let mut watched = HashSet::new();
    let mut state = Reader::default();
    let mut reconcile = Instant::now();
    let mut last_check = Instant::now();
    let mut extras_at = Instant::now();
    let mut extras_live = HashSet::<String>::new();
    while !stopped(&stop) {
        let now = Instant::now();
        let tick = now >= reconcile;
        let batch = {
            let mut pending = queue.lock().unwrap_or_else(|p| p.into_inner());
            if tick || pending.due.is_some_and(|t| t <= now) {
                Some(std::mem::take(&mut *pending))
            } else {
                None
            }
        };
        if let Some(Batch { rescan, paths, .. }) = batch {
            let full = tick || rescan;
            let mut candidates = Candidates::new();
            let mut fallback = false;
            for (source, root) in &roots {
                if !valid_directory(root) {
                    if watched.remove(root) {
                        if let Some(w) = &mut watcher {
                            let _ = w.unwatch(root);
                        }
                    }
                    continue;
                }
                if !watched.contains(root) {
                    if watcher
                        .as_mut()
                        .is_some_and(|w| w.watch(root, RecursiveMode::Recursive).is_ok())
                    {
                        watched.insert(root.clone());
                    } else {
                        fallback = true;
                    }
                }
                if full {
                    let mut budget = 8192;
                    let mut per_client = Candidates::new();
                    discover(*source, root, root, 0, &mut budget, &mut per_client);
                    candidates.extend(per_client);
                } else {
                    candidates.extend(paths.iter().filter_map(|p| valid_file(*source, root, p)));
                }
            }
            if !full {
                for path in &paths {
                    if !candidates.iter().any(|(_, _, p)| p == path) {
                        state.files.remove(path);
                    }
                }
            }
            let time = seconds(SystemTime::now());
            if !state.apply(candidates, full, time, &stop) {
                return;
            }
            if stopped(&stop) {
                return;
            }
            state.emit(time, bridge::observed);
            if full {
                let next = if fallback {
                    15
                } else if watched.len() != roots.len() {
                    30
                } else {
                    90
                };
                reconcile = now + Duration::from_secs(next);
            }
            last_check = now;
        } else if last_check.elapsed() >= Duration::from_secs(30) {
            state.emit(seconds(SystemTime::now()), bridge::observed);
            last_check = now;
        }
        if now >= extras_at {
            let rows = crate::extra::scan();
            if stopped(&stop) {
                return;
            }
            let mut live = HashSet::new();
            for (id, v) in rows {
                extras_live.remove(&id);
                if v["status"] == "running" {
                    live.insert(id.clone());
                }
                bridge::observed(&id, v);
            }
            for id in &extras_live {
                bridge::observed(
                    id,
                    serde_json::json!({"status":"stale","summary":"日志已移出观察范围","readonly":true}),
                );
            }
            extras_live = live;
            extras_at =
                Instant::now() + Duration::from_secs(if extras_live.is_empty() { 15 } else { 5 });
        }
        let burst = queue.lock().unwrap_or_else(|p| p.into_inner()).due;
        let wake = reconcile
            .min(extras_at)
            .min(burst.unwrap_or(reconcile))
            .min(last_check + Duration::from_secs(30));
        thread::park_timeout(wake.saturating_duration_since(Instant::now()));
    }
}

#[cfg(test)]
#[path = "observe/tests.rs"]
mod tests;

#[test]
fn continuations_require_matching_source_file_id_and_project() {
    let id = "12345678-1234-4321-b321-123456789abc";
    let file = PathBuf::from(format!("rollout-2026-12-15T10-00-00-{id}.jsonl"));
    let key = format!("codex:{id}");
    let root = std::env::temp_dir();
    let dir = root.to_str().unwrap();
    assert_eq!(session_id(&key, Source::Codex, &file, dir), Some(id));
    assert!(session_id(&key, Source::Codex, &file, "relative").is_none());
    assert!(session_id(&key, Source::Claude, &file, dir).is_none());
    assert!(session_id(&key, Source::Codex, Path::new("rollout-fake.jsonl"), dir).is_none());
    assert_eq!(
        session_id(
            &format!("claude:{id}"),
            Source::Claude,
            Path::new(&format!("{id}.jsonl")),
            dir
        ),
        Some(id)
    );
}
