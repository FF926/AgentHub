//! Motion is sampled from monotonic time. A delayed WM_TIMER
//! skips missed frames instead of queuing redraws or extending the animation.
//!
//! Shell expansion/collapse uses a dual-axis critically damped spring engine
//! ported directly from `agenthub_motion_system.html` (`LiquidEngine`):
//! - stiffness = 175.0, damping = 1.00 (zero overshoot, zero tail jitter)
//! - dual-axis stagger: expand cross-axis leads by 28ms, collapse main-axis leads by 32ms
//! - velocity-gated meniscus bow curvature smoothly decays to 0.0
//! - settle threshold < 0.02px, locking directly to floating-point targets (no round())
use std::time::Instant;

pub(crate) const SLEEP_AFTER_MS: u128 = 45_000;

/// Benchmark physical constants from `agenthub_motion_system.html`.
pub const STIFFNESS: f32 = 175.0;
pub const DAMPING_RATIO: f32 = 1.00;
pub const EAR_COMPACT: f32 = 12.0;
pub const EAR_OPEN: f32 = 24.0;
pub const LEAD_EXPAND_MS: f64 = 28.0;
pub const LEAD_COLLAPSE_MS: f64 = 32.0;
pub const SETTLE_POS_EPS: f32 = 0.02;
pub const SETTLE_VEL_EPS: f32 = 0.08;
pub const MAX_DT_SECS: f32 = 0.032;

#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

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
        self.started
            .map_or(0, |t| now.saturating_duration_since(t).as_millis())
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
    pub fn pending(&self) -> bool {
        self.0.is_some()
    }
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

/// Floating-point bounding box + ear/corner targets for `LiquidSpring`.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiquidTarget {
    pub x0: f32,
    pub y0: f32,
    pub w: f32,
    pub h: f32,
    pub ear: f32,
    pub r: f32,
}

impl Default for LiquidTarget {
    fn default() -> Self {
        Self {
            x0: 0.0,
            y0: 0.0,
            w: 0.0,
            h: 0.0,
            ear: 0.0,
            r: 22.0,
        }
    }
}

/// Snapshot of a settled or in-flight shell frame (exact floats, never rounded on settle).
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiquidState {
    pub x0: f32,
    pub y0: f32,
    pub w: f32,
    pub h: f32,
    pub ear: f32,
    pub r: f32,
    pub meniscus_bow: f32,
    pub v_leading: f32,
    pub motion_factor: f32,
    pub content_opacity: f32,
}

/// Critically damped dual-axis liquid spring engine (`stiffness = 175`, `damping = 1.00`).
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct LiquidSpring {
    pub x0: f32,
    pub vx0: f32,
    pub tx0: f32,
    pub y0: f32,
    pub vy0: f32,
    pub ty0: f32,
    pub w: f32,
    pub vw: f32,
    pub tw: f32,
    pub h: f32,
    pub vh: f32,
    pub th: f32,
    pub ear: f32,
    pub vear: f32,
    pub tear: f32,
    pub r: f32,
    pub tr: f32,
    pub v_leading: f32,
    pub expanded: bool,
    pub vertical: bool,
    pub active: bool,
    lead_release_at: Option<Instant>,
    deferred: Option<LiquidTarget>,
    compact_main: f32,
    expanded_main: f32,
    last_tick: Option<Instant>,
}

#[allow(dead_code)]
impl LiquidSpring {
    pub fn snap(target: LiquidTarget, expanded: bool, vertical: bool) -> Self {
        let main = if vertical { target.w } else { target.h };
        Self {
            x0: target.x0,
            vx0: 0.0,
            tx0: target.x0,
            y0: target.y0,
            vy0: 0.0,
            ty0: target.y0,
            w: target.w,
            vw: 0.0,
            tw: target.w,
            h: target.h,
            vh: 0.0,
            th: target.h,
            ear: target.ear,
            vear: 0.0,
            tear: target.ear,
            r: target.r,
            tr: target.r,
            v_leading: 0.0,
            expanded,
            vertical,
            active: false,
            lead_release_at: None,
            deferred: None,
            compact_main: if expanded { 62.0 } else { main.max(1.0) },
            expanded_main: if expanded { main.max(62.0) } else { 310.0 },
            last_tick: None,
        }
    }

    pub fn is_moving(&self) -> bool {
        self.active || self.deferred.is_some()
    }

    pub fn snap_to(&mut self, target: LiquidTarget, expanded: bool, vertical: bool) {
        *self = Self::snap(target, expanded, vertical);
    }

    /// Retarget with dual-axis stagger:
    /// - Expanding: cross-axis (width for horizontal, height for vertical) leads by 28ms.
    /// - Collapsing: main-axis (height for horizontal, width for vertical) leads by 32ms.
    pub fn aim(
        &mut self,
        now: Instant,
        target: LiquidTarget,
        expanded: bool,
        vertical: bool,
        animate: bool,
    ) {
        self.vertical = vertical;
        if expanded {
            self.expanded_main = if vertical { target.w } else { target.h };
        } else {
            self.compact_main = if vertical { target.w } else { target.h };
        }
        if !animate {
            self.snap_to(target, expanded, vertical);
            return;
        }
        let mode_changed = self.expanded != expanded;
        self.expanded = expanded;
        if !mode_changed {
            // Live height/position refit without restarting dual-axis lead.
            if let Some(pending) = &mut self.deferred {
                *pending = target;
            } else {
                self.tx0 = target.x0;
                self.ty0 = target.y0;
                self.tw = target.w;
                self.th = target.h;
                self.tear = target.ear;
                self.tr = target.r;
            }
            if !self.is_settled() {
                self.active = true;
                self.last_tick.get_or_insert(now);
            }
            return;
        }

        let lead_ms = if expanded {
            LEAD_EXPAND_MS
        } else {
            LEAD_COLLAPSE_MS
        };
        if expanded {
            if vertical {
                self.ty0 = target.y0;
                self.th = target.h;
                self.tear = target.ear;
                self.tr = target.r;
            } else {
                self.tx0 = target.x0;
                self.tw = target.w;
                self.tear = target.ear;
                self.tr = target.r;
            }
        } else if vertical {
            self.tx0 = target.x0;
            self.tw = target.w;
            self.tr = target.r;
        } else {
            self.ty0 = target.y0;
            self.th = target.h;
            self.tr = target.r;
        }
        self.deferred = Some(target);
        self.lead_release_at = Some(now + std::time::Duration::from_secs_f64(lead_ms / 1000.0));
        self.active = true;
        self.last_tick = Some(now);
    }

    pub fn max_error(&self) -> f32 {
        let final_t = self.deferred.unwrap_or(LiquidTarget {
            x0: self.tx0,
            y0: self.ty0,
            w: self.tw,
            h: self.th,
            ear: self.tear,
            r: self.tr,
        });
        (final_t.x0 - self.x0)
            .abs()
            .max((final_t.y0 - self.y0).abs())
            .max((final_t.w - self.w).abs())
            .max((final_t.h - self.h).abs())
            .max((final_t.ear - self.ear).abs())
    }

    fn is_settled(&self) -> bool {
        self.deferred.is_none()
            && (self.tx0 - self.x0).abs() < SETTLE_POS_EPS
            && (self.ty0 - self.y0).abs() < SETTLE_POS_EPS
            && (self.tw - self.w).abs() < SETTLE_POS_EPS
            && (self.th - self.h).abs() < SETTLE_POS_EPS
            && (self.tear - self.ear).abs() < SETTLE_POS_EPS
            && self.vx0.abs() < SETTLE_VEL_EPS
            && self.vy0.abs() < SETTLE_VEL_EPS
            && self.vw.abs() < SETTLE_VEL_EPS
            && self.vh.abs() < SETTLE_VEL_EPS
            && self.vear.abs() < SETTLE_VEL_EPS
    }

    pub fn meniscus_bow(&self) -> f32 {
        let speed_mag = self.v_leading.abs();
        let bow_gate = smoothstep(8.0, 70.0, speed_mag);
        let mut raw = (self.v_leading * 0.014 * bow_gate).clamp(-3.0, 8.0);
        if DAMPING_RATIO >= 0.96 && self.expanded && raw < 0.0 {
            raw = 0.0;
        }
        raw
    }

    pub fn step(&mut self, now: Instant) -> LiquidState {
        if let Some(release_at) = self.lead_release_at {
            if now >= release_at {
                if let Some(target) = self.deferred.take() {
                    self.tx0 = target.x0;
                    self.ty0 = target.y0;
                    self.tw = target.w;
                    self.th = target.h;
                    self.tear = target.ear;
                    self.tr = target.r;
                }
                self.lead_release_at = None;
            }
        }
        if self.active {
            let prev = self.last_tick.replace(now).unwrap_or(now);
            let dt = now
                .saturating_duration_since(prev)
                .as_secs_f32()
                .min(MAX_DT_SECS);
            if dt > 0.0 {
                let sub = 2;
                let hdt = dt / sub as f32;
                let boost = if self.expanded { 1.0 } else { 1.15 };
                let kx = STIFFNESS * boost;
                let ky = STIFFNESS * 0.90 * boost;
                let dx = 2.0 * DAMPING_RATIO * kx.sqrt();
                let dy = 2.0 * DAMPING_RATIO * ky.sqrt();

                for _ in 0..sub {
                    self.vx0 += (-kx * (self.x0 - self.tx0) - dx * self.vx0) * hdt;
                    self.x0 += self.vx0 * hdt;
                    self.vy0 += (-ky * (self.y0 - self.ty0) - dy * self.vy0) * hdt;
                    self.y0 += self.vy0 * hdt;
                    self.vw += (-kx * (self.w - self.tw) - dx * self.vw) * hdt;
                    self.w += self.vw * hdt;
                    self.vh += (-ky * (self.h - self.th) - dy * self.vh) * hdt;
                    self.h += self.vh * hdt;
                    self.vear += (-kx * (self.ear - self.tear) - dx * self.vear) * hdt;
                    self.ear += self.vear * hdt;
                    self.r += (self.tr - self.r) * (hdt * 16.0).min(1.0);
                }
                self.v_leading = if self.vertical { self.vw } else { self.vh };
            }

            if self.is_settled() {
                // Lock to exact floating-point targets; NEVER round() on settle frame.
                self.x0 = self.tx0;
                self.y0 = self.ty0;
                self.w = self.tw;
                self.h = self.th;
                self.ear = self.tear;
                self.r = self.tr;
                self.vx0 = 0.0;
                self.vy0 = 0.0;
                self.vw = 0.0;
                self.vh = 0.0;
                self.vear = 0.0;
                self.v_leading = 0.0;
                self.active = false;
                self.last_tick = None;
            }
        }
        self.state()
    }

    pub fn state(&self) -> LiquidState {
        let cur_main = if self.vertical { self.w } else { self.h };
        let span = (self.expanded_main - self.compact_main).abs().max(80.0);
        let exp_p = ((cur_main - self.compact_main) / span).clamp(0.0, 1.0);
        let speed_mag = self.v_leading.abs();
        let motion_factor =
            (smoothstep(0.0, 150.0, speed_mag) * (1.0 - (exp_p - 0.5).abs() * 1.15)).clamp(0.0, 1.0);
        // Expanding: quick cascade fade-in; collapsing: reverse siphon fade-out.
        let content_opacity = if self.expanded {
            (exp_p * 2.0).clamp(0.0, 1.0)
        } else {
            (exp_p * 1.3).clamp(0.0, 1.0)
        };
        LiquidState {
            x0: self.x0,
            y0: self.y0,
            w: self.w,
            h: self.h,
            ear: self.ear,
            r: self.r,
            meniscus_bow: self.meniscus_bow(),
            v_leading: self.v_leading,
            motion_factor,
            content_opacity,
        }
    }
}

/// Critically damped 1D spring for normalized reveal/height/veil tracks,
/// strictly matching `stiffness = 175`, `damping = 1.00`, `< 0.02px` zero-jitter settle.
#[derive(Clone, Debug)]
struct Spring1D {
    value: f32,
    vel: f32,
    target: f32,
    eps_pos: f32,
    eps_vel: f32,
    stiffness: f32,
    active: bool,
    last: Option<Instant>,
    release_at: Option<Instant>,
    pending_target: Option<f32>,
}

impl Spring1D {
    fn at(value: f32, eps_pos: f32, eps_vel: f32, stiffness: f32) -> Self {
        Self {
            value,
            vel: 0.0,
            target: value,
            eps_pos,
            eps_vel,
            stiffness,
            active: false,
            last: None,
            release_at: None,
            pending_target: None,
        }
    }

    fn aim(&mut self, now: Instant, target: f32, animate: bool, lead_ms: f64, boost: f32) {
        if !animate {
            self.value = target;
            self.vel = 0.0;
            self.target = target;
            self.active = false;
            self.last = None;
            self.release_at = None;
            self.pending_target = None;
            return;
        }
        let effective = self.pending_target.unwrap_or(self.target);
        if (effective - target).abs() < 1e-6 && (self.value - target).abs() < self.eps_pos {
            return;
        }
        self.stiffness = STIFFNESS * boost;
        if lead_ms > 0.0 {
            self.pending_target = Some(target);
            self.release_at = Some(now + std::time::Duration::from_secs_f64(lead_ms / 1000.0));
        } else {
            self.pending_target = None;
            self.release_at = None;
            self.target = target;
        }
        self.active = true;
        self.last.get_or_insert(now);
    }

    fn moving(&self) -> bool {
        self.active || self.pending_target.is_some()
    }

    fn sample(&mut self, now: Instant) -> f32 {
        if let Some(at) = self.release_at {
            if now >= at {
                if let Some(t) = self.pending_target.take() {
                    self.target = t;
                }
                self.release_at = None;
            }
        }
        if !self.active {
            return self.value;
        }
        let prev = self.last.replace(now).unwrap_or(now);
        let dt = now
            .saturating_duration_since(prev)
            .as_secs_f32()
            .min(MAX_DT_SECS);
        if dt > 0.0 {
            let hdt = dt * 0.5;
            let k = self.stiffness;
            let d = 2.0 * DAMPING_RATIO * k.sqrt();
            for _ in 0..2 {
                self.vel += (-k * (self.value - self.target) - d * self.vel) * hdt;
                self.value += self.vel * hdt;
            }
        }
        if self.pending_target.is_none()
            && (self.target - self.value).abs() < self.eps_pos
            && self.vel.abs() < self.eps_vel
        {
            // Exact floating-point settle without rounding jump.
            self.value = self.target;
            self.vel = 0.0;
            self.active = false;
            self.last = None;
        }
        self.value
    }
}

pub(super) struct Panel {
    pub open: bool,
    /// Cross-axis reveal spring (0..1) — leads by 28ms on expand.
    cross: Spring1D,
    /// Main-axis reveal spring (0..1) — leads by 32ms on collapse.
    main: Spring1D,
    /// Dynamic panel content height (exact f32 DIPs, never snapped with round() during settle).
    body: Spring1D,
    /// Continuous optical veil / reverse siphon fade (0..1).
    shade: Spring1D,
    /// Concave ear tension spring (10..18 DIPs matching native MacBook Pro notch fillet).
    ear: Spring1D,
    /// Velocity-gated meniscus bow in DIPs.
    bow: f32,
}

impl Panel {
    pub fn new() -> Self {
        Self {
            open: true,
            cross: Spring1D::at(1.0, 0.0001, 0.0004, STIFFNESS),
            main: Spring1D::at(1.0, 0.0001, 0.0004, STIFFNESS * 0.90),
            body: Spring1D::at(0.0, SETTLE_POS_EPS, SETTLE_VEL_EPS, STIFFNESS * 0.90),
            shade: Spring1D::at(0.0, 0.001, 0.004, STIFFNESS),
            ear: Spring1D::at(EAR_OPEN, SETTLE_POS_EPS, SETTLE_VEL_EPS, STIFFNESS),
            bow: 0.0,
        }
    }

    pub fn moving(&self) -> bool {
        self.cross.moving()
            || self.main.moving()
            || self.body.moving()
            || self.shade.moving()
            || self.ear.moving()
    }

    pub fn target(&mut self, now: Instant, open: bool, allow_motion: bool) {
        let end = if open { 1.0 } else { 0.0 };
        if !allow_motion || self.open != open {
            let boost = if open { 1.0 } else { 1.15 };
            let (cross_lead, main_lead) = if open {
                (0.0, LEAD_EXPAND_MS)
            } else {
                (LEAD_COLLAPSE_MS, 0.0)
            };
            self.cross.aim(now, end, allow_motion, cross_lead, boost);
            self.main.aim(now, end, allow_motion, main_lead, 0.90 * boost);
            self.ear
                .aim(now, if open { EAR_OPEN } else { EAR_COMPACT }, allow_motion, cross_lead, boost);
            self.shade
                .aim(now, 1.0 - end, allow_motion, 0.0, boost);
            if !open || !allow_motion {
                // Freeze the current height during a fold, even when the
                // destination tab was still growing a moment ago.
                let frozen = self.body.value;
                self.body.aim(now, frozen, false, 0.0, 1.0);
                if !allow_motion {
                    self.bow = 0.0;
                }
            }
        }
        self.open = open;
    }

    pub fn layout(&mut self, now: Instant, height: i32, switched: bool, animate: bool) {
        let live = animate && self.main.value > 0.0 && self.body.value > 0.0;
        self.body.aim(now, height as f32, live, 0.0, 0.90);
        if switched && live && self.shade.value < 0.55 {
            // Fade only the new, already laid-out page. Never cache pixels
            // from a preceding conversation or duplicate a native editor.
            self.shade = Spring1D::at(0.55, 0.001, 0.004, STIFFNESS);
            self.shade.aim(now, 0.0, true, 0.0, 1.0);
        }
    }

    pub fn position(&mut self, now: Instant) -> f32 {
        let _ = self.cross.sample(now);
        let main = self.main.sample(now).clamp(0.0, 1.0);
        let _ = self.body.sample(now);
        let _ = self.shade.sample(now);
        let _ = self.ear.sample(now);
        let span = self.body.value.max(196.0);
        let v_leading = self.main.vel * span + self.body.vel;
        let bow_gate = smoothstep(8.0, 70.0, v_leading.abs());
        let mut raw = (v_leading * 0.014 * bow_gate).clamp(-3.0, 8.0);
        if DAMPING_RATIO >= 0.96 && self.open && raw < 0.0 {
            raw = 0.0;
        }
        self.bow = if self.moving() { raw } else { 0.0 };
        main
    }

    /// Dual-axis cross progression (leads main by 28ms on expand, trails by 32ms on collapse).
    pub fn cross_amount(&self) -> f32 {
        self.cross.value.clamp(0.0, 1.0)
    }

    /// Exact floating-point height (zero tail rounding jump).
    pub fn height_f32(&self) -> f32 {
        self.body.value
    }

    /// Current velocity-gated meniscus bow curvature in logical DIPs.
    pub fn meniscus_bow(&self) -> f32 {
        self.bow
    }

    /// Dynamic concave ear radius in logical DIPs (`12.0` collapsed -> `24.0` expanded).
    pub fn ear_radius(&self) -> f32 {
        self.ear.value.max(0.0)
    }

    /// Continuous optical veil / reverse siphon fade intensity (0..255).
    pub fn veil(&self) -> u8 {
        let base = self.shade.value.clamp(0.0, 1.0);
        // Text and native editors stay at their final coordinates. Keep them
        // veiled while the lateral edges would cut through the first columns.
        let spread = smoothstep(0.68, 0.975, self.cross_amount());
        let reveal = if self.open { 2.1 } else { 1.2 };
        let opacity = spread * (self.main.value * reveal).clamp(0.0, 1.0);
        let shade = if self.open { base * 0.55 } else { base };
        ((1.0 - opacity).max(shade) * 255.0).round() as u8
    }

    /// Continuous motion factor for leading optical curtain & feathered edge (`0.0` at rest).
    pub fn motion_factor(&self) -> f32 {
        if !self.moving() {
            return 0.0;
        }
        let span = self.body.value.max(196.0);
        let speed = (self.main.vel * span + self.body.vel).abs();
        let p = self.main.value.clamp(0.0, 1.0);
        (smoothstep(0.0, 150.0, speed) * (1.0 - (p - 0.5).abs() * 1.15)).clamp(0.0, 1.0)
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
    fn liquid_spring_is_critically_damped_staggered_and_zero_tail_jitter() {
        let start = Instant::now();
        let compact = LiquidTarget {
            x0: 266.0,
            y0: 0.0,
            w: 468.0,
            h: 62.0,
            ear: 16.0,
            r: 22.0,
        };
        let expanded = LiquidTarget {
            x0: 180.0,
            y0: 0.0,
            w: 640.0,
            h: 310.5, // fractional target must never be snapped with round()
            ear: 26.0,
            r: 24.0,
        };
        let mut spring = LiquidSpring::snap(compact, false, false);
        spring.aim(start, expanded, true, false, true);

        // At 16ms (< 28ms lead): width has already started growing while height waits.
        let s16 = spring.step(start + Duration::from_millis(16));
        assert!(s16.w > compact.w);
        assert_eq!(s16.h, compact.h);

        // Step at 60fps until settled; verify zero overshoot and positive meniscus during flight.
        let mut max_bow = 0.0f32;
        let mut prev_h = s16.h;
        let mut settled_at = None;
        for frame in 2..=120 {
            let t = start + Duration::from_millis(frame * 16);
            let s = spring.step(t);
            assert!(s.h >= prev_h - 1e-4, "height must not oscillate on expand");
            assert!(s.h <= expanded.h + 0.02, "critical damping must not overshoot");
            assert!(s.w <= expanded.w + 0.02, "width must not overshoot");
            max_bow = max_bow.max(s.meniscus_bow);
            prev_h = s.h;
            if !spring.is_moving() {
                settled_at = Some(frame);
                break;
            }
        }
        assert!(max_bow > 1.0, "expected velocity-gated meniscus bow during expand");
        assert!(settled_at.is_some(), "spring must settle cleanly within 2s");
        let final_s = spring.state();
        assert_eq!(final_s.h, 310.5, "fractional target must settle without round() jump");
        assert_eq!(final_s.meniscus_bow, 0.0);

        // Collapse: height leads by 32ms before width starts retracting.
        let t0 = start + Duration::from_secs(3);
        spring.aim(t0, compact, false, false, true);
        let c16 = spring.step(t0 + Duration::from_millis(16));
        assert!(c16.h < expanded.h);
        assert_eq!(c16.w, expanded.w);
        for frame in 2..=120 {
            spring.step(t0 + Duration::from_millis(frame * 16));
            if !spring.is_moving() {
                break;
            }
        }
        assert!(!spring.is_moving());
        assert_eq!(spring.h, compact.h);
        assert_eq!(spring.w, compact.w);
        assert_eq!(spring.meniscus_bow(), 0.0);
    }

    #[test]
    fn panel_critically_damped_expand_reverse_and_settle_without_overshoot() {
        let mut panel = Panel::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);

        // Collapse immediately, then expand with motion.
        panel.target(start, false, false);
        assert!(!panel.moving());
        assert_eq!(panel.position(start), 0.0);

        panel.layout(start, 310, false, false);
        panel.target(start, true, true);
        // At 16ms (< 28ms expand lead): cross axis leads, main still at 0.
        assert_eq!(panel.position(at(16)), 0.0);
        assert!(panel.cross_amount() > 0.0);

        let mut prev = 0.0f32;
        for step in 2..=120 {
            let p = panel.position(at(step * 16));
            assert!(p >= prev - 1e-5 && p <= 1.0);
            prev = p;
            if !panel.moving() {
                break;
            }
        }
        assert_eq!(prev, 1.0);
        assert!(!panel.moving());
        assert_eq!(panel.meniscus_bow(), 0.0);

        // Mid-flight reversal keeps continuous position with no jump.
        let t1 = at(2000);
        panel.target(t1, false, true);
        let mid = panel.position(t1 + Duration::from_millis(64));
        assert!((0.05..0.95).contains(&mid));
        panel.target(t1 + Duration::from_millis(64), true, true);
        let after = panel.position(t1 + Duration::from_millis(64));
        assert!((after - mid).abs() < 1e-4);

        // Settles back to 1.0 cleanly.
        for step in 1..=120 {
            panel.position(t1 + Duration::from_millis(64 + step * 16));
            if !panel.moving() {
                break;
            }
        }
        assert!(!panel.moving());
        assert_eq!(panel.position(t1 + Duration::from_millis(3000)), 1.0);
    }

    #[test]
    fn switching_destinations_and_folding_preserve_continuous_height() {
        let mut panel = Panel::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        panel.layout(start, 218, false, true);
        panel.layout(at(1), 468, true, true);
        panel.position(at(65));
        let h = panel.height_f32();
        assert!(h > 218.0 && h < 468.0);
        panel.target(at(100), false, true);
        let frozen = panel.height_f32();
        panel.position(at(132));
        assert_eq!(panel.height_f32(), frozen);
        panel.target(at(133), true, false);
        panel.layout(at(133), 254, true, false);
        assert_eq!(panel.height_f32(), 254.0);
        assert_eq!(panel.veil(), 0);
        assert!(!panel.moving());
    }
}
