//! One detent moves one conversation. Touchpads report partial detents;
//! keep fractional positions and follow those gestures without extra inertia.
use super::model::TASK_ROW_HEIGHT;
use std::time::Instant;

pub(super) const VISIBLE: usize = 4;

#[derive(Default)]
pub(super) struct Scroll {
    shown: f64,
    destination: f64,
    pulses: Vec<(Instant, f64)>,
}

fn limit(count: usize) -> f64 {
    (count.saturating_sub(VISIBLE) as f64) * f64::from(TASK_ROW_HEIGHT)
}

/// Time-based ease with a soft start and zero velocity and acceleration at rest.
/// Both the task viewport and the native text overlay use this same curve.
pub(super) fn glide_remaining(t:f64)->f64 {
    let u=t.clamp(0.,1.);
    (1.-u).powi(3)*(1.+3.*u)
}

impl Scroll {
    pub fn first(&self) -> usize {
        self.shown.round() as usize / TASK_ROW_HEIGHT as usize
    }
    pub fn shift(&self) -> i32 {
        (self.shown.round() as usize % TASK_ROW_HEIGHT as usize) as i32
    }
    pub fn moving(&self) -> bool {
        !self.pulses.is_empty()
    }
    pub fn stop(&mut self) {
        self.pulses.clear();
        self.destination = self.shown;
    }
    pub fn finish(&mut self) {
        self.shown = self.destination;
        self.stop();
    }
    pub fn clamp(&mut self, count: usize) {
        let max = limit(count);
        if self.shown > max || self.destination > max {
            self.shown = self.shown.min(max);
            self.stop();
        }
    }

    pub fn wheel(&mut self, now: Instant, delta: i16, count: usize, smooth: bool) {
        self.clamp(count);
        if delta == 0 {
            return;
        }
        let distance = -f64::from(delta) * f64::from(TASK_ROW_HEIGHT) / 120.;
        let reverse = (self.destination - self.shown) * distance < 0.;
        let direct = !smooth || delta % 120 != 0;
        let from = if reverse || direct {
            self.shown
        } else {
            self.destination
        };
        let to = (from + distance).clamp(0., limit(count));
        if !direct && to == self.destination {
            return;
        }
        if reverse || direct {
            self.stop();
        }
        let step = to - self.destination;
        self.destination = to;
        if direct || to == self.shown {
            self.finish();
        } else {
            // Each notch finishes on its own clock. Merge input arriving in
            // the same 4ms bucket, never restart an already visible glide.
            if let Some((time, amount)) = self.pulses.last_mut() {
                if now.saturating_duration_since(*time).as_millis() < 4 {
                    *amount += step;
                    return;
                }
            }
            self.pulses.push((now, step));
        }
    }

    pub fn sample(&mut self, now: Instant) {
        let mut remaining = 0.;
        self.pulses.retain(|&(start, step)| {
            let t = now.saturating_duration_since(start).as_secs_f64() / 0.155;
            if t >= 1. {
                return false;
            }
            remaining += step * glide_remaining(t);
            true
        });
        self.shown = self.destination - remaining;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn shared_glide_is_monotone_and_has_no_initial_kick() {
        assert_eq!(glide_remaining(-0.1),1.);
        assert_eq!(glide_remaining(1.2),0.);
        assert!(glide_remaining(0.01)>0.999);
        for step in 0..100 {
            assert!(glide_remaining(step as f64/100.)>=glide_remaining((step+1) as f64/100.));
        }
    }

    #[test]
    fn touchpad_deltas_accumulate_and_reverse_without_whole_page_jumps() {
        let mut s = Scroll::default();
        let now = Instant::now();
        for step in 1..=120 {
            s.wheel(now, -1, 12, true);
            assert_eq!(
                s.first() * 104 + s.shift() as usize,
                (step * 104 + 60) / 120
            );
            assert!(!s.moving());
        }
        s.wheel(now, 30, 12, true);
        assert_eq!((s.first(), s.shift()), (0, 78));
        s.wheel(now, 120, 12, false);
        assert_eq!((s.first(), s.shift()), (0, 0));
    }

    #[test]
    fn coarse_wheel_reverses_at_visible_frame_and_converges() {
        let mut s = Scroll::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        s.wheel(now, -120, 30, true);
        s.sample(at(32));
        let shown = s.shift();
        assert!((1..104).contains(&shown));
        s.wheel(at(35), -120, 30, true);
        s.wheel(at(40), 120, 30, true);
        assert_eq!(s.shift(), shown);
        s.sample(at(56));
        assert!(s.shift() < shown);
        s.sample(at(200));
        assert!(!s.moving());
        assert_eq!((s.first(), s.shift()), (0, 0));
        s.wheel(at(250), -120, 30, true);
        s.wheel(at(270), -120, 30, true);
        s.sample(at(500));
        assert_eq!((s.first(), s.shift()), (2, 0));
    }

    #[test]
    fn new_notches_do_not_restart_the_first_or_advance_before_a_tick() {
        let mut s = Scroll::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        s.wheel(now, -120, 20, true);
        s.sample(at(40));
        let first = s.shift();
        s.wheel(at(60), -120, 20, true);
        assert_eq!(s.shift(), first);
        s.sample(at(155));
        let mut second = Scroll::default();
        second.wheel(at(60), -120, 20, true);
        second.sample(at(155));
        assert_eq!((s.first(), s.shift()), (1, second.shift()));
        s.sample(at(215));
        assert_eq!((s.first(), s.shift(), s.moving()), (2, 0, false));
    }

    #[test]
    fn edge_shrink_click_and_reduced_motion_cancel_late_ticks() {
        let mut s = Scroll::default();
        let now = Instant::now();
        s.wheel(now, -120, 4, true);
        assert!(!s.moving());
        s.wheel(now, -480, 7, false);
        assert_eq!(s.first(), 3);
        assert!(!s.moving());
        s.wheel(now, -120, 7, true);
        assert!(!s.moving());
        s.wheel(now, 120, 7, true);
        s.sample(now + Duration::from_millis(32));
        let shift = s.shift();
        s.stop();
        s.sample(now + Duration::from_secs(3));
        assert_eq!(s.shift(), shift);
        s.clamp(5);
        assert_eq!((s.first(), s.shift()), (1, 0));
        s.wheel(now, -480, 12, true);
        s.clamp(0);
        assert!(!s.moving());
        assert_eq!((s.first(), s.shift()), (0, 0));
    }
}
