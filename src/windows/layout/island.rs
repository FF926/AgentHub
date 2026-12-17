//! The live island is part of the existing strip. No extra HWND, animation
//! timer, or listener. The core owns queue priority and the completion hold.
use super::*;

// Four labelled meters (76 each), the 114-point island, insets and the inbox
// all fit the normal 484-point panel. Agent and state changes never move a
// meter under a resting pointer. Side docking has its own vertical budget.
pub(super) const LEAD: i32 = 114;
pub(super) const VERTICAL: i32 = 74;
const DONE: u32 = 0x85e989;

pub(super) fn style(state: &str) -> Option<(&'static str, &'static str, u32, u32)> {
    match state {
        "question" => Some(("待回复", "question", SKY, 0x14263e)),
        "approval" => Some(("待审批", "shield", AMBER, 0x38281c)),
        "running" => Some(("运行中", "pulse", MINT, 0x103329)),
        "done" => Some(("已完成", "check", DONE, 0x18321f)),
        _ => None,
    }
}

pub(super) fn accent(agent: &str) -> u32 {
    match agent {
        "Codex" => 0x65dfc6,
        "Claude Code" | "Claude" => 0xff996f,
        "Antigravity" => 0xb2a0ff,
        "ZCode" => 0x70b5ff,
        _ => 0x9fc9ff,
    }
}

// Both sizes share a single click target, including the padding beside the logo.
pub(super) fn capsule(f: &mut Frame, live: Option<&Value>, counts: bool, running: usize, wait: usize) {
    let Area(x, y, w, _) = f.strip;
    let short = w < taskbar::WIDTH;
    let body = w - 62;
    if let Some(row) = live {
        let agent = s(row, "agent");
        let hue = accent(agent);
        f.lead_tint = Some(hue);
        let (state, ink, _) = status(row);
        f.fill(Area(x + 7, y + 6, 32, 32), 16, mix(BASE, hue, 0.15));
        f.logo(Area(x + 12, y + 11, 22, 22), agent, false);
        let progress = island_progress(row);
        let name = match (short, agent) {
            (true, "Antigravity") => "AGY",
            (true, "Claude Code") => "Claude",
            _ => agent,
        };
        let label = match progress {
            Some(p) if counts && short => format!("{p}%"),
            Some(p) if counts => format!("{state}  {p}%"),
            _ => state.to_owned(),
        };
        let label_w = if short { 44 } else if progress.is_some() && counts { 88 } else { 48 };
        f.text(Area(x + 47, y + 3, body - label_w, 18), name, -13, WHITE);
        f.center(Area(x + w - label_w - 13, y + 3, label_w, 18), label, 12, ink);
        let line = task_summary(row).chars().take(192).collect::<String>()
            .split_whitespace().collect::<Vec<_>>().join(" ");
        f.text(Area(x + 47, y + 20, body, 17),
            if line.is_empty() { headline(row) } else { &line }, 12, FAINT);
        if let Some(p) = progress {
            f.fill(Area(x + 47, y + 38, body, 2), 1, BTN);
            if p > 0 { f.fill(Area(x + 47, y + 38, (body * p / 100).max(2), 2), 1, hue); }
        }
        f.hit(Area(x + 3, y + 2, w - 6, H - 4), Cmd::Open(target(row)));
    } else {
        let ink = if wait > 0 { AMBER } else { SKY };
        f.fill(Area(x + 8, y + 7, 30, 30), 15, mix(BASE, ink, 0.16));
        f.glyph(Area(x + 13, y + 12, 20, 20), "pulse", ink);
        let label = if !counts { "查看会话".to_owned() }
            else if wait > 0 { format!("{wait} 项待处理") }
            else if running > 0 { format!("{running} 项运行中") }
            else { "暂无任务".to_owned() };
        if short {
            f.text(Area(x + 47, y + 3, body, 20), "AgentHub", -13, WHITE);
            f.text(Area(x + 47, y + 21, body, 17), label, 12, FAINT);
        } else {
            f.text(Area(x + 47, y, 98, H), "AgentHub", -15, WHITE);
            f.center(Area(x + 146, y, 101, H), label, 13, FAINT);
            f.glyph(Area(x + w - 30, y + 14, 16, 16), "right", FAINT);
        }
    }
}

pub(super) fn draw(f: &mut Frame, row: &Value, counts: bool, side: bool) {
    let Some((title, glyph, ink, tint)) = style(s(row, "status")) else {
        return;
    };
    f.lead_tint = Some(accent(s(row, "agent")));
    let Area(x, y, ..) = f.strip;
    let agent = s(row, "agent");
    let progress = island_progress(row);
    let center = if side { x + SIDE / 2 } else { x + 24 };
    let chip = if side {
        Area(x + 5, y + 5, SIDE - 10, VERTICAL - 8)
    } else {
        Area(x + 6, y + 4, LEAD - 5, H - 8)
    };
    f.fill(chip, 18, mix(BASE, ink, 0.081));
    let icon = Area(center - 14, y + 8, 28, 28);
    f.fill(icon, 14, tint);
    if let Some(percent) = progress {
        f.ring(icon, percent, ink);
    }
    let r = if progress.is_some() { 8 } else { 10 };
    f.glyph(Area(center - r, y + 22 - r, 2 * r, 2 * r), glyph, ink);
    let hit = if side {
        f.center(Area(x + 3, y + 38, SIDE - 6, 18), title, -12, ink);
        f.center(
            Area(x + 3, y + 55, SIDE - 6, 14),
            match agent {
                "Antigravity" => "AGY",
                "Claude Code" => "Claude",
                _ => agent,
            },
            10,
            FAINT,
        );
        f.fill(Area(x + 12, y + VERTICAL + 2, SIDE - 24, 1), 0, 0x303339);
        Area(x + 3, y + 5, SIDE - 6, VERTICAL - 5)
    } else {
        f.text(Area(x + 43, y + 5, 66, 18), title, -12, ink);
        f.text(Area(x + 43, y + 22, 68, 16), agent, 11, 0xc3c7ce);
        if let Some(percent) = progress.filter(|_| counts) {
            let label = if n(row, "total") <= 99 {
                format!("{}/{}", n(row, "step"), n(row, "total"))
            } else {
                format!("{percent}%")
            };
            f.center(Area(x + 80, y + 6, 30, 17), label, -10, ink);
        }

        Area(x + 4, y + 3, LEAD - 2, H - 6)
    };
    // Never translate a click into an approval, a reply, or a notification.
    f.hit(hit, Cmd::Open(target(row)));
}

/// Preserve the billing period when four meters are on screen together.
/// Stacking a label avoids truncating a weekly percentage to a bare number.
pub(super) fn caption(f: &mut Frame, area: Area, label: &str, color: u32) {
    let Area(x, y, w, _) = area;
    let lines = label.rsplit_once(' ').or_else(|| {
        label
            .split_once('余')
            .map(|(when, value)| (if when.is_empty() { "剩余" } else { when }, value))
    });
    if let Some((when, value)) = lines {
        f.center(Area(x, y + 5, w, 15), when, 10, FAINT);
        f.center(Area(x, y + 19, w, 18), value, -11, color);
    } else {
        let size = if label.len() > 5 {
            -10
        } else if label.len() > 4 {
            -12
        } else {
            -13
        };
        f.center(area, label, size, color);
    }
}

impl App {
    /// Render isolated variants of the four demo sessions. Probe the real
    /// Win32 hit map, including both side docks and fractional scale factors.
    pub(in crate::windows) unsafe fn smoke_island(&mut self) -> bool {
        let original = self.snapshot.clone();
        let old_dock = self.dock;
        let mut width = None;
        for (state, name) in [
            ("question", "agenthub-island.bmp"),
            ("approval", "agenthub-island-approval.bmp"),
            ("running", "agenthub-island-running.bmp"),
            ("done", "agenthub-island-done.bmp"),
        ] {
            let Some(row) = sessions(&original).iter().find(|r| r["status"] == state) else {
                return smoke_failure();
            };
            self.snapshot["sessions"] = json!([row]);
            self.snapshot["pet"] = json!({"id":row["id"],"request":row["request"],"state":state});
            self.snapshot["notifications"]["island"] = json!(true);
            let open = Cmd::Open(target(row));
            for dock in [Dock::Free, Dock::Top, Dock::Left, Dock::Right] {
                self.dock = dock;
                for d in [96, 120, 144, 192] {
                    let frame = self.layout(d);
                    let hit = |area: Area, expected: &Cmd| {
                        frame
                            .at(px(d, area.0 + area.2 / 2), px(d, area.1 + area.3 / 2))
                            .is_some_and(|idx| &frame.hits[idx].1 == expected)
                    };
                    let Some((chip, cmd)) = frame.hits.get(1) else {
                        return smoke_failure();
                    };
                    if frame.lead_tint != Some(accent(s(row, "agent")))
                        || *cmd != open
                        || !hit(*chip, cmd)
                        || frame.width > W
                        || frame.height > MAX_HEIGHT
                        || frame
                            .hits
                            .iter()
                            .filter(|(_, cmd)| matches!(cmd, Cmd::Meter(_)))
                            .count()
                            != AGENTS.len()
                        || frame
                            .hits
                            .iter()
                            .skip(1)
                            .any(|(area, cmd)| !hit(*area, cmd))
                    {
                        return smoke_failure();
                    }
                    if dock == Dock::Free
                        && d == 144
                        && (width.replace(frame.width).is_some_and(|w| w != frame.width)
                            || !frame.smoke_named(self.hwnd, name))
                    {
                        return smoke_failure();
                    }
                }
            }
            self.dock = Dock::Taskbar;
            let bar = self.layout(144);
            let mut mini = Frame::with_size(144, 176, H, Area(0, 0, 176, H), None);
            capsule(&mut mini, Some(row), true, 1, 0);
            if mini.hits.iter().any(|(a, _)| a.0 < 0 || a.0 + a.2 > 176)
                || mini.at(px(144, 90), px(144, 22)).is_none()
                || (state == "running" && !mini.smoke_named(self.hwnd, "agenthub-taskbar-mini.bmp")) {
                return smoke_failure();
            }
            if bar.strip.2 != taskbar::WIDTH || !bar.hits.iter().any(|(_, c)| *c == open)
                || bar.hits.iter().any(|(_, c)| *c == Cmd::Quiet)
                || (state == "running" && !bar.smoke_named(self.hwnd, "agenthub-taskbar.bmp")) {
                return smoke_failure();
            }
            self.dock = Dock::Free;
            self.snapshot["notifications"]["island"] = json!(false);
            let classic = self.layout(96);
            if classic.lead_tint.is_some()
                || classic.width >= width.unwrap_or_default()
                || !matches!(classic.hits.get(1), Some((_, Cmd::Meter(_))))
            {
                return smoke_failure();
            }
        }
        self.snapshot = original;
        self.dock = old_dock;
        true
    }
}
