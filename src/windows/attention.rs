//! Single color truth (`STATE_PALETTE`), per-frame RGB interpolation,
//! monotonic zero-tail-flash 3-layer silk filament rim engine, and inbox cue timer.
//! Ported from `AgentHub HIG`.
use super::*;
use std::time::Instant;

/// Silk filament benchmark constants from `AgentHub HIG`.
pub const RIM_MULT: f32 = 1.30;
pub const RIM_WIDTH_MULT: f32 = 1.00;
#[allow(dead_code)]
pub const RIM_AURA_WIDTH: f32 = 3.4;
#[allow(dead_code)]
pub const RIM_GLOW_WIDTH: f32 = 1.75;
#[allow(dead_code)]
pub const RIM_CORE_WIDTH: f32 = 0.95;
#[allow(dead_code)]
pub const RIM_AURA_BLUR: f32 = 2.2;
#[allow(dead_code)]
pub const RIM_GLOW_BLUR: f32 = 0.8;
pub const FLOW_SPEED_EXPAND: f32 = 1.18;
pub const FLOW_SPEED_COLLAPSE: f32 = 1.42;
pub(super) const FLOW_END: f32 = 0.94;
pub const COLOR_LERP_RATE: f32 = 9.0;
pub const COLOR_SETTLE_EPS: f32 = 0.5;

/// Canonical Agent optical states driving outer rings, stardust, badges, and rim flow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[allow(dead_code)]
pub enum AgentState {
    #[default]
    Idle,
    Unread,
    Running,
    Pending,
    HighRisk,
    Dialogue,
    Done,
    Error,
}

/// Exact RGB triplet (`aura`, `glow`, `core`), accent hex, and stardust colors
/// from `STATE_PALETTE` in `AgentHub HIG`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatePalette {
    pub label: &'static str,
    pub aura: [f32; 3],
    pub glow: [f32; 3],
    pub core: [f32; 3],
    pub hex: u32,
    pub sd: &'static [u32],
}

const fn channels(rgb: u32) -> [f32; 3] {
    [(rgb >> 16) as f32, ((rgb >> 8) & 255) as f32, (rgb & 255) as f32]
}

impl AgentState {
    pub const fn palette(self) -> StatePalette {
        // One set of stops for the label, ring, particles and shell filament.
        let (label, stops): (_, &'static [u32; 4]) = match self {
            Self::Running => ("活跃", &[0x0A84FF, 0x38BDF8, 0xE0F2FE, 0xFFFFFF]),
            Self::Unread => ("待回复 · 未读", &[0xBF5AF2, 0xD98BFF, 0xF5E1FF, 0xFFFFFF]),
            Self::Dialogue => ("待回答", &[0x22D3EE, 0x67E8F9, 0xECFEFF, 0xFFFFFF]),
            Self::Pending => ("待审批", &[0xF59E0B, 0xFBBF24, 0xFEF3C7, 0xFFFFFF]),
            Self::HighRisk => ("高危审批", &[0xFF453A, 0xFF6961, 0xFFE4E6, 0xFFFFFF]),
            Self::Done => ("已完成", &[0x30D158, 0x52E0A6, 0xDCFCE7, 0xFFFFFF]),
            Self::Error => ("异常", &[0xFF453A, 0xFF6961, 0xFFE4E6, 0xFFFFFF]),
            Self::Idle => ("无会话", &[0x636366, 0x8E8E93, 0xE5E5EA, 0xFFFFFF]),
        };
        StatePalette {
            label,
            hex: stops[0],
            aura: channels(stops[0]),
            glow: channels(stops[1]),
            core: channels(stops[2]),
            sd: if matches!(self, Self::Idle) { &[] } else { stops },
        }
    }

    pub const fn priority(self) -> u8 {
        match self {
            Self::HighRisk => 8,
            Self::Pending => 7,
            Self::Dialogue => 6,
            Self::Unread => 5,
            Self::Running => 4,
            Self::Error => 3,
            Self::Done => 2,
            Self::Idle => 0,
        }
    }

    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Idle | Self::Error)
    }

    /// A held completion has a green dial but no repeating animation.
    pub const fn animates_icon(self) -> bool {
        !matches!(self, Self::Idle | Self::Error | Self::Done)
    }

    fn icon_period(self) -> f32 {
        match self {
            Self::Running | Self::Dialogue | Self::Pending => 2.6,
            Self::Unread => 3.0,
            Self::HighRisk => 1.85,
            _ => 0.0,
        }
    }
}

/// Sample the CSS timing curve in time (x), once per slot, never per pixel.
/// Both curves used by the slots have a strictly positive horizontal slope.
fn icon_ease(x: f32, [x1, y1, x2, y2]: [f32; 4]) -> f32 {
    let sample = |t: f32, a: f32, b: f32| {
        let u = 1.0 - t;
        3.0 * u * t * (u * a + t * b) + t * t * t
    };
    let mut t = x;
    for _ in 0..4 {
        let u = 1.0 - t;
        let slope = 3.0 * (u * u * x1 + 2.0 * u * t * (x2 - x1) + t * t * (1.0 - x2));
        t = (t - (sample(t, x1, x2) - x) / slope).clamp(0.0, 1.0);
    }
    sample(t, y1, y2)
}

fn icon_breath(phase: f32) -> f32 {
    icon_ease(1.0 - (2.0 * phase - 1.0).abs(), [0.45, 0.05, 0.55, 0.95])
}

pub fn icon_breath_scale(state: AgentState, phase_s: f32) -> f32 {
    if state != AgentState::Running {
        return 1.0;
    }
    0.945 + 0.11 * icon_breath((phase_s / state.icon_period()).fract())
}

/// Running and high-risk rotate. A question breathes without a ripple.
/// Only unread, approval and high-risk emit one outward wave per cycle.
pub struct IconMotion {
    pub turn: f32,
    pub ambient: f32,
    pub wave: Option<f32>,
}

impl IconMotion {
    pub fn at(state: AgentState, phase_s: f32) -> Self {
        use AgentState::*;
        let phase = if state.animates_icon() {
            (phase_s / state.icon_period()).fract()
        } else {
            0.0
        };
        let turn = if matches!(state, Running | HighRisk) { phase } else { 0.0 };
        let ambient = match state {
            Running | Unread | Dialogue => 0.12 + 0.26 * icon_breath(phase),
            Done => 0.36,
            _ => 0.0,
        };
        let wave = matches!(state, Unread | Pending | HighRisk)
            .then(|| icon_ease(phase, [0.20, 0.65, 0.35, 1.0]));
        Self { turn, ambient, wave }
    }
}

/// Map a backend session JSON object onto the unified optical `AgentState`.
pub fn row_agent_state(row: &Value) -> AgentState {
    match s(row, "status") {
        "approval" => {
            let high_risk = row["highRisk"] == true
                || s(row, "risk").eq_ignore_ascii_case("high")
                || s(row, "severity").eq_ignore_ascii_case("high");
            if high_risk {
                AgentState::HighRisk
            } else {
                AgentState::Pending
            }
        }
        "question" => AgentState::Dialogue,
        "running" => AgentState::Running,
        "done" if live_activity(row).is_some() => AgentState::Idle,
        "done" => AgentState::Done,
        "error" => AgentState::Error,
        "stale" if row["liveHook"] != true => AgentState::Error,
        _ => AgentState::Idle,
    }
}

pub fn display_state(row: &Value, alerts: &Alerts) -> AgentState {
    if alerts.is_unread(row) { AgentState::Unread } else { row_agent_state(row) }
}

/// A detail follows its own state. On the list keep the live queue in front
/// of unread results. Old completions must not cause a new green pulse.
pub fn snapshot_agent_state(snapshot: &Value, alerts: &Alerts, detail: Option<&Value>) -> AgentState {
    if let Some(row) = detail {
        return display_state(row, alerts);
    }
    let rows = sessions(snapshot).iter().filter(|r| visible_session(snapshot, r));
    list_agent_state(snapshot, alerts, rows)
}

pub fn list_agent_state<'a>(
    snapshot: &Value,
    alerts: &Alerts,
    rows: impl Iterator<Item = &'a Value>,
) -> AgentState {
    // The companion can be disabled or following a different agent. Only use
    // its short-lived projection to distinguish fresh results from history.
    let live = activity_row(snapshot);
    rows.filter(|r| r["maintenance"] != true)
        .map(|r| match display_state(r, alerts) {
            AgentState::Done | AgentState::Error if !live.is_some_and(|a| std::ptr::eq(a, r)) => {
                AgentState::Idle
            }
            state => state,
        })
        .max_by_key(|st| st.priority())
        .unwrap_or_default()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlowMode {
    #[default]
    Idle,
    Expand,
    Collapse,
}

impl FlowMode {
    // Only the filament follows this clock. Springs, colour transitions,
    // notifications and the desktop companion keep their own timing.
    pub(super) fn advance(self, from: f32, elapsed: f32, speed: f32) -> f32 {
        let rate = match self {
            Self::Expand => FLOW_SPEED_EXPAND,
            Self::Collapse => FLOW_SPEED_COLLAPSE,
            Self::Idle => 0.0,
        };
        (from + elapsed * rate * speed).min(FLOW_END)
    }
}

/// Continuous monotonic head/tail envelope (`0.000` strictly enforced for `p >= 0.94`,
/// `alpha < 0.002`, or `Idle`), eliminating any tail flash before spring settle.
#[inline]
pub fn rim_envelope(p: f32, rim_mult: f32, mode: FlowMode) -> f32 {
    if mode == FlowMode::Idle || rim_mult <= 0.01 || p >= FLOW_END {
        return 0.0;
    }
    let p = p.clamp(0.0, 1.0);
    let head = kinetics::smoothstep(0.0, 0.14, p);
    let tail = 1.0 - kinetics::smoothstep(0.72, FLOW_END, p);
    let alpha = head * tail * rim_mult;
    if alpha < 0.002 {
        0.0
    } else {
        alpha
    }
}

#[inline]
pub fn rgb_pack(c: [f32; 3]) -> u32 {
    let r = c[0].round().clamp(0.0, 255.0) as u32;
    let g = c[1].round().clamp(0.0, 255.0) as u32;
    let b = c[2].round().clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | b
}

/// Immutable per-frame rim filament parameters passed to `Fringe`.
/// Absent (`None`) whenever envelope == 0.000 so resting state draws strictly zero border.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RimFlowFrame {
    pub mode: FlowMode,
    pub progress_bits: u32,
    pub alpha_bits: u32,
    pub width_mult_bits: u32,
    pub aura_rgb: u32,
    pub glow_rgb: u32,
    pub core_rgb: u32,
}

impl RimFlowFrame {
    pub fn flow_t(self) -> f32 {
        f32::from_bits(self.progress_bits)
    }
    pub fn env_alpha(self) -> f32 {
        f32::from_bits(self.alpha_bits)
    }
    pub fn width_mult(self) -> f32 {
        f32::from_bits(self.width_mult_bits)
    }
}

/// Replay the live filament on a settings swatch without changing session state.
pub(super) fn preview_rim(
    state: AgentState, progress: f32, intensity: f32, width_mult: f32,
) -> Option<RimFlowFrame> {
    let env = rim_envelope(progress, intensity, FlowMode::Expand);
    let palette = state.palette();
    (env > 0.0).then(|| RimFlowFrame {
        mode: FlowMode::Expand,
        progress_bits: progress.to_bits(),
        alpha_bits: env.to_bits(),
        width_mult_bits: width_mult.to_bits(),
        aura_rgb: palette.hex,
        glow_rgb: rgb_pack(palette.glow),
        core_rgb: rgb_pack(palette.core),
    })
}

/// Stateful per-frame RGB interpolator & silk filament travel engine.
pub struct RimFlowEngine {
    state: AgentState,
    cur_aura: [f32; 3],
    tgt_aura: [f32; 3],
    cur_glow: [f32; 3],
    tgt_glow: [f32; 3],
    cur_core: [f32; 3],
    tgt_core: [f32; 3],
    flow_t: f32,
    speed: f32,
    mode: FlowMode,
    rim_mult: f32,
    width_mult: f32,
    last_tick: Option<Instant>,
}

impl RimFlowEngine {
    pub fn new() -> Self {
        let p = AgentState::Idle.palette();
        Self {
            state: AgentState::Idle,
            cur_aura: p.aura,
            tgt_aura: p.aura,
            cur_glow: p.glow,
            tgt_glow: p.glow,
            cur_core: p.core,
            tgt_core: p.core,
            flow_t: 0.0,
            speed: preferences::silk_speed(),
            mode: FlowMode::Idle,
            rim_mult: RIM_MULT,
            width_mult: RIM_WIDTH_MULT,
            last_tick: None,
        }
    }

    pub fn state(&self) -> AgentState {
        self.state
    }

    pub fn current_glow_rgb(&self) -> u32 {
        rgb_pack(self.cur_glow)
    }

    pub fn color_settled(&self) -> bool {
        (0..3).all(|c| {
            (self.cur_aura[c] - self.tgt_aura[c]).abs() < COLOR_SETTLE_EPS
                && (self.cur_glow[c] - self.tgt_glow[c]).abs() < COLOR_SETTLE_EPS
                && (self.cur_core[c] - self.tgt_core[c]).abs() < COLOR_SETTLE_EPS
        })
    }

    pub fn is_active(&self) -> bool {
        self.mode != FlowMode::Idle || !self.color_settled()
    }

    pub(super) fn collapsing(&self) -> bool {
        self.mode == FlowMode::Collapse
    }

    pub fn set_state(&mut self, state: AgentState, pulse_flow: bool, now: Instant) {
        self.rim_mult = preferences::silk_intensity();
        self.width_mult = preferences::silk_width();
        let p = state.palette();
        let changed = self.state != state;
        self.state = state;
        self.tgt_aura = p.aura;
        self.tgt_glow = p.glow;
        self.tgt_core = p.core;
        if pulse_flow && state != AgentState::Idle {
            self.trigger(FlowMode::Expand, now);
        } else if changed || !self.color_settled() {
            self.last_tick.get_or_insert(now);
        }
    }

    pub fn trigger(&mut self, mode: FlowMode, now: Instant) {
        if mode == FlowMode::Idle || self.rim_mult <= 0.01 {
            self.mode = FlowMode::Idle;
            self.flow_t = 0.0;
            return;
        }
        // A second resize in mid-flight continues the same pass. On
        // reversal, preserve the luminous head's position along the rim.
        let visible = self.mode != FlowMode::Idle && (0.16..=0.84).contains(&self.flow_t);
        if visible && self.mode == mode { return; }
        self.flow_t = if visible { 1.0 - self.flow_t } else { 0.0 };
        self.mode = mode;
        // A new selection takes effect on the next pass, without changing
        // the speed of the filament currently returning to the strip.
        self.speed = preferences::silk_speed();
        self.last_tick = Some(now);
    }

    pub fn stop(&mut self) {
        self.cur_aura = self.tgt_aura;
        self.cur_glow = self.tgt_glow;
        self.cur_core = self.tgt_core;
        self.mode = FlowMode::Idle;
        self.flow_t = 0.0;
        self.last_tick = None;
    }

    pub fn step(&mut self, now: Instant) -> Option<RimFlowFrame> {
        if !self.is_active() {
            self.last_tick = None;
            return None;
        }
        let prev = self.last_tick.unwrap_or(now);
        self.last_tick = Some(now.max(prev));
        let elapsed = now.saturating_duration_since(prev).as_secs_f32();
        let dt = elapsed.min(kinetics::MAX_DT_SECS);
        if dt > 0.0 {
            let c_step = (dt * COLOR_LERP_RATE).min(1.0);
            for c in 0..3 {
                self.cur_aura[c] += (self.tgt_aura[c] - self.cur_aura[c]) * c_step;
                self.cur_glow[c] += (self.tgt_glow[c] - self.cur_glow[c]) * c_step;
                self.cur_core[c] += (self.tgt_core[c] - self.cur_core[c]) * c_step;
            }
            if self.mode != FlowMode::Idle {
                self.flow_t = self.mode.advance(self.flow_t, elapsed, self.speed);
                if self.flow_t >= FLOW_END {
                    self.mode = FlowMode::Idle;
                }
            }
        }
        let env = rim_envelope(self.flow_t, self.rim_mult, self.mode);
        if self.mode == FlowMode::Idle && self.color_settled() {
            self.cur_aura = self.tgt_aura;
            self.cur_glow = self.tgt_glow;
            self.cur_core = self.tgt_core;
            self.last_tick = None;
        }
        if env <= 0.0 {
            None
        } else {
            Some(RimFlowFrame {
                mode: self.mode,
                progress_bits: self.flow_t.to_bits(),
                alpha_bits: env.to_bits(),
                width_mult_bits: self.width_mult.to_bits(),
                aura_rgb: rgb_pack(self.cur_aura),
                glow_rgb: rgb_pack(self.cur_glow),
                core_rgb: rgb_pack(self.cur_core),
            })
        }
    }
}

pub const DONE_HOLD_WINDOW: std::time::Duration = std::time::Duration::from_millis(1200);

/// Resolve the raw highest-priority optical state for a single agent across live sessions.
pub fn agent_raw_state(snapshot: &Value, alerts: &Alerts, agent: &str) -> AgentState {
    let held = island_row(snapshot);
    sessions(snapshot)
        .iter()
        .filter(|row| s(row, "agent") == agent && visible_session(snapshot, row))
        .map(|row| match display_state(row, alerts) {
            AgentState::Done if !held.is_some_and(|r| s(r, "id") == s(row, "id")) => AgentState::Idle,
            state => state,
        })
        .max_by_key(|st| st.priority())
        .unwrap_or(AgentState::Idle)
}

#[derive(Clone, Debug)]
struct DebouncedSlot {
    displayed: AgentState,
    last_raw: AgentState,
    done_since: Option<Instant>,
    phase_start: Instant,
}

/// Thinking and running now share one optical phase. Hold only a confirmed
/// completion and never replay the same completion on periodic refresh.
#[derive(Default)]
pub struct StateDebouncer {
    slots: HashMap<String, DebouncedSlot>,
}

impl StateDebouncer {
    pub fn observe(&mut self, agent: &str, raw: AgentState, now: Instant) -> AgentState {
        let slot = self.slots.entry(agent.to_owned()).or_insert_with(|| DebouncedSlot {
            displayed: AgentState::Idle,
            last_raw: AgentState::Idle,
            done_since: None,
            phase_start: now,
        });
        if raw != slot.last_raw {
            slot.last_raw = raw;
            if !(raw == AgentState::Idle && slot.done_since.is_some()) {
                slot.displayed = raw;
                slot.done_since = (raw == AgentState::Done).then_some(now);
                slot.phase_start = now;
            }
        }
        slot.displayed
    }

    pub fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for slot in self.slots.values_mut() {
            if slot.done_since.is_some_and(|start| now.saturating_duration_since(start) >= DONE_HOLD_WINDOW) {
                slot.displayed = AgentState::Idle;
                slot.done_since = None;
                changed = true;
            }
        }
        changed
    }

    pub fn next_deadline(&self, now: Instant) -> Option<u32> {
        self.slots.values().filter_map(|slot| slot.done_since)
            .map(|start| DONE_HOLD_WINDOW.saturating_sub(now.saturating_duration_since(start)))
            .min().map(|d| (d.as_millis() as u32).max(16))
    }

    pub fn state_of(&self, agent: &str) -> AgentState {
        self.slots.get(agent).map_or(AgentState::Idle, |s| s.displayed)
    }

    pub fn phase_secs(&self, agent: &str, now: Instant) -> f32 {
        self.slots
            .get(agent)
            .map_or(0.0, |s| now.saturating_duration_since(s.phase_start).as_secs_f32())
    }

    pub fn done_elapsed_secs(&self, agent: &str, now: Instant) -> f32 {
        self.slots
            .get(agent)
            .and_then(|s| s.done_since)
            .map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32())
    }

    #[allow(dead_code)]
    pub fn any_active(&self) -> bool {
        self.slots.values().any(|s| s.displayed.is_active())
    }
}

/// Renderable stardust ember in normalized slot coordinates (ring radius = `19.5`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmberDraw {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub alpha: f32,
    pub rgb: u32,
}

/// Renderable 4-point optical glint in normalized slot coordinates (ring radius = `19.5`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlintDraw {
    pub x: f32,
    pub y: f32,
    pub len: f32,
    pub alpha: f32,
}

#[derive(Clone, Debug)]
struct Ember {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    r: f32,
    age: f32,
    life: f32,
    rgb: u32,
}

#[derive(Clone, Debug)]
struct Glint {
    x: f32,
    y: f32,
    age: f32,
    life: f32,
    len: f32,
}

#[derive(Default)]
struct SlotParticles {
    state: AgentState,
    embers: Vec<Ember>,
    glints: Vec<Glint>,
    t: f32,
    acc: f32,
}

/// HiDPI optical stardust engine (`AgentHub HIG` `StardustFX`).
/// Runs only while at least one visible icon needs motion.
pub struct StardustField {
    slots: HashMap<String, SlotParticles>,
    last_tick: Option<Instant>,
    rng: u64,
}

impl Default for StardustField {
    fn default() -> Self {
        Self {
            slots: HashMap::new(),
            last_tick: None,
            rng: 0x9E37_79B9_7F4A_7C15,
        }
    }
}

impl StardustField {
    #[inline]
    fn rand01(&mut self) -> f32 {
        self.rng = self
            .rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.rng >> 40) as f32) * (1.0 / 16_777_216.0)
    }

    pub fn clear(&mut self) {
        self.slots.clear();
        self.last_tick = None;
    }

    /// Stop the optical loop when every slot is static.
    pub fn step(&mut self, active_slots: &[(&str, AgentState)], now: Instant) -> bool {
        let any_active = active_slots.iter().any(|(_, st)| st.animates_icon());
        if !any_active {
            self.clear();
            return false;
        }
        let prev = self.last_tick.replace(now).unwrap_or(now);
        let dt = now
            .saturating_duration_since(prev)
            .as_secs_f32()
            .min(0.05);

        self.slots.retain(|k, _| {
            active_slots
                .iter()
                .any(|(name, st)| *name == k.as_str() && st.animates_icon())
        });

        const RING_R: f32 = 19.5;
        for &(name, state) in active_slots {
            if !state.animates_icon() {
                continue;
            }
            let pal = state.palette().sd;

            let mut next_rands = [0.0f32; 8];
            for v in &mut next_rands {
                *v = self.rand01();
            }
            let mut ri = 0usize;
            let mut next_rand = || {
                let v = next_rands[ri % next_rands.len()];
                ri += 1;
                v
            };

            let fx = self.slots.entry(name.to_owned()).or_default();
            if fx.state != state {
                // Do not carry a blue tail into an amber permission request.
                *fx = SlotParticles { state, ..Default::default() };
            }
            fx.t = (fx.t + dt) % 2.8;
            let ang = (fx.t / 2.8) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            fx.acc += dt * 6.0;
            while fx.acc >= 1.0 {
                fx.acc -= 1.0;
                let (sa, ca) = ang.sin_cos();
                let color_idx = ((next_rand() * pal.len() as f32) as usize).min(pal.len() - 1);
                fx.embers.push(Ember {
                    x: ca * RING_R,
                    y: sa * RING_R,
                    vx: -sa * 4.5 + ca * 2.0,
                    vy: ca * 4.5 + sa * 2.0,
                    r: 0.48 + next_rand() * 0.5,
                    age: 0.0,
                    life: 0.7 + next_rand() * 0.4,
                    rgb: pal[color_idx],
                });
            }
            if fx.glints.len() < 2 && next_rand() < dt * 0.75 {
                let ga = next_rand() * std::f32::consts::TAU;
                let gd = RING_R * 1.04;
                fx.glints.push(Glint {
                    x: ga.cos() * gd,
                    y: ga.sin() * gd,
                    age: 0.0,
                    life: 1.8,
                    len: 3.6,
                });
            }
            fx.embers.retain_mut(|e| {
                e.age += dt;
                if e.age >= e.life {
                    return false;
                }
                e.x += e.vx * dt;
                e.y += e.vy * dt;
                true
            });
            fx.glints.retain_mut(|g| {
                g.age += dt;
                g.age < g.life
            });
        }
        true
    }

    pub fn snapshot_for(&self, agent: &str) -> (Vec<EmberDraw>, Vec<GlintDraw>) {
        let Some(fx) = self.slots.get(agent) else {
            return (Vec::new(), Vec::new());
        };
        let embers = fx
            .embers
            .iter()
            .map(|e| EmberDraw {
                x: e.x,
                y: e.y,
                r: e.r,
                alpha: ((e.age / e.life) * std::f32::consts::PI).sin().max(0.0) * 0.85,
                rgb: e.rgb,
            })
            .collect();
        let glints = fx
            .glints
            .iter()
            .map(|g| {
                let a = ((g.age / g.life) * std::f32::consts::PI).sin().max(0.0);
                GlintDraw {
                    x: g.x,
                    y: g.y,
                    len: g.len * (0.65 + 0.35 * a),
                    alpha: a * 0.9,
                }
            })
            .collect();
        (embers, glints)
    }
}

pub(super) fn style(snapshot: &Value) -> &'static str {
    match snapshot["notifications"]["effect"].as_str() {
        Some("off") => "off",
        Some("bounce") => "bounce",
        _ => "breathe",
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Cue {
    pub lift: i32,
    pub glow: u8,
    pub waiting: bool,
}

#[derive(Default)]
pub(super) struct Animation {
    interval: u32,
    start: Option<Instant>,
    waiting: bool,
    hold: Option<u64>,
    effect: &'static str,
}

impl App {
    pub(super) unsafe fn start_attention(&mut self, waiting: bool, key: Option<&Target>) {
        if !self.attention_allowed() {
            return;
        }
        let effect = style(&self.snapshot);
        // A completion in another session must not silence a pending review.
        if !waiting
            && self
                .attention
                .hold
                .is_some_and(|seq| live_pulse(&self.snapshot, seq))
        {
            return;
        }
        let hold = key
            .filter(|_| {
                waiting && !self.expanded && effect == "breathe" && !auto_open(&self.snapshot, true)
            })
            .and_then(|k| waiting_seq(&self.snapshot, k));
        self.attention.start = Some(Instant::now());
        self.attention.waiting = waiting;
        self.attention.hold = hold;
        self.attention.effect = effect;
        self.inbox_tick();
    }

    fn attention_allowed(&self) -> bool {
        !self.quiet
            && !self.hidden
            && self.hud_motion_enabled()
            && style(&self.snapshot) != "off"
    }

    // Revalidate only on state changes. Zero background timers when idle.
    pub(super) unsafe fn reconcile_attention(&mut self) {
        if self.attention.start.is_some()
            && (!self.attention_allowed()
                || self.attention.effect != style(&self.snapshot)
                || self
                    .attention
                    .hold
                    .is_some_and(|seq| self.expanded || !live_pulse(&self.snapshot, seq)))
        {
            self.attention.start = None;
            self.attention.hold = None;
        }
        self.inbox_tick();
    }

    pub(super) unsafe fn inbox_tick(&mut self) {
        let a = &mut self.attention;
        let mut cue = Cue::default();
        if let Some(start) = a.start {
            if let Some((lift, glow)) = notice_motion(
                a.effect,
                start.elapsed().as_millis(),
                self.dpi,
                a.hold.is_some(),
            ) {
                cue.lift = lift;
                cue.glow = glow;
                cue.waiting = a.waiting;
            } else {
                a.start = None;
                a.hold = None;
            }
        }
        let interval = if a.start.is_some() && a.effect == "bounce" {
            16
        } else if a.start.is_some() {
            42
        } else {
            0
        };
        if interval != a.interval {
            a.interval = interval;
            if interval == 0 {
                KillTimer(self.hwnd, INBOX_ANIM);
            } else if SetTimer(self.hwnd, INBOX_ANIM, interval, None) == 0 {
                KillTimer(self.hwnd, INBOX_ANIM);
                *a = Animation::default();
                cue = Cue::default();
            }
        }
        VIEW.with(|v| v.borrow_mut().set_cue(self.hwnd, cue));
        self.band_cue(cue);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn state_palette_matches_html_single_source_of_truth() {
        for (state, rgb) in [
            (AgentState::Running, 0x0A84FF), (AgentState::Unread, 0xBF5AF2),
            (AgentState::Dialogue, 0x22D3EE), (AgentState::Pending, 0xF59E0B),
            (AgentState::HighRisk, 0xFF453A), (AgentState::Done, 0x30D158),
            (AgentState::Idle, 0x636366),
        ] {
            let p = state.palette();
            assert_eq!(p.hex, rgb);
            assert_eq!(rgb_pack(p.aura), rgb);
            if state.is_active() {
                assert_eq!(p.sd, &[rgb, rgb_pack(p.glow), rgb_pack(p.core), 0xffffff]);
            }
        }
        assert!(AgentState::Idle.palette().sd.is_empty());
    }

    #[test]
    fn shell_follows_visible_work_even_without_a_companion() {
        let alerts = Alerts::default();
        let mut snapshot = json!({"sessions":[
            {"id":"old","status":"done"}, {"id":"lost","status":"error"},
            {"id":"housekeeping","status":"running","maintenance":true}
        ]});
        let state = |s: &Value| snapshot_agent_state(s, &alerts, None);
        assert_eq!(state(&snapshot), AgentState::Idle);
        snapshot["sessions"].as_array_mut().unwrap().push(json!({"id":"live","status":"running"}));
        assert_eq!(state(&snapshot), AgentState::Running);
        snapshot["sessions"].as_array_mut().unwrap().push(json!({"id":"approval","status":"approval","highRisk":true}));
        assert_eq!(state(&snapshot), AgentState::HighRisk);
        let active = sessions(&snapshot).iter().filter(|r| r["status"] == "running");
        assert_eq!(list_agent_state(&snapshot, &alerts, active), AgentState::Running);
        assert_eq!(list_agent_state(&snapshot, &alerts, std::iter::empty()), AgentState::Idle);
        assert_eq!(snapshot_agent_state(&snapshot, &alerts, Some(&snapshot["sessions"][3])), AgentState::Running);
    }

    #[test]
    fn preview_matches_the_live_rim_and_respects_zero_intensity() {
        let mut engine = RimFlowEngine::new();
        let now = Instant::now();
        let state = AgentState::Dialogue;
        engine.set_state(state, false, now);
        engine.stop();
        engine.trigger(FlowMode::Expand, now);
        for i in 0..=56 {
            let frame = engine.step(now + Duration::from_millis(i * 16));
            assert_eq!(frame, preview_rim(state, engine.flow_t, engine.rim_mult, engine.width_mult));
        }
        assert!(preview_rim(state, 0.4, 0.0, 1.0).is_none());
    }

    #[test]
    fn filament_speed_is_sampled_per_pass_and_stops_at_the_visible_tail() {
        let start = Instant::now();
        let mut engine = RimFlowEngine::new();
        engine.set_state(AgentState::Running, false, start);
        engine.stop();
        for (mode, rate) in [(FlowMode::Expand, FLOW_SPEED_EXPAND), (FlowMode::Collapse, FLOW_SPEED_COLLAPSE)] {
            for speed in [25, 60, 100, 150] {
                preferences::preview_silk(100, 130, speed);
                engine.trigger(mode, start);
                preferences::preview_silk(100, 130, 60);
                let rate = rate * f32::from(speed) / 100.0;
                let frame = engine.step(start + Duration::from_millis(300)).unwrap();
                assert_eq!(frame.mode, mode);
                assert!((frame.flow_t() - 0.3 * rate).abs() < 1e-6);
                assert!(engine.is_active());
                let end = start + Duration::from_secs_f32(FLOW_END / rate) + Duration::from_millis(1);
                assert!(engine.step(end).is_none());
                assert!(!engine.is_active());
            }
        }
        engine.trigger(FlowMode::Collapse, start);
        engine.stop();
        assert!(engine.step(start + Duration::from_millis(300)).is_none());
        assert!(!engine.is_active());
    }

    #[test]
    fn resizing_mid_pass_preserves_the_filament_on_reversal() {
        let now = Instant::now();
        let mut engine = RimFlowEngine::new();
        engine.trigger(FlowMode::Expand, now);
        engine.flow_t = 0.35;
        engine.trigger(FlowMode::Expand, now);
        assert_eq!(engine.flow_t, 0.35);
        engine.trigger(FlowMode::Collapse, now);
        assert_eq!(engine.flow_t, 0.65);
    }

    #[test]
    fn rim_envelope_is_strictly_zero_before_settle_and_in_idle() {
        assert_eq!(rim_envelope(0.0, RIM_MULT, FlowMode::Expand), 0.0);
        assert_eq!(rim_envelope(0.5, RIM_MULT, FlowMode::Idle), 0.0);
        let peak = rim_envelope(0.45, RIM_MULT, FlowMode::Expand);
        assert!((peak - RIM_MULT).abs() < 1e-4);
        // Monotonic fade-out from p=0.72 to strict 0.000 at p>=0.94 (zero tail flash).
        let mut prev = peak;
        for step in 72..=94 {
            let p = step as f32 / 100.0;
            let val = rim_envelope(p, RIM_MULT, FlowMode::Expand);
            assert!(val <= prev + 1e-6);
            prev = val;
        }
        assert_eq!(rim_envelope(0.94, RIM_MULT, FlowMode::Expand), 0.0);
        assert_eq!(rim_envelope(0.99, RIM_MULT, FlowMode::Expand), 0.0);
        assert_eq!(rim_envelope(1.0, RIM_MULT, FlowMode::Expand), 0.0);
    }

    #[test]
    fn empty_inbox_has_a_neutral_filament_only_while_resizing() {
        for mode in [FlowMode::Expand, FlowMode::Collapse] {
            let t = Instant::now();
            let mut engine = RimFlowEngine::new();
            assert!(!engine.is_active());
            engine.trigger(mode, t);
            engine.set_state(AgentState::Idle, false, t + Duration::from_millis(45));
            let frame = engine.step(t + Duration::from_millis(200)).unwrap();
            assert_eq!(frame.mode, mode);
            assert_eq!(frame.aura_rgb, AgentState::Idle.palette().hex);
            assert!(engine.step(t + Duration::from_secs(5)).is_none());
            assert!(!engine.is_active());
        }
    }

    #[test]
    fn rim_engine_lerps_rgb_and_settles_with_zero_residual_alpha() {
        let mut engine = RimFlowEngine::new();
        let t0 = Instant::now();
        engine.set_state(AgentState::Pending, true, t0);
        assert!(engine.is_active());

        let mut saw_nonzero = false;
        let mut last_frame = None;
        for step in 1..=120 {
            let now = t0 + Duration::from_millis(step * 16);
            last_frame = engine.step(now);
            if let Some(f) = last_frame {
                saw_nonzero = true;
                assert!(f.flow_t() < 0.94);
                assert!(f.env_alpha() >= 0.002);
            }
        }
        assert!(saw_nonzero);
        assert!(last_frame.is_none(), "resting state must have zero rim alpha");
        assert!(!engine.is_active());
        assert_eq!(engine.current_glow_rgb(), rgb_pack(AgentState::Pending.palette().glow));
    }

    #[test]
    fn thinking_shares_running_phase_and_done_is_not_replayed() {
        let mut deb = StateDebouncer::default();
        let now = Instant::now();
        for (i, phase) in ["thinking", "running", "thinking"].iter().enumerate() {
            let raw = row_agent_state(&json!({"status":"running", "phase":phase}));
            assert_eq!(deb.observe("Codex", raw, now + Duration::from_millis(i as u64 * 70)), AgentState::Running);
        }
        let end = now + Duration::from_secs(1);
        assert_eq!(deb.phase_secs("Codex", end), 1.0);
        assert_eq!(deb.observe("Codex", AgentState::Idle, end), AgentState::Idle);
        assert_eq!(deb.observe("Codex", AgentState::Done, end), AgentState::Done);
        assert!(deb.any_active());
        let later = end + Duration::from_millis(1250);
        assert!(deb.tick(later));
        assert_eq!(deb.observe("Codex", AgentState::Done, later), AgentState::Idle);
        assert_eq!(deb.next_deadline(later), None);
        assert_eq!(deb.observe("Codex", AgentState::Unread, later), AgentState::Unread);
        assert_eq!(deb.observe("Codex", AgentState::Pending, later), AgentState::Pending);
    }

    #[test]
    fn icon_motion_matches_each_state_and_repeats_without_drift() {
        use AgentState::*;
        for (state, duration) in [(Running, 2.6), (Dialogue, 2.6), (Unread, 3.0), (Pending, 2.6), (HighRisk, 1.85)] {
            let first = IconMotion::at(state, 0.0);
            let mid = IconMotion::at(state, duration * 0.5);
            let last = IconMotion::at(state, duration);
            assert_eq!(first.turn, last.turn);
            assert_eq!(first.wave, last.wave);
            assert_eq!(first.ambient, last.ambient);
            assert_eq!(mid.turn == 0.5, matches!(state, Running | HighRisk));
            assert_eq!(mid.wave.is_some(), matches!(state, Unread | Pending | HighRisk));
            if let Some(wave) = mid.wave {
                assert!((0.82..0.96).contains(&wave));
            }
            if matches!(state, Running | Dialogue | Unread) {
                assert!((first.ambient - 0.12).abs() < 1e-5);
                assert!((mid.ambient - 0.38).abs() < 1e-5);
            } else {
                assert_eq!(mid.ambient, 0.0);
            }
            let scale = icon_breath_scale(state, duration * 0.5);
            assert!((scale - if state == Running { 1.055 } else { 1.0 }).abs() < 1e-5);
        }
        assert_eq!(icon_breath_scale(Running, 0.0), 0.945);
        for state in [Idle, Done, Error] {
            assert!(!state.animates_icon());
            assert_eq!(icon_breath_scale(state, 0.2), 1.0);
            assert_eq!(IconMotion::at(state, 0.3).ambient, if state == Done { 0.36 } else { 0.0 });
        }
    }

    #[test]
    fn stardust_runs_only_for_active_states_and_stops_cleanly_in_idle_or_error() {
        let mut field = StardustField::default();
        let t0 = Instant::now();
        assert!(!field.step(&[("Codex", AgentState::Idle)], t0));
        assert!(!field.step(&[("Codex", AgentState::Error)], t0 + Duration::from_millis(33)));

        for i in 1..=20 {
            assert!(field.step(
                &[("Codex", AgentState::Running)],
                t0 + Duration::from_millis(i * 33)
            ));
        }
        let (embers, glints) = field.snapshot_for("Codex");
        assert!(!embers.is_empty(), "active thinking slot must emit tangent embers");
        assert!(glints.len() <= 2, "at most 2 simultaneous four-point glints");

        assert!(field.step(&[("Codex", AgentState::Pending)], t0 + Duration::from_millis(665)));
        assert!(field.snapshot_for("Codex").0.is_empty(), "do not retain blue particles on approval");
        assert!(!field.step(&[("Codex", AgentState::Done)], t0 + Duration::from_millis(680)));

        // Returning to Idle immediately clears particles and stops the loop.
        assert!(!field.step(&[("Codex", AgentState::Idle)], t0 + Duration::from_millis(700)));
        let (embers_idle, glints_idle) = field.snapshot_for("Codex");
        assert!(embers_idle.is_empty() && glints_idle.is_empty());
    }
}
