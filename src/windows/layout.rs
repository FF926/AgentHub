use super::*;

fn status(t: &Value) -> (&'static str, u32, u32) {
    match s(t, "status") {
        "question" => ("待回复", AMBER, 0x38281c),
        "approval" => ("待审批", AMBER, 0x38281c),
        "running" => ("运行中", MINT, 0x153329),
        "done" => ("已完成", 0xc0c0c9, BTN),
        "stale" if t["liveHook"] == true => ("通知", SKY, BTN),
        "stale" => ("已断开", RED, 0x3b2020),
        _ => ("异常", RED, 0x3b2020),
    }
}
fn token_text(v: u64) -> String {
    if v >= 1_000_000_000 {
        format!("{:.2} B", v as f64 / 1_000_000_000.)
    } else if v >= 1_000_000 {
        format!("{:.2} M", v as f64 / 1_000_000.)
    } else if v >= 1_000 {
        format!("{:.1} K", v as f64 / 1_000.)
    } else if v > 0 {
        v.to_string()
    } else {
        "—".into()
    }
}
fn quota_color(v: Option<i32>) -> u32 {
    match v {
        Some(0..=10) => RED,
        Some(11..=30) => AMBER,
        Some(_) => MINT,
        None => FAINT,
    }
}
fn quota_label(v: Option<i32>) -> String {
    v.map_or_else(|| "—".into(), |q| format!("{q}%"))
}
fn until(reset: u64, now: u64) -> String {
    if reset == 0 {
        return "重置未知".into();
    }
    if now >= reset {
        return "待刷新".into();
    }
    let minutes = (reset - now).div_ceil(60);
    match minutes {
        1..=59 => format!("{minutes} 分后重置"),
        60..=1439 => format!("{}h {}m 后重置", minutes / 60, minutes % 60),
        _ => format!("{} 天 {}h 后重置", minutes / 1440, minutes / 60 % 24),
    }
}
fn provider_hint(v: &Value, watch: bool) -> &str {
    if !s(v, "hint").is_empty() {
        s(v, "hint")
    } else if !watch {
        "开启本机观察以发现已有会话，选择刷新可检查本地接入。"
    } else if v["canStart"] == true {
        "可新建会话并在这里接收回复。"
    } else {
        "尚未检测到可启动的客户端。请检查本机 CLI 与接入配置。"
    }
}
fn age(t: &Value) -> String {
    let at = n(t, "updated");
    if at == 0 {
        return String::new();
    }
    let delta = std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs()
        .saturating_sub(at);
    match delta {
        0..=59 => "刚刚".into(),
        60..=3599 => format!("{}m", delta / 60),
        _ => format!("{}h", delta / 3600),
    }
}

impl App {
    pub(super) fn layout(&self, d: i32) -> Frame {
        let has_panel = self.expanded;
        let side = matches!(self.dock, Dock::Left | Dock::Right);
        let data = sessions(&self.snapshot);
        let rows = filtered(&self.snapshot, self.tab);
        let ph = if self.page == Page::Tasks {
            panel_height(rows.len(), self.offset)
        } else {
            507
        };
        let now = std::time::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_secs();
        let strip = if side {
            Area(
                if self.dock == Dock::Right && has_panel {
                    574
                } else {
                    0
                },
                0,
                54,
                388,
            )
        } else {
            Area(if has_panel { 12 } else { 0 }, 0, 540, 49)
        };
        let panel = has_panel.then_some(Area(
            if side && self.dock == Dock::Left {
                64
            } else {
                0
            },
            if side { 0 } else { 59 },
            564,
            ph,
        ));
        let mut f = Frame::with_size(
            d,
            if !has_panel {
                strip.2
            } else if side {
                628
            } else {
                564
            },
            if !has_panel {
                strip.3
            } else if side {
                ph.max(strip.3)
            } else {
                ph + 59
            },
            strip,
            panel,
        );
        let wait = data.iter().filter(|v| pending(v)).count();
        let running = data.iter().filter(|t| s(t, "status") == "running").count();
        let x = strip.0;
        f.fill(strip, 24, BASE);
        if side {
            f.otter(Area(x + 12, 12, 30, 30));
            f.hit(Area(x + 5, 4, 44, 46), Cmd::Toggle);
            f.button(
                Area(x + 9, 55, 36, 26),
                wait.to_string(),
                AMBER,
                0x352419,
                Cmd::Tab(1),
            );
        } else {
            f.otter(Area(x + 10, 10, 28, 28));
            let title = if self.demo() {
                "演示模式"
            } else if !has_panel && wait > 0 {
                data.iter()
                    .find(|v| pending(v))
                    .map_or("AgentHub", |t| s(t, "project"))
            } else {
                "AgentHub"
            };
            f.text(Area(x + 44, 0, 72, 49), title, -14, WHITE);
            f.hit(Area(x + 6, 4, 111, 41), Cmd::Toggle);
            let (msg, color, bg, tab) = if wait > 0 {
                (format!("待处理  {wait}"), AMBER, 0x352419, 1)
            } else if running > 0 {
                (format!("运行中  {running}"), MINT, 0x143328, 2)
            } else {
                (format!("会话  {}", data.len()), FAINT, BTN, 0)
            };
            f.button(Area(x + 119, 11, 68, 27), msg, color, bg, Cmd::Tab(tab));
        }
        // Each icon owns a stable slot, even when its provider has no quota reading.
        for (i, agent) in AGENTS.into_iter().enumerate() {
            let row = provider(&self.snapshot, agent);
            let short = remaining(row, false, now);
            let weekly = remaining(row, true, now);
            let amount = cost(row);
            let percent = short.or(weekly);
            let color = if percent.is_none() && amount.is_some() {
                SKY
            } else {
                quota_color(percent)
            };
            let (a, b) = if side {
                (x + 14, 90 + i as i32 * 65)
            } else {
                (x + 195 + i as i32 * 78, 11)
            };
            f.ring(Area(a, b, 26, 26), percent.unwrap_or(0), color);
            f.logo(Area(a + 5, b + 5, 16, 16), agent, true);
            let label = if side {
                Area(x + 1, b + 28, 52, 32)
            } else {
                Area(a + 29, b - 4, 47, 34)
            };
            if weekly.is_some() {
                f.center(
                    Area(label.0, label.1, label.2, 16),
                    format!("5h {}", quota_label(short)),
                    -11,
                    quota_color(short),
                );
                f.center(
                    Area(label.0, label.1 + 16, label.2, 16),
                    format!("周 {}", quota_label(weekly)),
                    11,
                    quota_color(weekly),
                );
            } else {
                let text = if short.is_some() {
                    quota_label(short)
                } else {
                    amount.unwrap_or_else(|| "—".to_owned())
                };
                let size = if text.len() > 5 { -11 } else { -13 };
                f.center(label, text, size, color);
            }
            f.hit(
                if side {
                    Area(x + 4, b - 2, 46, 63)
                } else {
                    Area(a - 3, 5, 77, 39)
                },
                Cmd::Usage,
            );
        }
        let arrow = if side {
            Area(x + 10, 352, 34, 28)
        } else {
            Area(x + 507, 8, 28, 32)
        };
        f.center(arrow, if has_panel { "−" } else { "＋" }, 20, WHITE);
        f.hit(arrow, Cmd::Fold);
        let Some(Area(x, y, ..)) = panel else {
            return f;
        };
        f.fill(panel.unwrap(), 22, BASE);
        if self.page == Page::Tasks {
            for (i, label) in [
                format!("全部  {}", data.len()),
                format!("待处理  {wait}"),
                format!("运行中  {running}"),
            ]
            .into_iter()
            .enumerate()
            {
                let active = self.tab == i as u8;
                f.button(
                    Area(x + 15 + i as i32 * 89, y + 10, 84, 31),
                    label,
                    if active { WHITE } else { FAINT },
                    if active { BTN } else { BASE },
                    Cmd::Tab(i as u8),
                );
            }
        } else {
            f.button(
                Area(x + 15, y + 10, 72, 31),
                "‹  返回",
                WHITE,
                BTN,
                Cmd::Back,
            );
            f.text(
                Area(x + 102, y + 10, 180, 31),
                match self.page {
                    Page::Detail(_) => "会话详情",
                    Page::Usage => "用量与接入",
                    Page::Start(_) => "新建会话",
                    Page::Settings => "悬浮窗设置",
                    _ => "",
                },
                -15,
                WHITE,
            );
        }
        if !self.demo() {
            if matches!(self.page, Page::Usage | Page::Start(_)) {
                let refreshing = self.snapshot["refreshing"] == true;
                f.button(
                    Area(x + 319, y + 10, 89, 31),
                    if refreshing {
                        "刷新中…"
                    } else {
                        "刷新用量"
                    },
                    SKY,
                    0x192436,
                    Cmd::Refresh,
                );
            } else {
                f.button(
                    Area(x + 336, y + 10, 72, 31),
                    "＋ 新建",
                    SKY,
                    0x192436,
                    Cmd::New,
                );
            }
        }
        f.button(
            Area(x + 417, y + 10, 61, 31),
            if self.pinned { "已固定" } else { "固定" },
            if self.pinned { SKY } else { FAINT },
            BTN,
            Cmd::Pin,
        );
        f.button(
            Area(x + 486, y + 10, 61, 31),
            "设置",
            WHITE,
            BTN,
            Cmd::Settings,
        );
        match &self.page {
            Page::Tasks => {
                if rows.is_empty() {
                    let first = data.is_empty();
                    f.fill(Area(x + 9, y + 52, 546, 238), 16, TILE);
                    f.otter(Area(x + 246, y + 65, 72, 72));
                    f.center(
                        Area(x + 35, y + 137, 494, 29),
                        if first {
                            "欢迎使用 AgentHub"
                        } else {
                            "暂无符合条件的任务"
                        },
                        -18,
                        WHITE,
                    );
                    f.center(
                        Area(x + 20, y + 173, 524, 24),
                        if !first {
                            "可以切换回全部会话。"
                        } else if self.watching() {
                            "正在观察本机会话。也可以选择智能体开始新任务。"
                        } else {
                            "开启本机观察以发现已有会话，也可以直接新建任务。"
                        },
                        14,
                        FAINT,
                    );
                    if first && !self.demo() {
                        f.button(
                            Area(x + 119, y + 210, 156, 36),
                            "新建会话",
                            BASE,
                            SKY,
                            Cmd::New,
                        );
                        let (title, cmd) = if self.watching() {
                            ("查看接入状态", Cmd::Usage)
                        } else {
                            ("开启本机观察", Cmd::Watch)
                        };
                        f.button(Area(x + 289, y + 210, 156, 36), title, WHITE, BTN, cmd);
                        if !self.watching() {
                            f.button(
                                Area(x + 218, y + 254, 128, 25),
                                "体验演示模式",
                                AMBER,
                                0x352419,
                                Cmd::Demo,
                            );
                        }
                    } else {
                        f.button(
                            Area(x + 213, y + 210, 138, 37),
                            "全部会话",
                            SKY,
                            BTN,
                            Cmd::Tab(0),
                        );
                    }
                }
                for (i, t) in rows.iter().skip(self.offset).take(4).enumerate() {
                    let top = y + 52 + i as i32 * 103;
                    let (label, col, bg) = status(t);
                    let card = Area(x + 9, top, 546, 97);
                    f.fill(card, 14, TILE);
                    f.fill(Area(x + 10, top + 11, 3, 75), 2, col);
                    f.logo(Area(x + 25, top + 15, 30, 30), s(t, "agent"), false);
                    f.fill(Area(x + 70, top + 11, 56, 23), 6, bg);
                    f.center(Area(x + 70, top + 11, 56, 23), label, 12, col);
                    f.text(
                        Area(x + 134, top + 10, 180, 25),
                        s(t, "project"),
                        -15,
                        WHITE,
                    );
                    f.text(Area(x + 322, top + 11, 82, 24), short_id(t), 12, FAINT);
                    f.text(Area(x + 410, top + 11, 96, 24), s(t, "agent"), 12, FAINT);
                    f.center(Area(x + 506, top + 11, 34, 24), age(t), 11, FAINT);
                    f.text(Area(x + 70, top + 37, 461, 24), s(t, "summary"), 14, WHITE);
                    let key = target(t);
                    let has_draft = self.drafts.contains_key(&Page::Detail(key.clone()));
                    let action = if has_draft {
                        "有草稿"
                    } else {
                        card_action(t)
                    };
                    let max = n(t, "total");
                    let step = n(t, "step").min(max);
                    if max > 0 {
                        f.text(
                            Area(x + 70, top + 64, 109, 24),
                            format!("计划  {step}/{max}"),
                            12,
                            FAINT,
                        );
                        f.fill(Area(x + 179, top + 74, 103, 4), 2, BTN);
                        if step > 0 {
                            f.fill(
                                Area(
                                    x + 179,
                                    top + 74,
                                    (step.saturating_mul(103) / max) as i32,
                                    4,
                                ),
                                2,
                                MINT,
                            );
                        }
                    } else {
                        f.text(Area(x + 70, top + 64, 339, 24), s(t, "cwd"), 12, FAINT);
                    }
                    let (col, bg) = if can_edit(t) && !pending(t) {
                        (SKY, 0x1e2b42)
                    } else {
                        (col, bg)
                    };
                    f.fill(Area(x + 451, top + 62, 86, 25), 7, bg);
                    f.center(
                        Area(x + 451, top + 62, 86, 25),
                        format!("{action}  ›"),
                        12,
                        col,
                    );
                    f.hit(card, Cmd::Open(key));
                }
            }
            Page::Usage => {
                for (i, agent) in AGENTS.into_iter().enumerate() {
                    let v = provider(&self.snapshot, agent);
                    let top = y + 52 + i as i32 * 102;
                    let area = Area(x + 9, top, 546, 96);
                    f.fill(area, 14, TILE);
                    f.logo(Area(x + 24, top + 14, 29, 29), agent, false);
                    f.text(Area(x + 65, top + 6, 112, 25), agent, -14, WHITE);
                    let (state, ink) = if self.demo() {
                        ("演示", AMBER)
                    } else if v["canStart"] == true {
                        ("可新建", MINT)
                    } else if v["available"] == true {
                        ("已检测 CLI", SKY)
                    } else if v["detected"] == true {
                        ("已发现", SKY)
                    } else {
                        ("未检测", FAINT)
                    };
                    f.text(Area(x + 65, top + 31, 121, 17), state, 12, ink);
                    let short = remaining(v, false, now);
                    let weekly = remaining(v, true, now);
                    let amount = cost(v);
                    let tokens = token_text(n(v, "tokens"));
                    if short.is_none() && weekly.is_none() {
                        f.text(Area(x + 185, top + 8, 123, 22), "已上报费用", 12, FAINT);
                        f.text(
                            Area(x + 185, top + 31, 123, 22),
                            amount.as_deref().unwrap_or("—"),
                            -15,
                            if amount.is_some() { SKY } else { FAINT },
                        );
                        f.text(Area(x + 315, top + 8, 120, 22), "会话 Token", 12, FAINT);
                        f.text(Area(x + 315, top + 31, 120, 22), tokens, -15, WHITE);
                    } else {
                        for (dx, caption, q, deadline) in [
                            (185, "5h", short, "resetAt"),
                            (315, "周余量", weekly, "weeklyResetAt"),
                        ] {
                            f.text(
                                Area(x + dx, top + 5, 110, 24),
                                format!("{caption}  {}", quota_label(q)),
                                -14,
                                quota_color(q),
                            );
                            f.fill(Area(x + dx, top + 31, 100, 4), 2, BTN);
                            if let Some(q) = q.filter(|q| *q > 0) {
                                f.fill(Area(x + dx, top + 31, q, 4), 2, quota_color(Some(q)));
                            }
                            f.text(
                                Area(x + dx, top + 38, 119, 20),
                                until(n(v, deadline), now),
                                11,
                                FAINT,
                            );
                        }
                    }
                    let err = s(v, "usageError");
                    let hint = provider_hint(v, self.watching());
                    let source = s(v, "source");
                    let mut pieces = vec![];
                    if !source.is_empty() {
                        pieces.push(source.to_owned());
                    }
                    let last = n(v, "quotaAt").max(n(v, "weeklyAt"));
                    if last > 0 {
                        let mins = now.saturating_sub(last) / 60;
                        pieces.push(match mins {
                            0 => "刚刚更新".into(),
                            1..=59 => format!("{mins} 分钟前更新"),
                            _ => format!("{} 小时前更新", mins / 60),
                        });
                    }
                    if !err.is_empty() {
                        pieces.push(err.to_owned());
                    }
                    if pieces.is_empty() {
                        pieces.push(hint.to_owned());
                    }
                    let note = pieces.join(" · ");
                    f.text(
                        Area(x + 25, top + 63, 503, 24),
                        &note,
                        12,
                        if err.is_empty() { FAINT } else { AMBER },
                    );
                    f.center(Area(x + 529, top + 63, 15, 24), "›", 15, FAINT);
                    let info = format!(
                        concat!(
                            "{} · {}\r\n\r\n{}\r\n\r\n5 小时剩余 {}  ·  {}",
                            "\r\n周剩余 {}  ·  {}\r\n会话 Token {}\r\n已上报费用 {}"
                        ),
                        agent,
                        state,
                        note,
                        quota_label(short),
                        until(n(v, "resetAt"), now),
                        quota_label(weekly),
                        until(n(v, "weeklyResetAt"), now),
                        token_text(n(v, "tokens")),
                        amount.as_deref().unwrap_or("—")
                    );
                    f.hit(
                        area,
                        Cmd::Notice(if note == hint {
                            info
                        } else {
                            format!("{info}\r\n\r\n{hint}")
                        }),
                    );
                    if !self.demo() {
                        let enabled = v["canStart"] == true;
                        f.button(
                            Area(x + 440, top + 14, 98, 31),
                            if enabled {
                                "新建会话"
                            } else {
                                "接入说明"
                            },
                            if enabled { SKY } else { FAINT },
                            BTN,
                            Cmd::StartWith(agent),
                        );
                    }
                }
            }
            Page::Settings => {
                f.fill(Area(x + 9, y + 52, 546, 408), 16, TILE);
                f.text(Area(x + 26, y + 67, 98, 33), "悬浮位置", -14, WHITE);
                for (i, (label, dock)) in [
                    ("自由", Dock::Free),
                    ("顶部", Dock::Top),
                    ("左侧", Dock::Left),
                    ("右侧", Dock::Right),
                ]
                .into_iter()
                .enumerate()
                {
                    f.button(
                        Area(x + 150 + i as i32 * 97, y + 67, 90, 31),
                        label,
                        if self.dock == dock { BASE } else { WHITE },
                        if self.dock == dock { SKY } else { BTN },
                        Cmd::Dock(dock),
                    );
                }
                for (i, (title, on, cmd)) in [
                    ("桌面宠物", self.pet_on, Cmd::Pet),
                    ("系统通知", !self.quiet, Cmd::Quiet),
                    ("本机观察 · 发现会话并刷新用量", self.watching(), Cmd::Watch),
                    ("隔离演示模式", self.demo(), Cmd::Demo),
                ]
                .into_iter()
                .enumerate()
                {
                    let top = y + 114 + i as i32 * 51;
                    f.text(Area(x + 27, top, 345, 34), title, 14, WHITE);
                    f.button(
                        Area(x + 443, top, 88, 33),
                        if on { "关闭" } else { "开启" },
                        if on { MINT } else { SKY },
                        BTN,
                        cmd,
                    );
                }
                f.text(
                    Area(x + 27, y + 324, 500, 24),
                    "点击顶部任一智能体的图标可查看额度、接入方式和可用操作。",
                    13,
                    FAINT,
                );
                f.text(
                    Area(x + 27, y + 350, 500, 24),
                    "右键菜单可快速切换模式。关闭窗口将最小化到托盘。",
                    13,
                    FAINT,
                );
                f.button(
                    Area(x + 26, y + 397, 137, 36),
                    "最小化到托盘",
                    WHITE,
                    BTN,
                    Cmd::Hide,
                );
                f.button(
                    Area(x + 411, y + 397, 119, 36),
                    "退出程序",
                    RED,
                    0x382127,
                    Cmd::Quit,
                );
            }
            Page::Start(agent) => {
                let v = provider(&self.snapshot, agent);
                let can_start = v["canStart"] == true;
                let hint = provider_hint(v, self.watching());
                f.fill(Area(x + 9, y + 52, 546, 408), 16, TILE);
                for (i, item) in AGENTS.into_iter().enumerate() {
                    let active = agent == &item;
                    let color = if active {
                        BASE
                    } else if provider(&self.snapshot, item)["canStart"] == true {
                        WHITE
                    } else {
                        FAINT
                    };
                    f.button(
                        Area(x + 26 + i as i32 * 130, y + 68, 121, 33),
                        item,
                        color,
                        if active { SKY } else { BTN },
                        Cmd::StartWith(item),
                    );
                }
                if can_start {
                    f.text(Area(x + 27, y + 113, 359, 30), "项目目录", -14, WHITE);
                    f.button(
                        Area(x + 404, y + 111, 130, 32),
                        "选择文件夹…",
                        SKY,
                        BTN,
                        Cmd::Browse,
                    );
                    let path = if self.cwd.is_empty() {
                        "请先选择可信的项目文件夹"
                    } else {
                        &self.cwd
                    };
                    f.detail = Some((Area(x + 28, y + 151, 501, 45), path.to_owned()));
                    f.text(
                        Area(x + 27, y + 201, 489, 28),
                        format!("发给 {agent} 的任务"),
                        -14,
                        WHITE,
                    );
                    f.fill(Area(x + 26, y + 234, 509, 113), 9, INPUT);
                    f.input = Some(Area(x + 34, y + 242, 493, 96));
                    f.text(
                        Area(x + 27, y + 349, 500, 24),
                        "使用本机已登录的 CLI，发送任务会消耗对应服务的额度。",
                        13,
                        FAINT,
                    );
                    f.text(Area(x + 27, y + 376, 500, 23), hint, 12, SKY);
                    f.hit(Area(x + 26, y + 375, 505, 24), Cmd::Notice(hint.to_owned()));
                    f.button(
                        Area(x + 392, y + 404, 143, 36),
                        "创建并发送",
                        BASE,
                        SKY,
                        Cmd::Send(self.page.clone()),
                    );
                } else {
                    f.logo(Area(x + 28, y + 132, 32, 32), agent, false);
                    f.text(
                        Area(x + 74, y + 130, 460, 36),
                        format!("{agent} · 暂不可新建"),
                        -16,
                        WHITE,
                    );
                    f.detail = Some((
                        Area(x + 29, y + 189, 500, 142),
                        format!("{}\r\n\r\n{}", hint, s(v, "usageError")),
                    ));
                    f.text(
                        Area(x + 28, y + 353, 500, 26),
                        "安装或登录后点「刷新用量」。观察模式可发现已有会话。",
                        13,
                        FAINT,
                    );
                    f.button(
                        Area(x + 28, y + 394, 159, 38),
                        "查看用量与接入",
                        SKY,
                        BTN,
                        Cmd::Usage,
                    );
                    if !self.watching() {
                        f.button(
                            Area(x + 374, y + 394, 159, 38),
                            "开启本机观察",
                            BASE,
                            SKY,
                            Cmd::Watch,
                        );
                    }
                }
            }
            Page::Detail(key) => self.detail(&mut f, key, x, y),
        }
        let msg = if !self.error.is_empty() {
            &self.error
        } else {
            s(&self.snapshot, "notice")
        };
        let page_count = if self.page == Page::Tasks {
            rows.len()
        } else {
            0
        };
        let y = y + ph - 507;
        let additional = if page_count > 4 {
            155
        } else if !matches!(self.page, Page::Usage) {
            105
        } else {
            0
        };
        if msg.is_empty() {
            if self.page == Page::Usage {
                f.text(
                    Area(x + 20, y + 465, 375, 35),
                    "显示剩余额度 · — 表示未上报 · 点击卡片查看来源",
                    13,
                    FAINT,
                );
                if !self.watching() && !self.demo() {
                    f.button(
                        Area(x + 406, y + 468, 137, 30),
                        "开启本机观察",
                        SKY,
                        BTN,
                        Cmd::Watch,
                    );
                }
            } else {
                f.text(Area(x + 21, y + 465, 245, 35), "用量与接入    ›", 13, SKY);
                f.hit(Area(x + 15, y + 465, 126, 35), Cmd::Usage);
                if !self.watching() && !self.demo() && self.page == Page::Tasks && !data.is_empty()
                {
                    f.button(
                        Area(x + 152, y + 469, 131, 28),
                        "开启本机观察",
                        WHITE,
                        BTN,
                        Cmd::Watch,
                    );
                }
            }
        } else {
            f.text(
                Area(x + 20, y + 465, 520 - additional, 35),
                msg,
                13,
                if self.error.is_empty() { SKY } else { RED },
            );
            f.hit(
                Area(x + 15, y + 465, 525 - additional, 35),
                Cmd::Notice(msg.to_owned()),
            );
        }
        if page_count > 4 {
            f.button(
                Area(x + 395, y + 469, 43, 28),
                "‹",
                WHITE,
                BTN,
                Cmd::Scroll(false),
            );
            f.center(
                Area(x + 438, y + 469, 65, 28),
                format!("{}/{}", self.offset / 4 + 1, page_count.div_ceil(4)),
                12,
                FAINT,
            );
            f.button(
                Area(x + 503, y + 469, 43, 28),
                "›",
                WHITE,
                BTN,
                Cmd::Scroll(true),
            );
        } else if !matches!(self.page, Page::Usage) && !msg.is_empty() {
            // A persistent notice must not cover the usage action.
            f.hits.pop();
            f.hit(Area(x + 15, y + 465, 427, 35), Cmd::Notice(msg.to_owned()));
            f.button(
                Area(x + 446, y + 468, 94, 30),
                "查看用量",
                SKY,
                BTN,
                Cmd::Usage,
            );
        }
        f
    }
    fn detail(&self, f: &mut Frame, key: &Target, x: i32, y: i32) {
        f.fill(Area(x + 9, y + 52, 546, 408), 16, TILE);
        let Some(t) = resolve(&self.snapshot, key) else {
            f.text(
                Area(x + 26, y + 88, 515, 34),
                "此请求已过期或已由原客户端处理。请返回查看最新任务。",
                15,
                AMBER,
            );
            if self.drafts.contains_key(&self.page) || self.bound.as_ref() == Some(&self.page) {
                f.text(
                    Area(x + 26, y + 149, 500, 30),
                    "未发送的草稿可在此复制",
                    14,
                    WHITE,
                );
                f.input = Some(Area(x + 26, y + 182, 511, 138));
            }
            return;
        };
        let (label, col, bg) = status(t);
        f.fill(Area(x + 25, y + 68, 62, 25), 6, bg);
        f.center(Area(x + 25, y + 68, 62, 25), label, 13, col);
        f.text(
            Area(x + 99, y + 65, 430, 31),
            format!("{} · {}  {}", s(t, "project"), s(t, "agent"), short_id(t)),
            -15,
            WHITE,
        );
        let options = if can_write(t) && s(t, "status") == "question" {
            choices(t)
        } else {
            vec![]
        };
        let show_options = !options.is_empty();
        let more = options.len() > 3;
        let edit = can_edit(t);
        let bottom = if edit { 312 } else { 390 };
        let choice_y = bottom - if show_options { 48 } else { 0 };
        let read = Area(x + 27, y + 106, 509, choice_y - 114);
        f.detail = Some((read, disclosure(t)));
        if show_options {
            for (j, text) in options.iter().enumerate().skip(self.choice_base).take(3) {
                let selected = self.choice == Some(j);
                f.button(
                    Area(x + 26 + (j % 3) as i32 * 143, y + choice_y + 5, 136, 32),
                    format!("{}. {text}", j + 1),
                    if selected { BASE } else { WHITE },
                    if selected { SKY } else { BTN },
                    Cmd::Choose(key.clone(), j),
                );
            }
            if more {
                f.button(
                    Area(x + 455, y + choice_y + 5, 78, 32),
                    "下一组",
                    SKY,
                    BTN,
                    Cmd::More,
                );
            }
        }
        if edit {
            f.fill(Area(x + 25, y + 311, 512, 78), 9, INPUT);
            f.input = Some(Area(x + 32, y + 318, 497, 64));
        }
        if can_write(t) && s(t, "status") == "approval" {
            f.text(
                Area(x + 25, y + 402, 259, 36),
                "仅对本次请求生效",
                13,
                FAINT,
            );
            f.button(
                Area(x + 300, y + 402, 97, 36),
                "拒绝",
                RED,
                0x3d2223,
                Cmd::Approve(key.clone(), false),
            );
            f.button(
                Area(x + 408, y + 402, 128, 36),
                "允许本次",
                BASE,
                SKY,
                Cmd::Approve(key.clone(), true),
            );
        } else if cancel_queue(t).is_some() {
            f.text(
                Area(x + 25, y + 402, 358, 36),
                "本轮结束后发送 · 排队 30 分钟后过期",
                13,
                AMBER,
            );
            f.button(
                Area(x + 403, y + 402, 132, 36),
                "取消排队",
                AMBER,
                0x38281c,
                Cmd::CancelQueue(key.clone()),
            );
        } else if edit || show_options {
            let hint = if let Some(j) = self.choice {
                format!("已选择第 {} 项 · 输入文字优先", j + 1)
            } else if edit {
                match s(t, "relay") {
                    "resume" => "本机 CLI 续聊 · 发送会消耗账户额度",
                    "queue" => "本轮完成后用本机 CLI 发送 · 将消耗额度",
                    "steer" => "补充当前任务 · Ctrl + Enter 发送",
                    _ => "Ctrl + Enter 发送，Enter 换行",
                }
                .into()
            } else {
                "先选择一个选项，再提交回答".into()
            };
            f.text(Area(x + 25, y + 402, 330, 36), hint, 13, FAINT);
            f.button(
                Area(x + 400, y + 402, 135, 36),
                match s(t, "relay") {
                    "resume" => "继续会话",
                    "queue" => "排队回复",
                    "steer" => "追加指令",
                    _ if t["status"] == "done" => "发送下一条",
                    _ => "提交回答",
                },
                BASE,
                SKY,
                Cmd::Send(self.page.clone()),
            );
        } else {
            f.text(
                Area(x + 26, y + 404, 365, 31),
                if !s(t, "replyHint").is_empty() {
                    s(t, "replyHint")
                } else if t["readonly"] == true {
                    "缺少可回复的会话连接，请回原客户端处理。"
                } else {
                    "此状态下无可用的回复操作。"
                },
                13,
                FAINT,
            );
        }
        if matches!(s(t, "status"), "done" | "error" | "stale") && !edit && t["relay"] != "queued" {
            f.button(
                Area(x + 408, y + 402, 128, 36),
                "从列表移除",
                FAINT,
                BTN,
                Cmd::Dismiss(key.clone()),
            );
        }
    }
}
fn short_id(t: &Value) -> String {
    let id = s(t, "id");
    format!(
        "#{}",
        id.chars()
            .skip(id.chars().count().saturating_sub(8))
            .collect::<String>()
    )
}
