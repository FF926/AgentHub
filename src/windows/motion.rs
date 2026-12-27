//! Only the main loop changes timers or UI state. The window procedure can
//! repaint the immutable display lists even while a file picker is open.
use super::*;
use kinetics::{Mode, Panel, PetClock};
use std::time::Instant;
use windows_sys::Win32::System::{
    Power::{
        GetSystemPowerStatus, RegisterPowerSettingNotification, UnregisterPowerSettingNotification,
        HPOWERNOTIFY, SYSTEM_POWER_STATUS,
    },
    SystemServices::GUID_POWER_SAVING_STATUS,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};

#[derive(PartialEq, Eq)]
struct PanelPage {
    kind: std::mem::Discriminant<Page>,
    tab: u8,
    scope: Option<&'static str>,
    grouping: GroupMode,
    reading: bool,
    id: String,
}

// Keep the native host and final icon hit targets stable while the outer
// clip follows the same normalised 420 ms response as macOS PanelGlide.
#[derive(Clone, Copy)]
struct StripGlide {
    start: Instant,
    from: Area,
    to: Area,
}

impl StripGlide {
    fn sample(self, now: Instant) -> Option<Area> {
        const DURATION: f32 = 0.420;
        let t = now.saturating_duration_since(self.start).as_secs_f32();
        if t >= DURATION { return None; }
        let axis = |factor: f32| {
            let omega = (kinetics::STIFFNESS * factor).sqrt();
            let response = |s: f32| 1. - (1. + omega * s) * (-omega * s).exp();
            response(t) / response(DURATION)
        };
        let (x, y) = (axis(1.), axis(0.9));
        let lerp = |a: i32, b: i32, p: f32| a + ((b - a) as f32 * p).round() as i32;
        let (a, b) = (self.from, self.to);
        Some(Area(lerp(a.0, b.0, x), lerp(a.1, b.1, y), lerp(a.2, b.2, x), lerp(a.3, b.3, y)))
    }
}

#[test]
fn compact_glide_keeps_edges_centred_and_can_reverse_from_the_live_length() {
    let now = Instant::now();
    for (a, b) in [(Area(200, 0, 64, 62), Area(90, 0, 284, 62)),
                   (Area(0, 200, 64, 64), Area(0, 94, 64, 276))] {
        let glide = StripGlide { start: now, from: a, to: b };
        let mut previous = a;
        for ms in 0..420 {
            let time = now + std::time::Duration::from_millis(ms);
            let p = glide.sample(time).unwrap();
            assert!((previous.2..=b.2).contains(&p.2) && (previous.3..=b.3).contains(&p.3));
            assert!((2 * (p.0 - a.0) + p.2 - a.2).abs() <= 1);
            assert!((2 * (p.1 - a.1) + p.3 - a.3).abs() <= 1);
            assert!(StripGlide { start: time, from: p, to: a }.sample(time) == Some(p));
            previous = p;
        }
        assert!(glide.sample(now + std::time::Duration::from_millis(420)).is_none());
    }
}

pub(super) struct Motion {
    glide: Option<StripGlide>,
    pub panel: Panel,
    pub rim: attention::RimFlowEngine,
    pub debouncer: attention::StateDebouncer,
    pub stardust: attention::StardustField,
    slot_timer: bool,
    slot_states: Vec<(&'static str, attention::AgentState)>,
    debounce_timer: bool,
    page: Option<PanelPage>,
    // Compare target dimensions only. Spring samples must never restart a pass.
    shell_size: Option<(i32, i32, i32, i32)>,
    pub(super) fringe: Fringe,
    pub system_reduced: bool,
    pub system_eco: bool,
    power_notify: HPOWERNOTIFY,
    smoke: bool,
    pet: PetClock,
    requested: Option<usize>,
    mood: usize,
    sprite: (u8, u8),
    clip: Option<usize>,
}

impl Drop for Motion {
    fn drop(&mut self) {
        if self.power_notify != 0 {
            unsafe {
                UnregisterPowerSettingNotification(self.power_notify);
            }
        }
    }
}

impl Motion {
    pub unsafe fn new(hwnd: HWND, smoke: bool) -> Self {
        let mut state = Self {
            glide: None,
            panel: Panel::new(),
            rim: attention::RimFlowEngine::new(),
            debouncer: attention::StateDebouncer::default(),
            stardust: attention::StardustField::default(),
            slot_timer: false,
            slot_states: Vec::new(),
            debounce_timer: false,
            page: None,
            shell_size: None,
            fringe: Fringe::new(hwnd),
            system_reduced: false,
            system_eco: false,
            power_notify: RegisterPowerSettingNotification(
                hwnd,
                &GUID_POWER_SAVING_STATUS,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            ),
            smoke,
            pet: PetClock::default(),
            requested: None,
            mood: 0,
            sprite: (0, 0),
            clip: None,
        };
        state.system_settings();
        state
    }

    pub unsafe fn system_settings(&mut self) {
        let mut power = SYSTEM_POWER_STATUS::default();
        self.system_eco = GetSystemPowerStatus(&mut power) != 0 && power.SystemStatusFlag == 1;
        let mut enabled = 1i32;
        self.system_reduced = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        ) != 0 && enabled == 0;
    }
}

impl App {
    pub(super) fn mode(&self) -> Mode {
        match s(&self.snapshot["pet"], "mode") {
            _ if self.motion.system_reduced => Mode::Reduced,
            "reduced" => Mode::Reduced,
            _ if self.motion.system_eco => Mode::Eco,
            "eco" => Mode::Eco,
            _ => Mode::Auto,
        }
    }

    // A HUD override never modifies the companion or system preferences.
    pub(super) fn hud_motion_reason(&self) -> Option<&'static str> {
        match self.prefs.values[7] {
            0 => Some("已关闭悬浮窗动效"),
            _ if self.motion.system_eco => Some("Windows 节电模式已暂停动效"),
            _ if self.motion.system_reduced => Some("Windows 已关闭动画效果"),
            2 => None,
            _ => match s(&self.snapshot["pet"], "mode") {
                "reduced" => Some("桌宠已设为减少动态效果"),
                "eco" => Some("桌宠已设为低功耗模式"),
                _ => None,
            },
        }
    }

    pub(super) fn hud_motion_enabled(&self) -> bool {
        self.hud_motion_reason().is_none()
    }

    // Allow visible navigation during the glide. Mouse-up still checks
    // the exact command captured on mouse-down. Decisions stay gated.
    pub(super) unsafe fn block_during_motion(&mut self, m: &MSG) -> bool {
        if m.hwnd == self.pet {
            return false;
        }
        let navigation = |cmd: &Cmd| self.expanded && matches!(cmd,
            Cmd::Back | Cmd::Open(_) | Cmd::Tab(_) | Cmd::Usage | Cmd::AllAgents | Cmd::Fold);
        match m.message {
            WM_KEYDOWN => {
                let key = m.wParam as u16;
                key != VK_ESCAPE
                    && (m.hwnd != self.input
                        || !self.expanded
                        || (key == VK_RETURN && GetKeyState(VK_CONTROL as i32) < 0))
            }
            WM_LBUTTONDOWN => {
                m.hwnd != self.hwnd
                    || VIEW.with(|v| {
                        let frame = v.borrow();
                        let r = frame.strip.scaled(frame.dpi);
                        let p = POINT { x: m.lParam as i16 as i32, y: (m.lParam >> 16) as i16 as i32 };
                        PtInRect(&r, p) == 0 && !frame.at(p.x, p.y)
                            .is_some_and(|i| navigation(&frame.hits[i].1))
                    })
            }
            WM_LBUTTONUP if self.press.as_ref().is_some_and(|p| !p.draggable && !navigation(&p.cmd)) => {
                self.press = None;
                ReleaseCapture();
                true
            }
            WM_MOUSEHOVER => self.expanded,
            WM_MOUSEWHEEL => true,
            _ => false,
        }
    }

    // The compact strip can represent a different session or be idle. Keep
    // the outgoing colour through the return pass, then adopt the latest
    // compact state without replaying a separate expansion.
    fn step_rim(&mut self, now: Instant) -> Option<attention::RimFlowFrame> {
        let returning = self.motion.rim.collapsing();
        let frame = self.motion.rim.step(now);
        if returning && !self.motion.panel.open && !self.motion.rim.collapsing() && !self.motion.panel.moving() {
            self.rest_compact_rim(now);
        }
        frame
    }

    fn rest_compact_rim(&mut self, now: Instant) {
        let state = attention::snapshot_agent_state(&self.snapshot, &self.alerts, None);
        self.motion.rim.set_state(state, false, now);
        self.motion.rim.stop();
    }

    /// During collapse keep the existing window and draft until the final
    /// frame. During reveal use the target layout from the start. Neither
    /// direction resizes child controls or re-reads the model on each tick.
    pub(super) unsafe fn panel_position(&mut self, frame: &mut Frame) -> Option<(f32, bool)> {
        let now = Instant::now();
        let open = self.expanded && !self.hidden;
        let animate = !self.hidden && !self.motion.smoke && self.hud_motion_enabled();
        let prev_open = self.motion.panel.open;
        let prev_state = self.motion.rim.state();
        let was_active = self.motion.panel.moving() || self.motion.rim.is_active() || self.motion.glide.is_some();
        // A fold must retrace the active detail's colour, even when its row
        // has just left the queue or the compact strip follows another agent.
        let folding = !open && (prev_open || self.motion.panel.moving() || self.motion.rim.collapsing());
        let state = if animate && folding {
            prev_state
        } else {
            match &self.page {
                Page::Start(_) if open => attention::AgentState::Running,
                Page::Usage if open => attention::AgentState::Done,
                Page::Tasks if open => attention::list_agent_state(&self.snapshot, &self.alerts, self.matching_tasks()),
                Page::Detail(k) if open => attention::snapshot_agent_state(&self.snapshot, &self.alerts, resolve(&self.snapshot, k)),
                _ => attention::snapshot_agent_state(&self.snapshot, &self.alerts, None),
            }
        };
        let changed = state != prev_state;
        self.motion.rim.set_state(state, false, now);
        let panel = frame.panel.filter(|_| open).unwrap_or_default();
        let size = if frame.joined { (panel.3, panel.2, 0, 0) }
                   else { (panel.3, panel.2, frame.strip.2, frame.strip.3) };
        let previous = self.motion.shell_size.replace(size);
        let resized = previous.filter(|before| *before != size);
        if !animate || open || prev_open || self.motion.panel.moving() || self.dock == Dock::Taskbar {
            self.motion.glide = None;
        } else {
            let to = frame.strip;
            let prior = VIEW.with(|v| {
                let old = v.borrow();
                (old.dpi == frame.dpi && old.form == frame.form && old.panel.is_none())
                    .then_some(old.strip_clip.unwrap_or(old.strip))
            });
            if prior.is_none() || self.motion.glide.is_some_and(|g| g.to != to) {
                self.motion.glide = None;
            }
            if let Some(from) = prior.filter(|p| resized.is_some() && *p != to) {
                self.motion.glide = Some(StripGlide { start: now, from, to });
            }
            frame.strip_clip = self.motion.glide.and_then(|g| g.sample(now));
            if let Some(clip) = frame.strip_clip {
                frame.width = frame.width.max(clip.0 + clip.2);
                frame.height = frame.height.max(clip.1 + clip.3);
            } else {
                self.motion.glide = None;
            }
        }
        if !animate || (self.quiet && !open && !folding) {
            self.motion.rim.stop();
        } else if prev_open != open || resized.is_some() {
            let expand = if prev_open != open { open } else { previous.is_some_and(|before| size > before) };
            let mode = if expand { attention::FlowMode::Expand } else { attention::FlowMode::Collapse };
            self.motion.rim.trigger(mode, now);
        } else if changed && !folding && state != attention::AgentState::Idle {
            self.motion.rim.trigger(attention::FlowMode::Expand, now);
        }
        let panel = &mut self.motion.panel;
        let moving = panel.moving();
        panel.target(now, open, animate);
        if let Some(area) = frame.panel.filter(|_| open) {
            // A new request token or a streamed update in the same chat
            // must not restart the page transition.
            let id = match &self.page {
                Page::Detail(key) | Page::Project(_, key, _, _) => key.id.clone(),
                Page::Start(agent) => (*agent).to_owned(),
                _ => String::new(),
            };
            let page = PanelPage {
                kind: std::mem::discriminant(&self.page),
                tab: self.tab,
                scope: self.scope,
                grouping: self.grouping,
                reading: self.reading,
                id,
            };
            let switched = self.motion.page.as_ref().is_some_and(|prev| *prev != page);
            self.motion.page = Some(page);
            panel.layout(now, area.3, switched, animate);
            if animate && switched && prev_open && resized.is_none() {
                self.motion.rim.trigger(attention::FlowMode::Expand, now);
            }
        }
        let now_active = self.motion.panel.moving() || self.motion.rim.is_active() || self.motion.glide.is_some();
        // 16 ms can round up to two 15.6 ms system ticks. Request the
        // default Win32 minimum without changing global timer resolution.
        if now_active && !was_active && SetTimer(self.hwnd, PANEL_ANIM, 10, None) == 0 {
            self.motion.glide = None;
            frame.strip_clip = None;
            self.motion.panel.target(now, open, false);
            self.motion.rim.stop();
            if let Some(area) = frame.panel.filter(|_| open) {
                self.motion.panel.layout(now, area.3, false, false);
            }
        }
        // Only the timer presents closing frames. Snapshot refreshes must
        // not advance this clip behind the compositor's back.
        if self.motion.panel.moving() && !open {
            VIEW.with(|v| v.borrow_mut().cache_transition(true));
            return None;
        }
        let amount = self.motion.panel.position(now);
        let rim_frame = self.step_rim(now);
        let glow_rgb = self.motion.rim.current_glow_rgb();
        frame.set_rim(rim_frame, glow_rgb);
        if open {
            frame.present_liquid(
                self.motion.panel.height_f32(),
                self.motion.panel.veil(),
                self.motion.panel.cross_amount(),
                self.motion.panel.meniscus_bow(),
                self.motion.panel.ear_radius(),
                self.motion.panel.motion_factor(),
            );
        }
        let still_active = self.motion.panel.moving() || self.motion.rim.is_active() || self.motion.glide.is_some();
        if was_active && !still_active {
            KillTimer(self.hwnd, PANEL_ANIM);
        }
        // Tooltips are independent of the expandable panel.
        Some((if open { amount } else { 1. }, moving || self.motion.panel.moving()))
    }

    pub(super) unsafe fn panel_tick(&mut self) {
        self.panel_tick_at(Instant::now());
    }

    unsafe fn panel_tick_at(&mut self, now: Instant) {
        let panel_was_moving = self.motion.panel.moving();
        let rim_was_active = self.motion.rim.is_active();
        let gliding = self.motion.glide.is_some();
        if !panel_was_moving && !rim_was_active && !gliding {
            return;
        }
        let amount = if panel_was_moving {
            self.motion.panel.position(now)
        } else {
            // A stationary compact strip can still have a visible hover popover.
            1.0
        };
        let rim_frame = self.step_rim(now);
        let glow_rgb = self.motion.rim.current_glow_rgb();
        let panel_moving = self.motion.panel.moving();
        let rim_active = self.motion.rim.is_active();
        let panel_open = self.motion.panel.open;

        if !panel_moving && !panel_open && panel_was_moving {
            // Restore the compact hit region as soon as the spring settles.
            // A slower filament finishes on the strip without delaying input.
            if !self.motion.rim.collapsing() {
                self.rest_compact_rim(now);
                KillTimer(self.hwnd, PANEL_ANIM);
            }
            self.refresh();
            return;
        }
        let clip = self.motion.glide.and_then(|g| g.sample(now));
        if clip.is_none() { self.motion.glide = None; }
        if !panel_moving && !rim_active && clip.is_none() {
            KillTimer(self.hwnd, PANEL_ANIM);
        }
        // Geometry and children are already final. Only newly uncovered
        // portions of the frame need painting, not the strip or the editor
        // on every animation tick. The owner has no non-client borders.
        // Folding only removes pixels. No client invalidation or region
        // subtraction is necessary until the final compact layout arrives.
        let need_panel_redraw = panel_was_moving && panel_open;
        let prev = if need_panel_redraw { CreateRectRgn(0, 0, 0, 0) } else { null_mut() };
        let next = if need_panel_redraw { CreateRectRgn(0, 0, 0, 0) } else { null_mut() };
        let known =
            !prev.is_null() && !next.is_null() && GetWindowRgn(self.hwnd, prev) != RGN_ERROR;
        let pos = bounds(self.hwnd);
        VIEW.with(|v| {
            let mut f = v.borrow_mut();
            f.set_rim(rim_frame, glow_rgb);
            if gliding { f.strip_clip = clip; }
            if panel_was_moving {
                f.present_liquid(
                    self.motion.panel.height_f32(),
                    self.motion.panel.veil(),
                    self.motion.panel.cross_amount(),
                    self.motion.panel.meniscus_bow(),
                    self.motion.panel.ear_radius(),
                    self.motion.panel.motion_factor(),
                );
            }
            drop(f);
            self.motion
                .fringe
                .present(&v.borrow(), self.hwnd, amount, pos.left, pos.top)
        });
        self.motion.fringe.show();
        self.backdrop.follow(self.hwnd);
        if !panel_open {
            if gliding { redraw_panel(self.hwnd); }
            return;
        }
        if need_panel_redraw {
            if known
                && GetWindowRgn(self.hwnd, next) != RGN_ERROR
                && CombineRgn(next, next, prev, RGN_DIFF) != RGN_ERROR
            {
                RedrawWindow(
                    self.hwnd,
                    null(),
                    next,
                    RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW | RDW_NOERASE,
                );
            } else {
                redraw_panel(self.hwnd);
            }
        }
        for region in [prev, next] {
            if !region.is_null() {
                DeleteObject(region);
            }
        }
        if !panel_moving {
            VIEW.with(|v| v.borrow_mut().cache_transition(false));
        }
    }

    /// Observe all agent slot states with the `running -> done (1.2s) -> idle`
    /// handoff loop. Strictly kills `SLOT_ANIM` and clears stardust when all slots are `Idle`/`Error`.
    pub(super) unsafe fn sync_slots(&mut self) {
        let now = Instant::now();
        let visible = active_slots(&self.snapshot, &self.alerts, self.dock == Dock::Taskbar);
        self.motion.slot_states.clear();
        for slot in visible {
            let raw = match slot.session {
                Some(row) => attention::display_state(row, &self.alerts),
                None => attention::agent_raw_state(&self.snapshot, &self.alerts, slot.name),
            };
            let displayed = self.motion.debouncer.observe(slot.channel, raw, now);
            self.motion.slot_states.push((slot.channel, displayed));
        }
        let active_pairs = &self.motion.slot_states;

        // One-shot 1.2s Done-hold wakeup timer (strictly 0 when settled).
        if let Some(ms) = self.motion.debouncer.next_deadline(now) {
            if !self.motion.smoke && SetTimer(self.hwnd, STATE_DEBOUNCE, ms, None) != 0 {
                self.motion.debounce_timer = true;
            }
        } else if self.motion.debounce_timer {
            KillTimer(self.hwnd, STATE_DEBOUNCE);
            self.motion.debounce_timer = false;
        }

        // Start only for states with a continuous optical animation.
        // Zero CPU/GPU wakeups when all slots are Idle/Error or Reduced motion is active.
        let need_anim = !self.hidden
            && self.hud_motion_enabled()
            && !self.motion.smoke
            && active_pairs.iter().any(|(_, st)| st.animates_icon());
        if need_anim {
            self.motion.stardust.step(active_pairs, now);
            let interval = 10;
            if !self.motion.slot_timer && SetTimer(self.hwnd, SLOT_ANIM, interval, None) != 0 {
                self.motion.slot_timer = true;
            }
        } else {
            self.motion.stardust.clear();
            if self.motion.slot_timer {
                KillTimer(self.hwnd, SLOT_ANIM);
                self.motion.slot_timer = false;
            }
        }
    }

    pub(super) unsafe fn debounce_tick(&mut self) {
        let now = Instant::now();
        KillTimer(self.hwnd, STATE_DEBOUNCE);
        self.motion.debounce_timer = false;
        let changed = self.motion.debouncer.tick(now);
        if let Some(ms) = self.motion.debouncer.next_deadline(now) {
            if SetTimer(self.hwnd, STATE_DEBOUNCE, ms, None) != 0 {
                self.motion.debounce_timer = true;
            }
        }
        if changed {
            self.refresh();
        }
    }

    pub(super) unsafe fn slot_tick(&mut self) {
        let now = Instant::now();
        if self.motion.debouncer.tick(now) {
            self.refresh();
            return;
        }
        let active = !self.hidden
            && self.hud_motion_enabled()
            && self.motion.stardust.step(&self.motion.slot_states, now);
        let (target, surface) = self.slot_surface();
        let dirty = if active {
            surface.with(|v| {
                v.borrow_mut().tick_slots(&self.motion.debouncer, &self.motion.stardust, now)
            })
        } else {
            None
        };
        if let Some(r) = dirty {
            RedrawWindow(
                target,
                &r,
                null_mut(),
                RDW_INVALIDATE | RDW_NOCHILDREN | RDW_NOERASE | RDW_UPDATENOW,
            );
        } else if self.motion.slot_timer {
            // Another session may still be running while the visible
            // taskbar capsule has no animated task of its own.
            KillTimer(self.hwnd, SLOT_ANIM);
            self.motion.slot_timer = false;
        }
    }

    pub(super) unsafe fn wake_pet(&mut self) {
        if self.pet_on && !self.hidden && self.motion.pet.wake(Instant::now()) {
            self.draw_pet(true);
        }
    }

    pub(super) unsafe fn draw_pet(&mut self, tick: bool) -> bool {
        self.draw_pet_at(tick, Instant::now())
    }

    unsafe fn draw_pet_at(&mut self, tick: bool, now: Instant) -> bool {
        if !self.pet_on || self.hidden {
            if self.pet_frame.take().is_some() || tick {
                KillTimer(self.hwnd, PET_ANIM);
                ShowWindow(self.pet, SW_HIDE);
            }
            return false;
        }
        let pet = &self.snapshot["pet"];
        let pose = u8::try_from(n(pet, "pose"))
            .ok()
            .filter(|&p| p < agenthub::pet::POSE_COUNT)
            .unwrap_or(0);
        let mode = if self.quiet && matches!(pose, 0 | 4 | 5 | 7) {
            Mode::Reduced
        } else {
            self.mode()
        };
        let requested = playback::requested(pet);
        // Several distinct activities use exactly the same legacy pose
        // and clip. Restart their clock once, even with a stable cue.
        if requested != self.motion.requested {
            self.motion.requested = requested;
            self.motion.pet = PetClock::default();
        }
        let changed = self.motion.pet.observe(now, pose, s(pet, "cue"), mode);
        if tick || changed || self.pet_frame.is_none() {
            KillTimer(self.hwnd, PET_ANIM);
            let (sample, frame, delay) = self.motion.pet.sample(now);
            let elapsed = self.motion.pet.elapsed_ms(now);
            self.motion.mood = playback::mood(sample, requested, frame != 0, elapsed);
            let (clip, frame, delay) = playback::sample(
                (sample, frame, delay), elapsed, mode == Mode::Auto, self.motion.mood,
            );
            self.motion.clip = clip;
            self.motion.sprite = (sample, frame);
            if let Some(ms) = delay {
                if SetTimer(self.hwnd, PET_ANIM, ms, None) == 0 {
                    self.motion.sprite = (pose, 0);
                }
            }
        }
        if self
            .press
            .as_ref()
            .is_some_and(|p| p.hwnd == self.pet && p.drag)
        {
            return false;
        }
        let d = GetDpiForWindow(self.pet).clamp(72, 480) as i32;
        let pending = n(pet, "count");
        let running = n(pet, "running");
        let count = if pending == 0 && running > 1 { running } else { pending };
        let r = work(self.pet_pos);
        let (w, h) = (px(d, 116), px(d, 130));
        let key = PetFrame {
            dpi: d,
            x: clamp(self.pet_pos.x, r.left, r.right - w),
            y: clamp(self.pet_pos.y, r.top, r.bottom - h),
            count,
            mood: self.motion.mood,
            numbered: show_badge(&self.snapshot),
            sprite: self.motion.sprite,
            clip: self.motion.clip,
            revision: n(pet, "revision"),
        };
        if self.pet_frame == Some(key) {
            return false;
        }
        let mut frame = Frame::with_size(d, 116, 130, Area(0, 0, 116, 130), None);
        if let Some(row) = key.clip {
            frame.clip(Area(10, 6, 96, 96), row, key.sprite.1);
        } else {
            frame.sprite(Area(10, 6, 96, 96), key.sprite.0, key.sprite.1);
        }
        playback::status(&mut frame, key.mood, count, key.numbered);
        PET_VIEW.with(|view| view.replace(frame));
        let placed = self
            .pet_frame
            .is_some_and(|prev| (prev.dpi, prev.x, prev.y) == (d, key.x, key.y));
        if !placed
            && SetWindowPos(
                self.pet,
                HWND_TOPMOST,
                key.x,
                key.y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            ) == 0
        {
            self.pet_frame = None;
            KillTimer(self.hwnd, PET_ANIM);
            ShowWindow(self.pet, SW_HIDE);
            return false;
        }
        self.pet_frame = Some(key);
        invalidate(self.pet);
        true
    }

    pub(super) unsafe fn import_skin(&mut self) {
        self.pick_pet_sheet(false);
    }

    pub(super) unsafe fn pick_pet_pack(&mut self, importing: bool) {
        use std::os::windows::ffi::OsStringExt;
        if studio::transferring() {
            return;
        }
        let title = wide(if importing { "导入角色包" } else { "打包 Codex 角色" });
        let filter = wide("AgentHub 角色包\0*.agenthubpets\0");
        let extension = wide("agenthubpets");
        let mut file = vec![0u16; 32768];
        if !importing {
            let name = wide("AgentHub-Codex.agenthubpets");
            file[..name.len()].copy_from_slice(&name);
        }
        let mut dialog = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: self.prefs.hwnd,
            lpstrTitle: title.as_ptr(),
            lpstrFilter: filter.as_ptr(),
            lpstrDefExt: extension.as_ptr(),
            lpstrFile: file.as_mut_ptr(),
            nMaxFile: file.len() as u32,
            Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST
                | if importing { OFN_FILEMUSTEXIST } else { 0 },
            ..Default::default()
        };
        let ok = if importing {
            GetOpenFileNameW(&mut dialog)
        } else {
            GetSaveFileNameW(&mut dialog)
        };
        if ok == 0 {
            if CommDlgExtendedError() != 0 {
                self.error = "无法打开角色包选择窗口。".into();
            }
            return;
        }
        let Some(end) = file.iter().position(|&c| c == 0) else {
            self.error = "无法读取角色包文件名。".into();
            return;
        };
        let path = std::path::PathBuf::from(std::ffi::OsString::from_wide(&file[..end]));
        if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("agenthubpets")) {
            self.error = "请选择 .agenthubpets 角色包。".into();
            return;
        }
        // The writer also uses create_new to prevent a race after selection.
        if !importing && path.exists() {
            self.error = "文件已存在，请换一个角色包文件名。".into();
            return;
        }
        if let Err(reason) = studio::transfer(path, importing) {
            self.error = reason.into();
        }
    }

    pub(super) unsafe fn pick_pet_sheet(&mut self, creating: bool) {
        let title = wide(if creating { "选择宠物图集" } else { "导入 AgentHub / AgentPet / Codex 皮肤" });
        let filter = wide(if creating { "宠物图集\0*.png;*.webp\0" } else { "宠物皮肤\0*.json;*.png;*.webp\0" });
        let mut file = vec![0u16; 32768];
        let mut dialog = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: if self.in_preferences() { self.prefs.hwnd } else { self.hwnd },
            lpstrTitle: title.as_ptr(),
            lpstrFilter: filter.as_ptr(),
            lpstrFile: file.as_mut_ptr(),
            nMaxFile: file.len() as u32,
            Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST,
            ..Default::default()
        };
        if GetOpenFileNameW(&mut dialog) == 0 {
            if CommDlgExtendedError() != 0 {
                self.error = "无法打开主题选择窗口。".into();
            }
            return;
        }
        let Some(path) = file
            .iter()
            .position(|&c| c == 0)
            .and_then(|end| String::from_utf16(&file[..end]).ok())
        else {
            self.error = "无法读取文件名。".into();
            return;
        };
        let file=std::path::Path::new(&path);
        if creating || file.file_name().is_some_and(|n|n.eq_ignore_ascii_case("pet.json")) || !path.to_lowercase().ends_with(".json") {
            let Some((name, bytes, pixels)) = draw::read_sheet(file) else {
                self.error="请选择有效的 8 × 9 PNG 或 WebP 精灵图。".into();
                return;
            };
            if creating {
                studio::draft_sheet(name, bytes, pixels);
                return;
            }
            if let Err(reason) = draw::create_sheet(&name, &bytes, pixels) {
                self.error = reason.into();
                return;
            }
            if self.in_preferences() { studio::open(); }
            self.pet_frame=None;
            self.refresh();
        } else if self.operation(json!({"op":"petSettings","importPath":path})) {draw::reset_sheet();self.pet_frame=None;self.refresh();}
    }
}

impl App {
    /// The test process runs an isolated demo with no message pump. Verify
    /// native drawing and hit regions here, timing in kinetics' clock tests.
    // Exercise the same window region and layered bitmap as WM_TIMER. Advance
    // deterministically without changing the user's animation or power settings.
    pub(super) unsafe fn smoke_shell_motion(&mut self) -> bool {
        use attention::FlowMode::{Collapse, Expand};
        let saved = (self.dock, self.expanded, self.page.clone(), self.grouping,
            self.prefs.values[4], self.prefs.values[7], self.motion.system_reduced,
            self.motion.system_eco, self.motion.smoke);
        self.dock = Dock::Top;
        self.prefs.values[4] = 115;
        self.prefs.values[7] = 2;
        self.motion.system_reduced = false;
        self.motion.system_eco = false;
        self.expanded = false;
        self.refresh();
        let compact_dpi = self.dpi;
        self.motion.smoke = false;
        self.page = Page::Tasks;
        self.grouping = GroupMode::Agent;
        self.expanded = true;
        let mut ok = true;
        for phase in 0..3 {
            let before = self.motion.shell_size;
            if phase == 1 {
                self.grouping = GroupMode::Status;
            } else if phase == 2 {
                self.expanded = false;
            }
            self.refresh();
            let mode = if self.motion.shell_size < before { Collapse } else { Expand };
            let start = Instant::now();
            let mut seen = false;
            for i in 1..=50 {
                self.panel_tick_at(start + std::time::Duration::from_millis(i * 30));
                seen |= self.motion.fringe.rim_frame().is_some_and(|r| {
                    r.mode == mode && r.env_alpha() > 0.1 && r.flow_t() > 0.2
                        && VIEW.with(|v| v.borrow().rim_flow == Some(r))
                });
                if !self.motion.panel.moving() && !self.motion.rim.is_active() {
                    break;
                }
            }
            if !seen || self.motion.panel.moving() || self.motion.rim.is_active()
                || self.motion.fringe.rim_frame().is_some() || self.dpi != compact_dpi
                || VIEW.with(|v| v.borrow().panel.is_some()) != self.expanded {
                eprintln!("Unexpected window motion in phase {phase}, visible flow = {seen}");
                ok = false;
                break;
            }
        }
        (self.dock, self.expanded, self.page, self.grouping, self.prefs.values[4],
            self.prefs.values[7], self.motion.system_reduced, self.motion.system_eco,
            self.motion.smoke) = saved;
        self.refresh();
        ok
    }

    pub(super) unsafe fn smoke_pet(&mut self) -> bool {
        self.pet_on = true;
        self.snapshot["pet"] = json!({"pose":1,"count":0,"revision":1,"mode":"reduced"});
        if !self.draw_pet(false) || self.pet_frame.is_none() {
            return crate::windows::smoke_failure();
        }
        self.draw_pet(false); // settle a per-monitor DPI change
        if (0..100).any(|_| self.draw_pet(false)) || !PET_VIEW.with(|v| v.borrow().smoke_sprite()) {
            return crate::windows::smoke_failure();
        }
        for pose in [2, 3, 7, 5, 4] {
            self.snapshot["pet"]["pose"] = json!(pose);
            if !self.draw_pet(false) || self.pet_frame.is_none_or(|f| f.sprite != (pose, 0)) {
                return crate::windows::smoke_failure();
            }
        }
        // Identical low-power frames still need a repaint for a changed
        // badge, including transitions that reuse both pose and clip.
        for (pose, mood, row) in [(1,7,8), (1,8,8), (5,12,5), (5,13,0), (5,14,0)] {
            self.snapshot["pet"]["pose"] = json!(pose);
            self.snapshot["pet"]["mood"] = json!(mood);
            if !self.draw_pet(false)
                || self.pet_frame.is_none_or(|f| f.mood != mood || f.clip != Some(row))
                || self.draw_pet(false)
            {
                return crate::windows::smoke_failure();
            }
        }
        self.snapshot["pet"]["mood"] = Value::Null;
        self.snapshot["pet"]["pose"] = json!(4);
        self.snapshot["pet"]["count"] = json!(2);
        if !self.draw_pet(false) || self.draw_pet(false) {
            return crate::windows::smoke_failure();
        }
        let original_notifications = self.snapshot["notifications"].clone();
        for numbered in [false, true] {
            self.snapshot["notifications"]["showCounts"] = json!(numbered);
            if !self.draw_pet(false)
                || self.pet_frame.is_none_or(|f| f.numbered != numbered)
                || self.draw_pet(false)
            {
                return crate::windows::smoke_failure();
            }
        }
        self.snapshot["notifications"] = original_notifications;
        self.snapshot["pet"]["revision"] = json!(2);
        if !self.draw_pet(false) {
            return crate::windows::smoke_failure();
        }
        self.pet_frame.as_mut().unwrap().dpi += 1;
        if !self.draw_pet(false) {
            return crate::windows::smoke_failure();
        }
        // Sample two complete loops through the native painting path. Only
        // the companion window may be dirtied, even at a cycle boundary.
        let policy = (self.motion.system_reduced, self.motion.system_eco);
        (self.motion.system_reduced, self.motion.system_eco) = (false, false);
        self.snapshot["pet"] = json!({"pose":1,"count":0,"revision":2,"mode":"auto"});
        let start = Instant::now();
        UpdateWindow(self.hwnd);
        for step in 0..=24 {
            let at = start + std::time::Duration::from_millis(step * 80);
            let frame = 1 + (step % 12) as u8;
            if !self.draw_pet_at(true, at)
                || self.pet_frame.is_none_or(|f| f.sprite != (1, frame))
                || self.draw_pet_at(false, at)
                || GetUpdateRect(self.hwnd, null_mut(), 0) != 0
            {
                return crate::windows::smoke_failure();
            }
            UpdateWindow(self.pet);
        }
        (self.motion.system_reduced, self.motion.system_eco) = policy;
        self.hidden = true;
        self.draw_pet(false);
        if self.draw_pet(true) || self.pet_frame.is_some() || IsWindowVisible(self.pet) != 0 {
            return crate::windows::smoke_failure();
        }
        self.hidden = false;
        self.snapshot();
        self.act(Cmd::Settings);
        if !self
            .layout(96)
            .hits
            .iter()
            .any(|(_, cmd)| *cmd == Cmd::Appearance)
        {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::Appearance);
        self.act(Cmd::PetTheme("ocean"));
        self.act(Cmd::PetMode("eco"));
        if !self.motion.fringe.smoke(self.hwnd)
            || self.snapshot["pet"]["theme"] != "ocean"
            || self.snapshot["pet"]["mode"] != "eco"
            || !VIEW.with(|v| v.borrow().smoke_named(self.hwnd, "agenthub-pet.bmp"))
            || !VIEW.with(|v| v.borrow().smoke_named(self.hwnd, "agenthub-edges.bmp"))
        {
            return crate::windows::smoke_failure();
        }
        let old = self.dock;
        for dock in [Dock::Free, Dock::Top, Dock::Left, Dock::Right] {
            self.dock = dock;
            for dpi in [96, 144, 192] {
                let f = self.layout(dpi);
                if !f.smoke_reveal() {
                    return crate::windows::smoke_failure();
                }
                for target in [
                    Cmd::Pet,
                    Cmd::PetTheme("ocean"),
                    Cmd::PetMode("reduced"),
                    Cmd::ImportSkin,
                    Cmd::ResetSkin,
                ] {
                    let Some((area, _)) = f.hits.iter().find(|(_, c)| *c == target) else {
                        return crate::windows::smoke_failure();
                    };
                    let hit = f.at(px(dpi, area.0 + area.2 / 2), px(dpi, area.1 + area.3 / 2));
                    if hit.is_none_or(|i| f.hits[i].1 != target) {
                        return crate::windows::smoke_failure();
                    }
                }
            }
        }
        self.dock = old;
        self.act(Cmd::ResetSkin);
        if self.snapshot["pet"]["theme"] != "classic" || self.snapshot["pet"]["mode"] != "auto" {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::Pet);
        self.act(Cmd::Back);
        if self.page != Page::Settings || self.pet_frame.is_some() {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::Back);
        self.page == Page::Tasks
    }
}
