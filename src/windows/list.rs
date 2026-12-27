//! Card scrolling is local to the task list. It never requests a fresh model,
//! sends a reply, or changes the order of the actual decision queue.
use super::*;
use std::time::Instant;

/// A primary touch or left-button press starts as a tap. Once it pans,
/// releasing over the original card or link must never activate it.
pub(super) struct ListPan {
    start: i32,
    units: Option<i32>,
}

impl ListPan {
    pub(super) fn new(y: i32) -> Self {
        Self { start: y, units: None }
    }

    pub(super) fn update(&mut self, y: i32, dpi: i32) -> Option<i16> {
        let distance = y - self.start;
        if self.units.is_none() && distance.abs() < px(dpi, 5) {
            return None;
        }
        // Convert the cumulative distance so small moves on a high-DPI
        // screen do not get rounded away one event at a time.
        let units = distance * 120 / px(dpi, TASK_ROW_HEIGHT).max(1);
        let delta = units - self.units.replace(units).unwrap_or(0);
        Some(delta.clamp(i16::MIN as i32, i16::MAX as i32) as i16)
    }
}

impl App {
    pub(super) fn searching_tasks(&self) -> bool {
        self.page == Page::Tasks && self.task_query.is_some()
    }

    pub(super) unsafe fn clear_task_search(&mut self) {
        if self.task_query.take().is_some() {
            SetWindowTextW(self.search_edit, wide("").as_ptr());
            self.reset_list();
        }
    }

    pub(super) unsafe fn update_task_search(&mut self) {
        if !self.expanded || self.hidden || !self.searching_tasks() || SEARCH_COMPOSING.get() {
            return;
        }
        let next = read_text(self.search_edit).trim().to_lowercase();
        if self.task_query.as_ref() != Some(&next) {
            self.task_query = Some(next);
            self.reset_list();
            self.focused = None;
            self.refresh();
        }
    }

    pub(super) fn matching_tasks(&self) -> impl Iterator<Item = &Value> {
        sessions(&self.snapshot).iter().filter(|r| {
            if !visible_session(&self.snapshot, r) { return false; }
            let visible = match self.tab {
                1 => self.alerts.needs_attention(r),
                2 => r["status"] == "running",
                _ => true,
            };
            visible && task_matches(r, self.scope, self.task_query.as_deref())
        })
    }

    pub(super) fn task_rows(&self) -> Vec<&Value> {
        let mut rows: Vec<_> = self.matching_tasks().collect();
        self.alerts.arrange(&mut rows, self.grouping, &self.task_order);
        rows
    }

    pub(super) fn scope_list(&mut self, name: Option<&'static str>) {
        self.scope = name;
        let rows = || {
            sessions(&self.snapshot)
                .iter()
                .filter(|r| visible_session(&self.snapshot,r))
                .filter(|r| task_matches(r, name, self.task_query.as_deref()))
        };
        self.tab = if rows().any(|r| self.alerts.needs_attention(r)) {
            1
        } else if rows().any(|r| r["status"] == "running") {
            2
        } else {
            0
        };
        unsafe {
            self.reset_list();
        }
    }
    pub(super) fn option(&self, key: &str) -> usize {
        self.snapshot["pet"]["display"][key]
            .as_u64()
            .unwrap_or(match key {
                "notch" | "dots" | "leave" | "breath_size" | "breath_when" => 1,
                _ => 0,
            })
            .min(4) as usize
    }
    pub(super) fn remember_list(&mut self) {
        self.task_order = self
            .task_rows()
            .iter()
            .enumerate()
            .map(|(index, row)| (s(row, "id").to_owned(), index))
            .collect();
    }

    pub(super) unsafe fn stop_list(&mut self) {
        if self.scroll.moving() {
            KillTimer(self.hwnd, LIST_ANIM);
            self.scroll.stop();
        }
    }
    pub(super) unsafe fn reset_list(&mut self) {
        self.stop_list();
        self.task_order.clear();
        self.scroll = scroll::Scroll::default();
    }

    pub(super) unsafe fn list_wheel(&mut self, delta: i16) {
        if self.press.is_none() {
            self.scroll_list(delta, self.hud_motion_enabled());
        }
    }

    pub(super) unsafe fn list_key(&mut self, key: u16) -> bool {
        if self.press.is_some() || self.hidden || !self.expanded || self.page != Page::Tasks {
            return false;
        }
        let rows = match key {
            VK_UP => 1,
            VK_DOWN => -1,
            VK_PRIOR => scroll::VISIBLE as i16,
            VK_NEXT => -(scroll::VISIBLE as i16),
            _ => return false,
        };
        self.pan_list(rows * 120);
        true
    }

    pub(super) unsafe fn pan_list(&mut self, delta: i16) {
        self.scroll_list(delta, false);
    }

    unsafe fn scroll_list(&mut self, delta: i16, smooth: bool) {
        if self.hidden || !self.expanded || self.page != Page::Tasks
            || self.motion.panel.moving() || delta == 0 {
            return;
        }
        if self.task_order.is_empty() {
            self.remember_list();
        }
        let before = (self.scroll.first(), self.scroll.shift());
        let was = self.scroll.moving();
        self.scroll.wheel(Instant::now(), delta, self.task_order.len(), smooth);
        if !was && self.scroll.moving() && SetTimer(self.hwnd, LIST_ANIM, 10, None) == 0 {
            self.scroll.finish();
        }
        if was && !self.scroll.moving() {
            KillTimer(self.hwnd, LIST_ANIM);
        }
        if before != (self.scroll.first(), self.scroll.shift()) {
            self.paint_list();
        }
    }

    pub(super) unsafe fn list_tick(&mut self, now: Instant) {
        if !self.scroll.moving() {
            KillTimer(self.hwnd, LIST_ANIM);
            return;
        }
        if self.hidden || !self.expanded || self.page != Page::Tasks || self.press.is_some() {
            self.stop_list();
            return;
        }
        let before = (self.scroll.first(), self.scroll.shift());
        self.scroll.sample(now);
        if !self.scroll.moving() {
            KillTimer(self.hwnd, LIST_ANIM);
        }
        if before != (self.scroll.first(), self.scroll.shift()) {
            self.paint_list();
        }
        if !self.scroll.moving() {
            let mut pt = cursor();
            if WindowFromPoint(pt) == self.hwnd && ScreenToClient(self.hwnd, &mut pt) != 0 {
                VIEW.with(|v| {
                    let mut frame = v.borrow_mut();
                    let hit = frame.at(pt.x, pt.y);
                    frame.set_hover(self.hwnd, hit);
                });
            }
        }
    }

    unsafe fn paint_list(&mut self) {
        self.focused = None;
        let cached = VIEW.with(|view| {
            let mut f = view.borrow_mut();
            f.set_hover(self.hwnd, None);
            if f.focus.take().is_some() {
                invalidate(self.hwnd);
            }
            f.shift_rows(self.hwnd, self.scroll.first(), self.scroll.shift())
        });
        if !cached {
            // Only crossing a row boundary needs a new set of visible cards.
            self.refresh();
        }
        // Commit these pixels before accepting a new pointer-down.
        UpdateWindow(self.hwnd);
    }
}

impl App {
    // Replay pointer travel on the real HWND. A model-only test misses
    // repaints caused by moving between the card and its nested action.
    unsafe fn smoke_list_pointer(&mut self, row: &Value, second: &Value) -> bool {
        let pinned = self.pinned;
        self.pinned = false;
        self.reset_list();
        self.refresh();
        let hwnd = self.hwnd;
        let first = Cmd::Open(target(row));
        let next = Cmd::Open(target(second));
        let jump = Cmd::Jump(native_link(row).unwrap());
        let meter = Cmd::Tab(1);
        let rect = |cmd: &Cmd| VIEW.with(|v| {
            let f = v.borrow();
            f.hits.iter().rev().find(|(_, c)| c == cmd).map(|(a, _)| a.scaled(f.dpi))
        });
        let (Some(a), Some(b), Some(link), Some(icon)) =
            (rect(&first), rect(&next), rect(&jump), rect(&meter))
        else { return smoke_failure() };
        let geometry = || VIEW.with(|v| {
            let f = v.borrow();
            (f.panel, f.hits.clone())
        });
        let before = geometry();
        let msg = |message, x: i32, y: i32| MSG {
            hwnd, message, lParam: (x | (y << 16)) as isize, ..MSG::default()
        };
        let over = |cmd: &Cmd| VIEW.with(|v| {
            let f = v.borrow();
            f.hover.map(|i| &f.hits[i].1) == Some(cmd)
        });
        let x = (a.left + a.right) / 2;
        let y = (a.top + a.bottom) / 2;
        let ix = (icon.left + icon.right) / 2;
        let iy = (icon.top + icon.bottom) / 2;
        self.handle(&msg(WM_MOUSEMOVE, ix, iy));
        self.handle(&msg(WM_MOUSEHOVER, ix, iy));
        if !over(&meter) || self.page != Page::Tasks || self.scope.is_some() || self.tab != 2 {
            return smoke_failure();
        }
        self.handle(&msg(WM_MOUSEMOVE, x, y));
        if !over(&first) || geometry() != before || a.bottom != b.top {
            return smoke_failure();
        }
        redraw_panel(hwnd);
        let lx = (link.left + link.right) / 2;
        let ly = (link.top + link.bottom) / 2;
        for _ in 0..12 {
            for (cx, cy, cmd) in [(lx, ly, &jump), (x, ly, &first), (x, a.bottom - 1, &first),
                                  (x, b.top, &next), (x, b.top + 1, &next), (x, y, &first)] {
                self.handle(&msg(WM_MOUSEMOVE, cx, cy));
                if !over(cmd) || GetUpdateRect(hwnd, null_mut(), 0) != 0 {
                    return smoke_failure();
                }
            }
        }
        self.pinned = pinned;
        self.reset_list();
        if geometry() != before || self.motion.panel.moving() {
            return smoke_failure();
        }
        eprintln!("AgentHub list hover: 72 pointer moves, zero invalidations, stable filter and hit map");
        true
    }

    // No provider calls, fixture data is rendered directly into offscreen
    // frames. A header filter must stay reachable at fractional DPI even
    // while the session footer displays a notice.
    unsafe fn smoke_scoped_list(&mut self) -> bool {
        let snapshot = self.snapshot.clone();
        let (scope, tab, dock) = (self.scope, self.tab, self.dock);
        let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs();
        let row = json!({
            "id":"fixture-01", "request":"q1", "agent":"Codex", "project":"new-chat",
            "status":"running", "title":"排查问题原因", "summary":"正在检查音频设备的连接状态",
            "canOpen":true, "nativeKey":"fixture-only", "updated":now
        });
        let second = json!({
            "id":"fixture-02", "agent":"Antigravity", "status":"running", "project":"设计系统",
            "title":"检查组件库 **@example/ui**", "summary":"正在核对按钮的字号与间距",
            "step":3, "total":5, "updated":now.saturating_sub(120)
        });
        self.snapshot = json!({
            "sessions":[row, second], "watching":true,
            "pet":{"id":"fixture-01", "request":"q1", "state":"running"}
        });
        self.tab = 2;
        self.scope = Some("Codex");
        let mut passed = true;
        for position in [Dock::Free, Dock::Top, Dock::Taskbar, Dock::Left, Dock::Right] {
            self.dock = position;
            for dpi in [96, 120, 144, 192] {
                let f = self.layout(dpi);
                for command in [
                    Cmd::Tab(0), Cmd::Tab(1), Cmd::Tab(2), Cmd::AllAgents, Cmd::TaskSearch, Cmd::New,
                    Cmd::Pin, Cmd::Fold, Cmd::Usage, Cmd::Settings,
                    Cmd::Group(GroupMode::Agent), Cmd::Group(GroupMode::Status),
                    Cmd::Open(target(&row)), Cmd::Jump(native_link(&row).unwrap()),
                ] {
                    passed &= f.hits.iter().any(|(area, c)| {
                        c == &command && f.at(px(dpi, area.0 + area.2 / 2), px(dpi, area.1 + area.3 / 2))
                            .is_some_and(|i| f.hits[i].1 == command)
                    });
                }
            }
        }
        self.scope = None;
        self.task_query = Some("组件库".to_owned());
        let matched = self.layout(144);
        // Search only exposes matching sessions. The collapsed strip has no live hits here.
        let panel_opens = |session: &Value| {
            let open = Cmd::Open(target(session));
            matched.hits.iter().any(|(area, cmd)| {
                *cmd == open && matched.panel.is_some_and(|panel| {
                    panel.contains(area.0 + area.2 / 2, area.1 + area.3 / 2)
                })
            })
        };
        passed &= matched.input.is_some()
            && self.task_rows() == vec![&second]
            && matched.hits.iter().any(|(_, c)| *c == Cmd::ClearTaskSearch)
            && matched.hits.iter().any(|(_, c)| *c == Cmd::EndTaskSearch)
            && panel_opens(&second)
            && !panel_opens(&row)
            && !matched.hits.iter().any(|(area, cmd)| {
                *cmd == Cmd::Open(target(&row))
                    && matched.strip.contains(area.0 + area.2 / 2, area.1 + area.3 / 2)
            });
        self.dock = Dock::Free;
        self.sync_slots();
        let mut search = self.layout(192);
        if let Some(input) = search.input {
            // Offscreen UI fixtures have no native edit child.
            search.text(input, "组件库", 14, WHITE);
        }
        search.hover = search.hits.iter().position(|(_, cmd)| *cmd == Cmd::Tab(1));
        passed &= search.smoke_named(self.hwnd, "agenthub-search.bmp");
        self.task_query = None;
        self.scope = Some("Codex");
        self.sync_slots();
        passed &= self.layout(144).smoke_named(self.hwnd, "agenthub-scoped.bmp");
        self.scope = None;
        passed &= self.layout(144).smoke_named(self.hwnd, "agenthub-sessions.bmp");
        passed &= self.smoke_list_pointer(&row, &second);
        let alerts = std::mem::take(&mut self.alerts);
        let grouping = self.grouping;
        self.tab = 0;
        #[cfg(debug_assertions)]
        if let Some(dir) = std::env::var_os("AGENTHUB_MOTION_PREVIEW").filter(|s| !s.is_empty()) {
            if let Err(err) = draw::motion_preview::export(self, std::path::Path::new(&dir)) {
                eprintln!("AgentHub motion preview: {err}");
                passed = false;
            }
        }
        self.grouping = GroupMode::Status;
        self.snapshot = json!({
            "watching":true, "alertSeq":0,
            "sessions":[
                {"id":"allow","agent":"Claude Code","project":"桌面客户端","status":"approval",
                 "highRisk":true,"title":"清理旧版构建目录","summary":"需要确认删除范围后才能继续。","updated":now},
                {"id":"report","agent":"Codex","project":"组件库","status":"done",
                 "title":"检查深色模式下的对比度","summary":"已整理 3 处需要调整的文字颜色。","updated":now-60},
                second,
                {"id":"release","agent":"ZCode","project":"桌面客户端","status":"done",
                 "title":"准备更新说明","summary":"已列出本次界面与交互变更。","updated":now-240},
                {"id":"spec","agent":"Gemini CLI","status":"done","title":"核对设计规范","updated":now-300},
                {"id":"tests","agent":"OpenCode","status":"done","title":"运行回归测试","updated":now-360}
            ]
        });
        self.alerts.observe(&self.snapshot, true);
        self.snapshot["alertSeq"] = json!(1);
        self.snapshot["alerts"] = json!([{"id":"report","seq":1,"kind":"done"}]);
        self.alerts.observe(&self.snapshot, true);
        self.sync_slots();
        passed &= self.layout(144).smoke_named(self.hwnd, "agenthub-grouped.bmp");
        self.tab = 1;
        passed &= self.task_rows().len() == 2;
        let expanded = self.expanded;
        self.expanded = false;
        for dpi in [96, 120, 144, 192] {
            let f = self.layout(dpi);
            let mut meters = 0;
            for &(a, ref cmd) in &f.hits {
                if matches!(cmd, Cmd::SessionMeter(_)) {
                    meters += 1;
                    passed &= a.0 >= f.strip.0 && a.0 + a.2 <= f.strip.0 + f.strip.2
                        && f.at(px(dpi, a.0 + a.2 / 2), px(dpi, a.1 + a.3 / 2))
                            .is_some_and(|i| &f.hits[i].1 == cmd);
                }
            }
            // Approval, unread completion and running. Read results are list-only.
            passed &= meters == 3;
        }
        self.expanded = expanded;
        self.alerts = alerts;
        self.grouping = grouping;
        self.snapshot = snapshot;
        self.sync_slots();
        (self.scope, self.tab, self.dock) = (scope, tab, dock);
        passed
    }

    pub(super) unsafe fn smoke_list(&mut self) -> bool {
        if !self.smoke_scoped_list() {
            return smoke_failure();
        }
        let original = self.snapshot.clone();
        let policy = (self.motion.system_reduced, self.motion.system_eco);
        (self.motion.system_reduced, self.motion.system_eco) = (false, false);
        self.snapshot["pet"]["mode"] = json!("auto");
        self.snapshot["sessions"] =
            json!((0..9).map(|i|json!({
            "id":format!("scroll-{i}"),"agent":"Codex","status":"running","title":"同名项目",
            "summary":format!("会话 {i}"),"request":format!("r{i}")
        })).collect::<Vec<_>>());
        self.reset_list();
        self.refresh();
        let clip = |id| VIEW.with(|view| view.borrow().smoke_list_crop(id));
        let panel = VIEW.with(|view| view.borrow().panel);
        let hwnd = self.hwnd;
        let wheel = |delta: i16| MSG {
            hwnd,
            message: WM_MOUSEWHEEL,
            wParam: (delta as u16 as usize) << 16,
            ..Default::default()
        };
        // Reordered observations and refreshed request IDs must not move
        // an unscrolled row or turn its hover highlight off and on.
        let first = VIEW.with(|v| {
            let mut f = v.borrow_mut();
            let hit = f.hits.iter().rposition(|(_, c)| matches!(c, Cmd::Open(k) if k.id == "scroll-0"));
            f.set_hover(self.hwnd, hit);
            hit.is_some()
        });
        self.snapshot["sessions"].as_array_mut().unwrap().reverse();
        self.snapshot["sessions"][8]["request"] = json!("rotated");
        self.refresh();
        if !first || !clip("scroll-0") || !VIEW.with(|v| {
            let f = v.borrow();
            matches!(f.hover.and_then(|i| f.hits.get(i)), Some((_, Cmd::Open(k)))
                if k.id == "scroll-0" && k.request == "rotated")
        }) {
            return smoke_failure();
        }
        if !self.handle(&wheel(-30)) || self.scroll.shift() != 26 || !clip("scroll-0") {
            return smoke_failure();
        }
        // A refresh cannot change the card underneath a stationary pointer.
        self.snapshot["sessions"].as_array_mut().unwrap().reverse();
        self.refresh();
        if !clip("scroll-0") || !self.handle(&wheel(-120)) || !self.scroll.moving() {
            return smoke_failure();
        }
        self.list_tick(Instant::now() + std::time::Duration::from_millis(200));
        if !clip("scroll-1") || self.scroll.moving() {
            return smoke_failure();
        }
        self.handle(&wheel(-120));
        self.handle(&MSG {
            hwnd,
            message: WM_RBUTTONDOWN,
            ..Default::default()
        });
        self.list_tick(Instant::now() + std::time::Duration::from_secs(1));
        if !clip("scroll-1") || self.scroll.moving() {
            return smoke_failure();
        }
        self.motion.system_reduced = true;
        self.handle(&wheel(-960));
        if !clip("scroll-5")
            || self.scroll.moving()
            || self.scroll.shift() != 0
            || VIEW.with(|view| view.borrow().panel) != panel
        {
            return smoke_failure();
        }
        for (key, expected) in [
            (VK_NEXT, "scroll-5"), (VK_PRIOR, "scroll-1"), (VK_UP, "scroll-0"),
            (VK_UP, "scroll-0"), (VK_DOWN, "scroll-1"), (VK_NEXT, "scroll-5"),
            (VK_PRIOR, "scroll-1"), (VK_PRIOR, "scroll-0"),
        ] {
            if !self.handle(&MSG {
                hwnd, message: WM_KEYDOWN, wParam: key as usize, ..Default::default()
            }) || !clip(expected) || self.scroll.shift() != 0 || self.scroll.moving() {
                return smoke_failure();
            }
        }
        // When the sheet tracks the pointer the same card is under the
        // pointer on release. A click-through would navigate to its detail.
        let Some(rect) = VIEW.with(|view| {
            let f = view.borrow();
            f.hits.iter().rev().find_map(|(area, cmd)| {
                matches!(cmd, Cmd::Open(k) if k.id == "scroll-2").then(|| area.scaled(f.dpi))
            })
        }) else { return smoke_failure() };
        let x = (rect.left + rect.right) / 2;
        let y = (rect.top + rect.bottom) / 2;
        let row = px(self.dpi, TASK_ROW_HEIGHT);
        let mouse = |message, y: i32| MSG {
            hwnd, message, lParam: (x | (y << 16)) as isize, ..Default::default()
        };
        self.handle(&mouse(WM_LBUTTONDOWN, y));
        self.handle(&mouse(WM_MOUSEMOVE, y - row));
        let dragged = GetCapture() == hwnd && clip("scroll-1");
        self.handle(&mouse(WM_LBUTTONUP, y - row));
        if !dragged || self.page != Page::Tasks || self.press.is_some() || GetCapture() == hwnd {
            return smoke_failure();
        }
        self.handle(&mouse(WM_LBUTTONDOWN, y - row));
        self.handle(&mouse(WM_LBUTTONUP, y));
        if self.page != Page::Tasks || !clip("scroll-0") || self.scroll.shift() != 0 {
            return smoke_failure();
        }
        self.reset_list();
        self.snapshot = original;
        (self.motion.system_reduced, self.motion.system_eco) = policy;
        self.refresh();
        eprintln!("AgentHub task list wheel, keys, drag, clipping, reordering, hit and edge checks passed");
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_pan_keeps_tap_slop_then_cancels_click_even_after_reversing() {
        for dpi in [96, 120, 144, 192, 240] {
            let mut pan = ListPan::new(400);
            let row = px(dpi, TASK_ROW_HEIGHT);
            assert_eq!(pan.update(400 - px(dpi, 5) + 1, dpi), None);
            let mut units = 0;
            for offset in px(dpi, 5)..=row {
                units += pan.update(400 - offset, dpi).unwrap();
            }
            assert_eq!(units, -120);
            assert_eq!(pan.update(400, dpi), Some(120));
            assert_eq!(pan.update(400, dpi), Some(0));
        }
    }
}
