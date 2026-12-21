//! A real single-line edit keeps native text selection, clipboard, and IME.
use super::*;
pub(crate) const EDIT_CHANGED: u32 = WM_APP + 0x439;
pub(crate) const BACKGROUND: u32 = INPUT;
thread_local! {
    static EDIT:Cell<HWND>=const{Cell::new(null_mut())};
    static TYPEFACE:Cell<HFONT>=const{Cell::new(null_mut())};
    static DPI:Cell<i32>=const{Cell::new(0)};
}
pub(crate) fn owns(hwnd: HWND) -> bool {
    !hwnd.is_null() && EDIT.get() == hwnd
}
pub(crate) unsafe fn clear() {
    let hwnd = EDIT.get();
    if !hwnd.is_null() {
        SetWindowTextW(hwnd, wide("").as_ptr());
        SetFocus(hwnd);
    }
}
pub(crate) unsafe fn filter() {
    let hwnd = EDIT.get();
    if !hwnd.is_null() {
        query(read_text(hwnd));
    }
}
pub(crate) unsafe fn close() {
    let hwnd = EDIT.replace(null_mut());
    if !hwnd.is_null() {
        DestroyWindow(hwnd);
    }
    let font = TYPEFACE.replace(null_mut());
    if !font.is_null() {
        DeleteObject(font);
    }
    DPI.set(0);
}
pub(crate) unsafe fn sync(parent: HWND, dpi: i32) {
    if !active() {
        close();
        return;
    }
    let mut edit = EDIT.get();
    if !listing() {
        if !edit.is_null() && IsWindowVisible(edit) != 0 {
            SetFocus(parent);
            ShowWindow(edit, SW_HIDE);
        }
        return;
    }
    if edit.is_null() {
        edit = CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            null(),
            WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            1,
            1,
            parent,
            0x513ausize as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        if edit.is_null() {
            return;
        }
        EDIT.set(edit);
        SendMessageW(edit, EM_SETLIMITTEXT, 96, 0);
        SendMessageW(edit, 0x1501, 1, wide("搜索宠物").as_ptr() as isize); // EM_SETCUEBANNER
    }
    if DPI.replace(dpi) != dpi {
        let f = font(dpi, 13);
        SendMessageW(edit, WM_SETFONT, f as usize, 1);
        let old = TYPEFACE.replace(f);
        if !old.is_null() {
            DeleteObject(old);
        }
        let r = Area(223, 101, 384, 21).scaled(dpi);
        SetWindowPos(
            edit,
            null_mut(),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
    if IsWindowVisible(edit) == 0 {
        ShowWindow(edit, SW_SHOW);
        SetFocus(edit);
    }
}
pub(crate) unsafe fn brush(dc: HDC) -> LRESULT {
    let bg = rgb(themed(BACKGROUND));
    SetBkColor(dc, bg);
    SetTextColor(dc, rgb(themed(WHITE)));
    SetDCBrushColor(dc, bg);
    GetStockObject(DC_BRUSH) as LRESULT
}
