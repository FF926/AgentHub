// Badges belong to a meter. Keep the base image in place while a cue plays.
use super::*;
use attention::Cue;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Inbox {
    area: Area,
    count: usize,
    waiting: bool,
    numbers: bool,
}
impl Frame {
    pub(in crate::windows) fn inbox(
        &mut self,
        area: Area,
        count: usize,
        waiting: bool,
        numbers: bool,
    ) {
        self.inbox.push(Inbox {
            area,
            count,
            waiting,
            numbers,
        })
    }
    pub(in crate::windows) unsafe fn set_cue(&mut self, hwnd: HWND, cue: Cue) {
        if self.cue != cue {
            self.cue = cue;
            self.damage(hwnd, self.strip);
        }
    }
    pub(super) unsafe fn draw_inbox(&self, dst: &mut Dib, cue: Cue) {
        let d = self.dpi;
        for item in &self.inbox {
            let a = item.area;
            let show = item.numbers;
            let w = if !show {
                8
            } else if item.count > 9 {
                19
            } else {
                14
            };
            let mut r = Area(a.0 + 23 - w / 2, a.1 - 2, w, if show { 14 } else { 8 }).scaled(d);
            let active = cue.waiting == item.waiting;
            if active {
                OffsetRect(&mut r, 0, -cue.lift.min(px(d, 2)));
            }
            let c = themed(if item.waiting { AMBER } else { MINT });
            let tint = if active {
                blend(c, themed(WHITE), cue.glow as f32 / 370.)
            } else {
                c
            };
            dst.surface().round(r, px(d, 7), tint);
            if show {
                let font = make_font(d, -10, true);
                let old = SelectObject(dst.dc, font);
                SetBkMode(dst.dc, TRANSPARENT as i32);
                SetTextColor(dst.dc, rgb(themed(BASE)));
                let mut label = wide(&if item.count > 99 {
                    "99+".into()
                } else {
                    item.count.to_string()
                });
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
            ..Cue::default()
        });
        let glow = render(Cue {
            lift: 0,
            glow: 255,
            waiting: first.waiting,
            ..Cue::default()
        });
        base != jump && base != glow && base == render(Cue::default())
    }
}
