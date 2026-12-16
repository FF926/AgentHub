//! Motion is a short sequence sampled from monotonic time. A delayed WM_TIMER
//! skips missed frames instead of queuing redraws or extending the animation.
use std::time::Instant;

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
        // Changing just the preference must not replay the previous alert.
        let action = match pose {
            // Successful completion is explicitly signalled by the core.
            // A dropout, failure or cancellation must never celebrate.
            1..=3 => Some(pose),
            4 | 5 | 7 if !cue.is_empty() => Some(pose),
            _ => None,
        };
        self.action =
            action.filter(|&a| changed && (mode == Mode::Auto || (mode == Mode::Eco && a >= 4)));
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

    /// (pose, frame, milliseconds to next change). None means no wakeup.
    pub fn sample(&self, now: Instant) -> (u8, u8, Option<u32>) {
        let elapsed = self
            .started
            .map_or(0, |t| now.saturating_duration_since(t).as_millis());
        if let Some(action) = self.action {
            let (period, frames) = if self.mode == Mode::Eco {
                (160, 3)
            } else {
                (80, 12)
            };
            let step = elapsed / period;
            if step < frames {
                let frame = if self.mode == Mode::Eco {
                    step * 4 + 2
                } else {
                    step + 1
                };
                return (
                    action,
                    frame as u8,
                    Some((period - elapsed % period) as u32),
                );
            }
        }
        match self.base {
            0 if elapsed >= 45_000 => (6, 0, None),
            0 => (0, 0, Some((45_000 - elapsed) as u32)),
            pose => (pose, 0, None),
        }
    }
}

/// The strip and panel have a transparent gap. Keep it click-through, but
/// allow a deliberate crossing and ignore stale Win32 timer deliveries.
#[derive(Default)]
pub(super) struct HoverExit(Option<Instant>);

impl HoverExit {
    pub fn arm(&mut self, now: Instant, crossing: bool) -> u32 {
        let delay = if crossing { 680 } else { 340 };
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

pub(super) struct Panel {
    pub open: bool,
    transition: Option<(Instant, f32)>,
}

impl Panel {
    pub fn new() -> Self {
        Self {
            open: true,
            transition: None,
        }
    }

    pub fn moving(&self) -> bool {
        self.transition.is_some()
    }

    pub fn target(&mut self, now: Instant, open: bool, allow_motion: bool) {
        if !allow_motion {
            self.transition = None;
        } else if self.open != open {
            self.transition = Some((now, self.position(now)));
        }
        self.open = open;
    }

    pub fn position(&mut self, now: Instant) -> f32 {
        let end = if self.open { 1. } else { 0. };
        let Some((start, origin)) = self.transition else {
            return end;
        };
        let ms = now.saturating_duration_since(start).as_secs_f32() * 1000.;
        let t = ms / if self.open { 240. } else { 150. };
        if t >= 1. {
            self.transition = None;
            return end;
        }
        // The clipping region must stay within the final window. Settle
        // gently inwards after the first extension instead of overshooting it.
        let eased = if !self.open {
            t * t * (3. - 2. * t)
        } else if t < 0.65 {
            1. - (1. - t / 0.65).powi(2)
        } else {
            1. - 0.014 * ((t - 0.65) / 0.35 * std::f32::consts::PI).sin().powi(2)
        };
        origin + (end - origin) * eased
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn one_burst_per_pose_and_request() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pet = PetClock::default();
        for pose in 1..=3 {
            let t = start + Duration::from_millis(100 * pose as u64);
            assert!(pet.observe(t, pose, "", Mode::Auto));
            assert_eq!(pet.sample(t), (pose, 1, Some(80)));
            assert!(!pet.observe(t, pose, "", Mode::Auto));
        }
        assert!(pet.observe(at(400), 4, "A", Mode::Auto));
        assert!(!pet.observe(at(1359), 4, "A", Mode::Auto));
        assert_eq!(pet.sample(at(1359)), (4, 12, Some(1)));
        assert_eq!(pet.sample(at(1360)), (4, 0, None));
        assert!(pet.observe(at(1361), 4, "B", Mode::Auto));
        assert_eq!(pet.sample(at(1361)), (4, 1, Some(80)));
        assert_eq!(pet.sample(at(3000)), (4, 0, None));
        assert!(pet.observe(at(3001), 0, "", Mode::Auto));
        assert_eq!(pet.sample(at(3001)), (0, 0, Some(45_000)));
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
        assert_eq!(pet.sample(at(45_004)), (4, 0, None));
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
            assert_eq!(pet.sample(start + Duration::from_secs(1)), (pose, 0, None));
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
        assert_eq!(pet.sample(later + Duration::from_secs(2)), (4, 0, None));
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
    fn clipped_panel_reverses_without_jump_and_stops() {
        let mut panel = Panel::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        panel.target(start, false, true);
        let mid = panel.position(at(75));
        assert_eq!(mid, 0.5);
        panel.target(at(75), true, true);
        assert_eq!(panel.position(at(75)), mid);
        for ms in 76..315 {
            panel.target(at(ms), true, true);
            assert!((mid..=1.).contains(&panel.position(at(ms))));
        }
        assert_eq!(panel.position(at(315)), 1.);
        assert!(!panel.moving());
        panel.target(at(316), false, true);
        assert_eq!(panel.position(at(466)), 0.);
        assert!(!panel.moving());
        panel.target(at(467), true, true);
        panel.target(at(468), true, false);
        assert_eq!(panel.position(at(468)), 1.);
        assert!(!panel.moving());
    }
}
