//! A displayed link can span several soft wraps and hard breaks. The same
//! measured runs drive text, underlines and pointer bounds in the viewer.
use super::*;

type CellLink = (usize, usize, links::Link);
type LineKey = (usize, usize, usize);

struct Run {
    text: String,
    left: i32,
    width: i32,
    link: Option<usize>,
}

#[derive(Default)]
pub(super) struct Anchors {
    links: Vec<CellLink>,
    runs: HashMap<LineKey, Vec<Run>>,
    hover: Option<(usize, POINT)>,
    press: Option<(usize, POINT, bool)>,
}

impl Anchors {
    pub(super) fn cancel(&mut self) {
        self.press = None;
        self.hover = None;
    }

    pub(super) fn paint(&self, f: &mut Frame, key: LineKey, area: Area, size: i32) -> bool {
        let Some(runs) = self.runs.get(&key) else {
            return false;
        };
        for run in runs {
            let x = area.0 + run.left;
            let color = if run.link.is_some() { 0x76b9ff } else { WHITE };
            // Allow for rounding when turning physical pixels back into DIPs.
            f.text(
                Area(x, area.1, run.width + 3, area.3),
                &run.text,
                size,
                color,
            );
            if run.link.is_some() {
                f.fill(Area(x, area.1 + 19, run.width, 1), 0, color);
            }
        }
        true
    }
}

impl Reader {
    pub(super) unsafe fn set_links(&mut self, values: &[Vec<String>], mut links: Vec<CellLink>) {
        // Convert the original UTF-16 positions to offsets in the concatenated
        // wrapped lines. Tabs expand to four spaces and breaks consume no glyph.
        for group in links.chunk_by_mut(|a, b| (a.0, a.1) == (b.0, b.1)) {
            let (row, col, _) = group[0];
            let mut offsets = vec![0];
            for unit in values[row][col].encode_utf16() {
                let advance = match unit {
                    9 => 4,
                    10 | 13 => 0,
                    _ => 1,
                };
                offsets.push(offsets.last().unwrap() + advance);
            }
            for (_, _, link) in group {
                link.start = offsets[link.start as usize];
                link.end = offsets[link.end as usize];
            }
        }
        self.anchors.links = links;
        self.measure_links();
        self.layout();
        self.layout();
    }

    pub(super) unsafe fn measure_links(&mut self) {
        self.anchors.runs.clear();
        if self.anchors.links.is_empty() {
            return;
        }
        let dc = GetDC(self.hwnd);
        let mut fonts = HashMap::new();
        let mut base = 0;
        for group in self.anchors.links.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
            let (row, col, _) = group[0];
            let size = if row == 0 { -14 } else { 14 };
            let mut end = 0;
            for (line_no, line) in self.rows[row].1[col].iter().enumerate() {
                let units: Vec<_> = line.encode_utf16().collect();
                let start = end;
                end += units.len() as i32;
                let mut runs = Vec::new();
                let mut cursor = start;
                let mut pixels = 0;
                let mut push = |a: i32, b: i32, link: Option<usize>| {
                    if a >= b {
                        return;
                    }
                    let slice = &units[(a - start) as usize..(b - start) as usize];
                    let text = String::from_utf16_lossy(slice);
                    // Match Frame::text's Segoe UI / Microsoft YaHei UI choice.
                    let font = *fonts
                        .entry((size, text.is_ascii()))
                        .or_insert_with(|| draw::make_font(self.dpi, size, text.is_ascii()));
                    let old = SelectObject(dc, font);
                    let mut extent = SIZE::default();
                    GetTextExtentPoint32W(dc, slice.as_ptr(), slice.len() as i32, &mut extent);
                    SelectObject(dc, old);
                    let dip = |n: i32| (n * 96 + self.dpi / 2) / self.dpi;
                    let left = dip(pixels);
                    pixels += extent.cx;
                    runs.push(Run {
                        text,
                        left,
                        width: dip(pixels) - left,
                        link,
                    });
                };
                let first = group.partition_point(|(_, _, l)| l.end <= start);
                for (index, (_, _, link)) in group.iter().enumerate().skip(first) {
                    if link.start >= end {
                        break;
                    }
                    let a = link.start.max(start);
                    let b = link.end.min(end);
                    if b <= a {
                        continue;
                    }
                    push(cursor, a, None);
                    push(a, b, Some(base + index));
                    cursor = b;
                }
                if cursor > start {
                    push(cursor, end, None);
                    self.columns[col] = self.columns[col].max(pixels * 96 / self.dpi + 36);
                    self.anchors.runs.insert((row, col, line_no), runs);
                }
            }
            base += group.len();
        }
        for font in fonts.into_values() {
            DeleteObject(font);
        }
        ReleaseDC(self.hwnd, dc);
    }

    fn hit(&self, pt: POINT) -> Option<usize> {
        if self.anchors.runs.is_empty() || pt.y < px(self.dpi, TOP) {
            return None;
        }
        let spare = self.spare();
        let mut y = TOP - self.offset[1];
        for (row, (height, _)) in self.rows.iter().enumerate() {
            if pt.y < px(self.dpi, y + height) {
                let top = y + 8;
                if pt.y < px(self.dpi, top) {
                    return None;
                }
                let line = ((pt.y * 96 + 47) / self.dpi - top) / 23;
                let mut x = 18 - self.offset[0];
                for (col, width) in self.columns.iter().enumerate() {
                    if pt.x < px(self.dpi, x + width + spare) {
                        let runs = self.anchors.runs.get(&(row, col, line as usize))?;
                        return runs.iter().find_map(|run| {
                            let rect = Area(x + 12 + run.left, top + line * 23, run.width, 23)
                                .scaled(self.dpi);
                            (pt.x >= rect.left
                                && pt.x < rect.right
                                && pt.y >= rect.top
                                && pt.y < rect.bottom)
                                .then_some(run.link)
                                .flatten()
                        });
                    }
                    x += width + spare;
                }
                return None;
            }
            y += height;
        }
        None
    }

    pub(super) unsafe fn address(&self) {
        let Some((index, pt)) = self.anchors.hover else {
            return;
        };
        let mut client = RECT::default();
        GetClientRect(self.hwnd, &mut client);
        let dc = GetDC(self.hwnd);
        if !dc.is_null() {
            links::address(
                self.hwnd,
                dc,
                client,
                &self.anchors.links[index].2,
                pt,
                self.dpi,
            );
            ReleaseDC(self.hwnd, dc);
        }
    }

    unsafe fn gesture(&mut self, msg: u32, w: WPARAM, pt: POINT) -> Option<(links::Link, bool)> {
        let index = self.hit(pt);
        match msg {
            WM_MOUSEMOVE => {
                if self.anchors.press.is_some_and(|(_, p, right)| {
                    links::dragged(p, pt) || w & (if right { 2 } else { 1 }) == 0
                }) {
                    self.anchors.press = None;
                }
                if index.is_some() {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                }
                if self.anchors.hover.map(|p| p.0) != index {
                    self.anchors.hover = index.map(|i| (i, pt));
                    if index.is_some() {
                        TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: self.hwnd,
                            dwHoverTime: 0,
                        });
                    }
                    invalidate(self.hwnd);
                }
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                self.anchors.press = index.map(|i| (i, pt, msg == WM_RBUTTONDOWN));
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                let (i, from, context) = self.anchors.press.take()?;
                if index == Some(i) && context == (msg == WM_RBUTTONUP) && !links::dragged(from, pt)
                {
                    self.anchors.hover = None;
                    invalidate(self.hwnd);
                    return Some((self.anchors.links[i].2.clone(), context));
                }
            }
            _ => {
                self.anchors.cancel();
                invalidate(self.hwnd);
            }
        }
        None
    }
}

pub(super) unsafe fn pointer(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) {
    let pt = POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    };
    // The native menu and shell can re-enter the window procedure.
    let request = VIEWER.with(|v| v.borrow_mut().as_mut()?.gesture(msg, w, pt));
    let Some((link, context)) = request else {
        return;
    };
    let action = if context {
        links::menu(hwnd, null_mut(), &link)
    } else {
        links::OPEN
    };
    if !owns(hwnd) {
        return;
    }
    match action {
        links::COPY => copy_text(
            hwnd,
            &link.target,
            if link.kind == "file" {
                "已复制路径"
            } else {
                "已复制链接"
            },
        ),
        links::OPEN => {
            if let Err(error) = links::open(hwnd, &link) {
                MessageBoxW(
                    hwnd,
                    wide(error).as_ptr(),
                    wide("AgentHub · 表格").as_ptr(),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
        _ => {}
    }
}

// Exercise the pointer decision before shell/menu dispatch. No external
// application, clipboard or visible window is involved.
#[test]
fn wrapped_links_follow_utf16_cells_scroll_and_scale() {
    let mut values = vec![vec!["普通".to_owned(); 10]; 25];
    let long = "🌎文档".repeat(25);
    let label = format!("{long}\r\n尾");
    let prefix = "🧭\t";
    values[1][1] = format!("{prefix}{label} 同名 同名");
    let start = prefix.encode_utf16().count() as i32;
    let end = start + label.encode_utf16().count() as i32;
    let link = |start, end, target: &str| {
        (
            1,
            1,
            links::Link {
                start,
                end,
                kind: "web",
                target: target.into(),
            },
        )
    };
    let items = vec![
        link(start, end, "https://a.example/"),
        link(end + 4, end + 6, "https://b.example/"),
    ];
    unsafe {
        let hwnd = create(null_mut(), &values, 96).unwrap();
        VIEWER.with(|v| {
            let mut state = v.borrow_mut();
            let r = state.as_mut().unwrap();
            r.set_links(&values, items);
            assert_eq!(r.tsv, tables::tsv(&values));
            let last = r.rows[1].1[1].len() - 1;
            assert!(last > 1);
            for dpi in [96, 120, 144, 192] {
                r.dpi = dpi;
                r.measure_links();
                r.offset = [73, 32];
                r.layout();
                let mut text = String::new();
                let mut point = POINT::default();
                for line in 0..=last {
                    let top = TOP + r.rows[0].0 + 8 + line as i32 * 23 - r.offset[1];
                    for run in &r.anchors.runs[&(1, 1, line)] {
                        let left = 30 + r.columns[0] + r.spare() + run.left - r.offset[0];
                        point = POINT {
                            x: px(dpi, left),
                            y: px(dpi, top + 10),
                        };
                        assert_eq!(r.hit(point), run.link);
                        point.x = px(dpi, left + run.width) - 1;
                        assert_eq!(r.hit(point), run.link);
                        if run.link == Some(0) {
                            text.push_str(&run.text)
                        }
                    }
                }
                assert_eq!(text, format!("{long}尾"));
                assert_eq!(r.hit(point), Some(1));
                assert_eq!(
                    r.hit(POINT {
                        x: point.x + 1,
                        ..point
                    }),
                    None
                );
                assert_eq!(
                    r.hit(POINT {
                        y: px(dpi, TOP) - 1,
                        ..point
                    }),
                    None
                );
                for (down, up, context) in [
                    (WM_LBUTTONDOWN, WM_LBUTTONUP, false),
                    (WM_RBUTTONDOWN, WM_RBUTTONUP, true),
                ] {
                    r.gesture(down, 0, point);
                    let (target, right) = r.gesture(up, 0, point).unwrap();
                    assert_eq!(target.target.as_ref(), "https://b.example/");
                    assert_eq!(right, context);
                }
                r.gesture(WM_LBUTTONDOWN, 1, point);
                r.gesture(WM_MOUSEMOVE, 1, POINT { x: 0, ..point });
                assert!(r.gesture(WM_LBUTTONUP, 0, point).is_none());
                r.gesture(WM_LBUTTONDOWN, 1, point);
                r.layout();
                assert!(r.gesture(WM_LBUTTONUP, 0, point).is_none());
            }
        });
        DestroyWindow(hwnd);
    }
}
