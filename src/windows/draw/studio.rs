//! Native settings for the selected pet. Only the four visible thumbnails
//! are decoded, off-thread; switching pages drops the previous receiver.
use super::*;
use playback::MOODS;
use std::{
    sync::mpsc::{self, Receiver},
    time::Instant,
};

const PER_PAGE: usize = 4;
pub(crate) const CHOOSE_FILE: usize = 41;
pub(crate) const EXPORT_CODEX: usize = 44;
pub(crate) const IMPORT_PACK: usize = 45;
const SELECT_MOOD: usize = 60;
const PREVIEW_ORDER: [usize; MOODS.len()] = [0, 1, 7, 8, 9, 10, 2, 11, 3, 4, 12, 13, 14, 5, 6];
const PREVIEW_STEP_MS: u128 = 2_000;

fn preview_mood(elapsed: u128) -> Option<usize> {
    let step = usize::try_from(elapsed / PREVIEW_STEP_MS).ok()?;
    PREVIEW_ORDER.get(step).copied()
}

#[derive(Default)]
struct Creator {
    name: String,
    bytes: Vec<u8>,
    pixels: Vec<u8>,
}
#[derive(Default)]
struct Studio {
    pets: Vec<packs::Pack>,
    listing: Option<Receiver<Vec<packs::Pack>>>,
    page: usize,
    images: [Option<Vec<u8>>; PER_PAGE],
    pending: Option<Receiver<(usize, Vec<u8>)>>,
    mood: usize,
    hover: Option<(usize, Instant)>,
    preview: Option<Instant>,
    single: bool,
    creator: Option<Creator>,
    more: bool,
    note: String,
    failed: bool,
}
struct Transfer {
    importing: bool,
    result: Receiver<Result<usize, &'static str>>,
}
thread_local! {
    static LOCAL: RefCell<Studio> = RefCell::new(Studio::default());
    // A transfer outlives the settings tab. Its result is collected when
    // the user next visits, even if the window was closed mid-operation.
    static TRANSFER: RefCell<Option<Transfer>> = const { RefCell::new(None) };
}

pub(crate) fn transferring() -> bool {
    TRANSFER.with(|job| job.borrow().is_some())
}
pub(crate) fn transfer(path: std::path::PathBuf, importing: bool) -> Result<(), &'static str> {
    if transferring() {
        return Err("角色包正在处理，请稍候。");
    }
    let (tx, result) = mpsc::channel();
    std::thread::Builder::new()
        .name("pet-transfer".into())
        .spawn(move || {
            let _ = tx.send(packs::transfer(&path, importing));
        })
        .map_err(|_| "无法启动角色包任务。")?;
    TRANSFER.with(|job| *job.borrow_mut() = Some(Transfer { importing, result }));
    LOCAL.with(|s| s.borrow_mut().note.clear());
    Ok(())
}
fn poll_transfer() {
    let Some((importing, result)) = TRANSFER.with(|job| {
        let mut job = job.borrow_mut();
        let pending = job.as_ref()?;
        let result = match pending.result.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Disconnected) => Err("角色包处理意外中止。"),
            Err(mpsc::TryRecvError::Empty) => return None,
        };
        Some((job.take()?.importing, result))
    }) else {
        return;
    };
    // Rediscover only. Never replace the active sheet or its assignments,
    // and do not discard a draft in case the user left the tools page.
    LOCAL.with(|s| {
        let mut state = s.borrow_mut();
        state.failed = result.is_err();
        state.note = match result {
            Ok(n) if importing => format!("已导入 {n} 个角色，当前宠物保持不变。"),
            Ok(n) => format!("已打包 {n} 个 Codex 角色。"),
            Err(reason) => reason.to_owned(),
        };
        if importing && result.is_ok() {
            state.rescan();
        }
    });
}

fn page_for_selection(pets: &[packs::Pack]) -> usize {
    let selected = playback::selection().1;
    pets.iter()
        .position(|p| Some(&p.path) == selected.as_ref())
        .map_or(0, |i| (i + 1) / PER_PAGE)
}

impl Studio {
    // Discovery hashes whole atlases for deduplication, so keep it off the
    // UI thread as well as decoding, importing and exporting.
    fn rescan(&mut self) {
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("pet-scan".into())
            .spawn(move || {
                let _ = tx.send(packs::discover());
            })
            .is_ok()
        {
            self.listing = Some(rx);
        } else {
            self.failed = true;
            self.note = "无法读取宠物列表，请刷新。".into();
        }
    }
    fn poll_list(&mut self) {
        let Some(rx) = &self.listing else { return };
        match rx.try_recv() {
            Ok(pets) => {
                self.pets = pets;
                self.page = page_for_selection(&self.pets);
                self.thumbnails();
            }
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.failed = true;
                self.note = "无法读取宠物列表，请刷新。".into();
            }
        }
        self.listing = None;
    }
    fn pages(&self) -> usize {
        (1 + self.pets.len()).div_ceil(PER_PAGE)
    }
    fn thumbnails(&mut self) {
        self.images = Default::default();
        let mut paths = Vec::new();
        for slot in 0..PER_PAGE {
            let i = self.page * PER_PAGE + slot;
            if i == 0 {
                self.images[slot] = Some(agenthub::pet::render(0, 0));
            } else if let Some(pack) = self.pets.get(i - 1) {
                paths.push((slot, pack.path.clone()));
            }
        }
        self.pending = None;
        if paths.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            for (slot, path) in paths {
                let pixels = bounded_bytes(&path)
                    .and_then(|b| decode_sheet(&b))
                    .and_then(|p| tile(&p, 0, 0))
                    .unwrap_or_default();
                if tx.send((slot, pixels)).is_err() {
                    break;
                }
            }
        });
    }
}

pub(crate) fn open() {
    // Preserve the single, unlabelled sheet from older AgentHub builds.
    // New installs already have a manifest in the managed collection.
    if has_sheet() && playback::selection().1.is_none() {
        if let Some(data) = sheet_path().and_then(|p| bounded_bytes(&p)) {
            if let Ok(pack) = packs::create("我的宠物", &data) {
                playback::load(Some(&data), Some(&pack), true);
            }
        }
    }
    let mut next = Studio::default();
    next.thumbnails();
    next.rescan();
    LOCAL.with(|s| *s.borrow_mut() = next);
}

pub(crate) fn close() {
    LOCAL.with(|s| *s.borrow_mut() = Studio::default());
}
pub(crate) fn more() -> bool {
    LOCAL.with(|s| s.borrow().more)
}
pub(crate) fn needs_timer() -> bool {
    LOCAL.with(|s| {
        let state = s.borrow();
        state.pending.is_some()
            || state.listing.is_some()
            || state.hover.is_some()
            || state.preview.is_some()
            || transferring()
    })
}
pub(crate) fn tick() {
    poll_transfer();
    LOCAL.with(|s| {
        let mut state = s.borrow_mut();
        state.poll_list();
        while let Some(rx) = &state.pending {
            match rx.try_recv() {
                Ok((i, image)) => state.images[i] = Some(image),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => state.pending = None,
            }
        }
        if state.preview.is_some_and(|t| {
            if state.single {
                t.elapsed().as_millis() >= PREVIEW_STEP_MS
            } else {
                preview_mood(t.elapsed().as_millis()).is_none()
            }
        }) {
            state.preview = None;
        }
    });
}
pub(crate) fn hover(cmd: Option<&Cmd>, animate: bool) -> bool {
    let row = match cmd {
        Some(Cmd::Preference("studio", i @ 20..=28)) if animate => Some(*i - 20),
        _ => None,
    };
    LOCAL.with(|s| {
        let mut state = s.borrow_mut();
        if state.hover.map(|h| h.0) == row {
            return false;
        }
        state.hover = row.map(|i| (i, Instant::now()));
        true
    })
}

pub(crate) fn input(code: u32) -> bool {
    LOCAL.with(|s| {
        let mut state = s.borrow_mut();
        let Some(draft) = state.creator.as_mut() else {
            return false;
        };
        match code {
            8 => {
                draft.name.pop();
            }
            _ => {
                if let Some(ch) = char::from_u32(code).filter(|ch| !ch.is_control()) {
                    if draft.name.chars().count() < 40 {
                        draft.name.push(ch);
                    }
                }
            }
        }
        true
    })
}

pub(crate) fn draft_sheet(name: String, bytes: Vec<u8>, pixels: Vec<u8>) {
    LOCAL.with(|s| {
        if let Some(draft) = s.borrow_mut().creator.as_mut() {
            if draft.name.is_empty() {
                draft.name = name.chars().take(40).collect();
            }
            draft.bytes = bytes;
            draft.pixels = pixels;
        }
    });
}

fn export(target: &str) -> Result<&'static str, &'static str> {
    let (name, bytes) = if has_sheet() {
        let bytes = sheet_path()
            .and_then(|p| bounded_bytes(&p))
            .ok_or("无法读取当前图集。")?;
        if decode_sheet(&bytes).is_none() {
            return Err("当前宠物图集无效。");
        }
        (playback::selection().0, bytes)
    } else {
        (
            format!("AgentHub {}", playback::builtin_name()),
            packs::builtin_sheet(),
        )
    };
    let pack = packs::export(&name, &bytes, target)?;
    if target == "codex" {
        return Ok("已导出，请在 Codex 宠物列表选择。");
    }
    // Use the shell's PIDL API instead of interpolating paths into a
    // command line. The Windows AgentPet app uses its own private store.
    unsafe {
        let item = ILCreateFromPathW(wide(&pack.path.to_string_lossy()).as_ptr());
        if !item.is_null() {
            SHOpenFolderAndSelectItems(item, 0, null(), 0);
            ILFree(item);
        }
    }
    Ok("已导出，在 AgentPet「创建宠物」选择图集。")
}

// Returns true only for changes affecting the current desktop artwork.
pub(crate) fn command(index: usize) -> Result<bool, &'static str> {
    if index == 32 {
        LOCAL.with(|s| {
            let mut state = s.borrow_mut();
            if state.listing.is_none() {
                state.note.clear();
                state.rescan();
            }
        });
        return Ok(false);
    }
    if matches!(index, 34 | 35) {
        let note = export(if index == 34 { "agentpet" } else { "codex" })?;
        LOCAL.with(|s| {
            let mut state = s.borrow_mut();
            state.failed = false;
            state.note = note.into();
        });
        return Ok(false);
    }
    let changed = LOCAL.with(|s| {
        let mut state = s.borrow_mut();
        state.note.clear();
        state.failed = false;
        state.hover = None;
        if !matches!(index, 30 | 37) {
            state.preview = None;
        }
        match index {
            0..=3 => {
                let i = state.page * PER_PAGE + index;
                if i == 0 {
                    reset_sheet();
                } else {
                    let pack = state.pets.get(i - 1).ok_or("请刷新宠物列表。")?;
                    let bytes = bounded_bytes(&pack.path).ok_or("找不到宠物图集。")?;
                    let pixels = decode_sheet(&bytes).ok_or("无法读取宠物图集。")?;
                    install_sheet(&bytes, pixels, pack)?;
                }
                return Ok(true);
            }
            i if (SELECT_MOOD..SELECT_MOOD + MOODS.len()).contains(&i) => {
                state.mood = i - SELECT_MOOD
            }
            20..=29 => {
                playback::assign(state.mood, (index != 29).then_some(index - 20))?;
                return Ok(true);
            }
            30 | 37 => {
                let single = index == 37;
                state.preview =
                    (state.preview.is_none() || state.single != single).then(Instant::now);
                state.single = single;
            }
            31 if state.page > 0 => {
                state.page -= 1;
                state.thumbnails();
            }
            33 if state.page + 1 < state.pages() => {
                state.page += 1;
                state.thumbnails();
            }
            36 => state.more = !state.more,
            40 => state.creator = Some(Creator::default()),
            42 => state.creator = None,
            43 => {
                let draft = state.creator.as_ref().ok_or("请选择图集。")?;
                if draft.name.trim().is_empty() {
                    return Err("请输入宠物名称。");
                }
                if draft.pixels.is_empty() {
                    return Err("请选择 8 × 9 图集。");
                }
                create_sheet(draft.name.trim(), &draft.bytes, draft.pixels.clone())?;
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    })?;
    if index == 43 && changed {
        open();
    }
    Ok(changed)
}

fn cmd(i: usize) -> Cmd {
    Cmd::Preference("studio", i)
}
fn label(name: &str) -> String {
    if name.chars().count() > 7 {
        format!("{}…", name.chars().take(6).collect::<String>())
    } else {
        name.to_string()
    }
}
fn card(f: &mut Frame, a: Area, selected: bool) {
    if selected {
        f.card(a, 10, SKY_BG, SKY);
    } else {
        f.card(a, 10, CARD_HI, BORDER_1);
    }
}

impl Creator {
    fn paint(&self, f: &mut Frame) {
        f.text(Area(190, 62, 280, 32), "创建宠物", -17, WHITE);
        f.button(Area(558, 62, 84, 30), "取消", FAINT, BTN, cmd(42));
        f.card(Area(190, 108, 452, 348), 14, TILE, BORDER_1);
        f.text(Area(208, 124, 390, 24), "宠物名称", -14, WHITE);
        f.card(Area(206, 156, 418, 36), 9, INPUT, BORDER_2);
        let title = if self.name.is_empty() {
            "直接键入名称，或先选择图集".into()
        } else {
            format!("{}│", self.name)
        };
        f.text(
            Area(216, 156, 398, 36),
            title,
            14,
            if self.name.is_empty() { FAINT } else { WHITE },
        );
        f.text(Area(208, 218, 396, 24), "精灵图集", -14, WHITE);
        f.text(
            Area(208, 244, 414, 26),
            "使用透明 PNG 或 WebP，横向 8 帧、纵向 9 个动作。",
            13,
            FAINT,
        );
        if let Some(px) = (!self.pixels.is_empty())
            .then(|| tile(&self.pixels, 0, 0))
            .flatten()
        {
            f.ops.push(Op::Sprite(Area(223, 294, 96, 96), px));
        } else {
            f.center(Area(208, 294, 130, 96), "未选择图集", 13, FAINT);
        }
        f.button(
            Area(370, 326, 170, 34),
            "选择图集…",
            WHITE,
            BTN,
            cmd(CHOOSE_FILE),
        );
        f.button(
            Area(477, 474, 165, 36),
            "创建并使用",
            ON_PRIMARY,
            PRIMARY,
            cmd(43),
        );
    }
}

pub(crate) fn paint(f: &mut Frame, enabled: bool, animate: bool) {
    LOCAL.with(|s| {
        let state = s.borrow();
        if let Some(draft) = &state.creator {
            return draft.paint(f);
        }
        let (name, path) = playback::selection();
        f.text(Area(190, 54, 96, 30), "已安装皮肤", -14, WHITE);
        let selected_name = if has_sheet() {
            let source = state
                .pets
                .iter()
                .find(|p| Some(&p.path) == path.as_ref())
                .map_or("AgentHub", |p| p.source.as_str());
            format!("{} · {}", label(&name), source)
        } else {
            format!("{} · AgentHub", playback::builtin_name())
        };
        f.text(Area(275, 54, 159, 30), selected_name, 12, FAINT);
        if state.listing.is_some() {
            f.center(Area(436, 54, 118, 30), "正在读取…", 12, FAINT);
        } else if state.pages() > 1 {
            if state.page > 0 {
                f.button(Area(436, 55, 28, 26), "‹", WHITE, TILE, cmd(31));
            }
            f.center(
                Area(465, 54, 60, 30),
                format!("{}/{}", state.page + 1, state.pages()),
                12,
                FAINT,
            );
            if state.page + 1 < state.pages() {
                f.button(Area(526, 55, 28, 26), "›", WHITE, TILE, cmd(33));
            }
        }
        f.button(
            Area(562, 55, 80, 26),
            if enabled {
                "隐藏桌宠"
            } else {
                "显示桌宠"
            },
            SKY,
            TILE,
            Cmd::Pet,
        );
        f.card(Area(190, 89, 452, 126), 13, TILE, BORDER_1);
        for slot in 0..PER_PAGE {
            let i = state.page * PER_PAGE + slot;
            let (title, selected, source) = if i == 0 {
                (playback::builtin_name(), !has_sheet(), "AgentHub")
            } else if let Some(p) = state.pets.get(i - 1) {
                (
                    p.name.as_str(),
                    path.as_ref() == Some(&p.path),
                    p.source.as_str(),
                )
            } else {
                break;
            };
            let x = 199 + slot as i32 * 110;
            let a = Area(x, 97, 104, 76);
            card(f, a, selected);
            match &state.images[slot] {
                Some(px) if !px.is_empty() => {
                    f.ops.push(Op::Sprite(Area(x + 31, 98, 42, 42), px.clone()))
                }
                None if i == 0 => f.sprite(Area(x + 31, 98, 42, 42), 0, 0),
                Some(_) => f.center(Area(x, 98, 104, 40), "图集无效", 12, RED),
                None => f.center(Area(x, 98, 104, 40), "…", 14, FAINT),
            }
            f.center(
                Area(x + 4, 138, 96, 18),
                label(title),
                12,
                if selected { WHITE } else { FAINT },
            );
            f.center(
                Area(x + 4, 155, 96, 15),
                source,
                11,
                if source == "Codex" { SKY } else { FAINT },
            );
            f.hit(a, cmd(slot));
        }
        if state.pets.is_empty() && state.listing.is_none() {
            f.card(Area(310, 97, 323, 76), 10, TRACK, BORDER_1);
            f.text(Area(327, 107, 284, 25), "添加更多皮肤", -14, WHITE);
            f.text(Area(327, 134, 292, 24), "从社区图库安装，也可以用自己的图集创建。", 12, FAINT);
        }
        f.button(
            Area(199, 180, 94, 27),
            "社区图库",
            SKY,
            BTN,
            Cmd::Preference("gallery", 0),
        );
        f.button(Area(300, 180, 94, 27), "创建宠物…", WHITE, BTN, cmd(40));
        f.button(Area(401, 180, 68, 27), "刷新", FAINT, BTN, cmd(32));
        f.button(
            Area(476, 180, 157, 27),
            "动作与功耗  ›",
            FAINT,
            BTN,
            cmd(36),
        );
        let elapsed = state.preview.map(|t| t.elapsed().as_millis());
        let mood = elapsed
            .filter(|_| !state.single)
            .and_then(preview_mood)
            .unwrap_or(state.mood);
        let row = playback::clip(mood);
        let frame = if animate && (mood != 5 || playback::animated_sleep()) {
            let period = if mood == 5 { 500 } else { 125 };
            elapsed.map_or(0, |t| (t % PREVIEW_STEP_MS / period) as u8 + 1)
        } else {
            0
        };

        // Local playback never changes a real session. The stage tint follows
        // the currently previewed state even while the editor stays selected.
        let tint = playback::tint(mood);
        f.card(Area(190, 228, 145, 276), 14, TILE, BORDER_1);
        playback::badge(f, 209, 243, mood);
        f.text(Area(234, 239, 96, 25), MOODS[mood], -14, mix(tint, WHITE, 0.2));
        f.fill(Area(204, 272, 117, 117), 58, mix(TILE, tint, 0.09));
        f.fill(Area(216, 284, 93, 93), 46, mix(TILE, tint, 0.075));
        let preview_area = Area(208, 276, 109, 109);
        let action = if playback::native_sleep(mood) {
            f.sprite(preview_area, 6, 0);
            "默认睡姿"
        } else {
            f.clip(preview_area, row, frame);
            playback::SHEET_ACTIONS[row]
        };
        f.center(
            Area(196, 390, 133, 26),
            if elapsed.is_some() { format!("预览 · {action}") } else { action.into() },
            12,
            FAINT,
        );
        let direct = if state.single && state.preview.is_some() {
            "停止播放".to_owned()
        } else {
            format!("播放{}", MOODS[state.mood])
        };
        f.button(Area(201, 421, 123, 31), direct, ON_PRIMARY, PRIMARY, cmd(37));
        f.button(
            Area(201, 460, 123, 31),
            if state.preview.is_some() && !state.single { "停止预览" } else { "全部预览" },
            SKY,
            BTN,
            cmd(30),
        );

        f.card(Area(345, 228, 297, 276), 14, TILE, BORDER_1);
        f.text(Area(358, 234, 180, 24), "任务状态", -13, WHITE);
        f.text(Area(534, 234, 100, 24), "选择后预览", 12, MUTED);
        f.card(Area(353, 262, 281, 86), 9, TRACK, BORDER_1);
        for (slot, i) in PREVIEW_ORDER.into_iter().enumerate() {
            let a = Area(356 + (slot % 5) as i32 * 55, 265 + (slot / 5) as i32 * 27, 54, 26);
            let selected = state.mood == i;
            if selected {
                let tint = playback::tint(i);
                f.card(a, 7, mix(TRACK, tint, 0.25), mix(TRACK, tint, 0.46));
            }
            f.center(a, MOODS[i], if selected { -12 } else { 12 }, if selected { WHITE } else { FAINT });
            f.hit(a, cmd(i + SELECT_MOOD));
        }
        f.text(Area(358, 350, 114, 26), "动作绑定", -13, WHITE);
        f.text(Area(511, 350, 124, 26), "点击动作即保存", 12, MUTED);
        for (slot, row) in (0..9).filter(|&r| playback::frame_count(r) > 0).enumerate() {
            let x = 354 + (slot % 5) as i32 * 56;
            let y = 378 + (slot / 5) as i32 * 59;
            let selected = !playback::native_sleep(state.mood) && playback::clip(state.mood) == row;
            let a = Area(x, y, 53, 55);
            card(f, a, selected);
            let hover_period = if state.mood == 5 { 500 } else { 125 };
            let frame = state.hover.filter(|h| animate && h.0 == row).map_or(0, |h| {
                (h.1.elapsed().as_millis() / hover_period % playback::frame_count(row) as u128) as u8 + 1
            });
            f.clip(Area(x + 10, y + 2, 33, 33), row, frame);
            f.center(
                Area(x, y + 34, 53, 19),
                playback::SHEET_ACTIONS[row],
                12,
                if selected { WHITE } else { FAINT },
            );
            f.hit(a, cmd(20 + row));
        }
        f.button(Area(578, 437, 53, 55), "还原", SKY, BTN, cmd(29));
        let note = if !state.note.is_empty() {
            state.note.as_str()
        } else if animate {
            "悬停查看动作。预览仅在此窗口播放，不影响当前任务。"
        } else {
            "已减少动态效果，预览仅显示各状态的静态画面。"
        };
        f.text(Area(192, 508, 450, 24), note, 12, if state.failed { RED } else { FAINT });
    });
}

pub(crate) fn tools(f: &mut Frame) {
    f.button(Area(194, 55, 120, 28), "‹ 返回宠物", SKY, TILE, cmd(36));
    if transferring() {
        f.center(Area(323, 55, 315, 28), "正在处理角色包…", 13, FAINT);
    } else {
        f.button(
            Area(323, 55, 160, 28),
            "打包 Codex 角色",
            WHITE,
            TILE,
            cmd(EXPORT_CODEX),
        );
        f.button(
            Area(492, 55, 146, 28),
            "导入角色包",
            WHITE,
            TILE,
            cmd(IMPORT_PACK),
        );
    }
    f.button(
        Area(194, 462, 214, 32),
        "导出 AgentPet",
        WHITE,
        TILE,
        cmd(34),
    );
    f.button(Area(420, 462, 218, 32), "导出 Codex", WHITE, TILE, cmd(35));
    LOCAL.with(|s| {
        let state = s.borrow();
        f.text(
            Area(194, 500, 442, 26),
            state.note.clone(),
            13,
            if state.failed { RED } else { MINT },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_keeps_selection_and_disables_duplicate_commands() {
        close();
        let (tx, result) = mpsc::channel();
        TRANSFER.with(|t| {
            *t.borrow_mut() = Some(Transfer {
                importing: false,
                result,
            })
        });
        assert!(needs_timer());
        let mut f = Frame::with_size(96, 664, 562, Area(0, 0, 1, 1), None);
        tools(&mut f);
        for i in [EXPORT_CODEX, IMPORT_PACK] {
            assert!(!f.hits.iter().any(|(_, c)| *c == cmd(i)));
        }
        let before = playback::selection();
        assert_eq!(command(SELECT_MOOD + 11), Ok(false));
        tx.send(Ok(10)).unwrap();
        tick();
        assert!(!needs_timer());
        assert_eq!(playback::selection(), before);
        LOCAL.with(|s| {
            assert_eq!(s.borrow().mood, 11);
            assert!(s.borrow().note.contains("10"));
        });
        tools(&mut f);
        for i in [EXPORT_CODEX, IMPORT_PACK] {
            assert!(f.hits.iter().any(|(_, c)| *c == cmd(i)));
        }
        close();
    }
    #[test]
    fn clip_grid_and_tabs_remain_individually_clickable() {
        close();
        LOCAL.with(|s| s.borrow_mut().thumbnails());
        for dpi in [72, 96, 144, 192] {
            let mut f = Frame::with_size(dpi, 664, 562, Area(0, 0, 1, 1), None);
            paint(&mut f, true, true);
            for action in (SELECT_MOOD..SELECT_MOOD + MOODS.len())
                .chain(20..31)
                .chain([0, 32, 36, 37, 40])
            {
                let (a, _) = f.hits.iter().find(|(_, c)| *c == cmd(action)).unwrap();
                let hit = f
                    .at(px(dpi, a.0 + a.2 / 2), px(dpi, a.1 + a.3 / 2))
                    .unwrap();
                assert!(f.hits[hit].1 == cmd(action));
            }
        }
        close();
    }
    #[test]
    fn preview_visits_all_states_and_new_tabs_select_independently() {
        let mut visited = std::collections::HashSet::new();
        for slot in 0..MOODS.len() as u128 {
            let mood = preview_mood(slot * PREVIEW_STEP_MS).unwrap();
            assert!(visited.insert(mood));
            assert_eq!(command(SELECT_MOOD + mood), Ok(false));
            assert_eq!(LOCAL.with(|s| s.borrow().mood), mood);
        }
        assert_eq!(preview_mood(29_999), Some(6));
        assert_eq!(preview_mood(30_000), None);
        close();
    }
    #[test]
    fn selected_mood_plays_locally_without_starting_the_full_sequence() {
        close();
        assert_eq!(command(SELECT_MOOD + 6), Ok(false));
        assert_eq!(command(37), Ok(false));
        LOCAL.with(|s| {
            let state = s.borrow();
            assert!(state.single && state.preview.is_some());
            assert_eq!(state.mood, 6);
        });
        assert_eq!(command(37), Ok(false));
        assert!(!needs_timer());
        close();
    }
    #[test]
    fn preview_is_local_and_timers_stop_after_hover_or_dismissal() {
        close();
        assert!(!needs_timer());
        assert!(!hover(Some(&cmd(22)), false));
        assert!(hover(Some(&cmd(22)), true));
        assert!(needs_timer());
        assert!(hover(None, true));
        assert!(!needs_timer());
        assert_eq!(command(30), Ok(false));
        assert!(needs_timer());
        assert_eq!(command(30), Ok(false));
        assert!(!needs_timer());
        assert_eq!(command(40), Ok(false));
        assert!(input('獭' as u32));
        assert_eq!(command(43), Err("请选择 8 × 9 图集。"));
        close();
        assert!(!needs_timer());
    }
}
