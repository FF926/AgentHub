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
    if v >= 1_000_000 {
        format!("{:.2} M", v as f64 / 1_000_000.)
    } else if v >= 1_000 {
        format!("{:.1} K", v as f64 / 1_000.)
    } else if v > 0 {
        v.to_string()
    } else {
        "—".into()
    }
}
fn quota(t: &Value) -> Option<i32> {
    t["quota"]
        .as_f64()
        .filter(|q| (0.0..=100.0).contains(q))
        .map(|v| v.round() as i32)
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
        let strip = if side {
            Area(
                if self.dock == Dock::Right && has_panel {
                    574
                } else {
                    0
                },
                0,
                54,
                244,
            )
        } else {
            Area(if has_panel { 68 } else { 0 }, 0, 428, 49)
        };
        let panel = has_panel.then_some(Area(
            if side && self.dock == Dock::Left {
                64
            } else {
                0
            },
            if side { 0 } else { 59 },
            564,
            507,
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
                507
            } else {
                566
            },
            strip,
            panel,
        );
        let data = sessions(&self.snapshot);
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
            f.otter(Area(x + 14, 10, 28, 28));
            let title = if self.demo() {
                "演示模式"
            } else if !has_panel && wait > 0 {
                data.iter()
                    .find(|v| pending(v))
                    .map_or("AgentHub", |t| s(t, "project"))
            } else {
                "AgentHub"
            };
            f.text(Area(x + 50, 0, 86, 49), title, -15, WHITE);
            f.hit(Area(x + 6, 4, 128, 41), Cmd::Toggle);
            let (msg, color, bg, tab) = if wait > 0 {
                (format!("待处理  {wait}"), AMBER, 0x352419, 1)
            } else if running > 0 {
                (format!("运行中  {running}"), MINT, 0x143328, 2)
            } else {
                (format!("会话  {}", data.len()), FAINT, BTN, 0)
            };
            f.button(Area(x + 136, 11, 78, 27), msg, color, bg, Cmd::Tab(tab));
        }
        let mut latest: Vec<&Value> = data.iter().filter(|t| quota(t).is_some()).collect();
        latest.sort_by_key(|t| std::cmp::Reverse(n(t, "updated")));
        let mut seen = std::collections::HashSet::new();
        latest.retain(|t| seen.insert(s(t, "agent")));
        let total = data
            .iter()
            .map(|v| n(v, "tokens"))
            .fold(0u64, u64::saturating_add);
        if latest.is_empty() {
            let text = if total > 0 {
                token_text(total)
            } else {
                "用量".into()
            };
            if side {
                f.center(Area(x, 102, 54, 20), "Token", 12, FAINT);
                f.center(Area(x, 125, 54, 21), text, 12, SKY);
                f.hit(Area(x + 3, 95, 48, 60), Cmd::Usage);
            } else {
                f.center(
                    Area(x + 218, 1, 160, 46),
                    if total > 0 {
                        format!("{text}  tokens")
                    } else {
                        "查看用量".into()
                    },
                    13,
                    SKY,
                );
                f.hit(Area(x + 221, 6, 154, 36), Cmd::Usage);
            }
        }
        for (i, t) in latest.iter().take(2).enumerate() {
            let v = quota(t).unwrap_or(0);
            let col = if v > 40 { MINT } else { AMBER };
            let (a, b) = if side {
                (x + 14, 97 + i as i32 * 55)
            } else {
                (x + 230 + i as i32 * 81, 11)
            };
            f.ring(Area(a, b, 26, 26), v, col);
            f.logo(Area(a + 6, b + 6, 14, 14), s(t, "agent"), true);
            let label = if side {
                Area(x, b + 28, 54, 19)
            } else {
                Area(a + 29, b, 43, 26)
            };
            f.center(label, format!("{v}%"), -13, col);
            f.hit(
                if side {
                    Area(x + 4, b - 4, 46, 52)
                } else {
                    Area(a - 4, 6, 77, 37)
                },
                Cmd::Usage,
            );
        }
        let arrow = if side {
            Area(x + 10, 207, 34, 28)
        } else {
            Area(x + 387, 8, 32, 32)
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
                    Page::Usage => "用量明细",
                    Page::Start => "新建 Codex 会话",
                    Page::Settings => "悬浮窗设置",
                    _ => "",
                },
                -15,
                WHITE,
            );
        }
        if !self.demo() {
            f.button(
                Area(x + 336, y + 10, 72, 31),
                "＋ 新建",
                SKY,
                0x192436,
                Cmd::New,
            );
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
                let rows = filtered(&self.snapshot, self.tab);
                if rows.is_empty() {
                    let first = data.is_empty();
                    f.fill(Area(x + 9, y + 52, 546, 408), 16, TILE);
                    f.otter(Area(x + 246, y + 106, 72, 72));
                    f.center(
                        Area(x + 35, y + 199, 494, 28),
                        if first {
                            "欢迎使用 AgentHub"
                        } else {
                            "暂时没有符合条件的任务"
                        },
                        -19,
                        WHITE,
                    );
                    f.center(
                        Area(x + 20, y + 237, 524, 28),
                        if first {
                            "创建受管会话以便在此回复，或开启本机只读监控。"
                        } else {
                            "可以切换回全部会话。"
                        },
                        14,
                        FAINT,
                    );
                    if first && !self.demo() {
                        f.button(
                            Area(x + 119, y + 288, 156, 38),
                            "新建 Codex 会话",
                            BASE,
                            SKY,
                            Cmd::New,
                        );
                        f.button(
                            Area(x + 289, y + 288, 156, 38),
                            if self.watching() {
                                "正在只读监控"
                            } else {
                                "启用只读监控"
                            },
                            WHITE,
                            BTN,
                            Cmd::Settings,
                        );
                        if !self.watching() {
                            f.button(
                                Area(x + 205, y + 349, 154, 33),
                                "体验演示模式",
                                AMBER,
                                0x352419,
                                Cmd::Demo,
                            );
                        }
                    } else {
                        f.button(
                            Area(x + 213, y + 287, 138, 37),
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
                    } else if t["readonly"] == true {
                        "仅查看"
                    } else if s(t, "status") == "approval" {
                        "查看请求"
                    } else if s(t, "status") == "question" {
                        "回答问题"
                    } else if can_edit(t) {
                        "继续对话"
                    } else {
                        "查看详情"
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
                let rows = filtered(&self.snapshot, 0);
                f.fill(Area(x + 9, y + 52, 546, 408), 16, TILE);
                f.text(
                    Area(x + 29, y + 70, 302, 28),
                    "会话上报的 Token 合计",
                    15,
                    WHITE,
                );
                f.center(Area(x + 398, y + 69, 135, 28), token_text(total), -19, SKY);
                for (i, t) in rows.iter().skip(self.offset).take(4).enumerate() {
                    let top = y + 110 + i as i32 * 65;
                    let row = Area(x + 20, top, 524, 59);
                    f.fill(row, 10, 0x202025);
                    f.text(
                        Area(x + 32, top + 5, 265, 22),
                        format!("{} · {}", s(t, "agent"), s(t, "project")),
                        -14,
                        WHITE,
                    );
                    f.text(Area(x + 32, top + 28, 259, 24), short_id(t), 12, FAINT);
                    f.text(
                        Area(x + 300, top + 9, 133, 35),
                        format!("{} tokens", token_text(n(t, "tokens"))),
                        13,
                        WHITE,
                    );
                    let q = quota(t);
                    f.text(
                        Area(x + 433, top + 9, 102, 35),
                        q.map_or("额度未知".to_owned(), |v| format!("余 {v}%")),
                        13,
                        if q.is_some() { MINT } else { FAINT },
                    );
                    f.hit(row, Cmd::Open(target(t)));
                }
                f.text(
                    Area(x + 27, y + 390, 512, 25),
                    "横栏按来源显示最近一次上报的剩余额度。缺失数据不计入合计。",
                    13,
                    FAINT,
                );
                f.text(
                    Area(x + 27, y + 418, 512, 25),
                    "会话统计不等于今日账单。只读记录与受管会话可能重叠。",
                    13,
                    FAINT,
                );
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
                    ("只读监控本地智能体日志", self.watching(), Cmd::Watch),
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
                    "创建真实会话需要本机已配置 Codex。监控仅读取本地记录。",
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
            Page::Start => {
                f.fill(Area(x + 9, y + 52, 546, 408), 16, TILE);
                f.text(Area(x + 27, y + 72, 346, 29), "项目目录", -15, WHITE);
                f.button(
                    Area(x + 404, y + 69, 130, 32),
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
                f.detail = Some((Area(x + 28, y + 108, 501, 49), path.to_owned()));
                f.text(
                    Area(x + 27, y + 167, 489, 30),
                    "发给 Codex 的任务",
                    -15,
                    WHITE,
                );
                f.fill(Area(x + 26, y + 203, 509, 146), 9, INPUT);
                f.input = Some(Area(x + 34, y + 211, 493, 128));
                f.text(
                    Area(x + 28, y + 357, 500, 24),
                    "会使用本机的模型账户及额度。任务与结果由所选服务处理。",
                    13,
                    FAINT,
                );
                f.button(
                    Area(x + 392, y + 399, 143, 38),
                    "创建并发送",
                    BASE,
                    SKY,
                    Cmd::Send(self.page.clone()),
                );
            }
            Page::Detail(key) => self.detail(&mut f, key, x, y),
        }
        let msg = if !self.error.is_empty() {
            &self.error
        } else {
            s(&self.snapshot, "notice")
        };
        let page_count = match self.page {
            Page::Tasks => filtered(&self.snapshot, self.tab).len(),
            Page::Usage => data.len(),
            _ => 0,
        };
        let additional = if page_count > 4 {
            155
        } else if !matches!(self.page, Page::Usage) {
            105
        } else {
            0
        };
        if msg.is_empty() {
            let caption = if self.page == Page::Usage {
                "返回会话列表".to_owned()
            } else {
                format!("会话用量   {}  tokens     ›", token_text(total))
            };
            f.text(Area(x + 21, y + 465, 264, 35), caption, 13, FAINT);
            f.hit(
                Area(x + 15, y + 465, 271, 35),
                if self.page == Page::Usage {
                    Cmd::Back
                } else {
                    Cmd::Usage
                },
            );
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
        } else if edit || show_options {
            let hint = if let Some(j) = self.choice {
                format!("已选择第 {} 项 · 输入文字优先", j + 1)
            } else if edit {
                "Ctrl + Enter 发送，Enter 换行".into()
            } else {
                "先选择一个选项，再提交回答".into()
            };
            f.text(Area(x + 25, y + 402, 330, 36), hint, 13, FAINT);
            f.button(
                Area(x + 400, y + 402, 135, 36),
                if s(t, "status") == "done" {
                    "发送下一条"
                } else {
                    "提交回答"
                },
                BASE,
                SKY,
                Cmd::Send(self.page.clone()),
            );
        } else {
            f.text(
                Area(x + 26, y + 404, 365, 31),
                if t["readonly"] == true {
                    "只读会话，请在原客户端操作。"
                } else {
                    "此状态下无可用的回复操作。"
                },
                13,
                FAINT,
            );
        }
        if matches!(s(t, "status"), "done" | "error" | "stale") && !edit {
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
