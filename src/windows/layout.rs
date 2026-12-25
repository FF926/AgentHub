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
        "idle" => ("近期", FAINT, BTN),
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
        (_, Some(Reading::Percent(_))) => WHITE,
        (_, None) => FAINT,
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
        "尚未检测到可启动的客户端。请检查桌面端或命令行接入。"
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
const EDGE_EAR_PAD: i32 = 20;
const SIDE: i32 = 46;
const H: i32 = 38;
const HEAD: i32 = 50;
const SEARCH_HEIGHT: i32 = 42;
const ROW: i32 = TASK_ROW_HEIGHT;
const FOOT: i32 = 44;
const GAP: i32 = 8;
const PANEL_MAX: i32 = 554;
const USAGE_ROW: i32 = 91;
pub(super) const MAX_WIDTH: i32 = W + SIDE + GAP;
pub(super) const MAX_HEIGHT: i32 = H + GAP + PANEL_MAX;
const DIVIDER: u32 = 0x38383b;
const SUBTLE: u32 = 0xababaf;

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
        frame.center(area, "回到原会话 ↗", 12, SKY);
        frame.hit(area, Cmd::Jump(link));
        true
    } else if row["nativeOpen"] == "pending" {
        frame.center(area, "正在打开…", 12, FAINT);
        true
    } else {
        false
    }
}

// Compact previews use the same Markdown parser as the transcript. Keep
// the original request untouched and cap the work for a long streamed reply.
fn list_line(raw: &str) -> String {
    let line = raw.chars().take(320).collect::<String>();
    let doc;
    let text: &str = if line.contains(['*', '`', '#', '~', '[']) || line.contains("__") {
        doc = agenthub::markdown(&line);
        doc["text"].as_str().unwrap_or(&line)
    } else {
        &line
    };
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn list_line_cleans_markdown_without_removing_identifiers() {
    assert_eq!(list_line("组件库 **@example/ui**\n`ui_item`"), "组件库 @example/ui ui_item");
    assert_eq!(list_line("2 * 3 = 6"), "2 * 3 = 6");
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

fn panel_size(app: &App, count: usize) -> i32 {
    match &app.page {
        Page::Tasks => {
            let compact_empty = count == 0 && !filtered(&app.snapshot, 0).is_empty();
            panel_height(count.max(usize::from(compact_empty)))
                + if app.searching_tasks() { SEARCH_HEIGHT } else { 0 }
        }
        Page::Usage => HEAD + USAGE_ROW * (account_agents(&app.snapshot).len().max(1) as i32) + FOOT,
        Page::Settings => 534,
        Page::Appearance => 494,
        Page::Notifications | Page::Display => 554,
        Page::Connections => 506,
        Page::Start(_) => 402,
        Page::Project(_, _, _, true) => 492,
        Page::Project(..) => 402,
        Page::Detail(k) => resolve(&app.snapshot, k).map_or(224, |t| {
            if shows_history(app, t) || (t["historyLoading"] == true && !pending(t)) {
                return 468;
            }
            let body = expanded_text_height(&disclosure(t));
            let note = if app.detail_warning(t).is_some() { 28 } else { 0 };
            DETAIL_HEAD + note + body + 34 + form_height(t, app.draft_lines())
        }),
    }
}

// Keep the card centred independently of the strip. At 150% a 205→206
// change moves the logical strip midpoint by one device pixel. Correct
// the silhouette only, never reposition the list or its native controls.
fn top_host_left(work: RECT, host_width: i32) -> i32 {
    let middle = work.left + (work.right - work.left) / 2;
    clamp(middle - host_width / 2, work.left, work.right - host_width)
}

fn center_strip(frame: &mut Frame, host_width: i32) {
    let r = frame.strip.scaled(frame.dpi);
    frame.strip_dx = host_width / 2 - (r.left + r.right) / 2;
    // A collapsed strip may end at the last pixel of its backing bitmap.
    if frame.strip_dx > 0 && px(frame.dpi, frame.width) < r.right + frame.strip_dx {
        frame.width += (frame.strip_dx * 96 + frame.dpi - 1) / frame.dpi;
    }
}

#[test]
fn top_strip_stays_centred_at_fractional_dpi_across_notifications_and_popup_zoom() {
    for left in [-2560, 0, 1921] {
        for width in [1920, 2561] {
            let work = RECT { left, top: 0, right: left + width, bottom: 1440 };
            for dpi in [96, 120, 144, 192] {
                for zoom in [100, 105, 120, 150] {
                    let d = dpi * zoom / 100;
                    for extent in 53..=W {
                        let strip = Area(W / 2 - extent / 2, 0, extent, H);
                        let mut f = Frame::with_size(d, W, H, strip, None);
                        let host = px(d, W);
                        let x = top_host_left(work, host);
                        center_strip(&mut f, host);
                        let bounds = f.strip_bounds();
                        assert_eq!(x + host / 2, left + width / 2);
                        assert_eq!(x + (bounds.left + bounds.right) / 2, left + width / 2);
                    }
                }
            }
        }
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
        let fused_horiz = (self.dock == Dock::Top && self.option("notch") == 1)
            || self.dock == Dock::Bottom;
        let w = px(
            d,
            if side {
                W + SIDE
            } else if fused_horiz {
                W + 2 * EDGE_EAR_PAD
            } else {
                W
            },
        );
        let h = px(
            d,
            if side {
                PANEL_MAX + 2 * EDGE_EAR_PAD
            } else {
                MAX_HEIGHT
            },
        );
        if let Some(slot) = self.band.slot.filter(|_|self.dock==Dock::Taskbar) {
            let left = clamp(slot.x, r.left, r.right-w);
            let top = slot.y-px(d,MAX_HEIGHT-H);
            let center = (slot.x-left)*96/d + slot.width/2;
            let frame = self.compose(d,Some((center,true)));
            return (frame,RECT{left,top,right:left+w,bottom:top+h});
        }
        // Use the other side of the anchor if a free-floating strip was
        // dragged to the bottom of the work area. Never cover the taskbar.
        let up = self.dock == Dock::Bottom
            || self.dock == Dock::Taskbar
            || (self.dock == Dock::Free
                && self.position.y + h > r.bottom
                && self.position.y + px(d, H) / 2 > (r.top + r.bottom) / 2);
        let top_float_pad = if self.dock == Dock::Top && self.option("notch") == 0 {
            px(d, 12).min((r.bottom - r.top - h).max(0))
        } else {
            0
        };
        let (x, y) = match self.dock {
            Dock::Free => (
                self.position.x - w / 2,
                self.position.y - if up { px(d, MAX_HEIGHT - H) } else { 0 },
            ),
            Dock::Taskbar => (r.left + px(d, 12), r.bottom - h - px(d, 6)),
            Dock::Top => (r.left, r.top + top_float_pad),
            Dock::Bottom => (r.left, r.bottom - h),
            Dock::Left => (r.left, (r.top + r.bottom - h) / 2),
            Dock::Right => (r.right - w, (r.top + r.bottom - h) / 2),
        };
        let x = clamp(x, r.left, r.right - w);
        let y = clamp(y, r.top, r.bottom - h);
        let center = if self.dock == Dock::Free {
            (clamp(self.position.x - x, 0, w) * 96 + d / 2) / d
        } else if fused_horiz {
            EDGE_EAR_PAD + W / 2
        } else {
            W / 2
        };
        let mut frame = self.compose(d, Some((center, up)));
        let x = if matches!(self.dock, Dock::Top | Dock::Bottom) {
            center_strip(&mut frame, w);
            top_host_left(r, w)
        } else { x };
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
        let data = filtered(&self.snapshot, 0);
        let rows = self.task_rows();
        let prompt = prompt::Prompt::new(self);
        let ph = prompt.as_ref().map_or_else(
            || panel_size(self, rows.len()),
            prompt::Prompt::height,
        );
        let wait = data.iter().filter(|t| pending(t)).count();
        let running = data.iter().filter(|t| t["status"] == "running").count();
        let now = std::time::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_secs();
        let active = strip_agents(&self.snapshot, now);
        let capsule = self.dock == Dock::Taskbar;
        let fused_notch = self.dock == Dock::Top && self.option("notch") == 1 && !capsule;
        let fused_bottom = self.dock == Dock::Bottom && !capsule;
        // Never show the legacy "[waveform] 运行中" island pill in the HUD strip;
        // active agents show their state directly via their icon ring, breathing, stardust & badge.
        let live = if capsule { island_row(&self.snapshot) } else { None };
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
        let empty_strip = slots.is_empty() && live.is_none();
        let extent = lead
            + if side {
                12 + slots
                    .iter()
                    .map(|v| if v.1.is_empty() { 34 } else { 50 })
                    .sum::<i32>()
            } else {
                12 + slots.iter().map(|v| 34 + v.3).sum::<i32>()
            };
        let extent = if empty_strip {
            if side { 46 } else { 44 }
        } else {
            extent
        };
        // Keep the taskbar title paired with the conversation being read.
        let selected = match &self.page {
            Page::Detail(k) if capsule && open => resolve(&self.snapshot, k),
            _ => None,
        };
        let target = selected.or(live);
        let counts = show_badge(&self.snapshot);
        let title = capsule.then(|| island::capsule_title(target, counts, running, wait, selected.is_some()));
        let capacity = self.band.slot.map_or(taskbar::WIDTH, |s| s.width);
        let extent = if let Some(label) = &title {
            taskbar::content_width(d, label, if target.is_some() { 14 } else { -14 },
                                   island::capsule_padding(target, counts), capacity)
        } else { extent };
        const TIP: i32 = 347;
        let tooltip = self.preview.filter(|_| !open);
        let card = if open {
            Some((W, ph))
        } else {
            tooltip.map(|_| (TIP, H))
        };
        let (strip, panel, canvas_w, canvas_h) = if side {
            // Fused Left/Right Edge Dock: zero gap between vertical icon rail and expanded deck,
            // with EDGE_EAR_PAD reserved above and below for top/bottom concave ears at screen edge!
            let right = self.dock == Dock::Right;
            let (w, h) = card.unwrap_or_default();
            let pad = EDGE_EAR_PAD;
            let body_h = if anchor.is_some() {
                PANEL_MAX
            } else {
                h.max(extent)
            };
            let total_h = body_h + 2 * pad;
            let cy = total_h / 2;
            let strip_x = match (right, anchor.is_some(), card) {
                (true, true, _) => W,
                (true, false, Some(_)) => w,
                _ => 0,
            };
            let strip = Area(
                strip_x,
                clamp(cy - extent / 2, pad, pad + body_h - extent),
                SIDE,
                extent,
            );
            let panel = card.map(|(w, h)| {
                Area(
                    if right { strip_x - w } else { SIDE },
                    clamp(cy - h / 2, pad, pad + body_h - h),
                    w,
                    h,
                )
            });
            (strip, panel, 0, total_h)
        } else if fused_notch || fused_bottom {
            // Fused Top Notch / Bottom Dock: reserve ear margins on both sides and place panel
            // directly adjacent to strip (GAP = 0) inside ONE seamless edge-fused shell.
            let pad = EDGE_EAR_PAD;
            let body_w = if anchor.is_some() {
                W
            } else {
                card.map_or(extent, |(w, _)| w.max(extent))
            };
            let width = body_w + 2 * pad;
            let center = width / 2;
            if fused_bottom {
                let total_h = if anchor.is_some() {
                    MAX_HEIGHT
                } else {
                    H + card.map_or(0, |(_, h)| h)
                };
                let strip = Area(
                    clamp(center - extent / 2, pad, pad + body_w - extent),
                    total_h - H,
                    extent,
                    H,
                );
                let panel = card.map(|(w, h)| {
                    Area(clamp(center - w / 2, pad, pad + body_w - w), strip.1 - h, w, h)
                });
                (strip, panel, width, total_h)
            } else {
                let strip = Area(
                    clamp(center - extent / 2, pad, pad + body_w - extent),
                    0,
                    extent,
                    H,
                );
                let panel = card.map(|(w, h)| {
                    Area(clamp(center - w / 2, pad, pad + body_w - w), H, w, h)
                });
                (strip, panel, width, 0)
            }
        } else {
            let width = if anchor.is_some() {
                W
            } else {
                card.map_or(extent, |(w, _)| w.max(extent))
            };
            let (center, up) = anchor.unwrap_or((width / 2, false));
            let x = |w| if capsule && self.band.slot.is_none() { 0 } else { clamp(center - w / 2, 0, width - w) };
            // Explorer anchors the child at the start of the available
            // slot. Keep that exact origin when the popup takes its place.
            let start = if capsule && anchor.is_some() { x(capacity) } else { x(extent) };
            let strip = Area(start, if up { MAX_HEIGHT - H } else { 0 }, extent, H);
            let panel =
                card.map(|(w, h)| Area(x(w), if up { strip.1 - GAP - h } else { H + GAP }, w, h));
            (strip, panel, 0, 0)
        };
        // The backing bitmap only needs the painted extent. In particular a
        // folded top strip does not allocate a panel-sized DIB on each tick.
        let width = canvas_w
            .max(strip.0 + strip.2)
            .max(panel.map_or(0, |p| p.0 + p.2));
        let height = canvas_h
            .max(strip.1 + strip.3)
            .max(panel.map_or(0, |p| p.1 + p.3));
        let mut f = Frame::with_size(d, width, height, strip, panel);
        f.notch = fused_notch;
        f.form = match self.dock {
            Dock::Top if f.notch => outline::ShellForm::Notch,
            Dock::Top | Dock::Taskbar => outline::ShellForm::TopFloat,
            Dock::Bottom => outline::ShellForm::Bottom,
            Dock::Left => outline::ShellForm::Left,
            Dock::Right => outline::ShellForm::Right,
            Dock::Free => outline::ShellForm::FreeFloat,
        };
        if let Some(label) = title {
            f.hit(strip, if selected.is_some() { Cmd::Fold } else { Cmd::Toggle });
            island::capsule(&mut f, target, counts, label, wait, selected.is_some());
        } else {
            f.hit(strip, Cmd::Toggle);
            if empty_strip { f.otter(Area(strip.0+(strip.2-28)/2,strip.1+(strip.3-28)/2,28,28)); }
            if let Some(row) = live {
                island::draw(&mut f, row, show_badge(&self.snapshot), side);
            }
            let mut pos = lead + if side { strip.1 + 6 } else { strip.0 + 6 };
            let tick_now = std::time::Instant::now();
            for (name, label, p, span) in slots {
                let color = reading_color(p);
                let (x, y) = if side {
                    (strip.0 + (SIDE - 26) / 2, pos + 4)
                } else {
                    (pos + 4, strip.1 + (H - 26) / 2)
                };
                let slot_state = self.motion.debouncer.state_of(name);
                let phase_s = self.motion.debouncer.phase_secs(name, tick_now);
                let done_s = self.motion.debouncer.done_elapsed_secs(name, tick_now);
                let percent = match p {
                    Some(Reading::Percent(pct)) => Some(pct),
                    Some(Reading::Amount(_)) => None,
                    None => None,
                };
                // Layer 0 + 1: dotless watch dial (idle) or state-synced active optical ring (26x26 matching macOS).
                if !matches!(p, Some(Reading::Amount(_))) || slot_state.is_active() || slot_state == attention::AgentState::Error {
                    f.slot_ring(
                        Area(x, y, 26, 26),
                        name,
                        SlotOptics {
                            state: slot_state,
                            percent,
                            phase_s,
                            done_s,
                        },
                    );
                }
                // Layer 2: ≥3× supersampled gamma-correct blur-free logo breathing (0.45 opacity when 0% depleted in idle).
                let breath = if self.mode() == kinetics::Mode::Reduced {
                    1.0
                } else {
                    breath_scale(slot_state, phase_s)
                };
                let opacity = if slot_state == attention::AgentState::Idle && percent == Some(0) {
                    115
                } else {
                    255
                };
                if matches!(p, Some(Reading::Amount(_))) && !slot_state.is_active() {
                    f.logo_scaled(Area(x + 2, y + 2, 22, 22), name, false, breath, opacity);
                } else {
                    f.logo_scaled(Area(x + 4, y + 4, 18, 18), name, true, breath, opacity);
                }
                // Layer 3: HiDPI optical stardust (active states only; zero work in Idle/Error).
                if slot_state.is_active() {
                    let (embers, glints) = self.motion.stardust.snapshot_for(name);
                    f.slot_stardust(Area(x, y, 26, 26), name, embers, glints);
                }
                // Layer 4: unclipped bottom-right badge with 2px #000000 cutout border (zero shadow).
                // Zero endpoint dots, zero inner backing plates, zero bottom selection bar.
                let (count, waiting) = self.alerts.agent_badge(&self.snapshot, name);
                if count > 0 {
                    let badge_state = if slot_state != attention::AgentState::Idle {
                        slot_state
                    } else if waiting {
                        attention::AgentState::Pending
                    } else {
                        attention::AgentState::Done
                    };
                    f.inbox_state(
                        Area(x, y, 26, 26),
                        count,
                        waiting,
                        badge_state,
                        show_badge(&self.snapshot),
                    );
                }
                if side {
                    let dy = if label.is_empty() { 34 } else { 50 };
                    if !label.is_empty() {
                        let size = if label.len() > 9 { -10 } else { -11 };
                        f.center(
                            Area(strip.0 + 2, pos + 31, SIDE - 4, 16),
                            label,
                            size,
                            color,
                        );
                    }
                    f.hit(Area(strip.0 + 4, pos, SIDE - 8, dy), Cmd::Meter(name));
                    pos += dy;
                } else {
                    if !label.is_empty() {
                        let area = Area(x + 28, strip.1, span, H);
                        if live.is_some() {
                            island::caption(&mut f, area, &label, color);
                        } else {
                            let size = if label.len() >= 7 { -11 } else { -12 };
                            f.center(area, label, size, color);
                        }
                    }
                    f.hit(Area(pos + 1, strip.1 + 3, 32 + span, H - 6), Cmd::Meter(name));
                    pos += 34 + span;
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
        if let Some(prompt) = prompt {
            prompt.draw(self, &mut f, x, y);
            return f;
        }
        if let Page::Detail(key) = &self.page {
            self.detail(&mut f, x, y, ph, key);
            return f;
        }
        let counts = if self.page == Page::Tasks && (self.scope.is_some() || self.searching_tasks()) {
            let mut totals = [0; 3];
            for row in data.iter().filter(|r| task_matches(r, self.scope, self.task_query.as_deref())) {
                totals[0] += 1;
                totals[1] += usize::from(pending(row));
                totals[2] += usize::from(row["status"] == "running");
            }
            totals
        } else {
            [data.len(), wait, running]
        };
        self.header(&mut f, x, y, counts);
        match &self.page {
            Page::Tasks => self.tasks(&mut f, x, y, &rows),
            Page::Usage => self.usage(&mut f, x, y, now),
            Page::Detail(_) => unreachable!(),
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
        if !AGENTS.contains(&name) {
            let count = n(v, "tokens");
            let desc = if count == 0 { "查看会话".into() } else { format!("{} tokens",token_text(count)) };
            f.text(Area(x + 43, y + 6, 279, 32), format!("{name}   ·   {desc}"), 12, FAINT);
            return;
        }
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
            // Pure Black OLED: clean negative space below header (no luminous divider bar).
            let mut left = x + 14;
            for (i, label, width) in [(1, "待处理", 82), (2, "运行中", 82), (0, "全部", 70)] {
                let a = Area(left, top, width, 32);
                let selected = self.tab == i as u8;
                if selected {
                    f.fill(Area(left + 2, top + 2, width - 4, 28), 10, SELECTED);
                } else {
                    f.fill(Area(left + 2, top + 2, width - 4, 28), 10, TILE);
                }
                let color = if selected { WHITE } else if i == 1 && counts[i] > 0 { AMBER } else { FAINT };
                let caption = match counts[i] {
                    0 => label.to_owned(),
                    1000.. => format!("{label}  999+"),
                    n => format!("{label}  {n}"),
                };
                f.center(a, caption, if selected { -13 } else { 13 }, color);
                f.hit(a, Cmd::Tab(i as u8));
                left += width;
            }
            if let Some(name) = self.scope {
                // Remove the filter with one tap even when the footer is
                // showing a notice, a quota preview, or paging controls.
                f.center(Area(x + 249, top, 66, 32), name, 12, SKY);
                f.glyph(Area(x + 315, top + 9, 14, 14), "close", SKY);
                f.hit(Area(x + 249, top, 82, 32), Cmd::AllAgents);
            }
            tool(f, x + 333, top, "search", if self.searching_tasks() { SKY } else { FAINT }, Cmd::TaskSearch);
        } else {
            tool(f, x + 9, top, "back", WHITE, Cmd::Back);
            let title = match &self.page {
                Page::Usage => "用量与接入",
                Page::Settings => "通用与位置",
                Page::Appearance => "桌宠与动效",
                Page::Display => "外观与交互",
                Page::Notifications => "通知与声音",
                Page::Connections => "会话与接入",
                Page::Project(_, _, _, true) => "带上下文新建 · 预览",
                Page::Project(..) => "独立新会话",
                Page::Start(_) => "新建会话",
                Page::Detail(_) => unreachable!(),
                Page::Tasks => "会话",
            };
            f.text(Area(x + 46, top, 260, 32), title, -17, WHITE);
        }
        if !self.demo() {
            if matches!(self.page, Page::Usage | Page::Start(_) | Page::Project(..)) {
                let busy = refresh_busy(&self.snapshot, None);
                if !busy {
                    f.glyph(Area(x + 324, top + 7, 18, 18), "refresh", SKY);
                    f.hit(Area(x + 317, top, 87, 32), Cmd::Refresh(None));
                }
                f.center(
                    Area(x + 341, top, 62, 32),
                    if busy { "刷新中…" } else { "刷新" },
                    12,
                    SKY,
                );
            } else if self.page == Page::Tasks {
                tool(f, x + 369, top, "plus", FAINT, Cmd::New);
            }
        }
        tool(
            f,
            x + 405,
            top,
            "pin",
            if self.pinned { SKY } else { FAINT },
            Cmd::Pin,
        );
        tool(f, x + 441, top, "down", FAINT, Cmd::Fold);
    }

    fn tasks(&self, f: &mut Frame, x: i32, y: i32, rows: &[&Value]) {
        let y = if let Some(query) = &self.task_query {
            let top = y + HEAD + 2;
            f.fill(Area(x + 16, top, W - 84, 32), 11, INPUT);
            f.glyph(Area(x + 26, top + 8, 16, 16), "search", FAINT);
            f.input = Some(Area(x + 49, top + 6, W - 156, 21));
            if !query.is_empty() {
                tool(f, x + W - 102, top, "close", FAINT, Cmd::ClearTaskSearch);
            }
            let cancel = Area(x + W - 62, top, 50, 32);
            f.center(cancel, "取消", 13, SKY);
            f.hit(cancel, Cmd::EndTaskSearch);
            y + SEARCH_HEIGHT
        } else {
            y
        };
        if rows.is_empty() {
            let search = self.task_query.as_ref().is_some_and(|q| !q.is_empty());
            let first = filtered(&self.snapshot, 0).is_empty();
            if search || !first {
                let (message, label, action) = if search {
                    ("当前列表没有匹配的会话", "清空搜索", Cmd::ClearTaskSearch)
                } else {
                    let message = match self.tab {
                        1 => "暂无待处理事项", 2 => "暂无运行中的任务", _ => "暂无会话",
                    };
                    if self.scope.is_some() {
                        (message, "全部智能体", Cmd::AllAgents)
                    } else {
                        (message, "全部会话", Cmd::Tab(0))
                    }
                };
                let top = y + HEAD + (if first { 198 } else { ROW } - 70) / 2;
                f.center(Area(x + 12, top, W - 24, 24), message, -15, WHITE);
                f.button(Area(x + 182, top + 35, 120, 32), label, SKY, BTN, action);
                return;
            }
            f.otter(Area(x + 211, y + 60, 62, 62));
            f.center(Area(x + 12, y + 125, W - 24, 24), "欢迎使用 AgentHub", -16, WHITE);
            let hint = if self.watching() { "等待新会话" } else { "开启本机观察以查看会话和用量" };
            f.center(Area(x + 12, y + 152, W - 24, 25), hint, 13, FAINT);
            if !self.demo() {
                let (name, cmd) = if self.watching() {
                    ("查看接入状态", Cmd::Usage)
                } else {
                    ("开启本机观察", Cmd::Watch)
                };
                f.button(Area(x + 101, y + 183, 134, 34), name, BASE, MINT, cmd);
                f.button(Area(x + 247, y + 183, 134, 34), "新建会话", WHITE, BTN, Cmd::New);
                if !self.watching() {
                    f.center(Area(x + 175, y + 218, 134, 28), "体验演示模式", 12, FAINT);
                    f.hit(Area(x + 175, y + 218, 134, 28), Cmd::Demo);
                }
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
            let (state, ink, _) = status(t);
            let key = target(t);
            let agent = s(t, "agent");
            let project = s(t, "project").trim();
            let title = headline(t);
            let user = s(t, "lastUser").trim();
            let summary = task_summary(t).trim();
            // task_summary can strip leading Markdown markers for the
            // island. Restore the balanced pair when using the parser here.
            let assistant = s(t, "lastAssistant").trim();
            let summary = if !assistant.is_empty() && !summary.is_empty()
                && assistant.trim_start_matches(['#', '*', ' ', '\t', '\r', '\n']) == summary {
                assistant
            } else { summary };
            let warning = matches!(s(t, "delivery"), "rejected" | "unknown");
            let left = x + 64;
            if i > 0 {
                f.fill(Area(left, top, W - 84, 1), 0, draw::mix(BASE, WHITE, 0.09));
            }
            f.logo(Area(x + 20, top + 16, 30, 30), agent, false);
            let heading = if !user.is_empty() && (title == agent || title == project) {
                user
            } else { title };
            f.text(Area(left, top + 12, 324, 24), list_line(heading), -16, WHITE);
            f.center(Area(x + 399, top + 13, 69, 22), age(t), 12, SUBTLE);
            let preview = if !summary.is_empty() && summary != heading {
                summary
            } else if user != heading { user } else { "" };
            f.text(Area(left, top + 38, W - 88, 23), list_line(preview), 14,
                if warning { AMBER } else { 0xdadadf });
            // Adjacent rows share an edge, so the cursor stays a hand across
            // separators. The nested origin link below still wins hit testing.
            f.hit(Area(x + 8, top, W - 16, ROW), Cmd::Open(key.clone()));

            // The status anchors the left edge. The only action on this
            // baseline is the optional jump back to the native session.
            let state = match card_action(t) {
                action @ ("已排队" | "发送中" | "连接中") => action,
                _ => state,
            };
            f.fill(Area(left, top + 76, 6, 6), 3, ink);
            f.text(Area(left + 13, top + 68, 49, 22), state, 12, if pending(t) { ink } else { FAINT });
            let draft = t["delivery"] != "pending" && self.drafts.contains_key(&Page::Detail(key));
            let mut context = Vec::new();
            if draft { context.push("草稿"); }
            if self.scope.is_none() { context.push(agent); }
            if !project.is_empty() && project != agent && project != heading
                && !project.eq_ignore_ascii_case("new-chat") {
                context.push(project);
            }
            let linked = !self.demo() && origin_control(f, Area(x + 368, top + 64, 102, 30), t);
            let mut end = if linked { x + 356 } else { x + 430 };
            if !linked {
                f.glyph(Area(x + 449, top + 72, 14, 14), "right", SUBTLE);
            }
            if let Some(p) = island_progress(t) {
                let number = show_badge(&self.snapshot);
                let width = if linked { 58 } else { 82 };
                let start = end - width - if number { 44 } else { 0 };
                f.fill(Area(start, top + 77, width, 4), 2, BTN);
                if p > 0 {
                    f.fill(Area(start, top + 77, (width * p / 100).max(2), 4), 2, SKY);
                }
                if number {
                    f.text(Area(start + width + 6, top + 68, 38, 22), format!("{p}%"), 12, FAINT);
                }
                end = start - 10;
            }
            if !context.is_empty() {
                let start = left + 67;
                f.text(Area(start, top + 68, end - start, 22), context.join("  ·  "), 12,
                    if draft { AMBER } else { FAINT });
            }
        }
    }

    fn usage(&self, f: &mut Frame, x: i32, y: i32, now: u64) {
        let agents = account_agents(&self.snapshot);
        if agents.is_empty() {
            f.text(Area(x + 16, y + HEAD + 12, W-32, 24), "暂无套餐读数，单次用量见会话信息", 13, FAINT);
        }
        for (i, agent) in agents.into_iter().enumerate() {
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
                f.slot_ring(
                    Area(x + 19, top + 14, 26, 26),
                    agent,
                    SlotOptics::idle(value),
                );
                let opacity = if value == Some(0) { 115 } else { 255 };
                f.logo_scaled(Area(x + 24, top + 19, 16, 16), agent, true, 1.0, opacity);
            }
            f.text(Area(x + 55, top + 7, 103, 22), agent, -14, WHITE);
            if !self.demo() { f.text(Area(x + 55, top + 29, 88, 20), state, 12, ink); }
            let amount = cost.as_deref().unwrap_or("—");
            let numbers = if n(v, "tokens") > 0 {
                format!("{} tokens", token_text(n(v, "tokens")))
            } else { String::new() };
            if short.is_some() || weekly.is_some() {
                for (j, label, q) in [(0, period(v, false), short), (1, period(v, true), weekly)] {
                    let dy = top + 9 + j * 23;
                    let fill = match reading_color(q) { WHITE => SKY, c => c };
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

                f.text(
                    Area(x + 164, top + 15, 196, 26),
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
                    Area(x + 164, top + 15, 196, 26),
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
                [freshness.as_str(), numbers.as_str()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("   ·   ")
            } else if cost.is_some() {
                numbers.clone()
            } else {
                String::new()
            };
            f.text(
                Area(x + 55, top + 55, 314, 23),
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
                    if can { SKY } else { WHITE },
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
        let desk = &self.snapshot["desktop"];
        f.fill(Area(x + 16, y + 58, W - 32, 84), 12, TILE);
        f.text(Area(x + 30, y + 63, 105, 30), "显示位置", -14, WHITE);
        if self.dock == Dock::Taskbar {
            f.center(Area(x + 164, y + 63, 290, 30), self.band.status(), 13, FAINT);
        }
        f.fill(Area(x + 30, y + 98, 424, 32), 8, BASE);
        for (i, (label, dock)) in [
            ("任务栏", Dock::Taskbar),
            ("顶部", Dock::Top),
            ("底部", Dock::Bottom),
            ("左侧", Dock::Left),
            ("右侧", Dock::Right),
            ("自由", Dock::Free),
        ]
        .into_iter()
        .enumerate()
        {
            let start = x + 32 + 420 * i as i32 / 6;
            let end = x + 32 + 420 * (i as i32 + 1) / 6;
            let a = Area(start, y + 100, end - start, 28);
            if self.dock == dock { f.fill(a, 7, SELECTED); }
            f.center(a, label, 13, if self.dock == dock { WHITE } else { FAINT });
            f.hit(a, Cmd::Dock(dock));
        }
        f.fill(Area(x + 16, y + 154, W - 32, 126), 12, TILE);
        for (i,(label,on,cmd)) in [
            ("本机观察", self.watching(), Cmd::Watch),
            ("桌面宠物", self.pet_on, Cmd::Pet),
            ("消息通知", !self.quiet, Cmd::Quiet),
        ].into_iter().enumerate() {
            let top = y + 154 + i as i32 * 42;
            if i > 0 { f.fill(Area(x + 30, top, 424, 1), 0, BTN); }
            f.text(Area(x + 30, top, 148, 42), label, 14, WHITE);
            f.fill(Area(x + 414, top + 9, 40, 24), 12, if on { PRIMARY } else { SELECTED });
            f.fill(Area(x + if on { 432 } else { 416 }, top + 11, 20, 20), 10, if on { ON_PRIMARY } else { ON_COLOR });
            if i == 0 {
                f.hit(Area(x + 18, top + 1, 448, 40), cmd);
            } else {
                f.hit(Area(x + 18, top + 1, 284, 40), cmd.clone());
                f.hit(Area(x + 400, top + 1, 66, 40), cmd);
            }
            if i != 0 {
                let a = Area(x + 302, top + 5, 98, 32);
                f.center(a, "设置", 13, SKY);
                f.glyph(Area(x + 371, top + 14, 14, 14), "right", SKY);
                f.hit(a, if i == 1 { Cmd::Appearance } else { Cmd::Notifications });
            }
        }
        f.text(Area(x + 22, y + 283, 146, 30), "会话接入", -13, FAINT);
        f.text(Area(x + 366, y + 283, 75, 30), "问答与审批", 13, SKY);
        f.glyph(Area(x + 440, y + 291, 14, 14), "right", SKY);
        f.hit(Area(x + 343, y + 283, 125, 30), Cmd::Connections);
        f.fill(Area(x + 16, y + 316, 452, 86), 12, TILE);
        f.fill(Area(x + 30, y + 359, 424, 1), 0, BTN);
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
                "installZReview",
                "接入设置",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let top = y + 322 + i as i32 * 44;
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
                _ if i == 1 && desk["zReplyInstalled"] == true => ("已配回调", SKY),
                _ if i == 1 && desk["zcodeInline"] == true => ("等待授权", AMBER),
                _ if i == 0 && installed => ("等待连接", AMBER),
                _ => ("未连接", FAINT),
            };
            f.text(Area(x + 30, top, 143, 31), name, 14, WHITE);
            f.fill(Area(x + 176, top + 13, 6, 6), 3, color);
            f.text(Area(x + 189, top, 85, 31), label, 12, color);
            if self.demo() {
                f.center(Area(x + 354, top, 100, 31), button, 13, FAINT);
            } else {
                f.button(
                    Area(x + 354, top, 100, 31),
                    button,
                    if installed && i == 0 { RED } else { SKY },
                    BTN,
                    if i == 1 { Cmd::Connections } else { Cmd::Setup(action) },
                );
            }
        }
        if installed && !self.demo() && desk["agyConnected"] != true {
            f.button(
                Area(x + 270, y + 322, 83, 31),
                "重新绑定",
                SKY,
                TILE,
                Cmd::Setup("installAgy"),
            );
        }
        if !self.demo() && s(desk, "zcodePath").is_empty() {
            let area = Area(x + 270, y + 366, 83, 31);
            f.center(area, "官方远控", 12, SKY);
            f.hit(area, Cmd::ZRemote);
        }
        if !self.demo() && !s(desk, "zcodePath").is_empty() {
            f.center(
                Area(x + 270, y + 366, 83, 31),
                if self.feedback == Some(Feedback::Path) {
                    "已复制 ✓"
                } else {
                    "复制路径"
                },
                12,
                SKY,
            );
            f.hit(Area(x + 270, y + 366, 83, 31), Cmd::CopyPath);
        }
        let diagnosis = s(desk, "diagnosis");
        if !diagnosis.is_empty() {
            let a = Area(x + 16, y + 405, 118, 32);
            f.center(a, "查看连接诊断", 13, SKY);
            f.hit(a, Cmd::Notice(diagnosis.into()));
        }
        let copy = Area(x + 349, y + 405, 118, 32);
        f.center(copy, if self.feedback == Some(Feedback::Diagnostic) { "已复制" } else { "复制诊断" }, 13, SKY);
        f.hit(copy, Cmd::CopyDiagnostic);
        rule(f, x, y + 444);
        f.button(Area(x + 16, y + 454, 144, 32),
            if self.demo() { "退出演示" } else { "演示模式" }, WHITE, TILE, Cmd::Demo);
        f.button(Area(x + 170, y + 454, 144, 32), "隐藏到托盘", WHITE, TILE, Cmd::Hide);
        f.button(Area(x + 324, y + 454, 144, 32), "退出应用", RED, TILE, Cmd::Quit);
    }

    fn appearance(&self, f: &mut Frame, x: i32, y: i32) {
        let pet = &self.snapshot["pet"];
        let pose = u8::try_from(n(pet, "pose"))
            .ok()
            .filter(|&p| p < agenthub::pet::POSE_COUNT)
            .unwrap_or(0);
        let requested = playback::requested(pet);
        let state = match (pose, requested, self.pet_frame.map(|f| f.mood)) {
            (0, Some(0) | None, Some(5)) => 5,
            (5, Some(4) | None, Some(4)) => 4,
            _ => playback::mood(pose, requested, false, 0),
        };
        let label = playback::MOODS[state];
        let name = if draw::has_sheet() {
            let name = playback::selection().0;
            if name.is_empty() { "自定义".to_owned() } else { name.chars().take(10).collect() }
        } else {
            s(pet, "name").to_owned()
        };
        f.fill(Area(x + 20, y + 64, W - 40, 118), 18, TILE);
        let area = Area(x + 36, y + 75, 96, 96);
        let sample_pose = if state == 5 { 6 } else { pose };
        if let Some(row) = playback::sample((sample_pose, 0, None), 0, false, state).0 {
            f.clip(area, row, 0);
        } else {
            f.sprite(area, sample_pose, 0);
        }
        f.text(
            Area(x + 150, y + 77, 297, 26),
            format!("{name}  ·  {label}"),
            -16,
            WHITE,
        );
        playback::badge(f, x + 150, y + 107, state);
        f.text(
            Area(x + 174, y + 104, 273, 23),
            "桌面宠物",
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
        f.fill(Area(x + 108, y + 200, 358, 34), 9, TILE);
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
                f.fill(a, 7, SELECTED);
            }
            f.center(a, title, 13, if active { WHITE } else { FAINT });
            f.hit(
                a,
                if name == "custom" && pet["hasCustom"] != true {
                    Cmd::ImportSkin
                } else {
                    Cmd::PetTheme(name)
                },
            );
        }
        f.button(Area(x+20,y+246,302,32),"浏览 AgentPet 皮肤库",SKY,TILE,Cmd::Preference("gallery",0));
        f.button(
            Area(x + 336, y + 246, 128, 32),
            "导入主题…",
            SKY,
            TILE,
            Cmd::ImportSkin,
        );
        rule(f, x, y + 294);
        f.text(Area(x + 20, y + 311, 70, 32), "动效", -14, WHITE);
        f.fill(Area(x + 108, y + 310, 358, 34), 9, TILE);
        for (i, (mode, title)) in [("auto", "自动"), ("eco", "低功耗"), ("reduced", "减少动态")]
            .into_iter()
            .enumerate()
        {
            let a = Area(x + 110 + 118 * i as i32, y + 312, 116, 30);
            let active = s(pet, "mode") == mode;
            if active {
                f.fill(a, 7, SELECTED);
            }
            f.center(a, title, 13, if active { WHITE } else { FAINT });
            f.hit(a, Cmd::PetMode(mode));
        }
        f.button(
            Area(x + 20, y + 399, 290, 32),
            "外观与交互  ›",
            MINT,
            TILE,
            Cmd::Display,
        );
        let hint = match s(pet, "mode") {
            _ if self.motion.system_reduced => "Windows 已关闭动画，桌宠与悬浮窗保持静止。",
            "reduced" => "关闭动画，仍会显示任务状态和待办角标。",
            _ if self.motion.system_eco => "Windows 已启用节电，仅保留简短的提醒和完成动作。",
            "eco" => "仅保留简短的提醒和完成动作，悬浮窗直接展开或收起。",
            _ => "空闲 45 秒后休眠。",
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
                    f.fill(a, 7, SELECTED);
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
                    "使用本机已登录的账号，发送可能消耗额度。"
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
        let list = self.page == Page::Tasks;
        if list {
            f.fill(Area(x + 20, y, W - 40, 1), 0, draw::mix(BASE, WHITE, 0.10));
        } else {
            rule(f, x, y);
        }
        let setting = matches!(self.page, Page::Settings | Page::Appearance | Page::Notifications | Page::Display);
        let msg = if self.error.is_empty() {
            if self.demo() { "" } else { s(&self.snapshot, "notice") }
        } else {
            &self.error
        };
        let watch = msg.is_empty() && !self.watching() && !self.demo()
            && matches!(self.page, Page::Tasks | Page::Usage);
        let labels = list && self.preview.is_none() && msg.is_empty() && !watch;
        f.glyph(Area(x + 20, y + 13, 18, 18), "gear", if setting { MINT } else { FAINT });
        if labels {
            f.text(Area(x + 46, y + 6, 36, 32), "设置", 13, FAINT);
        }
        f.hit(Area(x + 12, y + 6, if labels { 72 } else { 34 }, 32), Cmd::Settings);
        if let Some(name) = self.preview {
            let now = std::time::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_secs();
            self.preview_quota(f, x + 37, y, name, now);
            tool(f, x + 437, y + 6, "stats", FAINT, Cmd::Usage);
            return;
        }
        let paged = list && count > scroll::VISIBLE;
        if !msg.is_empty() {
            let a = Area(x + 54, y + 7, if paged { 218 } else { 332 }, 30);
            f.text(a, msg, 12, if self.error.is_empty() { FAINT } else { RED });
            f.hit(a, Cmd::Notice(msg.into()));
        } else if watch {
            f.text(Area(x + 54, y + 6, 170, 32), "开启本机观察", 13, MINT);
            f.hit(Area(x + 50, y + 6, 104, 32), Cmd::Watch);
        }
        if paged {
            let start = x + if labels { 176 } else { 290 };
            f.center(
                Area(start + 32, y + 6, 68, 32),
                format!(
                    "{}–{}",
                    self.scroll.first() + 1,
                    (self.scroll.first() + scroll::VISIBLE).min(count)
                ),
                12,
                FAINT,
            );
            for (dx, symbol, next) in [(0, "↑", false), (100, "↓", true)] {
                let button = Area(start + dx, y + 6, 32, 32);
                f.center(button, symbol, 18, FAINT);
                f.hit(button, Cmd::Scroll(next));
            }
        }
        if self.page == Page::Usage {
            tool(f, x + 441, y + 6, "back", WHITE, Cmd::AllAgents);
        } else {
            f.glyph(Area(x + 403 + if paged && !labels { 43 } else { 0 }, y + 13, 18, 18), "stats", FAINT);
            if !paged || labels {
                f.text(Area(x + 429, y + 6, 39, 32), "用量", 13, FAINT);
                f.hit(Area(x + 394, y + 6, 78, 32), Cmd::Usage);
            } else {
                f.hit(Area(x + 438, y + 6, 34, 32), Cmd::Usage);
            }
        }
    }

    fn local_composer_form(&self, f: &mut Frame, x: i32, y: i32, k: &Target, t: &Value) {
        let verified = can_edit(t);
        let zcode = t["agent"] == "ZCode";
        let z_draft = !self.demo() && zcode_local_draft(t);
        let desk = &self.snapshot["desktop"];
        let connected = desk["zcodeConnected"] == true;
        let installed = desk["zReviewInstalled"] == true;
        let error = if matches!(s(t, "delivery"), "rejected" | "unknown" | "handedOff") {
            s(t, "deliveryHint")
        } else {
            s(t, "verifyError")
        };
        let hint = if !error.is_empty() {
            error
        } else if z_draft && connected {
            "此任务暂未确认可写。可重新核对，\n或切回 ZCode，选择原任务粘贴发送。"
        } else if z_draft && !installed {
            "免插件可答题、审批或在运行中补充。\n现在可切回 ZCode，选择原任务粘贴发送。"
        } else if z_draft {
            "请切回 ZCode，在原任务粘贴发送。\n已打开的会话可用 /reload 或重启，下轮可补充。"
        } else if (zcode || t["agyOrigin"] == "app") && !s(t, "replyHint").is_empty() {
            s(t, "replyHint")
        } else if zcode {
            "打开官方远控后，选择原任务并粘贴草稿。"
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
            BTN,
        );
        f.fill(Area(x + 18, y + 1, W - 36, 124), 15, INPUT);
        let mut hint_width = W - 58;
        if z_draft {
            let settings = Area(x + 398, y + 7, 60, 31);
            f.center(settings, "设置", 13, SKY);
            f.hit(settings, Cmd::Settings);
            hint_width -= 66;
            if connected {
                f.button(Area(x + 310, y + 7, 82, 31),
                    if self.feedback == Some(Feedback::Checking) { "核对中…" } else { "重新核对" },
                    SKY, BTN, Cmd::Recheck(k.clone()));
                hint_width -= 88;
            }
        }
        let mut rest = hint;
        for i in 0..2 {
            let mut units = 0;
            let end = if i == 0 {
                rest.char_indices()
                    .find_map(|(idx, c)| {
                        units += if c.is_ascii() { 1 } else { 2 };
                        (units > (hint_width / 6).min(63) || c == '\n').then_some(idx)
                    })
                    .unwrap_or(rest.len())
            } else {
                rest.len()
            };
            f.text(
                Area(x + 29, y + 5 + i * 17, hint_width, 18),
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
            Area(x + 25, row, if z_draft { 76 } else { 92 }, 31),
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
        if zcode {
            if z_draft {
                f.button(Area(x + 109, row, 90, 31), "官方远控 ↗", SKY, BTN, Cmd::ZRemote);
                if !installed {
                    f.button(Area(x + 207, row, 100, 31),
                        if desk["zReviewLegacy"] == true { "升级免插件" } else { "启用免插件" },
                        SKY, BTN, Cmd::ZEnableReview(k.clone()));
                }
                let area = Area(x + 315, row, 144, 31);
                if t["nativeOpen"] == "pending" {
                    f.center(area, "正在打开…", 13, FAINT);
                } else {
                    let link = native_link(t);
                    let label = if link.is_some() { "复制并回到原会话" } else { "复制并切回 ZCode" };
                    f.button(area, label, BASE, MINT, Cmd::ZCopyBack(k.clone(), link));
                }
            }
            return;
        }
        if t["agyOrigin"] == "app" && t["relay"] == "agyUnsupported" {
            if !self.demo() {
                f.button(
                    Area(x + 230, row, 96, 31),
                    "连接诊断",
                    SKY,
                    BTN,
                    Cmd::Notice(s(desk, "diagnosis").into()),
                );
                f.button(
                    Area(x + 334, row, 120, 31),
                    "设置接入",
                    BASE,
                    MINT,
                    Cmd::Settings,
                );
            }
            return;
        }
        if matches!(s(t,"relay"), "agyCheck" | "agyChecking") {
            send_button(f, x + 326, row, "发送", Cmd::Send(self.page.clone()));
        } else if verified {
            send_button(f, x + 326, row, "继续原会话", Cmd::Send(self.page.clone()));
        }
    }

    // Keep all secondary actions bound to the same session and request as
    // the visible transcript. The popup never includes a decision or a send.
    pub(super) fn detail_actions(&self, key: &Target) -> Vec<(String, Cmd)> {
        if !self.expanded || self.hidden || self.page != Page::Detail(key.clone()) {
            return Vec::new();
        }
        let Some(t) = resolve(&self.snapshot, key) else { return Vec::new() };
        let mut items: Vec<(String, Cmd)> = Vec::new();
        if !self.demo() {
            if let Some(link) = native_link(t) {
                items.push(("回到原会话".into(), Cmd::Jump(link)));
            }
        }
        if shows_history(self, t) {
            if latest_reply(t).is_some() {
                items.push(("复制最新回复".into(), Cmd::Export(key.clone(), false)));
                items.push(("导出最新回复…".into(), Cmd::Export(key.clone(), true)));
            }
            let toggle = if self.chat.source { "预览 Markdown" } else { "查看 Markdown 原文" };
            items.push((toggle.into(), Cmd::Markdown(key.clone(), !self.chat.source)));
            if history_request(t, true).is_some() {
                items.push(("加载更早消息".into(), Cmd::LoadEarlier(key.clone())));
            }
            items.push(("回到最新消息".into(), Cmd::Latest(key.clone())));
        }
        if !self.demo() {
            let new = if can_copy_context(&self.snapshot, t) {
                ("带上下文新建会话…", Cmd::WithContext(key.clone()))
            } else if project_agent(t).is_some() {
                ("在此项目新建会话…", Cmd::Project(key.clone()))
            } else {
                ("新建会话…", Cmd::New)
            };
            items.push((new.0.into(), new.1));
        }
        let identity = [s(t, "sessionId"), s(t, "sourceId"), s(t, "id")]
            .into_iter().find(|v| !v.is_empty()).unwrap_or("");
        let mut info = format!(
            "{}  ·  {}\r\n{}\r\n{}\r\n\r\n会话  {}\r\n\r\n{}",
            s(t, "agent"), s(t, "project"), headline(t), s(t, "cwd"), identity, s(t, "summary"),
        );
        if n(t, "tokens") > 0 {
            info.push_str(&format!("\r\n{} tokens", token_text(n(t, "tokens"))));
        }
        if let Some(amount) = cost(t) {
            info.push_str(&format!("\r\n会话已上报费用 {amount}"));
        }
        let seconds = n(t, "turnDurationSec");
        if seconds > 0 {
            info.push_str(&format!("\r\n本轮用时 {} 分 {} 秒", seconds / 60, seconds % 60));
        }
        if !s(t, "historyHint").is_empty() {
            info.push_str("\r\n");
            info.push_str(s(t, "historyHint"));
        }
        items.push(("会话信息…".into(), Cmd::Notice(info)));
        items.push(("用量与接入".into(), Cmd::Usage));
        items.push(("设置…".into(), Cmd::Settings));
        let pin = if self.pinned { "取消固定" } else { "固定窗口" };
        items.push((pin.into(), Cmd::Pin));
        items.push(("收起窗口".into(), Cmd::Fold));
        if matches!(s(t, "status"), "stale" | "done" | "error" | "idle")
            && t["delivery"] != "pending" && (!can_draft(t) || local_composer(t))
            && !matches!(s(t, "relay"), "sending" | "queued" | "agyChecking")
        {
            items.push(("从列表移除".into(), Cmd::Dismiss(key.clone())));
        }
        items
    }

    fn detail_warning<'a>(&'a self, t: &'a Value) -> Option<(&'a str, u32)> {
        if !self.error.is_empty() {
            Some((&self.error, RED))
        } else if matches!(s(t, "nativeOpen"), "rejected" | "unknown")
            && !s(t, "nativeHint").is_empty()
        {
            Some((s(t, "nativeHint"), AMBER))
        } else {
            None
        }
    }

    fn detail(&self, f: &mut Frame, x: i32, y: i32, ph: i32, key: &Target) {
        tool(f, x + 12, y + 14, "back", WHITE, Cmd::Back);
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
        let relay = s(t, "relay");
        let editable = can_draft(t);
        let chat = shows_history(self, t);
        let mut top=y+DETAIL_HEAD;
        tool(f, x + W - 51, y + 14, "more", WHITE, Cmd::DetailMenu(key.clone()));

        // Hovering a meter temporarily replaces the header only. This leaves
        // the native editor, caret, selection, and scroll position untouched.
        if let Some(name) = self.preview {
            let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs();
            self.preview_quota(f, x + 55, y + 8, name, now);
            f.hit(Area(x + 55, y + 8, 347, 44), Cmd::Usage);
        } else {
            let feedback = match self.feedback {
                Some(Feedback::Markdown) => "已复制",
                Some(Feedback::Saved) => "已保存",
                _ if t["historyLoading"] == true => "读取中…",
                _ if chat && self.chat.source => "原文",
                _ if pending(t) => status(t).0,
                _ => "",
            };
            let history_link = pending(t) && !chat && !history(t).is_empty();
            let right = if history_link { 333 } else if !feedback.is_empty() { 358 } else { 423 };
            f.text(Area(x + 53, y + 12, right - 53, 36), headline(t), -16, WHITE);
            if history_link {
                let area = Area(x + 340, y + 14, 84, 32);
                f.center(area, "历史消息", 13, SKY);
                f.hit(area, Cmd::HistoryView(key.clone()));
            } else if !feedback.is_empty() {
                f.center(Area(x + 362, y + 14, 64, 32), feedback, 12, FAINT);
            }
        }
        if let Some((note, ink)) = self.detail_warning(t) {
            let area = Area(x + 24, top - 4, W - 48, 26);
            f.text(area, note, 13, ink);
            f.hit(area, Cmd::Notice(note.into()));
            top += 28;
        }
        let foot = y + ph;
        let lines = self.draft_lines();
        let form = foot - form_height(t, lines);
        if chat {
            let end = if pending(t) { foot - 60 } else { form };
            f.chat = Some(Area(x + 24, top, W - 48, end - top - 16));
            if pending(t) {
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
        if t["delivery"] == "pending" && relay != "zPending" {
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
                if relay == "zPending" { "已暂存，等待本轮结束时交给 ZCode。" }
                else { "本轮结束后发送，排队 30 分钟后过期。" },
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
            "Enter 发送，Shift + Enter 换行"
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
            let extra = (lines - 1) * 22;
            let field = form + composer_note_height(t);
            if field > form {
                let verify = verify_command(t).is_some() && matches!(relay, "resume" | "queue");
                let note_area = Area(x + 24, form - 4, W - 48 - if verify { 113 } else { 0 }, 24);
                f.text(note_area, hint, 12, hint_color);
                f.hit(note_area, Cmd::Notice(hint.into()));
                if verify {
                    let link = Area(x + W - 129, form - 6, 105, 27);
                    f.center(link, "连接原会话  ›", 12, SKY);
                    f.hit(link, Cmd::Verify(key.clone()));
                }
            }
            let left = {
                let radius = 16;
                f.fill(Area(x + 16, field, W - 32, 52 + extra), radius, BTN);
                f.fill(Area(x + 17, field + 1, W - 34, 50 + extra), radius - 1, INPUT);
                34
            };
            f.input = Some(Area(x + left, field + 15, W - left - 70, 24 + extra));
            let action = Area(x + W - 58, field + 9 + extra, 34, 34);
            f.fill(action, 17, PRIMARY);
            f.glyph(Area(action.0 + 7, action.1 + 7, 20, 20), "send", ON_PRIMARY);
            f.hit(Area(action.0 - 4, action.1 - 4, 42, 42), Cmd::Send(self.page.clone()));
        } else {
            f.text(Area(x + 24, form + 6, W - 48, 34), hint, 13, hint_color);
        }
    }
}

const DETAIL_HEAD: i32 = 64;

fn shows_history(app: &App, t: &Value) -> bool {
    !history(t).is_empty() && (app.reading || !pending(t))
}

fn composer_note_height(t: &Value) -> i32 {
    if matches!(s(t, "delivery"), "unknown" | "rejected")
        || !s(t, "verifyError").is_empty()
        || matches!(s(t, "relay"), "queue" | "zHook")
        || t["delivery"] == "handedOff"
    { 28 } else { 0 }
}

fn form_height(t: &Value, lines: i32) -> i32 {
    if t["delivery"] == "pending" {
        60
    } else if local_composer(t) {
        138
    } else if can_draft(t) {
        68 + 22 * (lines - 1) + composer_note_height(t)
    } else {
        60
    }
}
fn send_button(f: &mut Frame, x: i32, y: i32, label: &str, cmd: Cmd) {
    f.fill(Area(x, y, 128, 32), 9, PRIMARY);
    f.glyph(Area(x + 13, y + 7, 18, 18), "send", ON_PRIMARY);
    f.center(Area(x + 30, y, 88, 32), label, -13, ON_PRIMARY);
    f.hit(Area(x, y, 128, 32), cmd);
}
impl App {
    pub(super) fn preferences_frame(&self, d: i32) -> Frame {
        use preferences::{CLOSE, HEIGHT, MINIMIZE, WIDTH};
        let mut f = Frame::with_size(d, WIDTH, HEIGHT, Area(0, 0, 1, 1), None);
        f.settings_surface();
        let sidebar = mix(BASE, 0x252527, 0.75);
        let accent = draw::control_accent();
        f.fill(Area(0, 0, 168, HEIGHT), 0, sidebar);
        f.fill(Area(167, 0, 1, HEIGHT), 0, mix(sidebar, FAINT, 0.13));
        f.text(Area(21, 12, 135, 36), "AgentHub", -17, WHITE);
        let pages = [
            ("通用与位置", "gear"),
            ("外观与交互", "sliders"),
            ("弹窗与聊天", "pulse"),
            ("通知与声音", "bell"),
            ("桌面宠物", "pet"),
            ("会话与接入", "bubble"),
        ];
        let tab = self.prefs.tab.min(pages.len() - 1);
        for (i, (label, icon)) in pages.into_iter().enumerate() {
            let y = 62 + i as i32 * 42;
            let a = Area(10, y, 148, 38);
            let active = i == tab;
            if active { f.fill(a, 10, mix(sidebar, accent, 0.16)); }
            f.glyph(Area(21, y + 9, 20, 20), icon, if active { accent } else { FAINT });
            f.text(Area(51, y, 101, 38), label, if active { -14 } else { 14 }, WHITE);
            f.hit(a, Cmd::Preference("section", i));
        }
        f.text(Area(21, 516, 132, 28), concat!("版本 ", env!("CARGO_PKG_VERSION")), 12, FAINT);
        f.text(Area(191, 12, 358, 36), pages[tab].0, -19, WHITE);
        if matches!(tab, 1 | 2) && self.prefs.color_editor.is_none() {
            let reset = preferences::RESET_SLIDERS;
            f.center(reset, "重置滑块", 13, accent);
            f.hit(reset, Cmd::Preference("reset-sliders", tab));
        }
        f.fill(Area(MINIMIZE.0 + 13, MINIMIZE.1 + 18, 12, 1), 0, WHITE);
        f.glyph(Area(CLOSE.0 + 9, CLOSE.1 + 8, 20, 20), "close", WHITE);
        f.hit(MINIMIZE, Cmd::Preference("minimize", 0));
        f.hit(CLOSE, Cmd::Preference("close", 0));
        match tab {
            0 => self.settings(&mut f, 174, 4),
            1 => self.display_preferences(&mut f, 174, 4),
            3 => self.notification_settings(&mut f, 174, 4),
            4 if gallery::active() => gallery::paint(&mut f),
            4 if studio::more() => {
                self.appearance(&mut f, 174, 22);
                studio::tools(&mut f);
            }
            4 => studio::paint(&mut f, self.pet_on, self.mode() == kinetics::Mode::Auto),
            5 => self.connections(&mut f, 174, 4),
            _ => {
                for (i,(control,label)) in Slider::POPUP.into_iter().enumerate() {
                    let y = 76 + i as i32 * 50 + if i>=3 { 34 } else { 0 };
                    if i % 3 == 0 {
                        let heading = if i == 0 { "弹窗外观" } else { "展开与收起" };
                        f.text(Area(191,y-25,220,24),heading,-13,FAINT);
                        f.fill(Area(190,y,452,150),12,TILE);
                    }else{
                        f.fill(Area(204,y,424,1),0,mix(TILE,FAINT,0.12));
                    }
                    f.text(Area(204,y,110,50),label,14,WHITE);
                    if control == Slider::Glass {
                        f.text(Area(320, y, 300, 50), "纯黑 OLED 直出（已关闭毛玻璃泛白）", 12, FAINT);
                    } else {
                        control.paint(self, &mut f, Area(190, y, 452, 50));
                    }
                }
                f.text(Area(191,419,220,24),"聊天与动效",-13,FAINT);
                f.fill(Area(190,444,452,88),12,TILE);
                f.fill(Area(204,488,424,1),0,mix(TILE,FAINT,0.12));
                for (index, label) in [(6, "显示聊天头像"), (7, "高级动画")] {
                    let y = 444 + (index as i32 - 6) * 44;
                    f.text(Area(204, y, 240, 44), label, 14, WHITE);
                    notifications::toggle(&mut f, Area(190, y, 452, 44), self.prefs.values[index] != 0,
                        |next| Cmd::Preference("appearance-local", index * 5 + next));
                }
            }
        }
        if !self.error.is_empty() {
            let a = if tab == 4 && gallery::active() {
                f.fill(Area(194,506,443,34),9,BASE);
                Area(205,507,421,32)
            } else { Area(191, 533, 448, 24) };
            f.text(a, &self.error, 12, RED);
            f.hit(a, Cmd::Notice(self.error.clone()));
        }
        f
    }
}
