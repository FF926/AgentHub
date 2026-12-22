//! One timer for the inbox cue and the island rim. Hit targets stay fixed.
use super::*;
use std::time::Instant;

pub(super) fn style(snapshot: &Value) -> &'static str {
    match snapshot["notifications"]["effect"].as_str() {
        Some("off") => "off",
        Some("bounce") => "bounce",
        _ => "breathe",
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Cue {
    pub rim: u8,
    pub radius: u8,
    pub lift: i32,
    pub glow: u8,
    pub waiting: bool,
}

#[derive(Default)]
pub(super) struct Animation {
    rim: Option<(Instant, u8)>,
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

    // Revalidate only on state changes. No polling the bridge while idle.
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
        let radius =
            if self.prefs.values[2]==0 || self.expanded || self.hidden || self.quiet || self.mode() != kinetics::Mode::Auto {
                None
            } else {
                breath_radius(
                    &self.snapshot,
                    self.option("breath_when"),
                    self.option("breath_size"),
                ).map(|radius| if self.prefs.values[11]==u8::MAX { radius } else { self.prefs.values[11] })
            };
        let prior = self.attention.rim;
        self.attention.rim = radius.map(|r| (prior.map_or_else(Instant::now, |v| v.0), r));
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
        if let Some((start, radius)) = a.rim {
            let cycle = u128::from(self.prefs.values[3]) * 100;
            let level = breath_level(start.elapsed().as_millis()*2800/cycle);
            cue.rim = (level as u16*self.prefs.values[2] as u16/100) as u8;
            cue.radius = radius;
        }
        let interval = if a.start.is_some() && a.effect == "bounce" {
            16
        } else if a.start.is_some() || a.rim.is_some() {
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
