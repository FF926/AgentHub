//! Card scrolling is local to the task list. It never requests a fresh model,
//! sends a reply, or changes the order of the actual decision queue.
use super::*;
use std::time::Instant;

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

    pub(super) fn task_rows(&self) -> Vec<&Value> {
        let mut rows = filtered(&self.snapshot, self.tab);
        rows.retain(|r| task_matches(r, self.scope, self.task_query.as_deref()));
        if !self.task_order.is_empty() {
            rows.sort_by_key(|t| {
                // New approvals still take precedence over stable peers.
                (queue_key(t), self.task_order.get(s(t, "id")).copied().unwrap_or(usize::MAX))
            });
        }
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
        self.tab = if rows().any(pending) {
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
                "notch" | "dots" | "enter" | "leave" | "breath_size" | "breath_when" => 1,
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
        if self.hidden
            || !self.expanded
            || self.page != Page::Tasks
            || self.press.is_some()
            || self.motion.panel.moving()
            || delta == 0
        {
            return;
        }
        if self.task_order.is_empty() {
            self.remember_list();
        }
        let before = (self.scroll.first(), self.scroll.shift());
        let was = self.scroll.moving();
        self.scroll.wheel(
            Instant::now(),
            delta,
            self.task_order.len(),
            self.mode() == kinetics::Mode::Auto && self.prefs.values[7]!=0,
        );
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
    // No provider calls, fixture data is rendered directly into offscreen
    // frames. A header filter must stay reachable at fractional DPI even
    // while the session footer owns notice or paging actions.
    unsafe fn smoke_scoped_list(&mut self) -> bool {
        let snapshot = self.snapshot.clone();
        let (scope, tab, dock, theme) = (self.scope, self.tab, self.dock, draw::theme());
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
        // The strip still links to the running Codex task. Only the list
        // inside the panel should be narrowed to the search result.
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
            && matched.hits.iter().any(|(area, cmd)| {
                *cmd == Cmd::Open(target(&row))
                    && matched.strip.contains(area.0 + area.2 / 2, area.1 + area.3 / 2)
            });
        self.task_query = None;
        self.dock = Dock::Free;
        for (material, name) in [(0, "agenthub-scoped.bmp"), (3, "agenthub-scoped-glass.bmp"),
                                 (2, "agenthub-sessions.bmp")] {
            draw::set_theme(material);
            self.scope = (material != 2).then_some("Codex");
            passed &= self.layout(144).smoke_named(self.hwnd, name);
        }
        self.snapshot = snapshot;
        (self.scope, self.tab, self.dock) = (scope, tab, dock);
        draw::set_theme(theme);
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
        self.reset_list();
        self.snapshot = original;
        (self.motion.system_reduced, self.motion.system_eco) = policy;
        self.refresh();
        eprintln!("AgentHub task list wheel, clipping, reordering, hit and edge checks passed");
        true
    }
}
