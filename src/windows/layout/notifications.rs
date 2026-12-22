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
        f.fill(Area(x + 16, top, W - 32, LINE * count as i32), 12, TILE);
        for i in 0..count {
            if i > 0 {
                f.fill(Area(x + 16 + INSET, top, W - 32 - 2 * INSET, 1), 0, BTN);
            }
            result[index] = Area(x + 16, top, W - 32, LINE);
            index += 1;
            top += LINE;
        }
        top += 12;
    }
    result
}

fn switch(f: &mut Frame, Area(x, y, w, h): Area, on: bool) {
    let left = x + w - INSET - 40;
    let top = y + (h - 24) / 2;
    f.fill(Area(left, top, 40, 24), 12, if on { PRIMARY } else { SELECTED });
    f.fill(Area(left + if on { 18 } else { 2 }, top + 2, 20, 20), 10, if on { ON_PRIMARY } else { ON_COLOR });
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
    f.fill(Area(left, y + 6, width, 30), 8, BASE);
    for (i, &label) in labels.iter().enumerate() {
        // Derive adjacent endpoints independently to avoid a dead strip.
        let start = left + width * i as i32 / count;
        let end = left + width * (i as i32 + 1) / count;
        let area = Area(start, y + 6, end - start, 30);
        if i == selected {
            f.fill(Area(start + 2, y + 8, end - start - 4, 26), 6, SELECTED);
        }
        f.center(area, label, if i == selected { -13 } else { 13 }, if i == selected { WHITE } else { FAINT });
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
        let selected = draw::theme();
        let pictures = matches!(selected, 0 | 3);
        let top = y + 58;
        let panel = Area(x + 16, top, W - 32, if pictures { 88 } else { 52 });
        f.fill(panel, 12, TILE);

        // All four swatches share the same hit box at every display scale.
        for (i, label) in preferences::THEMES.iter().enumerate() {
            let left = x + 30 + 106 * i as i32;
            let area = Area(left, top + 8, 106, 36);
            let active = selected == i;
            if active { f.fill(area, 9, mix(TILE, draw::control_accent(), 0.17)); }
            let (ink, check) = [
                (0x31776d, 0xf3fff9),
                (0xfafcff, 0x1c3553),
                (0x78639d, 0xfdf9ff),
                (draw::OBSIDIAN, 0xfcfcfe),
            ][i];
            f.fill(Area(left + 21, top + 15, 22, 22), 11, mix(TILE, FAINT, 0.54));
            f.fill(Area(left + 22, top + 16, 20, 20), 10, ink);
            if active { f.glyph(Area(left + 24, top + 18, 16, 16), "check", check); }
            f.text(Area(left + 51, top + 8, 51, 36), *label, if active { -14 } else { 14 }, WHITE);
            f.hit(area, Cmd::Preference("theme", i));
        }
        if pictures {
            let custom = draw::lake::custom(selected);
            let name = if selected == 3 { "毛玻璃背景" } else { "会话封面" };
            f.text(Area(x + 30, top + 46, 178, 36), name, 14, WHITE);
            if custom {
                let clear = Area(x + 242, top + 49, 98, 30);
                f.center(clear, "恢复默认", 13, SKY);
                f.hit(clear, Cmd::Preference("photo", 1));
            }
            f.button(Area(x + 350, top + 49, 104, 30),
                if custom { "更换图片…" } else { "选择图片…" }, SKY, BTN, Cmd::Preference("photo", 0));
        }

        let fields: [(&str, &'static str, &[&str]); 9] = [
            ("顶部样式", "notch", &["胶囊", "刘海"]),
            ("呼吸效果", "breath_when", &["关闭", "待处理", "运行中", "两者"]),
            ("光晕大小", "breath_size", &[]),
            ("显示额度告警点", "dots", &[]),
            ("悬停展开", "enter", &[]),
            ("移出收起", "leave", &[]),
            ("完成后收起", "dismiss", &[]),
            ("桌宠角色", "character", &["水獭", "大肥鱼", "小码", "橘团", "双星"]),
            ("桌宠动作", "action", &["跟随任务", "打字", "巡视", "忙碌"]),
        ];
        let height = if pictures { 35 } else { 38 };
        let mut top = panel.1 + panel.3;
        for (i,label) in ["背景…","按钮…","文字…","自动黑白","恢复配色"].iter().enumerate() {
            f.button(Area(x+18+89*i as i32,top+5,85,29),*label,WHITE,BTN,Cmd::Preference("palette",i));
        }
        top += 36;
        let settings = f.width == preferences::WIDTH;
        if let Some(index)=self.prefs.color_editor.filter(|_| settings) {
            self.color_sliders(f,x,top+10,index);
            return;
        }
        for (i, (name, key, labels)) in fields.into_iter().enumerate() {
            // The independent settings window has a separate popup page.
            // Its compact HUD fallback still needs the three timing controls.
            let strip = if settings && (4..7).contains(&i) {
                Some(Slider::STRIP[i - 4])
            } else { None };
            if matches!(i, 0 | 4 | 7) {
                top += 10;
                let group = match i { 0 => 4, 4 => 3, _ => 2 };
                f.fill(Area(x + 16, top, W - 32, height * group), 12, TILE);
            } else {
                f.fill(Area(x + 30, top, W - 60, 1), 0, mix(TILE, FAINT, 0.16));
            }
            let row = Area(x + 16, top, W - 32, height);
            f.text(Area(row.0 + INSET, top, 110, height), strip.map_or(name, |s| s.1), 14, WHITE);
            if let Some((control, _)) = strip {
                control.paint(self, f, row);
            } else {
                match key {
                    "breath_size" => Slider::Halo.paint(self, f, row),
                    "dots" => toggle(f, row, self.option(key) == 1, |j| Cmd::Preference(key, j)),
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
