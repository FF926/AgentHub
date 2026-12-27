use super::*;
mod island;
mod sessions;
mod notifications;
mod prompt;
mod review;
pub(super) use prompt::{previous_prompt, GROUP};
pub(super) use review::review_document;

fn status(t: &Value) -> (&'static str, u32, u32) {
    let state = attention::row_agent_state(t);
    let label = match s(t, "status") {
        "idle" => "近期",
        "stale" if t["liveHook"] == true => "通知",
        "stale" => "已断开",
        _ => state.palette().label,
    };
    let ink = if state == attention::AgentState::Idle { FAINT } else { state.palette().hex | RESOLVED };
    (label, ink, status_chip_style(ink).1)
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
const EDGE_EAR_PAD: i32 = 26;
const SIDE: i32 = 46;
const H: i32 = 44;
const HEAD: i32 = 50;
const SEARCH_HEIGHT: i32 = 42;
const ROW: i32 = TASK_ROW_HEIGHT;
const FOOT: i32 = 44;
const GAP: i32 = 8;
const PANEL_MAX: i32 = 554;
const USAGE_ROW: i32 = 146;
pub(super) const MAX_WIDTH: i32 = W + SIDE + GAP;
pub(super) const MAX_HEIGHT: i32 = H + GAP + PANEL_MAX;

fn rule(f: &mut Frame, x: i32, y: i32) {
    f.fill(Area(x + 16, y, W - 32, 1), 0, BORDER_SOFT);
}
fn tool(f: &mut Frame, x: i32, y: i32, icon: &'static str, color: u32, cmd: Cmd) {
    f.glyph(Area(x + 6, y + 6, 20, 20), icon, color);
    f.hit(Area(x, y, 32, 32), cmd);
}
fn tool_btn(
    f: &mut Frame,
    x: i32,
    y: i32,
    icon: &'static str,
    color: u32,
    active: bool,
    cmd: Cmd,
) {
    let pill = Area(x + 1, y + 1, 30, 30);
    if active {
        f.card(pill, 9, SKY_BG, SKY_BD);
    } else {
        f.card(pill, 9, TILE, BORDER_1);
    }
    f.glyph(Area(x + 7, y + 7, 18, 18), icon, if active { SKY_FG } else { color });
    f.hit(Area(x, y, 32, 32), cmd);
}
fn status_chip_style(ink: u32) -> (u32, u32, u32) {
    // Preserve the exact state hue on marks. Lift the label on tinted
    // surfaces to keep small text legible, especially blue and red.
    (mix(ink, WHITE, 0.30), mix(TILE, ink, 0.14), mix(TILE, ink, 0.29))
}
fn running_chip(f: &mut Frame, r: Area, ink: u32) {
    let (_, bg, bd) = status_chip_style(ink);
    f.card(r, r.3 / 2, bg, bd);
    f.glyph(Area(r.0 + (r.2 - 16) / 2, r.1 + (r.3 - 16) / 2, 16, 16), "pulse", ink);
}
// Navigation is separate from approving or relinquishing a live form.
// Keep the session identifier available for inspecting its full identity.
fn origin_control(frame: &mut Frame, area: Area, row: &Value) -> bool {
    if let Some(link) = native_link(row) {
        let color = mix(FAINT, SKY_FG, 0.38);
        let right = area.0 + area.2 - 3;
        frame.center(Area(right - 76, area.1, 61, area.3), "回到原会话", 12, color);
        frame.glyph(Area(right - 14, area.1 + (area.3 - 14) / 2, 14, 14), "external", color);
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

// Keep the renderer free of filesystem I/O. Revalidate both membership and
// existence on click, and show the full path before any message can be sent.
pub(super) fn recent_projects(snapshot: &Value) -> Vec<&str> {
    let mut rows: Vec<_> = sessions(snapshot)
        .iter()
        .filter(|row| visible_session(snapshot, row))
        .filter_map(|row| {
            let path = s(row, "cwd");
            let [drive, b':', b'\\' | b'/', ..] = path.as_bytes() else { return None };
            (drive.is_ascii_alphabetic()
                && !path.chars().any(char::is_control)
                && !path[3..].contains(':')
                && !path[3..].split(['\\', '/']).any(|part| matches!(part, "." | "..")))
                .then_some((n(row, "updated"), path))
        })
        .collect();
    rows.sort_by_key(|(updated, _)| std::cmp::Reverse(*updated));
    let mut seen = std::collections::HashSet::new();
    rows.into_iter()
        .map(|(_, path)| path)
        .filter(|path| seen.insert(path.trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase()))
        .take(3)
        .collect()
}

#[test]
fn recent_projects_only_offers_distinct_visible_local_folders() {
    let snapshot = json!({"sessions":[
        {"cwd":"C:/work/one/", "updated":2, "liveHook":true},
        {"cwd":"C:\\Work\\One", "updated":4, "liveHook":true},
        {"cwd":"D:\\two", "updated":3, "liveHook":true},
        {"cwd":"D:\\three", "updated":1, "liveHook":true},
        {"cwd":"D:\\too-old", "updated":0, "liveHook":true},
        {"cwd":"D:\\hidden", "updated":7, "status":"stale"},
        {"cwd":"\\\\server\\share", "updated":8, "liveHook":true},
        {"cwd":"C:\\a\nb", "updated":9, "liveHook":true},
        {"cwd":"D:relative", "updated":10, "liveHook":true}
    ]});
    assert_eq!(recent_projects(&snapshot), [r"C:\Work\One", r"D:\two", r"D:\three"]);
}

fn local_usage(snapshot: &Value) -> impl Iterator<Item = &Value> {
    snapshot["providers"].as_array().into_iter().flatten().filter(|v| {
        let name = s(v, "agent");
        !name.is_empty() && !AGENTS.contains(&name) && sessions(snapshot)
            .iter().any(|row| s(row, "agent") == name && visible_session(snapshot, row))
    })
}

fn panel_size(app: &App, count: usize) -> i32 {
    match &app.page {
        Page::Tasks => {
            let compact_empty = count == 0 && !filtered(&app.snapshot, 0).is_empty();
            panel_height(count.max(usize::from(compact_empty)))
                + SEARCH_HEIGHT
        }
        Page::Usage => HEAD + USAGE_ROW * 2 + 146 + FOOT
            + if local_usage(&app.snapshot).next().is_some() { 22 } else { 0 },
        Page::Settings => 534,
        Page::Appearance => 494,
        Page::Notifications | Page::Display => 554,
        Page::Connections => 506,
        Page::Start(_) => 484,
        Page::Project(_, _, _, true) => 492,
        Page::Project(..) => 484,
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
        let wait = data.iter().filter(|t| self.alerts.needs_attention(t)).count();
        let running = data.iter().filter(|t| t["status"] == "running").count();
        let now = std::time::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_secs();
        let active = strip_agents(&self.snapshot, now);
        let capsule = self.dock == Dock::Taskbar;
        let fused_notch = self.dock == Dock::Top && self.option("notch") == 1 && !capsule;
        let fused_bottom = self.dock == Dock::Bottom && !capsule;
        // Never show the legacy status island pill in the HUD strip;
        // active agents show their state directly via their icon ring, breathing, stardust & badge.
        let live = if capsule { island_row(&self.snapshot) } else { None };
        let lead = match (live.is_some(), side) {
            (false, _) => 0,
            (true, true) => island::VERTICAL,
            (true, false) => island::LEAD,
        };
        const SLOT: i32 = 42;
        // Keep the strip anchored under the pointer throughout a reveal or reversal.
        let disclosure = 32;
        let available = (W - 12 - disclosure - lead) / active.len().max(1) as i32;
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
                let span = if side { value_span } else { value_span.min((available - SLOT).max(0)) };
                (a, label, p, span)
            })
            .collect();
        let empty_strip = slots.is_empty() && live.is_none();
        let extent = lead + disclosure
            + if side {
                12 + slots
                    .iter()
                    .map(|v| if v.1.is_empty() { SLOT } else { SLOT + 16 })
                    .sum::<i32>()
            } else {
                12 + slots.iter().map(|v| SLOT + v.3).sum::<i32>()
            };
        let extent = if empty_strip { 46 } else { extent };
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
        const TIP: i32 = 348;
        const TIP_HEIGHT: i32 = 160;
        let tooltip = self.preview.filter(|_| !open);
        let card = if open {
            Some((W, ph))
        } else {
            tooltip.map(|_| (TIP, TIP_HEIGHT))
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
                    (strip.0 + (SIDE - 32) / 2, pos + 5)
                } else {
                    (pos + 5, strip.1 + (H - 32) / 2)
                };
                let slot_state = self.motion.debouncer.state_of(name);
                let animate_icon = self.hud_motion_enabled();
                let (phase_s, done_s) = if animate_icon {
                    (self.motion.debouncer.phase_secs(name, tick_now),
                     self.motion.debouncer.done_elapsed_secs(name, tick_now))
                } else {
                    (0.65, 1.0)
                };
                let percent = match p {
                    Some(Reading::Percent(pct)) => Some(pct),
                    Some(Reading::Amount(_)) => None,
                    None => None,
                };
                // Layer 0 + 1: dotless watch dial (idle) or state-synced active optical ring (32 DIP).
                if !matches!(p, Some(Reading::Amount(_))) || slot_state.is_active() || slot_state == attention::AgentState::Error {
                    f.slot_ring(
                        Area(x, y, 32, 32),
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
                let breath = if !animate_icon {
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
                    f.logo_scaled(Area(x + 3, y + 3, 26, 26), name, false, breath, opacity);
                } else {
                    f.logo_scaled(Area(x + 5, y + 5, 22, 22), name, true, breath, opacity);
                }
                // Layer 3: HiDPI optical stardust (active states only; zero work in Idle/Error).
                if animate_icon && slot_state.animates_icon() {
                    let (embers, glints) = self.motion.stardust.snapshot_for(name);
                    f.slot_stardust(Area(x, y, 32, 32), name, embers, glints);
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
                        attention::AgentState::Unread
                    };
                    f.inbox_state(
                        Area(x, y, 32, 32),
                        count,
                        waiting,
                        badge_state,
                        show_badge(&self.snapshot),
                    );
                }
                if side {
                    let dy = if label.is_empty() { SLOT } else { SLOT + 16 };
                    if !label.is_empty() {
                        let size = if label.len() > 9 { -10 } else { -11 };
                        f.center(
                            Area(strip.0 + 2, pos + 39, SIDE - 4, 16),
                            label,
                            size,
                            color,
                        );
                    }
                    f.hit(Area(strip.0 + 4, pos, SIDE - 8, dy), Cmd::Meter(name));
                    pos += dy;
                } else {
                    if !label.is_empty() {
                        let area = Area(x + 33, strip.1, span, H);
                        if span < 40 {
                            island::caption(&mut f, area, &label, color);
                        } else {
                            let size = if label.len() >= 7 { -11 } else { -12 };
                            f.center(area, label, size, color);
                        }
                    }
                    f.hit(Area(pos + 1, strip.1 + 3, SLOT - 2 + span, H - 6), Cmd::Meter(name));
                    pos += SLOT + span;
                }
            }
            if !empty_strip {
                let a = if side {
                    Area(strip.0 + (SIDE - disclosure) / 2, pos, disclosure, disclosure)
                } else {
                    Area(pos, strip.1 + (H - disclosure) / 2, disclosure, disclosure)
                };
                // Keep a direct all-sessions target when each provider opens its own thread.
                f.glyph(Area(a.0 + 7, a.1 + 7, 18, 18), "sessions", FAINT);
                f.hit(a, Cmd::AllAgents);
            }
        }
        let Some(Area(x, y, ..)) = panel else {
            return f;
        };
        if let Some(name) = tooltip {
            self.quota_popover(&mut f, Area(x, y, TIP, TIP_HEIGHT), name, now);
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
                totals[1] += usize::from(self.alerts.needs_attention(row));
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
        self.footer(&mut f, x, y + ph - FOOT);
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
            self.inbox_header(f, x, y, counts);
        } else {
            tool_btn(f, x + 12, top, "back", WHITE, false, Cmd::Back);
            let title = match &self.page {
                Page::Usage => "用量概览",
                Page::Settings => "通用与位置",
                Page::Appearance => "桌宠与动效",
                Page::Display => "外观与动效",
                Page::Notifications => "通知与声音",
                Page::Connections => "会话与接入",
                Page::Project(_, _, _, true) => "新建独立会话",
                Page::Project(..) => "独立新会话",
                Page::Start(_) => "新建会话",
                Page::Detail(_) => unreachable!(),
                Page::Tasks => "会话",
            };
            f.text(Area(x + 52, top, 254, 32), title, -16, WHITE);
        }
        if !self.demo() {
            if matches!(self.page, Page::Usage | Page::Start(_) | Page::Project(..)) {
                let busy = refresh_busy(&self.snapshot, None);
                let pill = Area(x + 318, top + 2, 82, 28);
                if busy {
                    f.card(pill, 9, NEUTRAL_BG, NEUTRAL_BD);
                    f.center(pill, "刷新中…", 12, FAINT);
                } else {
                    f.card(pill, 9, SKY_BG, SKY_BD);
                    f.glyph(Area(x + 325, top + 9, 14, 14), "refresh", SKY_FG);
                    f.text(Area(x + 343, top + 2, 55, 28), "刷新全部", -12, SKY_FG);
                    f.hit(Area(x + 317, top, 84, 32), Cmd::Refresh(None));
                }
            } else if self.page == Page::Tasks {
                tool(f, x + 369, top, "plus", FAINT, Cmd::New);
            }
        }
        tool(f, x + 405, top, "pin", if self.pinned { SKY_FG } else { FAINT }, Cmd::Pin);
        tool(f, x + 441, top, "minus", FAINT, Cmd::Fold);
    }

    fn tasks(&self, f: &mut Frame, x: i32, y: i32, rows: &[&Value]) {
        let y = y + SEARCH_HEIGHT;
        if rows.is_empty() {
            let search = self.task_query.as_ref().is_some_and(|q| !q.is_empty());
            let first = filtered(&self.snapshot, 0).is_empty();
            if search || !first {
                let (message, label, action) = if search {
                    ("当前列表没有匹配的会话", "清空搜索", Cmd::ClearTaskSearch)
                } else {
                    let message = match self.tab {
                        1 => "暂无待处理事项", 2 => "暂无活跃任务", _ => "暂无会话",
                    };
                    if self.scope.is_some() {
                        (message, "全部智能体", Cmd::AllAgents)
                    } else {
                        (message, "全部会话", Cmd::Tab(0))
                    }
                };
                let card_h = if first { 196 } else { ROW - 8 };
                let card_top = y + HEAD + 4;
                f.card(Area(x + 14, card_top, W - 28, card_h), 13, TILE, BORDER_1);
                let top = card_top + (card_h - 66) / 2;
                f.center(Area(x + 24, top, W - 48, 24), message, -14, WHITE);
                f.button(Area(x + 182, top + 32, 120, 31), label, SKY, BTN, action);
                return;
            }
            f.card(Area(x + 16, y + 54, W - 32, 198), 15, TILE, BORDER_1);
            f.otter(Area(x + 211, y + 66, 60, 60));
            f.center(Area(x + 24, y + 128, W - 48, 24), "欢迎使用 AgentHub", -16, WHITE);
            let hint = if self.watching() { "等待新会话" } else { "开启本机观察以查看会话和用量" };
            f.center(Area(x + 24, y + 153, W - 48, 23), hint, 13, FAINT);
            if !self.demo() {
                let (name, cmd) = if self.watching() {
                    ("查看接入状态", Cmd::Usage)
                } else {
                    ("开启本机观察", Cmd::Watch)
                };
                f.button(Area(x + 101, y + 184, 134, 34), name, BASE, MINT, cmd);
                f.button(Area(x + 247, y + 184, 134, 34), "新建会话", WHITE, BTN, Cmd::New);
                if !self.watching() {
                    f.center(Area(x + 175, y + 221, 134, 24), "体验演示模式", 12, MUTED);
                    f.hit(Area(x + 175, y + 221, 134, 24), Cmd::Demo);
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
        self.list_items(&mut layer, rows, first);
        f.rows(Area(x + 1, y + HEAD, W - 2, height), layer, first, shift);
    }

    fn usage(&self, f: &mut Frame, x: i32, y: i32, now: u64) {
        let watch = self.watching();
        let (title, ink) = if self.demo() { ("演示数据", AMBER) }
            else if watch { ("本机观察已开启", MINT) } else { ("本机观察已关闭", MUTED) };
        f.fill(Area(x + 161, y + 22, 6, 6), 3, ink);
        f.text(Area(x + 173, y + 10, 134, 30), title, 12, FAINT);

        // Each card is a launchable integration, including clients not yet
        // detected. Local read-only agents never enter the launch list.
        let table = y + HEAD + 2 * USAGE_ROW + 4;
        let local: Vec<_> = local_usage(&self.snapshot).collect();
        f.card(Area(x + 16, table, W - 32, if local.is_empty() { 132 } else { 154 }), 13, TILE, BORDER_1);
        if !local.is_empty() {
            let line = table + 128;
            let mut detail = String::from("本机扩展 · 近期用量\r\n没有可用的模型配额接口。\r\n");
            for v in &local {
                detail.push_str(&format!("\r\n{}   ·   {} Tokens\r\n{}", s(v, "agent"), token_text(n(v, "tokens")), s(v, "hint")));
            }
            f.fill(Area(x + 30, line, W - 60, 1), 0, BORDER_SOFT);
            f.text(Area(x + 30, line, 255, 25), format!("本机扩展 · {} 个智能体", local.len()), 12, FAINT);
            f.text(Area(x + 350, line, 105, 25), "查看用量  ›", -12, SKY_FG);
            f.hit(Area(x + 17, line, W - 34, 25), Cmd::Notice(detail));
        }
        for (dx, w, label) in [(30, 131, "智能体"), (167, 66, "会话"), (240, 102, "总 Tokens"), (350, 105, "已上报费用")] {
            f.text(Area(x + dx, table, w, 28), label, -12, FAINT);
        }
        for (i, agent) in AGENTS.into_iter().enumerate() {
            let v = provider(&self.snapshot, agent);
            let left = x + 16 + (i as i32 % 2) * 231;
            let top = y + HEAD + (i as i32 / 2) * USAGE_ROW + 3;
            let card = Area(left, top, 221, USAGE_ROW - 8);
            let short = reading(v, false, now);
            let weekly = reading(v, true, now);
            let (week, current) = meter_reading(short, weekly);
            let detail = usage_detail(v, now);
            let can = v["canStart"] == true;
            let err = s(v, "usageError");
            let (state, ink) = if self.demo() { ("演示", AMBER) }
                else if !err.is_empty() { ("更新异常", AMBER) }
                else if can { ("已接入", MINT) }
                else if current.is_some() || !detail.is_empty() { ("可读", SKY) }
                else if v["detected"] == true { ("已发现", SKY) }
                else { ("未接入", MUTED) };
            f.card(card, 14, TILE, BORDER_1);
            if let Some(p) = remaining(v, week, now) {
                f.slot_ring(Area(left + 10, top + 7, 26, 26), agent, SlotOptics::idle(Some(p)));
                f.logo(Area(left + 15, top + 12, 16, 16), agent, true);
            } else {
                f.logo(Area(left + 12, top + 9, 22, 22), agent, false);
            }
            f.text(Area(left + 41, top + 6, 108, 28), agent, -14, WHITE);
            let (fg, bg, bd) = status_chip_style(ink);
            f.chip(Area(left + 150, top + 10, 59, 20), state, fg, bg, bd);

            let mut desc = format!("{agent}   ·   {state}\r\n{}\r\n\r\n", provider_hint(v, watch));
            if current.is_none() {
                desc.push_str("模型额度未知\r\n");
                f.text(Area(left + 13, top + 41, 195, 24), "暂无模型额度", -13, FAINT);
                let note = detail.lines().next().unwrap_or_else(|| {
                    if !err.is_empty() { err } else if can { "仅显示已上报的用量" } else { "查看接入说明以连接客户端" }
                });
                f.text(Area(left + 13, top + 67, 195, 22), note, 12, MUTED);
            } else {
                for (j, (q, reset)) in [(short, "resetAt"), (weekly, "weeklyResetAt")].into_iter().enumerate() {
                    let period = period(v, j > 0);
                    let label = if period == "剩余额度" { "额度" } else { period };
                    let dy = top + 36 + j as i32 * 32;
                    let color = reading_color(q);
                    f.text(Area(left + 13, dy, 51, 21), label, 11, FAINT);
                    if let Some(value) = q {
                        let reset = until(n(v, reset), now);
                        desc.push_str(&format!("{label}剩余 {}   ·   {reset}\r\n", value.label()));
                        f.text(Area(left + 65, dy, 49, 21), format!("余 {}", value.compact()), -11, color);
                        f.text(Area(left + 114, dy, 99, 21), reset, 11, MUTED);
                        if let Reading::Percent(p) = value {
                            f.fill(Area(left + 13, dy + 22, 195, 5), 2, SWITCH_OFF);
                            if p > 0 {
                                f.fill(Area(left + 13, dy + 22, (195 * p / 100).max(4), 5), 2, color);
                            }
                        }
                    } else {
                        f.text(Area(left + 65, dy, 144, 21), "—", 12, MUTED);
                    }
                }
            }
            if !detail.is_empty() {
                desc.push_str(detail);
                desc.push_str("\r\n");
            }
            let last = [short.map(|_| n(v, "quotaAt")), weekly.map(|_| n(v, "weeklyAt")),
                (!detail.is_empty()).then(|| n(v, "detailAt"))]
                .into_iter().flatten().max().unwrap_or_default();
            let freshness = match now.saturating_sub(last) / 60 {
                _ if last == 0 => String::new(),
                0 => "刚刚更新".into(),
                m @ 1..=59 => format!("{m} 分钟前更新"),
                m => format!("{} 小时前更新", m / 60),
            };
            let count = v["sessions"].as_u64().map_or_else(|| "—".into(), |q| q.to_string());
            let tokens = token_text(n(v, "tokens"));
            let amount = cost(v).unwrap_or_else(|| "—".into());
            desc.push_str(&format!(
                "会话 {count}   ·   总 Tokens {tokens}\r\n已上报费用 {amount}\r\n\r\n{}  {freshness}\r\n{err}",
                s(v, "source")
            ));
            let line = table + 28 + i as i32 * 25;
            f.fill(Area(x + 30, line, W - 60, 1), 0, BORDER_SOFT);
            f.logo(Area(x + 30, line + 5, 15, 15), agent, false);
            f.text(Area(x + 52, line, 110, 25), agent, 12, WHITE);
            f.text(Area(x + 167, line, 66, 25), count, 12, WHITE);
            f.text(Area(x + 240, line, 102, 25), tokens, 12, WHITE);
            f.text(Area(x + 350, line, 105, 25), amount, 12, WHITE);

            f.hit(card, Cmd::Notice(desc));
            if !self.demo() {
                f.text(Area(left + 13, top + 101, 77, 30), "详情  ›", -12, SKY_FG);
                let a = Area(left + 91, top + 103, 32, 26);
                let busy = refresh_busy(&self.snapshot, Some(agent));
                f.card(a, 8, BTN, BORDER_1);
                if busy {
                    f.center(a, "…", -12, FAINT);
                } else {
                    f.glyph(Area(a.0 + 9, a.1 + 6, 14, 14), "refresh", SKY_FG);
                    f.hit(Area(a.0 - 1, a.1 - 3, 34, 32), Cmd::Refresh(Some(agent)));
                }
                f.outlined_button(Area(left + 130, top + 103, 79, 26), if can { "新建会话" } else { "接入说明" },
                    SKY_FG, SKY_BG, SKY_BD, Cmd::StartWith(agent));
            } else {
                f.text(Area(left + 13, top + 101, 120, 30), freshness, 11, MUTED);
                f.text(Area(left + 160, top + 101, 55, 30), "详情  ›", -12, SKY_FG);
            }
        }
    }

    fn settings(&self, f: &mut Frame, x: i32, y: i32) {
        let desk = &self.snapshot["desktop"];
        f.card(Area(x + 16, y + 58, W - 32, 84), 12, TILE, BORDER_1);
        f.text(Area(x + 30, y + 63, 105, 30), "显示位置", -14, WHITE);
        if self.dock == Dock::Taskbar {
            f.center(Area(x + 164, y + 63, 290, 30), self.band.status(), 12, MUTED);
        }
        f.card(Area(x + 30, y + 98, 424, 32), 9, TRACK, BORDER_1);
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
            if self.dock == dock {
                f.card(a, 7, THUMB, BORDER_2);
            }
            f.center(
                a,
                label,
                if self.dock == dock { -13 } else { 13 },
                if self.dock == dock { WHITE } else { FAINT },
            );
            f.hit(a, Cmd::Dock(dock));
        }
        f.card(Area(x + 16, y + 154, W - 32, 126), 12, TILE, BORDER_1);
        for (i,(label,on,cmd)) in [
            ("本机观察", self.watching(), Cmd::Watch),
            ("桌面宠物", self.pet_on, Cmd::Pet),
            ("消息通知", !self.quiet, Cmd::Quiet),
        ].into_iter().enumerate() {
            let top = y + 154 + i as i32 * 42;
            if i > 0 { f.fill(Area(x + 30, top, 424, 1), 0, BORDER_SOFT); }
            f.text(Area(x + 30, top, 148, 42), label, 14, WHITE);
            notifications::switch(f, Area(x + 16, top, W - 32, 42), on);
            if i == 0 {
                f.text(Area(x + 178, top, 220, 42), "读取本机会话、目录和用量", 12, MUTED);
                f.hit(Area(x + 18, top + 1, 448, 40), cmd);
            } else {
                f.hit(Area(x + 18, top + 1, 284, 40), cmd.clone());
                f.hit(Area(x + 400, top + 1, 66, 40), cmd);
            }
            if i != 0 {
                let a = Area(x + 318, top + 9, 74, 24);
                f.card(a, 8, SKY_BG, SKY_BD);
                f.center(Area(x + 322, top + 9, 46, 24), "设置", -12, SKY_FG);
                f.glyph(Area(x + 368, top + 15, 12, 12), "right", SKY_FG);
                f.hit(Area(x + 302, top + 5, 98, 32), if i == 1 { Cmd::Appearance } else { Cmd::Notifications });
            }
        }
        f.text(Area(x + 22, y + 285, 146, 26), "会话接入", -12, MUTED);
        let qa = Area(x + 354, y + 286, 114, 24);
        f.card(qa, 8, SKY_BG, SKY_BD);
        f.center(Area(x + 358, y + 286, 86, 24), "问答与审批", -12, SKY_FG);
        f.glyph(Area(x + 446, y + 292, 12, 12), "right", SKY_FG);
        f.hit(Area(x + 343, y + 283, 125, 30), Cmd::Connections);
        f.card(Area(x + 16, y + 316, 452, 86), 12, TILE, BORDER_1);
        f.fill(Area(x + 30, y + 359, 424, 1), 0, BORDER_SOFT);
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
            f.text(Area(x + 30, top, 136, 31), name, 14, WHITE);
            let (s_fg, s_bg, s_bd) = status_chip_style(color);
            let pill_w = (label.chars().count() as i32 * 12 + 26).clamp(52, 86);
            let pill = Area(x + 170, top + 5, pill_w, 21);
            f.card(pill, 10, s_bg, s_bd);
            f.fill(Area(x + 178, top + 13, 5, 5), 2, color);
            f.text(Area(x + 187, top + 5, pill_w - 20, 21), label, -11, s_fg);
            if self.demo() {
                f.chip(Area(x + 358, top + 5, 92, 22), button, MUTED, NEUTRAL_BG, NEUTRAL_BD);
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
                Area(x + 266, y + 322, 82, 31),
                "重新绑定",
                SKY,
                BTN,
                Cmd::Setup("installAgy"),
            );
        }
        if !self.demo() && s(desk, "zcodePath").is_empty() {
            let area = Area(x + 266, y + 366, 82, 31);
            f.outlined_button(area, "官方远控", SKY_FG, BTN, BORDER_1, Cmd::ZRemote);
        }
        if !self.demo() && !s(desk, "zcodePath").is_empty() {
            let area = Area(x + 266, y + 366, 82, 31);
            f.outlined_button(
                area,
                if self.feedback == Some(Feedback::Path) { "已复制 ✓" } else { "复制路径" },
                if self.feedback == Some(Feedback::Path) { ALLOW_FG } else { SKY_FG },
                BTN,
                BORDER_1,
                Cmd::CopyPath,
            );
        }
        let diagnosis = s(desk, "diagnosis");
        if !diagnosis.is_empty() {
            let a = Area(x + 16, y + 408, 118, 28);
            f.outlined_button(a, "查看连接诊断", SKY_FG, BTN, BORDER_1, Cmd::Notice(diagnosis.into()));
        }
        let copy = Area(x + 350, y + 408, 118, 28);
        f.outlined_button(
            copy,
            if self.feedback == Some(Feedback::Diagnostic) { "已复制 ✓" } else { "复制诊断" },
            if self.feedback == Some(Feedback::Diagnostic) { ALLOW_FG } else { SKY_FG },
            BTN,
            BORDER_1,
            Cmd::CopyDiagnostic,
        );
        rule(f, x, y + 444);
        f.button(Area(x + 16, y + 454, 144, 32),
            if self.demo() { "退出演示" } else { "演示模式" }, WHITE, BTN, Cmd::Demo);
        f.button(Area(x + 170, y + 454, 144, 32), "隐藏到托盘", WHITE, BTN, Cmd::Hide);
        f.button(Area(x + 324, y + 454, 144, 32), "退出应用", RED, BTN, Cmd::Quit);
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
        f.card(Area(x + 16, y + 60, W - 32, 122), 14, TILE, BORDER_1);
        let area = Area(x + 36, y + 73, 96, 96);
        let sample_pose = if state == 5 { 6 } else { pose };
        if let Some(row) = playback::sample((sample_pose, 0, None), 0, false, state).0 {
            f.clip(area, row, 0);
        } else {
            f.sprite(area, sample_pose, 0);
        }
        f.text(
            Area(x + 150, y + 75, 297, 26),
            format!("{name}  ·  {label}"),
            -16,
            WHITE,
        );
        playback::badge(f, x + 150, y + 106, state);
        f.text(
            Area(x + 174, y + 103, 273, 23),
            "桌面宠物",
            13,
            MUTED,
        );
        f.button(
            Area(x + 150, y + 135, 117, 30),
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
        f.card(Area(x + 108, y + 200, 358, 34), 9, TRACK, BORDER_1);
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
                f.card(a, 7, THUMB, BORDER_2);
            }
            f.center(a, title, if active { -13 } else { 13 }, if active { WHITE } else { FAINT });
            f.hit(
                a,
                if name == "custom" && pet["hasCustom"] != true {
                    Cmd::ImportSkin
                } else {
                    Cmd::PetTheme(name)
                },
            );
        }
        f.button(Area(x+16,y+246,306,32),"浏览 AgentPet 皮肤库",SKY,BTN,Cmd::Preference("gallery",0));
        f.button(
            Area(x + 334, y + 246, 134, 32),
            "导入主题…",
            SKY,
            BTN,
            Cmd::ImportSkin,
        );
        rule(f, x, y + 294);
        f.text(Area(x + 20, y + 311, 70, 32), "动效", -14, WHITE);
        f.card(Area(x + 108, y + 310, 358, 34), 9, TRACK, BORDER_1);
        for (i, (mode, title)) in [("auto", "自动"), ("eco", "低功耗"), ("reduced", "减少动态")]
            .into_iter()
            .enumerate()
        {
            let a = Area(x + 110 + 118 * i as i32, y + 312, 116, 30);
            let active = s(pet, "mode") == mode;
            if active {
                f.card(a, 7, THUMB, BORDER_2);
            }
            f.center(a, title, if active { -13 } else { 13 }, if active { WHITE } else { FAINT });
            f.hit(a, Cmd::PetMode(mode));
        }
        f.button(
            Area(x + 16, y + 399, 294, 32),
            "外观与动效  ›",
            MINT,
            BTN,
            Cmd::Display,
        );
        let hint = match s(pet, "mode") {
            _ if self.motion.system_reduced => "Windows 已关闭动画，桌宠保持静止。",
            "reduced" => "关闭动画，仍会显示任务状态和待办角标。",
            _ if self.motion.system_eco => "Windows 已启用节电，仅保留简短的提醒和完成动作。",
            "eco" => "桌宠仅保留简短的提醒和完成动作。",
            _ => "空闲 45 秒后休眠。",
        };
        f.text(Area(x + 20, y + 352, W - 40, 25), hint, 13, FAINT);
        f.button(
            Area(x + 334, y + 399, 134, 32),
            "恢复默认",
            WHITE,
            BTN,
            Cmd::ResetSkin,
        );
    }

    fn start(&self, f: &mut Frame, x: i32, y: i32, agent: &'static str) {
        let info = provider(&self.snapshot, agent);
        if matches!(self.page, Page::Project(_, _, _, true)) && info["canStart"] == true {
            return self.review_context(f, x, y, agent);
        }
        let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs();
        let step = |frame: &mut Frame, dy, number: &str, title: &str| {
            let tag = Area(x + 17, y + dy + 3, 19, 19);
            frame.fill(tag, 9, SKY_BG);
            frame.center(tag, number, -12, SKY_FG);
            frame.text(Area(x + 43, y + dy, 118, 25), title, -14, WHITE);
        };
        step(f, 53, "1", "选择智能体");
        f.text(Area(x + 171, y + 53, 292, 25), "使用本机登录的账号，发送可能消耗额度", 12, MUTED);
        for (i, item) in AGENTS.into_iter().enumerate() {
            let active = item == agent;
            let v = provider(&self.snapshot, item);
            let left = x + 16 + i as i32 * 115;
            let a = Area(left, y + 83, 107, 68);
            let available = v["canStart"] == true;
            f.card(a, 12, if active { SKY_BG } else { TILE }, if active { SKY } else { BORDER_1 });
            f.logo(Area(left + 45, y + 89, 17, 17), item, false);
            if active {
                f.glyph(Area(left + 84, y + 90, 14, 14), "check", SKY_FG);
            }
            f.center(Area(left + 3, y + 106, 101, 21), item, -13, if available { WHITE } else { FAINT });
            let (week, q) = meter_reading(reading(v, false, now), reading(v, true, now));
            let (label, color) = if !available {
                ("接入说明".into(), MUTED)
            } else if let Some(value) = q {
                (format!("{} 余 {}", period(v, week), value.compact()), reading_color(q))
            } else {
                ("可启动".into(), MINT)
            };
            f.center(Area(left + 4, y + 126, 99, 19), label, 11, color);
            f.hit(a, Cmd::StartWith(item));
        }
        if info["canStart"] != true {
            f.text(Area(x + 20, y + 169, W - 40, 28), format!("{agent} 暂不可用"), -16, WHITE);
            f.card(Area(x + 16, y + 206, W - 32, 110), 12, TILE, BORDER_1);
            f.detail = Some((Area(x + 30, y + 217, W - 60, 88),
                format!("{}\r\n\r\n{}", provider_hint(info, self.watching()), s(info, "usageError"))));
            f.text(Area(x + 20, y + 325, W - 40, 23), "安装并登录客户端后，点击上方「刷新全部」。", 13, FAINT);
            f.button(Area(x + 16, y + 361, 145, 34), "查看用量与接入", SKY_FG, BTN, Cmd::Usage);
            if !self.watching() {
                f.button(Area(x + 334, y + 361, 134, 34), "开启本机观察", WHITE, BTN, Cmd::Watch);
            }
            return;
        }

        step(f, 161, "2", "工作目录");
        f.outlined_button(Area(x + 364, y + 158, 104, 29), "选择文件夹…", SKY_FG, SKY_BG, SKY_BD, Cmd::Browse);
        let path = self.selected_cwd();
        let caption = if path.is_empty() { "请选择可信的项目目录" } else { path };
        f.card(Area(x + 16, y + 193, W - 32, 48), 12, TILE, BORDER_1);
        f.detail = Some((Area(x + 29, y + 199, W - 58, 36), caption.to_owned()));
        let projects = if matches!(self.page, Page::Start(_)) { recent_projects(&self.snapshot) } else { Vec::new() };
        let offset = if projects.is_empty() { 0 } else { 34 };
        if !projects.is_empty() {
            f.text(Area(x + 19, y + 246, 45, 26), "最近", 12, FAINT);
            for (i, folder) in projects.into_iter().enumerate() {
                let name = folder.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(folder);
                let selected = path.eq_ignore_ascii_case(folder);
                let a = Area(x + 65 + i as i32 * 136, y + 246, 131, 26);
                f.card(a, 8, if selected { SKY_BG } else { BTN }, if selected { SKY_BD } else { BORDER_1 });
                f.center(Area(a.0 + 6, a.1, a.2 - 12, a.3), name, 12, if selected { SKY_FG } else { FAINT });
                f.hit(a, Cmd::ProjectFolder(folder.to_owned()));
            }
        }
        step(f, 248 + offset, "3", "任务提示词");
        let hint = if matches!(self.page, Page::Project(..)) {
            "独立新会话，不包含原对话"
        } else {
            "描述目标、限制和期望结果"
        };
        f.text(Area(x + 171, y + 248 + offset, 285, 25), hint, 12, FAINT);
        f.card(Area(x + 16, y + 279 + offset, W - 32, 153 - offset), 14, INPUT, BORDER_2);
        f.input = Some(Area(x + 29, y + 289 + offset, W - 58, 94 - offset));
        f.text(Area(x + 30, y + 391, 288, 32), "Enter 发送    Shift + Enter 换行", 12, MUTED);
        send_button(f, x + 329, y + 391, "创建并发送", Cmd::Send(self.page.clone()));
    }

    fn footer(&self, f: &mut Frame, x: i32, y: i32) {
        let list = self.page == Page::Tasks;
        rule(f, x, y);
        let setting = matches!(self.page, Page::Settings | Page::Appearance | Page::Notifications | Page::Display);
        let msg = if self.error.is_empty() {
            if self.demo() { "" } else { s(&self.snapshot, "notice") }
        } else {
            &self.error
        };
        let watch = msg.is_empty() && !self.watching() && !self.demo()
            && matches!(self.page, Page::Tasks | Page::Usage);
        let labels = list && self.preview.is_none() && msg.is_empty() && !watch;
        f.glyph(Area(x + 20, y + 13, 17, 17), "gear", if setting { SKY_FG } else { FAINT });
        if labels {
            f.text(Area(x + 44, y + 6, 38, 32), "设置", 13, FAINT);
        }
        f.hit(Area(x + 12, y + 6, if labels { 74 } else { 34 }, 32), Cmd::Settings);
        if let Some(name) = self.preview {
            let now = std::time::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_secs();
            self.preview_quota(f, x + 37, y, name, now);
            tool_btn(f, x + 437, y + 6, "stats", FAINT, false, Cmd::Usage);
            return;
        }
        if !msg.is_empty() {
            let a = Area(x + 54, y + 7, 332, 30);
            f.text(a, msg, 12, if self.error.is_empty() { FAINT } else { DENY_FG });
            f.hit(a, Cmd::Notice(msg.into()));
        } else if watch {
            let chip = Area(x + 52, y + 9, 102, 26);
            f.outlined_button(chip, "开启本机观察", ALLOW_FG, ALLOW_BG, ALLOW_BD, Cmd::Watch);
        }
        if self.page == Page::Usage {
            tool_btn(f, x + 441, y + 6, "back", WHITE, false, Cmd::AllAgents);
        } else {
            f.glyph(Area(x + 405, y + 13, 17, 17), "stats", FAINT);
            f.text(Area(x + 429, y + 6, 39, 32), "用量", 13, FAINT);
            f.hit(Area(x + 394, y + 6, 78, 32), Cmd::Usage);
        }
    }

    fn chat_editor(&self, f: &mut Frame, x: i32, y: i32, key: &Target, lines: i32, can_send: bool) -> Area {
        let height = editor_height(lines);
        f.card(Area(x + 16, y, W - 32, height), 16, CHAT_INPUT, 0x363639 | RESOLVED);
        f.input = Some(Area(x + 31, y + 12, W - 62, height - 54));

        let bottom = y + height - 39;
        let menu = Area(x + 24, bottom, 100, 32);
        f.center(Area(menu.0 + 2, bottom, 75, 32), self.chat_avatar().label(), 12, WHITE);
        f.glyph(Area(menu.0 + 78, bottom + 10, 13, 13), "down", FAINT);
        f.hit(menu, Cmd::ChatAvatarMenu(key.clone()));
        if can_send {
            let ready = self.has_draft();
            let action = Area(x + W - 56, bottom - 1, 32, 32);
            f.fill(action, 16, if ready { ON_COLOR } else { 0x4a4a4e | RESOLVED });
            f.glyph(Area(action.0 + 6, action.1 + 6, 20, 20), "send",
                if ready { ON_PRIMARY } else { 0xa0a0a5 | RESOLVED });
            if ready {
                f.hit(Area(action.0 - 4, action.1 - 4, 40, 40), Cmd::Send(self.page.clone()));
            }
        }
        Area(menu.0 + menu.2 + 5, bottom, W - if can_send { 197 } else { 159 }, 32)
    }

    fn local_composer_form(&self, f: &mut Frame, x: i32, y: i32, k: &Target, t: &Value, lines: i32) {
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
            "免插件可答题、审批或追加指令。\n现在可切回 ZCode，选择原任务粘贴发送。"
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
        let can_send = !zcode && (can_edit(t) || matches!(s(t, "relay"), "agyCheck" | "agyChecking"));
        f.reply_hint = if zcode {
            "写草稿，切回 ZCode 后在原任务粘贴…".into()
        } else if can_send {
            format!("向 {} 发送消息…", s(t, "agent"))
        } else {
            "写好回复后，复制到原窗口…".into()
        };
        let mut note = self.chat_editor(f, x, y, k, lines, can_send);
        if z_draft {
            let settings = Area(note.0 + note.2 - 44, note.1, 44, note.3);
            f.center(settings, "设置", 12, SKY_FG);
            f.hit(settings, Cmd::Settings);
            note.2 -= 46;
            if connected {
                f.button(Area(note.0 + note.2 - 80, note.1 + 2, 80, note.3 - 4),
                    if self.feedback == Some(Feedback::Checking) { "核对中…" } else { "重新核对" },
                    SKY, BTN, Cmd::Recheck(k.clone()));
                note.2 -= 84;
            }
        }
        let label = if !error.is_empty() {
            error.replace('\n', " ")
        } else if can_send {
            "发送时核对原会话".into()
        } else {
            "只读 · 复制到原窗口发送".into()
        };
        f.text(note, label, 12, if error.is_empty() { FAINT } else { AMBER });
        f.hit(note, Cmd::Notice(hint.into()));
        let row = y + editor_height(lines) + 8;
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
        if !self.demo() && can_copy_context(&self.snapshot, t) {
            let button = Area(x + 306, row, 153, 31);
            f.outlined_button(button, self.context_label(k), SKY_FG, SKY_BG, SKY_BD, Cmd::WithContext(k.clone()));
            if t["agyOrigin"] == "app" {
                f.button(Area(x + 205, row, 93, 31), "设置接入", WHITE, BTN, Cmd::Settings);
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
            items.push(("聊天头像…".into(), Cmd::ChatAvatarMenu(key.clone())));
        }
        if !self.demo() {
            let new = if can_copy_context(&self.snapshot, t) {
                (self.context_label(key), Cmd::WithContext(key.clone()))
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
        let chat = resolve(&self.snapshot, key).is_some_and(|t| shows_history(self, t));
        if chat {
            f.fill(Area(x, y, W, ph), PANEL_RADIUS, CHAT_BASE);
        }
        tool_btn(f, x + 14, y + 14, "back", WHITE, false, Cmd::Back);
        let Some(t) = resolve(&self.snapshot, key) else {
            f.text(
                Area(x + 20, y + 66, W - 40, 28),
                "此请求已更新或结束。请返回查看最新任务。",
                14,
                WARN_FG,
            );
            if self.drafts.contains_key(&self.page) || self.bound.as_ref() == Some(&self.page) {
                f.text(
                    Area(x + 20, y + 102, W - 40, 24),
                    "草稿未发送，可在这里复制。",
                    12,
                    FAINT,
                );
                f.card(Area(x + 16, y + 133, W - 32, 80), 12, INPUT, BORDER_2);
                f.input = Some(Area(x + 28, y + 146, W - 56, 54));
            }
            return;
        };
        let relay = s(t, "relay");
        let editable = can_draft(t);
        let mut top = y + DETAIL_HEAD;
        tool_btn(f, x + W - 48, y + 14, "more", WHITE, false, Cmd::DetailMenu(key.clone()));

        // Hovering a meter temporarily replaces the header only. This leaves
        // the native editor, caret, selection, and scroll position untouched.
        if let Some(name) = self.preview {
            let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs();
            self.preview_quota(f, x + 55, y + 8, name, now);
            f.hit(Area(x + 55, y + 8, 347, 44), Cmd::Usage);
        } else {
            let visual = attention::display_state(t, &self.alerts);
            let (state, ink) = if visual == attention::AgentState::Unread {
                ("未读回复", visual.palette().hex | RESOLVED)
            } else {
                let (label, color, _) = status(t);
                (label, color)
            };
            let feedback = match self.feedback {
                Some(Feedback::Markdown) => "已复制",
                Some(Feedback::Saved) => "已保存",
                _ if t["historyLoading"] == true => "读取中…",
                _ if chat && self.chat.source => "原文",
                _ => state,
            };
            let history_link = pending(t) && !chat && !history(t).is_empty();
            let target = Area(x + 330, y + 14, 102, 32);
            let right = if history_link {
                f.outlined_button(Area(x + 344, y + 16, 82, 28), "历史消息", SKY_FG, SKY_BG, SKY_BD, Cmd::HistoryView(key.clone()));
                336
            } else if !self.demo() && (chat || !pending(t)) && origin_control(f, target, t) {
                326
            } else {
                426
            };
            let (fg, bg, bd) = if matches!(self.feedback, Some(Feedback::Markdown | Feedback::Saved)) {
                (ALLOW_FG, ALLOW_BG, ALLOW_BD)
            } else if feedback == state {
                status_chip_style(ink)
            } else {
                (FAINT, NEUTRAL_BG, NEUTRAL_BD)
            };
            let wave = feedback == state && visual == attention::AgentState::Running;
            let chip = if wave { 34 } else if feedback.chars().count() >= 4 { 72 } else { 58 };
            let badge = Area(x + right - chip, y + 18, chip, 24);
            if wave {
                running_chip(f, badge, ink);
            } else {
                f.chip(badge, feedback, fg, bg, bd);
            }
            let agent = s(t, "agent");
            let project = s(t, "project").trim();
            let source = if project.is_empty() || project == headline(t) || project == agent {
                agent.to_owned()
            } else {
                format!("{agent} · {project}")
            };
            f.logo(Area(x + 55, y + 18, 24, 24), agent, false);
            let width = right - chip - 100;
            f.text(Area(x + 92, y + 9, width, 23), headline(t), -15, WHITE);
            f.text(Area(x + 92, y + 32, width, 19), source, 12, FAINT);
        }
        if chat {
            f.fill(Area(x + 16, y + DETAIL_HEAD - 8, W - 32, 1), 0, 0x303034 | RESOLVED);
        } else {
            rule(f, x, y + DETAIL_HEAD - 8);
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
            f.chat = Some(Area(x + 18, top, W - 36, end - top - 9));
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
            f.card(Area(x + 16, top, W - 32, body_h + 18), 13, TILE, BORDER_1);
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
            self.local_composer_form(f, x, form, key, t, lines);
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
            let note = self.chat_editor(f, x, form, key, lines, true);
            let label = if hint_color == AMBER {
                hint
            } else {
                match relay {
                    "sending" => "正在发送…",
                    "verifying" | "agyChecking" => "正在核对原会话…",
                    "queue" => "本轮结束后发送",
                    "delivered" => "已送达",
                    "desktop" => "原窗口",
                    _ if verify_command(t).is_some() => "发送时核对原会话",
                    _ => "当前会话",
                }
            };
            f.text(note, label, 12, hint_color);
            f.hit(note, Cmd::Notice(hint.into()));
            f.reply_hint = if t["status"] == "running" {
                "补充指令…".into()
            } else {
                format!("向 {} 发送消息…", s(t, "agent"))
            };
        } else {
            f.text(Area(x + 24, form + 6, W - 48, 34), hint, 13, hint_color);
        }
    }
}

const DETAIL_HEAD: i32 = 66;
fn editor_height(lines: i32) -> i32 {
    96 + (lines - 2).max(0) * 22
}

fn shows_history(app: &App, t: &Value) -> bool {
    !history(t).is_empty() && (app.reading || !pending(t))
}

fn form_height(t: &Value, lines: i32) -> i32 {
    if t["delivery"] == "pending" {
        60
    } else if local_composer(t) {
        editor_height(lines) + 51
    } else if can_draft(t) {
        editor_height(lines) + 16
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
        f.fill(Area(0, 0, 168, HEIGHT), 0, TRACK);
        f.fill(Area(167, 0, 1, HEIGHT), 0, BORDER_1);
        f.text(Area(21, 14, 135, 34), "AgentHub", -19, WHITE);
        let pages = [
            ("通用", "gear", 0x636366),
            ("外观与动效", "sliders", 0x0a84ff),
            ("弹窗与聊天", "bubble", 0x5ac8fa),
            ("通知与声音", "bell", 0x30d158),
            ("桌面宠物", "pet", 0xff9f0a),
            ("会话与接入", "pulse", 0xbf5af2),
            ("快捷键与关于", "question", 0x5e5ce6),
        ];
        let tab = self.prefs.tab.min(pages.len() - 1);
        for (i, (label, icon, tint)) in pages.into_iter().enumerate() {
            let y = 63 + i as i32 * 44;
            let a = Area(10, y, 148, 39);
            let active = i == tab;
            if active {
                f.card(a, 10, SELECTED, BORDER_2);
            }
            f.fill(Area(19, y + 8, 24, 24), 7, tint | RESOLVED);
            f.glyph(Area(23, y + 12, 16, 16), icon, ON_COLOR);
            f.text(Area(52, y, 103, 39), label, if active { -14 } else { 14 }, if active { WHITE } else { FAINT });
            f.hit(a, Cmd::Preference("section", i));
        }
        f.fill(Area(18, 477, 132, 1), 0, BORDER_SOFT);
        let (status, color) = if self.demo() { ("演示模式", AMBER) }
            else if self.watching() { ("本机观察已开启", MINT) } else { ("本机观察已关闭", MUTED) };
        f.fill(Area(21, 500, 7, 7), 4, color);
        f.text(Area(36, 490, 127, 27), status, 12, FAINT);
        f.text(Area(21, 518, 132, 23), concat!("v", env!("CARGO_PKG_VERSION")), 12, MUTED);
        let title = if tab == 4 && gallery::active() {
            "桌面宠物与图库"
        } else if tab == 4 && studio::more() {
            "动作与功耗"
        } else {
            pages[tab].0
        };
        f.text(Area(191, 14, 265, 34), title, -19, WHITE);
        if matches!(tab, 1 | 2) && self.prefs.color_editor.is_none() {
            let reset = preferences::RESET_SLIDERS;
            f.card(Area(reset.0 + 2, reset.1 + 3, reset.2 - 4, reset.3 - 6), 8, SKY_BG, SKY_BD);
            f.center(reset, "重置滑块", -12, SKY_FG);
            f.hit(reset, Cmd::Preference("reset-sliders", tab));
        }
        for a in [MINIMIZE, CLOSE] {
            f.card(Area(a.0 + 4, a.1 + 4, a.2 - 8, a.3 - 8), 8, TILE, BORDER_1);
        }
        f.fill(Area(MINIMIZE.0 + 13, MINIMIZE.1 + 18, 12, 1), 0, FAINT);
        f.glyph(Area(CLOSE.0 + 11, CLOSE.1 + 10, 16, 16), "close", FAINT);
        f.hit(MINIMIZE, Cmd::Preference("minimize", 0));
        f.hit(CLOSE, Cmd::Preference("close", 0));
        match tab {
            0 => self.settings(&mut f, 174, 4),
            1 => self.display_preferences(&mut f, 174, 4),
            2 => self.popup_preferences(&mut f),
            3 => self.notification_settings(&mut f, 174, 4),
            4 if gallery::active() => gallery::paint(&mut f),
            4 if studio::more() => {
                self.appearance(&mut f, 174, 22);
                studio::tools(&mut f);
            }
            4 => studio::paint(&mut f, self.pet_on, self.mode() == kinetics::Mode::Auto),
            5 => self.connections(&mut f, 174, 4),
            _ => self.shortcuts(&mut f),
        }
        if !self.error.is_empty() {
            let a = if tab == 4 && gallery::active() {
                f.fill(Area(194, 506, 443, 34), 9, BASE);
                Area(205, 507, 421, 32)
            } else { Area(191, 533, 448, 24) };
            f.text(a, &self.error, 12, RED);
            f.hit(a, Cmd::Notice(self.error.clone()));
        }
        f
    }

    fn popup_preferences(&self, f: &mut Frame) {
        for (y, title, rows) in [(60, "窗口缩放", 1), (153, "展开与收起", 3), (350, "聊天与动效", 2)] {
            f.text(Area(192, y, 245, 24), title, -13, FAINT);
            f.card(Area(190, y + 28, 452, rows * 50), 13, TILE, BORDER_1);
            for i in 1..rows {
                f.fill(Area(204, y + 28 + i * 50, 424, 1), 0, BORDER_SOFT);
            }
        }
        for (y, control, label) in [
            (88, Slider::Scale, "悬浮窗大小"),
            (181, Slider::Enter, "悬停预览"),
            (231, Slider::Leave, "移出收起"),
            (281, Slider::Dismiss, "完成后收起"),
        ] {
            f.text(Area(204, y, 110, 50), label, 14, WHITE);
            control.paint(self, f, Area(190, y, 452, 50));
        }
        f.text(Area(204, 378, 150, 50), "聊天头像", 14, WHITE);
        notifications::segments(
            f, Area(190, 378, 452, 50), &chat::Avatar::ALL.map(chat::Avatar::label),
            self.chat_avatar() as usize, |i| Cmd::Preference("appearance-local", 30 + i),
        );
        let label = match self.prefs.values[7] {
            0 => "关闭",
            2 => "完整动效",
            _ => "跟随系统",
        };
        f.text(Area(204, 428, 240, 50), "悬浮窗动效", 14, WHITE);
        f.center(Area(534, 428, 100, 50), format!("{label}  ›"), 14, FAINT);
        f.hit(Area(190, 428, 452, 50), Cmd::Display);
        let hint = self.hud_motion_reason().unwrap_or("在外观设置中点按不同状态，可预览对应的流光。");
        f.text(Area(192, 490, 448, 26), hint, 12, MUTED);
    }

    fn shortcuts(&self, f: &mut Frame) {
        f.card(Area(190, 62, 452, 72), 13, TILE, BORDER_1);
        f.text(Area(206, 70, 236, 29), "AgentHub", -18, WHITE);
        f.text(Area(206, 99, 360, 24), "Windows  ·  本机会话与任务助手", 13, FAINT);
        f.chip(Area(542, 86, 84, 24), concat!("v", env!("CARGO_PKG_VERSION")), SKY_FG, SKY_BG, SKY_BD);
        f.text(Area(192, 145, 415, 26), "悬浮窗获得焦点时可用", -13, FAINT);
        let bindings = [
            ("搜索会话列表", "Ctrl + F"),
            ("逐行滚动会话列表", "↑  ↓"),
            ("会话列表翻页", "PgUp  PgDn"),
            ("新建会话", "Ctrl + N"),
            ("打开用量概览", "Ctrl + U"),
            ("在用量页刷新全部", "Ctrl + R"),
            ("发送输入框中的消息", "Enter"),
            ("在输入框换行", "Shift + Enter"),
            ("切换焦点", "Tab"),
            ("返回上级或收起悬浮窗", "Esc"),
        ];
        let row = 35;
        f.card(Area(190, 176, 452, bindings.len() as i32 * row), 13, TILE, BORDER_1);
        for (i, (action, key)) in bindings.into_iter().enumerate() {
            let top = 176 + i as i32 * row;
            if i > 0 {
                f.fill(Area(204, top, 424, 1), 0, BORDER_SOFT);
            }
            f.text(Area(205, top, 298, row), action, 14, WHITE);
            let width = key.chars().count() as i32 * 7 + 26;
            let keycap = Area(626 - width, top + (row - 25) / 2, width, 25);
            f.card(keycap, 7, BTN, BORDER_2);
            f.center(keycap, key, -12, FAINT);
        }
    }
}
