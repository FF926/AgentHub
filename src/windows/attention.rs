//! Single color truth (`STATE_PALETTE`), per-frame RGB interpolation,
//! monotonic zero-tail-flash 3-layer silk filament rim engine, and inbox cue timer.
//! Ported from `agenthub_motion_system.html`.
use super::*;
use std::time::Instant;

/// Silk filament benchmark constants from `agenthub_motion_system.html`.
pub const RIM_MULT: f32 = 1.35;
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
pub const FLOW_SPEED_EXPAND: f32 = 1.15;
pub const FLOW_SPEED_COLLAPSE: f32 = 1.40;
pub const COLOR_LERP_RATE: f32 = 8.0;
pub const COLOR_SETTLE_EPS: f32 = 0.5;

/// Canonical Agent optical states driving outer rings, stardust, badges, and rim flow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[allow(dead_code)]
pub enum AgentState {
    #[default]
    Idle,
    Thinking,
    Running,
    Pending,
    HighRisk,
    Dialogue,
    Done,
    Error,
    Stardust,
}

/// Exact RGB triplet (`aura`, `glow`, `core`), accent hex, and stardust colors
/// from `STATE_PALETTE` in `agenthub_motion_system.html`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatePalette {
    pub label: &'static str,
    pub aura: [f32; 3],
    pub glow: [f32; 3],
    pub core: [f32; 3],
    pub hex: u32,
    pub sd: &'static [u32],
}

const SD_THINKING: &[u32] = &[0x6E8BFF, 0x38BDF8, 0xE0F2FE, 0xFFFFFF];
const SD_RUNNING: &[u32] = &[0x0EA5E9, 0x38BDF8, 0xF0F9FF, 0xFFFFFF];
const SD_PENDING: &[u32] = &[0xD97706, 0xF59E0B, 0xFEF3C7, 0xFFFFFF];
const SD_HIGH_RISK: &[u32] = &[0xDC2626, 0xEF4444, 0xFFE4E6, 0xFFFFFF];
const SD_DIALOGUE: &[u32] = &[0x7C3AED, 0xA78BFA, 0xF5F3FF, 0xFFFFFF];
const SD_DONE: &[u32] = &[0x059669, 0x10B981, 0xECFDF5, 0xFFFFFF];
const SD_ERROR: &[u32] = &[0xE11D48, 0xF87171, 0xFFE4E6, 0xFFFFFF];
const SD_STARDUST: &[u32] = &[0xC4B5FD, 0xFDE68A, 0xFFFFFF, 0xE0F2FE];
const SD_IDLE: &[u32] = &[];

impl AgentState {
    pub const fn palette(self) -> StatePalette {
        match self {
            Self::Thinking => StatePalette {
                label: "思考中",
                aura: [110.0, 139.0, 255.0],
                glow: [56.0, 189.0, 248.0],
                core: [224.0, 242.0, 254.0],
                hex: 0x6E8BFF,
                sd: SD_THINKING,
            },
            Self::Running => StatePalette {
                label: "执行中",
                aura: [14.0, 165.0, 233.0],
                glow: [56.0, 189.0, 248.0],
                core: [240.0, 249.0, 255.0],
                hex: 0x38BDF8,
                sd: SD_RUNNING,
            },
            Self::Pending => StatePalette {
                label: "待审批",
                aura: [217.0, 119.0, 6.0],
                glow: [245.0, 158.0, 11.0],
                core: [254.0, 243.0, 199.0],
                hex: 0xF59E0B,
                sd: SD_PENDING,
            },
            Self::HighRisk => StatePalette {
                label: "高危审批",
                aura: [220.0, 38.0, 38.0],
                glow: [239.0, 68.0, 68.0],
                core: [255.0, 228.0, 230.0],
                hex: 0xEF4444,
                sd: SD_HIGH_RISK,
            },
            Self::Dialogue => StatePalette {
                label: "对话中",
                aura: [124.0, 58.0, 237.0],
                glow: [167.0, 139.0, 250.0],
                core: [245.0, 243.0, 255.0],
                hex: 0xA78BFA,
                sd: SD_DIALOGUE,
            },
            Self::Done => StatePalette {
                label: "已完成",
                aura: [5.0, 150.0, 105.0],
                glow: [16.0, 185.0, 129.0],
                core: [236.0, 253.0, 245.0],
                hex: 0x10B981,
                sd: SD_DONE,
            },
            Self::Error => StatePalette {
                label: "异常错误",
                aura: [225.0, 29.0, 72.0],
                glow: [248.0, 113.0, 113.0],
                core: [255.0, 228.0, 230.0],
                hex: 0xF87171,
                sd: SD_ERROR,
            },
            Self::Stardust => StatePalette {
                label: "星尘灵光",
                aura: [196.0, 181.0, 253.0],
                glow: [253.0, 230.0, 138.0],
                core: [255.0, 255.0, 255.0],
                hex: 0xFDE68A,
                sd: SD_STARDUST,
            },
            Self::Idle => StatePalette {
                label: "空闲静默",
                aura: [100.0, 116.0, 139.0],
                glow: [148.0, 163.0, 184.0],
                core: [226.0, 232.0, 240.0],
                hex: 0x64748B,
                sd: SD_IDLE,
            },
        }
    }

    pub const fn priority(self) -> u8 {
        match self {
            Self::HighRisk => 8,
            Self::Pending => 7,
            Self::Dialogue => 6,
            Self::Thinking => 5,
            Self::Running => 4,
            Self::Error => 3,
            Self::Done => 2,
            Self::Stardust => 1,
            Self::Idle => 0,
        }
    }

    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Idle | Self::Error)
    }
}

/// Map a backend session JSON object onto the unified optical `AgentState`.
pub fn row_agent_state(row: &Value) -> AgentState {
    match s(row, "status") {
        "approval" => {
            let high_risk = row["highRisk"] == true
                || s(row, "risk").eq_ignore_ascii_case("high")
                || s(row, "severity").eq_ignore_ascii_case("high")
                || row["urgent"] == true;
            if high_risk {
                AgentState::HighRisk
            } else {
                AgentState::Pending
            }
        }
        "question" => AgentState::Dialogue,
        "running" => {
            let phase = s(row, "phase");
            let activity = s(row, "activity");
            if phase.eq_ignore_ascii_case("thinking") || activity.eq_ignore_ascii_case("thinking") {
                AgentState::Thinking
            } else {
                AgentState::Running
            }
        }
        "done" => AgentState::Done,
        "error" => AgentState::Error,
        "stale" if row["liveHook"] != true => AgentState::Error,
        _ => AgentState::Idle,
    }
}

/// Resolve the active foreground state for the whole HUD shell.
pub fn snapshot_agent_state(snapshot: &Value, detail: Option<&Value>) -> AgentState {
    if let Some(row) = detail {
        let st = row_agent_state(row);
        if st != AgentState::Idle {
            return st;
        }
    }
    if let Some(row) = activity_row(snapshot).or_else(|| island_row(snapshot)) {
        let st = row_agent_state(row);
        if st != AgentState::Idle {
            return st;
        }
    }
    sessions(snapshot)
        .iter()
        .map(row_agent_state)
        .max_by_key(|st| st.priority())
        .unwrap_or(AgentState::Idle)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlowMode {
    #[default]
    Idle,
    Expand,
    Collapse,
}

/// Continuous monotonic head/tail envelope (`0.000` strictly enforced for `p >= 0.94`,
/// `alpha < 0.002`, or `Idle`), eliminating any tail flash before spring settle.
#[inline]
pub fn rim_envelope(p: f32, rim_mult: f32, state: AgentState, mode: FlowMode) -> f32 {
    if state == AgentState::Idle || mode == FlowMode::Idle || rim_mult <= 0.01 || p >= 0.94 {
        return 0.0;
    }
    let p = p.clamp(0.0, 1.0);
    let head = kinetics::smoothstep(0.0, 0.14, p);
    let tail = 1.0 - kinetics::smoothstep(0.74, 0.94, p);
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

    pub fn set_state(&mut self, state: AgentState, pulse_flow: bool, now: Instant) {
        let p = state.palette();
        let changed = self.state != state;
        self.state = state;
        self.tgt_aura = p.aura;
        self.tgt_glow = p.glow;
        self.tgt_core = p.core;
        if pulse_flow && state != AgentState::Idle {
            self.mode = FlowMode::Expand;
            self.flow_t = 0.0;
            self.last_tick = Some(now);
        } else if state == AgentState::Idle {
            self.mode = FlowMode::Idle;
            self.flow_t = 0.0;
            if !self.color_settled() {
                self.last_tick.get_or_insert(now);
            }
        } else if changed || !self.color_settled() {
            self.last_tick.get_or_insert(now);
        }
    }

    pub fn trigger(&mut self, mode: FlowMode, now: Instant) {
        if self.state == AgentState::Idle || mode == FlowMode::Idle {
            self.mode = FlowMode::Idle;
            self.flow_t = 0.0;
            return;
        }
        self.mode = mode;
        self.flow_t = 0.0;
        self.last_tick = Some(now);
    }

    pub fn trigger_refit(&mut self, now: Instant) {
        if self.state != AgentState::Idle {
            self.mode = FlowMode::Expand;
            self.flow_t = 0.2;
            self.last_tick = Some(now);
        }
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
        let prev = self.last_tick.replace(now).unwrap_or(now);
        let dt = now
            .saturating_duration_since(prev)
            .as_secs_f32()
            .min(kinetics::MAX_DT_SECS);
        if dt > 0.0 {
            let c_step = (dt * COLOR_LERP_RATE).min(1.0);
            for c in 0..3 {
                self.cur_aura[c] += (self.tgt_aura[c] - self.cur_aura[c]) * c_step;
                self.cur_glow[c] += (self.tgt_glow[c] - self.cur_glow[c]) * c_step;
                self.cur_core[c] += (self.tgt_core[c] - self.cur_core[c]) * c_step;
            }
            if self.mode != FlowMode::Idle {
                let speed = match self.mode {
                    FlowMode::Expand => FLOW_SPEED_EXPAND,
                    FlowMode::Collapse => FLOW_SPEED_COLLAPSE,
                    FlowMode::Idle => 0.0,
                };
                self.flow_t += dt * speed;
                if self.flow_t >= 1.0 {
                    self.flow_t = 1.0;
                    self.mode = FlowMode::Idle;
                }
            }
        }
        let env = rim_envelope(self.flow_t, self.rim_mult, self.state, self.mode);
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

/// Benchmark timing constants for state debounce & completion handoff.
pub const DEBOUNCE_WINDOW: std::time::Duration = std::time::Duration::from_millis(350);
pub const DONE_HOLD_WINDOW: std::time::Duration = std::time::Duration::from_millis(1200);

/// Resolve the raw highest-priority optical state for a single agent across live sessions.
pub fn agent_raw_state(snapshot: &Value, agent: &str) -> AgentState {
    sessions(snapshot)
        .iter()
        .filter(|row| s(row, "agent") == agent)
        .map(row_agent_state)
        .max_by_key(|st| st.priority())
        .unwrap_or(AgentState::Idle)
}

#[derive(Clone, Debug)]
struct DebouncedSlot {
    displayed: AgentState,
    pending: Option<(AgentState, Instant)>,
    done_since: Option<Instant>,
    phase_start: Instant,
}

/// 350ms state debouncer filtering high-frequency `Thinking ⇄ Running` flicker
/// while passing urgent states (`Pending`, `HighRisk`, `Error`, `Dialogue`) immediately
/// and preserving the `Running/Thinking -> Done (1.2s) -> Idle` handoff loop.
#[derive(Default)]
pub struct StateDebouncer {
    slots: HashMap<String, DebouncedSlot>,
}

impl StateDebouncer {
    fn is_flicker_pair(a: AgentState, b: AgentState) -> bool {
        matches!(
            (a, b),
            (AgentState::Thinking, AgentState::Running)
                | (AgentState::Running, AgentState::Thinking)
        )
    }

    pub fn observe(&mut self, agent: &str, raw: AgentState, now: Instant) -> AgentState {
        let entry = self
            .slots
            .entry(agent.to_owned())
            .or_insert_with(|| DebouncedSlot {
                displayed: raw,
                pending: None,
                done_since: (raw == AgentState::Done).then_some(now),
                phase_start: now,
            });

        // 1. Check whether an active 1.2s Done hold has completed.
        if entry.displayed == AgentState::Done {
            if let Some(since) = entry.done_since {
                if matches!(raw, AgentState::Idle | AgentState::Done)
                    && now.saturating_duration_since(since) >= DONE_HOLD_WINDOW
                {
                    entry.displayed = AgentState::Idle;
                    entry.done_since = None;
                    entry.pending = None;
                    return entry.displayed;
                }
            }
        }

        if raw == entry.displayed {
            entry.pending = None;
            return entry.displayed;
        }

        // 2. Preserve Running/Thinking -> Done (1.2s) -> Idle handoff closure.
        if matches!(entry.displayed, AgentState::Running | AgentState::Thinking)
            && matches!(raw, AgentState::Done | AgentState::Idle)
        {
            entry.displayed = AgentState::Done;
            entry.done_since = Some(now);
            entry.pending = None;
            entry.phase_start = now;
            return entry.displayed;
        }

        // Keep holding Done for the full 1.2s window when raw drops to Idle.
        if entry.displayed == AgentState::Done && raw == AgentState::Idle {
            if entry.done_since.is_none() {
                entry.done_since = Some(now);
            }
            return entry.displayed;
        }

        // 3. Debounce high-frequency Thinking <-> Running flicker by 350ms.
        if Self::is_flicker_pair(entry.displayed, raw) {
            match entry.pending {
                Some((target, since)) if target == raw => {
                    if now.saturating_duration_since(since) >= DEBOUNCE_WINDOW {
                        entry.displayed = raw;
                        entry.pending = None;
                        entry.phase_start = now;
                    }
                }
                _ => {
                    entry.pending = Some((raw, now));
                }
            }
            return entry.displayed;
        }

        // 4. Urgent states (Pending, HighRisk, Error, Dialogue) and idle wakeups switch immediately.
        entry.displayed = raw;
        entry.pending = None;
        entry.done_since = (raw == AgentState::Done).then_some(now);
        entry.phase_start = now;
        entry.displayed
    }

    /// Commit any elapsed 350ms debounce or 1.2s Done-hold transitions.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for slot in self.slots.values_mut() {
            if let Some((target, since)) = slot.pending {
                if now.saturating_duration_since(since) >= DEBOUNCE_WINDOW {
                    slot.displayed = target;
                    slot.pending = None;
                    slot.phase_start = now;
                    changed = true;
                }
            }
            if slot.displayed == AgentState::Done {
                if let Some(since) = slot.done_since {
                    if now.saturating_duration_since(since) >= DONE_HOLD_WINDOW {
                        slot.displayed = AgentState::Idle;
                        slot.done_since = None;
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// Milliseconds until the next pending debounce/hold expiry, or `None` when settled (zero timer).
    pub fn next_deadline(&self, now: Instant) -> Option<u32> {
        let mut best: Option<std::time::Duration> = None;
        for slot in self.slots.values() {
            if let Some((_, since)) = slot.pending {
                let rem = DEBOUNCE_WINDOW.saturating_sub(now.saturating_duration_since(since));
                best = Some(best.map_or(rem, |b| b.min(rem)));
            }
            if slot.displayed == AgentState::Done {
                if let Some(since) = slot.done_since {
                    let rem = DONE_HOLD_WINDOW.saturating_sub(now.saturating_duration_since(since));
                    best = Some(best.map_or(rem, |b| b.min(rem)));
                }
            }
        }
        best.map(|d| (d.as_millis() as u32).max(16))
    }

    pub fn state_of(&self, agent: &str) -> AgentState {
        self.slots
            .get(agent)
            .map_or(AgentState::Idle, |s| s.displayed)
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
    embers: Vec<Ember>,
    glints: Vec<Glint>,
    t: f32,
    acc: f32,
}

/// HiDPI optical stardust engine (`agenthub_motion_system.html` `StardustFX`).
/// Runs ONLY for active states; completely stops and clears in `Idle` and `Error`.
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

    /// Advance active slots; returns `false` and clears state when every slot is idle/error.
    pub fn step(&mut self, active_slots: &[(&str, AgentState)], now: Instant) -> bool {
        let any_active = active_slots.iter().any(|(_, st)| st.is_active());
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
                .any(|(name, st)| *name == k.as_str() && st.is_active())
        });

        const RING_R: f32 = 19.5;
        for &(name, state) in active_slots {
            if !state.is_active() {
                self.slots.remove(name);
                continue;
            }
            let pal = state.palette().sd;
            let pal = if pal.is_empty() {
                AgentState::Thinking.palette().sd
            } else {
                pal
            };
            let per = match state {
                AgentState::Thinking => 3.8,
                AgentState::Running => 2.4,
                AgentState::Pending => 2.8,
                AgentState::HighRisk => 1.9,
                AgentState::Dialogue => 2.4,
                _ => 3.4,
            };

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
            fx.t += dt;
            let ang = (fx.t / per) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            fx.acc += dt * 7.0;
            while fx.acc >= 1.0 {
                fx.acc -= 1.0;
                let ea = if state == AgentState::Pending {
                    -std::f32::consts::FRAC_PI_2 + (next_rand() - 0.5) * 2.0
                } else {
                    ang
                };
                let (sa, ca) = ea.sin_cos();
                let color_idx = ((next_rand() * pal.len() as f32) as usize).min(pal.len() - 1);
                fx.embers.push(Ember {
                    x: ca * RING_R,
                    y: sa * RING_R,
                    vx: -sa * 5.0 + ca * 2.5,
                    vy: ca * 5.0 + sa * 2.5,
                    r: 0.5 + next_rand() * 0.55,
                    age: 0.0,
                    life: 0.75 + next_rand() * 0.45,
                    rgb: pal[color_idx],
                });
            }
            if fx.glints.len() < 2 && next_rand() < dt * 0.7 {
                let ga = next_rand() * std::f32::consts::TAU;
                let gd = RING_R * 1.04;
                fx.glints.push(Glint {
                    x: ga.cos() * gd,
                    y: ga.sin() * gd,
                    age: 0.0,
                    life: 2.0,
                    len: 3.8,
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
                    alpha: a * 0.92,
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
            && self.mode() == kinetics::Mode::Auto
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
        assert_eq!(AgentState::Thinking.palette().hex, 0x6E8BFF);
        assert_eq!(AgentState::Thinking.palette().aura, [110.0, 139.0, 255.0]);
        assert_eq!(AgentState::Thinking.palette().glow, [56.0, 189.0, 248.0]);
        assert_eq!(AgentState::Thinking.palette().core, [224.0, 242.0, 254.0]);

        assert_eq!(AgentState::Running.palette().hex, 0x38BDF8);
        assert_eq!(AgentState::Pending.palette().hex, 0xF59E0B);
        assert_eq!(AgentState::HighRisk.palette().hex, 0xEF4444);
        assert_eq!(AgentState::Dialogue.palette().hex, 0xA78BFA);
        assert_eq!(AgentState::Done.palette().hex, 0x10B981);
        assert_eq!(AgentState::Error.palette().hex, 0xF87171);
        assert_eq!(AgentState::Stardust.palette().hex, 0xFDE68A);
        assert_eq!(AgentState::Idle.palette().hex, 0x64748B);
        assert!(AgentState::Idle.palette().sd.is_empty());
    }

    #[test]
    fn rim_envelope_is_strictly_zero_before_settle_and_in_idle() {
        assert_eq!(rim_envelope(0.0, RIM_MULT, AgentState::Thinking, FlowMode::Expand), 0.0);
        assert_eq!(rim_envelope(0.5, RIM_MULT, AgentState::Idle, FlowMode::Expand), 0.0);
        assert_eq!(rim_envelope(0.5, RIM_MULT, AgentState::Thinking, FlowMode::Idle), 0.0);
        let peak = rim_envelope(0.45, RIM_MULT, AgentState::Thinking, FlowMode::Expand);
        assert!((peak - RIM_MULT).abs() < 1e-4);
        // Monotonic fade-out from p=0.74 to strict 0.000 at p>=0.94 (zero tail flash).
        let mut prev = peak;
        for step in 74..=94 {
            let p = step as f32 / 100.0;
            let val = rim_envelope(p, RIM_MULT, AgentState::Thinking, FlowMode::Expand);
            assert!(val <= prev + 1e-6);
            prev = val;
        }
        assert_eq!(rim_envelope(0.94, RIM_MULT, AgentState::Thinking, FlowMode::Expand), 0.0);
        assert_eq!(rim_envelope(0.99, RIM_MULT, AgentState::Thinking, FlowMode::Expand), 0.0);
        assert_eq!(rim_envelope(1.0, RIM_MULT, AgentState::Thinking, FlowMode::Expand), 0.0);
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
    fn state_debouncer_filters_thinking_running_flicker_and_preserves_done_handoff() {
        let mut deb = StateDebouncer::default();
        let t0 = Instant::now();
        assert_eq!(deb.observe("Codex", AgentState::Thinking, t0), AgentState::Thinking);

        // 10 rapid Thinking <-> Running flips inside 350ms must produce ZERO displayed switches.
        for i in 1..=10 {
            let raw = if i % 2 == 1 {
                AgentState::Running
            } else {
                AgentState::Thinking
            };
            let st = deb.observe("Codex", raw, t0 + Duration::from_millis(i * 40));
            assert_eq!(st, AgentState::Thinking, "flicker leaked at step {i}");
        }

        // Holding Running for >= 350ms commits cleanly.
        let t_hold = t0 + Duration::from_millis(500);
        assert_eq!(deb.observe("Codex", AgentState::Running, t_hold), AgentState::Thinking);
        assert!(deb.next_deadline(t_hold).is_some());
        assert_eq!(
            deb.observe("Codex", AgentState::Running, t_hold + Duration::from_millis(360)),
            AgentState::Running
        );

        // Urgent Pending passes immediately without waiting 350ms.
        let t_urg = t_hold + Duration::from_millis(400);
        assert_eq!(deb.observe("Codex", AgentState::Pending, t_urg), AgentState::Pending);

        // Running -> Done (1.2s hold) -> Idle handoff closure + zero timer in Idle.
        let t_run = t_urg + Duration::from_millis(50);
        assert_eq!(deb.observe("Codex", AgentState::Running, t_run), AgentState::Running);
        let t_done = t_run + Duration::from_millis(100);
        assert_eq!(deb.observe("Codex", AgentState::Idle, t_done), AgentState::Done);
        assert_eq!(
            deb.observe("Codex", AgentState::Idle, t_done + Duration::from_millis(800)),
            AgentState::Done
        );
        assert!(deb.any_active());
        assert!(deb.tick(t_done + Duration::from_millis(1250)));
        assert_eq!(deb.state_of("Codex"), AgentState::Idle);
        assert!(!deb.any_active());
        assert_eq!(deb.next_deadline(t_done + Duration::from_millis(1250)), None);
    }

    #[test]
    fn stardust_runs_only_for_active_states_and_stops_cleanly_in_idle_or_error() {
        let mut field = StardustField::default();
        let t0 = Instant::now();
        assert!(!field.step(&[("Codex", AgentState::Idle)], t0));
        assert!(!field.step(&[("Codex", AgentState::Error)], t0 + Duration::from_millis(33)));

        for i in 1..=20 {
            assert!(field.step(
                &[("Codex", AgentState::Thinking)],
                t0 + Duration::from_millis(i * 33)
            ));
        }
        let (embers, glints) = field.snapshot_for("Codex");
        assert!(!embers.is_empty(), "active thinking slot must emit tangent embers");
        assert!(glints.len() <= 2, "at most 2 simultaneous four-point glints");

        // Returning to Idle immediately clears particles and stops the loop.
        assert!(!field.step(&[("Codex", AgentState::Idle)], t0 + Duration::from_millis(700)));
        let (embers_idle, glints_idle) = field.snapshot_for("Codex");
        assert!(embers_idle.is_empty() && glints_idle.is_empty());
    }
}
