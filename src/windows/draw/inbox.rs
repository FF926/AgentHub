//! Layer 4 unclipped badges (`agenthub_motion_system.html`):
//! drawn AFTER icons and stardust at bottom-right (`-3px, -3px`) with a `2px`
//! `#050507` cutout border, `STATE_PALETTE`-synced fill, and strictly zero shadow.
use super::*;
use attention::{AgentState, Cue};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Inbox {
    area: Area,
    count: usize,
    waiting: bool,
    state: AgentState,
    numbers: bool,
}

impl Frame {
    #[allow(dead_code)]
    pub(in crate::windows) fn inbox(
        &mut self,
        area: Area,
        count: usize,
        waiting: bool,
        numbers: bool,
    ) {
        let state = if waiting {
            AgentState::Pending
        } else {
            AgentState::Done
        };
        self.inbox_state(area, count, waiting, state, numbers);
    }

    pub(in crate::windows) fn inbox_state(
        &mut self,
        area: Area,
        count: usize,
        waiting: bool,
        state: AgentState,
        numbers: bool,
    ) {
        self.inbox.push(Inbox {
            area,
            count,
            waiting,
            state,
            numbers,
        })
    }

    pub(in crate::windows) unsafe fn set_cue(&mut self, hwnd: HWND, cue: Cue) {
        if self.cue != cue {
            self.cue = cue;
            self.damage(hwnd, self.strip);
        }
    }

    fn badge_palette(state: AgentState, waiting: bool) -> (u32, u32) {
        match state {
            AgentState::HighRisk => (AgentState::HighRisk.palette().hex, 0xFFFFFF),
            AgentState::Pending => (AgentState::Pending.palette().hex, 0x120A00),
            AgentState::Thinking => (AgentState::Thinking.palette().hex, 0xFFFFFF),
            AgentState::Running => (AgentState::Running.palette().hex, 0x05263A),
            AgentState::Dialogue => (AgentState::Dialogue.palette().hex, 0xFFFFFF),
            AgentState::Done => (AgentState::Done.palette().hex, 0xFFFFFF),
            AgentState::Error => (AgentState::Error.palette().hex, 0x1C0606),
            AgentState::Stardust => (0xC4B5FD, 0x1E1B4B),
            AgentState::Idle => {
                if waiting {
                    (AgentState::Pending.palette().hex, 0x120A00)
                } else {
                    (AgentState::Done.palette().hex, 0xFFFFFF)
                }
            }
        }
    }

    pub(super) unsafe fn draw_inbox(&self, dst: &mut Dib, cue: Cue) {
        let d = self.dpi;
        let cutout_pad = px(d, 2).max(1);
        let cutout_rgb = themed(BASE);

        for item in &self.inbox {
            let a = item.area;
            let show = item.numbers;
            let h = if show { 14 } else { 9 };
            let w = if !show {
                9
            } else if item.count > 9 {
                19
            } else {
                14
            };
            // Layer 4 bottom-right placement (+3 DIP overhang, never clipped by strip).
            let left = (a.0 + a.2 + 3 - w).clamp(1, (self.width - w - 1).max(1));
            let top = (a.1 + a.3 + 3 - h).clamp(1, (self.height - h - 1).max(1));
            let mut r = Area(left, top, w, h).scaled(d);
            let active = cue.waiting == item.waiting;
            if active {
                OffsetRect(&mut r, 0, -cue.lift.min(px(d, 2)));
            }
            let (bg_base, fg_rgb) = Self::badge_palette(item.state, item.waiting);
            let tint = if active {
                blend(bg_base, themed(WHITE), cue.glow as f32 / 370.)
            } else {
                bg_base
            };

            // 2px shell-color (#050507) cutout border — pure flat, zero drop shadow.
            let mut cutout = r;
            InflateRect(&mut cutout, cutout_pad, cutout_pad);
            let outer_radius = (cutout.bottom - cutout.top) / 2;
            dst.surface().round(cutout, outer_radius, cutout_rgb);

            // Inner state-synced badge pill.
            let inner_radius = (r.bottom - r.top) / 2;
            dst.surface().round(r, inner_radius, tint);

            if show {
                let font = make_font(d, -10, true);
                let old = SelectObject(dst.dc, font);
                SetBkMode(dst.dc, TRANSPARENT as i32);
                SetTextColor(dst.dc, rgb(fg_rgb));
                let text = if item.state == AgentState::HighRisk && item.count <= 1 {
                    "!".to_owned()
                } else if item.count > 99 {
                    "99+".to_owned()
                } else {
                    item.count.to_string()
                };
                let mut label = wide(&text);
                DrawTextW(
                    dst.dc,
                    label.as_mut_ptr(),
                    -1,
                    &mut r,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(dst.dc, old);
                DeleteObject(font);
                dst.pending = true;
            }
        }
    }

    pub(in crate::windows) unsafe fn smoke_inbox(&self) -> bool {
        let Some(first) = self.inbox.first() else {
            return false;
        };
        let Some(mut dst) = Dib::new(px(self.dpi, self.width), px(self.dpi, self.height), BASE)
        else {
            return false;
        };
        let mut render = |cue| {
            dst.surface().data.fill(BASE);
            self.draw_inbox(&mut dst, cue);
            dst.surface().data.to_vec()
        };
        let base = render(Cue::default());
        let jump = render(Cue {
            lift: 3,
            glow: 0,
            waiting: first.waiting,
        });
        let glow = render(Cue {
            lift: 0,
            glow: 255,
            waiting: first.waiting,
        });
        base != jump && base != glow && base == render(Cue::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer4_badge_renders_bottom_right_with_2px_shell_cutout_border() {
        let mut f = Frame::with_size(96, 60, 44, Area(0, 0, 60, 44), None);
        // Paint bright interior so we can verify the 2px #050507 cutout ring around the badge.
        f.fill(Area(0, 0, 60, 44), 0, 0x334455);
        f.inbox_state(Area(10, 8, 28, 28), 2, true, AgentState::Pending, true);
        let mut dst = unsafe { Dib::new(60, 44, BASE).unwrap() };
        unsafe { f.render(&mut dst, false) };
        let surf = dst.surface();
        // Badge rect: left = 10+28+3-14 = 27, top = 8+28+3-14 = 25, w=14, h=14 -> [27..41, 25..39].
        // Top-center cutout ring sits at (34, 24) in pure shell fill BASE (#050507).
        assert_eq!(surf.data[(24 * 60 + 34) as usize] & 0xffffff, themed(BASE));
        // Interior fill contains exact Pending amber (#F59E0B).
        assert!(surf.data.iter().any(|&p| (p & 0xffffff) == AgentState::Pending.palette().hex));
    }
}
