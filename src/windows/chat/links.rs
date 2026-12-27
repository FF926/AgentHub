//! Markdown links are plain native text plus explicit, validated destinations.
//! RichEdit retains selection and never determines which target to launch.
use super::*;
use std::rc::Rc;

#[cfg(test)]
mod tests;

pub(super) const MAX_LINKS: usize = 1024;
pub(in crate::windows) const REQUEST: u32 = WM_APP + 161;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Link {
    pub start: i32,
    pub end: i32,
    pub kind: &'static str,
    pub target: Rc<str>,
}

pub(super) fn parse(md: &Value, units: &[u16]) -> Vec<Link> {
    let mut items = Vec::new();
    let boundary = |i| i <= units.len() && !matches!(units.get(i), Some(0xdc00..=0xdfff));
    let mut cursor = 0;
    for item in md["links"].as_array().into_iter().flatten().take(MAX_LINKS) {
        let (Some(start), Some(len)) = (item["start"].as_u64(), item["len"].as_u64()) else {
            continue;
        };
        let (start, end) = (start as usize, start.saturating_add(len) as usize);
        if start < cursor || end <= start || !boundary(start) || !boundary(end) {
            continue;
        }
        let kind = match s(item, "kind") {
            "web" => "web",
            "file" => "file",
            _ => continue,
        };
        let target = s(item, "target");
        if !agenthub::valid_chat_target(kind, target) {
            continue;
        }
        items.push(Link {
            start: start as i32,
            end: end as i32,
            kind,
            target: target.into(),
        });
        cursor = end;
    }
    items
}

pub(super) unsafe fn format(chat: &Chat, links: &[Link]) {
    let fmt = CharFormat {
        size: size_of::<CharFormat>() as u32,
        mask: 0x4000_0004, // CFM_COLOR | CFM_UNDERLINE, preserving heading/strong/mono.
        effects: 4,
        color: rgb(0x76b9ff),
        ..Default::default()
    };
    for link in links {
        chat.select(link.start, link.end);
        SendMessageW(
            chat.hwnd,
            EM_SETCHARFORMAT,
            SCF_SELECTION,
            &fmt as *const _ as isize,
        );
    }
}

// EM_CHARFROMPOS returns the nearest insertion point, including in margins.
// Reject whitespace *beside* a link and padded table gaps by checking actual
// on-screen character positions in the same coordinate space as RichEdit.
pub(super) unsafe fn hit(hwnd: HWND, links: &[Link], pt: POINT, dpi: i32) -> Option<usize> {
    if links.is_empty() || GLIDE.with(|v| v.try_borrow().map_or(true, |v| v.is_some())) {
        return None;
    }
    let cp = SendMessageW(hwnd, WM_USER + 39, 0, &pt as *const POINT as isize) as i32;
    let first = links.partition_point(|l| l.end < cp);
    for (i, link) in links.iter().enumerate().skip(first) {
        if link.start > cp {
            break;
        }
        let start = char_point(hwnd, link.start);
        let end = char_point(hwnd, link.end);
        let inside = cp.min(link.end - 1);
        let probe = char_point(hwnd, inside);
        if pt.y < probe.y || pt.y >= probe.y + px(dpi, 24) {
            continue;
        }
        let line = SendMessageW(hwnd, EM_EXLINEFROMCHAR, 0, inside as isize);
        let next = SendMessageW(hwnd, EM_LINEINDEX, (line + 1) as usize, 0) as i32;
        if next >= 0 && pt.y >= char_point(hwnd, next).y {
            continue;
        }
        let left = if probe.y == start.y {
            start.x
        } else {
            char_point(
                hwnd,
                SendMessageW(hwnd, EM_LINEINDEX, line as usize, 0) as i32,
            )
            .x
        };
        let right = if probe.y == end.y {
            end.x
        } else {
            // Soft wrap. Only the final glyph may extend beyond this caret.
            probe.x + px(dpi, 16)
        };
        if pt.x >= left.min(right) && pt.x < left.max(right) {
            return Some(i);
        }
    }
    None
}

// Show the actual destination in the transcript. Keep it clear of the text
// under the mouse, and render ampersands literally, never as accelerators.
pub(super) unsafe fn address(hwnd: HWND, dc: HDC, client: RECT, link: &Link, pt: POINT, dpi: i32) {
    if GetCapture() == hwnd {
        return;
    }
    let font = draw::font(dpi, 13);
    let old = SelectObject(dc, font);
    let mut width = 0;
    let lines = reader::wrap(dc, dpi, &link.target, &mut width);
    let w = px(dpi, width - 10).min(client.right - px(dpi, 8));
    let step = px(dpi, 18);
    let pad = px(dpi, 6);
    let room = pt.y.max(client.bottom - pt.y) - px(dpi, 24);
    let count = ((room - pad * 2) / step).max(1).min(lines.len() as i32);
    let h = step * count + pad * 2;
    let x = (pt.x - px(dpi, 10))
        .min(client.right - w - px(dpi, 4))
        .max(0);
    let y = if pt.y + h + px(dpi, 24) <= client.bottom {
        pt.y + px(dpi, 22)
    } else {
        (pt.y - h - px(dpi, 20)).max(0)
    };
    let brush = CreateSolidBrush(rgb(0x303035));
    let pen = CreatePen(PS_SOLID, 1, rgb(0x505055));
    let old_brush = SelectObject(dc, brush);
    let old_pen = SelectObject(dc, pen);
    RoundRect(dc, x, y, x + w, y + h, px(dpi, 14), px(dpi, 14));
    SelectObject(dc, old_pen);
    SelectObject(dc, old_brush);
    DeleteObject(pen);
    DeleteObject(brush);
    let back = SetBkMode(dc, TRANSPARENT as i32);
    let ink = SetTextColor(dc, rgb(0xe6e6eb));
    for i in 0..count {
        let mut line = lines[i as usize].clone();
        if i + 1 == count && lines.len() > count as usize {
            line.push('…')
        }
        let top = y + pad + i * step;
        let mut r = RECT {
            left: x + px(dpi, 10),
            top,
            right: x + w - pad,
            bottom: top + step,
        };
        DrawTextW(
            dc,
            wide(&line).as_mut_ptr(),
            -1,
            &mut r,
            DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
    }
    SetTextColor(dc, ink);
    SetBkMode(dc, back);
    SelectObject(dc, old);
    DeleteObject(font);
}

thread_local! {
    static PRESS: Cell<Option<(usize, POINT)>> = const { Cell::new(None) };
    static PENDING_LINK: Cell<Option<(usize, bool)>> = const { Cell::new(None) };
}

pub(super) fn cancel() {
    PRESS.take();
    PENDING_LINK.take();
}

unsafe fn selected(hwnd: HWND) -> bool {
    let mut range = [0i32; 2];
    SendMessageW(hwnd, EM_EXGETSEL, 0, range.as_mut_ptr() as isize);
    range[0] != range[1]
}

unsafe fn index_at(hwnd: HWND, pt: POINT) -> Option<usize> {
    if let Some(Hover::Link(index)) = hover_key(hwnd, pt) {
        Some(index)
    } else {
        None
    }
}

pub(super) unsafe fn dragged(from: POINT, to: POINT) -> bool {
    (from.x - to.x).abs() >= GetSystemMetrics(SM_CXDRAG).max(1)
        || (from.y - to.y).abs() >= GetSystemMetrics(SM_CYDRAG).max(1)
}

unsafe fn request(hwnd: HWND, index: usize, context: bool) {
    PENDING_LINK.set(Some((index, context)));
    if PostMessageW(hwnd, REQUEST, 0, 0) == 0 {
        PENDING_LINK.take();
    }
}

// Dispatch only after RichEdit has finished capture and selection. The main
// loop consumes this one-shot request against the current session snapshot.
pub(super) unsafe fn pointer(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let pt = POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    };
    match msg {
        WM_LBUTTONDOWN => {
            PRESS.take();
            if w & (4 | 8) != 0 {
                return None;
            }
            let index = index_at(hwnd, pt)?;
            // RichEdit can release and reacquire capture as it gains focus.
            // Arm only once its own WM_LBUTTONDOWN has completed.
            let result = DefSubclassProc(hwnd, msg, w, l);
            if GetCapture() == hwnd && index_at(hwnd, pt) == Some(index) {
                PRESS.set(Some((index, pt)));
            }
            return Some(result);
        }
        WM_MOUSEMOVE => {
            if let Some((_, start)) = PRESS.get() {
                if dragged(start, pt) || w & 1 == 0 {
                    PRESS.take();
                }
            }
        }
        WM_LBUTTONUP => {
            let (index, start) = PRESS.take()?;
            let same = !dragged(start, pt) && index_at(hwnd, pt) == Some(index);
            let result = DefSubclassProc(hwnd, msg, w, l);
            if same && !selected(hwnd) && index_at(hwnd, pt) == Some(index) {
                request(hwnd, index, false);
            }
            return Some(result);
        }
        WM_RBUTTONDOWN if index_at(hwnd, pt).is_some() => {
            PRESS.take();
            return Some(0);
        }
        WM_RBUTTONUP => {
            let index = index_at(hwnd, pt)?;
            request(hwnd, index, true);
            return Some(0);
        }
        WM_CANCELMODE | WM_CAPTURECHANGED | WM_KILLFOCUS | WM_LBUTTONDBLCLK | WM_KEYDOWN
        | WM_MOUSELEAVE | WM_VSCROLL | EM_LINESCROLL => {
            PRESS.take();
        }
        WM_DESTROY => cancel(),
        _ => {}
    }
    None
}

fn current(index: usize, owner: &Target, row: &Value) -> Option<Link> {
    if row["historyLoading"] == true || target(row) != *owner {
        return None;
    }
    DECOR.with(|v| {
        let state = v.try_borrow().ok()?;
        let d = state.as_ref()?;
        if d.owner.as_ref()? != owner {
            return None;
        }
        let link = d.links.get(index)?;
        let item = d
            .spans
            .iter()
            .find(|s| s.body <= link.start && link.end <= s.end)?;
        let message = history(row).get(item.slot)?;
        (item.key == fingerprint(message) && agenthub::valid_chat_target(link.kind, &link.target))
            .then(|| link.clone())
    })
}

pub(super) const OPEN: i32 = 1;
pub(super) const COPY: i32 = 2;
const SELECTION: i32 = 3;

fn menu_address(target: &str) -> String {
    let count = target.chars().count();
    let label = if count > 96 {
        target
            .chars()
            .take(66)
            .chain(['…'])
            .chain(target.chars().skip(count - 28))
            .collect()
    } else {
        target.to_owned()
    };
    label.replace('&', "&&")
}

pub(super) unsafe fn menu(hwnd: HWND, chat: HWND, link: &Link) -> i32 {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return 0;
    }
    let file = link.kind == "file";
    let address = menu_address(&link.target);
    let open = if file {
        "在资源管理器中显示"
    } else {
        "在浏览器中打开"
    };
    let copy = if file { "复制路径" } else { "复制链接" };
    AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide(&address).as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, OPEN as usize, wide(open).as_ptr());
    AppendMenuW(menu, MF_STRING, COPY as usize, wide(copy).as_ptr());
    if !chat.is_null() && selected(chat) {
        AppendMenuW(
            menu,
            MF_STRING,
            SELECTION as usize,
            wide("复制选中文本").as_ptr(),
        );
    }
    let pt = cursor();
    SetForegroundWindow(hwnd);
    let choice = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
        pt.x,
        pt.y,
        0,
        hwnd,
        null(),
    );
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
    choice
}

pub(super) unsafe fn open(hwnd: HWND, link: &Link) -> Result<(), &'static str> {
    if !agenthub::valid_chat_target(link.kind, &link.target) {
        return Err("链接地址无效，已取消打开。");
    }
    let target = wide(&link.target);
    match link.kind {
        "web" => {
            let result = ShellExecuteW(
                hwnd,
                wide("open").as_ptr(),
                target.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
            if result as isize > 32 {
                return Ok(());
            }
            Err("无法打开网页，请检查默认浏览器或复制链接。")
        }
        "file" => {
            // PIDLs select a file in Explorer. Never execute a local target or
            // turn any part of this untrusted path into command-line arguments.
            let item = ILCreateFromPathW(target.as_ptr());
            if !item.is_null() {
                let result = SHOpenFolderAndSelectItems(item, 0, null(), 0);
                ILFree(item);
                if result >= 0 {
                    return Ok(());
                }
            }
            Err("无法定位文件，请确认路径存在或复制路径。")
        }
        _ => Err("不支持此链接类型。"),
    }
}

impl Chat {
    pub(in crate::windows) unsafe fn smoke_links(
        &self,
        owner: &Target,
        row: &Value,
        capture: impl FnOnce() -> bool,
    ) -> bool {
        let n = DECOR.with(|v| v.borrow().as_ref().map_or(0, |d| d.links.len()));
        if n < 2 {
            return smoke_failure();
        }
        let mut mouse = POINT::default();
        for (index, expected) in [
            (n - 2, r"D:\project\湖区变化.md"),
            (n - 1, "https://commonmark.org/"),
        ] {
            let Some(link) = current(index, owner, row) else {
                return smoke_failure();
            };
            let a = char_point(self.hwnd, link.start);
            let b = char_point(self.hwnd, link.end);
            mouse = POINT {
                x: (a.x + b.x) / 2,
                y: a.y + px(self.bounds.2, 8),
            };
            if link.target.as_ref() != expected || index_at(self.hwnd, mouse) != Some(index) {
                return smoke_failure();
            }
        }
        let mut stale = row.clone();
        stale["historyLoading"] = json!(true);
        if current(n - 1, owner, &stale).is_some() {
            return smoke_failure();
        }
        SMOKE_MOUSE.set(Some(mouse));
        let ok = capture();
        SMOKE_MOUSE.set(None);
        ok
    }
}

impl App {
    fn visible_link(&self, index: usize) -> Option<Link> {
        let key = self.chat_target.as_ref()?;
        if self.page != Page::Detail(key.clone())
            || !self.expanded
            || self.hidden
            || self.chat.source
            || self.chat.id != key.id
        {
            return None;
        }
        current(index, key, resolve(&self.snapshot, key)?)
    }

    pub(in crate::windows) unsafe fn chat_link(&mut self) {
        let Some((index, context)) = PENDING_LINK.take() else {
            return;
        };
        let Some(link) = self.visible_link(index) else {
            return;
        };
        if self.prefs.smoke {
            return;
        }
        let action = if context {
            menu(self.hwnd, self.chat.hwnd, &link)
        } else {
            OPEN
        };
        if self.visible_link(index).as_ref() != Some(&link) {
            return;
        }
        match action {
            OPEN => {
                if let Err(error) = open(self.hwnd, &link) {
                    self.error = error.to_owned();
                    self.refresh();
                }
            }
            COPY => {
                self.copy_source(&link.target, Feedback::Markdown);
                self.refresh();
            }
            SELECTION => {
                SendMessageW(self.chat.hwnd, WM_COPY, 0, 0);
            }
            _ => {}
        }
    }
}
