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
const PREVIEW_ORDER: [usize; MOODS.len()] = [0, 1, 2, 4, 3, 5, 6];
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
    page: usize,
    images: [Option<Vec<u8>>; PER_PAGE],
    pending: Option<Receiver<(usize, Vec<u8>)>>,
    mood: usize,
    hover: Option<(usize, Instant)>,
    preview: Option<Instant>,
    single: bool,
    creator: Option<Creator>,
    more: bool,
    note: &'static str,
}
thread_local! {static LOCAL: RefCell<Studio> = RefCell::new(Studio::default());}

impl Studio {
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
    let pets = packs::discover();
    let selected = playback::selection().1;
    let page = pets
        .iter()
        .position(|p| Some(&p.path) == selected.as_ref())
        .map_or(0, |i| (i + 1) / PER_PAGE);
    let mut next = Studio {
        pets,
        page,
        ..Default::default()
    };
    next.thumbnails();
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
        state.pending.is_some() || state.hover.is_some() || state.preview.is_some()
    })
}
pub(crate) fn tick() {
    LOCAL.with(|s| {
        let mut state = s.borrow_mut();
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
        open();
        return Ok(false);
    }
    if matches!(index, 34 | 35) {
        let note = export(if index == 34 { "agentpet" } else { "codex" })?;
        LOCAL.with(|s| s.borrow_mut().note = note);
        return Ok(false);
    }
    let changed = LOCAL.with(|s| {
        let mut state = s.borrow_mut();
        state.note = "";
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
            10..=16 => state.mood = index - 10,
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
    let Area(x, y, w, h) = a;
    let inset = if selected { 2 } else { 1 };
    f.fill(
        a,
        11,
        if selected {
            SKY
        } else {
            mix(TILE, FAINT, 0.19)
        },
    );
    f.fill(
        Area(x + inset, y + inset, w - 2 * inset, h - 2 * inset),
        11 - inset,
        if selected { mix(TILE, SKY, 0.13) } else { TILE },
    );
}

impl Creator {
    fn paint(&self, f: &mut Frame) {
        f.text(Area(190, 62, 280, 32), "创建宠物", -17, WHITE);
        f.button(Area(558, 62, 84, 30), "取消", FAINT, TILE, cmd(42));
        f.fill(Area(190, 108, 452, 348), 16, TILE);
        f.text(Area(208, 124, 390, 24), "宠物名称", -14, WHITE);
        f.fill(Area(206, 156, 418, 36), 8, BASE);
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
        f.text(Area(190, 54, 96, 30), "选择宠物", -15, WHITE);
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
        if state.pages() > 1 {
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
        f.fill(Area(190, 89, 452, 126), 13, TILE);
        for slot in 0..PER_PAGE {
            let i = state.page * PER_PAGE + slot;
            let (title, selected) = if i == 0 {
                (playback::builtin_name(), !has_sheet())
            } else if let Some(p) = state.pets.get(i - 1) {
                (p.name.as_str(), path.as_ref() == Some(&p.path))
            } else {
                break;
            };
            let x = 199 + slot as i32 * 110;
            let a = Area(x, 97, 104, 76);
            card(f, a, selected);
            match &state.images[slot] {
                Some(px) if !px.is_empty() => {
                    f.ops.push(Op::Sprite(Area(x + 27, 99, 50, 50), px.clone()))
                }
                Some(_) => f.center(Area(x, 99, 104, 50), "图集无效", 12, RED),
                None => f.center(Area(x, 99, 104, 50), "…", 14, FAINT),
            }
            f.center(
                Area(x + 4, 147, 96, 23),
                label(title),
                12,
                if selected { WHITE } else { FAINT },
            );
            f.hit(a, cmd(slot));
        }
        f.button(
            Area(199, 180, 94, 27),
            "浏览宠物…",
            WHITE,
            BTN,
            Cmd::Preference("gallery", 0),
        );
        f.button(Area(300, 180, 94, 27), "创建宠物…", WHITE, BTN, cmd(40));
        f.button(Area(401, 180, 68, 27), "刷新", FAINT, BTN, cmd(32));
        f.button(
            Area(476, 180, 157, 27),
            "导入、导出与动效  ›",
            FAINT,
            BTN,
            cmd(36),
        );
        f.text(Area(190, 224, 100, 26), "动画", -15, WHITE);
        f.text(
            Area(286, 224, 356, 26),
            "悬停预览，单击为当前状态指定动作。",
            12,
            FAINT,
        );
        f.fill(Area(190, 254, 452, 205), 13, TILE);
        f.fill(Area(199, 262, 434, 30), 8, BTN);
        for (i, title) in MOODS.iter().enumerate() {
            let a = Area(199 + i as i32 * 62, 264, 62, 26);
            let selected = state.mood == i;
            if selected {
                f.fill(a, 7, PRIMARY);
            }
            f.center(
                a,
                *title,
                if selected { -13 } else { 13 },
                if selected { ON_PRIMARY } else { FAINT },
            );
            f.hit(a, cmd(i + 10));
        }
        for (slot, row) in (0..9).filter(|&r| playback::frame_count(r) > 0).enumerate() {
            let x = 199 + (slot % 5) as i32 * 88;
            let y = 300 + (slot / 5) as i32 * 78;
            let selected = !playback::native_sleep(state.mood) && playback::clip(state.mood) == row;
            let a = Area(x, y, 82, 72);
            card(f, a, selected);
            let hover_period = if state.mood == 5 { 500 } else { 125 };
            let frame = state
                .hover
                .filter(|h| animate && h.0 == row)
                .map_or(0, |h| {
                    (h.1.elapsed().as_millis() / hover_period % playback::frame_count(row) as u128)
                        as u8
                        + 1
                });
            f.clip(Area(x + 18, y + 3, 46, 46), row, frame);
            f.center(
                Area(x, y + 48, 82, 20),
                playback::SHEET_ACTIONS[row],
                12,
                if selected { WHITE } else { FAINT },
            );
            f.hit(a, cmd(20 + row));
        }
        f.button(Area(551, 396, 82, 32), "还原动作", SKY, BTN, cmd(29));
        f.button(
            Area(190, 481, 100, 34),
            if state.preview.is_some() && !state.single {
                "停止预览"
            } else {
                "全部预览"
            },
            ON_PRIMARY,
            PRIMARY,
            cmd(30),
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
        let preview_area = Area(303, 467, 60, 60);
        let action = if playback::native_sleep(mood) {
            f.sprite(preview_area, 6, 0);
            "默认睡姿"
        } else {
            f.clip(preview_area, row, frame);
            playback::SHEET_ACTIONS[row]
        };
        let message = if elapsed.is_some() {
            format!("{}  ·  {}    本地预览", MOODS[mood], action)
        } else if !state.note.is_empty() {
            state.note.into()
        } else {
            "依次预览七种状态，不发送通知。".into()
        };
        f.text(Area(375, 470, 267, 24), message, 12, FAINT);
        let direct = if state.single && state.preview.is_some() {
            "停止播放".to_string()
        } else {
            format!("播放{}", MOODS[state.mood])
        };
        f.button(Area(375, 498, 100, 28), direct, SKY, TILE, cmd(37));
    });
}

pub(crate) fn tools(f: &mut Frame) {
    f.button(Area(194, 55, 120, 28), "‹ 返回宠物", SKY, TILE, cmd(36));
    f.button(
        Area(194, 462, 214, 32),
        "导出 AgentPet",
        WHITE,
        TILE,
        cmd(34),
    );
    f.button(Area(420, 462, 218, 32), "导出 Codex", WHITE, TILE, cmd(35));
    LOCAL.with(|s| f.text(Area(194, 500, 442, 26), s.borrow().note, 13, MINT));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clip_grid_and_tabs_remain_individually_clickable() {
        close();
        LOCAL.with(|s| s.borrow_mut().thumbnails());
        for dpi in [72, 96, 144, 192] {
            let mut f = Frame::with_size(dpi, 664, 562, Area(0, 0, 1, 1), None);
            paint(&mut f, true, true);
            for action in (10..17).chain(20..31).chain([0, 32, 36, 37, 40]) {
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
    fn preview_visits_all_seven_states_and_new_tabs_select_independently() {
        let mut visited = std::collections::HashSet::new();
        for slot in 0..7 {
            let mood = preview_mood(slot * PREVIEW_STEP_MS).unwrap();
            assert!(visited.insert(mood));
            assert_eq!(command(10 + mood), Ok(false));
            assert_eq!(LOCAL.with(|s| s.borrow().mood), mood);
        }
        assert_eq!(preview_mood(13_999), Some(6));
        assert_eq!(preview_mood(14_000), None);
        close();
    }
    #[test]
    fn selected_mood_plays_locally_without_starting_the_full_sequence() {
        close();
        assert_eq!(command(16), Ok(false));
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
