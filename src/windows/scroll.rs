//! One detent moves one conversation. Touchpads report partial detents;
//! keep fractional positions and follow those gestures without extra inertia.
use super::model::TASK_ROW_HEIGHT;
use std::time::Instant;

pub(super) const VISIBLE: usize = 4;

#[derive(Default)]
pub(super) struct Scroll {
    shown: f64,
    destination: f64,
    start: Option<(Instant, f64)>,
}

fn limit(count: usize) -> f64 {
    (count.saturating_sub(VISIBLE) as f64) * f64::from(TASK_ROW_HEIGHT)
}

impl Scroll {
    pub fn first(&self) -> usize {
        self.shown.round() as usize / TASK_ROW_HEIGHT as usize
    }
    pub fn shift(&self) -> i32 {
        (self.shown.round() as usize % TASK_ROW_HEIGHT as usize) as i32
    }
    pub fn moving(&self) -> bool {
        self.start.is_some()
    }
    pub fn stop(&mut self) {
        self.start = None;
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
        self.destination = to;
        if direct || to == self.shown {
            self.finish();
        } else {
            self.start = Some((now, self.shown));
        }
    }

    pub fn sample(&mut self, now: Instant) {
        if let Some((start, from)) = self.start {
            let t = now.saturating_duration_since(start).as_secs_f64() / 0.155;
            if t >= 1. {
                self.finish();
            } else {
                self.shown = self.destination + (from - self.destination) * (1. - t).powi(3);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
