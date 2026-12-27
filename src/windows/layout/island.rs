//! The live island is part of the existing strip. No extra HWND, animation
//! timer, or listener. The core owns queue priority and the completion hold.
use super::*;

// Four labelled meters (76 each), the 114-point island, insets and the inbox
// all fit the normal 484-point panel. Agent and state changes never move a
// meter under a resting pointer. Side docking has its own vertical budget.
pub(super) const LEAD: i32 = 114;
pub(super) const VERTICAL: i32 = 74;

fn style(row: &Value) -> Option<(&'static str, &'static str, u32, u32)> {
    let glyph = match s(row, "status") {
        "question" => "question",
        "approval" => "shield",
        "running" => "pulse",
        "done" => "check",
        _ => return None,
    };
    let palette = attention::row_agent_state(row).palette();
    let ink = RESOLVED | palette.hex;
    Some((palette.label, glyph, ink, status_chip_style(ink).1))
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

pub(super) fn capsule_title(
    live: Option<&Value>, counts: bool, running: usize, wait: usize, detail: bool,
) -> String {
    let Some(row) = live else {
        return if !counts || (wait == 0 && running == 0) {
            "AgentHub".to_owned()
        } else if wait > 0 {
            format!("{wait} 项待处理")
        } else {
            format!("活跃任务 {running} 项")
        };
    };
    let subtitle = if row["status"] == "running" && !detail {
        task_summary(row)
    } else {
        ""
    };
    let title = if !subtitle.is_empty() {
        subtitle
    } else {
        headline(row)
    };
    title.chars().take(192).collect::<String>()
        .split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn capsule_padding(live: Option<&Value>, counts: bool) -> i32 {
    if live.is_none_or(|row| row["status"] == "done") { 60 }
    else if counts && live.and_then(island_progress).is_some() { 104 }
    else { 84 }
}

// The icon, task and trailing status form one pointer target. A running
// task may show measured progress, never an inferred percentage or timer.
pub(super) fn capsule(
    f: &mut Frame, live: Option<&Value>, counts: bool, title: String, wait: usize, detail: bool,
    idle: Option<SlotOptics>,
) {
    let Area(x, y, w, _) = f.strip;
    let width = w - capsule_padding(live, counts);
    let Some(row) = live else {
        let area = Area(x + 14, y + 11, 22, 22);
        if let Some(dial) = idle {
            f.slot_ring(area, "", dial);
        } else {
            let ink = if wait > 0 { AMBER } else { SKY };
            f.glyph(area, "pulse", ink);
        }
        f.text(Area(x + 46, y, width, H), title, -14, WHITE);
        return;
    };
    let agent = s(row, "agent");
    f.lead_tint = Some(accent(agent));
    f.logo(Area(x + 13, y + 10, 24, 24), agent, false);
    let progress = island_progress(row);
    f.text(Area(x + 47, y, width, H - if progress.is_some() { 4 } else { 0 }),
        title, if w <= 176 { 13 } else { 14 }, WHITE);
    let (_, glyph, ink, _) = style(row).unwrap_or(("详情", "right", FAINT, BTN));
    if let Some(p) = progress.filter(|_| counts) {
        f.center(Area(x + w - 54, y, 43, H - 2), format!("{p}%"), -12, SKY);
    } else if row["status"] != "done" {
        f.glyph(Area(x + w - 32, y + 13, 18, 18), glyph, ink);
    }
    if let Some(p) = progress {
        f.fill(Area(x + 47, y + 35, width, 2), 1, BTN);
        if p > 0 { f.fill(Area(x + 47, y + 35, (width * p / 100).max(2), 2), 1, SKY); }
    }
    if !detail {
        f.hit(Area(x + 3, y + 2, w - 6, H - 4), Cmd::Open(target(row)));
    }
}

pub(super) fn draw(f: &mut Frame, row: &Value, counts: bool, side: bool) {
    let Some((title, glyph, ink, _tint)) = style(row) else {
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
    // Minimalist icon slot: no inner circle or square backing plate behind glyph.
    let icon = Area(center - 14, y + 8, 28, 28);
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
        let title_width=if counts && progress.is_some(){37}else{66};
        f.text(Area(x + 43, y + 5, title_width, 18), title, -12, ink);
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
            self.sync_slots();
            if state == "running" {
                self.dock = Dock::Free;
                let policy = (self.motion.system_reduced, self.motion.system_eco, self.prefs.values[7]);
                let valid = [(false, false, 1), (true, false, 1), (false, true, 1),
                    (false, false, 0), (true, false, 2), (true, true, 2)]
                    .into_iter().all(|(reduced, eco, advanced)| {
                        (self.motion.system_reduced, self.motion.system_eco, self.prefs.values[7]) =
                            (reduced, eco, advanced);
                        self.layout(144).smoke_running_icon(
                            s(row, "agent"), !eco && !reduced && advanced != 0,
                        )
                    });
                (self.motion.system_reduced, self.motion.system_eco, self.prefs.values[7]) = policy;
                if !valid {
                    return smoke_failure();
                }
            }
            let open = Cmd::Open(target(row));
            for dock in [Dock::Free, Dock::Top, Dock::Left, Dock::Right, Dock::Bottom] {
                self.dock = dock;
                for d in [96, 120, 144, 192] {
                    let frame = self.layout(d);
                    let hit = |area: Area, expected: &Cmd| {
                        frame
                            .at(px(d, area.0 + area.2 / 2), px(d, area.1 + area.3 / 2))
                            .is_some_and(|idx| &frame.hits[idx].1 == expected)
                    };
                    // Minimalist HUD strip omits the legacy status island pill;
                    // every visible agent gets its own clickable icon slot.
                    let max_w = if frame.form.has_ears() {
                        (W + 2 * EDGE_EAR_PAD).max(W + SIDE)
                    } else {
                        W
                    };
                    let has_inbox = frame.hits.iter().skip(1).any(|(_, cmd)| *cmd == Cmd::AllAgents);
                    if has_inbox != matches!(state, "approval" | "question")
                        || frame.lead_tint.is_some()
                        || frame.width > max_w
                        || frame.height > MAX_HEIGHT
                        || frame
                            .hits
                            .iter()
                            .filter(|(_, cmd)| matches!(cmd, Cmd::Meter(_)))
                            .count()
                            != if state == "done" {
                                idle_meters(&self.snapshot, &self.alerts, wall_ms() / 1000).unwrap().len()
                            } else { AGENTS.len() }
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
                        && ((matches!(state, "approval" | "question") && width.replace(frame.width).is_some_and(|w| w != frame.width))
                            || !frame.smoke_named(self.hwnd, name))
                    {
                        return smoke_failure();
                    }
                }
            }
            self.dock = Dock::Taskbar;
            let bar = self.layout(144);
            let mut mini = Frame::with_size(144, 176, H, Area(0, 0, 176, H), None);
            let title = capsule_title(Some(row), true, 1, 0, false);
            capsule(&mut mini, Some(row), true, title, 0, false, None);
            if mini.hits.iter().any(|(a, _)| a.0 < 0 || a.0 + a.2 > 176)
                || mini.at(px(144, 90), px(144, 22)).is_none()
                || (state == "running" && !mini.smoke_named(self.hwnd, "agenthub-taskbar-mini.bmp")) {
                return smoke_failure();
            }
            let expected = if state == "done" { Cmd::AllAgents } else { open };
            if bar.strip.2 > taskbar::WIDTH || !bar.hits.iter().any(|(_, c)| *c == expected)
                || bar.hits.iter().any(|(_, c)| *c == Cmd::Quiet)
                || (state == "running" && !bar.smoke_named(self.hwnd, "agenthub-taskbar.bmp")) {
                return smoke_failure();
            }
            self.dock = Dock::Free;
            self.snapshot["notifications"]["island"] = json!(false);
            let classic = self.layout(96);
            if classic.lead_tint.is_some()
                || !matches!(classic.hits.get(1), Some((_, Cmd::Meter(_))))
            {
                return smoke_failure();
            }
        }
        self.snapshot["demo"] = json!(false);
        self.snapshot["desktop"] = Value::Null;
        // The right-hand dock must not reserve an inbox slot just because
        // one of the agents is working. Keep the second account's quota ring.
        self.dock = Dock::Right;
        self.snapshot["sessions"] = json!([
            {"agent":"Codex","id":"work","status":"running"},
            {"agent":"Antigravity","id":"other","status":"idle"}
        ]);
        self.snapshot["providers"] = json!([{"agent":"Antigravity","quota":63}]);
        self.sync_slots();
        let right = self.layout(192);
        if !right.smoke_idle_ring(Some(63))
            || right.hits.iter().filter(|(_, c)| matches!(c, Cmd::Meter(_))).count() != 2
            || !right.smoke_named(self.hwnd, "agenthub-island-right.bmp")
        {
            return smoke_failure();
        }
        self.dock = Dock::Free;
        self.snapshot["sessions"] = json!([{"agent":"Codex","id":"read","status":"done"}]);
        self.snapshot["providers"] = json!([{"agent":"Codex","quota":81,"weekly":7}]);
        let measured = self.layout(144);
        if !measured.smoke_idle_ring(Some(7))
            || !measured.smoke_named(self.hwnd, "agenthub-island-quota.bmp")
        {
            return smoke_failure();
        }
        self.snapshot["providers"] = json!([]);
        let unknown = self.layout(144);
        if !unknown.smoke_idle_ring(None)
            || !unknown.smoke_named(self.hwnd, "agenthub-island-unknown.bmp")
        {
            return smoke_failure();
        }
        self.snapshot["sessions"] = json!([]);
        let empty = self.layout(96);
        if !empty.smoke_idle_ring(None)
            || empty.hits.iter().any(|(_, c)| matches!(c, Cmd::Meter(_)))
            || !empty.hits.iter().any(|(_, c)| matches!(c, Cmd::AllAgents))
            || !empty.smoke_named(self.hwnd, "agenthub-island-empty.bmp")
        {
            return smoke_failure();
        }
        self.snapshot = original;
        self.sync_slots();
        self.dock = old_dock;
        true
    }
}
