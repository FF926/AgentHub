//! A cue never resizes a window or touches the document, editor or pet.
//! The small-buffer and full-frame paths share the same pixel coordinates,
//! including rounding of the outer edges at 125% or 150% display scale.
use super::*;
use attention::Cue;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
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
        self.inbox = Inbox {
            area,
            count,
            waiting,
            numbers,
        };
    }

    pub(in crate::windows) unsafe fn set_cue(&mut self, hwnd: HWND, cue: Cue) {
        if self.cue != cue {
            self.cue = cue;
            self.damage(hwnd, self.inbox.area);
        }
    }

    pub(super) unsafe fn draw_inbox(&self, dst: &mut Dib, cue: Cue, local: bool) {
        let Inbox {
            area,
            count,
            waiting,
            numbers,
        } = self.inbox;
        let d = self.dpi;
        let origin = area.scaled(d);
        let rect = |a: Area| {
            let mut r = a.scaled(d);
            if local {
                OffsetRect(&mut r, -origin.left, -origin.top);
            }
            r
        };
        let bounds = rect(area);
        let (cx, cy) = (area.0 + area.2 / 2, area.1 + area.3 / 2);
        let tint = if waiting { AMBER } else { MINT };
        let glow = if cue.waiting { AMBER } else { MINT };
        let amount = cue.glow as f32 / 255.;
        let mut surface = dst.surface();
        surface.pill(bounds, d, &[]);
        if cue.glow != 0 {
            let mid_x = (bounds.left + bounds.right) as f32 * 0.5;
            let mid_y = (bounds.top + bounds.bottom) as f32 * 0.5;
            let radius =
                ((bounds.right - bounds.left).min(bounds.bottom - bounds.top) as f32 * 0.5).max(1.);
            for y in bounds.top.max(0)..bounds.bottom.min(surface.h) {
                for x in bounds.left.max(0)..bounds.right.min(surface.w) {
                    let dx = (x as f32 + 0.5 - mid_x) / radius;
                    let dy = (y as f32 + 0.5 - mid_y) / radius;
                    let a = (1. - dx * dx - dy * dy).max(0.);
                    let p = &mut surface.data[(y * surface.w + x) as usize];
                    *p = mix(*p, glow, amount * a * 0.42);
                }
            }
        }
        let mut glyph = rect(Area(cx - 12, cy - 10, 22, 22));
        OffsetRect(&mut glyph, 0, -cue.lift);
        surface.glyph(glyph, "bubble", mix(WHITE, glow, amount));
        if count > 0 && !numbers {
            surface.round(rect(Area(cx + 6, cy - 14, 9, 9)), px(d, 5), tint);
        } else if count > 0 {
            let width = if count > 9 { 22 } else { 16 };
            let mut badge = rect(Area(cx + 7 - width / 2, cy - 18, width, 16));
            surface.round(badge, px(d, 8), tint);
            let font = make_font(d, -10, true);
            let old = SelectObject(dst.dc, font);
            SetBkMode(dst.dc, TRANSPARENT as i32);
            SetTextColor(dst.dc, rgb(BASE));
            let mut text = wide(&if count > 99 {
                "99+".into()
            } else {
                count.to_string()
            });
            DrawTextW(
                dst.dc,
                text.as_mut_ptr(),
                -1,
                &mut badge,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dst.dc, old);
            DeleteObject(font);
            dst.pending = true;
        }
        // Full frames handle all highlights together in Frame::render.
        if local {
            for (idx, focus) in [(self.hover, false), (self.focus, true)] {
                if idx
                    .and_then(|i| self.hits.get(i))
                    .is_some_and(|(a, _)| *a == area)
                {
                    let mut r = bounds;
                    InflateRect(&mut r, -1, -1);
                    dst.surface().highlight(r, focus, d);
                }
            }
        }
    }

    pub(super) unsafe fn paint_inbox(&self, dest: HDC, damage: RECT) -> bool {
        let b = self.inbox.area.scaled(self.dpi);
        if damage.left < b.left
            || damage.top < b.top
            || damage.right > b.right
            || damage.bottom > b.bottom
        {
            return false;
        }
        let (w, h) = (b.right - b.left, b.bottom - b.top);
        let Some(mut dst) = Dib::new(w, h, 0x101116) else {
            return false;
        };
        self.draw_inbox(&mut dst, self.cue, true);
        BitBlt(dest, b.left, b.top, w, h, dst.dc, 0, 0, SRCCOPY) != 0
    }

    pub(in crate::windows) unsafe fn smoke_inbox(&self) -> bool {
        let r = self.inbox.area.scaled(self.dpi);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let Some(mut dst) = Dib::new(w, h, 0x101116) else {
            return false;
        };
        let mut render = |cue| {
            dst.surface().data.fill(0x101116);
            self.draw_inbox(&mut dst, cue, true);
            dst.surface().data.to_vec()
        };
        let base = render(Cue::default());
        let hop = render(Cue {
            lift: px(self.dpi, 5),
            glow: 0,
            waiting: false,
        });
        let light = render(Cue {
            lift: 0,
            glow: 255,
            waiting: true,
        });
        base != hop && base != light && base == render(Cue::default())
    }
}
