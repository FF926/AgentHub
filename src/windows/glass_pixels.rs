//! CI-only compositor probe. Sample only identified points of a synthetic
//! two-colour fixture. Never capture a desktop image or log pixel values.
use super::*;

#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    fn DwmFlush() -> i32;
}

struct TestWindow(HWND);

impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0); }
    }
}

const CYAN: u32 = rgb(0x00ffff);

unsafe extern "system" fn paint(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg != WM_PAINT { return DefWindowProcW(h, msg, w, l); }
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(h, &mut ps);
    let layered = GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_LAYERED as isize != 0;
    SetDCBrushColor(dc, if layered { 0 } else { CYAN });
    FillRect(dc, &ps.rcPaint, GetStockObject(DC_BRUSH) as HBRUSH);
    EndPaint(h, &ps);
    0
}

unsafe fn settle() {
    let mut msg = MSG::default();
    for _ in 0..4 {
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&msg);
        }
        DwmFlush();
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
}

unsafe fn probe() -> bool {
    const X: i32 = 30;
    const Y: i32 = 30;
    if GetSystemMetrics(SM_CXSCREEN) < X + 726 || GetSystemMetrics(SM_CYSCREEN) < Y + 375 {
        return false;
    }
    let class = wide("AgentHub.GlassPixelFixture");
    let module = GetModuleHandleW(null());
    let atom = RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(paint), hInstance: module, lpszClassName: class.as_ptr(),
        ..Default::default()
    });
    assert_ne!(atom, 0);
    let window = |extra| {
        let h = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | extra,
            class.as_ptr(), null(), WS_POPUP, X, Y, 726, 375,
            null_mut(), null_mut(), module, null(),
        );
        assert!(!h.is_null());
        TestWindow(h)
    };
    let plate = window(0);
    let sample = |owner, x, y| {
        let p = POINT { x: X + x, y: Y + y };
        if WindowFromPoint(p) != owner || PtInRect(&bounds(owner), p) == 0 {
            return None;
        }
        let screen = GetDC(null_mut());
        if screen.is_null() { return None; }
        let color = GetPixel(screen, p.x, p.y);
        ReleaseDC(null_mut(), screen);
        (color != u32::MAX).then_some(color)
    };
    ShowWindow(plate.0, SW_SHOWNOACTIVATE);
    settle();
    // A locked or noninteractive runner may have windows but no readable
    // display. Establish a positive control before checking any corners.
    if sample(plate.0, 360, 32) != Some(CYAN) { return false; }

    let hud = window(WS_EX_LAYERED | WS_EX_COMPOSITED);
    let mut bg = Backdrop::default();
    let alpha = bg.configure(220, Some(70));
    assert_ne!(SetLayeredWindowAttributes(hud.0, 0, alpha, LWA_ALPHA), 0);
    let strip = Area(140, 0, 206, 44);
    let panel = Area(0, 52, 484, 198);
    VIEW.with(|v| v.replace(Frame::with_size(144, 484, 250, strip, Some(panel))));
    for amount in [1., 0.5, 0., 1.] {
        let visible = VIEW.with(|v| {
            let f = v.borrow();
            f.region(hud.0, amount);
            f.visible_panel(amount)
        });
        ShowWindow(hud.0, SW_SHOWNOACTIVATE);
        bg.follow(hud.0);
        RedrawWindow(hud.0, null(), null_mut(), RDW_INVALIDATE | RDW_UPDATENOW);
        settle();
        for area in [Some(strip), visible].into_iter().flatten() {
            let r = area.scaled(144);
            let center = sample(hud.0, (r.left + r.right) / 2, (r.top + r.bottom) / 2);
            assert!(center.is_some_and(|c| c != CYAN), "missing visible HUD interior");
            for x in [r.left + 3, r.right - 4] {
                for y in [r.top + 3, r.bottom - 4] {
                    assert!(sample(plate.0, x, y) == Some(CYAN),
                        "opaque corner at ({x}, {y}), reveal {amount}");
                }
            }
        }
        assert!(sample(plate.0, 362, 72) == Some(CYAN), "strip-to-panel gap covered");
        if amount < 1. {
            assert!(sample(plate.0, 362, 320) == Some(CYAN), "fold left a visible pane");
        }
    }
    VIEW.with(|v| v.replace(Frame::default()));
    eprintln!("PASS composited corners and gap at 150%, strip material={}, panel material={}",
        !bg.strip.surface.is_null(), !bg.panel.surface.is_null());
    true
}

#[test]
#[ignore = "runs separately on a Windows Actions runner"]
fn composed_corners_and_gap_at_150_percent() {
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
        eprintln!("SKIP pixel probe outside Actions");
        return;
    }
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let com = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0;
        if !probe() {
            eprintln!("SKIP real pixels: no readable interactive desktop with visible test fixture");
        }
        if com { CoUninitialize(); }
    }
}
