//! A bounded, offscreen sheet. Draw at most one overscan row. Scroll by
//! changing its source rectangle and the hit map together, never moving the
//! header, footer, window region, other windows, or the original session.
use super::*;
use std::cell::OnceCell;

pub(super) struct Rows {
    viewport: Area,
    shift: i32,
    first: usize,
    ops: Vec<Op>,
    hits: Vec<(Area, Cmd)>,
    indices: std::ops::Range<usize>,
    sheet: OnceCell<Dib>,
}

impl Rows {
    // The row cache paints an opaque solid sheet. The background wash
    // above it must have reached this exact base colour by its first pixel.
    pub(super) fn top(&self, dpi: i32) -> i32 {
        self.viewport.scaled(dpi).top
    }
    pub(super) fn viewport_rect(&self, dpi: i32) -> RECT {
        self.viewport.scaled(dpi)
    }

    fn visible(&self) -> impl Iterator<Item = (Area, Cmd)> + '_ {
        let Area(x, y, _, h) = self.viewport;
        self.hits.iter().filter_map(move |(a, cmd)| {
            let top = a.1 - self.shift;
            let bottom = (top + a.3).min(h);
            let top = top.max(0);
            (top < bottom).then(|| (Area(x + a.0, y + top, a.2, bottom - top), cmd.clone()))
        })
    }
    pub(super) unsafe fn paint(&self, dc: HDC, d: i32) -> bool {
        let r = self.viewport.scaled(d);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if self.sheet.get().is_none() {
            let Some(mut dst) = Dib::new(w + 1, h + px(d, TASK_ROW_HEIGHT) + 2, themed(BASE)) else {
                return false;
            };
            Frame::paint_ops(&mut dst, d, &self.ops);
            let _ = self.sheet.set(dst);
        }
        let sheet = self.sheet.get().unwrap();
        BitBlt(
            dc,
            r.left,
            r.top,
            w,
            h,
            sheet.dc,
            0,
            px(d, self.shift),
            SRCCOPY,
        ) != 0
    }
}

impl Frame {
    pub(in crate::windows) fn rows(
        &mut self,
        viewport: Area,
        source: Self,
        first: usize,
        shift: i32,
    ) {
        let start = self.hits.len();
        let mut rows = Rows {
            viewport,
            shift,
            first,
            ops: source.ops,
            hits: source.hits,
            indices: start..start,
            sheet: OnceCell::new(),
        };
        self.hits.extend(rows.visible());
        rows.indices.end = self.hits.len();
        self.rows = Some(rows);
    }

    pub(in crate::windows) unsafe fn shift_rows(
        &mut self,
        hwnd: HWND,
        first: usize,
        shift: i32,
    ) -> bool {
        let Some(rows) = self.rows.as_mut().filter(|rows| rows.first == first) else {
            return false;
        };
        if rows.shift == shift {
            return true;
        }
        rows.shift = shift;
        let before = self.hits.len() - rows.indices.len();
        self.hits.splice(rows.indices.clone(), rows.visible());
        rows.indices.end = rows.indices.start + self.hits.len() - before;
        let area = rows.viewport;
        self.damage(hwnd, area);
        true
    }

    pub(super) unsafe fn invalidate_rows(&self, hwnd: HWND, old: &Self) {
        if let Some(rows) = &self.rows {
            if old.rows.as_ref().is_none_or(|prev| {
                prev.first != rows.first || prev.shift != rows.shift || prev.ops != rows.ops
            }) {
                self.damage(hwnd, rows.viewport);
            }
        } else if let Some(rows) = &old.rows {
            self.damage(hwnd, rows.viewport);
        }
    }

    // The row and its nested "open original" link have distinct click
    // targets. Use the hand cursor for both, without tinting cached text
    // or switching render paths on every pointer crossing. Keyboard focus
    // remains a separate, visible outline.
    pub(super) fn paint_hover(&self) -> Option<usize> {
        self.hover.filter(|i| !self.rows.as_ref().is_some_and(|rows| rows.indices.contains(i)))
    }

    pub(super) unsafe fn paint_rows(&self, dc: HDC, r: RECT) -> bool {
        if let Some(rows) = &self.rows {
            let v = rows.viewport.scaled(self.dpi);
            if self.paint_hover().is_none()
                && self.focus.is_none()
                && self.transition.is_none()
                && r.top >= v.top
                && r.bottom <= v.bottom
                && r.left >= v.left
                && r.right <= v.right
            {
                return rows.paint(dc, self.dpi);
            }
        }
        false
    }
}

impl Frame {
    // Probe the real BitBlt crop and click map, never desktop pixels.
    pub(in crate::windows) unsafe fn smoke_list_crop(&self, first_id: &str) -> bool {
        let Some(rows) = &self.rows else { return false };
        let r = rows.viewport.scaled(self.dpi);
        let Some(mut canvas) = Dib::new(px(self.dpi, self.width), px(self.dpi, self.height), KEY)
        else {
            return false;
        };
        if !rows.paint(canvas.dc, self.dpi) {
            return false;
        }
        canvas.pending = true;
        let pix = canvas.surface();
        let row = |y: i32| &pix.data[(y * pix.w + r.left) as usize..(y * pix.w + r.right) as usize];
        let hit = self.at(r.left + px(self.dpi, 60), r.top + px(self.dpi, 15));
        matches!(hit.map(|i| &self.hits[i].1),Some(Cmd::Open(key)) if key.id == first_id)
            && row(r.top - 1)
                .iter()
                .chain(row(r.bottom))
                .all(|p| *p == KEY)
            && row(r.top)
                .iter()
                .chain(row(r.bottom - 1))
                .any(|p| *p != KEY)
            && rows.indices.clone().all(|i| {
                let r2 = self.hits[i].0.scaled(self.dpi);
                r2.top >= r.top && r2.bottom <= r.bottom
            })
    }
}
