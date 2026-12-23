//! An immutable display list keeps Win32 paint callbacks independent of the model.
//! Metrics in this module are device independent pixels, except inside paint().
use super::*;
mod inbox;
pub(super) mod gallery;
pub(super) mod playback;
pub(super) mod studio;
use agenthub::pet::packs::{self, decode_sheet};
pub(super) mod lake;
mod rows;
pub(super) const BASE: u32 = 0x1c1c1e;
pub(super) const TILE: u32 = 0x2c2c2e;
pub(super) const WHITE: u32 = 0xf5f5f7;
pub(super) const FAINT: u32 = 0xbabac0;
pub(super) const AMBER: u32 = 0xffb340;
pub(super) const MINT: u32 = 0x63df89;
pub(super) const SKY: u32 = 0x69b4ff;
pub(super) const RED: u32 = 0xff7770;
pub(super) const BTN: u32 = 0x3a3a3c;
pub(super) const PRIMARY: u32 = 0x0066cc;
pub(super) const SELECTED: u32 = 0x545458;
pub(super) const INPUT: u32 = 0x29292c;
pub(super) const ON_COLOR: u32 = 0xffffff;
pub(super) const ON_PRIMARY: u32 = 0x101421;
pub(super) const OBSIDIAN: u32 = 0x0d0d0e;
pub(super) const PANEL_RADIUS: i32 = 25;

// Native controls and the window procedure both paint on the UI thread.
// Keep the selected palette accessible without borrowing App on reentry.
thread_local! {
    static ACTIVE_THEME: Cell<usize> = const { Cell::new(2) };
}
pub(super) fn theme() -> usize {
    ACTIVE_THEME.get()
}
pub(super) fn set_theme(value: usize) {
    ACTIVE_THEME.set(if value <= 3 { value } else { 2 });
}

thread_local! {
    pub(super) static CUSTOM: Cell<[Option<u32>;3]> = const { Cell::new([None;3]) };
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
    let [base,button,ink] = CUSTOM.get();
    if let Some(c) = button {
        match token { PRIMARY => return c, ON_PRIMARY => return contrast(c), _=>{} }
    }
    if token==WHITE {
        if let Some(c)=ink {return c}
    }
    if let Some(c)=base {
        let fg=contrast(c);
        match token {
            BASE => return c,
            TILE | INPUT | 0x252527 => return blend(c,fg,0.055),
            BTN | SELECTED | 0x38383b | 0x303339 => return blend(c,fg,0.13),
            WHITE => return fg,
            FAINT | 0xababaf | 0xc3c7ce | 0xb4baca | 0xc8c9ce | 0xdadadf => return blend(c,fg,0.82),
            _ => {}
        }
    }
    let colors = match token {
        //                       Lake       Porcelain  Twilight   Obsidian
        BASE                => [0x101c24, 0xf9fbff, 0x21212b, OBSIDIAN],
        TILE                => [0x1d303a, 0xeef2f8, 0x2e2e3b, 0x19191a],
        INPUT               => [0x20333d, 0xebf0f7, 0x21212b, 0x1c1c1d],
        BTN                 => [0x31454d, 0xdde4ee, 0x40404d, 0x242425],
        SELECTED            => [0x445860, 0xcdd9e9, 0x555566, 0x343435],
        PRIMARY             => [0xb4f4d7, 0x0067e9, 0xf5f4fc, 0xf9f9fa],
        ON_PRIMARY          => [0x10322c, ON_COLOR, 0x181923, 0x141519],
        WHITE               => [0xf7fcfb, 0x171c25, 0xfaf9ff, 0xf5f5f6],
        FAINT | 0xababaf    => [0xbacbd0, 0x535d6c, 0xc0c0d0, 0xb6b6b9],
        MINT | 0x85e989     => [0x8ce2bb, 0x096843, 0xa5e7c9, 0x9ae3bf],
        AMBER               => [0xffc47d, 0x864400, 0xffbb95, 0xffca84],
        RED                 => [0xff8f88, 0xb02c30, 0xff969a, 0xff9898],
        SKY                 => [0x9ce7d4, 0x005cbf, 0xc6c4ff, 0xb3d8ff],
        0x38383b | 0x303339 => [0x30434b, 0xd8dee7, 0x403f50, 0x303031], // divider
        0x252527            => [0x182831, 0xe9eef5, 0x282836, 0x131314], // sidebar
        0x32353d            => [0x34454e, 0xd8dee8, 0x414150, 0x39393a], // meter track
        0xdadadf            => [0xe2eeef, 0x343d4a, 0xe2e2eb, 0xe1e2e4],
        0xc3c7ce | 0xb4baca => [0xb7c9cf, 0x505b6d, 0xc3c2d5, 0xc5c6ca],
        0xc8c9ce            => [0xbacbd0, 0x4f5a68, 0xbfbecf, 0xcaccd1], // table header
        0xc1dfff            => [0xc1f3e6, 0x154c8e, 0xddd6ff, 0xd7e5ff], // inline code
        0x283240            => [0x243b44, 0xe1eaf8, 0x363448, 0x282b31],
        0x14263e            => [0x1a383d, 0xe4effc, 0x393650, 0x212d3b],
        0x38281c            => [0x3b2f24, 0xffefdc, 0x493539, 0x362a20],
        0x103329 | 0x18321f => [0x153b31, 0xdff4ed, 0x1e3a36, 0x18352d],
        0x3b2020            => [0x40262a, 0xffe8e7, 0x472a35, 0x382426],
        layout::QUOTA_RED   => [0xff7778, 0xb22c34, 0xff7778, 0xff8184],
        layout::QUOTA_YELLOW=> [0xffd45f, 0x885200, 0xffd45f, 0xffd56c],
        other => return other,
    };
    let index = base.map_or_else(theme, |c| if contrast(c)==0 {1} else {2});
    if index == 3 && matches!(token, BASE | TILE | INPUT | BTN | SELECTED | 0x252527) {
        glass::surface_tint(colors[index], preferences::glass_strength())
    } else {
        colors[index]
    }
}
// Resolve before mixing, since the resulting colour is no longer a token.
pub(super) fn mix(bg: u32, fg: u32, alpha: f32) -> u32 {
    blend(themed(bg), themed(fg), alpha) | RESOLVED
}
fn hairline() -> u32 {
    [0x39494e, 0xffffff, 0x555464, 0x414142][theme()]
}
pub(super) fn control_accent() -> u32 {
    if theme() != 3 { return SKY; }
    if CUSTOM.get()[1].is_some() { PRIMARY } else { mix(BASE, WHITE, 0.74) }
}
#[test]
fn obsidian_chrome_is_neutral_and_keeps_palette_overrides() {
    let previous = theme();
    let colors = CUSTOM.replace([None; 3]);
    set_theme(3);
    for token in [BASE, TILE, INPUT, BTN, SELECTED, 0x252527, control_accent(), hairline()] {
        let c = themed(token);
        let channels = [c >> 16, (c >> 8) & 255, c & 255];
        assert!(channels.iter().max().unwrap() - channels.iter().min().unwrap() <= 1);
    }
    CUSTOM.set([Some(0xfafafa), Some(0x0d48b3), None]);
    assert_eq!(themed(BASE), 0xfafafa);
    assert_eq!(themed(control_accent()), 0x0d48b3);
    assert_eq!(themed(WHITE), 0);
    CUSTOM.set(colors);
    set_theme(previous);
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
#[derive(PartialEq, Eq)]
struct Mask {
    dpi: i32,
    size: (i32, i32),
    islands: [(Area, i32); 1],
    strip_dx: i32,
    notch: bool,
    panel: Option<Area>,
    feather: Option<(Reveal, u8)>,
    veil: u8,
    resizing: bool,
    caps: [u32; 2],
    hairline: u32,
}

pub(super) struct Fringe {
    window: HWND,
    mask: Option<Mask>,
    origin: Option<(i32, i32)>,
    scratch: Option<Dib>,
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
        }
    }
    pub unsafe fn hide(&mut self) {
        if !self.window.is_null() && self.mask.take().is_some() {
            ShowWindow(self.window, SW_HIDE);
        }
        self.origin = None;
        self.scratch = None;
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
        let mut hues = frame.meter_hues(islands[0].0);
        let base = themed(BASE);
        let neutral = blend(base, 0x9a9aa0, 0.35);
        let caps = if frame.notch {
            [base; 2]
        } else if let Some(first) = hues.next() {
            [
                blend(base, first, 0.26),
                blend(base, hues.next_back().unwrap_or(first), 0.26),
            ]
        } else {
            [neutral; 2]
        };
        let panel = frame.visible_panel(amount);
        let feather = panel.filter(|_| amount < 1.).map(|area| {
            let edge = Reveal::from_strip(frame.strip, area);
            let alpha = (225. * ((1. - amount) * 5.).min(1.)).round() as u8;
            (edge, alpha)
        });
        Self {
            dpi: frame.dpi,
            size: (px(frame.dpi, frame.width), px(frame.dpi, frame.height)),
            islands,
            strip_dx: frame.strip_dx,
            notch: frame.notch,
            panel,
            feather,
            veil: frame.veil,
            resizing: frame.reflow.is_some(),
            caps,
            hairline: hairline(),
        }
    }
    unsafe fn raster(&self, surf: &mut Surface<'_>) -> HRGN {
        let region = CreateRectRgn(0, 0, 0, 0);
        if region.is_null() {
            return region;
        }
        let band = CreateRectRgn(0, 0, 0, 0);
        let mut valid = !band.is_null();
        for (index, (area, radius)) in self
            .islands
            .into_iter()
            .chain(self.panel.map(|a| (a, PANEL_RADIUS)))
            .enumerate()
        {
            let mut rect = area.scaled(self.dpi);
            if index == 0 { OffsetRect(&mut rect, self.strip_dx, 0); }
            let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
            let colors = match index {
                0 => self.caps,

                _ => [self.hairline; 2],
            };
            outline::rounded(
                w,
                h,
                px(self.dpi, radius),
                |inset, top| {
                    valid = valid
                        && SetRectRgn(
                            band,
                            rect.left + inset,
                            if self.notch && index == 0 {
                                rect.top
                            } else {
                                rect.top + top
                            },
                            rect.right - inset,
                            rect.bottom - top,
                        ) != 0
                        && CombineRgn(region, region, band, RGN_OR) != RGN_ERROR;
                },
                |dx, dy, a| {
                    if self.notch && index == 0 && dy < h / 2 {
                        return;
                    }
                    let (x, y) = (rect.left + dx, rect.top + dy);
                    if (0..surf.w).contains(&x) && (0..surf.h).contains(&y) {
                        let trailing = if w >= h { 2 * dx >= w } else { 2 * dy >= h };
                        surf.data[(y * surf.w + x) as usize] =
                            outline::premultiply(colors[trailing as usize], a);
                    }
                },
            );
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
    // The existing click-through plane tints only the panel's opaque spans.
    // The strip, gap, antialiased corners and the desktop remain untouched.
    fn shade_panel(&self, surf: &mut Surface<'_>) {
        let Some(area) = self.panel.filter(|_| self.veil > 0) else { return };
        let r = area.scaled(self.dpi);
        if r.left < 0 || r.top < 0 || r.right > surf.w || r.bottom > surf.h { return; }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let ink = outline::premultiply(themed(BASE), self.veil);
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
        let r = area.scaled(self.dpi);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let (span, length) = if edge.horizontal() { (h, w) } else { (w, h) };
        let depth = px(self.dpi, 28).min(length);
        if depth <= 0 || span <= 0 || alpha == 0
            || r.left < 0 || r.top < 0 || r.right > surf.w || r.bottom > surf.h
        {
            return;
        }
        // Use the exact same coverage rules as the GDI region so that
        // even the first tiny frame has no square corners or halo.
        let mut insets = vec![span; depth as usize];
        outline::rounded(span, length, px(self.dpi, PANEL_RADIUS), |inset, top| {
            let end = (length - top).min(depth);
            if top < end {
                insets[top as usize..end as usize].fill(inset);
            }
        }, |_, _, _| {});
        let base = themed(BASE);
        for (i, inset) in insets.into_iter().enumerate() {
            if inset * 2 >= span { continue; }
            let t = 1. - i as f32 / depth as f32;
            let edge_alpha = f32::from(alpha) * t * t * (3. - 2. * t);
            let ink = outline::premultiply(base,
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
        // Avoid creating a full-size bitmap and DC at every animation tick.
        // Reallocate on DPI/layout changes and release on the resting frame.
        let mut dst = match fringe.scratch.take() {
            Some(mut dib) if (dib.width, dib.height) == self.size => {
                dib.surface().data.fill(0);
                dib
            }
            _ => match Dib::new(cx, cy, 0) {
                Some(dib) => dib,
                None => return false,
            },
        };
        let region = self.raster(&mut dst.surface());
        if region.is_null() {
            return false;
        }
        self.shade_panel(&mut dst.surface());
        self.soften_edge(&mut dst.surface());
        // UpdateLayeredWindow copies the pixels before returning.
        if UpdateLayeredWindow(
            fringe.window,
            null_mut(),
            &POINT { x, y },
            &SIZE { cx, cy },
            dst.dc,
            &POINT::default(),
            0,
            &EDGE_BLEND,
            ULW_ALPHA,
        ) == 0
            || SetWindowRgn(owner, region, 0) == 0
        {
            DeleteObject(region);
            return false;
        }
        if self.feather.is_some() || self.veil > 0 || self.resizing {
            fringe.scratch = Some(dst);
        }
        true
    }
}

#[derive(PartialEq)]
enum Op {
    SettingsSurface(Area),
    Fill(Area, i32, u32),
    Text(Area, String, i32, u32, bool),
    Badge(Area, i32, u32),
    Glyph(Area, &'static str, u32),
    Otter(Area),
    Sprite(Area, Vec<u8>),
    Logo(Area, &'static [u8]),
}
impl Op {
    fn area(&self) -> Area {
        match self {
            Self::SettingsSurface(a)
            | Self::Fill(a, ..)
            | Self::Text(a, ..)
            | Self::Badge(a, ..)
            | Self::Glyph(a, ..)
            | Self::Otter(a)
            | Self::Sprite(a, ..)
            | Self::Logo(a, ..) => *a,
        }
    }
}
#[derive(Default)]
pub(super) struct Frame {
    pub dpi: i32,
    pub width: i32,
    pub height: i32,
    pub strip: Area,
    pub strip_dx: i32,
    pub lead_tint: Option<u32>,
    pub card_tint: Option<u32>,
    inbox: Vec<inbox::Inbox>,
    pub notch: bool,
    pub material: usize,
    rows: Option<rows::Rows>,
    pub cue: attention::Cue,
    pub panel: Option<Area>,
    reflow: Option<Area>,
    veil: u8,
    pub cover: Option<Area>,
    pub input: Option<Area>,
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
            material: theme(),
            ..Self::default()
        }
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
        if self.dpi == 0 {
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
        if self.strip.3 > self.strip.2 {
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

    /// Meter previews change only the footer while the panel is open.
    /// Compare display operations, including removed items, instead of
    /// invalidating the full window on a model tick or preview change.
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
        let common = self
            .ops
            .iter()
            .zip(&old.ops)
            .take_while(|(a, b)| a == b)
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
        if old.lead_tint != self.lead_tint || dirty.clone().any(|op| matches!(op, Op::Badge(..))) {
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
    pub fn text(&mut self, r: Area, s: impl Into<String>, n: i32, col: u32) {
        self.ops.push(Op::Text(r, s.into(), n, col, false))
    }
    pub fn center(&mut self, r: Area, s: impl Into<String>, n: i32, col: u32) {
        self.ops.push(Op::Text(r, s.into(), n, col, true))
    }
    pub fn button(&mut self, r: Area, s: impl Into<String>, col: u32, bg: u32, c: Cmd) {
        let primary = bg == PRIMARY || (bg == MINT && col == BASE);
        self.fill(r, (r.3 / 2).min(10), if primary { PRIMARY } else { bg });
        self.center(r, s, if primary { -13 } else { 13 }, if primary { ON_PRIMARY } else { col });
        self.hit(r, c);
    }
    pub fn glyph(&mut self, r: Area, name: &'static str, col: u32) {
        self.ops.push(Op::Glyph(r, name, col));
    }
    pub fn ring(&mut self, r: Area, v: i32, col: u32) {
        self.ops.push(Op::Badge(r, v, col))
    }
    pub fn logo(&mut self, r: Area, agent: &str, ring: bool) {
        if agent=="ZCode" && contrast(themed(BASE))==0 {
            self.fill(r,r.2.min(r.3)/2,RESOLVED|0x23262e);
        }
        let data: &'static [u8] = match (agent, ring) {
            ("Codex", true) => include_bytes!("../../assets/icons/codex-ring.bmp"),
            ("Codex", false) => include_bytes!("../../assets/icons/codex-card.bmp"),
            ("Claude Code", true) => include_bytes!("../../assets/icons/claude-ring.bmp"),
            ("Claude Code", false) => include_bytes!("../../assets/icons/claude-card.bmp"),
            ("Antigravity", true) => include_bytes!("../../assets/icons/antigravity-ring.bmp"),
            ("Antigravity", false) => include_bytes!("../../assets/icons/antigravity-card.bmp"),
            ("ZCode", true) => include_bytes!("../../assets/icons/zcode-ring.bmp"),
            ("ZCode", false) => include_bytes!("../../assets/icons/zcode-card.bmp"),
            _ => {
                let label = OBSERVED.iter().find(|(name, _)| *name == agent).map_or("AI", |(_, label)| *label);
                self.center(r, label, -(r.2 / 2).clamp(9, 14), SKY);
                return;
            }
        };
        self.ops.push(Op::Logo(r, data))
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
            self.strip,
            if self.notch {
                15
            } else {
                self.strip.2.min(self.strip.3) / 2
            },
        )]
    }
    // Lay out controls once at the new size. Only the outer region follows
    // the height curve. Reserve the larger extent before caching the bitmap.
    pub fn present_panel(&mut self, height: i32, veil: u8) {
        self.veil = veil;
        self.reflow = self.panel.filter(|p| p.3 != height && height > 0).map(|panel| {
            let Area(x, y, w, h) = panel;
            let top = match Reveal::from_strip(self.strip, panel) {
                Reveal::Down => y,
                Reveal::Up => y + h - height,
                Reveal::Left | Reveal::Right => y + (h + 1) / 2 - (height + 1) / 2,
            };
            Area(x, top, w, height)
        });
        if let Some(Area(_, y, _, h)) = self.reflow {
            self.height = self.height.max(y + h);
        }
    }
    pub(super) fn visible_panel(&self, amount: f32) -> Option<Area> {
        let panel @ Area(x, y, w, h) = self.reflow.or(self.panel)?;
        if amount <= 0. {
            return None;
        }
        if amount >= 1. {
            return Some(panel);
        }
        let edge = Reveal::from_strip(self.strip, panel);
        // Grow out of the actual anchor, including off-centre free strips.
        // The cross-axis settles first so lines stop being clipped sideways.
        let spread = |origin: i32, size: i32, center: i32| {
            let pivot = (center - origin).clamp(0, size);
            let inset = 0.10 * (1. - amount).powi(3);
            let left = (pivot as f32 * inset).round() as i32;
            let right = ((size - pivot) as f32 * inset).round() as i32;
            (origin + left, size - left - right)
        };
        let area = if edge.horizontal() {
            let width = (w as f32 * amount).round() as i32;
            let (y, height) = spread(y, h, self.strip.1 + self.strip.3 / 2);
            Area(if edge == Reveal::Left { x + w - width } else { x }, y, width, height)
        } else {
            let (x, width) = spread(x, w, self.strip.0 + self.strip.2 / 2);
            let height = (h as f32 * amount).round() as i32;
            Area(x, if edge == Reveal::Up { y + h - height } else { y }, width, height)
        };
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
        if self.notch {
            let r = self.strip_bounds();
            let top = CreateRectRgn(r.left, r.top, r.right, (r.top + r.bottom) / 2);
            if !top.is_null() {
                CombineRgn(h, h, top, RGN_OR);
                DeleteObject(top);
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
    unsafe fn render(&self, dst: &mut Dib, pet: bool) {
        let d = self.dpi;
        let mut surf = dst.surface();
        if !pet {
            let [(meter, _)] = self.islands();
            let hues: Vec<_> = self.meter_hues(meter).collect();
            if self.notch {
                let mut b = self.strip_bounds();
                b.top -= px(d, 16);
                surf.round(b, px(d, 15), themed(BASE));
            } else {
                surf.pill(self.strip_bounds(), d, &hues);
            }
            if let Some(ink) = self.lead_tint.filter(|_| self.cue.radius > 0) {
                surf.rim(self.strip_bounds(), d, self.notch, ink, self.cue);
            }
            if let Some(a) = self.panel {
                let mut r = a.scaled(d);
                surf.round(r, px(d, PANEL_RADIUS), hairline());
                InflateRect(&mut r, -1, -1);
                surf.round(r, px(d, PANEL_RADIUS) - 1, themed(BASE));
                if theme() == 3 {
                    // Blend back into the native editor or scroll sheet without
                    // changing the cached text pixels or scrolling the lighting.
                    let chat = self.chat.map_or(r.bottom, |a| a.scaled(d).top);
                    let end = self.rows.as_ref().map_or(chat, |rows| rows.top(d).min(chat));
                    lake::glass(&mut surf, r, end);
                } else if CUSTOM.get()[0].is_some() { /* solid background */ } else if let Some(cover) = self.cover.filter(|_| theme() == 0) {
                    lake::paint(&mut surf, cover.scaled(d), d);
                } else {
                    // Both the scroll sheet and native RichEdit own opaque
                    // backgrounds. Fade to their exact colour *before* either
                    // surface starts, including fractional-DPI pixel rounding.
                    let chat = self.chat.map_or(r.bottom, |a| a.scaled(d).top);
                    let end = self.rows.as_ref().map_or(chat, |rows| rows.top(d).min(chat));
                    let hue = self.card_tint.or(self.lead_tint);
                    let weight = if self.rows.is_some() || self.chat.is_some() { 0.48 } else { 1. };
                    surf.ambient(r, end.min(r.top + px(d, 220)), hue, weight);
                }
            }
        }
        if let Some(rows) = &self.rows {
            rows.paint(dst.dc, d);
            dst.pending = true;
        }
        Self::paint_ops(dst, d, &self.ops);
        if !pet {
            self.draw_inbox(dst, self.cue);
        }
        for (idx, focus) in [(self.paint_hover(), false), (self.focus, true)] {
            if let Some((area, cmd)) = idx.and_then(|i| self.hits.get(i)) {
                if matches!(cmd, Cmd::Toggle) {
                    continue;
                }
                let mut r = area.scaled(d);
                InflateRect(&mut r, -1, -1);
                dst.surface().highlight(r, focus, d);
            }
        }
    }
    unsafe fn paint_ops(dst: &mut Dib, d: i32, ops: &[Op]) {
        let mut fonts = HashMap::new();
        let dc = dst.dc;
        SetBkMode(dc, TRANSPARENT as i32);
        for op in ops {
            match op {
                Op::SettingsSurface(a) => {
                    let r = a.scaled(d);
                    let mut surf = dst.surface();
                    surf.round(r, 0, themed(BASE));
                    if theme() == 3 { lake::glass(&mut surf, r, r.bottom); }
                }
                Op::Fill(a, r, c) => dst.surface().round(a.scaled(d), px(d, *r), themed(*c)),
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
                Op::Badge(a, v, c) => dst.surface().ring(a.scaled(d), *v, themed(*c), d),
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
            } else if let Some(mut dst) = Dib::new(w, h, if pet { KEY } else { 0x101116 }) {
                self.render(&mut dst, pet);
                if matches!(self.ops.first(), Some(Op::SettingsSurface(_))) {
                    glass::settings_pixels(dst.surface().data);
                }
                blit(&dst);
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
        let edge = Reveal::from_strip(self.strip, Area(x, y, w, h));
        let (front, back) = if !edge.horizontal() {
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
                let gap = if edge.horizontal() {
                    (sx + sw / 2, sy + sh + 4)
                } else {
                    (sx + sw + 4, sy + sh / 2)
                };
                let check = |region: HRGN| {
                    if region.is_null() {
                        return false;
                    }
                    let inside = |(x, y)| PtInRegion(region, px(self.dpi, x), px(self.dpi, y)) != 0;
                    inside(front) == a
                        && inside(back) == b
                        && !inside(gap)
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

    /// Sample the actual meter pixels, including an empty arc with no label.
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
                Op::Badge(r, p, color)
                    if *p == percent && *color == ink && self.strip.contains(r.0, r.1) =>
                {
                    Some(*r)
                }
                _ => None,
            }) else {
                return false;
            };
            let x = px(self.dpi, r.0 + r.2 - 4);
            let y = px(self.dpi, r.1 + r.3 - 4);
            let suffix = format!("{percent}%");
            let labelled = self.ops.iter().any(|op| {
                matches!(op, Op::Text(r, text, _, color, _)
                if *color == ink && self.strip.contains(r.0, r.1) && text.ends_with(&suffix))
            });
            if labelled != numbers || pixels.data.get((y * w + x) as usize) != Some(&themed(ink)) {
                return false;
            }
        }
        true
    }
    /// Use the actual display list and native child controls for CI snapshots.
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
        if name == "agenthub-edges.bmp" {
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
    // Keep the interface in the Windows UI family. Request the actual
    // semibold face for headings instead of synthesizing a heavy outline.
    let family = match (latin, size < 0) {
        (true, true) => "Segoe UI Semibold",
        (true, false) => "Segoe UI",
        _ => "Microsoft YaHei UI",
    };
    CreateFontW(
        -px(d, size.abs()),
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
    // Lighting is sampled only within the header. Compute a local wash
    // along the top, then attenuate it to a solid body with zero end slope.
    fn ambient(&mut self, r: RECT, end: i32, hue: Option<u32>, weight: f32) {
        let end = end.min(r.bottom);
        if end <= r.top || r.right <= r.left {
            return;
        }
        let base = themed(BASE);
        let variant = theme();
        let (top, tint, strength) = match variant {
            0 => (0x172b33, 0x47debe, 0.13),
            1 => (0xffffff, 0x7eaff5, 0.12),
            _ => (0x29293a, 0xb295f3, 0.34),
        };
        let accent = blend(tint, hue.unwrap_or(tint), 0.58);
        let from = r.left.max(0);
        let to = r.right.min(self.w);
        if from >= to { return; }
        let header: Vec<_> = (from..to).map(|x| {
            let u = (x - r.left) as f32 / (r.right - r.left) as f32;
            let glow = (1. - ((u - 0.09) * 1.75).powi(2)).max(0.);
            let wash = blend(top, accent, glow.powi(3) * strength);
            if variant == 2 {
                blend(wash, 0xf38b86, 0.32 * (1. - 3. * u).max(0.).powi(2))
            } else {
                wash
            }
        }).collect();
        for y in r.top.max(0)..end.min(self.h) {
            let t = (y - r.top) as f32 / (end - r.top) as f32;
            let intensity = weight * (1. - t).powi(2) * (1. + 2. * t);
            let offset = (y * self.w + from) as usize;
            for (pixel, &color) in self.data[offset..offset + header.len()].iter_mut().zip(&header) {
                if *pixel == base {
                    *pixel = blend(base, color, intensity);
                }
            }
        }
    }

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
    // Inset light follows the meter order on both axes. No extra layered
    // windows or animation timer. Unknown readings produce a neutral outline.
    fn pill(&mut self, r: RECT, dpi: i32, hues: &[u32]) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let (length, breadth) = (w.max(h), w.min(h));
        let base = themed(BASE);
        let radius = breadth as f32 / 2.;
        let scale = dpi as f32 / 96.;
        for i in 0..length {
            let p = i as f32 + 0.5;
            let dx = (radius - p).max(p + radius - length as f32).max(0.);
            let (hue, strength) = if hues.is_empty() {
                (0x9a9aa0, 0.35)
            } else {
                let at = (p * hues.len() as f32 / length as f32 - 0.5).max(0.);
                let idx = at as usize;
                let t = at.fract();
                let a = hues[idx];
                let b = hues.get(idx + 1).copied().unwrap_or(a);
                (blend(a, b, t * t * (3. - 2. * t)), 0.26)
            };
            for j in 0..breadth {
                let (x, y) = if w >= h {
                    (i + r.left, j + r.top)
                } else {
                    (j + r.left, i + r.top)
                };
                if x < 0 || y < 0 || x >= self.w || y >= self.h {
                    continue;
                }
                let dy = (j as f32 + 0.5 - radius).abs();
                let edge = radius
                    - if dx == 0. {
                        dy
                    } else {
                        (dx * dx + dy * dy).sqrt()
                    };
                let pixel = &mut self.data[(y * self.w + x) as usize];
                if edge >= 6. * scale {
                    *pixel = base;
                } else if edge > -0.5 {
                    let t = 1. - (edge / scale).clamp(0., 6.) / 6.;
                    let tint = blend(base, hue, strength * t * t * t);
                    *pixel = blend(*pixel, tint, edge + 0.5);
                }
            }
        }
    }
    // Signed distance to the inside edge. Fade toward the centre without
    // scaling the strip, its labels, or the opaque input region.
    fn rim(&mut self, r: RECT, dpi: i32, notch: bool, ink: u32, cue: attention::Cue) {
        let level = cue.rim as f32 / 255.;
        let scale = dpi as f32 / 96.;
        let spread = scale * cue.radius as f32 * (0.52 + 0.48 * level);
        let radius = if notch {
            15. * scale
        } else {
            (r.right - r.left).min(r.bottom - r.top) as f32 / 2.
        };
        for y in r.top.max(0)..r.bottom.min(self.h) {
            let dy = if notch {
                r.bottom - y - 1
            } else {
                (r.bottom - y - 1).min(y - r.top)
            };
            let dy = radius - dy as f32 - 0.5;
            for x in r.left.max(0)..r.right.min(self.w) {
                let dx = radius - (x - r.left).min(r.right - x - 1) as f32 - 0.5;
                let inset = radius
                    - if dx > 0. && dy > 0. {
                        (dx * dx + dy * dy).sqrt()
                    } else {
                        dx.max(dy)
                    };
                if inset < 0. || inset >= spread {
                    continue;
                }
                let falloff = 1. - inset / spread;
                let alpha = (0.12 + level * 0.39) * falloff * falloff
                    + if notch {0.} else {(0.08 + level * 0.24) * (1. - inset / (scale * 1.6)).max(0.)};
                let pixel = &mut self.data[(y * self.w + x) as usize];
                let u = (x-r.left) as f32 / (r.right-r.left).max(1) as f32;
                let glint = (1.0 - (u - 0.15 - 0.7 * level).abs() * 3.0).max(0.);
                *pixel = blend(*pixel, blend(ink, WHITE, 0.28 * glint), alpha * (0.72 + 0.48 * glint));
            }
        }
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
    fn highlight(&mut self, r: RECT, focus: bool, dpi: i32) {
        let highlight = themed(WHITE);
        let selection = themed(SKY);
        let half_w = (r.right - r.left) as f32 / 2.;
        let half_h = (r.bottom - r.top) as f32 / 2.;
        let rad = half_h.min(half_w).min(px(dpi, 13) as f32);
        let line = if focus {
            (dpi as f32 / 64.).max(1.5)
        } else {
            1.
        };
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
                if !focus && dist > 0. {
                    *p = blend(*p, highlight, 0.057);
                }
                let a = (line * 0.5 + 0.5 - (dist - line * 0.5).abs()).min(1.);
                *p = if focus {
                    blend(*p, selection, a)
                } else {
                    blend(*p, highlight, a * 0.105)
                };
            }
        }
    }
    fn ring(&mut self, r: RECT, n: i32, col: u32, dpi: i32) {
        let cx = (r.left + r.right) as f32 * 0.5;
        let cy = (r.top + r.bottom) as f32 * 0.5;
        let pen = (dpi as f32 / 96.).max(0.75);
        let rad = (r.right - r.left).min(r.bottom - r.top) as f32 * 0.5 - pen;
        let track = themed(0x32353d);
        let sweep = std::f32::consts::TAU * n.clamp(0, 100) as f32 / 100.;
        let (ex, ey) = (sweep.sin() * rad, -sweep.cos() * rad);
        for y in r.top.max(0)..r.bottom.min(self.h) {
            let dy = y as f32 + 0.5 - cy;
            for x in r.left.max(0)..r.right.min(self.w) {
                let dx = x as f32 + 0.5 - cx;
                let dist = ((dx * dx + dy * dy).sqrt() - rad).abs();
                let a = pen + 0.5 - dist;
                if a <= 0. {
                    continue;
                }
                let p = &mut self.data[(y * self.w + x) as usize];
                let mut color = track;
                if n > 0 {
                    let angle = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU);
                    if angle <= sweep {
                        color = col;
                    } else {
                        let end = (dx - ex) * (dx - ex) + (dy - ey) * (dy - ey);
                        let start = dx * dx + (dy + rad) * (dy + rad);
                        color = blend(color, col, pen + 0.5 - end.min(start).sqrt());
                    }
                }
                *p = blend(*p, color, a);
            }
        }
    }
    // Source artwork was matted onto the original card and ring colors.
    // Remove that flat background while box-filtering to the actual DPI.
    fn logo(&mut self, r: RECT, bmp: &[u8], side: i32) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return;
        }
        let source = |xx: i32, yy: i32| {
            let i = (54 + 3 * ((side - 1 - yy) * side + xx)) as usize;
            [bmp[i] as u32, bmp[i + 1] as u32, bmp[i + 2] as u32]
        };
        let matte = source(0, 0);
        for y in r.top.max(0)..r.bottom.min(self.h) {
            let y0 = (y - r.top) * side / h;
            let y1 = (((y + 1 - r.top) * side) / h).max(y0 + 1);
            for x in r.left.max(0)..r.right.min(self.w) {
                let x0 = (x - r.left) * side / w;
                let x1 = (((x + 1 - r.left) * side) / w).max(x0 + 1);
                let p = &mut self.data[(y * self.w + x) as usize];
                let bg = [*p & 255, (*p >> 8) & 255, (*p >> 16) & 255];
                let mut sum = [0u32; 3];
                for yy in y0..y1 {
                    for xx in x0..x1 {
                        let sample = source(xx, yy);
                        let color = if sample == matte { bg } else { sample };
                        for (s, c) in sum.iter_mut().zip(color) {
                            *s += c;
                        }
                    }
                }
                let k = ((x1 - x0) * (y1 - y0)) as u32;
                *p = (sum[2] / k) << 16 | (sum[1] / k) << 8 | (sum[0] / k);
            }
        }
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
        let panel = Area(64, 64, 160, 120);
        for (strip, edge) in [
            (Area(64, 12, 54, 44), Reveal::Down),
            (Area(170, 192, 54, 44), Reveal::Up),
            (Area(0, 97, 56, 54), Reveal::Right),
            (Area(232, 97, 56, 54), Reveal::Left),
        ] {
            let frame = Frame::with_size(120, 288, 236, strip, Some(panel));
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
    fn native_theme_surfaces_are_legible_and_blended_once() {
        let saved = theme();
        let luminance = |rgb: u32| {
            let channel = |shift: u32| {
                let v = ((rgb >> shift) & 255) as f32 / 255.;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        };
        for id in 0..4 {
            set_theme(id);
            assert_eq!(Frame::with_size(96, 1, 1, Area::default(), None).material, id);
            for (fg, bg) in [
                (WHITE, BASE), (WHITE, TILE), (WHITE, INPUT), (WHITE, SELECTED),
                (FAINT, TILE), (SKY, TILE), (MINT, BASE), (AMBER, BASE),
                (RED, BASE), (ON_PRIMARY, PRIMARY), (0xc1dfff, 0x283240),
            ] {
                let a = luminance(themed(fg));
                let b = luminance(themed(bg));
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(contrast >= 4.5, "theme {id}, {fg:x} on {bg:x}: {contrast}");
            }
            assert_eq!(themed(mix(TILE, SKY, 0.25)), blend(themed(TILE), themed(SKY), 0.25));
            assert_eq!(themed(ON_COLOR), 0xffffff);
            assert_eq!(themed(0x782622), 0x782622);
        }
        set_theme(usize::MAX);
        assert_eq!(theme(), 2);
        set_theme(saved);
    }

    #[test]
    fn header_light_fades_before_the_native_transcript() {
        let saved = theme();
        for id in 0..4 {
            set_theme(id);
            let base = themed(BASE);
            let mut pixels = [base; 80 * 50];
            pixels[0] = KEY;
            let mut surf = Surface { w: 80, h: 50, data: &mut pixels };
            surf.ambient(Area(0, 0, 80, 50).scaled(96), 24, Some(0xb2a0ff), 1.);
            assert_eq!(pixels[0], KEY);
            assert_ne!(pixels[5], base);
            assert_ne!(pixels[5], pixels[75]);
            assert!(pixels[24 * 80..].iter().all(|&p| p == base));
        }
        set_theme(saved);
    }

    #[test]
    fn list_material_meets_the_opaque_scroll_sheet_without_a_colour_step() {
        let saved = theme();
        for id in 0..4 {
            set_theme(id);
            for dpi in [96, 120, 144, 168, 192] {
                let panel = Area(0, 53, 176, 142);
                let viewport = Area(1, 53 + 51, 174, 54);
                let mut frame = Frame::with_size(dpi, 176, 195, Area(16, 0, 144, 44), Some(panel));
                frame.rows(viewport, Frame::default(), 0, 0);
                // Render only a blank row sheet in memory. A cropped header
                // without the fade would leave a visible band on this edge.
                let mut dst = unsafe { Dib::new(px(dpi, 176), px(dpi, 195), KEY).unwrap() };
                unsafe { frame.render(&mut dst, false) };
                let surface = dst.surface();
                let edge = viewport.scaled(dpi).top;
                for y in [edge - 1, edge] {
                    for x in [24, 87, 151] {
                        let pixel = surface.data[(y * surface.w + px(dpi, x)) as usize];
                        assert_eq!(pixel & 0xffffff, themed(BASE), "theme {id} dpi {dpi}");
                    }
                }
            }
        }
        set_theme(saved);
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
    fn rounded_meters_preserve_the_logo_and_report_progress_monotonically() {
        for dpi in [96, 120, 144, 192] {
            let dim = px(dpi, 28);
            let mut pixels = vec![BASE; (dim * dim) as usize];
            let mut surf = Surface {
                w: dim,
                h: dim,
                data: &mut pixels,
            };
            let mut previous = 0;
            for value in [0, 10, 25, 50, 75, 100] {
                surf.data.fill(BASE);
                surf.ring(Area(0, 0, 28, 28).scaled(dpi), value, MINT, dpi);
                assert_eq!(surf.data[((dim / 2) * dim + dim / 2) as usize], BASE);
                let bright = surf.data.iter().filter(|&&c| c == MINT).count();
                if value == 0 {
                    assert_eq!(bright, 0);
                } else {
                    assert!(bright > previous);
                }
                previous = bright;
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
        // Along either dock the first meter's color stays at the leading end.
        surf.pill(Area(0, 0, 32, 10).scaled(96), 96, &[MINT, AMBER]);
        let colors = [surf.data[8], surf.data[23]];
        assert_ne!(colors[0], colors[1]);
        surf.pill(Area(0, 0, 10, 32).scaled(96), 96, &[MINT, AMBER]);
        assert_eq!(colors, [surf.data[8 * 32], surf.data[23 * 32]]);
        surf.round(Area(-2, -2, 24, 24).scaled(144), 20, MINT);
        assert_eq!(surf.data[16 * 32 + 16], MINT);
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

pub(super) unsafe fn process_arrow(dc:HDC,x:i32,y:i32,d:i32,open:bool,over:bool) {
    let edge=px(d,12);
    if let Some(mut dib)=Dib::new(edge,edge,themed(BASE)){
        dib.surface().glyph(Area(0,0,12,12).scaled(d),if open{"down"}else{"right"},themed(if over{WHITE}else{FAINT}));
        BitBlt(dc,x,y,edge,edge,dib.dc,0,0,SRCCOPY);
    }
}

pub(super) unsafe fn process_rail(dc:HDC,x:i32,top:i32,bottom:i32,d:i32) {
    let brush=GetStockObject(DC_BRUSH) as HBRUSH;
    let width=px(d,1).max(1);
    let dot=px(d,2);
    let mid=top+px(d,8);
    SetDCBrushColor(dc,rgb(themed(mix(BASE,FAINT,0.30))));
    FillRect(dc,&RECT{left:x,top:mid,right:x+width,bottom},brush);
    SetDCBrushColor(dc,rgb(themed(FAINT)));
    let old=SelectObject(dc,brush);
    let pen=SelectObject(dc,GetStockObject(NULL_PEN));
    Ellipse(dc,x-dot,mid-dot,x+dot+1,mid+dot+1);
    SelectObject(dc,pen);
    SelectObject(dc,old);
}

pub(super) unsafe fn chat_avatar(dc:HDC,x:i32,y:i32,d:i32,mine:bool,agent:&str) {
    let side=px(d,28);
    let Some(mut dst)=Dib::new(side,side,themed(BASE)) else{return};
    let a=Area(0,0,28,28);
    let mut f=Frame::with_size(d,28,28,a,None);
    if mine {f.sprite(a,0,0)} else {f.logo(Area(2,2,24,24),agent,false)}
    f.render(&mut dst,true);
    BitBlt(dc,x,y,side,side,dst.dc,0,0,SRCCOPY);
}
pub(super) unsafe fn message_surface(dc:HDC,r:RECT,d:i32,mine:bool,height:i32) {
    let top=r.top.max(0);
    let bottom=r.bottom.min(height);
    // Keep allocations bounded by the viewport even for long markdown answers.
    let span=r.bottom-r.top;
    let original_top=r.top;
    let r=RECT{top,bottom,..r};
    let (w,h)=(r.right-r.left,r.bottom-r.top);
    let base=themed(BASE);
    let Some(mut dst)=Dib::new(w,h,base) else{return};
    if BitBlt(dst.dc,0,0,w,h,dc,r.left,r.top,SRCCOPY)==0{return}
    dst.pending=true;
    let surf=dst.surface();
    // Use the same theme surface as cards. Respect a custom button tint on outgoing replies.
    let tint=if mine {blend(base,CUSTOM.get()[1].unwrap_or_else(||themed(SKY)),0.17)}else{themed(TILE)};
    let radius=px(d,12).min(span/2).min(w/2);
    let offset=top-original_top;
    for y in 0..h {
        let y_in_bubble=offset+y;
        let dy=(radius-y_in_bubble.min(span-1-y_in_bubble)).max(0);
        let inset=radius-((radius*radius-dy*dy) as f32).sqrt() as i32;
        for p in &mut surf.data[(y*w+inset) as usize..((y+1)*w-inset) as usize] {
            if *p & 0xffffff == base {*p=tint}
        }
    }
    BitBlt(dc,r.left,r.top,w,h,dst.dc,0,0,SRCCOPY);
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
