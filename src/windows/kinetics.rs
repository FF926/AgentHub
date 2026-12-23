//! Motion is sampled from monotonic time. A delayed WM_TIMER
//! skips missed frames instead of queuing redraws or extending the animation.
use std::time::Instant;

pub(crate) const SLEEP_AFTER_MS: u128 = 45_000;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Auto,
    Eco,
    Reduced,
}

#[derive(Default)]
pub(super) struct PetClock {
    base: u8,
    cue: String,
    mode: Mode,
    started: Option<Instant>,
    action: Option<u8>,
}

impl PetClock {
    pub fn observe(&mut self, now: Instant, pose: u8, cue: &str, mode: Mode) -> bool {
        let changed = self.started.is_none() || pose != self.base || cue != self.cue;
        if !changed && self.mode == mode {
            return false;
        }
        let action = match pose {
            // Successful completion is explicitly signalled by the core.
            // A dropout, failure or cancellation must never celebrate.
            1..=3 => Some(pose),
            4 | 5 | 7 if !cue.is_empty() => Some(pose),
            _ => None,
        };
        // Auto follows the live state, including after leaving power saving.
        // Eco only plays a short clip when a *new* alert arrives.
        self.action =
            action.filter(|&a| mode == Mode::Auto || (changed && mode == Mode::Eco && a >= 4));
        if changed {
            self.started = Some(now);
            self.base = pose;
            self.cue.clear();
            self.cue.push_str(cue);
        }
        self.mode = mode;
        true
    }

    pub fn wake(&mut self, now: Instant) -> bool {
        if self.base != 0 || self.sample(now).1 != 0 {
            return false;
        }
        self.started = Some(now);
        self.action = None;
        true
    }

    pub fn elapsed_ms(&self, now: Instant) -> u128 {
        self.started.map_or(0, |t| now.saturating_duration_since(t).as_millis())
    }

    /// (pose, frame, milliseconds to next change). None means no wakeup.
    pub fn sample(&self, now: Instant) -> (u8, u8, Option<u32>) {
        let elapsed = self.elapsed_ms(now);
        if let Some(action) = self.action {
            let sample =
                |period: u128, frame: u8| (action, frame, Some((period - elapsed % period) as u32));
            if self.mode == Mode::Auto {
                // Frame 0 is a still. Wrapping through it would drop both
                // paws once per cycle, even while the task is ongoing.
                let cycle = u128::from(agenthub::pet::FRAME_COUNT - 1);
                return sample(80, 1 + (elapsed / 80 % cycle) as u8);
            }
            if elapsed < 3 * 160 {
                return sample(160, 2 + 4 * (elapsed / 160) as u8);
            }
        }
        match self.base {
            0 if elapsed >= SLEEP_AFTER_MS => (6, 0, None),
            0 => (0, 0, Some((SLEEP_AFTER_MS - elapsed) as u32)),
            pose => (pose, 0, None),
        }
    }
}

/// The strip and panel have a transparent gap. Keep it click-through, but
/// allow a deliberate crossing and ignore stale Win32 timer deliveries.
#[derive(Default)]
pub(super) struct HoverExit(Option<Instant>);

impl HoverExit {
    #[cfg(test)]
    pub fn arm(&mut self, now: Instant, crossing: bool) -> u32 {
        let delay = if crossing { 680 } else { 340 };
        self.arm_for(now, delay as u32)
    }
    pub fn arm_for(&mut self, now: Instant, ms: u32) -> u32 {
        let delay = u64::from(ms);
        self.0 = Some(now + std::time::Duration::from_millis(delay));
        delay as u32
    }
    pub fn expired(&self, now: Instant) -> bool {
        self.0.is_some_and(|deadline| now >= deadline)
    }
    pub fn cancel(&mut self) -> bool {
        self.0.take().is_some()
    }
}

// A display-time cubic curve, with the timeline on its x axis. The tray
// unroll and tab timings follow Magpie's public panel interaction design.
// Solve x(t) with bounded Newton steps; never advance by a frame count.
fn glide(time: f64, content: bool) -> f64 {
    if time <= 0. || time >= 1. { return time.clamp(0., 1.); }
    let (x1, x2, y1) = if content { (0.25, 0.10, 0.30) } else { (0.23, 0.32, 1.) };
    let (a, b, c) = (1. + 3. * (x1 - x2), 3. * (x2 - 2. * x1), 3. * x1);
    let mut t = time;
    for _ in 0..7 {
        let error = t * (c + t * (b + t * a)) - time;
        if error.abs() < 1e-8 { break; }
        t = (t - error / (c + t * (2. * b + t * 3. * a))).clamp(0., 1.);
    }
    let u = 1. - t;
    t * (3. * y1 * u * u + t * (3. * u + t))
}

struct Track {
    value: f32,
    end: f32,
    flight: Option<(Instant, f32, f64)>,
}

impl Track {
    fn at(value: f32) -> Self {
        Self { value, end: value, flight: None }
    }

    fn aim(&mut self, now: Instant, end: f32, ms: f64) {
        // An update may arrive before the previous timer paints. The last
        // presented value is the only safe starting point for a reversal.
        if ms <= 0. || self.value == end {
            *self = Self::at(end);
        } else if self.end != end {
            self.flight = Some((now, self.value, ms));
            self.end = end;
        }
    }

    fn sample(&mut self, now: Instant, content: bool) {
        let Some((start, origin, ms)) = self.flight else { return };
        let elapsed = now.saturating_duration_since(start).as_secs_f64() * 1000.;
        if elapsed >= ms {
            *self = Self::at(self.end);
        } else {
            self.value = (origin as f64 + f64::from(self.end - origin) * glide(elapsed / ms, content)) as f32;
        }
    }
}

pub(super) struct Panel {
    pub open: bool,
    edge: Track,
    body: Track,
    shade: Track,
}

impl Panel {
    pub fn new() -> Self {
        Self { open: true, edge: Track::at(1.), body: Track::at(0.), shade: Track::at(0.) }
    }

    pub fn moving(&self) -> bool {
        self.edge.flight.is_some() || self.body.flight.is_some() || self.shade.flight.is_some()
    }

    pub fn target(&mut self, now: Instant, open: bool, allow_motion: bool) {
        let end = if open { 1. } else { 0. };
        if !allow_motion || self.open != open {
            let distance = if allow_motion { f64::from(end - self.edge.value).abs().sqrt() } else { 0. };
            self.edge.aim(now, end, distance * if open { 340. } else { 260. });
            self.shade.aim(now, 1. - end, distance * if open { 320. } else { 260. });
            if !open || !allow_motion {
                // Freeze the current height during a fold, even when the
                // destination tab was still growing a moment ago.
                self.body = Track::at(self.body.value);
            }
        }
        self.open = open;
    }

    pub fn layout(&mut self, now: Instant, height: i32, switched: bool, animate: bool) {
        let live = animate && self.edge.value > 0. && self.body.value > 0.;
        self.body.aim(now, height as f32, if live { 240. } else { 0. });
        if switched && live && self.shade.value < 0.55 {
            // Fade only the new, already laid-out page. Never cache pixels
            // from a preceding conversation or duplicate a native editor.
            self.shade = Track::at(0.55);
            self.shade.aim(now, 0., 240.);
        }
    }

    pub fn position(&mut self, now: Instant) -> f32 {
        self.edge.sample(now, false);
        self.body.sample(now, false);
        self.shade.sample(now, true);
        self.edge.value
    }

    pub fn height(&self) -> i32 {
        self.body.value.round() as i32
    }

    pub fn veil(&self) -> u8 {
        (self.shade.value * 115.).round() as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn auto_keeps_phase_across_refreshes_and_wraps_directly_to_motion() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for pose in [1, 2, 3, 4, 5, 7] {
            let mut pet = PetClock::default();
            let cue = if pose <= 3 { "" } else { "A" };
            assert!(pet.observe(start, pose, cue, Mode::Auto));
            for step in 0..62 {
                let t = at(step * 80);
                let frame = (step % 12 + 1) as u8;
                assert_eq!(pet.sample(t), (pose, frame, Some(80)));
                assert!(!pet.observe(at(step * 80 + 79), pose, cue, Mode::Auto));
                assert_eq!(pet.sample(at(step * 80 + 79)), (pose, frame, Some(1)));
            }
            // Delayed delivery skips missed samples and stays aligned.
            assert_eq!(pet.sample(at(5_791)), (pose, 1, Some(49)));
            assert!(pet.observe(at(6_000), 0, "", Mode::Auto));
            assert_eq!(pet.sample(at(6_000)), (0, 0, Some(45_000)));
            assert_eq!(pet.sample(at(51_000)), (6, 0, None));
        }
    }

    #[test]
    fn only_valid_cues_loop_and_a_new_request_starts_its_own_cycle() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pet = PetClock::default();
        for pose in [4, 5, 7] {
            assert!(pet.observe(start, pose, "", Mode::Auto));
            assert_eq!(pet.sample(start), (pose, 0, None));
            assert!(pet.observe(at(1), pose, "A", Mode::Auto));
            assert_eq!(pet.sample(at(1_441)), (pose, 7, Some(80)));
            assert!(pet.observe(at(1_442), pose, "B", Mode::Auto));
            assert_eq!(pet.sample(at(1_442)), (pose, 1, Some(80)));
            assert!(pet.observe(at(1_443), pose, "", Mode::Auto));
            assert_eq!(pet.sample(at(1_444)), (pose, 0, None));
        }
    }

    #[test]
    fn sleep_wake_and_power_policy() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pet = PetClock::default();
        pet.observe(start, 1, "", Mode::Eco);
        assert_eq!(pet.sample(start), (1, 0, None));
        pet.observe(at(1), 5, "finished-a", Mode::Eco);
        for (ms, frame) in [(1, 2), (161, 6), (321, 10)] {
            assert_eq!(pet.sample(at(ms)), (5, frame, Some(160)));
        }
        assert_eq!(pet.sample(at(481)), (5, 0, None));
        pet.observe(at(500), 0, "", Mode::Eco);
        assert_eq!(pet.sample(at(45_500)), (6, 0, None));
        pet.observe(at(45_002), 4, "A", Mode::Eco);
        assert_eq!(pet.sample(at(45_002)), (4, 2, Some(160)));
        pet.observe(at(45_003), 4, "A", Mode::Reduced);
        assert_eq!(pet.sample(at(45_003)), (4, 0, None));
        pet.observe(at(45_004), 4, "A", Mode::Auto);
        assert_eq!(pet.sample(at(45_004)), (4, 1, Some(78)));
        pet.observe(at(45_005), 4, "A", Mode::Eco);
        assert_eq!(pet.sample(at(45_005)), (4, 0, None));
        pet.observe(at(45_005), 4, "B", Mode::Reduced);
        assert_eq!(pet.sample(at(45_005)), (4, 0, None));
    }

    #[test]
    fn interrupted_work_never_celebrates_and_approval_is_distinct() {
        let mut pet = PetClock::default();
        let start = Instant::now();
        pet.observe(start, 1, "", Mode::Auto);
        pet.observe(start, 0, "", Mode::Auto);
        assert_eq!(pet.sample(start), (0, 0, Some(45000)));
        for pose in [7, 4, 5] {
            pet.observe(start, pose, "A", Mode::Auto);
            assert_eq!(pet.sample(start), (pose, 1, Some(80)));
            assert!(!pet.observe(start, pose, "A", Mode::Auto));
            assert_eq!(
                pet.sample(start + Duration::from_secs(1)),
                (pose, 1, Some(40))
            );
            pet.observe(start, pose, "B", Mode::Reduced);
            assert_eq!(pet.sample(start), (pose, 0, None));
        }
    }

    #[test]
    fn interaction_wakes_idle_without_replaying_alerts() {
        let start = Instant::now();
        let mut pet = PetClock::default();
        pet.observe(start, 0, "", Mode::Auto);
        let later = start + Duration::from_secs(90);
        assert_eq!(pet.sample(later), (6, 0, None));
        assert!(pet.wake(later));
        assert_eq!(pet.sample(later), (0, 0, Some(45_000)));
        pet.observe(later, 4, "A", Mode::Auto);
        assert!(!pet.wake(later + Duration::from_secs(2)));
        assert_eq!(pet.sample(later + Duration::from_secs(2)), (4, 2, Some(80)));
    }

    #[test]
    fn slow_gap_crossings_and_stale_leave_timers_do_not_fold_a_reentered_panel() {
        let mut exit = HoverExit::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(exit.arm(start, true), 680);
        assert!(!exit.expired(at(400)));
        assert!(exit.cancel());
        assert!(!exit.expired(at(680)));
        assert_eq!(exit.arm(at(600), false), 340);
        assert!(!exit.expired(at(680)));
        assert!(exit.expired(at(940)));
        assert!(exit.cancel());
        assert!(!exit.cancel());
    }

    #[test]
    fn reverse_uses_last_presented_clip_even_when_timer_is_late() {
        let mut panel = Panel::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        panel.target(start, false, true);
        panel.target(at(80), true, true); // no intermediate frame
        assert!(!panel.moving());
        assert_eq!(panel.position(at(80)), 1.);
        panel.target(at(81), false, true);
        let last = panel.position(at(121));
        panel.target(at(220), true, true);
        assert_eq!(panel.position(at(220)), last);
        let next = panel.position(at(245));
        panel.target(at(288), false, true);
        assert_eq!(panel.position(at(288)), next);
        assert_eq!(panel.position(at(599)), 0.);
        assert!(!panel.moving());
    }

    #[test]
    fn panel_timing_and_partial_reversals_do_not_restart_on_refresh() {
        let mut panel = Panel::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        panel.target(start, false, false);
        panel.target(start, true, true);
        assert!((0.86..0.88).contains(&panel.position(at(110))));
        assert!((0.96..0.97).contains(&panel.position(at(170))));
        assert_eq!(panel.position(at(340)), 1.);
        assert!(!panel.moving());
        panel.target(at(340), false, true);
        let last = panel.position(at(380));
        assert!((0.42..0.44).contains(&last));
        panel.target(at(382), true, true);
        assert_eq!(panel.position(at(382)), last);
        for ms in 383..645 {
            panel.target(at(ms), true, true);
            panel.position(at(ms));
        }
        assert_eq!(panel.position(at(645)), 1.);
        assert!(!panel.moving());
        panel.target(at(650), false, true);
        assert_eq!(panel.position(at(910)), 0.);
        assert!(!panel.moving());
    }

    #[test]
    fn switching_destinations_and_folding_use_the_last_displayed_height() {
        let mut panel = Panel::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        panel.layout(start, 218, false, true);
        panel.layout(at(1), 468, true, true);
        panel.position(at(61));
        let h = panel.height();
        assert!((218..468).contains(&h));
        panel.layout(at(90), 304, true, true);
        panel.position(at(90));
        assert_eq!(panel.height(), h);
        panel.target(at(102), false, true);
        let last = panel.position(at(121));
        assert_eq!(panel.height(), h);
        panel.target(at(122), true, true);
        panel.layout(at(122), 520, true, true);
        assert_eq!(panel.position(at(122)), last);
        assert_eq!(panel.height(), h);
        for ms in 123..365 {
            panel.layout(at(ms), 520, false, true);
            panel.position(at(ms));
        }
        assert_eq!(panel.height(), 520);
        assert_eq!(panel.veil(), 0);
        assert!(!panel.moving());
        panel.layout(at(370), 520, true, true);
        assert!(panel.veil() > 0);
        panel.target(at(377), true, false);
        panel.layout(at(377), 254, true, false);
        assert_eq!(panel.height(), 254);
        assert_eq!(panel.veil(), 0);
        assert!(!panel.moving());
    }

    #[test]
    fn curves_are_monotone_and_never_overshoot() {
        for content in [true, false] {
            let mut previous = 0.;
            for tick in 0..=1000 {
                let next = glide(f64::from(tick) / 1000., content);
                assert!((previous..=1.).contains(&next));
                previous = next;
            }
            assert_eq!(previous, 1.);
        }
    }

    #[test]
    fn clipped_panel_reverses_without_jump_and_stops() {
        let mut panel = Panel::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        panel.target(start, false, true);
        let mid = panel.position(at(75));
        assert!((0.16..0.18).contains(&mid));
        panel.target(at(75), true, true);
        assert_eq!(panel.position(at(75)), mid);
        let mut previous = mid;
        for ms in 76..395 {
            panel.target(at(ms), true, true);
            let value = panel.position(at(ms));
            assert!((previous..=1.).contains(&value));
            previous = value;
        }
        assert_eq!(panel.position(at(395)), 1.);
        assert!(!panel.moving());
        panel.target(at(396), false, true);
        let mut previous = 1.;
        for ms in 397..656 {
            let value = panel.position(at(ms));
            assert!((0.0..=previous).contains(&value));
            previous = value;
        }
        assert_eq!(panel.position(at(656)), 0.);
        assert!(!panel.moving());
        panel.target(at(657), true, true);
        panel.target(at(658), true, false);
        assert_eq!(panel.position(at(658)), 1.);
        assert!(!panel.moving());
    }
}
