//! An immutable display list keeps Win32 paint callbacks independent of the model.
//! Metrics in this module are device independent pixels, except inside paint().
use super::*;
pub(super) const BASE: u32 = 0x09090b;
pub(super) const TILE: u32 = 0x17171a;
pub(super) const WHITE: u32 = 0xf5f5fa;
pub(super) const FAINT: u32 = 0xababb8;
pub(super) const AMBER: u32 = 0xffbd71;
pub(super) const MINT: u32 = 0x67dfb2;
pub(super) const SKY: u32 = 0xaacbff;
pub(super) const RED: u32 = 0xff978e;
pub(super) const BTN: u32 = 0x2a2a31;
pub(super) const INPUT: u32 = 0x101014;
pub(super) const KEY: u32 = 0xff00ff;
pub(super) const fn rgb(hex: u32) -> u32 {
    (hex >> 16) | (hex & 0xff00) | ((hex & 255) << 16)
}
pub(super) fn px(d: i32, x: i32) -> i32 {
    (d * x + 48) / 96
}

#[derive(Default, Copy, Clone)]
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
enum Op {
    Fill(Area, i32, u32),
    Text(Area, String, i32, u32, bool),
    Badge(Area, i32, u32),
    Otter(Area),
    Logo(Area, &'static [u8]),
}
#[derive(Default)]
pub(super) struct Frame {
    pub dpi: i32,
    pub width: i32,
    pub height: i32,
    pub strip: Area,
    pub panel: Option<Area>,
    pub input: Option<Area>,
    pub detail: Option<(Area, String)>,
    pub hits: Vec<(Area, Cmd)>,
    ops: Vec<Op>,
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
            ..Self::default()
        }
    }
    pub fn hit(&mut self, area: Area, c: Cmd) {
        self.hits.push((area, c))
    }
    pub fn at(&self, x: i32, y: i32) -> Option<usize> {
        if self.dpi == 0 {
            return None;
        }
        self.hits
            .iter()
            .rposition(|(a, _)| a.contains(x * 96 / self.dpi, y * 96 / self.dpi))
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
        self.fill(r, 8, bg);
        self.center(r, s, 13, col);
        self.hit(r, c);
    }
    pub fn ring(&mut self, r: Area, v: i32, col: u32) {
        self.ops.push(Op::Badge(r, v, col))
    }
    pub fn logo(&mut self, r: Area, agent: &str, ring: bool) {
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
                self.center(r, "AI", -12, WHITE);
                return;
            }
        };
        self.ops.push(Op::Logo(r, data))
    }
    pub fn otter(&mut self, r: Area) {
        self.ops.push(Op::Otter(r))
    }
    pub unsafe fn region(&self, hwnd: HWND) {
        let d = self.dpi;
        let shape = |a: Area, n: i32| {
            let r = a.scaled(d);
            CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, px(d, n), px(d, n))
        };
        let h = shape(self.strip, 48);
        if let Some(p) = self.panel {
            let b = shape(p, 43);
            CombineRgn(h, h, b, RGN_OR);
            DeleteObject(b);
        }
        // SetWindowRgn transfers ownership on success.
        if SetWindowRgn(hwnd, h, 0) == 0 {
            DeleteObject(h);
        }
    }
    unsafe fn render(&self, dc: HDC, pet: bool) {
        let d = self.dpi;
        let mut fonts = HashMap::new();
        SetBkMode(dc, TRANSPARENT as i32);
        rect(
            dc,
            Area(0, 0, self.width, self.height).scaled(d),
            0,
            if pet { KEY } else { BASE },
        );
        for item in &self.ops {
            match item {
                Op::Fill(a, r, c) => rect(dc, a.scaled(d), px(d, *r), *c),
                Op::Text(a, s, n, c, center) => {
                    let f = *fonts.entry(*n).or_insert_with(|| font(d, *n));
                    let old = SelectObject(dc, f);
                    SetTextColor(dc, rgb(*c));
                    let mut t = wide(&s.replace(['\r', '\n', '\t'], " "));
                    DrawTextW(
                        dc,
                        t.as_mut_ptr(),
                        -1,
                        &mut a.scaled(d),
                        DT_VCENTER
                            | DT_SINGLELINE
                            | DT_NOPREFIX
                            | DT_END_ELLIPSIS
                            | if *center { DT_CENTER } else { DT_LEFT },
                    );
                    SelectObject(dc, old);
                }
                Op::Otter(a) | Op::Logo(a, _) => {
                    let r = a.scaled(d);
                    let (bmp, side): (&[u8], i32) = match item {
                        Op::Logo(_, data) => (*data, 96),
                        _ if pet => (include_bytes!("../../assets/otter.bmp"), 192),
                        _ if a.2 >= 70 => {
                            (include_bytes!("../../assets/icons/otter-card.bmp"), 192)
                        }
                        _ => (include_bytes!("../../assets/icons/otter-strip.bmp"), 192),
                    };
                    let mut info = BITMAPINFO::default();
                    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                    info.bmiHeader.biWidth = side;
                    info.bmiHeader.biHeight = side;
                    info.bmiHeader.biPlanes = 1;
                    info.bmiHeader.biBitCount = 24;
                    SetStretchBltMode(dc, if pet { COLORONCOLOR } else { HALFTONE });
                    StretchDIBits(
                        dc,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        0,
                        0,
                        side,
                        side,
                        bmp[54..].as_ptr().cast(),
                        &info,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                }
                Op::Badge(a, v, c) => {
                    let r = a.scaled(d);
                    let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
                    let pen = CreatePen(PS_SOLID, px(d, 3).max(1), rgb(0x36363d));
                    let old = SelectObject(dc, pen);
                    Ellipse(dc, r.left, r.top, r.right, r.bottom);
                    if *v > 0 {
                        let line = CreatePen(PS_SOLID, px(d, 3).max(1), rgb(*c));
                        SelectObject(dc, line);
                        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
                        let angle = std::f32::consts::TAU * (*v).clamp(0, 100) as f32 / 100.;
                        // Arc goes counter-clockwise. End at twelve o'clock.
                        Arc(
                            dc,
                            r.left,
                            r.top,
                            r.right,
                            r.bottom,
                            x + (angle.sin() * 1000.) as i32,
                            y - (angle.cos() * 1000.) as i32,
                            x,
                            r.top,
                        );
                        SelectObject(dc, pen);
                        DeleteObject(line);
                    }
                    SelectObject(dc, old);
                    DeleteObject(pen);
                    SelectObject(dc, brush);
                }
            }
        }
        for f in fonts.into_values() {
            DeleteObject(f);
        }
        for (idx, c) in [(self.hover, 0x67677a), (self.focus, SKY)] {
            if let Some((area, _)) = idx.and_then(|i| self.hits.get(i)) {
                let r = area.scaled(d);
                let pen = CreatePen(PS_SOLID, px(d, 1).max(1), rgb(c));
                let old = SelectObject(dc, pen);
                let b = SelectObject(dc, GetStockObject(NULL_BRUSH));
                RoundRect(dc, r.left, r.top, r.right, r.bottom, px(d, 15), px(d, 15));
                SelectObject(dc, old);
                SelectObject(dc, b);
                DeleteObject(pen);
            }
        }
    }
    pub unsafe fn paint(&self, hwnd: HWND, pet: bool) {
        let mut p = PAINTSTRUCT::default();
        let dest = BeginPaint(hwnd, &mut p);
        if self.dpi > 0 && !dest.is_null() {
            let (w, h) = (px(self.dpi, self.width), px(self.dpi, self.height));
            let dc = CreateCompatibleDC(dest);
            let bmp = CreateCompatibleBitmap(dest, w, h);
            if !dc.is_null() && !bmp.is_null() {
                let old = SelectObject(dc, bmp);
                self.render(dc, pet);
                BitBlt(dest, 0, 0, w, h, dc, 0, 0, SRCCOPY);
                SelectObject(dc, old);
            } else {
                self.render(dest, pet)
            }
            DeleteObject(bmp);
            DeleteDC(dc);
        }
        EndPaint(hwnd, &p);
    }
    /// Exercise the same drawing path in non-interactive Windows CI runners.
    pub unsafe fn smoke(&self, hwnd: HWND) -> bool {
        let (w, h) = (px(self.dpi, self.width), px(self.dpi, self.height));
        if w <= 0 || h <= 0 || self.hits.is_empty() {
            return false;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let dc = CreateCompatibleDC(null_mut());
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if dc.is_null() || bmp.is_null() || bits.is_null() {
            DeleteObject(bmp);
            DeleteDC(dc);
            return false;
        }
        let old = SelectObject(dc, bmp);
        self.render(dc, false);
        SendMessageW(
            hwnd,
            WM_PRINTCLIENT,
            dc as _,
            (PRF_CHILDREN | PRF_CLIENT) as _,
        );
        GdiFlush();
        let bytes = std::slice::from_raw_parts(bits.cast::<u8>(), (4 * w * h) as usize);
        let mut ok = bytes
            .chunks_exact(4)
            .any(|b| b[2] > 200 && b[1] > 200 && b[0] > 200);
        if let Some(path) = std::env::var_os("AGENTHUB_SCREENSHOT") {
            let mut data = b"BM".to_vec();
            data.extend((54 + bytes.len() as u32).to_le_bytes());
            data.extend([0; 4]);
            data.extend(54u32.to_le_bytes());
            data.extend(40u32.to_le_bytes());
            data.extend(w.to_le_bytes());
            data.extend((-h).to_le_bytes());
            data.extend([1, 0, 32, 0]);
            data.extend([0; 24]);
            data.extend(bytes);
            ok &= std::fs::write(path, data).is_ok()
        }
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        ok
    }
}
pub(super) unsafe fn font(d: i32, size: i32) -> HFONT {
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
        wide("Microsoft YaHei UI").as_ptr(),
    )
}
unsafe fn rect(dc: HDC, r: RECT, n: i32, c: u32) {
    let b = CreateSolidBrush(rgb(c));
    if n == 0 {
        FillRect(dc, &r, b);
    } else {
        let ob = SelectObject(dc, b);
        let op = SelectObject(dc, GetStockObject(NULL_PEN));
        RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, n * 2, n * 2);
        SelectObject(dc, op);
        SelectObject(dc, ob);
    }
    DeleteObject(b);
}
