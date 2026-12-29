//! The live island is part of the existing strip. No extra HWND, animation
//! timer, or listener. The core owns queue priority and the completion hold.
use super::*;

use super::CAPSULE_HEIGHT as H;

const SLOT: i32 = 44;
const END: i32 = 10;
const LABEL_FONT: i32 = -12;

pub(super) struct Slot<'a> {
    item: StripItem<'a>,
    pub(super) reading: Option<Reading>,
    badge: (usize, bool),
    label: String,
    span: i32,
}

pub(super) struct Slots<'a> {
    pub(super) items: Vec<Slot<'a>>,
    pub(super) extent: i32,
    gap: i32,
    label_font: i32,
}

impl<'a> Slots<'a> {
    pub(super) fn new(
        app: &App, entries: Vec<StripItem<'a>>, d: i32, now: u64, side: bool, deck: i32,
    ) -> Self {
        let gap = if side { 9 } else { 11 };
        let count = entries.len().max(1) as i32;
        let base = 2 * END + count * SLOT + (count - 1) * gap;
        let mut items = Vec::with_capacity(entries.len());
        for item in entries {
            let badge = if let Some(row) = item.session {
                (usize::from(app.alerts.needs_attention(row)), pending(row))
            } else {
                app.alerts.agent_badge(&app.snapshot, item.name)
            };
            let provider = provider(&app.snapshot, item.name);
            let provider = if provider.is_null() { item.session.unwrap_or(provider) } else { provider };
            let (_, reading) = meter_reading(reading(provider, false, now), reading(provider, true, now));
            let label = if badge.0 == 0 {
                strip_value(&app.snapshot, provider, now)
            } else { String::new() };
            items.push(Slot { item, reading, badge, label, span: 0 });
        }
        // Measure exactly what draw will paint. Reduce all readings together
        // so a missing percent sign can never turn a quota into a count.
        const COMPACT: i32 = -10;
        for label_font in [if side { -11 } else { LABEL_FONT }, COMPACT] {
            let mut extent = base;
            let mut fits = true;
            for slot in items.iter_mut().filter(|s| !s.label.is_empty()) {
                if label_font == COMPACT {
                    if let Some(value) = slot.reading { slot.label = value.compact(); }
                }
                let width = if let Some((period, value)) = slot.label.rsplit_once(' ').filter(|_| !side) {
                    // Keep the billing period above the percentage, as in caption().
                    taskbar::text_width(d, period, 10).max(taskbar::text_width(d, value, -11))
                } else {
                    taskbar::text_width(d, &slot.label, label_font)
                } + 1;
                if side && width > SIDE - 4 {
                    fits = false;
                    break;
                }
                slot.span = if side { 14 } else { 4 + width };
                extent += slot.span;
            }
            if fits && (side || extent <= deck) {
                return Self { items, extent, gap, label_font };
            }
        }
        for slot in &mut items { slot.span = 0; }
        Self { items, extent: base, gap, label_font: LABEL_FONT }
    }

    pub(super) fn draw(self, app: &App, f: &mut Frame, side: bool, idle: bool) {
        let strip = f.strip;
        if self.items.is_empty() {
            let dial = Area(strip.0 + (strip.2 - 40) / 2, strip.1 + (strip.3 - 40) / 2, 40, 40);
            f.slot_ring(dial, "", SlotOptics::idle(None));
            return;
        }
        let mut pos = END + if side { strip.1 } else { strip.0 };
        let now = std::time::Instant::now();
        let animate = app.hud_motion_enabled();
        for slot in self.items {
            let Slot { item, reading, badge: (count, waiting), label, span } = slot;
            let StripItem { name, channel, session } = item;
            let state = if idle { attention::AgentState::Idle } else if let Some(row) = session {
                attention::display_state(row, &app.alerts)
            } else { app.motion.debouncer.state_of(channel) };
            let (phase_s, done_s) = if animate {
                (app.motion.debouncer.phase_secs(channel, now),
                 app.motion.debouncer.done_elapsed_secs(channel, now))
            } else { (0.65, 1.0) };
            let percent = match reading { Some(Reading::Percent(p)) => Some(p), _ => None };
            let ring = if side {
                Area(strip.0 + (strip.2 - 42) / 2, pos + 1, 42, 42)
            } else {
                Area(pos + 1, strip.1 + (strip.3 - 42) / 2, 42, 42)
            };
            f.slot_ring(ring, channel, SlotOptics { state, percent, phase_s, done_s });
            let breath = if animate { breath_scale(state, phase_s) } else { 1.0 };
            let opacity = if state == attention::AgentState::Idle && percent == Some(0) { 115 } else { 255 };
            f.slot_logo_scaled(ring.slot_logo(state), name, channel, true, breath, opacity);
            if animate && state.animates_icon() {
                let (embers, glints) = app.motion.stardust.snapshot_for(channel);
                f.slot_stardust(ring, channel, embers, glints);
            }
            if count > 0 {
                f.inbox_state(ring, count, waiting, state, show_badge(&app.snapshot));
            }
            let color = reading_color(reading);
            let area = if side {
                if span > 0 {
                    f.center(Area(strip.0 + 2, pos + SLOT, SIDE - 4, 14), label, self.label_font, color);
                }
                Area(strip.0 + 4, pos, SIDE - 8, SLOT + span)
            } else {
                if span > 0 {
                    let area = Area(pos + SLOT + 4, strip.1, span - 4, strip.3);
                    if label.contains(' ') { caption(f, area, &label, color); }
                    else { f.center(area, label, self.label_font, color); }
                }
                Area(pos, strip.1 + 3, SLOT + span, strip.3 - 6)
            };
            f.hit(area, session.map_or(Cmd::Meter(name), |row| Cmd::SessionMeter(target(row))));
            pos += SLOT + span + self.gap;
        }
    }
}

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

/// Preserve the billing period when four meters are on screen together.
/// Stacking a label avoids truncating a weekly percentage to a bare number.
pub(super) fn caption(f: &mut Frame, area: Area, label: &str, color: u32) {
    let Area(x, y, w, h) = area;
    let y = y + (h - 38) / 2;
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
        // The 64-point geometry below checks compact mode. smoke_usage covers both modes.
        self.snapshot["notifications"]["showUsage"] = json!(false);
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
                            "slot0", !eco && !reduced && advanced != 0,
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
                    let single = state != "done";
                    if (single && !frame.hits.iter().any(|(_, c)| *c == Cmd::SessionMeter(target(row))))
                        || (single && if matches!(dock, Dock::Left | Dock::Right) {
                            (frame.strip.2, frame.strip.3) != (64, 64)
                        } else { (frame.strip.2, frame.strip.3) != (64, 62) })
                        || frame.lead_tint.is_some()
                        || frame.width > max_w
                        || frame.height > MAX_HEIGHT
                        || frame
                            .hits
                            .iter()
                            .filter(|(_, cmd)| matches!(cmd, Cmd::Meter(_) | Cmd::SessionMeter(_)))
                            .count()
                            != if state == "done" {
                                idle_meters(&self.snapshot, &self.alerts, wall_ms() / 1000).unwrap().len()
                            } else { 1 }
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
        if !self.smoke_strip_lengths() {
            return smoke_failure();
        }
        self.snapshot = original;
        self.sync_slots();
        self.dock = old_dock;
        true
    }

    // Use concurrent turns of one provider so an accidental grouping by
    // account cannot pass. Hit-test the centre of each icon at native scale.
    unsafe fn smoke_strip_lengths(&mut self) -> bool {
        self.snapshot["notifications"]["island"] = json!(true);
        self.snapshot["notifications"]["showUsage"] = json!(false);
        self.snapshot["providers"] = json!([]);
        for n in 0i32..=7 {
            self.snapshot["sessions"] = Value::Array((0..n).map(|i| {
                json!({"agent":"Codex", "id":format!("turn-{i}"), "status":"running"})
            }).collect());
            self.sync_slots();
            for dock in [Dock::Top, Dock::Bottom, Dock::Left, Dock::Right, Dock::Free] {
                self.dock = dock;
                let side = matches!(dock, Dock::Left | Dock::Right);
                let step = if side { 53 } else { 55 };
                let length = 64 + step * (n.clamp(1, 6) - 1);
                let size = if side { (64, length) } else { (length, 62) };
                for d in [96, 120, 144, 192] {
                    let frame = self.layout(d);
                    let Area(x, y, w, h) = frame.strip;
                    let work = RECT { left: 0, top: 0, right: px(d, 640), bottom: px(d, 950) };
                    if dock == Dock::Free && n == 3 {
                        let saved = self.position;
                        let short = RECT { bottom: px(d, 680), ..work };
                        for offset in [80, 280, 410, 590] {
                            self.position = POINT { x: px(d, 320), y: px(d, offset) };
                            let (floating, host) = self.anchored_layout(d, short);
                            let grip = floating.strip.scaled(d);
                            if (host.top + grip.top - self.position.y).abs() > 1
                                || (host.left + (grip.left + grip.right) / 2 - self.position.x).abs() > 1 {
                                return smoke_failure();
                            }
                        }
                        self.position = saved;
                    }
                    let live = self.anchored_layout(d, work).0.strip;
                    if (w, h) != size || (live.2, live.3) != size || frame.panel.is_some() {
                        return smoke_failure();
                    }
                    let mut unique = std::collections::HashSet::new();
                    for i in 0..n.clamp(1, 6) {
                        let pos = 32 + i * step;
                        let (cx, cy) = if side { (x + w / 2, y + pos) } else { (x + pos, y + h / 2) };
                        let hit = frame.at(px(d, cx), px(d, cy)).map(|j| &frame.hits[j].1);
                        match hit {
                            Some(Cmd::AllAgents) if n == 0 => {}
                            Some(Cmd::SessionMeter(key)) if n > 0 && unique.insert(&key.id)
                                && resolve(&self.snapshot, key).is_some() => {}
                            _ => return smoke_failure(),
                        }
                    }
                    if d == 144 && matches!(n, 0 | 1 | 3 | 6) && matches!(dock, Dock::Top | Dock::Right) {
                        let edge = if side { "right" } else { "top" };
                        if !frame.smoke_named(self.hwnd, &format!("agenthub-fit-{edge}-{n}.bmp")) {
                            return smoke_failure();
                        }
                    }
                }
            }
        }
        self.snapshot["notifications"]["showUsage"] = json!(true);
        self.snapshot["providers"] = json!([{"agent":"Codex", "quota":68}]);
        self.dock = Dock::Top;
        let top = self.layout(144);
        let narrow = self.compose(144, None, W);
        if self.compose(144, None, 360).strip.2 != 339 { return smoke_failure(); }
        self.dock = Dock::Right;
        let right = self.layout(144);
        if top.strip.2 <= 339 || !(340..=top.strip.2.min(W)).contains(&narrow.strip.2)
            || right.strip.3 != 64 + 53 * 5 + 14 * 6
            || !top.smoke_named(self.hwnd, "agenthub-fit-top-labels.bmp")
            || !right.smoke_named(self.hwnd, "agenthub-fit-right-labels.bmp")
        {
            return smoke_failure();
        }
        self.snapshot["sessions"] = json!([{"agent":"Codex","id":"confirm","status":"approval",
            "nativePending":true}]);
        self.dock = Dock::Top;
        self.sync_slots();
        // A badge replaces the quota label and must release its space.
        self.layout(144).strip.2 == 64
    }
}
