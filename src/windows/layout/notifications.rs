use super::*;

// Both hosts pass the origin of the content pane. Draw and hit-test from
// the same row rect, including the gaps between groups at fractional DPI.
const LINE: i32 = 42;
const INSET: i32 = 14;
const RIGHT: i32 = W - 16 - INSET;

fn rows(f: &mut Frame, x: i32, y: i32) -> [Area; 10] {
    let mut result = [Area::default(); 10];
    // The compact host reserves the last 44 DIP for the common footer.
    let compact = f.panel.is_some();
    let mut top = y + if compact { 54 } else { 58 };
    let mut index = 0;
    // The first row includes an explanation of what focus mode pauses.
    for count in [2, 4, 4] {
        let height = LINE * count + if index == 0 { 12 } else { 0 };
        f.card(Area(x + 16, top, W - 32, height), 11, TILE, BORDER_1);
        for i in 0..count {
            if i > 0 {
                f.fill(Area(x + 16 + INSET, top, W - 32 - 2 * INSET, 1), 0, BORDER_SOFT);
            }
            let h = if index == 0 { 54 } else { LINE };
            result[index] = Area(x + 16, top, W - 32, h);
            index += 1;
            top += h;
        }
        top += if compact { 8 } else { 12 };
    }
    result
}

impl Frame {
    pub(in crate::windows) fn setting_switch(&mut self, Area(x, y, w, h): Area, on: bool, enabled: bool) {
        let left = x + w - INSET - 44;
        let top = y + (h - 20) / 2;
        let track = if !enabled { SWITCH_OFF } else if on { MINT } else { mix(TILE, WHITE, 0.12) };
        let knob = if !enabled { MUTED } else if on { ON_COLOR } else { mix(TILE, WHITE, 0.90) };
        self.fill(Area(left, top, 44, 20), 10, track);
        self.fill(Area(left + if on { 16 } else { 2 }, top + 2, 26, 16), 8, knob);
    }
}

pub(super) fn segments(
    f: &mut Frame,
    Area(x, y, w, height): Area,
    labels: &[&str],
    selected: usize,
    command: impl Fn(usize) -> Cmd,
) {
    let width = if labels.len() == 2 { 168 } else { 272 };
    let area = Area(x + w - INSET - width, y, width, height);
    segment_control(f, area, labels, selected, true, command);
}

// Use one inset track for short selectors and full-width choices alike.
// Each segment owns its full column for both keyboard and pointer input.
pub(super) fn segment_control(
    f: &mut Frame,
    Area(left, y, width, height): Area,
    labels: &[&str],
    selected: usize,
    enabled: bool,
    command: impl Fn(usize) -> Cmd,
) {
    let cy = y + height / 2;
    let count = labels.len() as i32;
    f.card(Area(left, cy - 14, width, 28), 8, TILE, BORDER_1);
    for (i, &label) in labels.iter().enumerate() {
        let start = left + width * i as i32 / count;
        let end = left + width * (i as i32 + 1) / count;
        let area = Area(start, cy - 14, end - start, 28);
        let current = i == selected;
        f.segment(Area(start + 2, cy - 12, end - start - 4, 24), current);
        let ink = if !enabled { MUTED } else if current { WHITE } else { FAINT };
        f.center(area, label, if current { -13 } else { 13 }, ink);
        if enabled {
            f.hit(Area(start, cy - 18, end - start, 36), command(i));
        }
    }
}

// Keep the same bounds for ink, pointer feedback and the keyboard focus ring.
// The space between choices belongs to neither neighbour.
fn pet_choices(f: &mut Frame, Area(x, y, w, h): Area, key: &'static str, selected: usize) {
    let (title, icon, labels): (_, _, &[&str]) = match key {
        "character" => ("角色", "pet", &["水獭", "大肥鱼", "小码", "橘团", "双星"]),
        "action" => ("动作", "pulse", &["跟随任务", "打字", "巡视", "忙碌"]),
        _ => return,
    };
    let left = x + INSET;
    f.glyph(Area(left, y + (h - 16) / 2, 16, 16), icon, FAINT);
    f.text(Area(left + 22, y, 40, h), title, 14, WHITE);

    let gap = 6;
    let start = left + 70;
    let span = x + w - INSET - start + gap;
    let count = labels.len() as i32;
    let height = (h - 12).min(32);
    for (i, &label) in labels.iter().enumerate() {
        let a = start + span * i as i32 / count;
        let b = start + span * (i as i32 + 1) / count - gap;
        let cell = Area(a, y + (h - height) / 2, b - a, height);
        if i == selected {
            let blue = preferences::SELECTION_BLUE;
            f.card(cell, 8, mix(TILE, blue, 0.15), blue);
            f.center(cell, label, -13, WHITE);
        } else {
            f.card(cell, 8, INPUT, BORDER_1);
            f.center(cell, label, 13, FAINT);
        }
        f.hit(cell, Cmd::Preference(key, i));
    }
}

#[test]
fn pet_options_keep_tab_order_and_exclude_gaps_at_fractional_dpi() {
    for dpi in [96, 120, 144, 168, 192] {
        for (left, height) in [(190, 50), (16, LINE)] {
            let mut f = Frame::with_size(dpi, preferences::WIDTH, preferences::HEIGHT, Area::default(), None);
            pet_choices(&mut f, Area(left, 366, W - 32, height), "character", 1);
            pet_choices(&mut f, Area(left, 366 + height, W - 32, height), "action", 0);
            assert_eq!(f.hits.len(), 9);
            for (i, (cell, cmd)) in f.hits.iter().enumerate() {
                let expected = if i < 5 { ("character", i) } else { ("action", i - 5) };
                assert!(*cmd == Cmd::Preference(expected.0, expected.1));
                let r = cell.scaled(dpi);
                let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
                assert_eq!(f.at(x, y), Some(i));
                assert_eq!(f.at(r.right - 1, y), Some(i));
                for (dx, dy) in [(r.left - 1, y), (r.right, y), (x, r.top - 1), (x, r.bottom)] {
                    assert_eq!(f.at(dx, dy), None);
                }
            }
        }
    }
}

impl App {
    pub(super) fn notification_settings(&self, f: &mut Frame, x: i32, y: i32) {
        let items = rows(f, x, y);
        let active = !self.quiet;
        let text_left = x + 16 + INSET;
        let first = items[0];
        f.text(Area(text_left, first.1 + 6, 210, 22), "专注模式", -14, WHITE);
        f.text(Area(text_left, first.1 + 26, 352, 21),
            "开启后暂停自动展开、提示音和轻提醒，保留角标。", 12, MUTED);
        f.setting_switch(first, self.quiet, true);
        f.hit(first, Cmd::Quiet);

        let auto = notice_option(&self.snapshot, "popup");
        for (i, (key, name)) in [
            ("sound", "播放提示音"),
            ("popup", "自动展开悬浮窗"),
            ("popupWaiting", "待审批或待回答时展开"),
            ("popupDone", "任务完成时展开"),
            ("banner", "未自动展开时显示右下角轻提醒"),
            ("effect", "角标动效"),
            ("island", "灵动岛显示任务状态和进度"),
            ("showCounts", "显示角标数字"),
            ("showUsage", "显示悬浮条用量数字"),
        ].into_iter().enumerate() {
            let row = items[i + 1];
            let sub = matches!(key, "popupWaiting" | "popupDone");
            let enabled = matches!(key, "island" | "showCounts" | "showUsage") || (active && (!sub || auto));
            f.text(Area(text_left + if sub { 16 } else { 0 }, row.1, 266, LINE),
                name, 14, if enabled { WHITE } else { MUTED });
            if key == "effect" {
                let effects = ["off", "bounce", "breathe"];
                let effect = super::super::attention::style(&self.snapshot);
                let selected = effects.iter().position(|&k| k == effect).unwrap_or(0);
                let area = Area(x + RIGHT - 272, row.1, 272, LINE);
                segment_control(f, area, &["关闭", "跳动", "呼吸"], selected, enabled, |i| Cmd::Effect(effects[i]));
                continue;
            }
            f.setting_switch(row, notice_option(&self.snapshot, key), enabled);
            if !enabled {
                continue;
            }
            if key == "sound" {
                // Keep the preview action entirely separate from the toggle.
                let preview = x + RIGHT - 122;
                let end = preview + 66;
                f.hit(Area(row.0, row.1, preview - row.0, LINE), Cmd::Notification(key));
                f.button(Area(preview, row.1 + 7, 66, 28), "试听", SKY, BTN, Cmd::PreviewSound);
                f.hit(Area(end, row.1, row.0 + row.2 - end, LINE), Cmd::Notification(key));
            } else {
                f.hit(row, Cmd::Notification(key));
            }
        }
        if self.demo() && f.panel.is_none() && self.error.is_empty() {
            f.text(Area(x + 16, y + 518, W - 32, 17), "演示中的通知设置仅供预览。", 12, AMBER);
        }
    }

    pub(super) fn display_preferences(&self, f: &mut Frame, x: i32, y: i32) {
        let settings = f.panel.is_none();
        let left = x + 16;
        let width = W - 32;
        let group = |f: &mut Frame, dy: i32, count: i32| {
            f.card(Area(left, y + dy, width, LINE * count), 11, TILE, BORDER_1);
            for i in 1..count {
                f.fill(Area(left + INSET, y + dy + LINE * i, width - INSET * 2, 1), 0, BORDER_SOFT);
            }
        };
        let choices = |f: &mut Frame, dy: i32, name: &str, key: &'static str, labels: &[&str]| {
            let row = Area(left, y + dy, width, LINE);
            f.text(Area(left + INSET, row.1, 98, LINE), name, 14, WHITE);
            segments(f, row, labels, self.option(key), |i| Cmd::Preference(key, i));
        };
        group(f, 58, if settings { 2 } else { 1 });
        choices(f, 58, "顶部样式", "notch", &["胶囊", "刘海"]);
        if settings {
            let row = Area(left, y + 58 + LINE, width, LINE);
            f.text(Area(left + INSET, row.1, 134, LINE), "动效模式", 14, WHITE);
            segments(f, row, &["关闭", "跟随系统", "完整动效"], self.prefs.values[7] as usize,
                |i| Cmd::Preference("hud-motion", i));
        }
        let mut top = if settings { 154 } else { 112 };
        let controls = |f: &mut Frame, top: i32, sliders: &[(Slider, &str)]| {
            group(f, top, sliders.len() as i32);
            for (i, (control, name)) in sliders.iter().enumerate() {
                let row = Area(left, y + top + i as i32 * LINE, width, LINE);
                f.text(Area(left + INSET, row.1, 108, LINE), *name, 14, WHITE);
                control.paint(self, f, row);
            }
        };
        let silk = [(Slider::SilkWidth, "纤丝宽度"), (Slider::SilkIntensity, "流光强度"),
                    (Slider::SilkSpeed, "流光速度")];
        controls(f, top, &silk);
        top += LINE * silk.len() as i32 + 12;
        if settings {
            self.silk_sample_controls(f, Area(left, y + top, width, 106));
            top += 118;
            f.text(Area(left, y + top, 104, 26), "内置桌宠", -14, WHITE);
            f.center(Area(left + width - 102, y + top, 82, 26), "更换角色皮肤", -13, SKY);
            f.glyph(Area(left + width - 16, y + top + 7, 12, 12), "right", SKY);
            f.hit(Area(left + width - 108, y + top - 2, 108, 30), Cmd::Appearance);
            top += 28;
        } else {
            controls(f, top, &[(Slider::Enter, "悬停预览"), (Slider::Leave, "移出收起"), (Slider::Dismiss, "完成后收起")]);
            top += LINE * 3 + 12;
        }
        let height = if settings { 44 } else { LINE };
        f.card(Area(left, y + top, width, height * 2), 11, TILE, BORDER_1);
        f.fill(Area(left + INSET, y + top + height, width - INSET * 2, 1), 0, BORDER_SOFT);
        for key in ["character", "action"] {
            pet_choices(f, Area(left, y + top, width, height), key, self.option(key));
            top += height;
        }
    }

    fn silk_sample_controls(&self, f: &mut Frame, area: Area) {
        let Area(x, y, w, _) = area;
        let card = preferences::SILK_CARD;
        let state = self.prefs.preview_state();
        let reason = self.hud_motion_reason();
        f.card(area, 11, TILE, BORDER_1);
        f.text(Area(x + INSET, card.1, 108, card.3), "状态与流光预览", -14, WHITE);
        f.fill(card, 13, BASE);
        f.silk_preview = self.silk_frame(std::time::Instant::now());
        let cx = card.0 + card.2 / 2;
        let cy = card.1 + card.3 / 2;
        let tone = RESOLVED | state.palette().hex;
        if state == attention::AgentState::Running {
            f.glyph(Area(cx - 10, cy - 10, 20, 20), "pulse", tone);
        } else {
            let label = state.palette().label;
            let start = cx - (label.chars().count() as i32 * 12 + 14) / 2;
            f.fill(Area(start, cy - 4, 8, 8), 4, tone);
            f.text(Area(start + 14, card.1, card.0 + card.2 - start - 14, card.3), label, -14, WHITE);
        }
        if let Some(hint) = reason {
            f.center(Area(card.0 + card.2 + 8, card.1, 160, card.3), hint, 12, FAINT);
        } else {
            let replay = Area(x + w - INSET - 88, card.1, 88, card.3);
            f.center(replay, "重播流光", -13, SKY);
            f.hit(replay, Cmd::Preference("silk-replay", 0));
        }
        let choices = preferences::SILK_SAMPLES;
        let total: i32 = choices.iter().map(|(_, label)| label.chars().count() as i32).sum();
        let space = w - 2 * INSET - total * 11;
        let mut left = x + INSET;
        for (i, (sample, label)) in choices.into_iter().enumerate() {
            // Let longer labels borrow space without sacrificing equal padding.
            let width = label.chars().count() as i32 * 11
                + space * (i as i32 + 1) / choices.len() as i32 - space * i as i32 / choices.len() as i32;
            let ink = RESOLVED | sample.palette().hex;
            let current = state == sample;
            if current {
                f.card(Area(left + 1, y + 62, width - 2, 28), 7, mix(TILE, ink, 0.12), mix(TILE, ink, 0.48));
            }
            f.fill(Area(left + 6, y + 72, 8, 8), 4, ink);
            f.center(Area(left + 15, y + 62, width - 18, 28), label,
                if current { -12 } else { 12 }, if current { WHITE } else { FAINT });
            if reason.is_none() {
                f.hit(Area(left, y + 58, width, 36), Cmd::Preference("silk-preview", i));
            }
            left += width;
        }
    }
}

#[test]
fn compact_notice_controls_stay_clear_of_the_footer() {
    // A long agent strip can make a popup as wide as the settings window.
    let panel = Area(60, 70, W, 554);
    let mut f = Frame::with_size(96, preferences::WIDTH, 624, Area::default(), Some(panel));
    let items = rows(&mut f, panel.0, panel.1);
    let last = items.last().unwrap();
    assert!(last.1 + last.3 + 8 <= panel.1 + panel.3 - FOOT);
}

#[test]
fn segments_cover_their_track_at_fractional_dpi_and_disable_together() {
    for dpi in [96, 120, 144, 168, 192] {
        let mut frame = Frame::with_size(dpi, preferences::WIDTH, preferences::HEIGHT, Area::default(), None);
        let area = Area(204, 94, 424, 36);
        let labels = ["任务栏", "顶部", "自由", "左侧", "右侧", "底部"];
        let command = |i| Cmd::Preference("section", i);
        segment_control(&mut frame, area, &labels, 2, false, command);
        assert!(frame.hits.is_empty());
        segment_control(&mut frame, area, &labels, 2, true, command);
        assert_eq!(frame.hits.len(), labels.len());
        let track = area.scaled(dpi);
        let y = (track.top + track.bottom) / 2;
        let mut edge = track.left;
        for (i, (item, cmd)) in frame.hits.iter().enumerate() {
            let rect = item.scaled(dpi);
            assert!(*cmd == command(i));
            assert_eq!(rect.left, edge);
            assert_eq!(frame.at(rect.left, y), Some(i));
            assert_eq!(frame.at(rect.right - 1, y), Some(i));
            edge = rect.right;
        }
        assert_eq!(edge, track.right);
        assert_eq!(frame.at(edge, y), None);
    }
}
