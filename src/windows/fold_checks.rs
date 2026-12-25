//! Native --ui-smoke checks for clipping without an intermediate resize.
//! Use only AgentHub's own window regions and the isolated demo transcript.
use super::*;

fn same_host(a: RECT, b: RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

impl App {
    pub(super) unsafe fn smoke_fold_layout(&mut self) -> bool {
        let saved = (self.position, self.dock, self.expanded, self.preview);
        // A secondary monitor left of and above the origin, taskbar excluded.
        let r = RECT {
            left: -2560,
            top: -1270,
            right: 0,
            bottom: 90,
        };
        for (dock, x, y) in [
            (Dock::Free, -2400, -1200),
            (Dock::Free, -140, -25),
            (Dock::Left, -2550, -100),
            (Dock::Right, -25, -100),
            (Dock::Top, -1000, -1250),
            (Dock::Bottom, -1000, 75),
        ] {
            self.position = POINT { x, y };
            self.dock = dock;
            for d in [96, 120, 144, 192] {
                self.expanded = true;
                self.preview = None;
                let (opened, host) = self.anchored_layout(d, r);
                if r.left > host.left
                    || r.right < host.right
                    || r.top > host.top
                    || r.bottom < host.bottom
                    || !opened.smoke_reveal()
                {
                    return smoke_failure();
                }
                for (show, tip) in [(false, None), (false, Some("Codex")), (true, None)] {
                    self.expanded = show;
                    self.preview = tip;
                    let (next, frame) = self.anchored_layout(d, r);
                    let strip = next.strip_bounds();
                    if matches!(dock, Dock::Top | Dock::Bottom)
                        && frame.left + (strip.left + strip.right) / 2 != r.left + (r.right - r.left) / 2
                    {
                        return smoke_failure();
                    }
                    if !same_host(frame, host)
                        || next.strip != opened.strip
                        || px(d, next.width) > frame.right - frame.left
                        || px(d, next.height) > frame.bottom - frame.top
                        || next.panel.is_some() != (show || tip.is_some())
                        || next.hits.iter().any(|(a, _)| {
                            a.0 < 0 || a.1 < 0 || a.0 + a.2 > next.width || a.1 + a.3 > next.height
                        })
                    {
                        return smoke_failure();
                    }
                }
            }
        }
        (self.position, self.dock, self.expanded, self.preview) = saved;
        true
    }

    /// Exercise the last clip with the real RichEdit and an unsent draft.
    /// The exact region after committing the compact layout must equal the
    /// zero-height reveal, with no transient rectangle or missing island.
    pub(super) unsafe fn smoke_fold_editor(&mut self, draft: &str) -> bool {
        let host = bounds(self.hwnd);
        let a = CreateRectRgn(0, 0, 0, 0);
        let b = CreateRectRgn(0, 0, 0, 0);
        let ok = !a.is_null()
            && !b.is_null()
            && (|| {
                let valid = |h| IsWindowVisible(h) != 0;
                for amount in [0.72, 0.28, 0.63, 0.1, 0.0] {
                    VIEW.with(|v| {
                        self.motion.fringe.present(
                            &v.borrow(),
                            self.hwnd,
                            amount,
                            host.left,
                            host.top,
                        )
                    });
                    if !same_host(bounds(self.hwnd), host)
                        || !valid(self.chat.hwnd)
                        || !valid(self.input)
                        || read_text(self.input) != draft
                        || GetWindowRgn(self.hwnd, a) == RGN_ERROR
                    {
                        return false;
                    }
                }
                self.expanded = false;
                self.refresh();
                if !same_host(bounds(self.hwnd), host)
                    || valid(self.input)
                    || valid(self.chat.hwnd)
                    || GetWindowRgn(self.hwnd, b) == RGN_ERROR
                    || EqualRgn(a, b) == 0
                {
                    return false;
                }
                self.expanded = true;
                self.refresh();
                same_host(bounds(self.hwnd), host)
                    && valid(self.input)
                    && valid(self.chat.hwnd)
                    && read_text(self.input) == draft
                    && self.chat_target.is_some()
            })();
        for region in [a, b] {
            if !region.is_null() {
                DeleteObject(region);
            }
        }
        if !ok {
            return smoke_failure();
        }
        eprintln!(
            "AgentHub anchored fold, interrupted reveal, compact region and draft checks passed"
        );
        true
    }
}
