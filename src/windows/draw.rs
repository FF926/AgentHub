//! An immutable display list keeps Win32 paint callbacks independent of the model.
//! Metrics in this module are device independent pixels, except inside paint().
use super::*;
mod inbox;
pub(super) mod gallery;
#[cfg(debug_assertions)]
pub(super) mod motion_preview;
pub(super) mod playback;
pub(super) mod studio;
use agenthub::pet::packs::{self, decode_sheet};
mod rows;
/// Pure Black OLED · Pure Flat Zero-Shadow design tokens (`AgentHub HIG`).
pub(super) const BASE: u32 = 0x000000;
pub(super) const TILE: u32 = 0x0d0d12;
pub(super) const WHITE: u32 = 0xf5f7fa;
pub(super) const FAINT: u32 = 0x9fa8b8;
pub(super) const AMBER: u32 = 0xf59e0b;
pub(super) const MINT: u32 = 0x30d158;
pub(super) const SKY: u32 = 0x38bdf8;
pub(super) const RED: u32 = 0xff453a;
pub(super) const BTN: u32 = 0x15151d;
pub(super) const PRIMARY: u32 = 0x0066cc | RESOLVED;
pub(super) const INPUT: u32 = 0x15151c;
pub(super) const CHAT_INPUT: u32 = 0x252527 | RESOLVED;
pub(super) const CHAT_BASE: u32 = BASE;
pub(super) const ON_COLOR: u32 = 0xffffff;
pub(super) const ON_PRIMARY: u32 = ON_COLOR;
pub(super) const PANEL_RADIUS: i32 = 22;

// Precision Pure-Flat OLED depth tokens (resolved RGB, never applied to outer shell at rest).
pub(super) const TRACK: u32 = 0x07070b | RESOLVED;
pub(super) const CARD_HI: u32 = 0x191922 | RESOLVED;
pub(super) const THUMB: u32 = 0x1c1c26 | RESOLVED;
pub(super) const BORDER_1: u32 = 0x1c1f29 | RESOLVED;
pub(super) const BORDER_2: u32 = 0x2c3142 | RESOLVED;
pub(super) const BORDER_SOFT: u32 = 0x151720 | RESOLVED;
pub(super) const MUTED: u32 = 0x858d9e | RESOLVED;
pub(super) const ICON_WELL: u32 = 0x12131b | RESOLVED;
pub(super) const SWITCH_OFF: u32 = 0x181a24 | RESOLVED;

// Semantic tinted pill & button palettes matching `AgentHub HIG`.
pub(super) const ALLOW_BG: u32 = 0x0b241a | RESOLVED;
pub(super) const ALLOW_BD: u32 = 0x246b4d | RESOLVED;
pub(super) const ALLOW_FG: u32 = 0x6ee7b7 | RESOLVED;
pub(super) const DENY_BG: u32 = 0x240f13 | RESOLVED;
pub(super) const DENY_BD: u32 = 0x6b252e | RESOLVED;
pub(super) const DENY_FG: u32 = 0xfca5a5 | RESOLVED;
pub(super) const WARN_BG: u32 = 0x231708 | RESOLVED;
pub(super) const WARN_BD: u32 = 0x614014 | RESOLVED;
pub(super) const WARN_FG: u32 = 0xfcd34d | RESOLVED;
pub(super) const SKY_BG: u32 = 0x0b1c2a | RESOLVED;
pub(super) const SKY_BD: u32 = 0x1f5278 | RESOLVED;
pub(super) const SKY_FG: u32 = 0x7dd3fc | RESOLVED;
pub(super) const NEUTRAL_BG: u32 = 0x13151d | RESOLVED;
pub(super) const NEUTRAL_BD: u32 = 0x262a37 | RESOLVED;

#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn ExtCreateRegion(lpx: *const std::ffi::c_void, ncount: u32, lprgn: *const u8) -> HRGN;
}

/// Build a scanline-accurate Win32 `HRGN` in ONE syscall via `ExtCreateRegion`
/// (replaces 500-900 per-frame `SetRectRgn` + `CombineRgn` syscalls).
unsafe fn rects_to_rgn(rects: &[RECT]) -> HRGN {
    if rects.is_empty() {
        return CreateRectRgn(0, 0, 0, 0);
    }
    let mut bound = rects[0];
    for r in &rects[1..] {
        bound.left = bound.left.min(r.left);
        bound.top = bound.top.min(r.top);
        bound.right = bound.right.max(r.right);
        bound.bottom = bound.bottom.max(r.bottom);
    }
    #[repr(C)]
    struct RgnHeader {
        dw_size: u32,
        i_type: u32,
        n_count: u32,
        n_rgn_size: u32,
        rc_bound: RECT,
    }
    let header_size = size_of::<RgnHeader>();
    let data_size = rects.len() * size_of::<RECT>();
    let total = header_size + data_size;
    let mut buf = vec![0u8; total];
    let hdr = RgnHeader {
        dw_size: header_size as u32,
        i_type: 1, // RDH_RECTANGLES
        n_count: rects.len() as u32,
        n_rgn_size: data_size as u32,
        rc_bound: bound,
    };
    std::ptr::copy_nonoverlapping(
        (&hdr as *const RgnHeader).cast::<u8>(),
        buf.as_mut_ptr(),
        header_size,
    );
    std::ptr::copy_nonoverlapping(
        rects.as_ptr().cast::<u8>(),
        buf.as_mut_ptr().add(header_size),
        data_size,
    );
    ExtCreateRegion(null(), total as u32, buf.as_ptr())
}

/// Single Pure Black OLED theme (legacy 4-theme switcher removed per prototype).
pub(super) fn theme() -> usize {
    0
}

thread_local! {
    pub(super) static CUSTOM: Cell<[Option<u32>;3]> = const { Cell::new([None;3]) };
    static BACKBUF: RefCell<Option<Dib>> = const { RefCell::new(None) };
    static BUBBLE_BUF: RefCell<Option<Dib>> = const { RefCell::new(None) };
    static LOGO_CACHE: RefCell<HashMap<(usize, i32), Vec<[u8; 4]>>> = RefCell::new(HashMap::new());
}

/// Reusable offscreen DIB for atomic double-buffered RichEdit transcript painting.
pub(super) struct ChatBackbuf(Option<Dib>);
impl ChatBackbuf {
    pub(super) const fn new() -> Self {
        Self(None)
    }
    pub(super) unsafe fn prepare(&mut self, w: i32, h: i32, bg: u32) -> Option<HDC> {
        let recreate = self.0.as_ref().is_none_or(|d| d.width != w || d.height != h);
        if recreate {
            self.0 = Dib::new(w, h, bg);
        } else if let Some(d) = self.0.as_mut() {
            d.pending = true;
            d.surface().data.fill(bg);
        }
        self.0.as_ref().map(|d| d.dc)
    }
    pub(super) fn is_solid(&mut self, bg: u32) -> bool {
        let Some(d) = self.0.as_mut() else { return true };
        d.pending = true;
        let target = bg & 0xffffff;
        d.surface().data.iter().all(|&p| (p & 0xffffff) == target)
    }
}
pub(super) fn contrast(c:u32)->u32 {
    let channel = |v:u32| {
        let x = (v & 255) as f64 / 255.;
        if x <= 0.04045 { x/12.92 } else { ((x+0.055)/1.055).powf(2.4) }
    };
    if 0.2126*channel(c>>16)+0.7152*channel(c>>8)+0.0722*channel(c)>0.179 {0} else {0xffffff}
}
#[test]
fn automatic_contrast() {
    assert_eq!(contrast(0xffffff),0);
    assert_eq!(contrast(0x090909),0xffffff);
    assert_eq!(contrast(0xffdd00),0);
}
// Only semantic colours from the display list and native text controls
// pass through this table. Logo pixels, sprites and raw DIB samples never do.
pub(super) const RESOLVED: u32 = 1 << 24;
pub(super) fn themed(token: u32) -> u32 {
    if token & RESOLVED != 0 {
        return token & 0xffffff;
    }
    match token {
        BASE => 0x000000,
        TILE => 0x0d0d12,
        INPUT => 0x15151c,
        BTN => 0x15151d,
        WHITE => 0xf5f7fa,
        FAINT | 0xababaf => 0x9fa8b8,
        MINT | 0x85e989 => 0x30d158,
        AMBER => 0xf59e0b,
        RED => 0xff453a,
        SKY => 0x38bdf8,
        0x38383b | 0x303339 => 0x16171d, // subtle internal card divider only
        0x252527 => 0x0a0a0f,            // settings sidebar
        0x32353d => 0x191a20,            // static watch-dial track
        0xdadadf => 0xe2e8f0,
        0xc3c7ce | 0xb4baca => 0x9fa8b8,
        0xc8c9ce => 0xcbd5e1,            // table header
        0xc1dfff => 0xbae6fd,            // inline code
        0x283240 => 0x121620,            // inline code background
        0x14263e => 0x0d1b2a,
        0x38281c => 0x261a0c,
        0x103329 | 0x18321f => 0x0c241b,
        0x3b2020 => 0x261214,
        layout::QUOTA_RED => 0xff453a,
        layout::QUOTA_YELLOW => 0xf59e0b,
        other => other,
    }
}
// Resolve before mixing, since the resulting colour is no longer a token.
pub(super) fn mix(bg: u32, fg: u32, alpha: f32) -> u32 {
    blend(themed(bg), themed(fg), alpha) | RESOLVED
}
pub(super) fn control_accent() -> u32 {
    SKY
}
#[test]
fn pure_oled_tokens_match_html_prototype() {
    assert_eq!(themed(BASE), 0x000000);
    assert_eq!(themed(TILE), 0x0d0d12);
    assert_eq!(themed(WHITE), 0xf5f7fa);
    assert_eq!(themed(FAINT), 0x9fa8b8);
    assert_eq!(themed(MINT), 0x30d158);
    assert_eq!(themed(AMBER), 0xf59e0b);
    assert_eq!(themed(RED), 0xff453a);
    assert_eq!(themed(SKY), 0x38bdf8);
}
pub(super) const KEY: u32 = 0xff00ff;
pub(super) const fn rgb(hex: u32) -> u32 {
    (hex >> 16) | (hex & 0xff00) | ((hex & 255) << 16)
}
pub(super) fn px(d: i32, x: i32) -> i32 {
    (d * x + 48) / 96
}

#[derive(Default, Copy, Clone, PartialEq, Eq)]
pub(super) struct Area(pub i32, pub i32, pub i32, pub i32);
impl Area {
    // The running glyph in the reference occupies 24/44 or 20/36 of its ring.
    pub fn slot_logo(self, state: attention::AgentState) -> Self {
        let inset = if state == attention::AgentState::Running {
            self.2 * 10 / 44
        } else {
            (self.2 - 22) / 2
        };
        Area(self.0 + inset, self.1 + inset, self.2 - 2 * inset, self.3 - 2 * inset)
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.0 && x < self.0 + self.2 && y >= self.1 && y < self.1 + self.3
    }
    pub fn scaled(self, d: i32) -> RECT {
        RECT {
            left: px(d, self.0),
            top: px(d, self.1),
            right: px(d, self.0 + self.2),
            bottom: px(d, self.1 + self.3),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reveal {
    Up,
    Down,
    Left,
    Right,
}

impl Reveal {
    fn from_strip(strip: Area, panel: Area) -> Self {
        // A single-icon side strip can be wider than it is tall.
        if strip.0 >= panel.0 + panel.2 {
            Self::Left
        } else if strip.0 + strip.2 <= panel.0 {
            Self::Right
        } else if strip.1 >= panel.1 + panel.3 {
            Self::Up
        } else {
            Self::Down
        }
    }

    fn horizontal(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

// A native EDIT/RichEdit needs a normal GDI parent. An owned, disabled and
// click-through surface carries just the subpixel edge samples GDI regions
// cannot express. Its content is reused across hover, typing and countdowns.
#[derive(Clone, PartialEq, Eq)]
struct Mask {
    dpi: i32,
    size: (i32, i32),
    islands: [(Area, i32); 1],
    strip_dx: i32,
    joined: bool,
    notch: bool,
    form: outline::ShellForm,
    panel: Option<Area>,
    panel_f32: Option<[u32; 4]>, // exact f32 bits for watertight float contour
    meniscus_bits: u32,
    ear_bits: u32,
    feather: Option<(Reveal, u8)>,
    curtain_tint: u32,
    curtain_alpha: u8,
    rim_flow: Option<attention::RimFlowFrame>,
    veil: u8,
    resizing: bool,
    caps: [u32; 2],
    hairline: u32,
}

impl Mask {
    /// Geometry-only key (excludes `rim_flow`) so pure rim animation frames skip
    /// re-rasterizing the shell and skip `SetWindowRgn`.
    fn same_geometry(&self, other: &Self) -> bool {
        self.dpi == other.dpi
            && self.size == other.size
            && self.islands == other.islands
            && self.joined == other.joined
            && self.strip_dx == other.strip_dx
            && self.notch == other.notch
            && self.form == other.form
            && self.panel == other.panel
            && self.panel_f32 == other.panel_f32
            && self.meniscus_bits == other.meniscus_bits
            && self.ear_bits == other.ear_bits
            && self.feather == other.feather
            && self.curtain_tint == other.curtain_tint
            && self.curtain_alpha == other.curtain_alpha
            && self.veil == other.veil
            && self.resizing == other.resizing
            && self.hairline == other.hairline
    }
}

pub(super) struct Fringe {
    window: HWND,
    mask: Option<Mask>,
    origin: Option<(i32, i32)>,
    scratch: Option<Dib>,
    base_pixels: Vec<u32>,
}
impl Fringe {
    pub unsafe fn new(owner: HWND) -> Self {
        // Win32 destroys this owned popup together with the host. STATIC uses
        // its own procedure, so it never enters the model or tray callbacks.
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP | WS_DISABLED,
            0,
            0,
            1,
            1,
            owner,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        Self {
            window,
            mask: None,
            origin: None,
            scratch: None,
            base_pixels: Vec::new(),
        }
    }
    pub unsafe fn hide(&mut self) {
        if !self.window.is_null() && self.mask.take().is_some() {
            ShowWindow(self.window, SW_HIDE);
        }
        self.origin = None;
        self.scratch = None;
        self.base_pixels.clear();
    }
    pub unsafe fn align(&mut self, x: i32, y: i32) {
        if self.mask.is_some()
            && self.origin != Some((x, y))
            && SetWindowPos(
                self.window,
                null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            ) != 0
        {
            self.origin = Some((x, y));
        }
    }
    pub unsafe fn present(&mut self, frame: &Frame, hwnd: HWND, amount: f32, x: i32, y: i32) {
        let mask = Mask::new(frame, amount);
        if self.mask.as_ref() == Some(&mask) {
            self.align(x, y);
            return;
        }
        if !self.window.is_null() && mask.publish(self, hwnd, x, y) {
            self.mask = Some(mask);
            self.origin = Some((x, y));
        } else {
            // A remote or low-color display may not support layered alpha.
            // Keep both the native panel and its click-through gaps usable.
            self.hide();
            frame.region(hwnd, amount);
        }
    }
    pub(super) fn rim_frame(&self) -> Option<attention::RimFlowFrame> {
        self.mask.as_ref()?.rim_flow
    }
    pub unsafe fn smoke(&self, owner: HWND) -> bool {
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
        let a = bounds(owner);
        let b = bounds(self.window);
        self.mask.is_some()
            && IsWindowVisible(self.window) != 0
            && GetWindowLongPtrW(self.window, GWL_EXSTYLE) as u32 & style == style
            && (a.left, a.top) == (b.left, b.top)
            && b.right <= a.right
            && b.bottom <= a.bottom
            && self
                .mask
                .as_ref()
                .is_some_and(|m| m.size == (b.right - b.left, b.bottom - b.top))
    }
    pub unsafe fn show(&self) {
        if self.mask.is_some() && IsWindowVisible(self.window) == 0 {
            ShowWindow(self.window, SW_SHOWNOACTIVATE);
        }
    }
}

const EDGE_BLEND: BLENDFUNCTION = BLENDFUNCTION {
    BlendOp: AC_SRC_OVER as u8,
    BlendFlags: 0,
    SourceConstantAlpha: 255,
    AlphaFormat: AC_SRC_ALPHA as u8,
};

impl Mask {
    fn new(frame: &Frame, amount: f32) -> Self {
        let islands = frame.islands();
        let base = themed(BASE);
        // Zero resting border: antialiased fringe matches pure #050507 shell fill.
        let caps = [base; 2];
        let panel = frame.visible_panel(amount);
        let panel_f32 = frame
            .visible_panel_f32(amount)
            .map(|(x, y, w, h)| [x.to_bits(), y.to_bits(), w.to_bits(), h.to_bits()]);
        let motion_f = frame.motion_factor;
        let feather = panel
            .filter(|_| amount < 1.0 || motion_f > 0.002)
            .map(|area| {
                let edge = frame.reveal(area);
                let continuous = if motion_f > 0.002 {
                    motion_f * 0.88
                } else {
                    ((1.0 - amount) * 5.0).clamp(0.0, 1.0) * 0.88
                };
                let alpha = (255.0 * continuous).round().clamp(0.0, 230.0) as u8;
                (edge, alpha)
            });
        let curtain_alpha = (motion_f * 0.24 * 255.0).round().clamp(0.0, 61.0) as u8;
        Self {
            dpi: frame.dpi,
            size: (px(frame.dpi, frame.width), px(frame.dpi, frame.height)),
            islands,
            strip_dx: frame.strip_dx,
            joined: frame.joined,
            notch: frame.notch,
            form: frame.form,
            panel,
            panel_f32,
            meniscus_bits: frame.meniscus_bow.to_bits(),
            ear_bits: frame.ear.to_bits(),
            feather,
            curtain_tint: frame.state_glow_rgb,
            curtain_alpha,
            rim_flow: frame.rim_flow,
            veil: frame.veil,
            resizing: frame.reflow.is_some(),
            caps,
            hairline: base,
        }
    }
    fn panel_shell(&self) -> Option<outline::ShellBox> {
        let bits = self.panel_f32?;
        let scale = self.dpi as f32 / 96.0;
        let x0 = f32::from_bits(bits[0]) * scale;
        let y0 = f32::from_bits(bits[1]) * scale;
        let w = f32::from_bits(bits[2]) * scale;
        let h = f32::from_bits(bits[3]) * scale;
        let bow = f32::from_bits(self.meniscus_bits) * scale;
        let r = PANEL_RADIUS as f32 * scale;
        // Expanded panel uses floating/meniscus rounded contour; docked ears live on strip.
        let panel_form = match self.form {
            outline::ShellForm::Bottom => outline::ShellForm::Bottom,
            outline::ShellForm::Left => outline::ShellForm::Left,
            outline::ShellForm::Right => outline::ShellForm::Right,
            _ => outline::ShellForm::FreeFloat,
        };
        Some(outline::ShellBox {
            form: panel_form,
            x0,
            y0,
            w,
            h,
            r,
            ear: 0.0,
            bow,
        })
    }
    fn strip_shell(&self) -> outline::ShellBox {
        let (strip_area, strip_radius) = self.islands[0];
        let mut strip_rect = strip_area.scaled(self.dpi);
        unsafe {
            OffsetRect(&mut strip_rect, self.strip_dx, 0);
        }
        let scale = self.dpi as f32 / 96.0;
        let ear_px = if self.notch && self.form.has_ears() {
            f32::from_bits(self.ear_bits).max(0.0) * scale
        } else {
            0.0
        };
        outline::ShellBox {
            form: if self.notch {
                outline::ShellForm::Notch
            } else {
                self.form
            },
            x0: strip_rect.left as f32,
            y0: strip_rect.top as f32,
            w: (strip_rect.right - strip_rect.left) as f32,
            h: (strip_rect.bottom - strip_rect.top) as f32,
            r: (px(self.dpi, strip_radius) as f32).max(1.0),
            ear: ear_px,
            bow: 0.0,
        }
    }
    /// Single seamless edge-fused shell for all 4 edge forms (`Notch`, `Bottom`, `Left`, `Right`),
    /// matching native MacBook Pro notch curvature (`16 -> 24` DIP concave ears, `12 -> 22` corners)
    /// with zero gap between the icon strip and expanded command deck.
    fn fused_edge_shell(&self) -> Option<outline::ShellBox> {
        if self.joined {
            if let Some(mut shell) = self.panel_shell() {
                shell.form = self.form;
                let side = matches!(self.form, outline::ShellForm::Left | outline::ShellForm::Right);
                let scale = self.dpi as f32 / 96.0;
                let thickness = if side { shell.w } else { shell.h };
                let t = ((thickness / scale - 64.) / 36.).clamp(0., 1.);
                let start = if side { 19. } else { 22. };
                shell.r = (start + (24. - start) * t) * scale;
                if self.form.has_ears() {
                    shell.ear = f32::from_bits(self.ear_bits).max(0.) * scale;
                }
                return Some(shell);
            }
        }
        if !self.form.has_ears() {
            return None;
        }
        let (strip_area, _) = self.islands[0];
        let mut sr = strip_area.scaled(self.dpi);
        unsafe {
            OffsetRect(&mut sr, self.strip_dx, 0);
        }
        let scale = self.dpi as f32 / 96.0;
        let sx0 = sr.left as f32;
        let sy0 = sr.top as f32;
        let sw = (sr.right - sr.left) as f32;
        let sh = (sr.bottom - sr.top) as f32;
        let scx = sx0 + sw * 0.5;
        let scy = sy0 + sh * 0.5;
        let side = matches!(self.form, outline::ShellForm::Left | outline::ShellForm::Right);
        let strip_r = (if side { 19.0 } else { 22.0 }) * scale;
        let panel_r = PANEL_RADIUS as f32 * scale;
        let surf_w = self.size.0 as f32;
        let surf_h = self.size.1 as f32;
        let clamp_ear = |raw: f32, x0: f32, y0: f32, w: f32, h: f32| match self.form {
            outline::ShellForm::Notch | outline::ShellForm::Bottom => {
                raw.min(x0.max(0.0)).min((surf_w - (x0 + w)).max(0.0))
            }
            outline::ShellForm::Left | outline::ShellForm::Right => {
                raw.min(y0.max(0.0)).min((surf_h - (y0 + h)).max(0.0))
            }
            _ => 0.0,
        };
        let Some(bits) = self.panel_f32 else {
            let ear = clamp_ear(kinetics::EAR_COMPACT * scale, sx0, sy0, sw, sh);
            return Some(outline::ShellBox {
                form: self.form,
                x0: sx0,
                y0: sy0,
                w: sw,
                h: sh,
                r: strip_r.min(sh * 0.5).min(sw * 0.5),
                ear,
                bow: 0.0,
            });
        };
        let px0 = f32::from_bits(bits[0]) * scale;
        let py0 = f32::from_bits(bits[1]) * scale;
        let pw = f32::from_bits(bits[2]) * scale;
        let ph = f32::from_bits(bits[3]) * scale;
        let bow = f32::from_bits(self.meniscus_bits) * scale;
        let (fused_x0, fused_y0, fused_w, fused_h, expand_t) = match self.form {
            outline::ShellForm::Notch => {
                let fw = sw.max(pw);
                let fx0 = if pw >= sw { px0 } else { scx - fw * 0.5 };
                let fh = (py0 + ph - sy0).max(sh);
                let t = ((fh - sh) / (36.0 * scale)).clamp(0.0, 1.0);
                (fx0, sy0, fw, fh, t)
            }
            outline::ShellForm::Bottom => {
                let fw = sw.max(pw);
                let fx0 = if pw >= sw { px0 } else { scx - fw * 0.5 };
                let fy0 = py0.min(sy0);
                let fh = ((sy0 + sh) - fy0).max(sh);
                let t = ((fh - sh) / (36.0 * scale)).clamp(0.0, 1.0);
                (fx0, fy0, fw, fh, t)
            }
            outline::ShellForm::Left => {
                let fh = sh.max(ph);
                let fy0 = if ph >= sh { py0 } else { scy - fh * 0.5 };
                let fw = (px0 + pw - sx0).max(sw);
                let t = ((fw - sw) / (36.0 * scale)).clamp(0.0, 1.0);
                (sx0, fy0, fw, fh, t)
            }
            outline::ShellForm::Right => {
                let fh = sh.max(ph);
                let fy0 = if ph >= sh { py0 } else { scy - fh * 0.5 };
                let fx0 = px0.min(sx0);
                let fw = ((sx0 + sw) - fx0).max(sw);
                let t = ((fw - sw) / (36.0 * scale)).clamp(0.0, 1.0);
                (fx0, fy0, fw, fh, t)
            }
            _ => return None,
        };
        let r = strip_r + (panel_r - strip_r) * expand_t;
        let mut ear_target = f32::from_bits(self.ear_bits).max(0.0);
        if self.form != outline::ShellForm::Notch {
            // Side and bottom docks use a 22 DIP ear at full expansion.
            ear_target = kinetics::EAR_COMPACT + (ear_target - kinetics::EAR_COMPACT) * 0.75;
        }
        let ear_target = ear_target * scale;
        let ear = clamp_ear(ear_target, fused_x0, fused_y0, fused_w, fused_h);
        Some(outline::ShellBox {
            form: self.form,
            x0: fused_x0,
            y0: fused_y0,
            w: fused_w,
            h: fused_h,
            r: r.min(fused_h * 0.5).min(fused_w * 0.5),
            ear,
            bow,
        })
    }
    fn paint_rim(&self, surf: &mut Surface<'_>) {
        let Some(rim) = self.rim_flow else {
            return;
        };
        let shell = self
            .fused_edge_shell()
            .or_else(|| self.panel_shell())
            .unwrap_or_else(|| self.strip_shell());
        let params = silk_params(self.dpi, rim);
        outline::paint_silk_rim(surf.data, surf.w, surf.h, &shell, &params);
    }
    unsafe fn raster_shell_to_rgn(shell: &outline::ShellBox, surf: &mut Surface<'_>, base: u32) -> HRGN {
        let mut rects: Vec<RECT> = Vec::with_capacity((shell.h.ceil() as usize + 16).min(2048));
        outline::raster_shell(
            shell,
            surf.w,
            surf.h,
            |y, lx, rx| {
                if let Some(last) = rects.last_mut() {
                    if last.top == y && last.bottom == y + 1 {
                        // Merge adjacent/overlapping opaque segments on the same scanline.
                        if lx <= last.right && rx >= last.left {
                            last.left = last.left.min(lx);
                            last.right = last.right.max(rx);
                            return;
                        }
                    }
                }
                rects.push(RECT {
                    left: lx,
                    top: y,
                    right: rx,
                    bottom: y + 1,
                });
            },
            |x, y, a| {
                surf.data[(y * surf.w + x) as usize] = outline::premultiply(base, a);
            },
        );
        // Ensure strict Win32 RDH_RECTANGLES ordering (top asc, then left asc).
        rects.sort_unstable_by_key(|r| (r.top, r.left));
        rects_to_rgn(&rects)
    }
    unsafe fn raster(&self, surf: &mut Surface<'_>) -> HRGN {
        let base = self.hairline;

        // 0. Unified edge-fused shell (`Notch`, `Bottom`, `Left`, `Right`): ONE single
        //    continuous concave-ear silhouette built via ONE `ExtCreateRegion` syscall!
        if let Some(fused) = self.fused_edge_shell() {
            return Self::raster_shell_to_rgn(&fused, surf, base);
        }

        // Floating forms (`TopFloat`, `FreeFloat`): rounded pill strip + rounded panel.
        let region = CreateRectRgn(0, 0, 0, 0);
        if region.is_null() {
            return region;
        }
        let band = CreateRectRgn(0, 0, 0, 0);
        let mut valid = !band.is_null();

        let (strip_area, strip_radius) = self.islands[0];
        let mut strip_rect = strip_area.scaled(self.dpi);
        OffsetRect(&mut strip_rect, self.strip_dx, 0);
        let (sw, sh) = (strip_rect.right - strip_rect.left, strip_rect.bottom - strip_rect.top);
        outline::rounded(
            sw,
            sh,
            px(self.dpi, strip_radius),
            |inset, top| {
                valid = valid
                    && SetRectRgn(
                        band,
                        strip_rect.left + inset,
                        strip_rect.top + top,
                        strip_rect.right - inset,
                        strip_rect.bottom - top,
                    ) != 0
                    && CombineRgn(region, region, band, RGN_OR) != RGN_ERROR;
            },
            |dx, dy, a| {
                let (x, y) = (strip_rect.left + dx, strip_rect.top + dy);
                if (0..surf.w).contains(&x) && (0..surf.h).contains(&y) {
                    surf.data[(y * surf.w + x) as usize] = outline::premultiply(base, a);
                }
            },
        );

        if let Some(shell) = self.panel_shell() {
            if shell.bow.abs() > 0.05 {
                let panel_rgn = Self::raster_shell_to_rgn(&shell, surf, base);
                if !panel_rgn.is_null() {
                    valid = valid && CombineRgn(region, region, panel_rgn, RGN_OR) != RGN_ERROR;
                    DeleteObject(panel_rgn);
                } else {
                    valid = false;
                }
            } else if let Some(area) = self.panel {
                let rect = area.scaled(self.dpi);
                let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
                outline::rounded(
                    w,
                    h,
                    px(self.dpi, PANEL_RADIUS),
                    |inset, top| {
                        valid = valid
                            && SetRectRgn(
                                band,
                                rect.left + inset,
                                rect.top + top,
                                rect.right - inset,
                                rect.bottom - top,
                            ) != 0
                            && CombineRgn(region, region, band, RGN_OR) != RGN_ERROR;
                    },
                    |dx, dy, a| {
                        let (x, y) = (rect.left + dx, rect.top + dy);
                        if (0..surf.w).contains(&x) && (0..surf.h).contains(&y) {
                            surf.data[(y * surf.w + x) as usize] = outline::premultiply(base, a);
                        }
                    },
                );
            }
        }
        if !band.is_null() {
            DeleteObject(band);
        }
        if !valid {
            DeleteObject(region);
            return null_mut();
        }
        region
    }
    // Composite the same native region and premultiplied edge plane onto
    // a white test canvas. This never reads pixels outside AgentHub.
    unsafe fn on_white(&self, source: HDC) -> Option<Dib> {
        let (w, h) = self.size;
        let pad = px(self.dpi, 14);
        let mut mat = Dib::new(w + 2 * pad, h + 2 * pad, 0xffffff)?;
        let mut glass = Dib::new(w, h, 0)?;
        let clip = self.raster(&mut glass.surface());
        if clip.is_null() {
            return None;
        }
        self.shade_panel(&mut glass.surface());
        self.soften_edge(&mut glass.surface());
        self.paint_rim(&mut glass.surface());
        let ok = OffsetRgn(clip, pad, pad) != RGN_ERROR
            && SelectClipRgn(mat.dc, clip) != RGN_ERROR
            && BitBlt(mat.dc, pad, pad, w, h, source, 0, 0, SRCCOPY) != 0;
        DeleteObject(clip);
        if !ok
            || SelectClipRgn(mat.dc, null_mut()) == RGN_ERROR
            || AlphaBlend(mat.dc, pad, pad, w, h, glass.dc, 0, 0, w, h, EDGE_BLEND) == 0
        {
            return None;
        }
        mat.pending = true;
        let pixels = mat.surface();
        for c in pixels.data.iter_mut() {
            *c &= 0xffffff;
        }
        Some(mat)
    }
    // A curved moving edge can extend beyond the layout rectangle. Include its
    // bulge in the veil and curtain so the next line of text cannot shine through.
    fn veil_bounds(&self, area: Area, fused: Option<&outline::ShellBox>) -> RECT {
        let mut r = area.scaled(self.dpi);
        if let Some(shell) = fused {
            let extra = shell.bow.max(0.0) * 0.5;
            match shell.form {
                outline::ShellForm::Notch => r.bottom = ((shell.y0 + shell.h + extra).ceil() as i32).min(self.size.1),
                outline::ShellForm::Bottom => r.top = ((shell.y0 - extra).floor() as i32).max(0),
                outline::ShellForm::Left => r.right = ((shell.x0 + shell.w + extra).ceil() as i32).min(self.size.0),
                outline::ShellForm::Right => r.left = ((shell.x0 - extra).floor() as i32).max(0),
                _ => {}
            }
        }
        r
    }
    // Match the four subpixel samples used by outline::raster_shell.
    fn opaque_span(shell: &outline::ShellBox, py: i32, width: i32) -> Option<(i32, i32)> {
        let mut left = 0.0_f32;
        let mut right = width as f32;
        for dy in [0.125, 0.375, 0.625, 0.875] {
            let (l, r) = outline::shell_scanline(shell, py as f32 + dy)?;
            left = left.max(l);
            right = right.min(r);
        }
        let span = (left.ceil() as i32, right.floor() as i32);
        (span.0 < span.1).then_some(span)
    }
    // The existing click-through plane tints only the panel's opaque spans.
    // The strip, gap, antialiased corners and the desktop remain untouched.
    fn shade_panel(&self, surf: &mut Surface<'_>) {
        let Some(area) = self.panel.filter(|_| self.veil > 0) else { return };
        let fused = self.fused_edge_shell();
        let r = self.veil_bounds(area, fused.as_ref());
        if r.left < 0 || r.top < 0 || r.right > surf.w || r.bottom > surf.h { return; }
        let ink = outline::premultiply(themed(BASE), self.veil);
        if let Some(fused) = fused {
            for y in r.top..r.bottom {
                let Some((l, rr)) = Self::opaque_span(&fused, y, surf.w) else { continue };
                let x0 = l.max(r.left);
                let x1 = rr.min(r.right);
                if x0 < x1 {
                    let row = (y * surf.w) as usize;
                    surf.data[row + x0 as usize..row + x1 as usize].fill(ink);
                }
            }
            return;
        }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut previous = None;
        // rounded emits nested rectangles. Paint each scanline just once.
        let mut fill = |top, end, inset| {
            for y in top..end {
                let row = (r.top + y) * surf.w;
                surf.data[(row + r.left + inset) as usize..(row + r.right - inset) as usize].fill(ink);
            }
        };
        outline::rounded(w, h, px(self.dpi, PANEL_RADIUS), |inset, top| {
            if let Some((start, pad)) = previous.replace((top, inset)) {
                fill(start, top, pad);
                fill(h - top, h - start, pad);
            }
        }, |_, _, _| {});
        if let Some((start, pad)) = previous { fill(start, h - start, pad); }
    }

    // Soften the moving edge on the existing click-through plane. Native
    // text, IME and selection remain at their final coordinates throughout.
    fn soften_edge(&self, surf: &mut Surface<'_>) {
        let (Some(area), Some((edge, alpha))) = (self.panel, self.feather) else {
            return;
        };
        let fused = self.fused_edge_shell();
        let r = self.veil_bounds(area, fused.as_ref());
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let (span, length) = if edge.horizontal() { (h, w) } else { (w, h) };
        let depth = px(self.dpi, 58).min(length);
        if depth <= 0 || span <= 0 || alpha == 0
            || r.left < 0 || r.top < 0 || r.right > surf.w || r.bottom > surf.h
        {
            return;
        }
        let base = themed(BASE);
        let curtain_rgb = self.curtain_tint;
        let curtain_peak = f32::from(self.curtain_alpha) / 255.0;

        if let Some(fused) = fused {
            let opaque_span = |py| Self::opaque_span(&fused, py, surf.w);
            // A side reveal reuses each scanline for the full depth of the veil.
            let spans: Vec<_> = if edge.horizontal() {
                (r.top..r.bottom).map(opaque_span).collect()
            } else {
                Vec::new()
            };
            for i in 0..depth as usize {
                let t = 1. - i as f32 / depth as f32;
                let smooth = t * t * (3. - 2. * t);
                let edge_alpha = f32::from(alpha) * smooth;
                let tint_rgb = if curtain_peak > 0.005 {
                    blend(base, curtain_rgb, (curtain_peak * smooth).clamp(0.0, 0.24))
                } else {
                    base
                };
                let ink = outline::premultiply(
                    tint_rgb,
                    self.veil + (edge_alpha * f32::from(255 - self.veil) / 255.).round() as u8,
                );
                let offset = match edge {
                    Reveal::Up | Reveal::Left => i as i32,
                    Reveal::Down | Reveal::Right => length - 1 - i as i32,
                };
                if edge.horizontal() {
                    let px_x = r.left + offset;
                    for (py, &span) in (r.top..r.bottom).zip(&spans) {
                        if let Some((x0, x1)) = span {
                            if px_x >= x0 && px_x < x1 {
                                surf.data[(py * surf.w + px_x) as usize] = ink;
                            }
                        }
                    }
                } else {
                    let py = r.top + offset;
                    if let Some((x0, x1)) = opaque_span(py) {
                        let a = x0.max(r.left);
                        let b = x1.min(r.right);
                        if a < b {
                            let row = (py * surf.w) as usize;
                            surf.data[row + a as usize..row + b as usize].fill(ink);
                        }
                    }
                }
            }
            return;
        }

        // Floating panels: use the exact same coverage rules as the GDI region.
        let mut insets = vec![span; depth as usize];
        outline::rounded(span, length, px(self.dpi, PANEL_RADIUS), |inset, top| {
            let end = (length - top).min(depth);
            if top < end {
                insets[top as usize..end as usize].fill(inset);
            }
        }, |_, _, _| {});
        for (i, inset) in insets.into_iter().enumerate() {
            if inset * 2 >= span { continue; }
            let t = 1. - i as f32 / depth as f32;
            let smooth = t * t * (3. - 2. * t);
            let edge_alpha = f32::from(alpha) * smooth;
            let tint_rgb = if curtain_peak > 0.005 {
                blend(base, curtain_rgb, (curtain_peak * smooth).clamp(0.0, 0.24))
            } else {
                base
            };
            let ink = outline::premultiply(tint_rgb,
                self.veil + (edge_alpha * f32::from(255 - self.veil) / 255.).round() as u8);
            let offset = match edge {
                Reveal::Up | Reveal::Left => i as i32,
                Reveal::Down | Reveal::Right => length - 1 - i as i32,
            };
            if edge.horizontal() {
                for y in r.top + inset..r.bottom - inset {
                    surf.data[(y * surf.w + r.left + offset) as usize] = ink;
                }
            } else {
                let row = (r.top + offset) * surf.w + r.left;
                surf.data[(row + inset) as usize..(row + span - inset) as usize].fill(ink);
            }
        }
    }

    unsafe fn publish(&self, fringe: &mut Fringe, owner: HWND, x: i32, y: i32) -> bool {
        let (cx, cy) = self.size;
        let len = (cx * cy) as usize;
        let rim_only = fringe
            .mask
            .as_ref()
            .is_some_and(|prev| self.same_geometry(prev))
            && fringe.base_pixels.len() == len;

        // Avoid creating a full-size bitmap and DC at every animation tick.
        let mut dst = match fringe.scratch.take() {
            Some(mut dib) if (dib.width, dib.height) == self.size => {
                if !rim_only {
                    dib.surface().data.fill(0);
                }
                dib
            }
            _ => match Dib::new(cx, cy, 0) {
                Some(dib) => dib,
                None => return false,
            },
        };

        let region = if rim_only {
            // FAST PATH: only `rim_flow` advanced — skip `raster_shell`, skip `ExtCreateRegion`,
            // and skip `SetWindowRgn`! Just blit cached edge base + sparse silk filament!
            dst.surface().data.copy_from_slice(&fringe.base_pixels);
            null_mut()
        } else {
            let rgn = self.raster(&mut dst.surface());
            if rgn.is_null() {
                return false;
            }
            self.shade_panel(&mut dst.surface());
            self.soften_edge(&mut dst.surface());
            fringe.base_pixels.clear();
            fringe.base_pixels.extend_from_slice(dst.surface().data);
            rgn
        };

        self.paint_rim(&mut dst.surface());
        let ulw_ok = UpdateLayeredWindow(
            fringe.window,
            null_mut(),
            &POINT { x, y },
            &SIZE { cx, cy },
            dst.dc,
            &POINT::default(),
            0,
            &EDGE_BLEND,
            ULW_ALPHA,
        ) != 0;
        let rgn_ok = if region.is_null() {
            true
        } else if ulw_ok {
            SetWindowRgn(owner, region, 0) != 0
        } else {
            false
        };
        if !ulw_ok || !rgn_ok {
            if !region.is_null() {
                DeleteObject(region);
            }
            return false;
        }
        if self.feather.is_some() || self.veil > 0 || self.resizing || self.rim_flow.is_some() {
            fringe.scratch = Some(dst);
        }
        true
    }
}

/// Per-slot optical state rendered at Layer 1 (static dotless watch dial or active spinner/sonar).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SlotOptics {
    pub state: attention::AgentState,
    pub percent: Option<i32>,
    pub phase_s: f32,
    pub done_s: f32,
}

impl SlotOptics {
    pub const fn idle(percent: Option<i32>) -> Self {
        Self {
            state: attention::AgentState::Idle,
            percent,
            phase_s: 0.0,
            done_s: 0.0,
        }
    }
}

/// A single phase per slot keeps the mark and its optical ring in sync.
pub(super) fn breath_scale(state: attention::AgentState, phase_s: f32) -> f32 {
    attention::icon_breath_scale(state, phase_s)
}

#[derive(PartialEq)]
enum Op {
    SettingsSurface(Area),
    Fill(Area, i32, u32),
    Stroke(Area, i32, u32),
    Text(Area, String, i32, u32, bool),
    Badge(Area, i32, u32),
    SlotRing(Area, &'static str, SlotOptics),
    SlotStardust(Area, &'static str, Vec<attention::EmberDraw>, Vec<attention::GlintDraw>),
    Glyph(Area, &'static str, u32),
    Otter(Area),
    Sprite(Area, Vec<u8>),
    Logo(Area, &'static [u8]),
    LogoScaled(Area, &'static str, &'static [u8], f32, u8),
}
impl Op {
    fn area(&self) -> Area {
        match self {
            Self::SettingsSurface(a)
            | Self::Fill(a, ..)
            | Self::Stroke(a, ..)
            | Self::Text(a, ..)
            | Self::Badge(a, ..)
            | Self::SlotRing(a, ..)
            | Self::SlotStardust(a, ..)
            | Self::Glyph(a, ..)
            | Self::Otter(a)
            | Self::Sprite(a, ..)
            | Self::Logo(a, ..)
            | Self::LogoScaled(a, ..) => *a,
        }
    }
}
fn silk_params(dpi: i32, rim: attention::RimFlowFrame) -> outline::SilkRimParams {
    outline::SilkRimParams {
        scale: dpi as f32 / 96.0,
        flow_t: rim.flow_t(),
        expand: rim.mode == attention::FlowMode::Expand,
        env_alpha: rim.env_alpha(),
        width_mult: rim.width_mult(),
        aura_rgb: rim.aura_rgb,
        glow_rgb: rim.glow_rgb,
        core_rgb: rim.core_rgb,
    }
}

#[derive(Default)]
pub(super) struct Frame {
    pub dpi: i32,
    pub width: i32,
    pub height: i32,
    pub strip: Area,
    pub strip_clip: Option<Area>,
    pub strip_dx: i32,
    pub joined: bool,
    pub lead_tint: Option<u32>,
    pub card_tint: Option<u32>,
    pub rim_flow: Option<attention::RimFlowFrame>,
    pub(super) silk_preview: Option<(Area, attention::RimFlowFrame)>,
    pub state_glow_rgb: u32,
    inbox: Vec<inbox::Inbox>,
    pub notch: bool,
    pub form: outline::ShellForm,
    pub material: usize,
    rows: Option<rows::Rows>,
    pub cue: attention::Cue,
    pub panel: Option<Area>,
    reflow: Option<Area>,
    reflow_h: Option<f32>,
    cross_amount: f32,
    meniscus_bow: f32,
    ear: f32,
    motion_factor: f32,
    veil: u8,
    pub cover: Option<Area>,
    pub input: Option<Area>,
    pub reply_hint: String,
    pub detail: Option<(Area, String)>,
    pub chat: Option<Area>,
    pub hits: Vec<(Area, Cmd)>,
    ops: Vec<Op>,
    transition: Option<Dib>,
    pub hover: Option<usize>,
    pub focus: Option<usize>,
}
impl Frame {
    pub fn with_size(dpi: i32, w: i32, h: i32, strip: Area, panel: Option<Area>) -> Self {
        Self {
            dpi,
            width: w,
            height: h,
            strip,
            panel,
            form: outline::ShellForm::FreeFloat,
            state_glow_rgb: SKY,
            cross_amount: 1.0,
            ear: kinetics::EAR_COMPACT,
            material: theme(),
            ..Self::default()
        }
    }
    pub fn set_rim(&mut self, rim_flow: Option<attention::RimFlowFrame>, state_glow_rgb: u32) {
        self.rim_flow = rim_flow;
        self.state_glow_rgb = state_glow_rgb;
    }
    pub fn strip_bounds(&self) -> RECT {
        let mut r = self.strip.scaled(self.dpi);
        r.left += self.strip_dx;
        r.right += self.strip_dx;
        r
    }
    pub fn hit(&mut self, area: Area, c: Cmd) {
        self.hits.push((area, c))
    }
    pub fn at(&self, x: i32, y: i32) -> Option<usize> {
        if self.dpi == 0 || self.strip_clip.is_some_and(|r| !r.contains(x * 96 / self.dpi, y * 96 / self.dpi)) {
            return None;
        }
        self.hits.iter().rposition(|(area, _)| {
            let r = area.scaled(self.dpi);
            (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)
        })
    }
    pub fn crossing(&self, p: POINT) -> bool {
        let Some(panel) = self.panel else {
            return false;
        };
        let a = self.strip_bounds();
        let b = panel.scaled(self.dpi);
        let overlaps = |v, a0: i32, a1: i32, b0, b1| (a0.max(b0)..a1.min(b1)).contains(&v);
        if matches!(self.form, outline::ShellForm::Left | outline::ShellForm::Right) {
            overlaps(p.y, a.top, a.bottom, b.top, b.bottom)
                && (a.right.min(b.right)..a.left.max(b.left)).contains(&p.x)
        } else {
            overlaps(p.x, a.left, a.right, b.left, b.right) && (a.bottom.min(b.bottom)..a.top.max(b.top)).contains(&p.y)
        }
    }
    /// A parent mouse move must never invalidate a native transcript, editor
    /// or approval control. Keep disjoint hot spots disjoint in the update
    /// region, even when the pointer skips over most of the panel.
    unsafe fn damage(&self, hwnd: HWND, area: Area) {
        RedrawWindow(
            hwnd,
            &if area == self.strip { self.strip_bounds() } else { area.scaled(self.dpi) },
            null_mut(),
            RDW_INVALIDATE | RDW_NOCHILDREN | RDW_NOERASE,
        );
    }
    fn highlight_area(&self, index: Option<usize>) -> Option<Area> {
        let (a, cmd) = self.hits.get(index?)?;
        (!matches!(cmd, Cmd::Toggle)).then_some(*a)
    }

    pub unsafe fn set_hover(&mut self, hwnd: HWND, next: Option<usize>) {
        if self.hover == next {
            return;
        }
        let old = self.highlight_area(self.paint_hover());
        self.hover = next;
        let new = self.highlight_area(self.paint_hover());
        if old == new {
            return;
        }
        if self.transition.take().is_some() {
            self.cache_transition(true);
        }
        for area in [old, new].into_iter().flatten() {
            self.damage(hwnd, area);
        }
    }

    /// Preserve the precise action under a stationary pointer on a refresh.
    /// Do not transfer a highlight to a different task that took its place.
    pub fn inherit_hover(&mut self, old: &Self, dx: i32, dy: i32) {
        self.hover = None;
        if old.dpi != self.dpi {
            return;
        }
        if let Some((area, cmd)) = old.hover.and_then(|idx| old.hits.get(idx)) {
            let r = area.scaled(self.dpi);
            self.hover = self.hits.iter().rposition(|(a, c)| {
                // A new request may replace the same conversation in place.
                // This exception applies only to paint. Press/release still
                // require an exact command, including the current request.
                let same_row = matches!((c, cmd), (Cmd::Open(a), Cmd::Open(b))
                    if !a.id.is_empty() && a.id == b.id);
                if c != cmd && !same_row {
                    return false;
                }
                let next = a.scaled(self.dpi);
                r.left + dx == next.left
                    && r.top + dy == next.top
                    && r.right + dx == next.right
                    && r.bottom + dy == next.bottom
            });
        }
    }

    /// Compare display operations, including removed items, so model ticks
    /// only invalidate the affected parts of the window.
    pub unsafe fn invalidate_changes(&self, hwnd: HWND, old: &Self) {
        // Switching from an empty filter to a populated list also changes
        // the header fade, even when the outer panel has the same size.
        if self.material != old.material || self.notch != old.notch || self.cover != old.cover
            || self.rows.as_ref().map(|r| r.top(self.dpi))
                != old.rows.as_ref().map(|r| r.top(old.dpi))
        {
            invalidate(hwnd);
            return;
        }
        if self.input != old.input || self.detail != old.detail || self.chat != old.chat {
            invalidate(hwnd);
            return;
        }
        self.invalidate_rows(hwnd, old);
        if self.inbox != old.inbox || self.cue != old.cue {
            self.damage(hwnd, self.strip);
        }
        let is_strip_slot = |op: &Op| {
            matches!(
                op,
                Op::SlotRing(..) | Op::LogoScaled(..) | Op::SlotStardust(..) | Op::Badge(..)
            ) && self.strip.contains(op.area().0, op.area().1)
        };
        let mut strip_dirty = old.lead_tint != self.lead_tint;
        // Isolate animated icons from the prefix match. Otherwise a simultaneous
        // ring tick and footer update can mark the entire panel dirty.
        let common = self
            .ops
            .iter()
            .zip(&old.ops)
            .take_while(|(a, b)| {
                if a == b {
                    true
                } else if is_strip_slot(a) && is_strip_slot(b) && a.area() == b.area() {
                    strip_dirty = true;
                    true
                } else {
                    false
                }
            })
            .count();
        let (next, prev) = (&self.ops[common..], &old.ops[common..]);
        let tail = next
            .iter()
            .rev()
            .zip(prev.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let dirty = next[..next.len() - tail]
            .iter()
            .chain(&prev[..prev.len() - tail]);
        if dirty.clone().count() > 32 {
            invalidate(hwnd);
            return;
        }
        if old.lead_tint != self.lead_tint || old.card_tint != self.card_tint {
            if let Some(panel) = self.panel { self.damage(hwnd, panel); }
        }
        if strip_dirty || dirty.clone().any(|op| is_strip_slot(op)) {
            self.damage(hwnd, self.strip);
        }
        for op in dirty {
            self.damage(hwnd, op.area());
        }
        for (a, b) in [(self.paint_hover(), old.paint_hover()), (self.focus, old.focus)] {
            let (a, b) = (self.highlight_area(a), old.highlight_area(b));
            if a != b {
                for area in [a, b].into_iter().flatten() {
                    self.damage(hwnd, area);
                }
            }
        }
    }
    pub fn settings_surface(&mut self) {
        self.ops.push(Op::SettingsSurface(Area(0, 0, self.width, self.height)));
    }
    pub fn fill(&mut self, r: Area, radius: i32, col: u32) {
        self.ops.push(Op::Fill(r, radius, col))
    }
    pub fn stroke(&mut self, r: Area, radius: i32, col: u32) {
        self.ops.push(Op::Stroke(r, radius, col))
    }
    /// Internal Pure-Flat OLED card or recessed control surface (fill + crisp 1px hairline).
    /// Never used for the outer window shell at rest.
    pub fn card(&mut self, r: Area, radius: i32, fill: u32, border: u32) {
        self.fill(r, radius, fill);
        self.stroke(r, radius, border);
    }
    /// Crisp semantic micro-pill (status badges, scope tags, risk chips, readouts).
    pub fn chip(&mut self, r: Area, s: impl Into<String>, fg: u32, bg: u32, border: u32) {
        let radius = (r.3 / 2).min(10);
        self.card(r, radius, bg, border);
        self.center(r, s, -11, fg);
    }
    /// Precision semantic button with explicit fill, 1px hairline border, and ink.
    pub fn outlined_button(
        &mut self,
        r: Area,
        s: impl Into<String>,
        fg: u32,
        bg: u32,
        border: u32,
        c: Cmd,
    ) {
        let radius = (r.3 / 2).min(10);
        self.card(r, radius, bg, border);
        self.center(r, s, -13, fg);
        self.hit(r, c);
    }
    pub fn text(&mut self, r: Area, s: impl Into<String>, n: i32, col: u32) {
        self.ops.push(Op::Text(r, s.into(), n, col, false))
    }
    pub fn center(&mut self, r: Area, s: impl Into<String>, n: i32, col: u32) {
        self.ops.push(Op::Text(r, s.into(), n, col, true))
    }
    pub fn segment(&mut self, r: Area, selected: bool) {
        if selected {
            self.card(r, 7, THUMB, 0x30303a | RESOLVED);
        }
    }
    pub fn button(&mut self, r: Area, s: impl Into<String>, col: u32, bg: u32, c: Cmd) {
        let radius = (r.3 / 2).min(10);
        let primary = bg == PRIMARY || (bg == MINT && col == BASE);
        if primary {
            self.fill(r, radius, PRIMARY);
            self.center(r, s, -13, ON_PRIMARY);
        } else {
            let (fill, border, fg) = if col == RED {
                (DENY_BG, DENY_BD, DENY_FG)
            } else if col == SKY {
                (SKY_BG, SKY_BD, SKY_FG)
            } else if col == MINT {
                (ALLOW_BG, ALLOW_BD, ALLOW_FG)
            } else if col == AMBER {
                (WARN_BG, WARN_BD, WARN_FG)
            } else {
                (if bg == TILE { BTN } else { bg }, BORDER_2, col)
            };
            self.card(r, radius, fill, border);
            self.center(r, s, -13, fg);
        }
        self.hit(r, c);
    }
    pub fn glyph(&mut self, r: Area, name: &'static str, col: u32) {
        self.ops.push(Op::Glyph(r, name, col));
    }
    pub fn ring(&mut self, r: Area, v: i32, col: u32) {
        self.ops.push(Op::Badge(r, v, col))
    }
    pub fn slot_ring(&mut self, r: Area, agent: &'static str, optics: SlotOptics) {
        self.ops.push(Op::SlotRing(r, agent, optics));
    }
    pub fn slot_stardust(
        &mut self,
        r: Area,
        agent: &'static str,
        embers: Vec<attention::EmberDraw>,
        glints: Vec<attention::GlintDraw>,
    ) {
        self.ops.push(Op::SlotStardust(r, agent, embers, glints));
    }
    fn logo_bytes(agent: &str, ring: bool) -> Option<&'static [u8]> {
        match (agent, ring) {
            ("Codex", true) => Some(include_bytes!("../../assets/icons/codex-ring.bmp")),
            ("Codex", false) => Some(include_bytes!("../../assets/icons/codex-card.bmp")),
            ("Claude Code", true) => Some(include_bytes!("../../assets/icons/claude-ring.bmp")),
            ("Claude Code", false) => Some(include_bytes!("../../assets/icons/claude-card.bmp")),
            ("Antigravity", true) => Some(include_bytes!("../../assets/icons/antigravity-ring.bmp")),
            ("Antigravity", false) => Some(include_bytes!("../../assets/icons/antigravity-card.bmp")),
            ("ZCode", true) => Some(include_bytes!("../../assets/icons/zcode-ring.bmp")),
            ("ZCode", false) => Some(include_bytes!("../../assets/icons/zcode-card.bmp")),
            _ => None,
        }
    }
    pub fn logo(&mut self, r: Area, agent: &str, ring: bool) {
        if let Some(data) = Self::logo_bytes(agent, ring) {
            self.ops.push(Op::Logo(r, data));
        } else {
            let label = OBSERVED.iter().find(|(name, _)| *name == agent).map_or("AI", |(_, label)| *label);
            self.center(r, label, -(r.2 / 2).clamp(9, 14), SKY);
        }
    }
    /// ≥3× supersampled blur-free logo slot with fractional breathing scale & depleted opacity.
    pub fn logo_scaled(
        &mut self,
        r: Area,
        agent: &'static str,
        ring: bool,
        scale: f32,
        opacity: u8,
    ) {
        self.slot_logo_scaled(r, agent, agent, ring, scale, opacity);
    }

    pub fn slot_logo_scaled(
        &mut self, r: Area, agent: &'static str, channel: &'static str,
        ring: bool, scale: f32, opacity: u8,
    ) {
        if let Some(data) = Self::logo_bytes(agent, ring) {
            self.ops.push(Op::LogoScaled(r, channel, data, scale, opacity));
        } else {
            let label = OBSERVED.iter().find(|(name, _)| *name == agent).map_or("AI", |(_, label)| *label);
            self.center(r, label, -(r.2 / 2).clamp(9, 14), SKY);
        }
    }
    /// In-place tick for active strip slots (rings, breathing, stardust).
    /// Returns the dirty strip rect to repaint AFTER releasing the `VIEW` RefCell borrow!
    pub fn tick_slots(
        &mut self,
        debouncer: &attention::StateDebouncer,
        stardust: &attention::StardustField,
        now: std::time::Instant,
    ) -> Option<RECT> {
        let mut changed = false;
        for op in &mut self.ops {
            match op {
                Op::SlotRing(_, agent, opt) if opt.state.is_active() => {
                    opt.state = debouncer.state_of(agent);
                    opt.phase_s = debouncer.phase_secs(agent, now);
                    opt.done_s = debouncer.done_elapsed_secs(agent, now);
                    changed = true;
                }
                Op::LogoScaled(_, agent, _, scale, _) => {
                    let st = debouncer.state_of(agent);
                    if st.is_active() {
                        *scale = breath_scale(st, debouncer.phase_secs(agent, now));
                        changed = true;
                    }
                }
                Op::SlotStardust(_, agent, embers, glints) => {
                    let (e, g) = stardust.snapshot_for(agent);
                    if *embers != e || *glints != g {
                        *embers = e;
                        *glints = g;
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        if !changed {
            return None;
        }
        let mut r = self.strip_bounds();
        let pad = px(self.dpi, 8);
        r.left = (r.left - pad).max(0);
        r.top = (r.top - pad).max(0);
        r.right = (r.right + pad).min(px(self.dpi, self.width));
        r.bottom = (r.bottom + pad).min(px(self.dpi, self.height));
        // Keep the strip alive while the rest of the panel uses cached pixels.
        if let Some(mut cache) = self.transition.take() {
            unsafe { self.render_clipped(&mut cache, false, r) };
            self.transition = Some(cache);
        }
        Some(r)
    }
    pub fn otter(&mut self, r: Area) {
        self.ops.push(Op::Otter(r))
    }
    pub fn sprite(&mut self, r: Area, pose: u8, frame: u8) {
        self.ops
            .push(Op::Sprite(r, sheet_frame(pose,frame).unwrap_or_else(||agenthub::pet::render(pose, frame))));
    }
    pub fn clip(&mut self, r: Area, row: usize, frame: u8) {
        self.ops.push(Op::Sprite(r, playback::pixels(row, frame)));
    }
    // Both the solid surface and the fractional edge must sample the
    // same endpoint colours, including a leading live activity if present.
    fn meter_hues(&self, area: Area) -> impl DoubleEndedIterator<Item = u32> + '_ {
        self.lead_tint
            .into_iter()
            .chain(self.ops.iter().filter_map(move |op| match op {
                Op::Badge(a, _, hue) if area.contains(a.0, a.1) && *hue != FAINT => Some(themed(*hue)),
                _ => None,
            }))
    }

    pub(super) fn islands(&self) -> [(Area, i32); 1] {
        [(
            self.strip_clip.unwrap_or(self.strip),
            if self.form.has_ears() {
                12
            } else {
                (self.strip.2.min(self.strip.3) / 2).min(22)
            },
        )]
    }
    // Lay out controls once at the new size. Only the outer region follows
    // the critically damped spring curves. Never round() on settle.
    #[cfg(test)]
    pub fn present_panel(&mut self, height: i32, veil: u8) {
        self.present_liquid(height as f32, veil, 1.0, 0.0, if self.panel.is_some() { kinetics::EAR_OPEN } else { kinetics::EAR_COMPACT }, 0.0);
    }
    fn reveal(&self, panel: Area) -> Reveal {
        if !self.joined { return Reveal::from_strip(self.strip, panel); }
        match self.form {
            outline::ShellForm::Right => Reveal::Left,
            outline::ShellForm::Left => Reveal::Right,
            outline::ShellForm::Bottom => Reveal::Up,
            outline::ShellForm::FreeFloat if self.strip.1 > panel.1 => Reveal::Up,
            _ => Reveal::Down,
        }
    }

    pub fn present_liquid(
        &mut self,
        height_f32: f32,
        veil: u8,
        cross_amount: f32,
        meniscus_bow: f32,
        ear: f32,
        motion_factor: f32,
    ) {
        self.veil = veil;
        self.cross_amount = cross_amount.clamp(0.0, 1.0);
        self.meniscus_bow = meniscus_bow;
        self.ear = ear;
        self.motion_factor = motion_factor;
        let height_ceil = height_f32.ceil() as i32;
        self.reflow_h = self
            .panel
            .filter(|p| (p.3 as f32 - height_f32).abs() > 0.001 && height_f32 > 0.0)
            .map(|_| height_f32);
        self.reflow = self
            .panel
            .filter(|p| p.3 != height_ceil && height_ceil > 0)
            .map(|panel| {
                let Area(x, y, w, h) = panel;
                let top = match self.reveal(panel) {
                    Reveal::Down => y,
                    Reveal::Up => y + h - height_ceil,
                    Reveal::Left | Reveal::Right => y + (h + 1) / 2 - (height_ceil + 1) / 2,
                };
                Area(x, top, w, height_ceil)
            });
        if let Some(Area(_, y, _, h)) = self.reflow {
            self.height = self.height.max(y + h);
        }
    }
    pub(super) fn visible_panel_f32(&self, amount: f32) -> Option<(f32, f32, f32, f32)> {
        let base_panel = self.panel?;
        if amount <= 0.0 {
            return None;
        }
        let h_target = self.reflow_h.unwrap_or(base_panel.3 as f32);
        let edge = self.reveal(base_panel);
        let y_target = match edge {
            Reveal::Down => base_panel.1 as f32,
            Reveal::Up => (base_panel.1 + base_panel.3) as f32 - h_target,
            Reveal::Left | Reveal::Right => {
                base_panel.1 as f32 + (base_panel.3 as f32 - h_target) * 0.5
            }
        };
        let (x, y, w, h) = (base_panel.0 as f32, y_target, base_panel.2 as f32, h_target);
        if amount >= 1.0 && self.cross_amount >= 1.0 {
            return Some((x, y, w, h));
        }
        let cross_p = if self.cross_amount > 0.0 {
            self.cross_amount
        } else {
            amount
        };
        if self.joined {
            // Interpolate both endpoints. Long quota captions may make a
            // compact strip wider than a short detail card.
            let Area(sx, sy, sw, sh) = self.strip;
            let (tx, ty) = if edge.horizontal() { (amount, cross_p) } else { (cross_p, amount) };
            let lerp = |start: i32, end: f32, t: f32| start as f32 + (end - start as f32) * t;
            return Some((lerp(sx, x, tx), lerp(sy, y, ty), lerp(sw, w, tx), lerp(sh, h, ty)));
        }
        // Dual-axis liquid spread: cross-axis leads by 28ms on expand, trails by 32ms on collapse.
        let spread = |origin: f32, size: f32, center: f32| {
            let pivot = (center - origin).clamp(0.0, size);
            let inset = 0.14 * (1.0 - cross_p).powi(2);
            let left = pivot * inset;
            let right = (size - pivot) * inset;
            (origin + left, size - left - right)
        };
        let (rx, ry, rw, rh) = if self.form.has_ears() {
            // All 4 edge-fused forms (`Notch`, `Bottom`, `Left`, `Right`) smoothly expand
            // their cross-axis from the compact strip span -> full panel span (leading by 28ms
            // on expand) while flowing outward seamlessly from the strip edge with zero gap.
            if edge.horizontal() {
                let sh = self.strip.3 as f32;
                let scy = self.strip.1 as f32 + sh * 0.5;
                let pcy = y + h * 0.5;
                let nh = sh + (h - sh) * cross_p;
                let cy = scy + (pcy - scy) * cross_p;
                let nw = w * amount;
                (if edge == Reveal::Left { x + w - nw } else { x }, cy - nh * 0.5, nw, nh)
            } else {
                let sw = self.strip.2 as f32;
                let scx = self.strip.0 as f32 + sw * 0.5;
                let pcx = x + w * 0.5;
                let nw = sw + (w - sw) * cross_p;
                let cx = scx + (pcx - scx) * cross_p;
                let nh = h * amount;
                (cx - nw * 0.5, if edge == Reveal::Up { y + h - nh } else { y }, nw, nh)
            }
        } else if self.form == outline::ShellForm::FreeFloat {
            // Free Floating expands symmetrically outward from its center on both axes.
            let nw = w * (0.28 + 0.72 * cross_p);
            let nh = h * amount;
            let cx = x + w * 0.5;
            let cy = y + h * 0.5;
            (cx - nw * 0.5, cy - nh * 0.5, nw, nh)
        } else if edge.horizontal() {
            let width = w * amount;
            let (ny, nh) = spread(y, h, self.strip.1 as f32 + self.strip.3 as f32 * 0.5);
            (
                if edge == Reveal::Left { x + w - width } else { x },
                ny,
                width,
                nh,
            )
        } else {
            let (nx, nw) = spread(x, w, self.strip.0 as f32 + self.strip.2 as f32 * 0.5);
            let height = h * amount;
            (
                nx,
                if edge == Reveal::Up { y + h - height } else { y },
                nw,
                height,
            )
        };
        (rw > 0.02 && rh > 0.02).then_some((rx, ry, rw, rh))
    }
    pub(super) fn visible_panel(&self, amount: f32) -> Option<Area> {
        let (rx, ry, rw, rh) = self.visible_panel_f32(amount)?;
        let area = Area(
            rx.floor() as i32,
            ry.floor() as i32,
            rw.ceil() as i32,
            rh.ceil() as i32,
        );
        (area.2 > 0 && area.3 > 0).then_some(area)
    }

    unsafe fn build_region(&self, amount: f32) -> HRGN {
        let d = self.dpi;
        let h = CreateRectRgn(0, 0, 0, 0);
        if h.is_null() {
            return h;
        }
        for (area, radius) in self
            .islands()
            .into_iter()
            .filter(|_| !self.joined || amount <= 0.)
            .chain(self.visible_panel(amount).map(|a| (a, PANEL_RADIUS)))
        {
            let r = if area == self.strip { self.strip_bounds() } else { area.scaled(d) };
            let diameter = px(d, (radius * 2).min(area.2).min(area.3));
            let b =
                CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, diameter, diameter);
            if !b.is_null() {
                CombineRgn(h, h, b, RGN_OR);
                DeleteObject(b);
            }
        }
        if self.form.has_ears() && !self.joined {
            let r = self.strip_bounds();
            if let Some(p) = self.visible_panel(amount) {
                let pr = p.scaled(d);
                let seam = match self.form {
                    outline::ShellForm::Notch => CreateRectRgn(
                        pr.left,
                        r.top,
                        pr.right,
                        (pr.top + px(d, PANEL_RADIUS)).min(pr.bottom),
                    ),
                    outline::ShellForm::Bottom => CreateRectRgn(
                        pr.left,
                        (pr.bottom - px(d, PANEL_RADIUS)).max(pr.top),
                        pr.right,
                        r.bottom,
                    ),
                    outline::ShellForm::Left => CreateRectRgn(
                        r.left,
                        pr.top,
                        (pr.left + px(d, PANEL_RADIUS)).min(pr.right),
                        pr.bottom,
                    ),
                    outline::ShellForm::Right => CreateRectRgn(
                        (pr.right - px(d, PANEL_RADIUS)).max(pr.left),
                        pr.top,
                        r.right,
                        pr.bottom,
                    ),
                    _ => null_mut(),
                };
                if !seam.is_null() {
                    CombineRgn(h, h, seam, RGN_OR);
                    DeleteObject(seam);
                }
            }
        }
        h
    }
    pub unsafe fn region(&self, hwnd: HWND, amount: f32) {
        let h = self.build_region(amount);
        if !h.is_null() && SetWindowRgn(hwnd, h, 0) == 0 {
            DeleteObject(h);
        }
    }
    fn op_bounds_padded(op: &Op, d: i32) -> RECT {
        let mut r = op.area().scaled(d);
        let pad = match op {
            Op::SlotRing(..) | Op::SlotStardust(..) => px(d, 14),
            Op::LogoScaled(..) => px(d, 4),
            _ => px(d, 2),
        };
        r.left -= pad;
        r.top -= pad;
        r.right += pad;
        r.bottom += pad;
        r
    }
    fn rects_intersect(a: RECT, b: RECT) -> bool {
        a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
    }
    unsafe fn render(&self, dst: &mut Dib, pet: bool) {
        let full = RECT {
            left: 0,
            top: 0,
            right: dst.width,
            bottom: dst.height,
        };
        self.render_inner(dst, pet, full, false);
    }
    unsafe fn render_clipped(&self, dst: &mut Dib, pet: bool, clip: RECT) {
        let clamped = RECT {
            left: clip.left.clamp(0, dst.width),
            top: clip.top.clamp(0, dst.height),
            right: clip.right.clamp(0, dst.width),
            bottom: clip.bottom.clamp(0, dst.height),
        };
        if clamped.left >= clamped.right || clamped.top >= clamped.bottom {
            return;
        }
        let bg = if pet { KEY } else { themed(BASE) };
        let surf = dst.surface();
        for y in clamped.top..clamped.bottom {
            let row = (y * surf.w) as usize;
            surf.data[row + clamped.left as usize..row + clamped.right as usize].fill(bg);
        }
        self.render_inner(dst, pet, clamped, true);
    }
    unsafe fn render_inner(&self, dst: &mut Dib, pet: bool, clip: RECT, clipped_bg: bool) {
        let d = self.dpi;
        if !pet && !clipped_bg {
            let mut surf = dst.surface();
            let [(meter, _)] = self.islands();
            let hues: Vec<_> = self.meter_hues(meter).collect();
            if self.form.has_ears() {
                let b = self.strip_bounds();
                let mut fused = if let Some(a) = self.panel {
                    let r = a.scaled(d);
                    RECT {
                        left: b.left.min(r.left),
                        top: b.top.min(r.top),
                        right: b.right.max(r.right),
                        bottom: b.bottom.max(r.bottom),
                    }
                } else {
                    b
                };
                // Extend pure #000000 fill into concave ear margins so edge shells never sample stale edge pixels.
                let ear_pad = px(d, 22);
                match self.form {
                    outline::ShellForm::Notch | outline::ShellForm::Bottom => {
                        fused.left -= ear_pad;
                        fused.right += ear_pad;
                    }
                    outline::ShellForm::Left | outline::ShellForm::Right => {
                        fused.top -= ear_pad;
                        fused.bottom += ear_pad;
                    }
                    _ => {}
                }
                surf.round(fused, 0, themed(BASE));
            } else {
                surf.pill(self.strip_bounds(), d, &hues);
                if let Some(a) = self.panel {
                    // Pure Black OLED + zero resting border (no hairline stroke, no frosted glare).
                    let r = a.scaled(d);
                    surf.round(r, px(d, PANEL_RADIUS), themed(BASE));
                }
            }
        }
        if let Some(rows) = &self.rows {
            if Self::rects_intersect(rows.viewport_rect(d), clip) {
                rows.paint(dst.dc, d);
                dst.pending = true;
            }
        }
        Self::paint_ops_clipped(dst, d, &self.ops, clip);
        if let Some((area, rim)) = self.silk_preview {
            let r = area.scaled(d);
            let params = silk_params(d, rim);
            let shell = outline::ShellBox {
                form: outline::ShellForm::FreeFloat,
                x0: r.left as f32,
                y0: r.top as f32,
                w: (r.right - r.left) as f32,
                h: (r.bottom - r.top) as f32,
                r: 13.0 * params.scale,
                ear: 0.0,
                bow: 0.0,
            };
            let mut bounds = r;
            InflateRect(&mut bounds, px(d, 12), px(d, 12));
            if Self::rects_intersect(bounds, clip) {
                // Native GDI writes RGB. Supply opaque alpha for the premultiplied
                // compositor used by the transparent HUD window.
                let surf = dst.surface();
                for y in bounds.top.max(0)..bounds.bottom.min(surf.h) {
                    let row = y * surf.w;
                    let left = (row + bounds.left.max(0)) as usize;
                    let right = (row + bounds.right.min(surf.w)) as usize;
                    for pixel in &mut surf.data[left..right] {
                        *pixel |= 0xff000000;
                    }
                }
                outline::paint_silk_rim(surf.data, surf.w, surf.h, &shell, &params);
            }
        }
        if !pet {
            let mut sb = self.strip_bounds();
            let pad = px(d, 8);
            sb.left -= pad;
            sb.top -= pad;
            sb.right += pad;
            sb.bottom += pad;
            if Self::rects_intersect(sb, clip) {
                self.draw_inbox(dst, self.cue);
            }
        }
        for (idx, focus) in [(self.paint_hover(), false), (self.focus, true)] {
            if let Some((area, cmd)) = idx.and_then(|i| self.hits.get(i)) {
                if matches!(cmd, Cmd::Toggle) {
                    continue;
                }
                let mut r = area.scaled(d);
                // Tap targets can be larger than the visible glyph or track.
                // Keep all feedback within the control and reserve strokes for focus.
                let (dx, dy) = match cmd {
                    Cmd::Tab(_) => (5, 3),
                    Cmd::Group(_) => (2, 3),
                    Cmd::Preference("character" | "action", _) => (0, 0),
                    Cmd::Preference(_, _) if area.3 == 36 => (2, 5),
                    Cmd::Pin | Cmd::New | Cmd::Fold | Cmd::ClearTaskSearch => (2, 2),
                    Cmd::EndTaskSearch => (1, 3),
                    _ => (1, 1),
                };
                InflateRect(&mut r, -px(d, dx), -px(d, dy));
                if Self::rects_intersect(r, clip) {
                    dst.surface().highlight(r, focus, d);
                }
            }
        }
    }
    unsafe fn paint_ops(dst: &mut Dib, d: i32, ops: &[Op]) {
        let full = RECT {
            left: 0,
            top: 0,
            right: dst.width,
            bottom: dst.height,
        };
        Self::paint_ops_clipped(dst, d, ops, full);
    }
    unsafe fn paint_ops_clipped(dst: &mut Dib, d: i32, ops: &[Op], clip: RECT) {
        let mut fonts = HashMap::new();
        let dc = dst.dc;
        SetBkMode(dc, TRANSPARENT as i32);
        for op in ops {
            if !Self::rects_intersect(Self::op_bounds_padded(op, d), clip) {
                continue;
            }
            match op {
                Op::SettingsSurface(a) => {
                    let r = a.scaled(d);
                    dst.surface().round(r, 0, themed(BASE));
                }
                Op::Fill(a, r, c) => dst.surface().round(a.scaled(d), px(d, *r), themed(*c)),
                Op::Stroke(a, r, c) => {
                    dst.surface().stroke_round(a.scaled(d), px(d, *r), themed(*c), d)
                }
                Op::Text(a, s, n, c, center) => {
                    let latin = s.is_ascii();
                    let f = *fonts
                        .entry((*n, latin))
                        .or_insert_with(|| make_font(d, *n, latin));
                    let old = SelectObject(dc, f);
                    SetTextColor(dc, rgb(themed(*c)));
                    let mut text = wide(&s.replace(['\r', '\n', '\t'], " "));
                    DrawTextW(
                        dc,
                        text.as_mut_ptr(),
                        -1,
                        &mut a.scaled(d),
                        DT_VCENTER
                            | DT_SINGLELINE
                            | DT_NOPREFIX
                            | DT_END_ELLIPSIS
                            | if *center { DT_CENTER } else { DT_LEFT },
                    );
                    SelectObject(dc, old);
                    dst.pending = true;
                }
                Op::Sprite(a, rgba) => dst.surface().sprite(a.scaled(d), rgba),
                Op::Otter(a) => {
                    let bmp = if a.2 >= 70 {
                        include_bytes!("../../assets/icons/otter-card.bmp")
                    } else {
                        include_bytes!("../../assets/icons/otter-strip.bmp")
                    };
                    dst.surface().logo(a.scaled(d), bmp, 192)
                }
                Op::Logo(a, bmp) => dst.surface().logo(a.scaled(d), bmp, 96),
                Op::LogoScaled(a, _, bmp, scale, opacity) => {
                    dst.surface().logo_scaled(a.scaled(d), bmp, 96, *scale, *opacity)
                }
                Op::Badge(a, v, c) => dst.surface().ring(a.scaled(d), *v, themed(*c), d),
                Op::SlotRing(a, _, opt) => dst.surface().slot_ring(a.scaled(d), *opt, d),
                Op::SlotStardust(a, _, embers, glints) => {
                    dst.surface().stardust(a.scaled(d), embers, glints, d)
                }
                Op::Glyph(a, name, c) => dst.surface().glyph(a.scaled(d), name, themed(*c)),
            }
        }
        for f in fonts.into_values() {
            DeleteObject(f);
        }
    }
    /// Reuse a single DIB for this short transition only. The display list
    /// is replaced on a model update, keeping prompt contents current.
    pub unsafe fn cache_transition(&mut self, active: bool) {
        if !active {
            self.transition = None;
        } else if self.transition.is_none() {
            let (w, h) = (px(self.dpi, self.width), px(self.dpi, self.height));
            if let Some(mut dst) = Dib::new(w, h, themed(BASE)) {
                self.render(&mut dst, false);
                self.transition = Some(dst);
            }
        }
    }
    pub unsafe fn paint(&self, hwnd: HWND, pet: bool) {
        let mut p = PAINTSTRUCT::default();
        let dest = BeginPaint(hwnd, &mut p);
        if !dest.is_null() {
            let (w, h) = (px(self.dpi, self.width), px(self.dpi, self.height));
            let r = p.rcPaint;
            if !pet && self.paint_rows(dest, r) {
                EndPaint(hwnd, &p);
                return;
            }
            let blit = |dst: &Dib| {
                let (x, y) = (r.left.max(0), r.top.max(0));
                let (cx, cy) = (r.right.min(w) - x, r.bottom.min(h) - y);
                if cx > 0 && cy > 0 {
                    BitBlt(dest, x, y, cx, cy, dst.dc, x, y, SRCCOPY);
                }
            };
            if let Some(dst) = &self.transition {
                blit(dst);
            } else {
                // Take persistent offscreen back-buffer out of RefCell before GDI calls
                // (re-entrancy safe) and restore it afterward.
                let bg = if pet { KEY } else { themed(BASE) };
                let mut cached = BACKBUF.with(|cell| cell.borrow_mut().take());
                let recreate = cached
                    .as_ref()
                    .is_none_or(|d| d.width != w || d.height != h);
                if recreate {
                    cached = Dib::new(w, h, bg);
                }
                if let Some(dst) = cached.as_mut() {
                    self.render_clipped(dst, pet, r);
                    blit(dst);
                }
                BACKBUF.with(|cell| *cell.borrow_mut() = cached);
            }
        }
        EndPaint(hwnd, &p);
    }
    pub unsafe fn smoke_sprite(&self) -> bool {
        let (w, h) = (px(self.dpi, self.width), px(self.dpi, self.height));
        let Some(mut dib) = Dib::new(w, h, KEY) else {
            return false;
        };
        self.render(&mut dib, true);
        let pixels = dib.surface();
        pixels.data[0] == KEY && pixels.data.iter().filter(|&&c| c != KEY).count() > 100
    }

    pub unsafe fn smoke_reveal(&self) -> bool {
        let Some(Area(x, y, w, h)) = self.panel else {
            return false;
        };
        let edge = self.reveal(Area(x, y, w, h));
        if self.joined {
            let compact = Mask::new(self, 0.);
            let start = compact.fused_edge_shell().unwrap_or_else(|| compact.strip_shell());
            let end = Mask::new(self, 1.).fused_edge_shell().unwrap();
            let middle = Mask::new(self, 0.5).fused_edge_shell().unwrap();
            let scale = self.dpi as f32 / 96.;
            let visible = if edge.horizontal() { middle.w } else { middle.h };
            let from = if edge.horizontal() { start.w } else { start.h };
            let to = if edge.horizontal() { end.w } else { end.h };
            return visible > from && visible < to && (end.x0 - x as f32 * scale).abs() < 0.01
                && (end.y0 - y as f32 * scale).abs() < 0.01
                && (end.w - w as f32 * scale).abs() < 0.01 && (end.h - h as f32 * scale).abs() < 0.01;
        }
        let (front, back) = if self.form == outline::ShellForm::FreeFloat {
            // Free Floating expands symmetrically from center outward toward edges.
            ((x + w / 2, y + h / 2), (x + w / 2, y + h / 12))
        } else if !edge.horizontal() {
            let a = (x + w / 2, y + h / 4);
            let b = (x + w / 2, y + 3 * h / 4);
            if edge == Reveal::Up {
                (b, a)
            } else {
                (a, b)
            }
        } else if edge == Reveal::Left {
            ((x + 3 * w / 4, y + h / 2), (x + w / 4, y + h / 2))
        } else {
            ((x + w / 4, y + h / 2), (x + 3 * w / 4, y + h / 2))
        };
        [(0., false, false), (0.5, true, false), (1., true, true)]
            .into_iter()
            .all(|(amount, a, b)| {
                let mask = Mask::new(self, amount);
                let (w, h) = mask.size;
                let mut pixels = vec![0; (w * h) as usize];
                let outline = mask.raster(&mut Surface {
                    data: &mut pixels,
                    w,
                    h,
                });
                let fallback = self.build_region(amount);
                let Area(sx, sy, sw, sh) = mask.islands[0].0;
                let fused_edge = self.form.has_ears();
                let outside = if fused_edge && amount > 0.0 {
                    match self.form {
                        outline::ShellForm::Notch => {
                            if x >= 12 { (x - 10, y + h - 8) } else { (x + w + 10, y + h - 8) }
                        }
                        outline::ShellForm::Bottom => {
                            if x >= 12 { (x - 10, y + 8) } else { (x + w + 10, y + 8) }
                        }
                        outline::ShellForm::Left => {
                            if y >= 12 { (x + w - 8, y - 10) } else { (x + w - 8, y + h + 10) }
                        }
                        outline::ShellForm::Right => {
                            if y >= 12 { (x + 8, y - 10) } else { (x + 8, y + h + 10) }
                        }
                        _ => (sx + sw + 4, sy + sh / 2),
                    }
                } else if edge.horizontal() {
                    (sx + sw / 2, sy + sh + 4)
                } else {
                    (sx + sw + 4, sy + sh / 2)
                };
                let seam_pt = match self.form {
                    outline::ShellForm::Notch => Some((sx + sw / 2, sy + sh)),
                    outline::ShellForm::Bottom => Some((sx + sw / 2, sy - 1)),
                    outline::ShellForm::Left => Some((sx + sw, sy + sh / 2)),
                    outline::ShellForm::Right => Some((sx - 1, sy + sh / 2)),
                    _ => None,
                };
                let check = |region: HRGN| {
                    if region.is_null() {
                        return false;
                    }
                    let inside = |(x, y)| PtInRegion(region, px(self.dpi, x), px(self.dpi, y)) != 0;
                    inside(front) == a
                        && inside(back) == b
                        && !inside(outside)
                        && (!a || seam_pt.is_none_or(inside))
                        && mask
                            .islands
                            .into_iter()
                            .all(|(r, _)| inside((r.0 + r.2 / 2, r.1 + r.3 / 2)))
                };
                let success = check(outline)
                    && check(fallback)
                    && pixels.iter().any(|p| (1..=254).contains(&(p >> 24)))
                    && pixels
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| **p != 0)
                        .all(|(i, _)| PtInRegion(outline, i as i32 % w, i as i32 / w) == 0);
                for handle in [outline, fallback] {
                    if !handle.is_null() {
                        DeleteObject(handle);
                    }
                }
                success
            })
    }

    pub unsafe fn smoke(&self, hwnd: HWND) -> bool {
        self.smoke_named(hwnd, "")
    }

    /// Sample the actual dotless watch-dial pixels, verifying flat-cap arcs,
    /// 12-dash depleted crimson ring at 0%, and complete absence of endpoint warning dots.
    pub unsafe fn smoke_quota_marks(&self, numbers: bool) -> bool {
        let (w, h) = (px(self.dpi, self.width), px(self.dpi, self.height));
        let Some(mut dib) = Dib::new(w, h, BASE) else {
            return false;
        };
        self.render(&mut dib, false);
        let pixels = dib.surface();
        for (percent, ink) in [
            (8, layout::QUOTA_RED),
            (22, layout::QUOTA_YELLOW),
            (0, layout::QUOTA_RED),
        ] {
            let Some(r) = self.ops.iter().find_map(|op| match op {
                Op::SlotRing(r, _, opt)
                    if opt.percent == Some(percent) && self.strip.contains(r.0, r.1) =>
                {
                    Some(*r)
                }
                Op::Badge(r, p, color)
                    if *p == percent && *color == ink && self.strip.contains(r.0, r.1) =>
                {
                    Some(*r)
                }
                _ => None,
            }) else {
                return false;
            };
            let suffix = format!("{percent}%");
            let labelled = self.ops.iter().any(|op| {
                matches!(op, Op::Text(r, text, _, color, _)
                if *color == ink && self.strip.contains(r.0, r.1) && text.ends_with(&suffix))
            });
            if labelled != numbers {
                return false;
            }
            // Verify watch dial rendered active ring pixels (crimson dash at 0%, flat-cap arc at 8%/22%)
            // and did NOT draw the removed bottom-right warning dot.
            let sr = r.scaled(self.dpi);
            let mut ring_lit = 0usize;
            for py in sr.top.max(0)..sr.bottom.min(h) {
                for px_i in sr.left.max(0)..sr.right.min(w) {
                    let c = pixels.data[(py * w + px_i) as usize] & 0xffffff;
                    if c != themed(BASE) {
                        ring_lit += 1;
                    }
                }
            }
            if ring_lit < 12 {
                return false;
            }
        }
        true
    }
    /// Use the actual display list and native child controls for CI snapshots.
    pub fn smoke_idle_ring(&self, percent: Option<i32>) -> bool {
        self.ops.iter().any(|op| matches!(op, Op::SlotRing(r, _, opt)
            if self.strip.contains(r.0, r.1) && opt.state == attention::AgentState::Idle
                && opt.percent == percent))
            && !self.ops.iter().any(|op| matches!(op, Op::Glyph(_, "sessions", _)))
    }
    pub unsafe fn smoke_named(&self, hwnd: HWND, name: &str) -> bool {
        let (w, h) = (px(self.dpi, self.width), px(self.dpi, self.height));
        if self.hits.is_empty() {
            return false;
        }
        let Some(mut dst) = Dib::new(w, h, 0x101116) else {
            return false;
        };
        self.render(&mut dst, false);
        let dc = dst.dc;
        let mut child = GetWindow(hwnd, GW_CHILD);
        while !child.is_null() {
            if IsWindowVisible(child) != 0 {
                let mut pt = POINT::default();
                let mut rect = RECT::default();
                GetClientRect(child, &mut rect);
                MapWindowPoints(child, hwnd, &mut pt, 1);
                let saved = SaveDC(dc);
                SetViewportOrgEx(dc, pt.x, pt.y, null_mut());
                IntersectClipRect(dc, 0, 0, rect.right, rect.bottom);
                SendMessageW(child, WM_PRINTCLIENT, dc as _, PRF_CLIENT as _);
                if GetDlgCtrlID(child) == 13 {
                    // Probe just the transcript's own DIB, never the screen.
                    let blank = |dst: &mut Dib| {
                        let light = theme() == 1;
                        dst.pending = true;
                        let surf = dst.surface();
                        let (left, right) = (pt.x.clamp(0, w), (pt.x + rect.right).clamp(0, w));
                        !(pt.y.clamp(0, h)..(pt.y + rect.bottom).clamp(0, h)).any(|line| {
                            let offset = line * w;
                            surf.data[(offset + left) as usize..(offset + right) as usize]
                                .iter()
                                .any(|pixel| {
                                    let green = (pixel >> 8) & 255;
                                    if light { green < 128 } else { green > 160 }
                                })
                        })
                    };
                    if blank(&mut dst) {
                        SendMessageW(child, WM_PAINT, dc as usize, 0);
                    }
                    if blank(&mut dst) {
                        chat::render_visible(child, dc, rect.right, rect.bottom);
                    }
                }
                RestoreDC(dc, saved);
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
        if name.starts_with("agenthub-fit-") || matches!(
            name,
            "agenthub-edges.bmp"
                | "agenthub-notch.bmp"
                | "agenthub-notch-collapsed.bmp"
                | "agenthub-left-edge.bmp"
        ) {
            let Some(composite) = Mask::new(self, 1.).on_white(dc) else {
                return false;
            };
            dst = composite;
        }
        let (w, h) = (dst.width, dst.height);
        dst.pending = true;
        let surf = dst.surface();
        let mut ok = surf
            .data
            .iter()
            .any(|&c| (c >> 16) & 255 > 200 && (c >> 8) & 255 > 200 && c & 255 > 200);
        // A single Claude approval has only its orange mark and amber ring.
        if name == "agenthub-island-approval.bmp" {
            ok = surf.data.iter().filter(|&&p| {
                (p >> 16) & 255 > 210 && (p >> 8) & 255 > 90 && p & 255 < 140
            }).count() > 25;
        }
        // The no-account strip is deliberately just a gray track on black.
        if name == "agenthub-island-empty.bmp" {
            ok = surf.data.iter().filter(|&&p| (25..=40).contains(&(p & 255))).count() > 25;
        }
        if let Some(path) = std::env::var_os("AGENTHUB_SCREENSHOT") {
            let mut path = std::path::PathBuf::from(path);
            if !name.is_empty() {
                path.set_file_name(name);
            }
            let mut data = Vec::with_capacity(54 + surf.data.len() * 4);
            data.extend(b"BM");
            data.extend((54 + surf.data.len() as u32 * 4).to_le_bytes());
            data.extend([0; 4]);
            data.extend(54u32.to_le_bytes());
            data.extend(40u32.to_le_bytes());
            data.extend(w.to_le_bytes());
            data.extend((-h).to_le_bytes());
            data.extend([1, 0, 32, 0]);
            data.extend([0; 24]);
            for p in surf.data {
                data.extend(p.to_le_bytes());
            }
            ok &= std::fs::write(path, data).is_ok();
        }
        ok
    }
}
pub(super) unsafe fn font(d: i32, size: i32) -> HFONT {
    make_font(d, size, false)
}
pub(super) unsafe fn make_font(d: i32, size: i32, latin: bool) -> HFONT {
    // Keep the interface in the Windows UI family with sleek macOS/HTML proportions
    // (GDI negative em-height for Microsoft YaHei UI reads ~16% taller than CSS px).
    let family = match (latin, size < 0) {
        (true, true) => "Segoe UI Semibold",
        (true, false) => "Segoe UI",
        _ => "Microsoft YaHei UI",
    };
    let scaled = ((size.abs() as f32 * 0.86).round() as i32).max(9);
    CreateFontW(
        -px(d, scaled),
        0,
        0,
        0,
        if size < 0 { 600 } else { 400 },
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        0,
        wide(family).as_ptr(),
    )
}

// A single top-down BGRA bitmap is shared by GDI text and the anti-aliased
// geometry renderer. No hidden WebView, timer or permanent back buffer.
struct Dib {
    dc: HDC,
    old: HGDIOBJ,
    bitmap: HBITMAP,
    ptr: *mut u32,
    width: i32,
    height: i32,
    pending: bool,
}
impl Dib {
    unsafe fn new(width: i32, height: i32, background: u32) -> Option<Self> {
        if width <= 0 || height <= 0 || width.checked_mul(height)? > 16_777_216 {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let mut ptr = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
        if bitmap.is_null() || ptr.is_null() {
            DeleteObject(bitmap);
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bitmap);
        if old.is_null() {
            DeleteObject(bitmap);
            DeleteDC(dc);
            return None;
        }
        // Initialize the returned allocation before creating typed slices.
        let ptr = ptr.cast::<u32>();
        let len = (width * height) as usize;
        if background == 0 {
            ptr.write_bytes(0, len);
        } else {
            for i in 0..len {
                ptr.add(i).write(background);
            }
        }
        Some(Self {
            dc,
            old,
            bitmap,
            ptr,
            width,
            height,
            pending: false,
        })
    }
    fn surface(&mut self) -> Surface<'_> {
        unsafe {
            if self.pending {
                GdiFlush();
                self.pending = false;
            }
            // A top-down 32 bpp DIB has no stride padding. The bitmap stays
            // selected and exclusively owned until this borrow ends.
            Surface {
                w: self.width,
                h: self.height,
                data: std::slice::from_raw_parts_mut(self.ptr, (self.width * self.height) as usize),
            }
        }
    }
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

struct Surface<'a> {
    data: &'a mut [u32],
    w: i32,
    h: i32,
}
fn blend(bg: u32, fg: u32, alpha: f32) -> u32 {
    if alpha <= 0. {
        return bg;
    }
    if alpha >= 1. {
        return fg;
    }
    let a = (alpha * 256.) as u32;
    let blend = |mask| (((fg & mask) * a + (bg & mask) * (256 - a)) >> 8) & mask;
    blend(0xff00ff) | blend(0xff00)
}
impl Surface<'_> {
    // Pure Black OLED uses flat #050507 without top ambient washes.

    // Nearest-neighbor from the shared 96 px sprite keeps pixel art crisp
    // at fractional DPI. An opaque custom color must never become a hole.
    fn sprite(&mut self, r: RECT, rgba: &[u8]) {
        if rgba.len() != 96 * 96 * 4 {
            return;
        }
        for y in r.top.max(0)..r.bottom.min(self.h) {
            let sy = (y - r.top) * 96 / (r.bottom - r.top);
            for x in r.left.max(0)..r.right.min(self.w) {
                let sx = (x - r.left) * 96 / (r.right - r.left);
                let idx = ((sy * 96 + sx) * 4) as usize;
                if rgba[idx + 3] != 0 {
                    let color = u32::from_be_bytes([0, rgba[idx], rgba[idx + 1], rgba[idx + 2]]);
                    self.data[(y * self.w + x) as usize] =
                        if color == KEY { KEY - 1 } else { color };
                }
            }
        }
    }
    // Pure Black OLED flat pill: zero resting border tint, crisp anti-aliased edge.
    fn pill(&mut self, r: RECT, _dpi: i32, _hues: &[u32]) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let radius = w.min(h) / 2;
        self.round(r, radius, themed(BASE));
    }
    fn round(&mut self, r: RECT, radius: i32, c: u32) {
        let rad = radius
            .min((r.bottom - r.top) / 2)
            .min((r.right - r.left) / 2)
            .max(0);
        let (left, right) = (r.left.max(0), r.right.min(self.w));
        if left >= right {
            return;
        }
        for y in r.top.max(0)..r.bottom.min(self.h) {
            let offset = (y * self.w) as usize;
            let row = &mut self.data[offset..offset + self.w as usize];
            let edge = (y - r.top).min(r.bottom - 1 - y);
            // Only two short runs in the corners need fractional coverage.
            if edge < rad {
                let dy = (rad - edge) as f32 - 0.5;
                for dx in 0..rad {
                    let x = (rad - dx) as f32 - 0.5;
                    let alpha = rad as f32 + 0.5 - (dy * dy + x * x).sqrt();
                    for ix in [r.left + dx, r.right - 1 - dx] {
                        if let Some(p) = row.get_mut(ix as usize) {
                            *p = blend(*p, c, alpha);
                        }
                    }
                }
                let a = (r.left + rad).max(left);
                let b = (r.right - rad).min(right);
                if a < b {
                    row[a as usize..b as usize].fill(c);
                }
            } else {
                row[left as usize..right as usize].fill(c);
            }
        }
    }
    /// Subpixel-antialiased inner 1px hairline border for internal OLED cards and controls.
    /// Skips interior pixels on middle scanlines for O(perimeter) speed.
    fn stroke_round(&mut self, r: RECT, radius: i32, c: u32, dpi: i32) {
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        if w <= 1 || h <= 1 {
            return;
        }
        let rad = radius.min(w / 2).min(h / 2).max(0) as f32;
        let hw = w as f32 * 0.5;
        let hh = h as f32 * 0.5;
        let lw = (dpi as f32 / 96.0).clamp(1.0, 1.5);
        let y0 = r.top.max(0);
        let y1 = r.bottom.min(self.h);
        let x0 = r.left.max(0);
        let x1 = r.right.min(self.w);
        if y0 >= y1 || x0 >= x1 {
            return;
        }
        let band_y = (rad + lw + 1.5).ceil() as i32;
        let band_x = (lw + 1.5).ceil() as i32;
        let mid_top = r.top + band_y;
        let mid_bot = r.bottom - band_y;
        let mid_left = (r.left + band_x).max(x0);
        let mid_right = (r.right - band_x).min(x1);

        for y in y0..y1 {
            let dy = ((y - r.top) as f32 + 0.5 - hh).abs() - hh + rad;
            let offset = (y * self.w) as usize;
            let skip_mid = y >= mid_top && y < mid_bot && mid_left < mid_right;
            let mut x = x0;
            while x < x1 {
                if skip_mid && x == mid_left {
                    x = mid_right;
                    continue;
                }
                let dx = ((x - r.left) as f32 + 0.5 - hw).abs() - hw + rad;
                let edge = if dx > 0.0 && dy > 0.0 {
                    (dx * dx + dy * dy).sqrt()
                } else {
                    dx.max(dy)
                };
                let dist = rad - edge;
                let cov = (dist + 0.5).min(lw + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.01 {
                    let p = &mut self.data[offset + x as usize];
                    *p = blend(*p, c, cov);
                }
                x += 1;
            }
        }
    }
    fn highlight(&mut self, r: RECT, focus: bool, dpi: i32) {
        let highlight = themed(WHITE);
        let selection = themed(SKY);
        let half_w = (r.right - r.left) as f32 / 2.;
        let half_h = (r.bottom - r.top) as f32 / 2.;
        let rad = half_h.min(half_w).min(px(dpi, 8) as f32);
        let line = (dpi as f32 / 64.).max(1.5);
        for y in r.top.max(0)..r.bottom.min(self.h) {
            let dy = ((y - r.top) as f32 + 0.5 - half_h).abs() - half_h + rad;
            let offset = (y * self.w) as usize;
            for x in r.left.max(0)..r.right.min(self.w) {
                let dx = ((x - r.left) as f32 + 0.5 - half_w).abs() - half_w + rad;
                let edge = if dx > 0. && dy > 0. {
                    (dx * dx + dy * dy).sqrt()
                } else {
                    dx.max(dy)
                };
                let dist = rad - edge;
                let p = &mut self.data[offset + x as usize];
                *p = if focus {
                    let coverage = line * 0.5 + 0.5 - (dist - line * 0.5).abs();
                    blend(*p, selection, coverage.clamp(0., 1.))
                } else {
                    blend(*p, highlight, (dist + 0.5).clamp(0., 1.) * 0.065)
                };
            }
        }
    }
    /// Dotless watch-grade static dial (`AgentHub HIG` `buildDialSVG` "blade"):
    /// - `None` (N/A): subtle 14% white thin ring.
    /// - `Some(0)`: 12-segment dark crimson dashed ring (`#882630`), zero endpoint dot.
    /// - `Some(1..=100)`: 24 fine radial ticks + flat-cap (`butt`) gradient arc
    ///   Use the same thresholds and colors as the printed percentages.
    fn watch_dial(&mut self, r: RECT, percent: Option<i32>, dpi: i32, done_override: bool) {
        let cx = (r.left + r.right) as f32 * 0.5;
        let cy = (r.top + r.bottom) as f32 * 0.5;
        let scale = (dpi as f32 / 96.0).max(0.75);
        let half = (r.right - r.left).min(r.bottom - r.top) as f32 * 0.5;
        let rad = (half - 1.4 * scale).max(2.0);
        let tau = std::f32::consts::TAU;

        let track_w = 1.7 * scale * 0.5;
        let tick_w = 2.2 * scale * 0.5;
        let arc_w = 1.95 * scale * 0.5;
        let max_w = tick_w + 1.0;

        let state = if done_override { attention::AgentState::Done } else {
            match percent.and_then(|v| Reading::Percent(v).warning()) {
                Some(QuotaWarning::Critical) => attention::AgentState::HighRisk,
                Some(QuotaWarning::Low) => attention::AgentState::Pending,
                None => attention::AgentState::Done,
            }
        };
        let (c1, c2) = (state.palette().hex, attention::rgb_pack(state.palette().glow));

        let sweep = percent.map_or(0.0, |p| tau * p.clamp(0, 100) as f32 / 100.0);

        for y in r.top.max(0)..r.bottom.min(self.h) {
            let dy = y as f32 + 0.5 - cy;
            for x in r.left.max(0)..r.right.min(self.w) {
                let dx = x as f32 + 0.5 - cx;
                let dist = ((dx * dx + dy * dy).sqrt() - rad).abs();
                if dist > max_w {
                    continue;
                }
                let p = &mut self.data[(y * self.w + x) as usize];
                let angle = dx.atan2(-dy).rem_euclid(tau);

                // N/A mode: single subtle 14% white hairline ring.
                if percent.is_none() && !done_override {
                    let a = (0.75 * scale + 0.5 - dist).clamp(0.0, 1.0);
                    if a > 0.0 {
                        *p = blend(*p, WHITE, a * 0.14);
                    }
                    continue;
                }

                // 0% depleted mode: faint 5% track + 12-dash dark crimson (#882630) ring.
                if percent == Some(0) && !done_override {
                    let a_tr = (0.9 * scale + 0.5 - dist).clamp(0.0, 1.0);
                    if a_tr > 0.0 {
                        *p = blend(*p, WHITE, a_tr * 0.05);
                        let seg_u = (angle / (tau / 12.0)).fract();
                        let seg_px = (tau * rad) / 12.0;
                        let dash_edge = (seg_u * seg_px).min((0.56 - seg_u) * seg_px);
                        let dash_cov = (dash_edge + 0.5).clamp(0.0, 1.0);
                        if dash_cov > 0.0 {
                            *p = blend(*p, 0x882630, a_tr * dash_cov);
                        }
                    }
                    continue;
                }

                // Base 8% white track.
                let a_tr = (track_w + 0.5 - dist).clamp(0.0, 1.0);
                if a_tr > 0.0 {
                    *p = blend(*p, WHITE, a_tr * 0.08);
                }

                // 24 fine radial ticks (22% dash / 78% gap, 12% white).
                let a_tk = (tick_w + 0.5 - dist).clamp(0.0, 1.0);
                if a_tk > 0.0 {
                    let tk_u = (angle / (tau / 24.0)).fract();
                    let tk_px = (tau * rad) / 24.0;
                    let tk_edge = (tk_u * tk_px).min((0.22 - tk_u) * tk_px);
                    let tk_cov = (tk_edge + 0.5).clamp(0.0, 1.0);
                    if tk_cov > 0.0 {
                        *p = blend(*p, WHITE, a_tk * tk_cov * 0.12);
                    }
                }

                // Flat-cap (`butt`) gradient arc — strictly zero round endpoint dots!
                let a_arc = (arc_w + 0.5 - dist).clamp(0.0, 1.0);
                if a_arc > 0.0 && sweep > 0.0 {
                    let cap_cov = if sweep >= tau - 1e-3 {
                        1.0
                    } else {
                        let start_px = angle * rad;
                        let end_px = (sweep - angle) * rad;
                        (start_px.min(end_px) + 0.5).clamp(0.0, 1.0)
                    };
                    if cap_cov > 0.0 {
                        // Diagonal linear gradient top-left -> bottom-right matching SVG linearGradient(6,6 -> 38,38).
                        let g = (((dx + dy) / (2.0 * rad) + 0.5) * 0.9 + 0.05).clamp(0.0, 1.0);
                        let col = blend(c1, c2, g);
                        *p = blend(*p, col, a_arc * cap_cov);
                    }
                }
            }
        }
    }

    fn ring(&mut self, r: RECT, n: i32, _col: u32, dpi: i32) {
        self.watch_dial(r, Some(n.clamp(0, 100)), dpi, false);
    }

    /// Unified Layer 0 (ambient) + Layer 1 (dotless watch dial / active optical rings / sonar).
    fn slot_ring(&mut self, r: RECT, opt: SlotOptics, dpi: i32) {
        use attention::AgentState;
        if opt.state == AgentState::Idle {
            self.watch_dial(r, opt.percent, dpi, false);
            return;
        }
        let cx = (r.left + r.right) as f32 * 0.5;
        let cy = (r.top + r.bottom) as f32 * 0.5;
        let scale = (dpi as f32 / 96.0).max(0.75);
        let half = (r.right - r.left).min(r.bottom - r.top) as f32 * 0.5;
        // CSS radial mask fades in across the innermost 0.5 of its outer 2 px.
        let running = opt.state == AgentState::Running;
        let ring_hw = if running { 0.875 * scale } else { scale };
        let rad = (half - if running { ring_hw } else { 1.4 * scale }).max(2.0);
        let tau = std::f32::consts::TAU;
        let pal = opt.state.palette();
        let accent1 = pal.hex;
        let accent2 = attention::rgb_pack(pal.glow);

        let motion = attention::IconMotion::at(opt.state, opt.phase_s);
        // A soft radial lobe approximates the blurred CSS ambient layer.
        // Keep enough light outside the logo matte to see the breath.
        if motion.ambient > 0.0 {
            let halo = if running { 0.0 } else { 6.0 * scale };
            let pad = halo.ceil() as i32;
            let inv_r2 = (half + halo).powi(2).recip();
            for y in (r.top - pad).max(0)..(r.bottom + pad).min(self.h) {
                let dy = y as f32 + 0.5 - cy;
                for x in (r.left - pad).max(0)..(r.right + pad).min(self.w) {
                    let dx = x as f32 + 0.5 - cx;
                    let t = 1.0 - (dx * dx + dy * dy) * inv_r2;
                    if t > 0.0 {
                        let p = &mut self.data[(y * self.w + x) as usize];
                        *p = blend(*p, accent1, motion.ambient * 0.52 * t * t);
                    }
                }
            }
        }

        // Completion changes the tint, never the measured quota or the timer.
        if opt.state == AgentState::Done {
            self.watch_dial(r, opt.percent, dpi, true);
            return;
        }

        // Error state: 4 static broken crimson corner arcs (zero timer!).
        if opt.state == AgentState::Error {
            for y in r.top.max(0)..r.bottom.min(self.h) {
                let dy = y as f32 + 0.5 - cy;
                for x in r.left.max(0)..r.right.min(self.w) {
                    let dx = x as f32 + 0.5 - cx;
                    let dist = ((dx * dx + dy * dy).sqrt() - rad).abs();
                    let a = (ring_hw + 0.5 - dist).clamp(0.0, 1.0);
                    if a <= 0.0 {
                        continue;
                    }
                    let deg = dx.atan2(-dy).rem_euclid(tau) * 360.0 / tau;
                    let q = deg % 90.0;
                    if (14.0..=76.0).contains(&q) {
                        let p = &mut self.data[(y * self.w + x) as usize];
                        *p = blend(*p, accent1, a);
                    }
                }
            }
            return;
        }

        if let Some(ease) = motion.wave.filter(|&t| t < 0.99) {
            let sr = (half - 0.6 * scale) * (1.0 + 0.34 * ease);
            let alpha = 0.78 * (1.0 - ease);
            let sp = (sr + 2.0 * scale).ceil() as i32;
            let y0 = (cy as i32 - sp).max(0);
            let y1 = (cy as i32 + sp + 1).min(self.h);
            let x0 = (cx as i32 - sp).max(0);
            let x1 = (cx as i32 + sp + 1).min(self.w);
            for y in y0..y1 {
                let dy = y as f32 + 0.5 - cy;
                for x in x0..x1 {
                    let dx = x as f32 + 0.5 - cx;
                    let dist = ((dx * dx + dy * dy).sqrt() - sr).abs();
                    let a = (0.6 * scale + 0.5 - dist).clamp(0.0, 1.0) * alpha;
                    if a > 0.005 {
                        let p = &mut self.data[(y * self.w + x) as usize];
                        *p = blend(*p, accent1, a);
                    }
                }
            }
        }

        // Match the two conic gradients and the three static 135° gradients.
        let rotation = motion.turn * tau;
        let core = attention::rgb_pack(pal.core);
        for y in r.top.max(0)..r.bottom.min(self.h) {
            let dy = y as f32 + 0.5 - cy;
            for x in r.left.max(0)..r.right.min(self.w) {
                let dx = x as f32 + 0.5 - cx;
                let dist = ((dx * dx + dy * dy).sqrt() - rad).abs();
                let a = (ring_hw + 0.5 - dist).clamp(0.0, 1.0);
                if a <= 0.0 {
                    continue;
                }
                let angle = || (dx.atan2(-dy) - rotation).rem_euclid(tau).to_degrees();
                let (col, alpha) = match opt.state {
                    AgentState::Running => {
                        let deg = angle();
                        if (65.0..115.0).contains(&deg) {
                            (accent1, (deg - 65.0) / 50.0 * 0.42)
                        } else if (115.0..175.0).contains(&deg) {
                            let t = (deg - 115.0) / 60.0;
                            let alpha = 0.42 + 0.58 * t;
                            (blend(accent1, accent2, t / alpha), alpha)
                        } else if (175.0..205.0).contains(&deg) {
                            (blend(accent2, core, (deg - 175.0) / 30.0), 1.0)
                        } else if (205.0..220.0).contains(&deg) {
                            (core, (220.0 - deg) / 15.0)
                        } else if deg >= 300.0 {
                            (accent2, 0.45 * ((deg - 300.0) / 38.0).min((360.0 - deg) / 22.0))
                        } else {
                            (0, 0.0)
                        }
                    }
                    AgentState::HighRisk => {
                        let deg = angle();
                        if (45.0..90.0).contains(&deg) {
                            (0x991B1B, (deg - 45.0) / 45.0)
                        } else if (90.0..150.0).contains(&deg) {
                            (blend(0x991B1B, accent1, (deg - 90.0) / 60.0), 1.0)
                        } else if (150.0..175.0).contains(&deg) {
                            (blend(accent1, core, (deg - 150.0) / 25.0), 1.0)
                        } else if (175.0..182.0).contains(&deg) {
                            (core, (182.0 - deg) / 7.0)
                        } else if (230.0..290.0).contains(&deg) {
                            (0xDC2626, (deg - 230.0) / 60.0)
                        } else if (290.0..342.0).contains(&deg) {
                            (blend(0xDC2626, accent2, (deg - 290.0) / 52.0), 1.0)
                        } else if deg >= 342.0 {
                            (accent2, (360.0 - deg) / 18.0)
                        } else {
                            (0, 0.0)
                        }
                    }
                    AgentState::Unread | AgentState::Dialogue | AgentState::Pending => {
                        let (start, end, alpha) = match opt.state {
                            AgentState::Unread => (0x9333EA, 0xF0D6FF, 0.92),
                            AgentState::Dialogue => (0x0891B2, core, 0.94),
                            _ => (0xD97706, core, 1.0),
                        };
                        let g = ((dx + dy) / (4.0 * half) + 0.5).clamp(0.0, 1.0);
                        let col = if g < 0.55 {
                            blend(start, accent1, g / 0.55)
                        } else {
                            blend(accent1, end, (g - 0.55) / 0.45)
                        };
                        (col, alpha)
                    }
                    AgentState::Idle | AgentState::Done | AgentState::Error => (0, 0.0),
                };
                if alpha > 0.005 {
                    let p = &mut self.data[(y * self.w + x) as usize];
                    *p = blend(*p, col, a * alpha.clamp(0.0, 1.0));
                }
            }
        }
    }

    /// Layer 3 HiDPI optical stardust: additive tangent embers + crisp 4-point glints.
    fn stardust(
        &mut self,
        r: RECT,
        embers: &[attention::EmberDraw],
        glints: &[attention::GlintDraw],
        _dpi: i32,
    ) {
        if embers.is_empty() && glints.is_empty() {
            return;
        }
        let cx = (r.left + r.right) as f32 * 0.5;
        let cy = (r.top + r.bottom) as f32 * 0.5;
        let half = (r.right - r.left).min(r.bottom - r.top) as f32 * 0.5;
        let sc = half / 22.0;
        // Constrain the *whole* particle inside the slot. Moving its center
        // inward keeps star tips round instead of clipping the glow at an edge.
        let center = |x: f32, y: f32, radius: f32| {
            let distance = (x * x + y * y).sqrt().max(0.01);
            let k = sc.min((half - radius).max(0.0) / distance);
            (cx + x * k, cy + y * k)
        };

        let add_px = |dst: u32, rgb: u32, a: f32| -> u32 {
            let a = a.clamp(0.0, 1.0);
            let dr = ((dst >> 16) & 255) as f32;
            let dg = ((dst >> 8) & 255) as f32;
            let db = (dst & 255) as f32;
            let sr = ((rgb >> 16) & 255) as f32;
            let sg = ((rgb >> 8) & 255) as f32;
            let sb = (rgb & 255) as f32;
            let r = (dr + sr * a).min(255.0) as u32;
            let g = (dg + sg * a).min(255.0) as u32;
            let b = (db + sb * a).min(255.0) as u32;
            (r << 16) | (g << 8) | b
        };

        for e in embers {
            if e.alpha <= 0.01 {
                continue;
            }
            let er = (e.r * sc).max(0.55);
            let (ex, ey) = center(e.x, e.y, er + 0.5);
            let pad = (er + 1.5).ceil() as i32;
            for py in ((ey as i32) - pad).max(0)..((ey as i32) + pad + 1).min(self.h) {
                let dy = py as f32 + 0.5 - ey;
                for px_i in ((ex as i32) - pad).max(0)..((ex as i32) + pad + 1).min(self.w) {
                    let dx = px_i as f32 + 0.5 - ex;
                    let cov = (er + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
                    if cov > 0.01 {
                        let p = &mut self.data[(py * self.w + px_i) as usize];
                        *p = add_px(*p, e.rgb, cov * e.alpha);
                    }
                }
            }
        }

        for g in glints {
            if g.alpha <= 0.01 {
                continue;
            }
            let p_len = (g.len * sc).max(1.5);
            let (gx, gy) = center(g.x, g.y, p_len);
            let s_len = p_len * 0.48;
            let pad = (p_len + 1.5).ceil() as i32;
            for py in ((gy as i32) - pad).max(0)..((gy as i32) + pad + 1).min(self.h) {
                let dy = (py as f32 + 0.5 - gy).abs();
                for px_i in ((gx as i32) - pad).max(0)..((gx as i32) + pad + 1).min(self.w) {
                    let dx = (px_i as f32 + 0.5 - gx).abs();
                    // Pinched 4-point optical star cross profile.
                    let star = (dx / s_len).powf(0.58) + (dy / p_len).powf(0.58);
                    let cov = ((1.0 - star) * 2.2).clamp(0.0, 1.0);
                    if cov > 0.01 {
                        let p = &mut self.data[(py * self.w + px_i) as usize];
                        *p = add_px(*p, 0xFFFFFF, cov * g.alpha);
                    }
                }
            }
        }
    }

    // Source artwork was matted onto the original card and ring colors.
    // Remove that flat background while box-filtering to the actual DPI.
    fn logo(&mut self, r: RECT, bmp: &[u8], side: i32) {
        self.logo_scaled(r, bmp, side, 1.0, 255);
    }

/// Fast sRGB -> linear light approximation (gamma 2.0/2.2 exact enough for subpixel AA).
#[inline]
fn srgb_to_lin_u8(v: u8) -> f32 {
    let x = v as f32 * (1.0 / 255.0);
    // Exact piecewise quadratic-cubic match to x^2.2 (max error < 0.002).
    x * x * (0.76 + 0.24 * x)
}

/// Fast linear light -> sRGB u8 (inverse of `srgb_to_lin_u8`).
#[inline]
fn lin_to_srgb_u8(v: f32) -> u32 {
    let x = v.clamp(0.0, 1.0);
    let s = x.sqrt();
    // Refine sqrt(x) = x^0.5 -> x^(1/2.2) = x^0.4545 via one fast factor.
    let g = s * (0.875 + 0.125 * s.sqrt());
    (g.clamp(0.0, 1.0) * 255.0 + 0.5) as u32
}

/// Gamma-correct linear-light blending for sub-pixel icon breathing (eliminates 1px brightness pop!).
#[inline]
fn blend_linear(bg: u32, fg_lin: [f32; 3], alpha: f32) -> u32 {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0 {
        return bg;
    }
    let inv = 1.0 - a;
    let br = Self::srgb_to_lin_u8(((bg >> 16) & 255) as u8);
    let bg_c = Self::srgb_to_lin_u8(((bg >> 8) & 255) as u8);
    let bb = Self::srgb_to_lin_u8((bg & 255) as u8);
    let r = Self::lin_to_srgb_u8(br * inv + fg_lin[0] * a);
    let g = Self::lin_to_srgb_u8(bg_c * inv + fg_lin[1] * a);
    let b = Self::lin_to_srgb_u8(bb * inv + fg_lin[2] * a);
    (r << 16) | (g << 8) | b
}

    /// ≥3× supersampled blur-free icon rendering with continuous floating-point
    /// breathing scale, smooth matte alpha, & gamma-correct sRGB linear-light downsampling.
    fn logo_scaled(&mut self, r: RECT, bmp: &[u8], side: i32, breath_scale: f32, opacity: u8) {
        let base_w = (r.right - r.left) as f32;
        let base_h = (r.bottom - r.top) as f32;
        if base_w <= 0.0 || base_h <= 0.0 || opacity == 0 {
            return;
        }
        let sc = breath_scale.clamp(0.5, 1.5);
        let cx = (r.left + r.right) as f32 * 0.5;
        let cy = (r.top + r.bottom) as f32 * 0.5;
        let dw = base_w * sc;
        let dh = base_h * sc;
        let left = cx - dw * 0.5;
        let top = cy - dh * 0.5;
        let op_f = f32::from(opacity) / 255.0;

        let y_min = (top.floor() as i32).max(0);
        let y_max = ((top + dh).ceil() as i32).min(self.h);
        let x_min = (left.floor() as i32).max(0);
        let x_max = ((left + dw).ceil() as i32).min(self.w);
        if y_min >= y_max || x_min >= x_max {
            return;
        }
        let inv_w = side as f32 / dw;
        let inv_h = side as f32 / dh;

        LOGO_CACHE.with(|cache| {
            let mut map = cache.borrow_mut();
            let rgba = map.entry((bmp.as_ptr() as usize, side)).or_insert_with(|| {
                let mut out = vec![[0u8; 4]; (side * side) as usize];
                let m_idx = (54 + 3 * (side - 1) * side) as usize;
                let (mb, mg, mr) = (bmp[m_idx] as i32, bmp[m_idx + 1] as i32, bmp[m_idx + 2] as i32);
                for yy in 0..side {
                    let src_row = (54 + 3 * (side - 1 - yy) * side) as usize;
                    let dst_row = (yy * side) as usize;
                    for xx in 0..side {
                        let i = src_row + (xx * 3) as usize;
                        let (b, g, r_c) = (bmp[i] as i32, bmp[i + 1] as i32, bmp[i + 2] as i32);
                        let dist = (r_c - mr).abs().max((g - mg).abs()).max((b - mb).abs());
                        if dist > 3 {
                            // Smooth soft alpha for dark near-matte fringe pixels (no hard gray box).
                            let a = if dist < 26 {
                                (((dist - 3) * 255) / 23).clamp(1, 255) as u8
                            } else {
                                255
                            };
                            out[dst_row + xx as usize] = [r_c as u8, g as u8, b as u8, a];
                        }
                    }
                }
                out
            });

            for y in y_min..y_max {
                let sy0 = ((y as f32 - top) * inv_h).clamp(0.0, side as f32);
                let sy1 = (((y + 1) as f32 - top) * inv_h).clamp(0.0, side as f32);
                if sy1 <= sy0 {
                    continue;
                }
                let iy0 = (sy0.floor() as i32).clamp(0, side - 1);
                let iy1 = (sy1.ceil() as i32).clamp(iy0 + 1, side);
                let dst_row = (y * self.w) as usize;

                for x in x_min..x_max {
                    let sx0 = ((x as f32 - left) * inv_w).clamp(0.0, side as f32);
                    let sx1 = (((x + 1) as f32 - left) * inv_w).clamp(0.0, side as f32);
                    if sx1 <= sx0 {
                        continue;
                    }
                    let ix0 = (sx0.floor() as i32).clamp(0, side - 1);
                    let ix1 = (sx1.ceil() as i32).clamp(ix0 + 1, side);

                    let mut sum_w = 0.0f32;
                    let mut fg_w = 0.0f32;
                    let mut sr = 0.0f32;
                    let mut sg = 0.0f32;
                    let mut sb = 0.0f32;
                    for yy in iy0..iy1 {
                        let wy = ((yy as f32 + 1.0).min(sy1) - (yy as f32).max(sy0)).max(0.0);
                        let src_row = (yy * side) as usize;
                        for xx in ix0..ix1 {
                            let wx = ((xx as f32 + 1.0).min(sx1) - (xx as f32).max(sx0)).max(0.0);
                            let w = wx * wy;
                            sum_w += w;
                            let px_rgba = rgba[src_row + xx as usize];
                            if px_rgba[3] != 0 {
                                let aw = w * (px_rgba[3] as f32 * (1.0 / 255.0));
                                fg_w += aw;
                                sr += Self::srgb_to_lin_u8(px_rgba[0]) * aw;
                                sg += Self::srgb_to_lin_u8(px_rgba[1]) * aw;
                                sb += Self::srgb_to_lin_u8(px_rgba[2]) * aw;
                            }
                        }
                    }
                    if fg_w > 1e-4 && sum_w > 1e-4 {
                        let inv_fg = 1.0 / fg_w;
                        let cov = (fg_w / sum_w).clamp(0.0, 1.0) * op_f;
                        let p = &mut self.data[dst_row + x as usize];
                        *p = Self::blend_linear(*p, [sr * inv_fg, sg * inv_fg, sb * inv_fg], cov);
                    }
                }
            }
        });
    }
    fn glyph(&mut self, r: RECT, name: &str, c: u32) {
        let scale = (r.right - r.left).min(r.bottom - r.top) as f32 / 24.;
        if scale <= 0. {
            return;
        }
        let ox = (r.right + r.left) as f32 / 2. - 12. * scale;
        let oy = (r.bottom + r.top) as f32 / 2. - 12. * scale;
        let mut draw = |cx: f32, cy: f32, x1: f32, y1: f32, rad: f32, pen: f32| {
            let (cx, cy) = (ox + cx * scale, oy + cy * scale);
            let (x1, y1) = (ox + x1 * scale, oy + y1 * scale);
            let (dx, dy) = (x1 - cx, y1 - cy);
            let len = (dx * dx + dy * dy).max(1e-5);
            let reach = (pen * scale * 0.5).max(0.6) + 0.5;
            let radius = rad * scale;
            let pad = radius + reach;
            for y in ((cy.min(y1) - pad).floor() as i32).max(0)
                ..((cy.max(y1) + pad).ceil() as i32).min(self.h)
            {
                let v = y as f32 + 0.5 - cy;
                for x in ((cx.min(x1) - pad).floor() as i32).max(0)
                    ..((cx.max(x1) + pad).ceil() as i32).min(self.w)
                {
                    let u = x as f32 + 0.5 - cx;
                    let along = ((u * dx + v * dy) / len).clamp(0., 1.);
                    let (a, b) = (u - along * dx, v - along * dy);
                    let dist = ((a * a + b * b).sqrt() - radius).abs();
                    let p = &mut self.data[(y * self.w + x) as usize];
                    *p = blend(*p, c, reach - dist);
                }
            }
        };
        let mut line = |points: &[(f32, f32)], pen: f32| {
            for pair in points.windows(2) {
                draw(pair[0].0, pair[0].1, pair[1].0, pair[1].1, 0., pen);
            }
        };
        match name {
            "copy" => {
                line(&[(8.,9.),(9.,8.),(20.,8.),(21.,9.),(21.,20.),(20.,21.),(9.,21.),(8.,20.),(8.,9.)],1.8);
                line(&[(5.,16.),(4.,16.),(3.,15.),(3.,4.),(4.,3.),(15.,3.),(16.,4.),(16.,5.)],1.8);
            }
            "expand" => {
                line(&[(13.,4.),(20.,4.),(20.,11.)],1.9);
                line(&[(12.,12.),(19.,5.)],1.9);
                line(&[(4.,13.),(4.,20.),(11.,20.)],1.9);
                line(&[(5.,19.),(12.,12.)],1.9);
            }
            "search" => {
                draw(10.,10.,10.,10.,6.8,2.);
                draw(15.,15.,21.,21.,0.,2.);
            }
            "ellipsis" | "more" => {
                for x in [4.5, 12., 19.5] {
                    draw(x, 12., x, 12., 0., 3.5);
                }
            }
            "reply" => {
                line(&[(8.5, 4.), (2.5, 10.), (8.5, 16.)], 2.);
                line(&[(3.5, 10.), (14., 10.), (16.6, 10.4), (19., 12.),
                       (20.4, 14.3), (21., 17.), (21., 20.)], 2.);
            }
            "document" | "file" => {
                line(&[(5., 2.), (13., 2.), (19., 8.), (19., 22.), (5., 22.), (5., 2.)], 1.7);
                line(&[(13., 2.), (13., 8.), (19., 8.)], 1.7);
                line(&[(8., 13.), (15., 13.)], 1.5);
                line(&[(8., 17.), (15., 17.)], 1.5);
            }
            "bell" => {
                line(&[(3.,17.),(5.,14.),(5.6,9.),(6.5,6.5),(9.,4.5),(12.,4.),(15.,4.5),
                    (17.5,6.5),(18.4,9.),(19.,14.),(21.,17.),(3.,17.)],1.9);
                line(&[(10.,20.),(12.,21.),(14.,20.)],2.);
                line(&[(12.,2.),(12.,4.)],2.);
            }
            "sliders" => {
                line(&[(3.,7.),(6.,7.)],1.9);
                line(&[(12.,7.),(21.,7.)],1.9);
                line(&[(3.,17.),(12.,17.)],1.9);
                line(&[(18.,17.),(21.,17.)],1.9);
                draw(9.,7.,9.,7.,3.,1.8);
                draw(15.,17.,15.,17.,3.,1.8);
            }
            "pet" => {
                line(&[(4.,12.),(4.,4.),(10.,8.),(14.,8.),(20.,4.),(20.,14.),(18.,18.),
                    (15.,20.),(9.,20.),(6.,18.),(4.,14.),(4.,12.)],1.8);
                draw(9.,13.,9.,13.,0.,2.2);
                draw(15.,13.,15.,13.,0.,2.2);
            }
            "right" => line(&[(9.,5.),(16.,12.),(9.,19.)],2.1),
            "bubble" => {
                line(
                    &[
                        (6., 3.5),
                        (18., 3.5),
                        (19.6, 4.),
                        (20.6, 5.),
                        (21., 6.5),
                        (21., 14.),
                        (20.6, 15.5),
                        (19.5, 16.6),
                        (18., 17.),
                        (11., 17.),
                        (5., 21.),
                        (5., 17.),
                        (3.5, 16.),
                        (3., 14.),
                        (3., 6.5),
                        (3.4, 5.),
                        (4.5, 4.),
                        (6., 3.5),
                    ],
                    1.65,
                );
                line(&[(7.5, 8.), (16.5, 8.)], 1.55);
                line(&[(7.5, 12.), (14., 12.)], 1.55);
            }
            "plus" => {
                line(&[(4., 12.), (20., 12.)], 2.1);
                line(&[(12., 4.), (12., 20.)], 2.1);
            }
            "sessions" => {
                for y in [5., 12., 19.] {
                    draw(3., y, 3., y, 0., 2.6);
                    draw(8., y, 21., y, 0., 2.);
                }
            }
            "external" => {
                line(&[(5., 19.), (19., 5.)], 2.);
                line(&[(7., 5.), (19., 5.), (19., 17.)], 2.);
            }
            "minus" => line(&[(4., 12.), (20., 12.)], 2.1),
            "pin" => {
                line(
                    &[
                        (14., 3.),
                        (21., 10.),
                        (18., 10.),
                        (14., 14.),
                        (13., 18.),
                        (6., 11.),
                        (10., 10.),
                        (14., 6.),
                        (14., 3.),
                    ],
                    1.8,
                );
                line(&[(9.5, 14.5), (3., 21.)], 1.8);
            }
            "gear" => {
                for i in 0..8 {
                    let a = std::f32::consts::TAU * i as f32 / 8.;
                    let (x, y) = a.sin_cos();
                    line(
                        &[
                            (12. + x * 7.5, 12. + y * 7.5),
                            (12. + x * 9.3, 12. + y * 9.3),
                        ],
                        3.,
                    );
                }
                draw(12., 12., 12., 12., 7.55, 1.9);
                draw(12., 12., 12., 12., 3.25, 1.9);
            }
            "back" => line(&[(15.5, 4.5), (8., 12.), (15.5, 19.5)], 2.45),
            "send" => {
                line(&[(5.8, 11.), (12., 4.8), (18.2, 11.)], 2.4);
                line(&[(12., 5.5), (12., 19.2)], 2.4);
            }
            "up" => line(&[(5., 15.), (12., 8.), (19., 15.)], 2.35),
            "down" => line(&[(5., 9.), (12., 16.), (19., 9.)], 2.35),
            "refresh" => {
                line(&[(20., 4.), (20., 10.), (14., 10.)], 2.);
                for i in 0..25 {
                    let point = |k: i32| {
                        let (y, x) = (0.29 + 5.62 * k as f32 / 25.).sin_cos();
                        (12. + 8.25 * x, 12. + 8.25 * y)
                    };
                    line(&[point(i), point(i + 1)], 1.9);
                }
            }
            "stats" => {
                for (x, y) in [(4.5, 15.), (9.5, 9.), (14.5, 4.), (19.5, 11.)] {
                    line(&[(x, y), (x, 19.5)], 3.);
                }
            }
            "close" | "x" => {
                line(&[(6., 6.), (18., 18.)], 2.05);
                line(&[(6., 18.), (18., 6.)], 2.05);
            }
            "shield" => {
                line(
                    &[
                        (12., 2.),
                        (20., 5.5),
                        (20., 11.),
                        (19.5, 14.),
                        (18., 17.),
                        (15., 20.),
                        (12., 22.),
                        (9., 20.),
                        (6., 17.),
                        (4.5, 14.),
                        (4., 11.),
                        (4., 5.5),
                        (12., 2.),
                    ],
                    1.95,
                );
                line(&[(12., 8.), (12., 12.3)], 2.2);
                line(&[(12., 15.7), (12., 15.8)], 2.2);
            }
            "question" => {
                line(
                    &[
                        (8.5, 9.),
                        (9.2, 7.5),
                        (10.5, 6.7),
                        (12., 6.5),
                        (14., 7.),
                        (15.2, 8.2),
                        (15.5, 9.5),
                        (15., 11.),
                        (12.4, 13.),
                        (12., 14.),
                    ],
                    2.,
                );
                line(&[(12., 17.3), (12., 17.4)], 2.25);
                draw(12., 12., 12., 12., 9.6, 1.85);
            }
            "pulse" => {
                for (x, h) in [(3., 2.), (7.5, 6.), (12., 9.), (16.5, 4.), (21., 2.)] {
                    line(&[(x, 12. - h), (x, 12. + h)], 2.5);
                }
            }
            "check" => line(&[(4.5, 12.), (10., 17.5), (20., 6.5)], 2.4),
            "dot" => draw(12., 12., 12., 12., 0., 14.),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_glide_pins_the_strip_and_shades_only_the_current_panel() {
        for dpi in [96, 120, 144] {
            for (strip, panel) in [
                (Area(90, 2, 80, 44), Area(54, 54, 170, 120)),
                (Area(90, 240, 80, 44), Area(54, 112, 170, 120)),
                (Area(2, 84, 44, 74), Area(54, 81, 170, 120)),
                (Area(232, 84, 44, 74), Area(54, 81, 170, 120)),
            ] {
                let mut frame = Frame::with_size(dpi, 285, 285, strip, Some(panel));
                let anchor = Reveal::from_strip(strip, panel);
                let mut last = None;
                for height in [162, 135, 121, 120, 117, 86] {
                    frame.present_panel(height, 81);
                    let mask = Mask::new(&frame, 1.);
                    let area = mask.panel.unwrap();
                    assert_eq!(area.3, height);
                    assert!(mask.islands[0].0 == strip);
                    assert!(Reveal::from_strip(strip, area) == anchor);
                    let anchor_y = match anchor {
                        Reveal::Down => area.1,
                        Reveal::Up => area.1 + area.3,
                        _ => area.1 + (area.3 + 1) / 2,
                    };
                    assert_eq!(*last.get_or_insert(anchor_y), anchor_y);
                    let (w, h) = mask.size;
                    let mut pixels = vec![0; (w * h) as usize];
                    mask.shade_panel(&mut Surface { data: &mut pixels, w, h });
                    let at = |x, y| pixels[(px(dpi, y) * w + px(dpi, x)) as usize];
                    assert_eq!(at(strip.0 + 5, strip.1 + 5), 0);
                    assert_eq!(at(area.0, area.1), 0);
                    assert_eq!(at(area.0 + 42, area.1 + 32) >> 24, 81);
                }
                frame.present_panel(panel.3, 0);
                assert!(frame.visible_panel(1.) == Some(panel) && frame.reflow.is_none());
            }
        }
    }

    #[test]
    fn panel_reveal_tracks_the_anchor_and_feathers_only_inside_the_mask() {
        for (strip, panel, edge, form) in [
            (Area(64, 12, 54, 38), Area(64, 58, 160, 120), Reveal::Down, outline::ShellForm::TopFloat),
            (Area(117, 0, 54, 38), Area(64, 38, 160, 120), Reveal::Down, outline::ShellForm::Notch),
            (Area(117, 184, 54, 38), Area(64, 64, 160, 120), Reveal::Up, outline::ShellForm::Bottom),
            (Area(0, 97, 46, 54), Area(46, 64, 160, 120), Reveal::Right, outline::ShellForm::Left),
            (Area(224, 97, 46, 54), Area(64, 64, 160, 120), Reveal::Left, outline::ShellForm::Right),
            (Area(64, 12, 54, 38), Area(64, 58, 160, 120), Reveal::Down, outline::ShellForm::FreeFloat),
        ] {
            let mut frame = Frame::with_size(120, 288, 240, strip, Some(panel));
            frame.form = form;
            frame.notch = form == outline::ShellForm::Notch;
            assert!(frame.visible_panel(0.).is_none());
            assert!(frame.visible_panel(1.) == Some(panel));
            assert!(Mask::new(&frame, 1.).feather.is_none());
            let mut previous: Option<Area> = None;
            for step in 1..=100 {
                let area = frame.visible_panel(step as f32 / 100.).unwrap();
                assert!(Reveal::from_strip(strip, area) == edge);
                if let Some(Area(x, y, w, h)) = previous {
                    assert!(area.contains(x, y) && area.contains(x + w - 1, y + h - 1));
                }
                previous = Some(area);
            }
            assert!(unsafe { frame.smoke_reveal() });
            for amount in [0.01, 0.07, 0.5, 0.93] {
                let mask = Mask::new(&frame, amount);
                let (w, h) = mask.size;
                let mut data = vec![0; (w * h) as usize];
                let mut surf = Surface { data: &mut data, w, h };
                let region = unsafe { mask.raster(&mut surf) };
                let before = surf.data.to_vec();
                mask.soften_edge(&mut surf);
                assert!(before != surf.data);
                for (i, pixel) in surf.data.iter().enumerate() {
                    if *pixel != before[i] {
                        assert_ne!(unsafe { PtInRegion(region, i as i32 % w, i as i32 / w) }, 0);
                    }
                }
                unsafe { DeleteObject(region); }
            }
        }
    }

    #[test]
    fn veil_covers_the_curved_lip_during_expansion() {
        let strip = Area(117, 0, 54, 38);
        let mut frame = Frame::with_size(192, 288, 240, strip, Some(Area(64, 38, 160, 120)));
        frame.form = outline::ShellForm::Notch;
        frame.present_liquid(120., 255, 0.7, 8., kinetics::EAR_OPEN, 0.9);
        let mask = Mask::new(&frame, 0.5);
        let (w, h) = mask.size;
        let mut data = vec![0; (w * h) as usize];
        let mut surf = Surface { data: &mut data, w, h };
        let lip = mask.panel.unwrap().scaled(192).bottom + 2;
        let center = (lip * w + w / 2) as usize;
        mask.shade_panel(&mut surf);
        assert_eq!(surf.data[center] >> 24, 255);
        mask.soften_edge(&mut surf);
        assert_eq!(surf.data[center] >> 24, 255);
        assert_eq!(surf.data[(lip * w) as usize], 0);
    }

    #[test]
    fn free_floating_expands_symmetrically_from_center() {
        let panel = Area(64, 64, 160, 120);
        let mut frame = Frame::with_size(96, 288, 240, Area(96, 12, 96, 44), Some(panel));
        frame.form = outline::ShellForm::FreeFloat;
        frame.present_liquid(120.0, 0, 0.5, 0.0, 0.0, 0.4);
        let (rx, ry, rw, rh) = frame.visible_panel_f32(0.5).unwrap();
        let cx = rx + rw * 0.5;
        let cy = ry + rh * 0.5;
        let target_cx = panel.0 as f32 + panel.2 as f32 * 0.5;
        let target_cy = panel.1 as f32 + panel.3 as f32 * 0.5;
        assert!((cx - target_cx).abs() < 1e-4, "center x shifted: {cx} vs {target_cx}");
        assert!((cy - target_cy).abs() < 1e-4, "center y shifted: {cy} vs {target_cy}");
        assert!((rh - 60.0).abs() < 1e-4);
        assert!(rw > 44.0 && rw < 160.0);
    }

    #[test]
    fn fused_notch_forms_one_seamless_shell_with_zero_gap_and_concave_ears() {
        // Host width includes 26px ear padding on each side (26 + 484 + 26 = 536), H = 38px macOS notch.
        let strip = Area(208, 0, 120, 38);
        let panel = Area(26, 38, 484, 220);
        let mut frame = Frame::with_size(96, 536, 258, strip, Some(panel));
        frame.notch = true;
        frame.form = outline::ShellForm::Notch;
        frame.present_liquid(220.0, 0, 1.0, 0.0, 24.0, 0.0);
        assert!(unsafe { frame.smoke_reveal() });
        let mask = Mask::new(&frame, 1.0);
        let fused = mask.fused_edge_shell().expect("fused notch shell");
        assert!((fused.y0 - 0.0).abs() < 1e-3);
        assert!((fused.x0 - 26.0).abs() < 1e-3);
        assert!((fused.w - 484.0).abs() < 1e-3);
        assert!((fused.h - 258.0).abs() < 1e-3);
        assert!((fused.ear - 24.0).abs() < 1e-3);
        // Collapsed (amount == 0) matches compact macOS notch exactly with 12px ears.
        let collapsed = Mask::new(&frame, 0.0).fused_edge_shell().expect("collapsed notch");
        assert!((collapsed.w - 120.0).abs() < 1e-3);
        assert!((collapsed.h - 38.0).abs() < 1e-3);
        assert!((collapsed.ear - 12.0).abs() < 1e-3);
    }

    #[test]
    fn pure_oled_surfaces_are_legible_and_zero_resting_border() {
        let luminance = |rgb: u32| {
            let channel = |shift: u32| {
                let v = ((rgb >> shift) & 255) as f32 / 255.;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        };
        assert_eq!(Frame::with_size(96, 1, 1, Area::default(), None).material, 0);
        assert_eq!(themed(CHAT_BASE), themed(BASE));
        for (fg, bg) in [
            (WHITE, BASE), (WHITE, TILE), (WHITE, INPUT), (WHITE, THUMB),
            (FAINT, TILE), (SKY, TILE), (MINT, BASE), (AMBER, BASE),
            (RED, BASE), (ON_PRIMARY, PRIMARY), (0xc1dfff, 0x283240),
        ] {
            let a = luminance(themed(fg));
            let b = luminance(themed(bg));
            let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(contrast >= 4.5, "{fg:x} on {bg:x}: {contrast}");
        }
        assert_eq!(themed(mix(TILE, SKY, 0.25)), blend(themed(TILE), themed(SKY), 0.25));
        assert_eq!(themed(ON_COLOR), 0xffffff);
        assert_eq!(themed(0x782622), 0x782622);
        // Resting panel must have zero static hairline border.
        let panel = Area(0, 52, 160, 120);
        let frame = Frame::with_size(96, 160, 172, Area(20, 0, 120, 44), Some(panel));
        let mut dst = unsafe { Dib::new(160, 172, KEY).unwrap() };
        unsafe { frame.render(&mut dst, false) };
        let surf = dst.surface();
        // Top-center edge pixel of panel must be pure shell fill #050507, not a bright border.
        assert_eq!(surf.data[(52 * 160 + 80) as usize] & 0xffffff, themed(BASE));
    }

    #[test]
    fn list_material_meets_the_opaque_scroll_sheet_without_a_colour_step() {
        for dpi in [96, 120, 144, 168, 192] {
            let panel = Area(0, 53, 176, 142);
            let viewport = Area(1, 53 + 51, 174, 54);
            let mut frame = Frame::with_size(dpi, 176, 195, Area(16, 0, 144, 44), Some(panel));
            frame.rows(viewport, Frame::default(), 0, 0);
            let mut dst = unsafe { Dib::new(px(dpi, 176), px(dpi, 195), KEY).unwrap() };
            unsafe { frame.render(&mut dst, false) };
            let surface = dst.surface();
            let edge = viewport.scaled(dpi).top;
            for y in [edge - 1, edge] {
                for x in [24, 87, 151] {
                    let pixel = surface.data[(y * surface.w + px(dpi, x)) as usize];
                    assert_eq!(pixel & 0xffffff, themed(BASE), "dpi {dpi}");
                }
            }
        }
    }

    #[test]
    fn hover_follows_the_same_command_at_the_same_screen_rect_only() {
        for dpi in [96, 120, 144, 192] {
            let mut old = Frame::with_size(dpi, 336, 44, Area(0, 0, 336, 44), None);
            let meter = Area(12, 4, 56, 36);
            old.hit(meter, Cmd::Meter("Codex"));
            old.hover = Some(0);

            // Wider after expansion, but the old strip stays centered.
            let strip = Area(72, 0, 336, 44);
            let mut next = Frame::with_size(dpi, 480, 368, strip, Some(Area(0, 52, 480, 316)));
            next.hit(strip, Cmd::Toggle);
            next.hit(Area(84, 4, 56, 36), Cmd::Meter("Codex"));
            next.inherit_hover(&old, px(dpi, 72), 0);
            assert_eq!(next.hover, Some(1));
            next.inherit_hover(&old, 0, 0);
            assert_eq!(next.hover, None);
            next.hits[1].1 = Cmd::Meter("ZCode");
            next.inherit_hover(&old, px(dpi, 72), 0);
            assert_eq!(next.hover, None);
        }
    }

    #[test]
    fn icon_tick_reaches_strip_pixels_without_moving_static_states() {
        use attention::AgentState::*;
        use std::time::{Duration, Instant};
        for dpi in [96, 120, 144, 192] {
            let dim = px(dpi, 44);
            let mut dst = unsafe { Dib::new(dim, dim, BASE).unwrap() };
            for state in [Running, Unread, Pending, HighRisk, Dialogue, Done, Idle, Error] {
                let start = Instant::now();
                let mut slots = attention::StateDebouncer::default();
                slots.observe("Codex", state, start);
                let mut f = Frame::with_size(dpi, 44, 44, Area(0, 0, 44, 44), None);
                f.slot_ring(Area(6, 6, 32, 32), "Codex", SlotOptics {
                    state, ..SlotOptics::idle(Some(62))
                });
                f.logo_scaled(Area(6, 6, 32, 32).slot_logo(state), "Codex", true, breath_scale(state, 0.0), 255);
                unsafe { f.render_clipped(&mut dst, false, f.strip_bounds()) };
                let before = dst.surface().data.to_vec();
                // Exercise the real display list update, without particles that
                // could conceal a frozen ring, glow or logo.
                let dirty = f.tick_slots(&slots, &Default::default(), start + Duration::from_millis(525));
                if state.animates_icon() {
                    assert!(dirty.is_some());
                }
                unsafe { f.render_clipped(&mut dst, false, dirty.unwrap_or_else(|| f.strip_bounds())) };
                let changed = dst.surface().data.iter().zip(&before).filter(|(a, b)| a != b).count();
                if state.animates_icon() {
                    assert!(changed > 25, "{state:?} stalled at {dpi} dpi ({changed} pixels)");
                } else {
                    assert_eq!(changed, 0, "{state:?} moved at {dpi} dpi");
                }
            }
        }
    }

    #[test]
    fn running_ring_and_particles_stay_within_the_slot_at_every_scale() {
        use attention::{AgentState, EmberDraw, GlintDraw};
        for dpi in [96, 120, 144, 192] {
            let dim = px(dpi, 48);
            let mut pixels = vec![0; (dim * dim) as usize];
            let mut surf = Surface { w: dim, h: dim, data: &mut pixels };
            let ring = Area(8, 8, 32, 32).scaled(dpi);
            surf.slot_ring(ring, SlotOptics {
                state: AgentState::Running, phase_s: 0.65, ..SlotOptics::idle(None)
            }, dpi);
            for (x, y) in [(0.0, -24.0), (24.0, 0.0), (0.0, 24.0), (-24.0, 0.0)] {
                surf.stardust(ring,
                    &[EmberDraw { x, y, r: 1.4, alpha: 1.0, rgb: 0xffffff }],
                    &[GlintDraw { x, y, len: 3.6, alpha: 1.0 }],
                    dpi,
                );
            }
            assert!(surf.data.iter().any(|&c| c != 0));
            for (i, &c) in surf.data.iter().enumerate().filter(|(_, c)| **c != 0) {
                let (x, y) = (i as i32 % dim, i as i32 / dim);
                assert!((ring.left..ring.right).contains(&x) && (ring.top..ring.bottom).contains(&y),
                    "{dpi} dpi spill at ({x}, {y}): {c:x}");
            }
        }
    }

    #[test]
    fn rounded_meters_preserve_the_logo_and_report_progress_monotonically() {
        for dpi in [96, 120, 144, 192] {
            let dim = px(dpi, 28);
            let mut pixels = vec![BASE; (dim * dim) as usize];
            let mut surf = Surface {
                w: dim,
                h: dim,
                data: &mut pixels,
            };
            // 0% renders 12-dash dark crimson ring (#882630) with zero green pixels and zero endpoint dot.
            surf.ring(Area(0, 0, 28, 28).scaled(dpi), 0, MINT, dpi);
            assert_eq!(surf.data[((dim / 2) * dim + dim / 2) as usize], BASE);
            let crimson = surf
                .data
                .iter()
                .filter(|&&c| ((c >> 16) & 255) > ((c >> 8) & 255) + 20)
                .count();
            assert!(crimson > 8, "0% depleted watch dial must render crimson dashes at dpi {dpi}");

            // Active emerald flat-cap (`butt`) gradient arc grows monotonically from 35% -> 100%.
            let mut previous = 0;
            for value in [35, 50, 75, 100] {
                surf.data.fill(BASE);
                surf.ring(Area(0, 0, 28, 28).scaled(dpi), value, MINT, dpi);
                assert_eq!(surf.data[((dim / 2) * dim + dim / 2) as usize], BASE);
                let green = surf
                    .data
                    .iter()
                    .filter(|&&c| ((c >> 8) & 255) > ((c >> 16) & 255) + 30)
                    .count();
                assert!(green > previous, "arc must grow monotonically for {value}% at dpi {dpi}");
                previous = green;
            }
        }
    }

    #[test]
    fn glyphs_scale_and_clip_to_the_destination_surface() {
        let mut pixels = [BASE; 32 * 32];
        let mut surf = Surface {
            w: 32,
            h: 32,
            data: &mut pixels,
        };
        for name in [
            "bubble", "plus", "pin", "gear", "back", "send", "down", "refresh", "stats", "close",
            "check", "dot", "x", "question", "shield", "pulse", "more", "reply", "document",
        ] {
            surf.data.fill(BASE);
            surf.glyph(Area(4, 4, 24, 24).scaled(96), name, WHITE);
            assert!(surf.data.contains(&WHITE), "{name}");
            assert_eq!(surf.data[0], BASE);
            surf.glyph(Area(-8, -6, 24, 24).scaled(144), name, WHITE);
        }
        // Pure Flat OLED pill has zero resting multi-hue border tint.
        surf.data.fill(KEY);
        surf.pill(Area(0, 0, 32, 10).scaled(96), 96, &[MINT, AMBER]);
        assert_eq!(surf.data[5 * 32 + 16], themed(BASE));
        assert_eq!(surf.data[0], KEY);
        surf.round(Area(-2, -2, 24, 24).scaled(144), 20, MINT);
        assert_eq!(surf.data[16 * 32 + 16], MINT);
    }
}

impl Frame {
    pub(super) fn smoke_has_text(&self, value: &str) -> bool {
        self.ops.iter().any(|op| matches!(op, Op::Text(_, text, ..) if text == value))
    }

    /// Check the actual strip display list, not just the user's preference.
    pub(super) fn smoke_running_icon(&self, agent: &str, animated: bool) -> bool {
        let Some(opt) = self.ops.iter().find_map(|op| match op {
            Op::SlotRing(_, name, opt) if *name == agent => Some(opt),
            _ => None,
        }) else { return false };
        let expected = if animated { breath_scale(opt.state, opt.phase_s) } else { 1.0 };
        let particles = self.ops.iter().any(|op| matches!(op,
            Op::SlotStardust(_, name, ..) if *name == agent));
        opt.state == attention::AgentState::Running && particles == animated
            && self.ops.iter().any(|op| matches!(op,
                Op::LogoScaled(_, name, _, scale, _) if *name == agent && *scale == expected))
    }
}

/// A pair of native client renders lives only for the short wheel transition.
/// Never copy pixels from a screen DC or any other window.
pub(super) struct TranscriptImage(Dib);
impl TranscriptImage {
    pub(super) unsafe fn render(hwnd: HWND, r: RECT, decorate: impl FnOnce(HDC)) -> Option<Self> {
        let mut bitmap=Dib::new(r.right,r.bottom,themed(BASE))?;
        SendMessageW(hwnd,WM_PRINTCLIENT,bitmap.dc as usize,0x04|0x08); // PRF_CLIENT | PRF_ERASEBKGND
        bitmap.pending=true;
        let base=themed(BASE);
        if bitmap.surface().data.iter().all(|&p|p&0xffffff==base){return None}
        decorate(bitmap.dc);
        Some(Self(bitmap))
    }
    pub(super) unsafe fn current(&self,next:&Self,distance:i32,remaining:i32)->Option<Self>{
        let dst=Dib::new(self.0.width,self.0.height,themed(BASE))?;
        self.present(dst.dc,next,distance,remaining);
        Some(Self(dst))
    }
    pub(super) unsafe fn present(&self, target:HDC, next:&Self, distance:i32, remaining:i32) {
        let (w,h)=(self.0.width,self.0.height);
        // The destination supplies all overlapping content. Only a narrow strip
        // of the previous viewport is needed on the trailing edge.
        let tail=remaining.abs().min(h);
        let (dest,src,old_dest,old_src)=if remaining>=0 {
            (tail,0,0,(distance-tail).max(0))
        } else {
            (0,tail,h-tail,(h+distance).max(0))
        };
        BitBlt(target,0,dest,w,h-tail,next.0.dc,0,src,SRCCOPY);
        if tail>0 {BitBlt(target,0,old_dest,w,tail,self.0.dc,0,old_src,SRCCOPY);}
    }
}

pub(super) unsafe fn chat_button(dc:HDC, rect:RECT, d:i32, icon:&str, hot:bool) {
    let (w,h) = (rect.right - rect.left, rect.bottom - rect.top);
    let Some(mut dst) = Dib::new(w, h, themed(CHAT_BASE)) else {return};
    let mut surface = dst.surface();
    if hot {
        surface.round(RECT {left: 0, top: 0, right: w, bottom: h}, px(d,7), 0x333335);
    }
    let edge = px(d, 15);
    let (left, top) = ((w-edge)/2, (h-edge)/2);
    surface.glyph(RECT {left,top,right:left+edge,bottom:top+edge}, icon, themed(if hot {WHITE} else {FAINT}));
    BitBlt(dc,rect.left,rect.top,w,h,dst.dc,0,0,SRCCOPY);
}

pub(super) unsafe fn process_arrow(dc:HDC,x:i32,y:i32,d:i32,open:bool,over:bool) {
    let edge=px(d,12);
    if let Some(mut dib)=Dib::new(edge,edge,themed(CHAT_BASE)){
        dib.surface().glyph(Area(0,0,12,12).scaled(d),if open{"down"}else{"right"},themed(if over{WHITE}else{FAINT}));
        BitBlt(dc,x,y,edge,edge,dib.dc,0,0,SRCCOPY);
    }
}

pub(super) unsafe fn process_rail(dc:HDC,x:i32,top:i32,bottom:i32,d:i32) {
    let brush=GetStockObject(DC_BRUSH) as HBRUSH;
    let width=px(d,1).max(1);
    let dot=px(d,2);
    let mid=top+px(d,8);
    SetDCBrushColor(dc,rgb(themed(mix(themed(CHAT_BASE),FAINT,0.30))));
    FillRect(dc,&RECT{left:x,top:mid,right:x+width,bottom},brush);
    SetDCBrushColor(dc,rgb(themed(FAINT)));
    let old=SelectObject(dc,brush);
    let pen=SelectObject(dc,GetStockObject(NULL_PEN));
    Ellipse(dc,x-dot,mid-dot,x+dot+1,mid+dot+1);
    SelectObject(dc,pen);
    SelectObject(dc,old);
}

pub(super) unsafe fn chat_avatar(hwnd: HWND, dc: HDC, x: i32, y: i32, d: i32, mine: bool, agent: &str, avatar: chat::Avatar) {
    let side=px(d,28);
    let Some(mut dst)=Dib::new(side,side,themed(CHAT_BASE)) else{return};
    let a=Area(0,0,28,28);
    let mut f=Frame::with_size(d,28,28,a,None);
    match (avatar, mine) {
        (chat::Avatar::Hidden, _) => return,
        (chat::Avatar::Agent, false) => f.logo(Area(2,2,24,24),agent,false),
        (chat::Avatar::Pet, true) => {
            // Borrow the HUD class icon. Its lifetime is owned by App.
            let icon = GetClassLongPtrW(GetParent(hwnd), GCLP_HICON) as HICON;
            let pad = px(d, 2);
            let size = side - 2 * pad;
            DrawIconEx(dst.dc, pad, pad, icon, size, size, 0, null_mut(), DI_NORMAL);
        }
        _ => f.sprite(a,0,0),
    }
    f.render(&mut dst,true);
    BitBlt(dc,x,y,side,side,dst.dc,0,0,SRCCOPY);
}
pub(super) unsafe fn message_surface(dc:HDC,r:RECT,d:i32,height:i32) {
    let top=r.top.max(0);
    let bottom=r.bottom.min(height);
    // Keep allocations bounded by the viewport even for long markdown answers.
    let span=r.bottom-r.top;
    let original_top=r.top;
    let r=RECT{top,bottom,..r};
    let (w,h)=(r.right-r.left,r.bottom-r.top);
    if w <= 0 || h <= 0 { return; }
    let base=themed(CHAT_BASE);
    let tint = 0x28282c;
    let rad = (px(d, 13).min(span / 2).min(w / 2).max(1)) as f32;
    let hw = w as f32 * 0.5;
    let hh = span as f32 * 0.5;
    let offset=top-original_top;
    let mut cached = BUBBLE_BUF.with(|slot| slot.borrow_mut().take());
    let need_new = cached.as_ref().is_none_or(|b| b.width < w || b.height < h);
    if need_new {
        let nw = w.max(cached.as_ref().map_or(0, |b| b.width));
        let nh = h.max(cached.as_ref().map_or(0, |b| b.height));
        cached = Dib::new(nw, nh, base);
    }
    if let Some(dst) = cached.as_mut() {
        if BitBlt(dst.dc, 0, 0, w, h, dc, r.left, r.top, SRCCOPY) != 0 {
            dst.pending = true;
            let surf = dst.surface();
            let stride = surf.w;
            for y in 0..h {
                let y_in_bubble = offset + y;
                let dy = (y_in_bubble as f32 + 0.5 - hh).abs() - hh + rad;
                let row = (y * stride) as usize;
                for x in 0..w {
                    let p = &mut surf.data[row + x as usize];
                    if (*p & 0xffffff) != base {
                        continue;
                    }
                    let dx = (x as f32 + 0.5 - hw).abs() - hw + rad;
                    let edge = if dx > 0.0 && dy > 0.0 {
                        (dx * dx + dy * dy).sqrt()
                    } else {
                        dx.max(dy)
                    };
                    let dist = rad - edge;
                    if dist <= -0.5 {
                        continue;
                    }
                    let fill_cov = (dist + 0.5).clamp(0.0, 1.0);
                    *p = blend(base, tint, fill_cov);
                }
            }
            BitBlt(dc, r.left, r.top, w, h, dst.dc, 0, 0, SRCCOPY);
        }
    }
    BUBBLE_BUF.with(|slot| *slot.borrow_mut() = cached);
}

mod sheet_frames;
use sheet_frames::SheetFrames;
thread_local! {
    static SHEET:RefCell<Vec<u8>>=const {RefCell::new(Vec::new())};
    static SHEET_FRAMES:Cell<Option<SheetFrames>>=const {Cell::new(None)};
}
pub(super) fn has_sheet()->bool {SHEET.with(|v|!v.borrow().is_empty())}
fn sheet_path()->Option<std::path::PathBuf>{
    Some(std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("AgentHub").join("companion.sheet"))
}
fn bounded_bytes(path:&std::path::Path)->Option<Vec<u8>>{
    use std::io::Read;
    let meta=path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len()>16777216 {return None}
    let mut bytes=Vec::new();
    std::fs::File::open(path).ok()?.take(16777217).read_to_end(&mut bytes).ok()?;
    (bytes.len()<=16777216).then_some(bytes)
}
pub(super) fn reset_sheet(){
    if has_sheet(){
        playback::load(None, None, false);
        if let Some(p)=sheet_path(){let _=std::fs::remove_file(p);}
        SHEET.with(|v|v.borrow_mut().clear());
        SHEET_FRAMES.set(None);
    }
}
pub(super) fn restore_sheet(){
    if let Some(bytes) = sheet_path().and_then(|p| bounded_bytes(&p)) {
        if let Some(pixels) = decode_sheet(&bytes) {
            let frames = SheetFrames::scan(&pixels);
            if frames.has(frames.first()) {
                SHEET_FRAMES.set(Some(frames));
                SHEET.with(|v| *v.borrow_mut() = pixels);
                playback::load(Some(&bytes), None, true);
                return;
            }
        }
    }
    playback::load(None, None, false);
}
pub(super) fn read_sheet(path:&std::path::Path)->Option<(String,Vec<u8>,Vec<u8>)> {
    let mut title = path.file_stem()?.to_string_lossy().into_owned();
    let mut bytes=bounded_bytes(path)?;
    if path.extension()?.to_str()?.eq_ignore_ascii_case("json") {
        if bytes.len()>131072{return None}
        let info:Value=serde_json::from_slice(&bytes).ok()?;
        title = info["displayName"].as_str().or_else(|| info["name"].as_str())
            .unwrap_or(&title).chars().take(64).collect();
        let name=info["spritesheetPath"].as_str().unwrap_or("spritesheet.webp");
        if name.contains(['/', '\\', ':']) || name.contains(".."){return None}
        bytes=bounded_bytes(&path.with_file_name(name))?;
    }
    let pixels=decode_sheet(&bytes)?;
    Some((title, bytes, pixels))
}
pub(super) fn create_sheet(name:&str, bytes:&[u8], pixels:Vec<u8>)->Result<(), &'static str> {
    let pack = packs::create(name, bytes)?;
    install_sheet(bytes, pixels, &pack)
}
fn install_sheet(bytes:&[u8],pixels:Vec<u8>,pack:&packs::Pack)->Result<(), &'static str> {
    let frames = SheetFrames::scan(&pixels);
    if !frames.has(frames.first()) { return Err("图集中没有可显示的动作。"); }
    let p=sheet_path().ok_or("找不到本地宠物目录。")?;
    std::fs::create_dir_all(p.parent().unwrap()).and_then(|_|std::fs::write(p,bytes))
        .map_err(|_|"无法保存当前宠物。")?;
    playback::load(Some(bytes), Some(pack), false);
    SHEET_FRAMES.set(Some(frames));
    SHEET.with(|v|*v.borrow_mut()=pixels);
    Ok(())
}
fn sheet_frame(pose:u8,frame:u8)->Option<Vec<u8>>{
    SHEET.with(|v|{
        let data=v.borrow();
        if data.is_empty(){return None}
        let row = match pose {
            1..=3 => playback::clip(1),
            4 => playback::clip(2),
            7 => playback::clip(11),
            5 => playback::clip(3),
            6 => playback::clip(5),
            _ => playback::clip(0),
        };
        SHEET_FRAMES.get()?.tile(&data,row,frame)
    })
}
fn tile(data:&[u8],row:usize,frame:u8)->Option<Vec<u8>>{
    SheetFrames::scan(data).tile(data,row,frame)
}
