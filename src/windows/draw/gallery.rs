//! The gallery is a virtual list. Snapshot the visible IDs into hit commands
//! so a delayed click can never apply a different pet after search or scrolling.
use super::*;
use std::{
    collections::{HashSet, VecDeque},
    sync::{
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    time::{Duration, Instant},
};
pub(crate) mod search;
mod source;
#[cfg(test)]
mod tests;
mod view;

pub(crate) const TIMER: usize = 0x5139;
const TOP: i32 = 165;
const HEIGHT: i32 = 378;
const ROW: i32 = 63;
const TRACK: Area = Area(640, TOP, 12, HEIGHT);
const INSPECT: usize = 100;
const GET: usize = 100_000;
const CACHE_COUNT: usize = 32;
const RAW_BUDGET: usize = 16 * 1024 * 1024;
const SETTLE: Duration = Duration::from_millis(165);

#[derive(Clone)]
struct Entry {
    slug: String,
    name: String,
    author: String,
    category: usize,
    search: String,
    installed: Option<packs::Pack>,
}
#[derive(Default)]
struct Index {
    entries: Vec<Entry>,
    local: HashMap<String, packs::Pack>,
    supplement: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Thumb,
    Inspect,
    Get,
}
struct Asset {
    bytes: Arc<Vec<u8>>,
    pixels: Vec<u8>,
    frames: Option<SheetFrames>,
    icon: Vec<u8>,
    id: String,
    pack: Option<packs::Pack>,
}
struct Thumbnail {
    index: usize,
    icon: Vec<u8>,
    bytes: Option<Arc<Vec<u8>>>,
}
struct Job {
    index: usize,
    purpose: Purpose,
    stale: Arc<AtomicBool>,
    rx: Receiver<Result<Asset, &'static str>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stale.store(true, Ordering::Relaxed);
    }
}
struct Sheet {
    frames: SheetFrames,
    pixels: Vec<u8>,
}
#[derive(Default)]
struct Browser {
    index: Index,
    manifest: Option<Receiver<Index>>,
    community: Option<Receiver<Vec<Entry>>>,
    failed: bool,
    query: String,
    category: usize,
    matches: Vec<usize>,
    offset: f64,
    slide: Option<(Instant, f64, f64)>,
    settle: Option<Instant>,
    dragging: Option<i32>,
    thumbs: VecDeque<Thumbnail>,
    jobs: Vec<Job>,
    errors: HashSet<usize>,
    inspect: Option<usize>,
    sheet: Option<Sheet>,
    fetching: Option<usize>,
    idle_choice: Option<usize>,
    animate: bool,
    action: usize,
    pin: bool,
    frame: u8,
}
thread_local! {static STATE:RefCell<Option<Browser>>=const{RefCell::new(None)};}
fn with<T: Default>(f: impl FnOnce(&mut Browser) -> T) -> T {
    STATE.with(|s| s.borrow_mut().as_mut().map(f).unwrap_or_default())
}
pub(crate) fn active() -> bool {
    STATE.with(|s| s.borrow().is_some())
}
pub(crate) fn close() {
    STATE.with(|s| *s.borrow_mut() = None)
}
pub(crate) fn listing() -> bool {
    with(|b| b.inspect.is_none())
}
pub(crate) fn interval() -> Option<u32> {
    with(|b| b.interval())
}
pub(crate) fn query(text: String) {
    with(|b| {
        if b.query != text {
            b.query = text;
            b.filter();
        }
    })
}
pub(crate) fn back() {
    if listing() {
        close()
    } else {
        with(|b| b.inspect(None))
    }
}
pub(crate) fn wheel(delta: i16, smooth: bool) {
    with(|b| {
        b.scroll(
            -f64::from(delta) * f64::from(ROW) / 120.,
            smooth && delta % 120 == 0,
        )
    })
}
pub(crate) fn keyboard(key: u16) -> bool {
    with(|b| {
        if b.inspect.is_some() {
            return false;
        }
        let step = match key {
            VK_UP => -ROW,
            VK_DOWN => ROW,
            VK_PRIOR => -HEIGHT,
            VK_NEXT => HEIGHT,
            VK_HOME => -b.limit(),
            VK_END => b.limit(),
            _ => return false,
        };
        b.scroll(f64::from(step), false);
        true
    })
}

impl Browser {
    // Add new community packs after the primary list has become interactive.
    // Do not move rows under the cursor or invalidate visible hit targets.
    fn append_community(&mut self, entries: Vec<Entry>) {
        let mut ids: HashSet<_> = self.index.entries.iter().map(|e| e.slug.clone()).collect();
        let needle = self.query.trim().to_lowercase();
        for e in entries {
            if !ids.insert(e.slug.clone()) {
                continue;
            }
            if (self.category == 0 || e.category == self.category) && e.search.contains(&needle) {
                self.matches.push(self.index.entries.len());
            }
            self.index.entries.push(e);
        }
    }
    fn filter(&mut self) {
        let q = self.query.trim().to_lowercase();
        self.matches = self
            .index
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                (self.category == 0 || e.category == self.category) && e.search.contains(&q)
            })
            .map(|(i, _)| i)
            .collect();
        self.offset = 0.;
        self.slide = None;
        self.dragging = None;
        self.defer();
    }
    fn defer(&mut self) {
        self.settle = Some(Instant::now() + SETTLE);
    }
    fn limit(&self) -> i32 {
        (self.matches.len() as i32 * ROW - HEIGHT).max(0)
    }
    fn visible(&self) -> impl Iterator<Item = (usize, i32)> + '_ {
        let offset = self.offset.round() as i32;
        self.matches
            .iter()
            .copied()
            .enumerate()
            .skip((offset / ROW) as usize)
            .map(move |(n, i)| (i, TOP + n as i32 * ROW - offset))
            .take_while(|(_, y)| *y < TOP + HEIGHT)
    }
    fn scroll(&mut self, step: f64, smooth: bool) {
        if self.inspect.is_some() {
            return;
        }
        let start = self
            .slide
            .filter(|(_, _, end)| (*end - self.offset) * step > 0.)
            .map_or(self.offset, |v| v.2);
        let end = (start + step).clamp(0., f64::from(self.limit()));
        self.slide = None;
        if smooth && end != self.offset {
            self.slide = Some((Instant::now(), self.offset, end))
        } else {
            self.offset = end
        }
        self.defer();
    }
    fn handle(&self) -> Option<Area> {
        let max = self.limit();
        if max == 0 {
            return None;
        }
        let size = (HEIGHT * HEIGHT / (max + HEIGHT)).max(25);
        let pos = (self.offset * f64::from(HEIGHT - size) / f64::from(max)).round() as i32;
        Some(Area(TRACK.0 + 4, TOP + pos, 4, size))
    }
    fn inspect(&mut self, index: Option<usize>) {
        self.inspect = index;
        self.sheet = None;
        self.slide = None;
        self.settle = None;
        self.pin = false;
        self.action = 0;
        self.frame = 1;
        if let Some(i) = index {
            self.errors.remove(&i);
        }
    }
    fn remember(&mut self, thumb: Thumbnail) {
        self.thumbs.retain(|t| t.index != thumb.index);
        self.thumbs.push_front(thumb);
        self.thumbs.truncate(CACHE_COUNT);
        let mut budget = RAW_BUDGET;
        for t in &mut self.thumbs {
            let size = t.bytes.as_ref().map_or(0, |v| v.len());
            if size > budget {
                t.bytes = None
            } else {
                budget -= size
            }
        }
    }
    fn thumb(&self, index: usize) -> Option<&Thumbnail> {
        self.thumbs.iter().find(|t| t.index == index)
    }
    fn missing(&self, i: usize) -> bool {
        self.thumb(i).is_none() && !self.errors.contains(&i)
    }
    fn interval(&self) -> Option<u32> {
        if self.slide.is_some() {
            return Some(16);
        }
        if self.failed {
            return None;
        }
        if self.index.entries.is_empty()
            || self.index.supplement
            || self.community.is_some()
            || !self.jobs.is_empty()
            || self.fetching.is_some()
            || self.inspect.is_some_and(|i| {
                !self.errors.contains(&i)
                    && self
                        .sheet
                        .as_ref()
                        .is_none_or(|s| self.animate && s.frames.len(self.action) > 1)
            })
            || (self.inspect.is_none() && self.visible().any(|(i, _)| self.missing(i)))
        {
            Some(100)
        } else {
            None
        }
    }
    fn schedule(&mut self) {
        if self.failed {
            return;
        }
        if self.index.entries.is_empty() {
            if self.manifest.is_none() {
                self.manifest = source::start(source::manifest);
            }
            return;
        }
        if self.index.supplement && self.fetching.is_none() && self.inspect.is_none() {
            if let Some(rx) = source::start(source::community) {
                self.index.supplement = false;
                self.community = Some(rx);
            }
        }
        let mut needs = Vec::new();
        if let Some(id) = self.fetching {
            needs.push((id, Purpose::Get));
        }
        if let Some(i) = self.inspect {
            if self.sheet.is_none() && !self.errors.contains(&i) {
                needs.push((i, Purpose::Inspect))
            }
        } else if self.slide.is_none()
            && self.dragging.is_none()
            && self.settle.is_none_or(|t| Instant::now() >= t)
        {
            needs.extend(
                self.visible()
                    .filter(|(i, _)| self.missing(*i))
                    .map(|(i, _)| (i, Purpose::Thumb)),
            );
        }
        for (i, purpose) in needs {
            if self.jobs.len() >= 2 {
                break;
            }
            if self.jobs.iter().any(|job| job.index == i) {
                continue;
            }
            let entry = self.index.entries[i].clone();
            let bytes = self.thumb(i).and_then(|t| t.bytes.clone());
            let stale = Arc::new(AtomicBool::new(false));
            let token = stale.clone();
            let Some(rx) = source::start(move || source::load(entry, bytes, purpose, &token))
            else {
                break;
            };
            self.jobs.push(Job {
                index: i,
                purpose,
                rx,
                stale,
            });
        }
    }
    fn needed(&self, i: usize, purpose: Purpose) -> bool {
        match purpose {
            Purpose::Get => self.fetching == Some(i),
            Purpose::Inspect => self.inspect == Some(i),
            Purpose::Thumb => {
                self.inspect == Some(i)
                    || self.fetching == Some(i)
                    || (self.inspect.is_none() && self.visible().any(|(v, _)| v == i))
            }
        }
    }
    fn tick(&mut self, animate: bool) -> Update {
        let mut update = Update::default();
        self.animate = animate;
        if let Some((start, from, to)) = self.slide {
            let t = start.elapsed().as_secs_f64() / 0.14;
            self.offset = to + (from - to) * scroll::glide_remaining(t);
            if t >= 1. {
                self.slide = None;
            }
            update.dirty = true;
        }
        if let Some(sheet) = self.sheet.as_ref().filter(|_| animate) {
            let n = sheet.frames.len(self.action).max(1) as u8;
            self.frame = self.frame % n + 1;
            update.dirty = n > 1;
        }
        if let Some(rx) = &self.manifest {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return update,
                result => {
                    self.index = result.unwrap_or_default();
                    self.manifest = None;
                    self.failed = self.index.entries.is_empty();
                    self.filter();
                    self.settle = None;
                    update.dirty = true;
                }
            }
        }
        if let Some(rx) = &self.community {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                result => {
                    self.community = None;
                    self.append_community(result.unwrap_or_default());
                    update.dirty = true;
                }
            }
        }
        for slot in (0..self.jobs.len()).rev() {
            let job = &self.jobs[slot];
            if !self.needed(job.index, job.purpose) {
                self.jobs.swap_remove(slot);
                continue;
            }
            let result = match job.rx.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Disconnected) => Err("加载失败，请重试。"),
                Err(TryRecvError::Empty) => continue,
            };
            let job = self.jobs.swap_remove(slot);
            let i = job.index;
            update.dirty = true;
            if job.purpose == Purpose::Get {
                self.fetching = None
            }
            let asset = match result {
                Ok(asset) => asset,
                Err(reason) => {
                    self.errors.insert(i);
                    if job.purpose == Purpose::Get {
                        update.error = Some(reason);
                    }
                    continue;
                }
            };
            self.errors.remove(&i);
            if let Some(pack) = asset.pack {
                let result = install_sheet(&asset.bytes, asset.pixels, &pack);
                if let Err(reason) = result {
                    update.error = Some(reason);
                    self.errors.insert(i);
                    continue;
                }
                if let Some(row) = self.idle_choice.take() {
                    if let Err(reason) = playback::assign(0, Some(row)) {
                        update.error = Some(reason)
                    }
                }
                self.index.entries[i].installed = Some(pack);
                self.inspect(None);
                update.installed = true;
            } else {
                if let Some(p) = self.index.local.get(&asset.id) {
                    self.index.entries[i].installed = Some(p.clone());
                }
                if let Some(frames) = asset.frames {
                    self.action = frames.first();
                    self.sheet = Some(Sheet {
                        frames,
                        pixels: asset.pixels,
                    });
                }
            }
            self.remember(Thumbnail {
                index: i,
                icon: asset.icon,
                bytes: Some(asset.bytes),
            });
        }
        self.schedule();
        update
    }
}

#[derive(Default)]
pub(crate) struct Update {
    pub dirty: bool,
    pub installed: bool,
    pub error: Option<&'static str>,
}
pub(crate) fn tick(animate: bool) -> Update {
    with(|b| b.tick(animate))
}

pub(crate) fn pointer(message: u32, x: i32, y: i32) -> bool {
    with(|b| {
        if b.inspect.is_some() {
            return false;
        }
        let Some(handle) = b.handle() else {
            return false;
        };
        match message {
            WM_LBUTTONDOWN if TRACK.contains(x, y) => {
                b.slide = None;
                b.dragging = Some(if handle.contains(handle.0, y) {
                    y - handle.1
                } else {
                    handle.3 / 2
                });
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if b.dragging.is_some() => {}
            WM_CAPTURECHANGED => {
                b.dragging = None;
                return false;
            }
            _ => return false,
        }
        let span = HEIGHT - handle.3;
        let pos = (y - TOP - b.dragging.unwrap_or(0)).clamp(0, span);
        b.offset = f64::from(pos) * f64::from(b.limit()) / f64::from(span);
        b.defer();
        if message == WM_LBUTTONUP {
            b.dragging = None;
        }
        true
    })
}

pub(crate) fn command(i: usize) {
    if i == 0 {
        let mut b = Browser::default();
        b.schedule();
        STATE.with(|s| *s.borrow_mut() = Some(b));
        return;
    }
    if i == 1 {
        close();
        return;
    }
    with(|b| {
        match i {
            2 => b.inspect(None),
            3 => b.failed = false,
            4 => {
                b.query.clear();
                b.filter();
            }
            5 => b.pin = !b.pin,
            6 => {
                if let Some(id) = b.inspect {
                    b.inspect(Some(id))
                }
            }
            10..=13 => {
                b.category = i - 10;
                b.filter()
            }
            20..=28 => {
                if b.sheet.as_ref().is_some_and(|s| s.frames.has(i - 20)) {
                    b.action = i - 20;
                    b.frame = 1;
                }
            }
            GET.. if i - GET < b.index.entries.len() && b.fetching.is_none() => {
                b.errors.remove(&(i - GET));
                b.idle_choice = (b.inspect == Some(i - GET) && b.pin).then_some(b.action);
                b.fetching = Some(i - GET);
            }
            INSPECT..GET if i - INSPECT < b.index.entries.len() && b.fetching.is_none() => {
                b.inspect(Some(i - INSPECT))
            }
            _ => {}
        }
        b.schedule();
    });
}
pub(crate) fn paint(f: &mut Frame) {
    with(|b| view::paint(f, b));
}
