//! Only the inbox symbol animates. Neither the hit area nor the badge moves.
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
    pub lift: i32,
    pub glow: u8,
    pub waiting: bool,
}

#[derive(Default)]
pub(super) struct Animation {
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
        let interval = if effect == "bounce" { 16 } else { 50 };
        if SetTimer(self.hwnd, INBOX_ANIM, interval, None) == 0 {
            self.stop_attention();
            return;
        }
        self.attention = Animation {
            start: Some(Instant::now()),
            waiting,
            hold,
            effect,
        };
        self.inbox_tick();
    }

    fn attention_allowed(&self) -> bool {
        !self.quiet
            && !self.hidden
            && self.mode() == kinetics::Mode::Auto
            && style(&self.snapshot) != "off"
    }

    unsafe fn stop_attention(&mut self) {
        KillTimer(self.hwnd, INBOX_ANIM);
        self.attention = Animation::default();
        VIEW.with(|v| v.borrow_mut().set_cue(self.hwnd, Cue::default()));
    }

    // Revalidate the event only when the model or visible page changes.
    // The animation timer itself does not scan sessions or call the bridge.
    pub(super) unsafe fn reconcile_attention(&mut self) {
        if self.attention.start.is_some()
            && (!self.attention_allowed()
                || self.attention.effect != style(&self.snapshot)
                || self
                    .attention
                    .hold
                    .is_some_and(|seq| self.expanded || !live_pulse(&self.snapshot, seq)))
        {
            self.stop_attention();
        }
    }
    pub(super) unsafe fn inbox_tick(&mut self) {
        let Some(start) = self.attention.start else {
            return;
        };
        let Some((lift, glow)) = notice_motion(
            self.attention.effect,
            start.elapsed().as_millis(),
            self.dpi,
            self.attention.hold.is_some(),
        ) else {
            self.stop_attention();
            return;
        };
        let cue = Cue {
            lift,
            glow,
            waiting: self.attention.waiting,
        };
        VIEW.with(|v| v.borrow_mut().set_cue(self.hwnd, cue));
    }
}
