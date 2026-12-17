use super::*;
mod island;
mod notifications;
mod prompt;
pub(super) use prompt::GROUP;

fn status(t: &Value) -> (&'static str, u32, u32) {
    if let Some((title, _, fg, bg)) = island::style(s(t, "status")) {
        return (title, fg, bg);
    }
    match s(t, "status") {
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
pub(super) const QUOTA_RED: u32 = 0xff646d;
pub(super) const QUOTA_YELLOW: u32 = 0xffd45f;

fn reading_color(value: Option<Reading>) -> u32 {
    match (value.and_then(Reading::warning), value) {
        (Some(QuotaWarning::Critical), _) => QUOTA_RED,
        (Some(QuotaWarning::Low), _) => QUOTA_YELLOW,
        (_, Some(Reading::Amount(_))) => SKY,
        (_, Some(Reading::Percent(_))) => MINT,
        (_, None) => FAINT,
    }
}

// At 0% the arc is empty. Keep the warning visible even with numbers hidden
// without drawing a misleading sliver of progress.
fn quota_dot(f: &mut Frame, Area(x, y, w, h): Area, value: Option<Reading>) {
    if value.and_then(Reading::warning).is_some() {
        f.fill(Area(x + w - 9, y + h - 9, 10, 10), 5, BASE);
        f.fill(Area(x + w - 7, y + h - 7, 6, 6), 3, reading_color(value));
    }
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
        "开启本机观察以发现已有会话，点击「刷新全部」检查本地接入。"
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

const W: i32 = 484;
const SIDE: i32 = 56;
const H: i32 = 44;
const HEAD: i32 = 50;
const ROW: i32 = TASK_ROW_HEIGHT;
const FOOT: i32 = 44;
const GAP: i32 = 8;
const PANEL_MAX: i32 = 554;
const USAGE_ROW: i32 = 91;
pub(super) const MAX_WIDTH: i32 = W + SIDE + GAP;
pub(super) const MAX_HEIGHT: i32 = H + GAP + PANEL_MAX;
const DIVIDER: u32 = 0x25272a;
const SUBTLE: u32 = 0x989da8;

fn rule(f: &mut Frame, x: i32, y: i32) {
    f.fill(Area(x + 17, y, W - 34, 1), 0, DIVIDER);
}
fn tool(f: &mut Frame, x: i32, y: i32, icon: &'static str, color: u32, cmd: Cmd) {
    f.glyph(Area(x + 6, y + 6, 20, 20), icon, color);
    f.hit(Area(x, y, 32, 32), cmd);
}
// Navigation is separate from approving or relinquishing a live form.
// Keep the session identifier available for inspecting its full identity.
fn origin_control(frame: &mut Frame, area: Area, row: &Value) -> bool {
    if let Some(link) = native_link(row) {
        frame.center(area, "回到原会话 ↗", -12, SKY);
        frame.hit(area, Cmd::Jump(link));
        true
    } else if row["nativeOpen"] == "pending" {
        frame.center(area, "正在打开…", 12, FAINT);
        true
    } else {
        false
    }
}

fn expanded_text_height(body: &str) -> i32 {
    // Weighted width estimate only controls panel height. The native, scrollable
    // read-only control always gets the full unabridged request.
    let rows = body
        .lines()
        .map(|line| {
            let units: i32 = line.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
            (units + 53) / 54
        })
        .map(|n| n.max(1))
        .sum::<i32>();
    (rows.saturating_mul(21) + 8).clamp(56, 176)
}

fn options(t: &Value) -> Vec<&str> {
    if can_write(t) && t["status"] == "question" {
        choices(t)
    } else {
        Vec::new()
    }
}

fn panel_size(page: &Page, snapshot: &Value, count: usize, reading: bool) -> i32 {
    match page {
        Page::Tasks => panel_height(count),
        Page::Usage => HEAD + USAGE_ROW * 4 + FOOT,
        Page::Settings => 534,
        Page::Appearance => 494,
        Page::Notifications | Page::Display => 554,
        Page::Connections => 506,
        Page::Start(_) => 402,
        Page::Project(_, _, _, true) => 492,
        Page::Project(..) => 402,
        Page::Detail(k) => resolve(snapshot, k).map_or(274, |t| {
            if (!history(t).is_empty() && (reading || !pending(t)))
                || t["historyLoading"] == true && !pending(t)
            {
                return 554;
            }
            let body = expanded_text_height(&disclosure(t));
            let form = form_height(t);
            HEAD + 44 + body + 32 + form + FOOT
        }),
    }
}

// The island's size is independent of the open work panel. Unknown providers
// stay accessible from Usage without occupying an empty numeric slot.
impl App {
    /// Use one HWND coordinate system while a card opens, closes, changes its
    /// height, or the live island expires. SetWindowRgn is relative to the
    /// *current* owner, so moving/resizing it after changing its region would
    /// briefly punch a hole through the meter and reveal windows behind it.
    /// Only the actual islands and visible portion of the panel accept input.
    pub(super) fn anchored_layout(&self, d: i32, r: RECT) -> (Frame, RECT) {
        let side = matches!(self.dock, Dock::Right | Dock::Left);
        let w = px(d, if side { MAX_WIDTH } else { W });
        let h = px(d, if side { PANEL_MAX } else { MAX_HEIGHT });
        if let Some(slot) = self.band.slot.filter(|_|self.dock==Dock::Taskbar) {
            let left = clamp(slot.x, r.left, r.right-w);
            let top = slot.y-px(d,MAX_HEIGHT-H);
            let center = (slot.x-left)*96/d + taskbar::WIDTH/2;
            let frame = self.compose(d,Some((center,true)));
            return (frame,RECT{left,top,right:left+w,bottom:top+h});
        }
        // Use the other side of the anchor if a free-floating strip was
        // dragged to the bottom of the work area. Never cover the taskbar.
        let up = self.dock == Dock::Free
            && self.position.y + h > r.bottom
            && self.position.y + px(d, H) / 2 > (r.top + r.bottom) / 2;
        let (x, y) = match self.dock {
            Dock::Free => (
                self.position.x - w / 2,
                self.position.y - if up { px(d, MAX_HEIGHT - H) } else { 0 },
            ),
            Dock::Taskbar => (r.left + px(d, 12), r.bottom - h - px(d, 6)),
            Dock::Top => ((r.left + r.right - w) / 2, r.top),
            Dock::Left => (r.left + 8, (r.top + r.bottom - h) / 2),
            Dock::Right => (r.right - w - 8, (r.top + r.bottom - h) / 2),
        };
        let x = clamp(x, r.left, r.right - w);
        let y = clamp(y, r.top, r.bottom - h);
        let center = if self.dock == Dock::Free {
            (clamp(self.position.x - x, 0, w) * 96 + d / 2) / d
        } else {
            W / 2
        };
        let frame = self.compose(d, Some((center, up || self.dock == Dock::Taskbar)));
        (
            frame,
            RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
        )
    }

    /// Cropped layout for off-screen previews and isolated UI tests.
    pub(super) fn layout(&self, d: i32) -> Frame {
        self.compose(d, None)
    }

    fn compose(&self, d: i32, anchor: Option<(i32, bool)>) -> Frame {
        let side = matches!(self.dock, Dock::Right | Dock::Left);
        let open = self.expanded && !self.hidden;
        let data = sessions(&self.snapshot);
        let rows = self.task_rows();
        let prompt = prompt::Prompt::new(self);
        let ph = prompt.as_ref().map_or_else(
            || panel_size(&self.page, &self.snapshot, rows.len(), self.reading),
            prompt::Prompt::height,
        );
        let wait = data.iter().filter(|t| pending(t)).count();
        let running = data.iter().filter(|t| t["status"] == "running").count();
        let now = std::time::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_secs();
        let active = strip_agents(&self.snapshot, now);
        let live = island_row(&self.snapshot);
        let lead = match (live.is_some(), side) {
            (false, _) => 0,
            (true, true) => island::VERTICAL,
            (true, false) => island::LEAD,
        };
        let available = (W - 14 - lead) / active.len().max(1) as i32;
        let slots: Vec<_> = active
            .into_iter()
            .map(|a| {
                let v = provider(&self.snapshot, a);
                let label = strip_value(&self.snapshot, v, now);
                let (_, p) = meter_reading(reading(v, false, now), reading(v, true, now));
                let value_span = if label.is_empty() {
                    0
                } else if matches!(p, Some(Reading::Amount(_))) {
                    63
                } else if label.contains('$') {
                    (label.len() as i32 * 8 + 5).clamp(42, 62)
                } else if label.contains(' ') {
                    65
                } else {
                    42
                };
                let span = if !side && live.is_some() && value_span > 0 {
                    (available - 39).clamp(0, 48)
                } else {
                    value_span
                };
                (a, label, p, span)
            })
            .collect();
        let extent = lead
            + if side {
                16 + slots
                    .iter()
                    .map(|v| if v.1.is_empty() { 38 } else { 55 })
                    .sum::<i32>()
            } else {
                14 + slots.iter().map(|v| 39 + v.3).sum::<i32>()
            };
        let capsule = self.dock == Dock::Taskbar;
        let extent = if capsule { taskbar::WIDTH } else { extent };
        const TIP: i32 = 347;
        let tooltip = self.preview.filter(|_| !open);
        let card = if open {
            Some((W, ph))
        } else {
            tooltip.map(|_| (TIP, H))
        };
        let (strip, panel) = if side {
            let right = self.dock == Dock::Right;
            let (w, h) = card.unwrap_or_default();
            let span = if anchor.is_some() {
                PANEL_MAX
            } else {
                h.max(extent)
            };
            let x = match (right, anchor.is_some(), card) {
                (true, true, _) => W + GAP,
                (true, false, Some(_)) => w + GAP,
                _ => 0,
            };
            let strip = Area(x, (span - extent) / 2, SIDE, extent);
            let panel = card.map(|(w, h)| {
                Area(
                    if right { x - GAP - w } else { SIDE + GAP },
                    (span - h) / 2,
                    w,
                    h,
                )
            });
            (strip, panel)
        } else {
            let width = if anchor.is_some() {
                W
            } else {
                card.map_or(extent, |(w, _)| w.max(extent))
            };
            let (center, up) = anchor.unwrap_or((width / 2, false));
            let x = |w| if capsule && self.band.slot.is_none() { 0 } else { clamp(center - w / 2, 0, width - w) };
            let strip = Area(x(extent), if up { MAX_HEIGHT - H } else { 0 }, extent, H);
            let panel =
                card.map(|(w, h)| Area(x(w), if up { strip.1 - GAP - h } else { H + GAP }, w, h));
            (strip, panel)
        };
        // The backing bitmap only needs the painted extent. In particular a
        // folded top strip does not allocate a panel-sized DIB on each tick.
        let width = (strip.0 + strip.2).max(panel.map_or(0, |p| p.0 + p.2));
        let height = (strip.1 + strip.3).max(panel.map_or(0, |p| p.1 + p.3));
        let mut f = Frame::with_size(d, width, height, strip, panel);
        f.notch = self.dock == Dock::Top && self.option("notch") == 1;
        f.material = self.option("material");
        f.hit(strip, Cmd::Toggle);
        if capsule {
            island::capsule(&mut f, live, show_badge(&self.snapshot), running, wait);
        } else {
            if let Some(row) = live {
                island::draw(&mut f, row, show_badge(&self.snapshot), side);
            }
            let mut pos = lead + if side { strip.1 + 8 } else { strip.0 + 7 };
            for (name, label, p, span) in slots {
                let color = reading_color(p);
                let (x, y) = if side {
                    (strip.0 + 14, pos + 4)
                } else {
                    (pos + 5, strip.1 + 8)
                };
                if matches!(p, Some(Reading::Amount(_))) {
                    f.logo(Area(x + 2, y + 2, 24, 24), name, false);
                } else {
                    let percent = if let Some(Reading::Percent(p)) = p {
                        p
                    } else {
                        0
                    };
                    f.ring(Area(x, y, 28, 28), percent, color);
                    f.logo(Area(x + 5, y + 5, 18, 18), name, true);
                }
                if self.option("dots") == 1 {
                    quota_dot(&mut f, Area(x, y, 28, 28), p);
                }
                let (count, waiting) = self.alerts.agent_badge(&self.snapshot, name);
                if count > 0 {
                    f.inbox(
                        Area(x, y, 28, 28),
                        count,
                        waiting,
                        show_badge(&self.snapshot),
                    );
                }
                if open && self.page == Page::Tasks && self.scope == Some(name) {
                    f.fill(Area(x + 7, y + 30, 14, 2), 1, MINT);
                }
                if side {
                    let dy = if label.is_empty() { 38 } else { 55 };
                    if !label.is_empty() {
                        let size = if label.len() > 9 { -10 } else { -12 };
                        f.center(
                            Area(strip.0 + 2, pos + 34, SIDE - 4, 17),
                            label,
                            size,
                            color,
                        );
                    }
                    f.hit(Area(strip.0 + 5, pos, 46, dy), Cmd::Meter(name));
                    pos += dy;
                } else {
                    if !label.is_empty() {
                        let area = Area(x + 31, strip.1, span, H);
                        if live.is_some() {
                            island::caption(&mut f, area, &label, color);
                        } else {
                            let size = if label.len() >= 7 { -12 } else { -13 };
                            f.center(area, label, size, color);
                        }
                    }
                    f.hit(Area(pos + 1, strip.1 + 5, 37 + span, 34), Cmd::Meter(name));
                    pos += 39 + span;
                }
            }
        }
        let Some(Area(x, y, ..)) = panel else {
            return f;
        };
        if let Some(name) = tooltip {
            self.preview_quota(&mut f, x, y, name, now);
            f.hit(Area(x + 11, y + 5, TIP - 22, H - 10), Cmd::Usage);
            return f;
        }
        if let Page::Detail(key) = &self.page {
            f.card_tint = resolve(&self.snapshot, key).map(|row| island::accent(s(row, "agent")));
        }
        if let Some(prompt) = prompt {
            prompt.draw(self, &mut f, x, y);
            return f;
        }
        let counts = if let Some(agent) = self.scope.filter(|_| self.page == Page::Tasks) {
            let items = || data.iter().filter(|r| r["agent"] == agent);
            [
                items().count(),
                items().filter(|r| pending(r)).count(),
                items().filter(|r| r["status"] == "running").count(),
            ]
        } else {
            [data.len(), wait, running]
        };
        self.header(&mut f, x, y, counts);
        match &self.page {
            Page::Tasks => self.tasks(&mut f, x, y, &rows),
            Page::Usage => self.usage(&mut f, x, y, now),
            Page::Detail(key) => self.detail(&mut f, x, y, ph, key),
            Page::Start(agent) | Page::Project(agent, ..) => self.start(&mut f, x, y, agent),
            Page::Settings => self.settings(&mut f, x, y),
            Page::Appearance => self.appearance(&mut f, x, y),
            Page::Display => self.display_preferences(&mut f, x, y),
            Page::Notifications => self.notification_settings(&mut f, x, y),
            Page::Connections => self.connections(&mut f, x, y),
        }
        self.footer(&mut f, x, y + ph - FOOT, rows.len());
        f
    }

    fn preview_quota(&self, f: &mut Frame, x: i32, y: i32, name: &str, now: u64) {
        let v = provider(&self.snapshot, name);
        let short = reading(v, false, now);
        let weekly = reading(v, true, now);
        let price = cost(v);
        f.logo(Area(x + 14, y + 12, 20, 20), name, true);
        if short.is_none() && weekly.is_none() && !usage_detail(v, now).is_empty() {
            f.text(
                Area(x + 43, y + 6, 285, 32),
                usage_detail(v, now).lines().next().unwrap_or(""),
                12,
                SKY,
            );
            return;
        }
        if short.is_none() && weekly.is_none() && price.is_none() {
            f.text(
                Area(x + 43, y + 6, 279, 32),
                format!("{name}   ·   尚无读数，点击查看接入"),
                12,
                FAINT,
            );
            return;
        }
        for (dx, caption, q) in [
            (42, period(v, false), short),
            (133, period(v, true), weekly),
        ] {
            let caption = match caption {
                "5 小时" => "5h",
                "本周" | "每周" => "周",
                "剩余额度" => "额度",
                other => other,
            };
            f.text(Area(x + dx, y + 5, 41, 34), caption, 12, FAINT);
            let amount = matches!(q, Some(Reading::Amount(_)));
            f.text(
                Area(x + dx + 39, y + 5, 48, 34),
                q.map_or_else(
                    || "—".into(),
                    |r| {
                        if amount {
                            format!("余{}", r.compact())
                        } else {
                            r.label()
                        }
                    },
                ),
                if amount { -11 } else { -14 },
                reading_color(q),
            );
        }
        f.text(Area(x + 218, y + 5, 31, 34), "费用", 12, FAINT);
        f.center(
            Area(x + 250, y + 5, 80, 34),
            price.as_deref().unwrap_or("—"),
            -13,
            if price.is_some() { WHITE } else { FAINT },
        );
    }

    fn header(&self, f: &mut Frame, x: i32, y: i32, counts: [usize; 3]) {
        let top = y + 9;
        if self.page == Page::Tasks {
            let left = x + 14;
            f.fill(Area(left, top, 246, 32), 16, TILE);
            for (slot, (i, label)) in [(1, "待处理"), (2, "运行中"), (0, "全部")]
                .into_iter()
                .enumerate()
            {
                let a = Area(left + 2 + slot as i32 * 81, top + 2, 80, 28);
                let selected = self.tab == i as u8;
                if selected {
                    f.fill(a, 14, BTN);
                }
                let c = if selected {
                    WHITE
                } else if i == 1 && counts[i] > 0 {
                    AMBER
                } else {
                    FAINT
                };
                f.center(
                    a,
                    format!("{label}  {}", counts[i]),
                    if selected { -13 } else { 13 },
                    c,
                );
                f.hit(a, Cmd::Tab(i as u8));
            }
        } else {
            tool(f, x + 9, top, "back", WHITE, Cmd::Back);
            let title = match &self.page {
                Page::Usage => "用量与接入",
                Page::Settings => "悬浮窗设置",
                Page::Appearance => "桌宠与动效",
                Page::Display => "外观、桌宠与延时",
                Page::Notifications => "通知与数字",
                Page::Connections => "问答接入",
                Page::Project(_, _, _, true) => "带上下文新建 · 预览",
                Page::Project(..) => "独立新会话",
                Page::Start(_) => "新建会话",
                Page::Detail(k) => resolve(&self.snapshot, k)
                    .map(headline)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("会话详情"),
                Page::Tasks => "会话",
            };
            let linked = matches!(&self.page, Page::Detail(key) if !self.demo()
            && resolve(&self.snapshot,key).is_some_and(|row| {
                // A read-only native prompt has a larger primary action below.
                (row["nativePending"]!=true || self.reading)
                    && origin_control(f,Area(x+269,top,99,32),row)
            }));
            f.text(
                Area(x + 46, top, if linked { 216 } else { 285 }, 32),
                title,
                -16,
                WHITE,
            );
        }
        if !self.demo() {
            if matches!(self.page, Page::Usage | Page::Start(_) | Page::Project(..)) {
                let busy = refresh_busy(&self.snapshot, None);
                if !busy {
                    f.glyph(Area(x + 324, top + 7, 18, 18), "refresh", MINT);
                    f.hit(Area(x + 317, top, 87, 32), Cmd::Refresh(None));
                }
                f.center(
                    Area(x + 341, top, 62, 32),
                    if busy { "刷新中…" } else { "刷新全部" },
                    12,
                    MINT,
                );
            } else if self.page == Page::Tasks {
                f.glyph(Area(x + 341, top + 6, 20, 20), "plus", MINT);
                f.text(Area(x + 364, top, 38, 32), "新建", -13, MINT);
                f.hit(Area(x + 337, top, 66, 32), Cmd::New);
            } else if let Page::Detail(k) = &self.page {
                // A separate conversation is only accessible via the explicit
                // plus action. The reply editor must never start a session.
                let cmd = match resolve(&self.snapshot, k) {
                    Some(t) if can_copy_context(&self.snapshot, t) => Cmd::WithContext(k.clone()),
                    Some(t) if project_agent(t).is_some() => Cmd::Project(k.clone()),
                    _ => Cmd::New,
                };
                tool(f, x + 371, top, "plus", MINT, cmd);
            }
        } else {
            f.center(Area(x + 334, top, 66, 32), "演示", 12, AMBER);
        }
        tool(
            f,
            x + 405,
            top,
            "pin",
            if self.pinned { MINT } else { FAINT },
            Cmd::Pin,
        );
        tool(f, x + 441, top, "down", WHITE, Cmd::Fold);
        rule(f, x, y + HEAD - 1);
    }

    fn tasks(&self, f: &mut Frame, x: i32, y: i32, rows: &[&Value]) {
        if rows.is_empty() {
            let first = sessions(&self.snapshot).is_empty();
            f.otter(Area(x + 211, y + 60, 62, 62));
            f.center(
                Area(x + 12, y + 125, W - 24, 24),
                if first {
                    "欢迎使用 AgentHub"
                } else {
                    "没有符合条件的会话"
                },
                -16,
                WHITE,
            );
            f.center(
                Area(x + 12, y + 152, W - 24, 25),
                if !first {
                    "切换到全部，查看已有会话。"
                } else if self.watching() {
                    "等待会话更新，也可以直接开始一项任务。"
                } else {
                    "开启本机观察，查看已有会话和额度。"
                },
                13,
                FAINT,
            );
            if first && !self.demo() {
                let (name, cmd) = if self.watching() {
                    ("查看接入状态", Cmd::Usage)
                } else {
                    ("开启本机观察", Cmd::Watch)
                };
                f.button(Area(x + 101, y + 183, 134, 34), name, BASE, MINT, cmd);
                f.button(
                    Area(x + 247, y + 183, 134, 34),
                    "新建会话",
                    WHITE,
                    BTN,
                    Cmd::New,
                );
                if !self.watching() {
                    f.center(Area(x + 175, y + 218, 134, 28), "体验演示模式", 12, FAINT);
                    f.hit(Area(x + 175, y + 218, 134, 28), Cmd::Demo);
                }
            } else {
                f.button(
                    Area(x + 177, y + 188, 130, 35),
                    "全部会话",
                    WHITE,
                    BTN,
                    Cmd::Tab(0),
                );
            }
            return;
        }
        let first = self
            .scroll
            .first()
            .min(rows.len().saturating_sub(scroll::VISIBLE));
        let shift = if rows.len() > scroll::VISIBLE {
            self.scroll.shift()
        } else {
            0
        };
        let height = rows.len().min(scroll::VISIBLE) as i32 * ROW;
        let mut layer = Frame::default();
        self.list_items(&mut layer, &rows[first..]);
        f.rows(Area(x + 1, y + HEAD, W - 2, height), layer, first, shift);
    }
    fn list_items(&self, f: &mut Frame, rows: &[&Value]) {
        let x = -1;
        for (i, t) in rows.iter().take(scroll::VISIBLE + 1).enumerate() {
            let top = i as i32 * ROW;
            let (status, col, bg) = status(t);
            if i > 0 {
                f.fill(Area(x + 57, top, W - 76, 1), 0, DIVIDER);
            }
            let key = target(t);
            let left = x + 57;
            let agent = s(t, "agent");
            let project = s(t, "project").trim();
            let title = headline(t);
            let user = s(t, "lastUser").trim();
            let summary = task_summary(t);
            f.logo(Area(x + 18, top + 15, 26, 26), agent, true);
            if pending(t) {
                f.fill(Area(x + 7, top + 15, 3, 26), 2, col);
            }
            // Project and agent stay separate from the larger conversation
            // title. Never put a draft or a model answer in the user's row.
            let context = if project.is_empty() || project == agent || project == title {
                short_id(t)
            } else {
                project.to_owned()
            };
            f.text(Area(left, top + 7, 248, 20), context, 12, SKY);
            f.text(Area(x + 316, top + 7, 90, 20), agent, 12, FAINT);
            f.center(Area(x + 411, top + 7, 55, 20), age(t), 12, SUBTLE);
            f.text(Area(left, top + 26, 329, 24), title, -15, WHITE);
            f.fill(Area(x + 394, top + 27, 69, 22), 11, bg);
            f.fill(Area(x + 403, top + 35, 6, 6), 3, col);
            f.text(Area(x + 415, top + 27, 46, 22), status, 11, col);
            if !user.is_empty() {
                f.text(Area(left, top + 51, 21, 20), "你", -12, MINT);
                f.text(Area(left + 22, top + 51, 385, 20), user, 13, 0xdadfe5);
            } else if !s(t, "cwd").is_empty() {
                f.text(Area(left, top + 51, 405, 20), s(t, "cwd"), 12, FAINT);
            } else {
                f.text(
                    Area(left, top + 51, 405, 20),
                    "暂无可读取的用户消息",
                    12,
                    SUBTLE,
                );
            }
            let total = n(t, "total");
            let mut indent = 0;
            if total > 0 {
                let completed = n(t, "step").min(total);
                f.fill(Area(left, top + 81, 57, 4), 2, BTN);
                if completed > 0 {
                    f.fill(
                        Area(
                            left,
                            top + 81,
                            (completed.saturating_mul(57) / total).max(1) as i32,
                            4,
                        ),
                        2,
                        MINT,
                    );
                }
                f.text(
                    Area(left + 65, top + 72, 46, 22),
                    format!("{completed}/{total}"),
                    11,
                    FAINT,
                );
                indent = 114;
            }
            let warning = matches!(s(t, "delivery"), "rejected" | "unknown");
            f.hit(
                Area(x + 8, top + 2, W - 16, ROW - 4),
                Cmd::Open(key.clone()),
            );
            let linked = !self.demo() && origin_control(f, Area(x + 280, top + 68, 95, 30), t);
            let span = if linked { 218 } else { 312 };
            f.text(
                Area(left + indent, top + 72, span - indent, 22),
                summary,
                12,
                if pending(t) || warning { AMBER } else { FAINT },
            );
            let action = if t["delivery"] != "pending"
                && self.drafts.contains_key(&Page::Detail(key.clone()))
            {
                "有草稿"
            } else {
                card_action(t)
            };
            let accent = if pending(t) {
                AMBER
            } else if can_draft(t) {
                MINT
            } else {
                FAINT
            };
            f.center(
                Area(x + 375, top + 68, 90, 30),
                format!("{action}  ›"),
                -12,
                accent,
            );
        }
    }
    fn usage(&self, f: &mut Frame, x: i32, y: i32, now: u64) {
        for (i, agent) in AGENTS.into_iter().enumerate() {
            let v = provider(&self.snapshot, agent);
            let top = y + HEAD + i as i32 * USAGE_ROW;
            if i > 0 {
                rule(f, x, top);
            }
            let short = reading(v, false, now);
            let weekly = reading(v, true, now);
            let (use_weekly, p) = meter_reading(short, weekly);
            let detail = usage_detail(v, now);
            let cost = cost(v);
            let (state, ink) = if self.demo() {
                ("演示", AMBER)
            } else if v["canStart"] == true {
                ("已接入", MINT)
            } else if p.is_some() {
                ("已读额度", MINT)
            } else if !detail.is_empty() {
                ("部分读数", SKY)
            } else if v["detected"] == true {
                ("已发现", SKY)
            } else {
                ("未检测", FAINT)
            };
            if matches!(p, Some(Reading::Amount(_))) {
                f.logo(Area(x + 20, top + 15, 24, 24), agent, false);
            } else {
                let value = remaining(v, use_weekly, now);
                f.ring(
                    Area(x + 19, top + 14, 26, 26),
                    value.unwrap_or(0),
                    reading_color(p),
                );
                f.logo(Area(x + 24, top + 19, 16, 16), agent, true);
            }
            quota_dot(f, Area(x + 19, top + 14, 26, 26), p);
            f.text(Area(x + 55, top + 7, 103, 22), agent, -14, WHITE);
            f.text(Area(x + 55, top + 29, 88, 20), state, 12, ink);
            let amount = cost.as_deref().unwrap_or("—");
            let numbers = format!("{} tokens", token_text(n(v, "tokens")));
            if short.is_some() || weekly.is_some() {
                for (j, label, q) in [(0, period(v, false), short), (1, period(v, true), weekly)] {
                    let dy = top + 9 + j * 23;
                    let fill = reading_color(q);
                    f.text(Area(x + 164, dy, 50, 20), label, 12, FAINT);
                    if let Some(Reading::Amount(amount)) = q {
                        f.text(
                            Area(x + 218, dy, 147, 20),
                            format!("剩余 {amount}"),
                            if amount > 999_999_999_999 { -10 } else { -13 },
                            fill,
                        );
                    } else {
                        f.fill(Area(x + 218, dy + 8, 93, 4), 2, BTN);
                        if let Some(Reading::Percent(n @ 1..)) = q {
                            f.fill(Area(x + 218, dy + 8, (93 * n / 100).max(2), 4), 2, fill);
                        }
                        f.center(
                            Area(x + 315, dy, 51, 20),
                            q.map_or_else(|| "—".into(), Reading::label),
                            -13,
                            fill,
                        );
                    }
                }
            } else if !detail.is_empty() {
                f.text(Area(x + 164, top + 8, 196, 22), "模型额度未知", 12, FAINT);
                f.text(
                    Area(x + 164, top + 31, 196, 21),
                    detail.lines().next().unwrap_or(""),
                    -13,
                    SKY,
                );
            } else {
                f.text(
                    Area(x + 164, top + 8, 196, 22),
                    if cost.is_some() {
                        "已上报费用"
                    } else {
                        "会话用量"
                    },
                    12,
                    FAINT,
                );
                f.text(
                    Area(x + 164, top + 31, 196, 21),
                    if cost.is_some() {
                        amount
                    } else if n(v, "tokens") > 0 {
                        &numbers
                    } else {
                        "暂无读数"
                    },
                    -14,
                    WHITE,
                );
            }
            let last = [
                short.map(|_| n(v, "quotaAt")),
                weekly.map(|_| n(v, "weeklyAt")),
                (!detail.is_empty()).then(|| n(v, "detailAt")),
            ]
            .into_iter()
            .flatten()
            .max()
            .unwrap_or_default();
            let freshness = if last > 0 {
                let minutes = now.saturating_sub(last) / 60;
                match minutes {
                    0 => "刚刚更新".into(),
                    1..=59 => format!("{minutes} 分钟前更新"),
                    _ => format!("{} 小时前更新", minutes / 60),
                }
            } else {
                String::new()
            };
            let hint = provider_hint(v, self.watching());
            let err = s(v, "usageError");
            let source = s(v, "source");
            let note = if !err.is_empty() {
                err.into()
            } else if p.is_some() || !detail.is_empty() {
                [source, &freshness, &numbers]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("   ·   ")
            } else if cost.is_some() {
                format!("{numbers}   ·   {source}")
            } else {
                hint.into()
            };
            f.text(
                Area(x + 19, top + 58, 348, 23),
                &note,
                12,
                if err.is_empty() { FAINT } else { AMBER },
            );
            let mut desc = format!("{agent}   ·   {state}\r\n{hint}\r\n\r\n");
            for (label, value, at) in [
                (period(v, false), short, "resetAt"),
                (period(v, true), weekly, "weeklyResetAt"),
            ] {
                if let Some(value) = value {
                    let label = if label == "剩余额度" {
                        "额度"
                    } else {
                        label
                    };
                    desc.push_str(&format!(
                        "{label}剩余 {}   ·   {}\r\n",
                        value.label(),
                        until(n(v, at), now)
                    ));
                }
            }
            if p.is_none() {
                desc.push_str("模型额度未知\r\n");
            }
            if !detail.is_empty() {
                desc.push_str(detail);
                desc.push_str("\r\n");
            }
            desc.push_str(&format!(
                "会话 Token {}\r\n已上报费用 {amount}\r\n\r\n{source}  {freshness}\r\n{err}",
                token_text(n(v, "tokens"))
            ));
            f.hit(
                Area(
                    x + 10,
                    top + 3,
                    if self.demo() { W - 20 } else { 360 },
                    USAGE_ROW - 6,
                ),
                Cmd::Notice(desc),
            );
            if !self.demo() {
                let can = v["canStart"] == true;
                f.button(
                    Area(x + 379, top + 11, 87, 30),
                    if can { "新建会话" } else { "接入说明" },
                    if can { MINT } else { WHITE },
                    TILE,
                    Cmd::StartWith(agent),
                );
                let busy = refresh_busy(&self.snapshot, Some(agent));
                let row = Area(x + 379, top + 48, 87, 30);
                if busy {
                    f.center(row, "刷新中…", 12, SKY);
                } else {
                    f.glyph(Area(x + 397, top + 56, 15, 15), "refresh", SKY);
                    f.text(Area(x + 418, top + 48, 42, 30), "刷新", 12, SKY);
                    f.hit(row, Cmd::Refresh(Some(agent)));
                }
            } else {
                f.center(Area(x + 373, top + 16, 98, 30), "详情  ›", 12, FAINT);
            }
        }
    }

    fn settings(&self, f: &mut Frame, x: i32, y: i32) {
        f.text(Area(x + 20, y + 63, 69, 30), "位置", -14, WHITE);
        f.fill(Area(x + 108, y + 61, 358, 34), 17, TILE);
        for (i, (label, dock)) in [
            ("自由", Dock::Free),
            ("顶部", Dock::Top),
            ("左侧", Dock::Left),
            ("右侧", Dock::Right),
            ("任务栏", Dock::Taskbar),
        ]
        .into_iter()
        .enumerate()
        {
            let a = Area(x + 110 + i as i32 * 71, y + 63, 69, 30);
            if self.dock == dock {
                f.fill(a, 15, BTN);
            }
            f.center(a, label, 13, if self.dock == dock { WHITE } else { FAINT });
            f.hit(a, Cmd::Dock(dock));
        }
        for (i, (label, on, cmd)) in [
            ("桌面宠物", self.pet_on, Cmd::Pet),
            ("消息通知", !self.quiet, Cmd::Quiet),
            ("本机观察 · 发现会话并刷新用量", self.watching(), Cmd::Watch),
            ("隔离演示模式", self.demo(), Cmd::Demo),
        ]
        .into_iter()
        .enumerate()
        {
            let a = y + 105 + i as i32 * 41;
            rule(f, x, a);
            f.text(Area(x + 20, a + 5, 313, 30), label, 14, WHITE);
            f.text(
                Area(x + 366, a + 5, 44, 30),
                if on { "已开启" } else { "已关闭" },
                12,
                FAINT,
            );
            f.fill(
                Area(x + 422, a + 9, 41, 23),
                12,
                if on { MINT } else { BTN },
            );
            f.fill(
                Area(x + if on { 442 } else { 424 }, a + 11, 19, 19),
                10,
                WHITE,
            );
            if matches!(cmd, Cmd::Pet | Cmd::Quiet) {
                let (title, open) = if cmd == Cmd::Pet {
                    ("主题与动效  ›", Cmd::Appearance)
                } else {
                    ("通知与数字  ›", Cmd::Notifications)
                };
                f.hit(Area(x + 15, a + 3, 135, 35), cmd.clone());
                f.hit(Area(x + 355, a + 3, 114, 35), cmd);
                f.button(Area(x + 169, a + 6, 137, 28), title, SKY, TILE, open);
            } else {
                f.hit(Area(x + 15, a + 3, W - 30, 35), cmd);
            }
        }
        rule(f, x, y + 270);
        let desk = &self.snapshot["desktop"];
        f.text(Area(x + 20, y + 276, 230, 28), "原会话回复", -14, WHITE);
        let info = if self.demo() {
            "演示中不可修改"
        } else if !self.watching() {
            "请先开启本机观察"
        } else {
            concat!("本机 · v", env!("CARGO_PKG_VERSION"))
        };
        f.center(Area(x + 326, y + 276, 140, 28), info, 12, FAINT);
        f.button(
            Area(x + 169, y + 275, 137, 28),
            "问答接入  ›",
            SKY,
            TILE,
            Cmd::Connections,
        );
        let installed = desk["agyInstalled"] == true;
        for (i, (name, connected, action, button)) in [
            (
                "Antigravity App",
                desk["agyConnected"] == true,
                if installed { "removeAgy" } else { "installAgy" },
                if installed {
                    "移除扩展"
                } else {
                    "启用扩展"
                },
            ),
            (
                "ZCode",
                desk["zcodeConnected"] == true,
                "exportZcode",
                "导出插件",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let top = y + 307 + i as i32 * 44;
            let stage = s(desk, if i == 0 { "agyStatus" } else { "zcodeStatus" });
            let count = format!("{} 条可写", desk["zcodeWritable"].as_u64().unwrap_or(0));
            let (label, color) = match stage {
                "demo" => ("演示", FAINT),
                "watchOff" => ("观察已关", AMBER),
                "grantRequired" => ("待授权", AMBER),
                "loading" => ("核对中", SKY),
                "apiMissing" => ("缺少接口", AMBER),
                "launcherUnsupported" | "apiUnsupported" => ("需更新", AMBER),
                "listTimeout" | "listFailed" | "badList" => ("读取失败", AMBER),
                "busy" | "invalid" | "retrying" => ("通道异常", AMBER),
                _ if connected && i == 1 => (
                    count.as_str(),
                    if desk["zcodeWritable"] == 0 {
                        AMBER
                    } else {
                        MINT
                    },
                ),
                _ if connected => ("已连接", MINT),
                _ if i == 0 && installed => ("等待连接", AMBER),
                _ => ("未连接", FAINT),
            };
            f.text(Area(x + 20, top, 148, 31), name, 14, WHITE);
            f.fill(Area(x + 176, top + 13, 6, 6), 3, color);
            f.text(Area(x + 189, top, 85, 31), label, 12, color);
            if self.demo() {
                f.center(Area(x + 361, top, 104, 31), button, 13, FAINT);
            } else {
                f.button(
                    Area(x + 361, top, 104, 31),
                    button,
                    if installed && i == 0 { FAINT } else { MINT },
                    TILE,
                    Cmd::Setup(action),
                );
            }
        }
        if installed && !self.demo() && desk["agyConnected"] != true {
            f.button(
                Area(x + 270, y + 307, 83, 31),
                "重新绑定",
                SKY,
                TILE,
                Cmd::Setup("installAgy"),
            );
        }
        if !self.demo() && !s(desk, "zcodePath").is_empty() {
            f.center(
                Area(x + 270, y + 351, 83, 31),
                if self.feedback == Some(Feedback::Path) {
                    "已复制 ✓"
                } else {
                    "复制路径"
                },
                12,
                SKY,
            );
            f.hit(Area(x + 270, y + 351, 83, 31), Cmd::CopyPath);
        }
        for (i, key) in ["agyHint", "zcodeHint"].into_iter().enumerate() {
            let line = Area(x + 20, y + 394 + i as i32 * 20, W - 40, 20);
            f.text(line, s(desk, key), 12, FAINT);
            f.hit(line, Cmd::Notice(s(desk, "diagnosis").into()));
        }
        f.button(
            Area(x + 166, y + 450, 168, 32),
            if self.feedback == Some(Feedback::Diagnostic) {
                "已复制 ✓"
            } else {
                "复制连接诊断"
            },
            SKY,
            TILE,
            Cmd::CopyDiagnostic,
        );
        rule(f, x, y + 442);
        f.button(
            Area(x + 19, y + 450, 122, 32),
            "最小化到托盘",
            WHITE,
            TILE,
            Cmd::Hide,
        );
        f.button(
            Area(x + 361, y + 450, 104, 32),
            "退出程序",
            RED,
            TILE,
            Cmd::Quit,
        );
    }

    fn appearance(&self, f: &mut Frame, x: i32, y: i32) {
        let pet = &self.snapshot["pet"];
        let pose = u8::try_from(n(pet, "pose"))
            .ok()
            .filter(|&p| p < agenthub::pet::POSE_COUNT)
            .unwrap_or(0);
        let label = match pose {
            1 => "工作中",
            2 => "两项任务并行",
            3 => "多项任务并行",
            4 => "待回复",
            5 => "已完成",
            6 => "休眠中",
            7 => "待审批",
            _ => "待机",
        };
        f.fill(Area(x + 20, y + 64, W - 40, 118), 18, TILE);
        f.sprite(Area(x + 36, y + 75, 96, 96), pose, 0);
        f.text(
            Area(x + 150, y + 77, 297, 26),
            format!("{}  ·  {}", s(pet, "name"), label),
            -16,
            WHITE,
        );
        f.text(
            Area(x + 150, y + 104, 297, 23),
            "拖动可移位，点击可查看待办。",
            13,
            FAINT,
        );
        f.button(
            Area(x + 150, y + 136, 117, 30),
            if self.pet_on {
                "隐藏桌宠"
            } else {
                "显示桌宠"
            },
            MINT,
            BTN,
            Cmd::Pet,
        );

        f.text(Area(x + 20, y + 201, 70, 32), "主题", -14, WHITE);
        f.fill(Area(x + 108, y + 200, 358, 34), 17, TILE);
        for (i, (name, title)) in [
            ("classic", "经典"),
            ("ocean", "海洋"),
            ("berry", "莓果"),
            ("custom", "自定义"),
        ]
        .into_iter()
        .enumerate()
        {
            let a = Area(x + 110 + 89 * i as i32, y + 202, 87, 30);
            let active = s(pet, "theme") == name;
            if active {
                f.fill(a, 15, BTN);
            }
            f.center(a, title, 13, if active { MINT } else { FAINT });
            f.hit(
                a,
                if name == "custom" && pet["hasCustom"] != true {
                    Cmd::ImportSkin
                } else {
                    Cmd::PetTheme(name)
                },
            );
        }
        let hint = if pet["hasCustom"] == true {
            "导入新文件将替换已有的自定义主题。"
        } else {
            "从本机导入 JSON 主题文件。"
        };
        f.text(Area(x + 20, y + 246, 302, 32), hint, 13, FAINT);
        f.button(
            Area(x + 336, y + 246, 128, 32),
            "导入主题…",
            SKY,
            TILE,
            Cmd::ImportSkin,
        );
        rule(f, x, y + 294);
        f.text(Area(x + 20, y + 311, 70, 32), "动效", -14, WHITE);
        f.fill(Area(x + 108, y + 310, 358, 34), 17, TILE);
        for (i, (mode, title)) in [("auto", "自动"), ("eco", "低功耗"), ("reduced", "减少动态")]
            .into_iter()
            .enumerate()
        {
            let a = Area(x + 110 + 118 * i as i32, y + 312, 116, 30);
            let active = s(pet, "mode") == mode;
            if active {
                f.fill(a, 15, BTN);
            }
            f.center(a, title, 13, if active { MINT } else { FAINT });
            f.hit(a, Cmd::PetMode(mode));
        }
        f.button(
            Area(x + 20, y + 399, 290, 32),
            "界面主题、刘海呼吸与窗口延时  ›",
            MINT,
            TILE,
            Cmd::Display,
        );
        let hint = match s(pet, "mode") {
            _ if self.motion.system_reduced => "Windows 已关闭动画，桌宠与悬浮窗保持静止。",
            "reduced" => "关闭动画，仍会显示任务状态和待办角标。",
            _ if self.motion.system_eco => "Windows 已启用节电，仅保留简短的提醒和完成动作。",
            "eco" => "仅保留简短的提醒和完成动作，悬浮窗直接展开或收起。",
            _ => "工作、待办和完成提示期间循环动作。空闲 45 秒后休眠。",
        };
        f.text(Area(x + 20, y + 352, W - 40, 25), hint, 13, FAINT);
        f.button(
            Area(x + 336, y + 399, 128, 32),
            "恢复默认",
            WHITE,
            TILE,
            Cmd::ResetSkin,
        );
    }

    fn start(&self, f: &mut Frame, x: i32, y: i32, agent: &'static str) {
        let info = provider(&self.snapshot, agent);
        let hint = provider_hint(info, self.watching());
        let linked = matches!(self.page, Page::Project(..));
        let context = matches!(self.page, Page::Project(_, _, _, true));
        let extra = if context { 90 } else { 0 };
        {
            f.fill(Area(x + 17, y + 61, W - 34, 34), 17, TILE);
            for (i, item) in AGENTS.into_iter().enumerate() {
                let selected = agent == item;
                let a = Area(x + 19 + i as i32 * 112, y + 63, 110, 30);
                if selected {
                    f.fill(a, 15, BTN);
                }
                let color = if selected {
                    MINT
                } else if provider(&self.snapshot, item)["canStart"] == true {
                    WHITE
                } else {
                    FAINT
                };
                f.center(a, item, 13, color);
                f.hit(a, Cmd::StartWith(item));
            }
        }
        if info["canStart"] == true {
            f.text(Area(x + 20, y + 104, 249, 28), "项目目录", -13, WHITE);
            {
                f.center(Area(x + 354, y + 102, 114, 30), "选择文件夹…", 13, MINT);
                f.hit(Area(x + 354, y + 102, 114, 30), Cmd::Browse);
            }
            let path = if self.selected_cwd().is_empty() {
                "请选择可信的项目目录"
            } else {
                self.selected_cwd()
            };
            f.fill(Area(x + 17, y + 136, W - 34, 54), 12, TILE);
            f.detail = Some((Area(x + 28, y + 145, W - 56, 38), path.to_owned()));
            f.fill(Area(x + 17, y + 202, W - 34, 136 + extra), 15, DIVIDER);
            f.fill(Area(x + 18, y + 203, W - 36, 134 + extra), 14, INPUT);
            f.text(
                Area(x + 30, y + 208, W - 60, 21),
                if context {
                    format!("发给 {agent} 的历史节选与草稿 · 请先核对并编辑")
                } else if linked {
                    format!("新会话 · 以下消息将发送给 {agent}，不含原对话")
                } else {
                    format!("发给 {agent} 的任务")
                },
                12,
                FAINT,
            );
            f.input = Some(Area(x + 29, y + 235, W - 58, 52 + extra));
            f.text(
                Area(x + 30, y + 295 + extra, 282, 32),
                if context {
                    "只会发送编辑框中的内容，使用所选账号额度。"
                } else {
                    "使用已登录的 CLI，发送可能消耗额度。"
                },
                12,
                FAINT,
            );
            send_button(
                f,
                x + 329,
                y + 295 + extra,
                "创建并发送",
                Cmd::Send(self.page.clone()),
            );
        } else {
            f.text(
                Area(x + 22, y + 122, W - 44, 26),
                format!("{agent} 暂不可用"),
                -16,
                WHITE,
            );
            f.fill(Area(x + 17, y + 159, W - 34, 100), 12, TILE);
            f.detail = Some((
                Area(x + 30, y + 172, W - 60, 75),
                format!("{}\r\n\r\n{}", hint, s(info, "usageError")),
            ));
            f.text(
                Area(x + 21, y + 266, W - 44, 22),
                "安装并登录客户端后，请点击上方「刷新全部」。",
                13,
                FAINT,
            );
            f.button(
                Area(x + 18, y + 302, 145, 34),
                "查看用量与接入",
                MINT,
                TILE,
                Cmd::Usage,
            );
            if !self.watching() {
                f.button(
                    Area(x + 332, y + 302, 132, 34),
                    "开启本机观察",
                    WHITE,
                    TILE,
                    Cmd::Watch,
                );
            }
        }
    }

    fn footer(&self, f: &mut Frame, x: i32, y: i32, count: usize) {
        rule(f, x, y);
        tool(
            f,
            x + 10,
            y + 6,
            "gear",
            if matches!(
                self.page,
                Page::Settings | Page::Appearance | Page::Notifications | Page::Display
            ) {
                MINT
            } else {
                FAINT
            },
            Cmd::Settings,
        );
        if let Some(name) = self.preview {
            let now = std::time::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_secs();
            self.preview_quota(f, x + 37, y, name, now);
            tool(f, x + 437, y + 6, "stats", FAINT, Cmd::Usage);
            return;
        }
        let paged = self.page == Page::Tasks && count > 4;
        let msg = if self.error.is_empty() {
            s(&self.snapshot, "notice")
        } else {
            &self.error
        };
        let span = if paged { 235 } else { 333 };
        if let Some(name) = self
            .scope
            .filter(|_| self.page == Page::Tasks && self.error.is_empty())
        {
            f.button(
                Area(x + 52, y + 6, span, 32),
                format!("{name}   ×  全部智能体"),
                MINT,
                TILE,
                Cmd::AllAgents,
            );
        } else if !msg.is_empty() {
            let color = if !self.error.is_empty() {
                RED
            } else if self.demo() {
                AMBER
            } else {
                FAINT
            };
            let a = Area(x + 53, y + 7, span, 30);
            f.text(a, msg, 12, color);
            f.hit(a, Cmd::Notice(msg.into()));
        } else if !self.watching() && !self.demo() && matches!(self.page, Page::Tasks | Page::Usage)
        {
            f.text(Area(x + 54, y + 6, 170, 32), "开启本机观察", 13, MINT);
            f.hit(Area(x + 50, y + 6, 104, 32), Cmd::Watch);
        } else if let Page::Detail(k) = &self.page {
            if let Some(t) = resolve(&self.snapshot, k) {
                let failure = matches!(s(t, "nativeOpen"), "rejected" | "unknown");
                let note = s(t, "nativeHint");
                if failure && !note.is_empty() {
                    let area = Area(x + 53, y + 7, span, 30);
                    f.text(area, note, 12, AMBER);
                    f.hit(area, Cmd::Notice(note.into()));
                } else if matches!(s(t, "status"), "stale" | "done" | "error")
                    && t["delivery"] != "pending"
                    && (!can_draft(t) || local_composer(t))
                    && !matches!(s(t, "relay"), "sending" | "queued" | "agyChecking")
                {
                    f.text(Area(x + 53, y + 7, 130, 30), "从列表移除", 12, FAINT);
                    f.hit(Area(x + 49, y + 7, 98, 30), Cmd::Dismiss(k.clone()));
                } else if n(t, "tokens") > 0 {
                    f.text(
                        Area(x + 53, y + 7, span, 30),
                        format!("{} tokens", token_text(n(t, "tokens"))),
                        12,
                        FAINT,
                    );
                }
            }
        } else {
            let info = match self.page {
                Page::Tasks => "本机观察已开启",
                Page::Usage => "显示剩余额度，点击每一行查看来源与重置时间。",
                Page::Settings => "Ctrl + U  查看用量     Ctrl + N  新建会话",
                Page::Appearance if self.demo() => "演示仅供预览，退出后恢复原有外观。",
                Page::Appearance => "恢复默认会保留已导入的主题。",
                Page::Notifications => "未读角标仅保留到关闭应用。",
                Page::Connections => "问答与审批仅响应你明确提交的请求。",
                _ => "Ctrl + Enter  发送",
            };
            f.text(Area(x + 53, y + 7, span, 30), info, 12, FAINT);
        }
        if paged {
            f.center(
                Area(x + 338, y + 6, 58, 32),
                format!(
                    "{}–{}",
                    self.scroll.first() + 1,
                    (self.scroll.first() + scroll::VISIBLE).min(count)
                ),
                12,
                FAINT,
            );
            f.center(Area(x + 305, y + 6, 32, 32), "↑", 21, WHITE);
            f.hit(Area(x + 305, y + 6, 32, 32), Cmd::Scroll(false));
            f.center(Area(x + 395, y + 6, 32, 32), "↓", 21, WHITE);
            f.hit(Area(x + 395, y + 6, 32, 32), Cmd::Scroll(true));
        }
        if self.page == Page::Usage {
            tool(f, x + 441, y + 6, "back", WHITE, Cmd::AllAgents);
        } else {
            if !paged {
                f.text(Area(x + 386, y + 6, 54, 32), "用量", 12, FAINT);
                f.hit(Area(x + 382, y + 6, 55, 32), Cmd::Usage);
            }
            tool(f, x + 437, y + 6, "stats", FAINT, Cmd::Usage);
        }
    }

    fn local_composer_form(&self, f: &mut Frame, x: i32, y: i32, k: &Target, t: &Value) {
        let verified = can_edit(t);
        let zcode = t["agent"] == "ZCode";
        let error = if matches!(s(t, "delivery"), "rejected" | "unknown") {
            s(t, "deliveryHint")
        } else {
            s(t, "verifyError")
        };
        let hint = if !error.is_empty() {
            error
        } else if (zcode || t["agyOrigin"] == "app") && !s(t, "replyHint").is_empty() {
            s(t, "replyHint")
        } else if zcode {
            "尚未收到 ZCode 原会话连接，请查看连接诊断。"
        } else if t["agyOrigin"] == "app" && !self.demo() {
            "暂未连接 Antigravity App。打开设置，启用扩展后重启 App。"
        } else if matches!(s(t, "agyOrigin"), "app" | "ide")
            && !self.demo()
            && provider(&self.snapshot, "Antigravity")["canStart"] != true
        {
            "此会话需在原窗口发送。请复制草稿到原窗口。"
        } else if !s(t, "replyHint").is_empty() {
            s(t, "replyHint")
        } else {
            "未连接原会话。草稿已保留，可复制到原窗口。"
        };
        f.fill(
            Area(x + 17, y, W - 34, 126),
            16,
            if verified { 0x285545 } else { 0x34363b },
        );
        f.fill(Area(x + 18, y + 1, W - 36, 124), 15, INPUT);
        let mut rest = hint;
        for i in 0..2 {
            let mut units = 0;
            let end = if i == 0 {
                rest.char_indices()
                    .find_map(|(idx, c)| {
                        units += if c.is_ascii() { 1 } else { 2 };
                        (units > 63 || c == '\n').then_some(idx)
                    })
                    .unwrap_or(rest.len())
            } else {
                rest.len()
            };
            f.text(
                Area(x + 29, y + 5 + i * 17, W - 58, 18),
                &rest[..end],
                12,
                if error.is_empty() { FAINT } else { AMBER },
            );
            rest = rest[end..].trim_start();
            if rest.is_empty() {
                break;
            }
        }
        f.input = Some(Area(x + 29, y + 44, W - 58, 37));
        let row = y + 86;
        f.button(
            Area(x + 25, row, 92, 31),
            if self.feedback == Some(Feedback::Draft) {
                "已复制 ✓"
            } else {
                "复制草稿"
            },
            if self.feedback == Some(Feedback::Draft) {
                MINT
            } else {
                WHITE
            },
            BTN,
            Cmd::CopyDraft(k.clone()),
        );
        if zcode || (t["agyOrigin"] == "app" && t["relay"] == "agyUnsupported") {
            if !self.demo() {
                let desk = &self.snapshot["desktop"];
                if zcode && desk["zcodeConnected"] == true {
                    f.button(
                        Area(x + 140, row, 133, 32),
                        if self.feedback == Some(Feedback::Checking) {
                            "核对中…"
                        } else {
                            "重新核对"
                        },
                        SKY,
                        BTN,
                        Cmd::Recheck(k.clone()),
                    );
                } else {
                    f.button(
                        Area(x + 140, row, 133, 32),
                        "连接诊断",
                        SKY,
                        BTN,
                        Cmd::Notice(s(desk, "diagnosis").into()),
                    );
                }
                f.button(
                    Area(x + 326, row, 128, 32),
                    "设置接入",
                    BASE,
                    MINT,
                    Cmd::Settings,
                );
            }
            return;
        }
        if t["relay"] == "agyChecking" {
            f.center(Area(x + 322, row, 130, 31), "正在连接…", 13, FAINT);
            return;
        }
        if t["relay"] == "agyCheck" {
            f.button(
                Area(x + 326, row, 128, 32),
                "连接原会话",
                BASE,
                MINT,
                Cmd::Verify(k.clone()),
            );
        } else if verified {
            send_button(f, x + 326, row, "继续原会话", Cmd::Send(self.page.clone()));
        }
    }

    fn detail(&self, f: &mut Frame, x: i32, y: i32, ph: i32, key: &Target) {
        let Some(t) = resolve(&self.snapshot, key) else {
            f.text(
                Area(x + 20, y + 66, W - 40, 28),
                "此请求已更新或结束。请返回查看最新任务。",
                14,
                AMBER,
            );
            if self.drafts.contains_key(&self.page) || self.bound.as_ref() == Some(&self.page) {
                f.text(
                    Area(x + 20, y + 102, W - 40, 24),
                    "草稿未发送，可在这里复制。",
                    12,
                    FAINT,
                );
                f.fill(Area(x + 17, y + 133, W - 34, 80), 12, INPUT);
                f.input = Some(Area(x + 28, y + 146, W - 56, 54));
            }
            return;
        };
        let (label, color, _) = status(t);
        let relay = s(t, "relay");
        let editable = can_draft(t);
        let verified = t["verified"] == true;
        let meta = y + HEAD;
        let agent = s(t, "agent");
        let id = short_id(t);
        f.logo(Area(x + 18, meta + 9, 22, 22), agent, true);
        f.text(Area(x + 49, meta + 6, 93, 28), agent, -13, WHITE);
        f.fill(Area(x + 151, meta + 17, 7, 7), 4, color);
        f.text(Area(x + 164, meta + 6, 56, 28), label, 12, color);
        let has_chat = !history(t).is_empty();
        if pending(t) && has_chat {
            f.text(
                Area(x + 232, meta + 6, 120, 28),
                if self.reading {
                    "返回当前请求  ›"
                } else {
                    "历史消息  ›"
                },
                12,
                SKY,
            );
            f.hit(
                Area(x + 224, meta + 6, 123, 28),
                Cmd::HistoryView(key.clone()),
            );
        } else if desktop_target(t) {
            f.glyph(Area(x + 229, meta + 11, 18, 18), "check", MINT);
            f.text(Area(x + 250, meta + 6, 106, 28), "原会话已连接", 12, MINT);
        } else if verified {
            f.glyph(Area(x + 229, meta + 11, 18, 18), "check", MINT);
            f.text(Area(x + 250, meta + 6, 90, 28), "已核对", 12, MINT);
        } else if external_agy(t) {
            let origin = match s(t, "agyOrigin") {
                "app" => "桌面应用",
                "ide" => "IDE",
                "cli" => "CLI",
                _ => "本机日志",
            };
            f.text(Area(x + 233, meta + 6, 122, 28), origin, 12, FAINT);
        }
        f.center(
            Area(x + 363, meta + 6, 105, 28),
            format!("{id}  ›"),
            12,
            FAINT,
        );
        let full = s(t, "sessionId");
        let path = s(t, "cwd");
        let origin = if full.is_empty() {
            s(t, "sourceId")
        } else {
            full
        };
        let info = format!(
            "{agent}  ·  {}\r\n{}\r\n{path}\r\n\r\n会话  {}\r\n\r\n{}",
            s(t, "project"),
            headline(t),
            if origin.is_empty() {
                s(t, "id")
            } else {
                origin
            },
            s(t, "summary")
        );
        f.hit(Area(x + 358, meta + 4, 112, 32), Cmd::Notice(info));
        let top = meta + 42;
        let foot = y + ph - FOOT;
        let form = foot - form_height(t);
        if has_chat && (self.reading || !pending(t)) {
            let end = if pending(t) { foot - 60 } else { form };
            f.fill(Area(x + 17, top, W - 34, end - top - 12), 14, TILE);
            let count = history(t).len();
            let earlier = history_request(t, true).is_some();
            let label = if t["historyLoading"] == true {
                "读取中…".into()
            } else if earlier {
                "↑  加载更早".into()
            } else if count >= 256 {
                "最近 256 条".into()
            } else {
                format!("{count} 条消息")
            };
            let note = s(t, "historyHint");
            let info = if !note.is_empty() && !earlier {
                format!("{count} 条  ⓘ")
            } else {
                label
            };
            f.text(
                Area(x + 29, top + 3, 90, 29),
                info,
                12,
                if earlier || !note.is_empty() {
                    SKY
                } else {
                    FAINT
                },
            );
            if earlier {
                f.hit(Area(x + 23, top + 3, 91, 29), Cmd::LoadEarlier(key.clone()));
            } else if !note.is_empty() {
                f.hit(Area(x + 23, top + 3, 91, 29), Cmd::Notice(note.into()));
            }
            f.fill(Area(x + 114, top + 5, 106, 25), 12, BASE);
            for (i, label) in ["预览", "原文"].into_iter().enumerate() {
                let raw = i == 1;
                let box_area = Area(x + 116 + i as i32 * 51, top + 7, 51, 21);
                let active = self.chat.source == raw;
                if active {
                    f.fill(box_area, 10, BTN);
                }
                f.center(box_area, label, 12, if active { MINT } else { FAINT });
                f.hit(
                    Area(box_area.0, top + 3, 51, 29),
                    Cmd::Markdown(key.clone(), raw),
                );
            }
            if latest_reply(t).is_some() {
                for (i, (label, ack)) in [
                    ("复制回复", Feedback::Markdown),
                    ("存为 .md", Feedback::Saved),
                ]
                .into_iter()
                .enumerate()
                {
                    let a = Area(x + 226 + i as i32 * 76, top + 3, 76, 29);
                    let ok = self.feedback.as_ref() == Some(&ack);
                    f.center(
                        a,
                        if ok {
                            if i == 0 {
                                "已复制 ✓"
                            } else {
                                "已保存 ✓"
                            }
                        } else {
                            label
                        },
                        12,
                        if ok { MINT } else { SKY },
                    );
                    f.hit(a, Cmd::Export(key.clone(), i == 1));
                }
            }
            f.center(Area(x + 381, top + 3, 78, 29), "最新  ↓", 12, SKY);
            f.hit(Area(x + 381, top + 3, 78, 29), Cmd::Latest(key.clone()));
            f.fill(Area(x + 29, top + 34, W - 58, 1), 0, DIVIDER);
            f.chat = Some(Area(x + 30, top + 45, W - 60, end - top - 64));
            if pending(t) {
                f.text(
                    Area(x + 18, foot - 52, 295, 36),
                    "正在查看历史，返回当前请求后才能处理。",
                    12,
                    FAINT,
                );
                f.button(
                    Area(x + 326, foot - 52, 137, 34),
                    "返回当前请求",
                    BASE,
                    MINT,
                    Cmd::HistoryView(key.clone()),
                );
                return;
            }
        } else {
            let body = disclosure(t);
            let body_h = expanded_text_height(&body);
            f.fill(Area(x + 17, top, W - 34, body_h + 18), 14, TILE);
            f.detail = Some((Area(x + 30, top + 10, W - 60, body_h), body));
        }
        if t["delivery"] == "pending" {
            f.text(
                Area(x + 20, form + 8, W - 40, 34),
                if !s(t, "deliveryHint").is_empty() {
                    s(t, "deliveryHint")
                } else {
                    "正在等待原客户端确认，请勿重复发送…"
                },
                13,
                SKY,
            );
            return;
        }
        if t["nativePending"] == true && pending(t) {
            let active = native_link(t).filter(|_| !self.demo());
            let waiting = t["nativeOpen"] == "pending";
            let area = Area(
                x + 20,
                form + 9,
                if active.is_some() || waiting {
                    291
                } else {
                    W - 40
                },
                34,
            );
            let hint = s(t, "replyHint");
            let hint = if hint.is_empty() {
                "请在原窗口处理本次请求。"
            } else {
                hint
            };
            f.text(area, hint, 12, AMBER);
            f.hit(area, Cmd::Notice(hint.into()));
            let open = Area(x + 322, form + 8, 143, 36);
            if let Some(link) = active {
                f.button(open, "回到原会话 ↗", BASE, MINT, Cmd::Jump(link));
            } else if waiting {
                f.center(open, "正在打开…", 13, FAINT);
            }
            return;
        }
        if local_composer(t) {
            self.local_composer_form(f, x, form, key, t);
            return;
        }
        if cancel_queue(t).is_some() {
            f.text(
                Area(x + 20, form + 8, 296, 34),
                "本轮结束后发送，排队 30 分钟后过期。",
                12,
                AMBER,
            );
            f.button(
                Area(x + 346, form + 9, 121, 34),
                "取消排队",
                AMBER,
                TILE,
                Cmd::CancelQueue(key.clone()),
            );
            return;
        }
        let hint = if !s(t, "deliveryHint").is_empty() {
            s(t, "deliveryHint")
        } else if !s(t, "replyHint").is_empty() {
            s(t, "replyHint")
        } else if !s(t, "verifyError").is_empty() {
            s(t, "verifyError")
        } else if editable {
            "输入消息，Ctrl + Enter 发送"
        } else if pending(t) {
            "暂无法核对完整请求，请到原客户端处理。"
        } else {
            "此会话暂未连接，无法直接回复。"
        };
        let hint_color = if !s(t, "verifyError").is_empty()
            || matches!(s(t, "delivery"), "unknown" | "rejected")
        {
            AMBER
        } else if relay == "delivered" || t["delivery"] == "accepted" {
            MINT
        } else {
            FAINT
        };
        if editable {
            f.fill(
                Area(x + 17, form, W - 34, 108),
                16,
                if verified { 0x285545 } else { 0x34363b },
            );
            f.fill(Area(x + 18, form + 1, W - 36, 106), 15, INPUT);
            let note_area = Area(x + 29, form + 4, W - 58, 22);
            f.text(note_area, hint, 12, hint_color);
            if !s(t, "deliveryHint").is_empty() {
                f.hit(note_area, Cmd::Notice(hint.into()));
            }

            f.input = Some(Area(x + 29, form + 31, W - 58, 34));
            let button_y = form + 68;
            if verify_command(t).is_some() && matches!(relay, "resume" | "queue") {
                f.text(Area(x + 30, button_y, 175, 31), "连接原会话  ›", 12, SKY);
                f.hit(Area(x + 27, button_y, 110, 31), Cmd::Verify(key.clone()));
            } else {
                f.text(
                    Area(x + 30, button_y, 256, 31),
                    "Ctrl + Enter 发送    ·    Enter 换行",
                    12,
                    SUBTLE,
                );
            }
            if relay == "verifying" {
                f.center(Area(x + 326, button_y, 128, 32), "连接中…", 13, FAINT);
            } else if relay == "verify" {
                f.button(
                    Area(x + 326, button_y, 128, 32),
                    "连接原会话",
                    BASE,
                    MINT,
                    Cmd::Verify(key.clone()),
                );
            } else {
                let title = match relay {
                    "enqueue" | "desktop" => "发到原会话",
                    "resume" => "继续原会话",
                    "queue" => "排队回复",
                    "steer" => "追加指令",
                    _ if t["status"] == "done" => "发送下一条",
                    _ => "提交回答",
                };
                send_button(f, x + 326, button_y, title, Cmd::Send(self.page.clone()));
            }
        } else {
            f.text(Area(x + 20, form + 8, W - 40, 34), hint, 12, hint_color);
        }
    }
}
fn form_height(t: &Value) -> i32 {
    if t["delivery"] == "pending" {
        60
    } else if local_composer(t) {
        138
    } else if can_draft(t) {
        120
    } else {
        60
    }
}
fn send_button(f: &mut Frame, x: i32, y: i32, label: &str, cmd: Cmd) {
    f.fill(Area(x, y, 128, 32), 16, MINT);
    f.glyph(Area(x + 13, y + 7, 18, 18), "send", BASE);
    f.center(Area(x + 30, y, 88, 32), label, -13, BASE);
    f.hit(Area(x, y, 128, 32), cmd);
}
fn short_id(t: &Value) -> String {
    let id = [s(t, "sessionId"), s(t, "sourceId"), s(t, "id")]
        .into_iter()
        .find(|v| !v.is_empty())
        .unwrap_or("");
    format!(
        "#{}",
        id.chars()
            .skip(id.chars().count().saturating_sub(8))
            .collect::<String>()
    )
}

impl App {
    pub(super) fn preferences_frame(&self,d:i32)->Frame {
        let mut f=Frame::with_size(d,664,562,Area(16,14,132,36),Some(Area(168,4,484,554)));
        let tab=self.prefs.tab;
        f.text(Area(27,14,120,36),"AgentHub",-17,WHITE);
        let names=["透明度与呼吸","外观与交互","通知与声音","桌面宠物","通用设置","问答接入"];
        for (i,label) in names.iter().enumerate() {
            f.button(Area(12,68+46*i as i32,144,38),*label,WHITE,if tab==i{0x1466ce}else{TILE},Cmd::Preference("section",i));
        }
        f.text(Area(188,13,430,34),names[tab],-18,WHITE);
        match tab {
            1=>self.display_preferences(&mut f,168,4),
            2=>self.notification_settings(&mut f,168,4),
            3=>self.appearance(&mut f,168,4),
            4=>self.settings(&mut f,168,4),
            5=>self.connections(&mut f,168,4),
            _=>{
                for (i,label) in ["悬浮条不透明度","弹窗不透明度","外圈呼吸强度","呼吸周期"].iter().enumerate(){
                    let y=66+i as i32*108;
                    f.fill(Area(184,y,452,96),12,TILE);
                    f.text(Area(200,y+6,380,34),*label,-14,WHITE);
                    for j in 0..5 {
                        let title=match i {
                            2=>["关闭","25%","50%","75%","100%"][j],
                            3=>["1.6 秒","2.8 秒","3.6 秒","4.8 秒","6 秒"][j],
                            _=>["40%","55%","70%","85%","100%"][j]
                        };
                        f.button(Area(200+j as i32*85,y+46,80,34),title,WHITE,if self.prefs.values[i]==j as u8{0x1466ce}else{BTN},Cmd::Preference("appearance-local",5*i+j));
                    }
                }
                f.text(Area(195,502,430,34),"在「外观与交互」中选择呼吸条件及光晕大小。",13,FAINT);
            }
        }
        if !self.error.is_empty(){f.text(Area(12,400,142,120),self.error.clone(),12,RED);}
        f
    }
}
