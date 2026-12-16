//! A short, monotonic cue. Animate only pixels inside the inbox circle.
//! Window coordinates, hit targets, badge labels and task selection stay fixed.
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
    pub(super) start: Option<Instant>,
    waiting: bool,
}

impl App {
    pub(super) unsafe fn start_attention(&mut self, waiting: bool) {
        if !self.attention_allowed() {
            return;
        }
        self.attention.waiting = waiting;
        self.attention.start = (SetTimer(self.hwnd, INBOX_ANIM, 33, None) != 0).then(Instant::now);
    }
    pub(super) fn attention_allowed(&self) -> bool {
        !self.quiet
            && !self.hidden
            && self.mode() == kinetics::Mode::Auto
            && style(&self.snapshot) != "off"
    }

    pub(super) unsafe fn inbox_tick(&mut self) {
        let Some(start) = self.attention.start else {
            return;
        };
        let effect = style(&self.snapshot);
        let next = self
            .attention_allowed()
            .then(|| notice_motion(effect, start.elapsed().as_millis(), self.dpi))
            .flatten();
        if next.is_none() {
            KillTimer(self.hwnd, INBOX_ANIM);
            self.attention.start = None;
        }
        let cue = next.map_or(Cue::default(), |(lift, glow)| Cue {
            lift,
            glow,
            waiting: self.attention.waiting,
        });
        VIEW.with(|v| v.borrow_mut().set_cue(self.hwnd, cue));
    }
}
