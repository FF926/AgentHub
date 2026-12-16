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
        f.fill(Area(x + 14, y + 62, W - 28, 65), 16, TILE);
        f.text(Area(x + 29, y + 68, 308, 25), "消息通知", -15, WHITE);
        f.text(
            Area(x + 29, y + 94, 372, 21),
            if active {
                "仅在等待回复、需要审批或任务完成时提醒。"
            } else {
                "已静音。暂停通知、提示音和自动弹出，保留角标。"
            },
            12,
            if active { FAINT } else { AMBER },
        );
        switch(f, x - 10, y + 83, active);
        f.hit(Area(x + 14, y + 62, W - 28, 65), Cmd::Quiet);

        for (index, (key, name, note)) in [
            (
                "island",
                "灵动岛",
                "显示任务状态，点击进入会话。关闭后使用经典悬浮条。",
            ),
            ("sound", "提示音", "使用 Windows 系统通知音。"),
            (
                "popupWaiting",
                "等待回复时弹出对话框",
                "遇到提问或审批时显示对应会话。",
            ),
            (
                "popupDone",
                "任务完成时弹出对话框",
                "完成后直接查看结果，不打断正在编辑的内容。",
            ),
            (
                "showCounts",
                "显示消息数量",
                "关闭后，消息气泡和桌宠只显示提示点。",
            ),
            (
                "showUsage",
                "显示用量数字",
                "关闭后，悬浮条保留智能体图标与用量环。",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let top = y + 138 + index as i32 * 60;
            let on = notice_option(&self.snapshot, key);
            if index != 0 {
                rule(f, x, top);
            }
            f.text(Area(x + 20, top + 6, 303, 25), name, -14, WHITE);
            f.text(Area(x + 20, top + 30, 378, 22), note, 12, FAINT);
            switch(f, x, top + 18, on);
            if key == "sound" && active {
                f.hit(Area(x + 15, top + 2, 295, 56), Cmd::Notification(key));
                f.button(
                    Area(x + 325, top + 15, 72, 30),
                    "试听",
                    SKY,
                    TILE,
                    Cmd::PreviewSound,
                );
                f.hit(Area(x + 406, top + 2, 62, 56), Cmd::Notification(key));
            } else {
                f.hit(Area(x + 15, top + 2, W - 30, 56), Cmd::Notification(key));
            }
        }
    }
}
