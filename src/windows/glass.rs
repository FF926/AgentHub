// The HUD uses a layered GDI window for native RichEdit, selection and IME.
// Keep the compositor's translucent surface on its own non-interactive plane
// directly behind it. No desktop readback, screenshots or polling.
use super::*;

// DWM owns the blur kernel. Crossfade the neutral tint and the native
// material, rather than multiplying two percentages into the text alpha.
// Do not further attenuate low-opacity HUDs (their child controls are GDI).
fn coverage(opacity: u8, strength: u8) -> u8 {
    let available = u16::from(opacity.saturating_sub(120));
    opacity - ((available * u16::from(strength.min(100)) * 3 + 200) / 400) as u8
}

// The same neutral surface is painted by the list, chat, settings and the
// fallback on Windows versions without a transient system backdrop. Keep
// the standard midpoint very dark, with more diffusion at the upper end.
pub(super) fn surface_tint(color: u32, strength: u8) -> u32 {
    let s = u32::from(strength.min(100));
    let lift = (s * s * 25 + 5000) / 10000;
    color + lift * 0x010101
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const i32, size: u32) -> i32;
    fn DwmExtendFrameIntoClientArea(hwnd: HWND, margins: *const [i32; 4]) -> i32;
}

unsafe fn material(hwnd: HWND, enabled: bool) -> bool {
    const SYSTEM_BACKDROP_TYPE: u32 = 38;
    const TRANSIENT_WINDOW: i32 = 3;
    const NONE: i32 = 1;
    let kind = if enabled { TRANSIENT_WINDOW } else { NONE };
    let margins = [if enabled { -1 } else { 0 }; 4];
    if DwmSetWindowAttribute(hwnd, SYSTEM_BACKDROP_TYPE, &kind, size_of::<i32>() as u32) < 0 {
        return false;
    }
    if DwmExtendFrameIntoClientArea(hwnd, &margins) < 0 {
        DwmSetWindowAttribute(hwnd, SYSTEM_BACKDROP_TYPE, &NONE, size_of::<i32>() as u32);
        return false;
    }
    enabled
}

// The independent settings window is ordinary GDI. Enable glass on its
// own HWND, and use premultiplied coverage for its background pixels only.
// No second topmost window can be left behind when preferences move.
thread_local! {
    static SETTINGS: Cell<(bool, bool, u8)> = const { Cell::new((false, false, 255)) };
}
pub(super) unsafe fn settings_material(hwnd: HWND, enabled: bool, opacity: u8) {
    let (requested, active, _) = SETTINGS.get();
    let active = if requested == enabled { active } else { material(hwnd, enabled) };
    SETTINGS.set((enabled, active, opacity));
}
pub(super) fn settings_pixels(pixels: &mut [u32]) {
    let (_, active, opacity) = SETTINGS.get();
    if !active { return; }
    let strength = preferences::glass_strength();
    let alpha = coverage(opacity, strength);
    let base = themed(BASE);
    let side = themed(mix(BASE, 0x252527, 0.75));
    let tile = themed(TILE);
    let ground = outline::premultiply(base, alpha);
    let rail = outline::premultiply(side, alpha);
    let card = outline::premultiply(tile, alpha.max(166));
    for pixel in pixels {
        let c = *pixel & 0xffffff;
        *pixel = if c == base { ground } else if c == side { rail } else if c == tile { card }
            else { 0xff000000 | c };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_mix_preserves_low_opacity_and_has_a_visible_range() {
        for opacity in 0..=255 {
            assert_eq!(coverage(opacity, 0), opacity);
            assert_eq!(coverage(opacity, 255), coverage(opacity, 100));
            for i in 1..=100 {
                let a = coverage(opacity, i);
                assert!(a <= coverage(opacity, i - 1));
                assert!(a >= opacity.min(120));
                if opacity > 0 { assert!(a >= coverage(opacity - 1, i)); }
            }
        }
        assert!(coverage(255, 1) - coverage(255, 99) >= 95);
        assert!(coverage(224, 1) - coverage(224, 99) >= 74);
        assert!(coverage(224, 100) < coverage(255, 100));
    }

    #[test]
    fn fallback_is_neutral_and_respects_custom_colors_and_other_themes() {
        let previous = theme();
        let colors = CUSTOM.replace([None; 3]);
        let saved = preferences::glass_strength();
        set_theme(3);
        preferences::preview_glass(1);
        let clear = themed(BASE);
        let ink = themed(WHITE);
        preferences::preview_glass(99);
        assert!(themed(BASE) >= clear + 0x161616);
        assert_eq!(themed(WHITE), ink);
        assert_eq!(contrast(themed(TILE)), 0xffffff);
        CUSTOM.set([Some(0xf0f0ed), None, None]);
        assert_eq!(themed(BASE), 0xf0f0ed);
        CUSTOM.set([None; 3]);
        set_theme(2);
        let twilight = themed(BASE);
        preferences::preview_glass(0);
        assert_eq!(themed(BASE), twilight);
        preferences::preview_glass(saved);
        set_theme(previous);
        CUSTOM.set(colors);
    }

    #[test]
    fn preferences_glass_does_not_fade_foreground_or_mutate_plain_gdi() {
        let previous = theme();
        let colors = CUSTOM.replace([None; 3]);
        let saved = preferences::glass_strength();
        set_theme(3);
        preferences::preview_glass(99);
        let source = [themed(BASE), themed(TILE), themed(WHITE), themed(FAINT), 0x24c68f];
        let mut pixels = source;
        let state = SETTINGS.replace((true, false, 224));
        settings_pixels(&mut pixels);
        assert_eq!(pixels, source);
        SETTINGS.set((true, true, 224));
        settings_pixels(&mut pixels);
        assert_eq!(pixels[0], outline::premultiply(source[0], coverage(224, 99)));
        assert!((pixels[1] >> 24) < 255);
        for i in 2..source.len() { assert_eq!(pixels[i], source[i] | 0xff000000); }
        SETTINGS.set(state);
        preferences::preview_glass(saved);
        set_theme(previous);
        CUSTOM.set(colors);
    }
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
        let len = size_of::<i32>() as u32;
        if DwmSetWindowAttribute(panel, DARK_MODE, &1, len) < 0
            || !material(panel, true)
        {
            DestroyWindow(panel);
            return null_mut();
        }
        panel
    }

    pub(super) unsafe fn configure(&mut self, enabled: bool, opacity: u8, strength:u8) -> u8 {
        if !enabled || strength == 0 {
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
    pub(super) unsafe fn sync_material(&mut self) {
        let strength = Slider::Glass.preview(self);
        let opacity = if self.expanded { Slider::Panel } else { Slider::Strip };
        let alpha = self.backdrop.configure(
            draw::theme() == 3 && !self.prefs.smoke && !self.hidden,
            opacity.alpha(self), strength,
        );
        if alpha != self.alpha {
            let style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            if style & WS_EX_LAYERED as isize == 0 {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED as isize);
            }
            if SetLayeredWindowAttributes(self.hwnd, 0, alpha, LWA_ALPHA) != 0 {
                self.alpha = alpha;
            }
        }
    }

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
