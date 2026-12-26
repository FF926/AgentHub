use super::*;

// Both hosts pass the origin of the content pane. Draw and hit-test from
// the same row rect, including the gaps between groups at fractional DPI.
const LINE: i32 = 42;
const INSET: i32 = 14;
const RIGHT: i32 = W - 16 - INSET;

fn rows(f: &mut Frame, x: i32, y: i32, groups: [usize; 3]) -> [Area; 10] {
    let mut result = [Area::default(); 10];
    let mut top = y + 58;
    let mut index = 0;
    for count in groups {
        f.card(Area(x + 16, top, W - 32, LINE * count as i32), 12, TILE, BORDER_1);
        for i in 0..count {
            if i > 0 {
                f.fill(Area(x + 16 + INSET, top, W - 32 - 2 * INSET, 1), 0, BORDER_SOFT);
            }
            result[index] = Area(x + 16, top, W - 32, LINE);
            index += 1;
            top += LINE;
        }
        top += 12;
    }
    result
}

pub(super) fn switch(f: &mut Frame, Area(x, y, w, h): Area, on: bool) {
    let left = x + w - INSET - 40;
    let top = y + (h - 24) / 2;
    if on {
        f.card(Area(left, top, 40, 24), 12, MINT, ALLOW_BD);
        f.fill(Area(left + 18, top + 2, 20, 20), 10, ON_COLOR);
    } else {
        f.card(Area(left, top, 40, 24), 12, SWITCH_OFF, BORDER_2);
        f.fill(Area(left + 3, top + 3, 18, 18), 9, FAINT);
    }
}

pub(super) fn toggle(f: &mut Frame, row: Area, on: bool, command: impl FnOnce(usize) -> Cmd) {
    switch(f, row, on);
    f.hit(row, command(usize::from(!on)));
}

pub(super) fn segments(
    f: &mut Frame,
    Area(x, y, w, height): Area,
    labels: &[&str],
    selected: usize,
    command: impl Fn(usize) -> Cmd,
) {
    let y = y + (height - 42) / 2;
    let count = labels.len() as i32;
    let width = if count <= 3 { count * 76 } else { 320 };
    let left = x + w - INSET - width;
    f.card(Area(left, y + 6, width, 30), 9, TRACK, BORDER_1);
    for (i, &label) in labels.iter().enumerate() {
        // Derive adjacent endpoints independently to avoid a dead strip.
        let start = left + width * i as i32 / count;
        let end = left + width * (i as i32 + 1) / count;
        let area = Area(start, y + 6, end - start, 30);
        if i == selected {
            f.card(Area(start + 2, y + 8, end - start - 4, 26), 7, THUMB, BORDER_2);
        }
        f.center(
            area,
            label,
            if i == selected { -13 } else { 13 },
            if i == selected { WHITE } else { FAINT },
        );
        f.hit(Area(start, y + 3, end - start, 36), command(i));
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
            f.card(cell, 10, SKY_BG, SKY_BD);
            let offset = (cell.2 - 16 - label.chars().count() as i32 * 13) / 2;
            f.glyph(Area(a + offset, y + (h - 14) / 2, 14, 14), "check", SKY_FG);
            f.center(Area(a + 16, cell.1, cell.2 - 16, height), label, -13, SKY_FG);
        } else {
            f.fill(cell, 10, CARD_HI);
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
        let items = rows(f, x, y, [4, 3, 3]);
        let active = !self.quiet;
        let text_left = x + 16 + INSET;
        f.text(Area(text_left, items[0].1, 168, LINE), "允许通知", -14, WHITE);
        if !active {
            f.text(Area(x + 256, items[0].1, 144, LINE), "静音时保留角标", 12, FAINT);
        }
        switch(f, items[0], active);
        f.hit(items[0], Cmd::Quiet);

        let effects = ["off", "bounce", "breathe"];
        let effect = super::super::attention::style(&self.snapshot);
        let selected = effects.iter().position(|&key| key == effect).unwrap_or(0);
        f.text(Area(text_left, items[1].1, 148, LINE), "提醒动效", 14, WHITE);
        segments(f, items[1], &["关闭", "跳动", "呼吸"], selected, |i| {
            Cmd::Effect(effects[i])
        });

        let auto = notice_option(&self.snapshot, "popup");
        for (row, (key, name)) in items[2..].iter().copied().zip([
            ("sound", "提示音"),
            ("banner", "右下角轻提醒"),
            ("popup", "自动展开会话"),
            ("popupWaiting", "需要回复或审批时"),
            ("popupDone", "任务完成时"),
            ("island", "显示灵动岛"),
            ("showCounts", "显示消息数量"),
            ("showUsage", "显示用量数字"),
        ]) {
            let sub = matches!(key, "popupWaiting" | "popupDone");
            f.text(
                Area(text_left + if sub { 16 } else { 0 }, row.1, 248, LINE),
                name,
                if sub { 13 } else { 14 },
                if sub && !auto { FAINT } else { WHITE },
            );
            switch(f, row, notice_option(&self.snapshot, key));
            if key == "sound" && active {
                // Keep the preview action entirely separate from the toggle.
                let preview = x + RIGHT - 120;
                let end = preview + 68;
                f.hit(Area(row.0, row.1, preview - row.0, LINE), Cmd::Notification(key));
                f.button(Area(preview, row.1 + 6, 68, 30), "试听", SKY, BTN, Cmd::PreviewSound);
                f.hit(Area(end, row.1, row.0 + row.2 - end, LINE), Cmd::Notification(key));
            } else {
                f.hit(row, Cmd::Notification(key));
            }
        }
    }

    pub(super) fn display_preferences(&self, f: &mut Frame, x: i32, y: i32) {
        let settings = f.width == preferences::WIDTH;
        let left = x + 16;
        let width = W - 32;
        let group = |f: &mut Frame, dy: i32, count: i32| {
            f.card(Area(left, y + dy, width, LINE * count), 13, TILE, BORDER_1);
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
        let mut top = if settings {
            let row = Area(left, y + 58 + LINE, width, LINE);
            f.text(Area(left + INSET, row.1, 134, LINE), "动效模式", 14, WHITE);
            segments(f, row, &["关闭", "跟随系统", "完整动效"], self.prefs.values[7] as usize,
                |i| Cmd::Preference("hud-motion", i));
            f.text(Area(left + 2, y + 148, 104, 28), "状态与流光", -13, FAINT);
            let reason = self.hud_motion_reason();
            let hint = reason.unwrap_or("点击任一状态试播流光");
            let span = (hint.chars().count() as i32 * 12 + 6).min(width - 108);
            f.text(Area(left + width - span, y + 148, span, 28), hint, 12,
                if reason.is_some() { MUTED } else { SKY_FG });
            let card = preferences::SILK_CARD;
            f.card(card, 13, TILE, BORDER_1);
            f.silk_preview = self.silk_frame(std::time::Instant::now());
            let intensity = preferences::silk_intensity();
            let size = preferences::silk_width();
            for (i, (state, label)) in preferences::SILK_SAMPLES.into_iter().enumerate() {
                let cx = left + 46 + i as i32 * 72;
                let cy = card.1 + 27;
                let palette = state.palette();
                let tone = RESOLVED | palette.hex;
                for layer in (1..=8).rev() {
                    let radius = (layer as f32 * size).round() as i32;
                    let light = (9 - layer) as f32 / 9.0;
                    let color = draw::mix(TILE, tone, light.powi(3) * intensity * 0.55);
                    f.fill(Area(cx - 22 - radius, cy - radius, 44 + 2 * radius, radius * 2 + 1), radius, color);
                }
                let core = draw::mix(tone, RESOLVED | palette.sd[2], intensity * 0.54);
                f.fill(Area(cx - 23, cy, 46, (size * 1.6).round() as i32), 1, core);
                f.center(Area(cx - 36, card.1 + 40, 72, 23), label, -12, draw::mix(tone, WHITE, 0.23));
                if reason.is_none() {
                    f.hit(Area(cx - 34, card.1 + 8, 68, card.3 - 16), Cmd::Preference("silk-preview", i));
                }
            }
            272
        } else {
            112
        };
        let controls = |f: &mut Frame, top: i32, sliders: &[(Slider, &str)]| {
            group(f, top, sliders.len() as i32);
            for (i, (control, name)) in sliders.iter().enumerate() {
                let row = Area(left, y + top + i as i32 * LINE, width, LINE);
                f.text(Area(left + INSET, row.1, 108, LINE), *name, 14, WHITE);
                control.paint(self, f, row);
            }
        };
        controls(f, top, &[(Slider::SilkWidth, "纤丝宽度"), (Slider::SilkIntensity, "流光强度")]);
        top += LINE * 2 + 12;
        if settings {
            f.text(Area(left + 2, y + top, width, 26), "内置桌宠", -13, FAINT);
            top += 28;
        } else {
            controls(f, top, &[(Slider::Enter, "悬停预览"), (Slider::Leave, "移出收起"), (Slider::Dismiss, "完成后收起")]);
            top += LINE * 3 + 12;
        }
        let height = if settings { 46 } else { LINE };
        f.card(Area(left, y + top, width, height * 2), 13, TILE, BORDER_1);
        f.fill(Area(left + INSET, y + top + height, width - INSET * 2, 1), 0, BORDER_SOFT);
        for key in ["character", "action"] {
            pet_choices(f, Area(left, y + top, width, height), key, self.option(key));
            top += height;
        }
        if settings {
            f.text(Area(left + 2, y + top + 10, width, 27), "在「桌面宠物」中可以用已安装的皮肤替换内置角色。", 12, MUTED);
        }
    }
}
