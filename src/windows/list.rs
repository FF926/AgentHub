//! Card scrolling is local to the task list. It never requests a fresh model,
//! sends a reply, or changes the order of the actual decision queue.
use super::*;
use std::time::Instant;

impl App {
    pub(super) fn task_rows(&self) -> Vec<&Value> {
        let mut rows = filtered(&self.snapshot, self.tab);
        if let Some(name) = self.scope {
            rows.retain(|r| r["agent"] == name);
        }
        if !self.task_order.is_empty() {
            rows.sort_by_key(|t| {
                self.task_order
                    .get(s(t, "id"))
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        }
        rows
    }

    pub(super) fn scope_list(&mut self, name: Option<&'static str>) {
        self.scope = name;
        let rows = || {
            sessions(&self.snapshot)
                .iter()
                .filter(|r| name.is_none_or(|a| r["agent"] == a))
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
            self.mode() == kinetics::Mode::Auto,
        );
        if !was && self.scroll.moving() && SetTimer(self.hwnd, LIST_ANIM, 16, None) == 0 {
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
    pub(super) unsafe fn smoke_list(&mut self) -> bool {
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
