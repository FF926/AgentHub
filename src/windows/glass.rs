//! Pure Black OLED & Pure Flat zero-shadow policy (`agenthub_motion_system.html`).
//! The HUD renders directly on `#050507` / `#000000` without system frosted-glass
//! blur glare, backdrop tint lift, or non-client DWM shadows.
use super::*;

#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    pub(super) fn DwmSetWindowAttribute(
        hwnd: HWND,
        attr: u32,
        value: *const i32,
        size: u32,
    ) -> i32;
}

/// Disable Windows 11 DWM drop shadow and system window border (Pure Flat zero shadow).
pub(super) unsafe fn disable_window_shadow(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    const DWMWA_NCRENDERING_POLICY: u32 = 2;
    const DWMNCRP_DISABLED: i32 = 1;
    const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_COLOR_NONE: i32 = -2;
    const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
    const DWMSBT_NONE: i32 = 1;
    let size = size_of::<i32>() as u32;
    DwmSetWindowAttribute(hwnd, DWMWA_NCRENDERING_POLICY, &DWMNCRP_DISABLED, size);
    DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &1, size);
    DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &1, size);
    DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &DWMWA_COLOR_NONE, size);
    DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &DWMSBT_NONE, size);
}

/// Pure Black OLED never lifts base tones with frosted-glass glare.
#[inline]
pub(super) fn surface_tint(color: u32, _strength: u8) -> u32 {
    color
}

/// Settings window uses Pure Flat OLED surface with zero system backdrop wash.
pub(super) unsafe fn settings_material(hwnd: HWND, _enabled: bool, _opacity: u8) {
    disable_window_shadow(hwnd);
}

pub(super) fn settings_pixels(_pixels: &mut [u32]) {}

/// Inert backdrop stub retained so window lifecycle call sites stay uniform
/// without spawning frosted-glass composition surfaces behind the OLED shell.
#[derive(Default)]
pub(super) struct Backdrop;

impl Backdrop {
    pub(super) unsafe fn hide(&self) {}
    pub(super) unsafe fn follow(&mut self, _hud: HWND) {}
}

impl App {
    pub(super) unsafe fn sync_material(&mut self) {
        // Pure Black OLED is strictly 100% opaque (#000000). Never apply WS_EX_LAYERED /
        // LWA_ALPHA to the main WS_EX_COMPOSITED host HWND — combining those styles causes
        // both desktop bleed-through (gray wash) and DWM flicker on WM_MOUSEMOVE.
        self.alpha = 255;
        let style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
        if style & WS_EX_LAYERED as isize != 0 {
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, style & !(WS_EX_LAYERED as isize));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_oled_never_lifts_surface_colors_with_frosted_glare() {
        for strength in [0, 25, 50, 100] {
            assert_eq!(surface_tint(0x050507, strength), 0x050507);
            assert_eq!(surface_tint(0x0a0a0e, strength), 0x0a0a0e);
        }
        let mut pixels = [0x050507u32, 0x0a0a0e, 0xf5f7fa];
        let copy = pixels;
        settings_pixels(&mut pixels);
        assert_eq!(pixels, copy);
    }
}
