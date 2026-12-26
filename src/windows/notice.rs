//! A short-lived, nonactivating corner card. Paint callbacks never borrow App.
//! Only the main pump can navigate, and it rechecks the live route on release.
use super::*;
use std::time::{Duration, Instant};

const WIDTH: i32 = 326;
const HEIGHT: i32 = 112;
const TIMER: usize = 1;
const CLASS: windows_sys::core::PCWSTR = windows_sys::core::w!("AgentHub.Notice.1");

thread_local! {
    static CARD: RefCell<Frame> = RefCell::new(Frame::default());
}

unsafe extern "system" fn window(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            CARD.with(|f| {
                if let Ok(frame) = f.try_borrow() {
                    frame.paint(hwnd, false);
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

// No prompts, tool arguments, chat text or file paths are copied into the
// notice. Match both the request nonce and the source of the current thread.
#[derive(Clone, PartialEq, Eq)]
struct Entry {
    key: Target,
    agent: String,
    source: String,
    state: attention::AgentState,
    original: Option<NativeLink>,
}

impl Entry {
    fn from(row: &Value) -> Self {
        Self {
            key: target(row),
            agent: s(row, "agent").into(),
            source: s(row, "sourceId").into(),
            state: attention::row_agent_state(row),
            original: native_link(row),
        }
    }

    fn valid(&self, snapshot: &Value, quiet: bool) -> bool {
        if quiet || snapshot["demo"] == true || !notice_option(snapshot, "banner") {
            return false;
        }
        let Some(row) = resolve(snapshot, &self.key) else {
            return false;
        };
        self == &Self::from(row) && (waiting_notice(row) || stable_done(snapshot, &self.key))
    }

    fn frame(&self, row: &Value, dpi: i32) -> Frame {
        let surface = Area(0, 0, WIDTH, HEIGHT);
        let mut f = Frame::with_size(dpi, WIDTH, HEIGHT, Area(1, 1, 1, 1), None);
        let palette = self.state.palette();
        let accent = palette.hex | RESOLVED;
        f.card(surface, 13, TILE, BORDER_2);
        f.fill(Area(1, 12, 4, HEIGHT - 24), 2, accent);
        f.logo(Area(17, 13, 20, 20), &self.agent, true);
        f.text(Area(45, 9, 148, 28), &self.agent, -14, WHITE);
        f.chip(
            Area(204, 12, 77, 22),
            palette.label,
            accent,
            mix(TILE, accent, 0.13),
            mix(TILE, accent, 0.3),
        );
        let close = Area(287, 6, 32, 32);
        f.center(close, "×", 20, FAINT);
        // Hide here belongs to this window only. Never forward it to the HUD.
        f.hit(close, Cmd::Hide);
        let label: String = headline(row)
            .chars()
            .filter(|c| !c.is_control())
            .take(100)
            .collect();
        f.text(Area(17, 39, WIDTH - 30, 24), label, 14, WHITE);
        f.hit(Area(12, 37, WIDTH - 24, 29), Cmd::Open(self.key.clone()));
        let note = match self.state {
            _ if row["nativePending"] == true => "在原窗口处理",
            attention::AgentState::Dialogue => "需要你的回答",
            attention::AgentState::Pending | attention::AgentState::HighRisk => "请核对操作",
            _ => "本轮已结束",
        };
        f.text(Area(17, 70, 106, 30), note, 12, FAINT);
        if let Some(link) = &self.original {
            f.outlined_button(
                Area(125, 70, 96, 30),
                "回到原会话 ↗",
                SKY_FG,
                BTN,
                BORDER_2,
                Cmd::Jump(link.clone()),
            );
        }
        f.button(
            Area(229, 70, 84, 30),
            "打开会话",
            ON_PRIMARY,
            PRIMARY,
            Cmd::Open(self.key.clone()),
        );
        f
    }
}

struct Lifetime {
    at: Instant,
    remaining: Duration,
}

impl Lifetime {
    fn expired(&mut self, now: Instant, paused: bool) -> bool {
        if !paused {
            self.remaining = self
                .remaining
                .saturating_sub(now.saturating_duration_since(self.at));
        }
        self.at = now;
        self.remaining.is_zero()
    }
}

#[derive(Default)]
pub(super) struct Notice {
    hwnd: HWND,
    entry: Option<Entry>,
    lifetime: Option<Lifetime>,
    press: Option<usize>,
}

impl Notice {
    unsafe fn create(&mut self, owner: HWND) -> bool {
        if !self.hwnd.is_null() && IsWindow(self.hwnd) != 0 {
            return true;
        }
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return false;
        }
        self.hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            windows_sys::core::w!("AgentHub 轻提醒"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            owner,
            null_mut(),
            instance,
            null(),
        );
        !self.hwnd.is_null()
    }

    pub(super) unsafe fn dismiss(&mut self) {
        if self.entry.take().is_none() {
            return;
        }
        self.press = None;
        self.lifetime = None;
        if GetCapture() == self.hwnd {
            ReleaseCapture();
        }
        KillTimer(self.hwnd, TIMER);
        ShowWindow(self.hwnd, SW_HIDE);
        CARD.with(|v| *v.borrow_mut() = Frame::default());
    }

    pub(super) unsafe fn close(&mut self) {
        self.dismiss();
        if !self.hwnd.is_null() && IsWindow(self.hwnd) != 0 {
            DestroyWindow(self.hwnd);
        }
        self.hwnd = null_mut();
    }

    pub(super) unsafe fn sync(&mut self, snapshot: &Value, quiet: bool) {
        if self
            .entry
            .as_ref()
            .is_some_and(|entry| !entry.valid(snapshot, quiet))
        {
            self.dismiss();
        }
    }

    pub(super) unsafe fn show(&mut self, owner: HWND, row: &Value) -> bool {
        self.dismiss();
        // Let the shell enforce its normal policy during presentations,
        // fullscreen apps, quiet time and locked or disconnected sessions.
        let mut state = 0;
        if SHQueryUserNotificationState(&mut state) < 0 || state != QUNS_ACCEPTS_NOTIFICATIONS {
            return false;
        }
        self.display(owner, row, true)
    }

    unsafe fn display(&mut self, owner: HWND, row: &Value, visible: bool) -> bool {
        if !self.create(owner) {
            return false;
        }
        let mut seconds = 5u32;
        SystemParametersInfoW(
            SPI_GETMESSAGEDURATION,
            0,
            (&mut seconds as *mut u32).cast(),
            0,
        );
        let mut area = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, &mut area) == 0 {
            return false;
        }
        let work = area.rcWork;
        let dpi = (GetDpiForWindow(owner) as i32)
            .max(96)
            .min((work.right - work.left) * 96 / (WIDTH + 40))
            .min((work.bottom - work.top) * 96 / (HEIGHT + 40));
        if dpi < 72 {
            return false;
        }
        let (w, h, margin) = (px(dpi, WIDTH), px(dpi, HEIGHT), px(dpi, 20));
        let r = px(dpi, 26);
        let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, r, r);
        if region.is_null() {
            return false;
        }
        if SetWindowRgn(self.hwnd, region, 0) == 0 {
            DeleteObject(region);
            return false;
        }
        let entry = Entry::from(row);
        CARD.with(|v| *v.borrow_mut() = entry.frame(row, dpi));
        self.entry = Some(entry);
        self.lifetime = Some(Lifetime {
            at: Instant::now(),
            remaining: Duration::from_secs(seconds.clamp(5, 300) as u64),
        });
        if SetTimer(self.hwnd, TIMER, 100, None) == 0
            || SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                work.right - w - margin,
                work.bottom - h - margin,
                w,
                h,
                SWP_NOACTIVATE
                    | SWP_NOOWNERZORDER
                    | if visible {
                        SWP_SHOWWINDOW
                    } else {
                        SWP_HIDEWINDOW
                    },
            ) == 0
            || (IsWindowVisible(self.hwnd) != 0) != visible
        {
            self.dismiss();
            return false;
        }
        if visible {
            redraw_panel(self.hwnd);
        }
        true
    }

    pub(super) fn owns(&self, hwnd: HWND) -> bool {
        !hwnd.is_null() && self.hwnd == hwnd
    }
}

impl App {
    pub(super) unsafe fn notice_message(&mut self, m: &MSG) -> bool {
        let hwnd = m.hwnd;
        let hit = || {
            CARD.with(|v| {
                v.borrow()
                    .at(m.lParam as i16 as i32, (m.lParam >> 16) as i16 as i32)
            })
        };
        match m.message {
            WM_TIMER if m.wParam == TIMER => {
                let inside = WindowFromPoint(cursor()) == hwnd;
                if !inside {
                    CARD.with(|v| v.borrow_mut().set_hover(hwnd, None));
                }
                if self.notice.lifetime.as_mut().is_some_and(|life| {
                    life.expired(Instant::now(), inside || GetCapture() == hwnd)
                }) {
                    self.notice.dismiss();
                } else {
                    self.notice.sync(&self.snapshot, self.quiet);
                }
            }
            WM_MOUSEMOVE => {
                let hover = hit();
                CARD.with(|v| v.borrow_mut().set_hover(hwnd, hover));
            }
            WM_LBUTTONDOWN => {
                self.notice.press = hit();
                if self.notice.press.is_some() {
                    SetCapture(hwnd);
                }
            }
            WM_LBUTTONUP => {
                let down = self.notice.press.take();
                if GetCapture() != hwnd {
                    return true;
                }
                ReleaseCapture();
                let Some(index) = down.filter(|_| down == hit()) else {
                    return true;
                };
                let cmd = CARD.with(|v| v.borrow().hits.get(index).map(|(_, c)| c.clone()));
                let Some(entry) = self.notice.entry.clone() else {
                    return true;
                };
                self.notice.dismiss();
                let Some(cmd @ (Cmd::Open(_) | Cmd::Jump(_))) = cmd else {
                    return true;
                };
                // A form or its host can change between mouse down and up.
                // A stale notice must never redirect to the new queue head.
                let before = self.snapshot();
                self.deliver_notices(&before, false, false);
                if entry.valid(&self.snapshot, self.quiet) {
                    if let Cmd::Open(key) = cmd {
                        self.open_notified_detail(key);
                        SetForegroundWindow(self.hwnd);
                    } else {
                        self.act(cmd);
                    }
                } else {
                    self.page(Page::Tasks);
                    self.error = "提醒对应的会话已变化，请重新选择。".into();
                    self.refresh();
                }
            }
            WM_CLOSE => self.notice.dismiss(),
            _ => return false,
        }
        true
    }

    pub(super) unsafe fn smoke_notice(&mut self) -> bool {
        // Exercise the native region, timer and hit map without displaying an alert.
        let row = json!({"agent":"Claude Code", "id":"notice", "request":"demo-1",
            "title":"统一地图投影", "status":"approval", "readonly":false,
            "detail":"模拟审批", "canOpen":true, "nativeKey":"sample"});
        if !self.notice.display(self.hwnd, &row, false) {
            return false;
        }
        let entry = Entry::from(&row);
        let frame = entry.frame(&row, 192);
        let hit = |x, y| frame.at(x * 2, y * 2).map(|i| &frame.hits[i].1);
        let hwnd = self.notice.hwnd;
        let hidden = self.hidden;
        let mut bounds = RECT::default();
        let ok = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE != 0
            && GetAncestor(hwnd, GA_ROOTOWNER) == self.hwnd
            && GetClientRect(hwnd, &mut bounds) != 0
            && bounds.right > 1
            && bounds.bottom > 1
            && self.notice.lifetime.is_some()
            && hit(303, 22) == Some(&Cmd::Hide)
            && hit(260, 88) == Some(&Cmd::Open(entry.key.clone()))
            && hit(172, 88) == native_link(&row).map(Cmd::Jump).as_ref()
            && frame.smoke_named(hwnd, "agenthub-notice.bmp")
            && self.handle(&MSG {
                hwnd,
                message: WM_CLOSE,
                ..Default::default()
            })
            && self.notice.entry.is_none()
            && self.notice.lifetime.is_none()
            && self.hidden == hidden;
        self.notice.close();
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_pauses_notice_even_past_its_normal_lifetime() {
        let start = Instant::now();
        let mut life = Lifetime {
            at: start,
            remaining: Duration::from_secs(5),
        };
        assert!(!life.expired(start + Duration::from_secs(4), false));
        assert!(!life.expired(start + Duration::from_secs(24), true));
        assert!(life.expired(start + Duration::from_secs(25), false));
    }

    #[test]
    fn notice_is_bound_to_an_active_request_and_original_route() {
        let row = json!({"agent":"Codex","id":"q","request":"r1","status":"approval",
            "readonly":false,"detail":"hidden","canOpen":true,"nativeKey":"route1"});
        let entry = Entry::from(&row);
        let snapshot = json!({"sessions":[row]});
        assert!(entry.valid(&snapshot, false));
        assert!(!entry.valid(&snapshot, true));
        for (field, value) in [
            ("request", json!("r2")),
            ("nativeKey", json!("route2")),
            ("deadlineMs", json!(1)),
            ("sourceId", json!("other")),
            ("status", json!("done")),
            ("readonly", json!(true)),
        ] {
            let mut stale = snapshot.clone();
            stale["sessions"][0][field] = value;
            assert!(!entry.valid(&stale, false));
        }
        let mut off = snapshot;
        off["notifications"] = json!({"banner":false});
        assert!(!entry.valid(&off, false));
    }
}
