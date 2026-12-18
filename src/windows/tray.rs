//! Shell may deliver a callback synchronously to WndProc instead of posting
//! it to GetMessage. Defer only recognized actions to the owning app loop.
use super::*;

pub(super) const ID: u32 = 1;
pub(super) const OPEN_BALLOON: u32 = CHANGE + 7;
// The win32 metadata contains NINF_KEY and NIN_SELECT, not the composed macro.
const KEY_SELECT: u32 = NIN_SELECT | NINF_KEY;

pub(super) fn command(w: WPARAM, l: LPARAM) -> Option<u32> {
    let data = l as u32;
    // Older notifications carry uID in wParam. Version 4 packs uID in
    // HIWORD(lParam) instead, with possible screen coordinates in wParam.
    let packed = data >> 16;
    if !(packed == ID || packed == 0 && w == ID as usize) {
        return None;
    }
    match data & 0xffff {
        WM_LBUTTONUP | NIN_SELECT | KEY_SELECT => Some(REOPEN),
        NIN_BALLOONUSERCLICK => Some(OPEN_BALLOON),
        WM_RBUTTONUP | WM_CONTEXTMENU => Some(POPUP),
        _ => None,
    }
}

impl App {
    /// Exercise the same WndProc and reposted message path as Explorer.
    /// Stop before TrackPopupMenu, which requires an interactive selection.
    pub(super) unsafe fn smoke_tray(&mut self) -> bool {
        let hwnd = self.hwnd;
        self.expanded = false;
        self.hidden = true;
        self.refresh();
        if IsWindowVisible(hwnd) != 0 {
            return crate::windows::smoke_failure();
        }
        let mut received = MSG::default();
        for (event, expected) in [
            (WM_LBUTTONUP, REOPEN),
            (WM_RBUTTONUP, POPUP),
            (WM_RBUTTONUP, POPUP),
            (NIN_BALLOONUSERCLICK, OPEN_BALLOON),
            (KEY_SELECT | ID << 16, REOPEN),
            (WM_CONTEXTMENU | ID << 16, POPUP),
        ] {
            let w = if event >> 16 == 0 {
                ID as usize
            } else {
                0x14_002a
            };
            SendMessageW(hwnd, TRAY, w, event as LPARAM);
            if PeekMessageW(&mut received, hwnd, expected, expected, PM_REMOVE) == 0 {
                return crate::windows::smoke_failure();
            }
            if expected == REOPEN
                && (!self.handle(&received)
                    || self.hidden
                    || !self.expanded
                    || IsWindowVisible(hwnd) == 0)
            {
                return crate::windows::smoke_failure();
            }
            if expected == POPUP {
                let Some((menu, entries)) = self.tray_menu(None) else {
                    return crate::windows::smoke_failure();
                };
                let count = GetMenuItemCount(menu);
                let sub = GetSubMenu(menu, count-1);
                let themes = preferences::THEMES.len() as i32;
                let ok = !sub.is_null()
                    && themes > 0
                    && GetMenuItemCount(sub) == themes
                    && (0..themes).all(|i| GetMenuItemID(sub, i) as usize == THEME_ITEM + i as usize);
                DestroyMenu(menu);
                if !ok || count != entries.len() as i32 + 1
                    || !entries.iter().any(|(_, c)| *c == Cmd::AllAgents)
                {
                    return crate::windows::smoke_failure();
                }
            }
            if expected == OPEN_BALLOON {
                self.balloon = Some(Target {
                    id: "smoke-removed".into(),
                    request: "expired".into(),
                });
                self.balloon_native = None;
                if !self.handle(&received) || self.page != Page::Tasks || self.error.is_empty() {
                    return crate::windows::smoke_failure();
                }
            }
        }
        // A posted callback takes the exact same path as a sent one.
        if PostMessageW(hwnd, TRAY, ID as WPARAM, WM_LBUTTONUP as LPARAM) == 0
            || PeekMessageW(&mut received, hwnd, TRAY, TRAY, PM_REMOVE) == 0
            || self.handle(&received)
        {
            return crate::windows::smoke_failure();
        }
        DispatchMessageW(&received);
        if PeekMessageW(&mut received, hwnd, REOPEN, REOPEN, PM_REMOVE) == 0 {
            return crate::windows::smoke_failure();
        }
        self.smoke_navigation()
            && command(2, WM_LBUTTONUP as LPARAM).is_none()
            && command(1, (WM_RBUTTONUP | 2 << 16) as LPARAM).is_none()
            && command(1, WM_MOUSEMOVE as LPARAM).is_none()
    }

    /// This is a local hit test only. The synthetic target is never sent to
    /// the desktop bridge or used to open an external application.
    fn smoke_navigation(&mut self) -> bool {
        let old = self.snapshot.take();
        let previous = self.page.clone();
        // Choosing the tray list clears a provider filter and prefers pending
        // work. Each provider gets its own best nonempty tab.
        self.snapshot = json!({"sessions":[
            {"id":"a","agent":"Codex","status":"running"},
            {"id":"b","agent":"ZCode","status":"question"},
            {"id":"c","agent":"Antigravity","status":"done"}
        ]});
        for (name, tab, count) in [
            (Some("Codex"), 2, 1),
            (Some("ZCode"), 1, 1),
            (Some("Antigravity"), 0, 1),
            (None, 1, 1),
        ] {
            self.scope_list(name);
            if self.tab != tab
                || self.task_rows().len() != count
                || self
                    .task_rows()
                    .iter()
                    .any(|r| name.is_some_and(|a| r["agent"] != a))
            {
                return crate::windows::smoke_failure();
            }
        }
        let row = json!({
            "id":"read-only","request":"","status":"question","nativePending":true,
            "agent":"ZCode","readonly":true,"summary":"正在询问","canOpen":true,
            "nativeKey":"demo-key","replyHint":"请在原窗口选择答案。"
        });
        let key = target(&row);
        let jump = Cmd::Jump(native_link(&row).unwrap());
        self.snapshot = json!({"sessions":[row]});
        self.page = Page::Tasks;
        self.preview = None;
        self.scroll = scroll::Scroll::default();
        self.task_order.clear();
        self.tab = 0;
        let passes = [96, 144, 192].into_iter().all(|dpi| {
            self.page = Page::Tasks;
            let list = self.layout(dpi);
            let hit = |frame: &Frame, cmd: &Cmd| {
                frame.hits.iter().any(|(a, c)| {
                    c == cmd
                        && frame
                            .at(px(dpi, a.0 + a.2 / 2), px(dpi, a.1 + a.3 / 2))
                            .is_some_and(|i| &frame.hits[i].1 == cmd)
                })
            };
            if !hit(&list, &jump) || !hit(&list, &Cmd::Open(key.clone())) {
                return crate::windows::smoke_failure();
            }
            self.page = Page::Detail(key.clone());
            let detail = self.layout(dpi);
            hit(&detail, &jump)
                && detail.input.is_none()
                && !detail.hits.iter().any(|(_, c)| {
                    matches!(
                        c,
                        Cmd::Send(_) | Cmd::Approve(..) | Cmd::ReturnNative(_) | Cmd::Skip(_)
                    )
                })
        });
        self.snapshot = old;
        self.page = previous;
        passes
    }
}
