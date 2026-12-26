//! One native input path for both the independent settings window and the HUD.
//! The thumb and its numeric preview follow the pointer. Commit once on release
//! so dragging never writes a file or dispatches a bridge request per pixel.
use super::*;

pub(super) const LOST_CAPTURE: u32 = WM_APP + 120;
const INHERIT: u8 = u8::MAX;
pub(super) const DEFAULTS: [u8; 14] = [
    100, 100, 100, 28, 100, 50, 1, 1, INHERIT, INHERIT, INHERIT, INHERIT, 100, 130,
];

// Values are integer percentages, tenths of a second for the breathing cycle,
// 10 ms ticks for pointer delays, seconds for auto-close and DIPs for the halo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Slider {
    Strip,
    Panel,
    Intensity,
    Cycle,
    Scale,
    Glass,
    Enter,
    Leave,
    Dismiss,
    Halo,
    SilkWidth,
    SilkIntensity,
    Channel(usize, u32),
}

impl Slider {
    pub(super) const STRIP: [(Self, &'static str); 3] = [
        (Self::Strip, "悬浮条不透明度"),
        (Self::Intensity, "呼吸强度"),
        (Self::Cycle, "呼吸周期"),
    ];
    pub(super) const POPUP: [(Self, &'static str); 6] = [
        (Self::Scale, "悬浮窗大小"),
        (Self::Panel, "弹窗不透明度"),
        (Self::Glass, "毛玻璃强度"),
        (Self::Enter, "悬停预览"),
        (Self::Leave, "移出收起"),
        (Self::Dismiss, "完成后收起"),
    ];

    fn slot(self) -> usize {
        match self {
            Self::Strip => 0,
            Self::Panel => 1,
            Self::Intensity => 2,
            Self::Cycle => 3,
            Self::Scale => 4,
            Self::Glass => 5,
            Self::Enter => 8,
            Self::Leave => 9,
            Self::Dismiss => 10,
            Self::Halo => 11,
            Self::SilkWidth => 12,
            Self::SilkIntensity => 13,
            Self::Channel(..) => unreachable!(),
        }
    }

    fn range(self) -> (u8, u8) {
        match self {
            Self::Strip | Self::Panel => (40, 100),
            Self::Intensity | Self::Glass => (0, 100),
            Self::Cycle => (16, 60),
            Self::Scale => (85, 130),
            Self::Enter => (7, 80),
            Self::Leave => (15, 150),
            Self::Dismiss => (0, 10),
            Self::Halo => (4, 13),
            Self::SilkWidth => (60, 160),
            Self::SilkIntensity => (50, 160),
            Self::Channel(..) => (0, 255),
        }
    }
    fn label(self, value: u8) -> String {
        match self {
            Self::Cycle => format!("{}.{:01} 秒", value / 10, value % 10),
            Self::Enter | Self::Leave => format!("{} ms", u32::from(value) * 10),
            Self::Dismiss if value == 0 => "手动".into(),
            Self::Dismiss => format!("{value} 秒"),
            Self::Halo => format!("{value} px"),
            Self::SilkWidth => format!("{:.2}×", f32::from(value) / 100.0),
            Self::Channel(..) => value.to_string(),
            Self::Glass | Self::Intensity if value == 0 => "关闭".into(),
            _ => format!("{value}%"),
        }
    }
    fn value(self, app: &App) -> u8 {
        if let Self::Channel(index, shift) = self {
            return (themed([BASE, PRIMARY, WHITE][index]) >> shift) as u8;
        }
        let value = app.prefs.values[self.slot()];
        if value == INHERIT {
            // Continue tracking pre-slider bridge options until the user
            // adjusts that specific control. Other settings stay untouched.
            match self {
                Self::Enter => [12, 22, 45, 80][app.option("enter").min(3)],
                Self::Leave => [15, 38, 80, 150][app.option("leave").min(3)],
                Self::Dismiss => [0, 3, 6, 10][app.option("dismiss").min(3)],
                Self::Halo => [4, 8, 13][app.option("breath_size").min(2)],
                _ => unreachable!(),
            }
        } else {
            value
        }
    }
    pub(super) fn preview(self, app: &App) -> u8 {
        app.prefs
            .drag
            .filter(|d| d.control == self)
            .map_or_else(|| self.value(app), |d| d.value)
    }
    pub(super) fn alpha(self, app: &App) -> u8 {
        if matches!(self, Self::Strip | Self::Panel) {
            return 255;
        }
        ((u16::from(self.preview(app)) * 255 + 50) / 100) as u8
    }
    fn at(self, track: Area, dpi: i32, x: i32) -> u8 {
        let (lo, hi) = self.range();
        let first = px(dpi, track.0 + 9);
        let width = (px(dpi, track.0 + track.2 - 9) - first).max(1);
        lo + (((x - first).clamp(0, width) * i32::from(hi - lo) + width / 2) / width) as u8
    }
    fn key(self, value: u8, key: u16) -> Option<u8> {
        let (lo, hi) = self.range();
        Some(match key {
            VK_HOME => lo,
            VK_END => hi,
            VK_LEFT | VK_DOWN => value.saturating_sub(1).max(lo),
            VK_RIGHT | VK_UP => value.saturating_add(1).min(hi),
            _ => return None,
        })
    }
    pub(super) fn paint(self, app: &App, f: &mut Frame, Area(x, y, w, h): Area) {
        let track = Area(x + 124, y + (h - 32) / 2, w - 216, 32);
        let (lo, hi) = self.range();
        let length = track.2 - 18;
        let start = track.0 + 9;
        let value = self.preview(app);
        let span = i32::from(hi - lo);
        let amount = (length * i32::from(value - lo) + span / 2) / span;
        let cy = y + h / 2;
        let ink = match self {
            Self::Channel(_, 16) => 0xed6868,
            Self::Channel(_, 8) => 0x35bc84,
            Self::Channel(_, 0) => 0x4c99ff,
            _ => draw::control_accent(),
        };
        f.card(Area(start, cy - 2, length, 5), 2, SWITCH_OFF, BORDER_1);
        if amount > 0 {
            f.fill(Area(start, cy - 2, amount.max(4), 5), 2, ink);
        }
        let thumb = start + amount;
        f.card(Area(thumb - 8, cy - 8, 16, 16), 8, ON_COLOR, BORDER_2);
        f.fill(Area(thumb - 3, cy - 3, 6, 6), 3, ink);
        let readout = Area(x + w - 84, cy - 12, 72, 24);
        f.card(readout, 7, TRACK, BORDER_1);
        f.center(readout, self.label(value), -12, WHITE);
        f.hit(track, Cmd::Slider(self));
    }
}

pub(super) fn decode(bytes: &[u8]) -> Option<[u8; 14]> {
    if matches!(bytes.len(), 12 | 14) {
        let mut values = DEFAULTS;
        values[..bytes.len()].copy_from_slice(bytes);
        let valid = |s: Slider| {
            let (lo, hi) = s.range();
            let value = values[s.slot()];
            (lo..=hi).contains(&value) || ((8..=11).contains(&s.slot()) && value == INHERIT)
        };
        return (values[6] <= 1
            && values[7] <= 2
            && Slider::STRIP.iter().chain(Slider::POPUP.iter()).all(|(s, _)| valid(*s))
            && valid(Slider::Halo)
            && valid(Slider::SilkWidth)
            && valid(Slider::SilkIntensity))
        .then_some(values);
    }
    if !matches!(bytes.len(), 4 | 6 | 7 | 8) || bytes.iter().any(|n| *n > 4) {
        return None;
    }
    let mut values = DEFAULTS;
    for (i, &v) in bytes.iter().enumerate() {
        values[i] = match i {
            0 | 1 => 40 + 15 * v,
            2 | 5 => 25 * v,
            3 => [16, 28, 36, 48, 60][v as usize],
            4 => [85, 95, 100, 115, 130][v as usize],
            _ => v.min(1),
        };
    }
    Some(values)
}

#[derive(Clone, Copy)]
pub(super) struct Drag {
    hwnd: HWND,
    control: Slider,
    track: Area,
    dpi: i32,
    value: u8,
}

impl App {
    pub(super) fn timing_ms(&self, control: Slider) -> u32 {
        u32::from(control.value(self)) * if control == Slider::Dismiss { 1000 } else { 10 }
    }
    pub(super) fn color_sliders(&self, f: &mut Frame, x: i32, y: i32, index: usize) {
        let color = [16, 8, 0].into_iter().fold(0, |bits, shift| {
            bits | u32::from(Slider::Channel(index, shift).preview(self)) << shift
        });
        let label = ["背景颜色", "按钮颜色", "文字颜色"][index];
        f.card(Area(x + 16, y, 452, 246), 12, TILE, BORDER_1);
        f.card(Area(x + 32, y + 16, 36, 36), 10, color | draw::RESOLVED, BORDER_2);
        f.text(Area(x + 80, y + 14, 115, 40), label, -15, WHITE);
        f.text(
            Area(x + 196, y + 14, 113, 40),
            format!("#{color:06X}"),
            14,
            FAINT,
        );
        f.button(
            Area(x + 342, y + 17, 110, 32),
            "更多颜色…",
            SKY,
            BTN,
            Cmd::Preference("picker", index),
        );
        for (i, (channel, shift)) in [("红色", 16), ("绿色", 8), ("蓝色", 0)]
            .into_iter()
            .enumerate()
        {
            let row = Area(x + 16, y + 68 + i as i32 * 54, 452, 52);
            f.text(Area(row.0 + 18, row.1, 88, row.3), channel, 14, WHITE);
            Slider::Channel(index, shift).paint(self, f, row);
        }
        f.text(
            Area(x + 18, y + 254, 312, 32),
            "调整后自动保存，方向键可逐级微调",
            13,
            FAINT,
        );
        f.button(
            Area(x + 365, y + 254, 103, 32),
            "完成",
            WHITE,
            PRIMARY,
            Cmd::Preference("color-done", 0),
        );
    }

    pub(super) unsafe fn reset_sliders(&mut self) {
        // Reset just the visible group. Do not restore the legacy preset
        // sentinel, since that may refer to a non-default choice.
        let slots: &[(usize, u8)] = match self.prefs.tab {
            1 => &[(12, DEFAULTS[12]), (13, DEFAULTS[13])],
            2 => &[(4, 100), (8, 12), (9, 15), (10, 0)],
            _ => return,
        };
        for &(slot, value) in slots {
            self.prefs.values[slot] = value;
        }
        if self.prefs.tab == 2 { self.dismiss_at = None; }
        if self.prefs.tab == 1 { self.play_silk(true); }
        self.apply_sliders(true);
    }

    unsafe fn apply_sliders(&mut self, glass: bool) {
        if let Err(e) = self.prefs.save_values() {
            self.error = format!("无法保存外观 · {e}");
        }
        if glass { VIEW.with(|v| v.borrow_mut().cache_transition(false)); }
        self.refresh();
        if glass { self.repaint_material(); }
    }

    unsafe fn repaint_material(&self) {
        for hwnd in [self.hwnd, self.input, self.detail, self.chat.hwnd] {
            if !hwnd.is_null() { invalidate(hwnd); }
        }
    }

    // Mouse capture can be lost without a commit. Read the drag each time
    // so release, Escape and capture loss all restore the saved material.
    unsafe fn preview_slider(&mut self, control: Slider, settings: bool) {
        if matches!(control, Slider::SilkWidth | Slider::SilkIntensity) {
            preferences::preview_silk(Slider::SilkWidth.preview(self), Slider::SilkIntensity.preview(self));
            if settings && self.prefs.drag.is_some() {
                self.play_silk(false);
            }
            invalidate(self.hwnd);
        }
        let material = matches!(control, Slider::Glass | Slider::Panel | Slider::Strip);
        if control == Slider::Glass {
            preferences::preview_glass(control.preview(self));
            VIEW.with(|v| v.borrow_mut().cache_transition(false));
        }
        if settings {
            self.paint_settings();
            if material {
                self.sync_material();
                self.backdrop.follow(self.hwnd);
            }
        } else {
            self.refresh();
        }
        if control == Slider::Glass { self.repaint_material(); }
    }

    unsafe fn commit_slider(&mut self, s: Slider, value: u8) {
        if value == s.value(self) {
            self.paint_settings();
            return;
        }
        if matches!(s, Slider::Channel(..)) {
            return;
        }
        self.prefs.values[s.slot()] = value;
        if matches!(s, Slider::SilkWidth | Slider::SilkIntensity) {
            self.play_silk(true);
        }
        if s == Slider::Dismiss {
            self.dismiss_at = None;
        }
        self.apply_sliders(s == Slider::Glass);
    }
    pub(super) unsafe fn slider_message(&mut self, m: &MSG, settings: bool) -> bool {
        let x = m.lParam as i16 as i32;
        let y = (m.lParam >> 16) as i16 as i32;
        if let Some(mut d) = self.prefs.drag.filter(|d| d.hwnd == m.hwnd) {
            if GetCapture() != m.hwnd || (m.message == WM_KEYDOWN && m.wParam == VK_ESCAPE as usize)
            {
                self.prefs.drag = None;
                if GetCapture() == m.hwnd {
                    ReleaseCapture();
                }
                self.preview_slider(d.control, settings);
                return matches!(m.message, LOST_CAPTURE | WM_LBUTTONUP | WM_KEYDOWN);
            }
            if matches!(m.message, WM_MOUSEMOVE | WM_LBUTTONUP) {
                let value = d.control.at(d.track, d.dpi, x);
                if m.message == WM_LBUTTONUP {
                    self.prefs.drag = None;
                    ReleaseCapture();
                    if value == d.control.value(self) {
                        self.preview_slider(d.control, settings);
                    } else {
                        self.commit_slider(d.control, value);
                    }
                } else if d.value != value {
                    d.value = value;
                    self.prefs.drag = Some(d);
                    self.preview_slider(d.control, settings);
                }
                return true;
            }
            return m.message == WM_KEYDOWN;
        }
        if !matches!(m.message, WM_LBUTTONDOWN | WM_KEYDOWN) {
            return false;
        }
        let view = if settings {
            &preferences::CONTENT
        } else {
            &VIEW
        };
        let hit = view.with(|v| {
            let mut f = v.borrow_mut();
            let i = if m.message == WM_LBUTTONDOWN {
                f.at(x, y)
            } else if settings {
                f.focus
            } else {
                self.focused
            }?;
            let (a, Cmd::Slider(control)) = *f.hits.get(i)? else {
                return None;
            };
            f.focus = Some(i);
            Some((i, a, control, f.dpi))
        });
        let Some((i, track, control, dpi)) = hit else {
            return false;
        };
        if m.message == WM_KEYDOWN {
            let Some(value) = control.key(control.value(self), m.wParam as u16) else {
                return false;
            };
            self.commit_slider(control, value);
        } else {
            if !settings {
                self.focused = Some(i);
            }
            SetCapture(m.hwnd);
            if GetCapture() != m.hwnd {
                return true;
            }
            let value = control.at(track, dpi, x);
            self.prefs.drag = Some(Drag {
                hwnd: m.hwnd,
                control,
                track,
                dpi,
                value,
            });
            self.preview_slider(control, settings);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migrate_and_validate() {
        assert_eq!(decode(&[4, 4, 4, 1, 2, 2, 1, 1]), Some(DEFAULTS));
        assert_eq!(
            decode(&[0, 1, 3, 4, 1, 3, 0, 0]),
            Some([40, 55, 75, 60, 95, 75, 0, 0, 255, 255, 255, 255, 100, 130])
        );
        assert_eq!(decode(&[1, 0, 2, 1]).unwrap()[4], 100);
        assert_eq!(decode(&DEFAULTS), Some(DEFAULTS));
        assert_eq!(decode(&DEFAULTS[..12]), Some(DEFAULTS));
        let mut custom = DEFAULTS;
        custom[7] = 2;
        custom[12..].copy_from_slice(&[85, 112]);
        assert_eq!(decode(&custom), Some(custom));
        for (slot, value) in [(7, 3), (12, 59), (12, 255), (13, 49), (13, 161)] {
            let mut corrupt = custom;
            corrupt[slot] = value;
            assert_eq!(decode(&corrupt), None);
        }
        let mut invalid = DEFAULTS;
        invalid[3] = 0;
        assert_eq!(decode(&invalid), None);
        assert_eq!(decode(&[5, 4, 0, 1]), None);
    }
    #[test]
    fn drag_uses_scaled_endpoints() {
        for dpi in [48, 72, 96, 120, 144, 192, 240] {
            let r = Area(314, 62, 236, 32);
            for s in [
                Slider::Panel,
                Slider::Cycle,
                Slider::Glass,
                Slider::Leave,
                Slider::SilkWidth,
                Slider::SilkIntensity,
                Slider::Channel(0, 16),
            ] {
                let (lo, hi) = s.range();
                assert_eq!(s.at(r, dpi, -500), lo);
                assert_eq!(s.at(r, dpi, 3000), hi);
                assert_eq!(s.key(lo, VK_LEFT), Some(lo));
                assert_eq!(s.key(hi, VK_RIGHT), Some(hi));
                assert_eq!(s.key(lo, VK_END), Some(hi));
                assert_eq!(s.key(hi, VK_HOME), Some(lo));
            }
            assert_eq!(Slider::Glass.at(r, dpi, px(dpi, 432)), 50);
        }
    }
}
