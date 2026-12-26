//! Opt-in, local-only observer. Native change notifications are hints, not a ledger.
//! A periodic, bounded reconciliation covers startup, missed events and clock changes.
pub(crate) mod children;
#[path = "observe/identity.rs"]
mod identity;
pub(crate) use identity::uuid as is_uuid;
#[path = "observe/preview.rs"]
mod preview;
pub(crate) use preview::{sensitive, snippet};
#[path = "observe/title.rs"]
mod title;
pub(crate) use title::caption;
#[path = "observe/record.rs"]
mod record;
#[path = "observe/transcript.rs"]
mod transcript;
use crate::bridge;
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use record::Record;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    env,
    fs::{self, File, Metadata},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    sync::{
        mpsc::{self, Receiver},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
pub(crate) use transcript::{history, refresh_thread};

// Apply the same inactivity limit to all local logs. Live adapters report their own state.
pub(crate) const RUNNING_TTL: u64 = 24 * 3600;
const MAX_FILES: usize = 48;
const MAX_AGE: u64 = 7 * 24 * 3600;
const TAIL: u64 = 256 * 1024;
const MAX_LINE: usize = 128 * 1024;
// Large desktop instructions can push session_meta over the normal line limit.
// This exception applies to the header alone, never to large tool results.
const MAX_HEADER: usize = 512 * 1024;
const DEBOUNCE: Duration = Duration::from_millis(175);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Source {
    Codex,
    Claude,
}

pub(crate) fn hash(v: &impl Hash) -> u64 {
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
                let limit = if src == Source::Codex {
                    MAX_HEADER
                } else {
                    MAX_LINE
                };
                BufReader::new(file.by_ref().take(len.min(limit as u64)))
                    .read_until(b'\n', &mut head)?;
                if head.ends_with(b"\n") {
                    self.record.line(src, &head, seconds(modified), true);
                    let early = (len - TAIL)
                        .saturating_sub(head.len() as u64)
                        .min(64 * 1024);
                    if early > 0
                        && self.record.child_id().is_none()
                        && self.record.title.text().is_empty()
                    {
                        file.seek(SeekFrom::Start(head.len() as u64))?;
                        let mut start = vec![0; early as usize];
                        file.read_exact(&mut start)?;
                        self.record.leading(src, &start);
                    }
                }
                self.record.partial = true;
                self.offset = len - TAIL;
                file.seek(SeekFrom::Start(self.offset - 1))?;
                let mut byte = [0];
                file.read_exact(&mut byte)?;
                self.skip = byte[0] != b'\n';
            }
        }
        if self.record.child_id().is_some() {
            self.len = len;
            self.offset = len;
            self.modified = Some(modified);
            self.fingerprint = fingerprint;
            return Ok(());
        }
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(self.offset))?;
        file.take(len - self.offset).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != len - self.offset {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        for part in bytes.split_inclusive(|b| *b == b'\n') {
            let oversized_header = src == Source::Codex
                && self.offset == 0
                && part.len() > MAX_LINE
                && part.len() <= MAX_HEADER;
            if part.len() > MAX_LINE && !oversized_header {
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
                self.record
                    .line(src, part, seconds(modified), oversized_header);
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
    names: title::Names,
    files: HashMap<PathBuf, (Source, Cursor)>,
    sent: HashMap<String, (u64, bool)>,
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
        type RankedRow<'a> = ((u64, Option<SystemTime>, &'a Path), Option<u64>, Value);
        let mut rows: HashMap<String, RankedRow> = HashMap::new();
        let mut index = transcript::Index::new();
        // A continuation segment may omit the source, and may be newer
        // than the original segment. Never index it as a separate root.
        let children: HashSet<_> = self
            .files
            .values()
            .filter_map(|(_, c)| c.record.child_id().map(|id| format!("codex:{id}")))
            .collect();
        for key in &children {
            if self.sent.remove(key).is_some() {
                send(key, serde_json::json!({"hiddenChild":true}));
            }
        }
        for (path, (src, c)) in &self.files {
            if let Some((id, mut v)) = c.record.snapshot(*src, now) {
                if children.contains(&id) {
                    continue;
                }
                index
                    .entry(id.clone())
                    .or_default()
                    .push(transcript::Segment {
                        path: path.clone(),
                        account: c.record.account,
                        modified: c.modified,
                        updated: v["updated"].as_u64().unwrap_or_default(),
                    });
                identity::annotate(&id, *src, path, &mut v);
                let rank = (
                    v["updated"].as_u64().unwrap_or_default(),
                    c.modified,
                    path.as_path(),
                );
                if let Some((current, account, old)) = rows.get_mut(&id) {
                    if *src == Source::Codex
                        && *account == c.record.account
                        && old["sessionId"] != ""
                        && v["sessionId"] != ""
                    {
                        // A new segment may contain just one of the two billing windows.
                        // Reuse only a still-valid reading for this thread and account.
                        let (newer, older) = if *current < rank {
                            (&mut v, &*old)
                        } else {
                            (&mut *old, &v)
                        };
                        for (key, stamp, reset) in crate::usage::WINDOWS {
                            if older[key].as_i64().is_some_and(|n| n >= 0)
                                && (newer[key] == -1
                                    || older[stamp].as_u64() > newer[stamp].as_u64())
                            {
                                for field in [key, stamp, reset] {
                                    newer[field] = older[field].clone();
                                }
                            }
                        }
                    }
                    // A short follow-up can land in another segment without
                    // changing the winning preview or its second-resolution time.
                    if *account == c.record.account {
                        let revision = old["transcriptRevision"]
                            .as_u64()
                            .unwrap_or_default()
                            .saturating_add(v["transcriptRevision"].as_u64().unwrap_or_default());
                        if *current >= rank {
                            old["transcriptRevision"] = Value::from(revision);
                        } else {
                            v["transcriptRevision"] = Value::from(revision);
                        }
                    }
                    if *current >= rank {
                        continue;
                    }
                }
                rows.insert(id, (rank, c.record.account, v));
            }
        }
        // A new rollout segment must not rename a resumed thread to its
        // follow-up prompt. Use only segments of the same thread and account.
        for (key, ((_, _, newest), account, row)) in &mut rows {
            let Some(id) = key.strip_prefix("codex:") else {
                continue;
            };
            let pieces = &index[key];
            if pieces.iter().any(|p| p.account != *account)
                || identity::log_id(Source::Codex, newest)
                    .is_some_and(|s| !s.eq_ignore_ascii_case(id))
            {
                continue;
            }
            if let Some(name) = self.names.get(id).filter(|name| !name.is_empty()) {
                row["title"] = serde_json::json!(name);
            } else if pieces.len() > 1 {
                let mut matching = pieces
                    .iter()
                    .filter(|p| {
                        identity::log_id(Source::Codex, &p.path)
                            .is_some_and(|s| s.eq_ignore_ascii_case(id))
                    })
                    .collect::<Vec<_>>();
                matching.sort_unstable_by_key(|p| (p.updated, p.modified, &p.path));
                let titles = || matching.iter().map(|p| &self.files[&p.path].1.record.title);
                if let Some(name) = titles()
                    .rev()
                    .find(|t| t.explicit())
                    .or_else(|| titles().find(|t| !t.text().is_empty()))
                {
                    row["title"] = serde_json::json!(name.text());
                }
            }
        }
        transcript::publish(index);
        for (key, (_, retained)) in &self.sent {
            if *retained && !rows.contains_key(key) {
                send(
                    key,
                    serde_json::json!({"status":"stale","summary":"日志已移出观察范围","readonly":true,"quota":-1,"weekly":-1,"sessionId":"","turnId":"","title":"","lastUser":"","lastAssistant":"","identityProbe":false,"identityHint":"日志已移出观察范围"}),
                );
            }
        }
        self.sent.retain(|id, _| rows.contains_key(id));
        for (id, (_, _, v)) in rows {
            let retain = v["status"] == "running"
                || v["sessionId"] != ""
                || v["identityProbe"] == true
                || v["lastUser"] != ""
                || v["lastAssistant"] != "";
            let state = (hash(&v), retain);
            if self.sent.insert(id.clone(), state) != Some(state) {
                send(&id, v);
            }
        }
    }
}

fn stopped(stop: &Receiver<()>) -> bool {
    !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty))
}

// SQLite readers also touch shared memory. Watch writes to the database
// and WAL only. No event path is ever used to open a database. An event
// burst schedules one bounded refresh, even if tokens keep arriving.
#[derive(Default)]
struct ZCodeChanges {
    due: Option<Instant>,
}

impl ZCodeChanges {
    fn enqueue(&mut self, event: &Event, now: Instant) -> bool {
        if self.due.is_some()
            || matches!(event.kind, EventKind::Access(_))
            || !event.paths.iter().any(|path| {
                matches!(
                    path.file_name().and_then(|name| name.to_str()),
                    Some("db.sqlite" | "db.sqlite-wal")
                ) && path
                    .parent()
                    .is_some_and(|p| p.ends_with(Path::new(".zcode/cli/db")))
            })
        {
            return false;
        }
        self.due = Some(now + Duration::from_millis(350));
        true
    }

    fn take_due(&mut self, now: Instant) -> bool {
        if self.due.is_some_and(|t| t <= now) {
            self.due = None;
            return true;
        }
        false
    }
}

#[cfg(test)]
#[test]
fn zcode_writes_wake_once_without_extending_the_deadline() {
    let event = |name: &str| {
        Event::new(EventKind::Modify(notify::event::ModifyKind::Any))
            .add_path(PathBuf::from(name))
    };
    let now = Instant::now();
    let mut changes = ZCodeChanges::default();
    assert!(!changes.enqueue(&event("project/db.sqlite"), now));
    assert!(!changes.enqueue(&event(".zcode/cli/db/db.sqlite-shm"), now));
    assert!(!changes.enqueue(
        &Event::new(EventKind::Access(notify::event::AccessKind::Read))
            .add_path(".zcode/cli/db/db.sqlite".into()),
        now
    ));
    assert!(changes.enqueue(&event(".zcode/cli/db/db.sqlite-wal"), now));
    let due = changes.due.unwrap();
    assert!(!changes.enqueue(&event(".zcode/cli/db/db.sqlite"), due));
    assert!(!changes.take_due(now));
    assert!(changes.take_due(due));
    assert!(!changes.take_due(due));
    assert!(changes.enqueue(&event(".zcode/cli/db/db.sqlite"), due));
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

// Some filesystems miss append events or report aliases for the same path.
// Follow only the requested segments for a bounded period. An unchanged
// segment costs one metadata check, never a directory scan or transcript read.
#[derive(Default)]
struct FollowUps {
    paths: HashMap<PathBuf, (Instant, Instant)>,
}

impl FollowUps {
    fn poll(
        &mut self,
        now: Instant,
        requests: HashSet<PathBuf>,
        reader: &Reader,
    ) -> HashSet<PathBuf> {
        const FAST: Duration = Duration::from_millis(200);
        for path in requests {
            if !reader.files.contains_key(&path) {
                continue;
            }
            self.paths
                .entry(path)
                .and_modify(|(started, due)| {
                    *started = now;
                    *due = (*due).min(now + FAST);
                })
                .or_insert((now, now));
        }
        let mut changes = HashSet::new();
        self.paths.retain(|path, (started, due)| {
            let Some((_, cursor)) = reader.files.get(path) else {
                return false;
            };
            if *due > now {
                return true;
            }
            let unchanged = plain(path).is_some_and(|m| {
                m.is_file() && m.len() == cursor.len && m.modified().ok() == cursor.modified
            });
            if !unchanged {
                // The usual candidate path checks run again before every read.
                changes.insert(path.clone());
            }
            let elapsed = now.saturating_duration_since(*started);
            let delay = match elapsed.as_secs() {
                0..=2 => FAST,
                3..=11 => Duration::from_secs(1),
                12..=29 => Duration::from_secs(3),
                _ => return false,
            };
            *due = now + delay;
            true
        });
        changes
    }

    fn wake(&self) -> Option<Instant> {
        self.paths.values().map(|(_, due)| *due).min()
    }
}

#[cfg(test)]
#[test]
fn focused_refresh_is_bounded_coalesced_and_stops_when_no_longer_indexed() {
    let mut follow = FollowUps::default();
    let mut reader = Reader::default();
    let path = PathBuf::from("missing-observer-fixture.jsonl");
    let selected = HashSet::from([path.clone()]);
    let start = Instant::now();
    assert!(follow.poll(start, selected.clone(), &reader).is_empty());
    assert_eq!(follow.wake(), None);
    reader
        .files
        .insert(path.clone(), (Source::Codex, Cursor::default()));
    assert_eq!(follow.poll(start, selected.clone(), &reader), selected);
    assert!(follow.poll(start, selected.clone(), &reader).is_empty());
    assert_eq!(follow.wake(), Some(start + Duration::from_millis(200)));
    follow.poll(start + Duration::from_secs(4), HashSet::new(), &reader);
    assert_eq!(follow.wake(), Some(start + Duration::from_secs(5)));
    follow.poll(start + Duration::from_secs(30), HashSet::new(), &reader);
    assert_eq!(follow.wake(), None);
    follow.poll(start, selected, &reader);
    reader.files.clear();
    follow.poll(start, HashSet::new(), &reader);
    assert_eq!(follow.wake(), None);
}

/// Called on a single dedicated thread after explicit opt-in. On stop, the owner
/// sends on the channel then unparks this thread, so idle observation needs no timer loop.
pub fn run(stop: Receiver<()>) {
    let Some(catalog) = transcript::Scope::begin(&stop) else {
        return;
    };
    let roots = roots();
    let owner = thread::current();
    let queue = Arc::new(Mutex::new(Batch::default()));
    let events = queue.clone();
    let changes = Arc::new(Mutex::new(ZCodeChanges::default()));
    let sqlite_events = changes.clone();
    let mut zcode_root: Option<PathBuf> = None;
    let mut watcher = RecommendedWatcher::new(
        move |e: notify::Result<Event>| {
            let db_changed = e.as_ref().is_ok_and(|event| {
                sqlite_events
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .enqueue(event, Instant::now())
            });
            if events.lock().unwrap_or_else(|p| p.into_inner()).enqueue(e) || db_changed {
                owner.unpark();
            }
        },
        Config::default().with_follow_symlinks(false),
    )
    .ok();
    let mut watched = HashSet::new();
    let mut state = Reader::default();
    let mut follow = FollowUps::default();
    let codex_home = roots
        .iter()
        .find(|(s, _)| *s == Source::Codex)
        .and_then(|(_, p)| p.parent());
    let mut reconcile = Instant::now();
    let mut last_check = Instant::now();
    let mut extras_at = Instant::now();
    let mut zcode_check_at = None;
    let mut extras_live = HashSet::<String>::new();
    let mut excluded = HashSet::<String>::new();
    while !stopped(&stop) {
        let now = Instant::now();
        let tick = now >= reconcile;
        let changed = follow.poll(now, catalog.requests(), &state);
        let batch = {
            let mut pending = queue.lock().unwrap_or_else(|p| p.into_inner());
            pending.paths.extend(changed.iter().cloned());
            if tick || !changed.is_empty() || pending.due.is_some_and(|t| t <= now) {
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
            if let Some(home) = codex_home {
                state.names.refresh(home);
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
            if let Some(home) = codex_home {
                state.names.refresh(home);
            }
            state.emit(seconds(SystemTime::now()), bridge::observed);
            last_check = now;
        }
        let mut refresh_zcode = changes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take_due(now);
        if now >= extras_at {
            let dir = crate::extra::zcode_directory();
            zcode_check_at = dir.as_ref().map(|_| now + Duration::from_millis(950));
            if let Some(w) = &mut watcher {
                if dir != zcode_root {
                    if let Some(old) = zcode_root.take() {
                        let _ = w.unwatch(&old);
                    }
                    zcode_root = dir.filter(|p| w.watch(p, RecursiveMode::NonRecursive).is_ok());
                }
            }
        }
        // On a busy WAL, a change to just the last part need not produce
        // a second native event. Keep the fallback bounded to metadata.
        if zcode_check_at.is_some_and(|deadline| now >= deadline) {
            refresh_zcode |= crate::extra::zcode_changed();
            zcode_check_at = Some(now + Duration::from_millis(950));
        }
        if now >= extras_at || refresh_zcode {
            // A WAL burst must not enumerate other clients' history or
            // postpone their normal reconciliation deadline.
            let only_zcode = now < extras_at;
            let rows = if only_zcode {
                crate::extra::scan_zcode()
            } else {
                crate::extra::scan()
            };
            if stopped(&stop) {
                return;
            }
            let mut live = HashSet::new();
            let mut hidden = HashSet::new();
            for (id, mut v) in rows {
                extras_live.remove(&id);
                if v["hiddenChild"] == true {
                    if !excluded.contains(&id) {
                        bridge::observed(&id, v);
                    }
                    hidden.insert(id);
                    continue;
                }
                // Remove vanished local transcripts (including finished ones)
                // on the next full scan. Never let a ZCode-only wake retire them.
                if v["status"] == "running" || id.starts_with("local:") || id.starts_with("hermes:")
                    || id.starts_with("mimocode:") || id.starts_with("opencode:") {
                    live.insert(id.clone());
                }
                if refresh_zcode && id.starts_with("zcode:") {
                    v["zPartsChanged"] = serde_json::json!(true);
                }
                bridge::observed(&id, v);
            }
            if only_zcode {
                // A writer may still hold the transaction. Only a scheduled
                // scan can retire rows absent from this opportunistic read.
                extras_live.extend(live);
                excluded.extend(hidden);
            } else {
                for id in &extras_live {
                    bridge::observed(
                        id,
                        serde_json::json!({"status":"stale","summary":"日志已移出观察范围","readonly":true}),
                    );
                }
                extras_live = live;
                excluded = hidden;
                extras_at = Instant::now()
                    + Duration::from_secs(if extras_live.is_empty() { 15 } else { 5 });
            }
        }
        let burst = queue.lock().unwrap_or_else(|p| p.into_inner()).due;
        let db_burst = changes.lock().unwrap_or_else(|p| p.into_inner()).due;
        let wake = reconcile
            .min(db_burst.unwrap_or(reconcile))
            .min(zcode_check_at.unwrap_or(reconcile))
            .min(extras_at)
            .min(burst.unwrap_or(reconcile))
            .min(follow.wake().unwrap_or(reconcile))
            .min(last_check + Duration::from_secs(30));
        thread::park_timeout(wake.saturating_duration_since(Instant::now()));
    }
}

#[cfg(test)]
#[path = "observe/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "observe/regression.rs"]
mod regression;
