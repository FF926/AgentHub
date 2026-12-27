//! A read-only native viewer for a single table. It owns a snapshot of the
//! selected cells, never a session handle, EDIT binding or delivery action.
use super::*;
use windows_sys::Win32::UI::Controls::SetScrollInfo;
mod anchors;

thread_local! {
    static VIEWER: RefCell<Option<Reader>> = const { RefCell::new(None) };
}

pub(super) fn owns(hwnd: HWND) -> bool {
    !hwnd.is_null()
        && VIEWER.with(|v| {
            v.try_borrow()
                .ok()
                .is_some_and(|r| r.as_ref().is_some_and(|r| r.hwnd == hwnd))
        })
}

struct Reader {
    hwnd: HWND,
    dpi: i32,
    width: i32,
    height: i32,
    offset: [i32; 2],
    columns: Vec<i32>,
    rows: Vec<(i32, Vec<Vec<String>>)>,
    anchors: anchors::Anchors,
    tsv: String,
    feedback: &'static str,
}

const TOP: i32 = 58;

// Wrap by measured glyph width. Split UTF-16 only at a scalar boundary.
// The copy operation continues to use the original cells.
pub(super) unsafe fn wrap(dc: HDC, dpi: i32, cell: &str, width: &mut i32) -> Vec<String> {
    let mut lines = Vec::new();
    for line in cell
        .replace('\t', "    ")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
    {
        let chars = line.encode_utf16().collect::<Vec<_>>();
        let mut tail = chars.as_slice();
        if tail.is_empty() {
            lines.push(String::new())
        }
        while !tail.is_empty() {
            let mut fit = 0;
            let mut size = SIZE::default();
            GetTextExtentExPointW(
                dc,
                tail.as_ptr(),
                tail.len().min(512) as i32,
                px(dpi, 330),
                &mut fit,
                null_mut(),
                &mut size,
            );
            let mut count = (fit.max(1) as usize).min(tail.len());
            if matches!(tail.get(count), Some(0xdc00..=0xdfff)) {
                count = if count > 1 { count - 1 } else { count + 1 };
            }
            GetTextExtentPoint32W(dc, tail.as_ptr(), count as i32, &mut size);
            *width = (*width).max(size.cx * 96 / dpi + 36);
            lines.push(String::from_utf16_lossy(&tail[..count]));
            tail = &tail[count..];
        }
    }
    if lines.is_empty() {
        lines.push("—".to_owned());
    }
    lines
}

impl Reader {
    unsafe fn new(hwnd: HWND, dpi: i32, values: &[Vec<String>]) -> Self {
        let mut columns = vec![96; values[0].len()];
        let dc = GetDC(hwnd);
        let mut rows = Vec::new();
        for (i, row) in values.iter().enumerate() {
            let font = draw::font(dpi, if i == 0 { -14 } else { 14 });
            let old = SelectObject(dc, font);
            let fields = row
                .iter()
                .zip(&mut columns)
                .map(|(cell, width)| wrap(dc, dpi, cell, width))
                .collect::<Vec<_>>();
            let height = fields.iter().map(Vec::len).max().unwrap_or(1) as i32 * 23 + 18;
            rows.push((height, fields));
            SelectObject(dc, old);
            DeleteObject(font);
        }
        ReleaseDC(hwnd, dc);
        Self {
            hwnd,
            dpi,
            width: 0,
            height: 0,
            offset: [0; 2],
            columns,
            rows,
            anchors: anchors::Anchors::default(),
            tsv: tables::tsv(values),
            feedback: "",
        }
    }

    unsafe fn layout(&mut self) {
        self.anchors.cancel();
        let mut area = RECT::default();
        GetClientRect(self.hwnd, &mut area);
        self.width = (area.right * 96 + self.dpi - 1) / self.dpi;
        self.height = (area.bottom * 96 + self.dpi - 1) / self.dpi;
        let sizes = [
            self.columns.iter().sum::<i32>() + 36,
            self.rows.iter().map(|r| r.0).sum::<i32>() + 16,
        ];
        for (index, (axis, visible)) in [(SB_HORZ, self.width), (SB_VERT, self.height - TOP)]
            .into_iter()
            .enumerate()
        {
            let info = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
                nMax: sizes[index] - 1,
                nPage: visible.max(1) as u32,
                nPos: self.offset[index],
                ..Default::default()
            };
            self.offset[index] = SetScrollInfo(self.hwnd, axis, &info, 1);
        }
        invalidate(self.hwnd);
    }

    fn copy_button(&self) -> Area {
        Area(self.width - 215, 13, 124, 32)
    }
    fn close_button(&self) -> Area {
        Area(self.width - 81, 13, 64, 32)
    }

    fn spare(&self) -> i32 {
        (self.width - 36 - self.columns.iter().sum::<i32>()).max(0) / self.columns.len() as i32
    }

    fn frame(&self) -> Frame {
        let all = Area(0, 0, self.width, self.height);
        let mut f = Frame::with_size(self.dpi, self.width, self.height, all, None);
        f.fill(all, 0, CHAT_BASE);
        let spare = self.spare();
        let mut y = TOP - self.offset[1];
        for (i, (height, fields)) in self.rows.iter().enumerate() {
            if y >= self.height {
                break;
            }
            if y + height > TOP {
                let mut x = 18 - self.offset[0];
                if i == 0 {
                    f.fill(
                        Area(x, y, self.width + self.offset[0] - 36, *height),
                        8,
                        CHAT_INPUT,
                    );
                }
                for (col, (lines, width)) in fields.iter().zip(&self.columns).enumerate() {
                    let width = *width + spare;
                    if x > self.width {
                        break;
                    }
                    if x + width > 0 {
                        for (j, line) in lines.iter().enumerate() {
                            let top = y + 8 + j as i32 * 23;
                            if top >= self.height {
                                break;
                            }
                            if top + 23 > TOP {
                                let area = Area(x + 12, top, width - 20, 23);
                                let size = if i == 0 { -14 } else { 14 };
                                if !self.anchors.paint(&mut f, (i, col, j), area, size) {
                                    f.text(area, line, size, WHITE);
                                }
                            }
                        }
                    }
                    x += width;
                }
                f.fill(
                    Area(18, y + height - 1, self.width - 36, 1),
                    0,
                    0x353537 | RESOLVED,
                );
            }
            y += height;
        }
        f.fill(Area(0, 0, self.width, TOP), 0, CHAT_BASE);
        let caption = format!("{} 行 × {} 列", self.rows.len() - 1, self.columns.len());
        f.text(Area(21, 12, self.width - 240, 34), caption, 13, FAINT);
        let copy = if self.feedback.is_empty() {
            "复制表格（TSV）"
        } else {
            self.feedback
        };
        f.card(self.copy_button(), 9, CHAT_INPUT, 0x414146 | RESOLVED);
        f.center(self.copy_button(), copy, 13, WHITE);
        f.button(self.close_button(), "关闭", ON_PRIMARY, PRIMARY, Cmd::Back);
        f
    }
}

unsafe fn scroll(reader: &mut Reader, msg: u32, w: WPARAM) {
    let key = w as u16;
    let horizontal = match msg {
        WM_KEYDOWN => matches!(key, VK_LEFT | VK_RIGHT),
        WM_MOUSEWHEEL => GetKeyState(VK_SHIFT as i32) < 0,
        _ => matches!(msg, WM_HSCROLL | WM_MOUSEHWHEEL),
    };
    let offset = &mut reader.offset[if horizontal { 0 } else { 1 }];
    let page = if horizontal {
        reader.width
    } else {
        reader.height - TOP
    };
    match msg {
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = (w >> 16) as i16 as i32 * 66 / 120;
            *offset += if msg == WM_MOUSEWHEEL { -delta } else { delta };
        }
        WM_KEYDOWN => match key {
            VK_UP | VK_LEFT => *offset -= 24,
            VK_DOWN | VK_RIGHT => *offset += 24,
            VK_PRIOR => *offset -= page,
            VK_NEXT => *offset += page,
            VK_HOME => *offset = 0,
            VK_END => *offset = i32::MAX,
            _ => return,
        },
        _ => match key as i32 {
            SB_LINEUP => *offset -= 24,
            SB_LINEDOWN => *offset += 24,
            SB_PAGEUP => *offset -= page,
            SB_PAGEDOWN => *offset += page,
            SB_TOP => *offset = 0,
            SB_BOTTOM => *offset = i32::MAX,
            SB_THUMBTRACK | SB_THUMBPOSITION => {
                let mut info = SCROLLINFO {
                    cbSize: size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_TRACKPOS,
                    ..Default::default()
                };
                let axis = if horizontal { SB_HORZ } else { SB_VERT };
                if GetScrollInfo(reader.hwnd, axis, &mut info) != 0 {
                    *offset = info.nTrackPos;
                }
            }
            _ => return,
        },
    }
    reader.layout();
}

unsafe extern "system" fn reader_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_GETMINMAXINFO {
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        (*(l as *mut MINMAXINFO)).ptMinTrackSize = POINT {
            x: px(dpi, 360),
            y: px(dpi, 190),
        };
        return 0;
    }
    if msg == WM_ERASEBKGND {
        return 1;
    }
    if !owns(hwnd) {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    match msg {
        WM_NCDESTROY => {
            VIEWER.with(|v| v.borrow_mut().take());
            return DefWindowProcW(hwnd, msg, w, l);
        }
        WM_PAINT => {
            let frame = VIEWER.with(|v| v.borrow().as_ref().map(Reader::frame));
            if let Some(frame) = frame {
                frame.paint(hwnd, false);
                VIEWER.with(|v| {
                    if let Some(reader) = v.borrow().as_ref() {
                        reader.address();
                    }
                });
            }
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
        | WM_CANCELMODE | WM_CAPTURECHANGED | WM_KILLFOCUS => {
            anchors::pointer(hwnd, msg, w, l);
            if msg == WM_CANCELMODE {
                return DefWindowProcW(hwnd, msg, w, l);
            }
        }
        WM_LBUTTONDOWN | WM_KEYDOWN => {
            let (close, copy) = if msg == WM_LBUTTONDOWN {
                VIEWER.with(|v| {
                    let state = v.borrow();
                    let r = state.as_ref().unwrap();
                    let x = l as i16 as i32 * 96 / r.dpi;
                    let y = (l >> 16) as i16 as i32 * 96 / r.dpi;
                    (
                        r.close_button().contains(x, y),
                        r.copy_button().contains(x, y),
                    )
                })
            } else {
                (
                    w as u16 == VK_ESCAPE,
                    w as u16 == VK_C && GetKeyState(VK_CONTROL as i32) < 0,
                )
            };
            if close {
                DestroyWindow(hwnd);
            } else if copy {
                let text = VIEWER.with(|v| v.borrow().as_ref().unwrap().tsv.clone());
                copy_text(hwnd, &text, "已复制");
            } else if msg == WM_KEYDOWN {
                VIEWER.with(|v| scroll(v.borrow_mut().as_mut().unwrap(), msg, w));
            } else {
                anchors::pointer(hwnd, msg, w, l);
            }
        }
        WM_TIMER if w == 1 => {
            KillTimer(hwnd, 1);
            VIEWER.with(|v| v.borrow_mut().as_mut().unwrap().feedback = "");
            invalidate(hwnd);
        }
        WM_SIZE if w as u32 != SIZE_MINIMIZED => {
            VIEWER.with(|v| {
                let mut state = v.borrow_mut();
                let r = state.as_mut().unwrap();
                r.layout();
                r.layout();
            });
        }
        WM_DPICHANGED => {
            VIEWER.with(|v| {
                let mut state = v.borrow_mut();
                let reader = state.as_mut().unwrap();
                reader.dpi = (w as u16 as i32).max(96);
                reader.measure_links();
                reader.layout();
            });
            let r = &*(l as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_HSCROLL | WM_VSCROLL => {
            VIEWER.with(|v| scroll(v.borrow_mut().as_mut().unwrap(), msg, w));
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}

unsafe fn copy_text(hwnd: HWND, text: &str, success: &'static str) {
    let copied = document::copy(hwnd, text);
    if owns(hwnd) {
        VIEWER.with(|v| {
            v.borrow_mut().as_mut().unwrap().feedback =
                if copied { success } else { "复制失败" };
        });
        SetTimer(hwnd, 1, 1500, None);
        invalidate(hwnd);
    }
}

unsafe fn create(parent: HWND, values: &[Vec<String>], dpi: i32) -> Option<HWND> {
    if values.is_empty()
        || values[0].is_empty()
        || values.iter().any(|row| row.len() != values[0].len())
    {
        return None;
    }
    let old = VIEWER.with(|v| v.borrow().as_ref().map(|r| r.hwnd));
    if let Some(old) = old {
        DestroyWindow(old);
    }
    let class = wide("AgentHub.TableReader");
    let instance = GetModuleHandleW(null());
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(reader_proc),
        hInstance: instance,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: class.as_ptr(),
        ..Default::default()
    });
    let screen = work(cursor());
    let w = px(dpi, 760).min(screen.right - screen.left);
    let h = px(dpi, (136 + 41 * values.len().min(9) as i32).clamp(280, 500))
        .min(screen.bottom - screen.top);
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        class.as_ptr(),
        wide("AgentHub · 表格").as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_HSCROLL | WS_VSCROLL,
        (screen.left + screen.right - w) / 2,
        (screen.top + screen.bottom - h) / 2,
        w,
        h,
        parent,
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return None;
    }
    // Use a dark title bar, retaining native resizing and snapping.
    glass::DwmSetWindowAttribute(hwnd, 20, &1, size_of::<i32>() as u32);
    let mut reader = Reader::new(hwnd, dpi, values);
    reader.layout();
    reader.layout();
    VIEWER.with(|v| *v.borrow_mut() = Some(reader));
    Some(hwnd)
}

pub(super) unsafe fn open(
    parent: HWND,
    values: Vec<Vec<String>>,
    links: Vec<(usize, usize, links::Link)>,
    smoke: bool,
) -> bool {
    let dpi = if smoke {
        144
    } else {
        GetDpiForWindow(parent).max(96) as i32
    };
    let Some(hwnd) = create(parent, &values, dpi) else {
        return false;
    };
    if !links.is_empty() {
        VIEWER.with(|v| v.borrow_mut().as_mut().unwrap().set_links(&values, links));
    }
    if smoke {
        let frame = VIEWER.with(|v| v.borrow().as_ref().unwrap().frame());
        let saved = frame.smoke_named(hwnd, "agenthub-detail-table.bmp");
        DestroyWindow(hwnd);
        return saved;
    }
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    true
}

#[test]
fn native_viewer_scrolls_both_axes_and_keeps_original_cells() {
    unsafe {
        let long = "🌎观察".repeat(64);
        let mut values = vec![vec!["分区".to_owned(); 11]; 40];
        values[3][2] = long.clone();
        let hwnd = create(null_mut(), &values, 120).unwrap();
        assert!(owns(hwnd));
        SendMessageW(hwnd, WM_HSCROLL, SB_LINEDOWN as WPARAM, 0);
        SendMessageW(hwnd, WM_KEYDOWN, VK_NEXT as WPARAM, 0);
        VIEWER.with(|v| {
            let state = v.borrow();
            let r = state.as_ref().unwrap();
            assert!(r.offset[0] > 0 && r.offset[1] > 0);
            assert!(r.rows[3].1[2].len() > 1);
            assert_eq!(r.rows[3].1[2].concat(), long);
            assert_eq!(r.tsv, tables::tsv(&values));
        });
        SendMessageW(hwnd, WM_KEYDOWN, VK_ESCAPE as WPARAM, 0);
        assert!(!owns(hwnd));
        assert_eq!(IsWindow(hwnd), 0);
    }
}
