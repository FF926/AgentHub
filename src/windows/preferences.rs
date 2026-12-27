use super::*;
use std::time::Instant;

#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    pub(super) fn DwmSetWindowAttribute(
        hwnd: HWND,
        attr: u32,
        value: *const i32,
        size: u32,
    ) -> i32;
}

thread_local! {
    static SCALE: Cell<i32> = const { Cell::new(96) };
    pub(super) static CONTENT: RefCell<Frame> = RefCell::new(Frame::default());
    static GLASS: Cell<u8> = const { Cell::new(0) };
    static SILK: Cell<(u8, u8, u8)> = const {
        Cell::new((sliders::DEFAULTS[12], sliders::DEFAULTS[13], sliders::DEFAULTS[14]))
    };
    static SILK_SAMPLE: Cell<Option<SilkSample>> = const { Cell::new(None) };
}

const SILK_TIMER: usize = 0x5145;
pub(super) const SELECTION_BLUE: u32 = RESOLVED | 0x0a84ff;
// Only the preview capsule needs to repaint during a replay.
pub(super) const SILK_CARD: Area = Area(318, 306, 148, 36);
pub(super) const SILK_SAMPLES: [(attention::AgentState, &str); 7] = [
    (attention::AgentState::Running, "活跃"),
    (attention::AgentState::Unread, "未读回复"),
    (attention::AgentState::Dialogue, "待回答"),
    (attention::AgentState::Pending, "待审批"),
    (attention::AgentState::HighRisk, "高危审批"),
    (attention::AgentState::Done, "已完成"),
    (attention::AgentState::Idle, "无会话"),
];

#[derive(Clone, Copy)]
struct SilkSample {
    start: Instant,
    from: f32,
}

impl SilkSample {
    fn progress(self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.start).as_secs_f32();
        attention::FlowMode::Expand.advance(self.from, elapsed, silk_speed())
    }
}

unsafe fn stop_silk(hwnd: HWND) {
    if SILK_SAMPLE.take().is_some() {
        KillTimer(hwnd, SILK_TIMER);
        CONTENT.with(|v| {
            if let Ok(mut f) = v.try_borrow_mut() {
                f.silk_preview = None;
            }
        });
    }
}

pub(super) fn silk_width() -> f32 {
    f32::from(SILK.get().0) / 100.0
}
pub(super) fn silk_intensity() -> f32 {
    f32::from(SILK.get().1) / 100.0
}
pub(super) fn silk_speed() -> f32 {
    f32::from(SILK.get().2) / 100.0
}
pub(super) fn preview_silk(width: u8, intensity: u8, speed: u8) {
    if speed != SILK.get().2 {
        if let Some(sample) = SILK_SAMPLE.get() {
            // Keep the visible head in place when dragging through several
            // speeds. Only the remaining distance uses the new rate.
            let now = Instant::now();
            SILK_SAMPLE.set(Some(SilkSample { start: now, from: sample.progress(now) }));
        }
    }
    SILK.set((width, intensity, speed));
}

pub(super) fn glass_strength() -> u8 {
    GLASS.get()
}
pub(super) fn preview_glass(_value: u8) {
    GLASS.set(0);
}

pub(super) struct Preferences {
    pub hwnd: HWND,
    pub tab: usize,
    popup_parent: usize,
    pub values: [u8; sliders::DEFAULTS.len()],
    pub drag: Option<sliders::Drag>,
    pub color_editor: Option<usize>,
    pub smoke: bool,
    silk_state: attention::AgentState,
    pressed: Option<Cmd>,
}

const APPEARANCE: &str = "appearance-v4";

fn appearance_dir() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("AgentHub"))
}

fn read_appearance(dir: &std::path::Path) -> Option<[u8; sliders::DEFAULTS.len()]> {
    [APPEARANCE, "appearance-v3", "appearance-v2", "appearance-v1"]
        .into_iter()
        .find_map(|version| {
            let bytes = std::fs::read(dir.join(version)).ok()?;
            if version == APPEARANCE && bytes.len() != sliders::DEFAULTS.len() {
                return None;
            }
            sliders::decode(&bytes)
        })
}

fn write_appearance(dir: &std::path::Path, values: &[u8; sliders::DEFAULTS.len()]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(APPEARANCE), values)
}

pub(super) const WIDTH: i32 = 664;
pub(super) const HEIGHT: i32 = 562;
pub(super) const MINIMIZE: Area = Area(570, 12, 38, 36);
pub(super) const CLOSE: Area = Area(610, 12, 38, 36);
pub(super) const OPEN_POPUP: Area = Area(348, 14, 104, 32);
pub(super) const POPUP_BACK: Area = Area(190, 14, 64, 32);
pub(super) const RESET_SLIDERS: Area = Area(464, 14, 92, 32);

fn scale(dpi: i32, screen: RECT) -> i32 {
    dpi.clamp(72, 480)
        .min((screen.right - screen.left) * 96 / (WIDTH + 32))
        .min((screen.bottom - screen.top) * 96 / (HEIGHT + 32))
        .max(48)
}

fn caption(dpi: i32, p: POINT) -> bool {
    let inside = |a: Area| {
        let r = a.scaled(dpi);
        (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
    };
    inside(Area(0, 0, WIDTH, 56))
        && !inside(MINIMIZE)
        && !inside(CLOSE)
        && !inside(RESET_SLIDERS)
        // A navigation link occupies the title bar only on its own page.
        && !CONTENT.with(|v| v.try_borrow().is_ok_and(|frame| frame.at(p.x, p.y).is_some()))
}

unsafe fn pet_timer(hwnd: HWND) {
    let interval = if gallery::active() {
        gallery::interval()
    } else {
        studio::needs_timer().then_some(100)
    };
    if let Some(ms) = interval.filter(|_| IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0) {
        SetTimer(hwnd, gallery::TIMER, ms, None);
    } else {
        KillTimer(hwnd, gallery::TIMER);
    }
}

unsafe fn close_pets(hwnd: HWND) {
    KillTimer(hwnd, gallery::TIMER);
    gallery::close();
    gallery::search::close();
    studio::close();
}

unsafe extern "system" fn settings_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND if (w >> 16) == 0x0300 && gallery::search::owns(l as HWND) => {
            PostMessageW(hwnd, gallery::search::EDIT_CHANGED, 0, 0);
            0
        }
        WM_CTLCOLOREDIT if gallery::search::owns(l as HWND) => gallery::search::brush(w as HDC),
        WM_CAPTURECHANGED => {
            gallery::pointer(msg, 0, 0);
            PostMessageW(hwnd, sliders::LOST_CAPTURE, 0, 0);
            0
        }
        WM_DESTROY => {
            stop_silk(hwnd);
            glass::settings_material(hwnd, false, 255);
            close_pets(hwnd);
            0
        }
        WM_NCHITTEST => {
            let mut p = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut p);
            if caption(SCALE.get(), p) {
                HTCAPTION as LRESULT
            } else {
                HTCLIENT as LRESULT
            }
        }
        WM_DPICHANGED if l != 0 => {
            let r = &*(l as *const RECT);
            let screen = work(POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            });
            let d = scale((w & 0xffff) as i32, screen);
            let (width, height) = (px(d, WIDTH), px(d, HEIGHT));
            SCALE.set(d);
            gallery::search::sync(hwnd, d);
            CONTENT.with(|v| v.borrow_mut().dpi = d);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left.min(screen.right - width).max(screen.left),
                r.top.min(screen.bottom - height).max(screen.top),
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            invalidate(hwnd);
            0
        }
        WM_PAINT => {
            CONTENT.with(|f| f.borrow().paint(hwnd, false));
            0
        }
        WM_CLOSE => {
            close_pets(hwnd);
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_SHOWWINDOW if w == 0 => {
            stop_silk(hwnd);
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_SIZE => {
            if w == SIZE_MINIMIZED as usize {
                stop_silk(hwnd);
            }
            pet_timer(hwnd);
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_ERASEBKGND => 1,
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

impl Preferences {
    pub(super) fn sidebar_tab(&self) -> usize {
        if self.tab == 2 { self.popup_parent } else { self.tab }
    }

    fn select_section(&mut self, tab: usize) {
        if tab == 2 && matches!(self.tab, 0 | 1) {
            self.popup_parent = self.tab;
        }
        self.tab = tab;
        self.color_editor = None;
    }

    pub(super) fn preview_state(&self) -> attention::AgentState {
        self.silk_state
    }

    pub fn new(smoke: bool) -> Self {
        if !smoke {
            draw::restore_sheet();
        }
        let mut values = if smoke {
            sliders::DEFAULTS
        } else {
            appearance_dir()
                .and_then(|dir| read_appearance(&dir))
                .unwrap_or(sliders::DEFAULTS)
        };
        // Pure Black OLED is strictly 100% opaque with zero frosted-glass wash,
        // overriding any legacy translucency saved in appearance-v1/v2.
        values[0] = 100;
        values[1] = 100;
        values[5] = 0;
        preview_silk(values[12], values[13], values[14]);
        GLASS.set(0);
        draw::CUSTOM.set([None; 3]);
        Self {
            hwnd: null_mut(),
            tab: 0,
            popup_parent: 0,
            values,
            smoke,
            silk_state: attention::AgentState::Running,
            pressed: None,
            drag: None,
            color_editor: None,
        }
    }

    pub(super) fn save_values(&self) -> std::io::Result<()> {
        preview_silk(self.values[12], self.values[13], self.values[14]);
        GLASS.set(0);
        if self.smoke {
            return Ok(());
        }
        let dir = appearance_dir().ok_or_else(|| std::io::Error::other("无本地配置目录"))?;
        write_appearance(&dir, &self.values)
    }
}

impl App {
    unsafe fn can_preview_silk(&self) -> bool {
        let hwnd = self.prefs.hwnd;
        self.prefs.tab == 1 && self.hud_motion_enabled() && !hwnd.is_null()
            && IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0
    }

    // Keep the previous selection when adjusting the sliders. Repeating
    // pointer moves must not restart the fade-in before it becomes visible.
    pub(super) unsafe fn play_silk(&self, restart: bool) {
        if !self.can_preview_silk() {
            return;
        }
        if SILK_SAMPLE.get().is_none() {
            if SetTimer(self.prefs.hwnd, SILK_TIMER, 16, None) == 0 {
                return;
            }
        } else if !restart {
            return;
        }
        SILK_SAMPLE.set(Some(SilkSample { start: Instant::now(), from: 0.0 }));
    }

    pub(super) fn silk_frame(&self, now: Instant) -> Option<(Area, attention::RimFlowFrame)> {
        if self.prefs.tab != 1 || !self.hud_motion_enabled() {
            return None;
        }
        let progress = SILK_SAMPLE.get()?.progress(now);
        attention::preview_rim(self.prefs.silk_state, progress, silk_intensity(), silk_width())
            .map(|flow| (SILK_CARD, flow))
    }

    unsafe fn silk_tick(&self) {
        let Some(sample) = SILK_SAMPLE.get() else { return };
        let hwnd = self.prefs.hwnd;
        let now = Instant::now();
        if !self.can_preview_silk() || sample.progress(now) >= attention::FLOW_END {
            stop_silk(hwnd);
        } else {
            CONTENT.with(|v| v.borrow_mut().silk_preview = self.silk_frame(now));
        }
        if self.prefs.tab == 1 && IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 {
            // Only the sample border moves. No settings layout, host refresh
            // or bridge request is needed on these frames.
            let Area(x, y, w, h) = SILK_CARD;
            let dirty = Area(x - 12, y - 12, w + 24, h + 24).scaled(SCALE.get());
            InvalidateRect(hwnd, &dirty, 0);
        }
    }

    // Probe the real settings layout without opening a window, registering
    // a timer or saving a preference in the user's profile.
    pub(super) unsafe fn smoke_silk_settings(&mut self) -> bool {
        if !self.prefs.smoke || !self.prefs.hwnd.is_null() {
            return false;
        }
        let saved = (self.prefs.tab, self.prefs.values[7], self.prefs.silk_state,
            self.motion.system_reduced, self.motion.system_eco);
        self.prefs.tab = 1;
        self.motion.system_reduced = true;
        self.motion.system_eco = false;
        let mut ok = true;
        for (mode, eco, reduced, enabled) in [(0, false, false, false), (1, false, true, false),
            (2, true, false, false), (2, false, true, false), (2, false, false, true)] {
            self.prefs.values[7] = mode;
            self.motion.system_eco = eco;
            self.motion.system_reduced = reduced;
            let frame = self.preferences_frame(144);
            let count = |name| frame.hits.iter().filter(|(_, cmd)|
                matches!(cmd, Cmd::Preference(key, _) if *key == name)).count();
            ok &= self.hud_motion_enabled() == enabled && frame.silk_preview.is_none()
                && frame.hits.iter().any(|(_, cmd)| *cmd == Cmd::Slider(Slider::SilkSpeed))
                && count("hud-motion") == 3
                && count("silk-preview") == if enabled { SILK_SAMPLES.len() } else { 0 };
            if eco {
                ok &= frame.smoke_named(self.hwnd, "agenthub-motion-paused.bmp");
            }
        }
        let now = Instant::now();
        self.prefs.silk_state = attention::AgentState::Unread;
        SILK_SAMPLE.set(Some(SilkSample { start: now - std::time::Duration::from_millis(300), from: 0.0 }));
        let frame = self.preferences_frame(144);
        ok &= frame.silk_preview.is_some_and(|(area, rim)| {
            area == SILK_CARD && rim.mode == attention::FlowMode::Expand
                && rim.aura_rgb == attention::AgentState::Unread.palette().hex
        }) && frame.smoke_named(self.hwnd, "agenthub-motion-preview.bmp");
        ok &= self.silk_frame(now + std::time::Duration::from_secs(2)).is_none();
        SILK_SAMPLE.set(None);
        (self.prefs.tab, self.prefs.values[7], self.prefs.silk_state,
            self.motion.system_reduced, self.motion.system_eco) = saved;
        ok
    }

    pub(super) unsafe fn show_settings(&mut self) {
        self.fold();
        self.refresh();
        if self.prefs.hwnd.is_null() {
            let class = wide("AgentHub.Preferences");
            let instance = GetModuleHandleW(null());
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(settings_proc),
                hInstance: instance,
                hIcon: self.icon,
                lpszClassName: class.as_ptr(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                ..Default::default()
            });
            let r = work(cursor());
            let d = scale(GetDpiForWindow(self.hwnd) as i32, r);
            SCALE.set(d);
            let style = WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
            let (w, h) = (px(d, WIDTH), px(d, HEIGHT));
            self.prefs.hwnd = CreateWindowExW(
                WS_EX_APPWINDOW,
                class.as_ptr(),
                wide("AgentHub 设置").as_ptr(),
                style,
                (r.left + r.right - w) / 2,
                (r.top + r.bottom - h) / 2,
                w,
                h,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            let hwnd = self.prefs.hwnd;
            if !hwnd.is_null() {
                let local = scale(GetDpiForWindow(hwnd) as i32, r);
                if local != d {
                    SCALE.set(local);
                    let (width, height) = (px(local, WIDTH), px(local, HEIGHT));
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        (r.left + r.right - width) / 2,
                        (r.top + r.bottom - height) / 2,
                        width,
                        height,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
        }
        let hwnd = self.prefs.hwnd;
        if hwnd.is_null() {
            self.page(Page::Settings);
            self.refresh();
            return;
        }
        // Pure Flat OLED: zero window shadow, zero system border, dark mode.
        let round = 2i32;
        DwmSetWindowAttribute(hwnd, 33, &round, size_of::<i32>() as u32);
        glass::disable_window_shadow(hwnd);
        ShowWindow(hwnd, SW_RESTORE);
        if self.prefs.tab == 4 && !self.prefs.smoke {
            gallery::close();
            studio::open();
            pet_timer(hwnd);
        }
        self.paint_settings();
        SetForegroundWindow(hwnd);
    }

    pub(super) unsafe fn paint_settings(&self) {
        let hwnd = self.prefs.hwnd;
        if SILK_SAMPLE.get().is_some() && !self.can_preview_silk() {
            stop_silk(hwnd);
        }
        if hwnd.is_null() || IsWindowVisible(hwnd) == 0 {
            return;
        }
        glass::settings_material(hwnd, false, Slider::Panel.alpha(self));
        gallery::search::sync(hwnd, SCALE.get());
        let mut next = self.preferences_frame(SCALE.get());
        CONTENT.with(|v| {
            let mut old = v.borrow_mut();
            next.inherit_hover(&old, 0, 0);
            next.focus = old.focus.filter(|&i| old.hits.get(i) == next.hits.get(i));
            *old = next;
        });
        invalidate(hwnd);
    }

    pub(super) unsafe fn gallery_edit_message(&mut self, m: &MSG) -> bool {
        if m.message == WM_KEYDOWN
            && m.wParam == VK_A as usize
            && GetKeyState(VK_CONTROL as i32) < 0
        {
            SendMessageW(m.hwnd, EM_SETSEL, 0, -1);
            return true;
        }
        if m.message == WM_MOUSEWHEEL
            || (m.message == WM_KEYDOWN
                && matches!(
                    m.wParam as u16,
                    VK_TAB | VK_ESCAPE | VK_PRIOR | VK_NEXT | VK_UP | VK_DOWN
                ))
        {
            let mut routed = *m;
            routed.hwnd = self.prefs.hwnd;
            if m.wParam == VK_TAB as usize {
                SetFocus(routed.hwnd);
            }
            self.preferences_message(&routed);
            return true;
        }
        false
    }

    pub(super) unsafe fn preferences_message(&mut self, m: &MSG) -> bool {
        if m.message == WM_TIMER && m.wParam == SILK_TIMER {
            self.silk_tick();
            return true;
        }
        if (matches!(self.prefs.tab, 1 | 2) || self.prefs.drag.is_some())
            && self.slider_message(m, true)
        {
            return true;
        }
        if m.message == WM_TIMER && m.wParam == gallery::TIMER {
            if self.prefs.tab != 4 || IsWindowVisible(m.hwnd) == 0 || IsIconic(m.hwnd) != 0 {
                KillTimer(m.hwnd, gallery::TIMER);
            } else {
                if gallery::active() {
                    let update = gallery::tick(self.mode() == kinetics::Mode::Auto);
                    if let Some(reason) = update.error {
                        self.error = reason.into();
                    }
                    if update.installed {
                        studio::open();
                        self.pet_frame = None;
                        self.refresh();
                    } else if update.dirty {
                        self.paint_settings();
                    }
                } else {
                    studio::tick();
                    self.paint_settings();
                }
                pet_timer(m.hwnd);
            }
            return true;
        }
        if gallery::active() {
            let mut handled = true;
            match m.message {
                gallery::search::EDIT_CHANGED => gallery::search::filter(),
                WM_MOUSEWHEEL => {
                    let smooth = self.hud_motion_enabled();
                    gallery::wheel((m.wParam >> 16) as i16, smooth);
                }
                WM_KEYDOWN if m.wParam == VK_ESCAPE as usize => gallery::back(),
                WM_KEYDOWN if gallery::keyboard(m.wParam as u16) => {}
                WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
                    let coord = |v: isize| (v as i16 as i32) * 96 / SCALE.get();
                    handled = gallery::pointer(m.message, coord(m.lParam), coord(m.lParam >> 16));
                    if handled && m.message == WM_LBUTTONDOWN {
                        self.prefs.pressed = None;
                        SetCapture(m.hwnd);
                    }
                    if handled && m.message == WM_LBUTTONUP && GetCapture() == m.hwnd {
                        ReleaseCapture();
                    }
                }
                _ => handled = false,
            }
            if handled {
                self.paint_settings();
                pet_timer(m.hwnd);
                return true;
            }
        }
        if self.prefs.tab == 4
            && !gallery::active()
            && m.message == WM_CHAR
            && studio::input(m.wParam as u32)
        {
            self.paint_settings();
            return true;
        }
        if m.message == WM_KEYDOWN && m.wParam == VK_ESCAPE as usize {
            if m.lParam & (1 << 30) != 0 {
                return true;
            }
            if self.prefs.color_editor.take().is_some() {
                self.paint_settings();
                return true;
            }
            if self.prefs.tab == 2 {
                self.prefs.select_section(self.prefs.sidebar_tab());
                self.paint_settings();
                return true;
            }
            close_pets(m.hwnd);
            ShowWindow(m.hwnd, SW_HIDE);
            return true;
        }
        let mut changed_preview = false;
        let hit = CONTENT.with(|v| {
            let mut f = v.borrow_mut();
            let x = m.lParam as i16 as i32;
            let y = (m.lParam >> 16) as i16 as i32;
            match m.message {
                WM_MOUSEMOVE | WM_MOUSELEAVE => {
                    let next = if m.message == WM_MOUSEMOVE {
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: m.hwnd,
                            dwHoverTime: 0,
                        };
                        TrackMouseEvent(&mut track);
                        f.at(x, y)
                    } else {
                        None
                    };
                    f.set_hover(m.hwnd, next);
                    if self.prefs.tab == 4 && !gallery::active() {
                        changed_preview = studio::hover(
                            next.map(|i| &f.hits[i].1),
                            self.mode() == kinetics::Mode::Auto,
                        );
                    }
                    None
                }
                WM_KEYDOWN if m.wParam == VK_TAB as usize && !f.hits.is_empty() => {
                    let count = f.hits.len();
                    let prev = GetKeyState(VK_SHIFT as i32) < 0;
                    f.focus = Some(if prev {
                        (f.focus.unwrap_or(0) + count - 1) % count
                    } else {
                        f.focus.map_or(0, |i| (i + 1) % count)
                    });
                    if self.prefs.tab == 4 && !gallery::active() {
                        changed_preview = studio::hover(
                            f.focus.map(|i| &f.hits[i].1),
                            self.mode() == kinetics::Mode::Auto,
                        );
                    }
                    invalidate(m.hwnd);
                    None
                }
                WM_KEYDOWN
                    if matches!(m.wParam as u16, VK_RETURN | VK_SPACE)
                        && m.lParam & (1 << 30) == 0 =>
                {
                    f.focus.and_then(|i| f.hits.get(i).map(|v| v.1.clone()))
                }
                WM_LBUTTONDOWN | WM_LBUTTONUP => {
                    f.focus = None;
                    f.at(x, y).map(|i| f.hits[i].1.clone())
                }
                _ => None,
            }
        });
        if changed_preview {
            pet_timer(m.hwnd);
            self.paint_settings();
        }
        if m.message == WM_LBUTTONDOWN {
            self.prefs.pressed = hit;
            if self.prefs.pressed.is_some() {
                SetCapture(m.hwnd);
            }
            return true;
        }
        if m.message == WM_LBUTTONUP {
            let pressed = self.prefs.pressed.take();
            if GetCapture() != m.hwnd {
                return true;
            }
            ReleaseCapture();
            if pressed != hit {
                return true;
            }
        }
        let Some(c) = hit else { return false };
        match c {
            Cmd::Preference("minimize", _) => {
                ShowWindow(m.hwnd, SW_MINIMIZE);
                return true;
            }
            Cmd::Preference("close", _) => {
                close_pets(m.hwnd);
                ShowWindow(m.hwnd, SW_HIDE);
                return true;
            }
            Cmd::Preference("section", i) => {
                close_pets(m.hwnd);
                self.prefs.select_section(i);
                if i == 4 && !self.prefs.smoke {
                    studio::open();
                }
            }
            Cmd::Preference("gallery", i) => {
                self.error.clear();
                gallery::command(i);
                if i == 4 {
                    gallery::search::clear();
                }
            }
            Cmd::Preference("studio", i) => {
                self.error.clear();
                if i == studio::CHOOSE_FILE {
                    self.pick_pet_sheet(true);
                } else if matches!(i, studio::IMPORT_PACK | studio::EXPORT_CODEX) {
                    self.pick_pet_pack(i == studio::IMPORT_PACK);
                } else {
                    match studio::command(i) {
                        Ok(true) => {
                            self.pet_frame = None;
                            self.refresh();
                        }
                        Err(reason) => self.error = reason.into(),
                        _ => {}
                    }
                }
            }
            Cmd::Preference("reset-sliders", _) => self.reset_sliders(),
            Cmd::Preference("hud-motion", i) if i <= 2 => {
                self.prefs.values[7] = i as u8;
                if let Err(e) = self.prefs.save_values() {
                    self.error = format!("无法保存动效设置 · {e}");
                }
                self.play_silk(true);
                self.refresh();
            }
            Cmd::Preference("silk-preview", i) => {
                if let Some(&(state, _)) = SILK_SAMPLES.get(i) {
                    self.prefs.silk_state = state;
                    self.play_silk(true);
                }
            }
            Cmd::Preference("silk-replay", _) => self.play_silk(true),
            Cmd::Preference("appearance-local", i) => {
                self.prefs.values[i / 5] = (i % 5) as u8;
                if let Err(e) = self.prefs.save_values() {
                    self.error = e.to_string();
                }
                self.refresh();
            }
            Cmd::Appearance => {
                self.prefs.tab = 4;
                if !self.prefs.smoke {
                    studio::open();
                }
            }
            Cmd::Notifications => self.prefs.tab = 3,
            Cmd::Display => self.prefs.tab = 1,
            Cmd::Connections => self.prefs.tab = 5,
            Cmd::Hide => {
                ShowWindow(m.hwnd, SW_HIDE);
                self.act(Cmd::Hide);
            }
            other => self.act(other),
        }
        if self.prefs.tab == 4 {
            pet_timer(m.hwnd);
        } else {
            close_pets(m.hwnd);
        }
        self.paint_settings();
        true
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;
    #[test]
    fn speed_round_trips_without_overwriting_legacy_appearance() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("AgentHub-silk-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let mut legacy = sliders::DEFAULTS;
        legacy[12..14].copy_from_slice(&[90, 125]);
        let v3 = dir.join("appearance-v3");
        std::fs::write(&v3, &legacy[..14])?;
        assert_eq!(read_appearance(&dir), Some(legacy));
        let mut saved = legacy;
        saved[6] = 2;
        saved[14] = 85;
        write_appearance(&dir, &saved)?;
        assert_eq!(read_appearance(&dir), Some(saved));
        assert_eq!(std::fs::read(&v3)?, &legacy[..14]);
        std::fs::write(dir.join(APPEARANCE), &saved[..14])?;
        assert_eq!(read_appearance(&dir), Some(legacy));
        std::fs::remove_file(dir.join(APPEARANCE))?;
        std::fs::remove_file(v3)?;
        std::fs::remove_dir(dir)
    }

    #[test]
    fn changing_preview_speed_preserves_current_progress() {
        let sample = SilkSample {
            start: Instant::now() - std::time::Duration::from_millis(300),
            from: 0.0,
        };
        SILK_SAMPLE.set(Some(sample));
        preview_silk(100, 130, 25);
        let resumed = SILK_SAMPLE.take().unwrap();
        let elapsed = resumed.start.duration_since(sample.start).as_secs_f32();
        assert_eq!(resumed.from, attention::FlowMode::Expand.advance(0.0, elapsed, 0.6));
        let later = resumed.start + std::time::Duration::from_millis(250);
        assert_eq!(resumed.progress(later), attention::FlowMode::Expand.advance(resumed.from, 0.25, 0.25));
        preview_silk(100, 130, 60);
    }

    #[test]
    fn sample_uses_hud_clock_and_stops_at_the_zero_alpha_tail() {
        let start = Instant::now();
        let sample = SilkSample { start, from: 0.0 };
        let at = |ms| sample.progress(start + std::time::Duration::from_millis(ms));
        assert_eq!(at(0), 0.0);
        assert_eq!(at(500), attention::FLOW_SPEED_EXPAND * 0.5 * 0.60);
        assert!(at(1320) < attention::FLOW_END);
        assert_eq!(at(1330), attention::FLOW_END);
    }

    #[test]
    fn popup_settings_preserve_the_invoking_section_and_slider_values() {
        let mut prefs = Preferences::new(true);
        let values = prefs.values;
        for parent in [1, 0] {
            prefs.select_section(parent);
            prefs.select_section(2);
            assert_eq!(prefs.tab, 2);
            assert_eq!(prefs.sidebar_tab(), parent);
            prefs.select_section(prefs.sidebar_tab());
            assert_eq!(prefs.tab, parent);
            assert_eq!(prefs.values, values);
        }
    }

    #[test]
    fn the_title_drags_except_for_its_controls_at_each_scale() {
        for dpi in [72, 96, 120, 144, 192, 240] {
            let point = |x, y| POINT {
                x: px(dpi, x),
                y: px(dpi, y),
            };
            assert!(caption(dpi, point(64, 30)));
            assert!(caption(dpi, point(420, 20)));
            assert!(!caption(dpi, point(90, 62)));
            for button in [MINIMIZE, CLOSE, RESET_SLIDERS] {
                assert!(!caption(dpi, point(button.0 + 10, button.1 + 10)));
            }
            for (button, route) in [(OPEN_POPUP, 2), (POPUP_BACK, 1)] {
                let mut frame = Frame::with_size(dpi, WIDTH, HEIGHT, Area::default(), None);
                frame.hit(button, Cmd::Preference("section", route));
                let saved = CONTENT.replace(frame);
                let center = point(button.0 + button.2 / 2, button.1 + button.3 / 2);
                assert!(!caption(dpi, center));
                assert!(caption(dpi, point(458, 30)));
                CONTENT.replace(saved);
                assert!(caption(dpi, center));
            }
        }
    }
}
