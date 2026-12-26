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
            ("banner", "Windows 系统通知"),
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
        let fields: [(&str, &'static str, &[&str]); 8] = [
            ("顶部样式", "notch", &["胶囊", "刘海"]),
            ("呼吸效果", "breath_when", &["关闭", "待处理", "运行中", "两者"]),
            ("光晕大小", "breath_size", &[]),
            ("悬停展开", "enter", &[]),
            ("移出收起", "leave", &[]),
            ("完成后收起", "dismiss", &[]),
            ("桌宠角色", "character", &["水獭", "大肥鱼", "小码", "橘团", "双星"]),
            ("桌宠动作", "action", &["跟随任务", "打字", "巡视", "忙碌"]),
        ];
        let height = 40;
        let mut top = y + 52;
        let settings = f.width == preferences::WIDTH;
        for (i, (name, key, labels)) in fields.into_iter().enumerate() {
            // The independent settings window has a separate popup page.
            // Its compact HUD fallback still needs the three timing controls.
            let strip = if settings && (3..6).contains(&i) {
                Some(Slider::STRIP[i - 3])
            } else {
                None
            };
            if matches!(i, 0 | 3 | 6) {
                top += 10;
                let group = match i {
                    0 => 3,
                    3 => 3,
                    _ => 2,
                };
                f.card(Area(x + 16, top, W - 32, height * group), 12, TILE, BORDER_1);
            } else {
                f.fill(Area(x + 30, top, W - 60, 1), 0, BORDER_SOFT);
            }
            let row = Area(x + 16, top, W - 32, height);
            f.text(Area(row.0 + INSET, top, 110, height), strip.map_or(name, |s| s.1), 14, WHITE);
            if let Some((control, _)) = strip {
                control.paint(self, f, row);
            } else {
                match key {
                    "breath_size" => Slider::Halo.paint(self, f, row),
                    "enter" => Slider::Enter.paint(self, f, row),
                    "leave" => Slider::Leave.paint(self, f, row),
                    "dismiss" => Slider::Dismiss.paint(self, f, row),
                    _ => segments(f, row, labels, self.option(key), |j| Cmd::Preference(key, j)),
                }
            }
            top += height;
        }
    }
}
