use super::*;

fn switch(f: &mut Frame, x: i32, top: i32, on: bool) {
    f.fill(Area(x + 422, top, 41, 23), 12, if on { MINT } else { BTN });
    f.fill(
        Area(x + if on { 442 } else { 424 }, top + 2, 19, 19),
        10,
        WHITE,
    );
}

impl App {
    pub(super) fn notification_settings(&self, f: &mut Frame, x: i32, y: i32) {
        let active = !self.quiet;
        f.fill(Area(x + 14, y + 57, W - 28, 57), 16, TILE);
        f.text(Area(x + 28, y + 60, 308, 25), "消息通知", -15, WHITE);
        f.text(
            Area(x + 28, y + 84, 372, 21),
            if active {
                "仅在需要回复、审批或任务完成时提醒。"
            } else {
                "已静音，暂停动效、提示音和弹窗，保留角标。"
            },
            12,
            if active { FAINT } else { AMBER },
        );
        switch(f, x - 10, y + 74, active);
        f.hit(Area(x + 14, y + 57, W - 28, 57), Cmd::Quiet);
        f.text(Area(x + 21, y + 124, 154, 30), "图标提醒动效", -14, WHITE);
        f.fill(Area(x + 217, y + 121, 246, 36), 12, TILE);
        for (i, (key, label)) in [("off", "关闭"), ("bounce", "跳动"), ("breathe", "呼吸")]
            .into_iter()
            .enumerate()
        {
            let selected = super::super::attention::style(&self.snapshot) == key;
            let a = Area(x + 220 + i as i32 * 80, y + 124, 80, 30);
            f.button(
                a,
                label,
                if selected { MINT } else { FAINT },
                if selected { BTN } else { TILE },
                Cmd::Effect(key),
            );
        }

        let auto = notice_option(&self.snapshot, "popup");
        for (index, (key, name, note)) in [
            ("sound", "提示音", ""),
            ("banner", "系统通知", "Windows 通知中心"),
            ("popup", "自动弹出对话框", ""),
            ("popupWaiting", "等待回复或审批", ""),
            ("popupDone", "任务完成", ""),
            ("island", "灵动岛", "显示任务状态和进度"),
            ("showCounts", "显示消息数量", "关闭后显示圆点"),
            ("showUsage", "显示用量数字", "关闭后保留用量环"),
        ]
        .into_iter()
        .enumerate()
        {
            let top = y + 165 + index as i32 * 42;
            let on = notice_option(&self.snapshot, key);
            let sub = matches!(key, "popupWaiting" | "popupDone");
            if !sub {
                rule(f, x, top);
            } else {
                f.fill(
                    Area(x + 23, top + 19, 5, 5),
                    3,
                    if auto { SKY } else { FAINT },
                );
            }
            f.text(
                Area(x + if sub { 39 } else { 21 }, top + 7, 165, 28),
                name,
                if sub { 13 } else { -14 },
                if sub && !auto { FAINT } else { WHITE },
            );
            if !note.is_empty() {
                f.text(Area(x + 188, top + 7, 210, 28), note, 12, FAINT);
            } else if sub && !auto {
                f.text(Area(x + 188, top + 7, 210, 28), "自动弹出已关闭", 12, FAINT);
            }
            switch(f, x, top + 10, on);
            if key == "sound" && active {
                f.hit(Area(x + 15, top, 295, 41), Cmd::Notification(key));
                f.button(
                    Area(x + 325, top + 6, 72, 30),
                    "试听",
                    SKY,
                    TILE,
                    Cmd::PreviewSound,
                );
                f.hit(Area(x + 406, top, 62, 41), Cmd::Notification(key));
            } else {
                f.hit(Area(x + 15, top, W - 30, 41), Cmd::Notification(key));
            }
        }
    }
}

impl App {
    pub(super) fn display_preferences(&self, f: &mut Frame, x: i32, y: i32) {
        let fields: [(&str, &'static str, &[&str]); 10] = [
            ("顶部外形", "notch", &["胶囊", "刘海"]),
            ("界面主题", "material", &["石墨", "雾银", "靛蓝"]),
            (
                "刘海呼吸",
                "breath_when",
                &["关闭", "待处理", "运行中", "两者"],
            ),
            ("光晕大小", "breath_size", &["小", "中", "大"]),
            ("额度告警点", "dots", &["隐藏", "显示"]),
            (
                "悬停展开",
                "enter",
                &["70 ms", "220 ms", "450 ms", "800 ms"],
            ),
            (
                "移出收起",
                "leave",
                &["150 ms", "380 ms", "800 ms", "1.5 秒"],
            ),
            ("完成后收起", "dismiss", &["手动", "3 秒", "6 秒", "10 秒"]),
            (
                "桌宠角色",
                "character",
                &["水獭", "大肥鱼", "小码", "橘团", "双星"],
            ),
            ("桌宠动作", "action", &["跟随任务", "打字", "巡视", "忙碌"]),
        ];
        for (i, (name, key, labels)) in fields.into_iter().enumerate() {
            let top = y + 54 + 41 * i as i32;
            rule(f, x, top);
            f.text(Area(x + 18, top + 5, 92, 31), name, -13, WHITE);
            let span = 354 / labels.len() as i32;
            for (j, label) in labels.iter().enumerate() {
                let chosen = self.option(key) == j;
                f.button(
                    Area(x + 112 + j as i32 * span, top + 5, span - 4, 31),
                    *label,
                    if chosen { WHITE } else { FAINT },
                    if chosen { mix(BTN, SKY, 0.25) } else { TILE },
                    Cmd::Preference(key, j),
                );
            }
        }
        f.text(
            Area(x + 20, y + 464, 448, 36),
            "呼吸仅在灵动岛收起时显示。完成延时仅用于自动弹出的结果。",
            12,
            FAINT,
        );
    }
}
