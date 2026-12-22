// The HUD uses a layered GDI window for native RichEdit, selection and IME.
// Keep the compositor's translucent surface on its own non-interactive plane
// directly behind it. No desktop readback, screenshots or polling.
use super::*;

// DWM chooses the blur kernel. The foreground remains legible at the
// highest setting, with the old midpoint still close to 85% coverage.
fn coverage(opacity: u8, strength: u8) -> u8 {
    let transmission = (u32::from(strength.min(100)) * 80 + 50) / 100;
    ((u32::from(opacity) * (255 - transmission) + 127) / 255) as u8
}

#[test]
fn glass_coverage_is_bounded_and_monotone() {
    for opacity in [0, 102, 180, 255] {
        assert_eq!(coverage(opacity, 0), opacity);
        assert_eq!(coverage(opacity, 255), coverage(opacity, 100));
        assert!((1..=100).all(|i| coverage(opacity, i) <= coverage(opacity, i - 1)));
    }
    assert_eq!(coverage(255, 50), 215);
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const i32, size: u32) -> i32;
    fn DwmExtendFrameIntoClientArea(hwnd: HWND, margins: *const [i32; 4]) -> i32;
}

unsafe extern "system" fn background_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            FillRect(dc, &ps.rcPaint, GetStockObject(BLACK_BRUSH) as HBRUSH);
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l)
    }
}

#[derive(Default)]
pub(super) struct Backdrop {
    surface: HWND,
    attempted: bool,
}
impl Backdrop {
    unsafe fn create() -> HWND {
        let name = wide("AgentHub.Material");
        let module = GetModuleHandleW(null());
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(background_proc), hInstance: module,
            lpszClassName: name.as_ptr(), ..Default::default()
        });
        // Unowned, because Win32 forces owned popups *above* their owner.
        let panel = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST,
            name.as_ptr(), null(), WS_POPUP | WS_DISABLED,
            0, 0, 1, 1, null_mut(), null_mut(), module, null()
        );
        if panel.is_null() { return panel; }
        const DARK_MODE: u32 = 20;
        const SYSTEM_BACKDROP_TYPE: u32 = 38;
        const TRANSIENT_WINDOW: i32 = 3;
        let len = size_of::<i32>() as u32;
        if DwmSetWindowAttribute(panel, DARK_MODE, &1, len) < 0
            || DwmSetWindowAttribute(panel, SYSTEM_BACKDROP_TYPE, &TRANSIENT_WINDOW, len) < 0
            || DwmExtendFrameIntoClientArea(panel, &[-1; 4]) < 0
        {
            DestroyWindow(panel);
            return null_mut();
        }
        panel
    }

    pub(super) unsafe fn configure(&mut self, enabled: bool, opacity: u8, strength:u8) -> u8 {
        if !enabled {
            if self.attempted { *self = Self::default(); }
            return opacity;
        }
        if !self.attempted {
            self.attempted = true;
            self.surface = Self::create();
        }
        // The system adds the remaining material. If unavailable, leave
        // the dark fallback and the user's opacity untouched.
        if self.surface.is_null() { opacity } else { coverage(opacity, strength) }
    }

    pub(super) unsafe fn hide(&self) {
        if !self.surface.is_null() { ShowWindow(self.surface, SW_HIDE); }
    }

    pub(super) unsafe fn follow(&self, hud: HWND) {
        if self.surface.is_null() { return; }
        if IsWindowVisible(hud) == 0 { self.hide(); return; }
        let clip = CreateRectRgn(0, 0, 0, 0);
        if clip.is_null() { self.hide(); return; }
        if GetWindowRgn(hud, clip) <= NULLREGION || SetWindowRgn(self.surface, clip, 0) == 0 {
            DeleteObject(clip);
            self.hide();
            return;
        }
        let r = bounds(hud);
        if SetWindowPos(self.surface, hud, r.left, r.top, r.right-r.left, r.bottom-r.top,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW) == 0 { self.hide(); }
    }
}
impl Drop for Backdrop {
    fn drop(&mut self) {
        if !self.surface.is_null() { unsafe { DestroyWindow(self.surface); } }
    }
}

impl App {
    pub(super) unsafe fn change_photo(&mut self, reset: bool) {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::UI::Controls::Dialogs::{
            CommDlgExtendedError, GetOpenFileNameW, OPENFILENAMEW, OFN_PATHMUSTEXIST,
            OFN_FILEMUSTEXIST, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_DONTADDTORECENT,
        };
        let index = draw::theme();
        if !matches!(index, 0 | 3) || self.prefs.smoke { return; }
        let owner = if self.in_preferences() { self.prefs.hwnd } else { self.hwnd };
        let result = if reset {
            draw::lake::reset(index)
        } else {
            let mut file = vec![0u16; 32768];
            let title = wide("选择背景图片 · JPG 或 PNG，最大 20 MB");
            let filter = wide("图片 (*.jpg, *.jpeg, *.png)\0*.jpg;*.jpeg;*.png\0");
            let mut dialog = OPENFILENAMEW {
                lStructSize: size_of::<OPENFILENAMEW>() as u32,
                hwndOwner: owner,
                lpstrTitle: title.as_ptr(), lpstrFilter: filter.as_ptr(),
                lpstrFile: file.as_mut_ptr(), nMaxFile: file.len() as u32,
                Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST
                    | OFN_FILEMUSTEXIST | OFN_DONTADDTORECENT, ..Default::default()
            };
            if GetOpenFileNameW(&mut dialog) == 0 {
                if CommDlgExtendedError() == 0 { return; }
                Err("无法打开图片选择窗口。")
            } else {
                let size = file.iter().position(|&x| x == 0).unwrap_or(file.len());
                let path = std::ffi::OsString::from_wide(&file[..size]);
                draw::lake::replace(index, std::path::Path::new(&path))
            }
        };
        if let Err(reason) = result {
            MessageBoxW(owner, wide(reason).as_ptr(), wide("背景图片").as_ptr(), MB_OK | MB_ICONWARNING);
            return;
        }
        // A new image can have identical geometry to its predecessor.
        VIEW.with(|v| v.borrow_mut().cache_transition(false));
        self.refresh();
        redraw_panel(self.hwnd);
    }
}
