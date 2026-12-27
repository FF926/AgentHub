// Explorer hosts the compact child. Keep the editor and session card in our
// top-level window so Explorer can recreate its band without losing drafts.
use super::*;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

pub(super) const READY: u32 = WM_APP + 151;
pub(super) const VERIFY: u32 = WM_APP + 152;
pub(super) const POLL: usize = 0x7145;
pub(super) const WIDTH: i32 = 276;
const COMPACT: i32 = 176;
const MIN_WIDTH: i32 = 152;
thread_local! { static BAR: RefCell<Frame> = RefCell::new(Frame::default()); }

// The compact label describes one specific task. Never animate its logo
// using the colour of an unrelated, higher-priority session for that agent.
fn capsule_motion(
    frame: &mut Frame,
    snapshot: &Value,
    slots: &attention::StateDebouncer,
    dust: &attention::StardustField,
    now: Instant,
) -> bool {
    let Some(row) = island_row(snapshot) else { return false };
    let Some(agent) = AGENTS.into_iter().chain(OBSERVED.iter().map(|&(name, _)| name))
        .find(|&name| name == s(row, "agent")) else {
        return false;
    };
    let state = slots.state_of(agent);
    if !state.animates_icon() || attention::row_agent_state(row) != state {
        return false;
    }
    let Area(x, y, ..) = frame.strip;
    let phase_s = slots.phase_secs(agent, now);
    // Replace just the static 24 DIP logo in island::capsule, keeping
    // the original text, measured progress, hit boxes and child size.
    frame.fill(Area(x + 13, y + 10, 24, 24), 0, BASE);
    let ring = Area(x + 9, y + 6, 32, 32);
    frame.slot_ring(ring, agent, SlotOptics { state, percent: None, phase_s, done_s: 0.0 });
    frame.logo_scaled(ring.slot_logo(state), agent, true, breath_scale(state, phase_s), 255);
    let (embers, glints) = dust.snapshot_for(agent);
    frame.slot_stardust(ring, agent, embers, glints);
    true
}

// Slot.width is available space in Explorer, not a request to fill it.
// Measure the same font and single-line text as the paint pass, rounding
// up in small steps so adjacent glyphs don't continuously resize the child.
pub(super) fn content_width(d: i32, text: &str, font_size: i32, padding: i32, capacity: i32) -> i32 {
    let needed = padding + text_width(d, text, font_size) + 4;
    (((needed + 7) / 8) * 8).max(MIN_WIDTH).min(capacity)
}

pub(super) fn text_width(d: i32, text: &str, font_size: i32) -> i32 {
    let mut rect = RECT::default();
    let mut label = wide(text);
    let fallback = || (text.chars().take(100).count() as i32) * font_size.abs();
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() { return fallback(); }
        let font = draw::make_font(d, font_size, text.is_ascii());
        if font.is_null() {
            DeleteDC(dc);
            return fallback();
        }
        let old = SelectObject(dc, font);
        DrawTextW(dc, label.as_mut_ptr(), -1, &mut rect, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dc, old);
        DeleteObject(font);
        DeleteDC(dc);
    }
    ((rect.right - rect.left) * 96 + d - 1) / d
}

fn preference() -> Option<std::path::PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA")?;
    Some(std::path::PathBuf::from(root).join("AgentHub").join("dock-v1"))
}

fn free_anchor_path() -> Option<std::path::PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA")?;
    Some(std::path::PathBuf::from(root).join("AgentHub").join("free-anchor-v1"))
}

/// The transparent host also reserves space for the expanded conversation.
/// Only constrain the visible grip. Its local origin changes at each edge.
pub(super) fn drag_origin(desired: POINT, grip: RECT, work: RECT, margin: i32) -> POINT {
    let center = (grip.left + grip.right) / 2;
    POINT {
        x: clamp(desired.x, work.left + margin - center, work.right - margin - center),
        y: clamp(desired.y, work.top - grip.top, work.bottom - grip.bottom),
    }
}

/// Preserve the grab position along the row when rotating a rail to floating.
pub(super) fn horizontal_drop(at: POINT, grab: i32, length: i32, width: i32, height: i32) -> POINT {
    let span = length.max(1);
    POINT {
        x: at.x + width / 2 - (grab.clamp(0, span) * width + span / 2) / span,
        y: at.y - height / 2,
    }
}

/// Clamp a Free Floating anchor point strictly inside the monitor's safe work-area margins.
pub(super) fn clamp_free_anchor(pt: POINT, wa: RECT, margin: i32) -> POINT {
    let mx = margin.max(0).min(((wa.right - wa.left) / 4).max(0));
    let my = margin.max(0).min(((wa.bottom - wa.top) / 4).max(0));
    POINT {
        x: clamp(pt.x, wa.left + mx, wa.right - mx),
        y: clamp(pt.y, wa.top + my, wa.bottom - my),
    }
}

pub(super) fn restore_free_anchor(smoke: bool, wa: RECT) -> POINT {
    let default = POINT {
        x: (wa.left + wa.right) / 2,
        y: wa.top + 36,
    };
    if smoke {
        return default;
    }
    let Some(raw) = free_anchor_path().and_then(|p| std::fs::read_to_string(p).ok()) else {
        return default;
    };
    let mut parts = raw.trim().split(',');
    let (Some(x), Some(y)) = (
        parts.next().and_then(|s| s.parse::<i32>().ok()),
        parts.next().and_then(|s| s.parse::<i32>().ok()),
    ) else {
        return default;
    };
    clamp_free_anchor(POINT { x, y }, wa, 16)
}

pub(super) fn persist_free_anchor(pt: POINT, smoke: bool) {
    if smoke {
        return;
    }
    let Some(path) = free_anchor_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir)
            .and_then(|_| std::fs::write(&path, format!("{},{}", pt.x, pt.y)));
    }
}

pub(super) fn restore(smoke: bool) -> Dock {
    if smoke { return Dock::Free; }
    match preference().and_then(|path| std::fs::read_to_string(path).ok()).as_deref() {
        Some("free") => Dock::Free,
        Some("top") => Dock::Top,
        Some("bottom") => Dock::Bottom,
        Some("left") => Dock::Left,
        Some("right") => Dock::Right,
        _ => Dock::Taskbar,
    }
}

pub(super) fn persist(mode: Dock, smoke: bool) {
    if smoke { return; }
    let Some(path) = preference() else { return };
    let key = match mode {
        Dock::Taskbar => "taskbar",
        Dock::Free => "free",
        Dock::Top => "top",
        Dock::Bottom => "bottom",
        Dock::Left => "left",
        Dock::Right => "right",
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&path, key));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Slot {
    parent: usize,
    pub x: i32,
    pub y: i32,
    pub dpi: i32,
    pub width: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum State {
    #[default]
    Looking,
    Attached,
    Compact,
    Full,
    Unavailable,
    Occluded,
}

fn gap(left: i32, right: i32, width: i32, spans: &[(i32,i32)]) -> Option<i32> {
    let mut start = left;
    for &(a, b) in spans {
        if a.min(right) - start >= width { return Some(start); }
        start = start.max(b);
    }
    (right - start >= width).then_some(start)
}

// Leave the Start, Widgets and notification areas intact. Shrink the
// information displayed before moving the whole capsule above the bar.
fn fit(left: i32, right: i32, dpi: i32, spans: &mut [(i32,i32)]) -> Option<(i32,i32)> {
    spans.sort_unstable();
    [WIDTH, COMPACT, MIN_WIDTH].into_iter().find_map(|width| {
        gap(left, right, px(dpi,width), spans).map(|x| (x,width))
    })
}

#[cfg(all(target_env="msvc",target_arch="x86_64"))]
extern "C" { fn agenthub_ranges(bar: HWND, output: *mut RECT, capacity: i32) -> i32; }

#[cfg(all(target_env="msvc",target_arch="x86_64"))]
unsafe fn probe() -> Result<Slot, State> {
    let bar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
    if bar.is_null() || IsWindowVisible(bar) == 0 { return Err(State::Unavailable); }
    let r = bounds(bar);
    let d = GetDpiForWindow(bar) as i32;
    let h = r.bottom - r.top;
    let mut mi = MONITORINFO{cbSize:size_of::<MONITORINFO>() as u32,..Default::default()};
    if GetMonitorInfoW(MonitorFromWindow(bar,MONITOR_DEFAULTTONEAREST),&mut mi) == 0
        || (mi.rcMonitor.bottom-r.bottom).abs() > px(d,4) || h < 30 || h > px(d,100) || d < 72 {
        return Err(State::Unavailable);
    }
    let dpi = d.min((h-2)*96/44);
    let mut rects = [RECT::default();512];
    let n = agenthub_ranges(bar,rects.as_mut_ptr(),512);
    let now = bounds(bar);
    if n <= 0 || (now.left,now.top,now.right,now.bottom) != (r.left,r.top,r.right,r.bottom) {
        return Err(State::Unavailable);
    }
    let pad = px(d,6);
    let mut spans: Vec<_> = rects[..n as usize].iter()
        .filter(|a| a.bottom>r.top && a.top<r.bottom && a.right>r.left && a.left<r.right)
        .map(|a| (a.left-pad,a.right+pad)).collect();
    let tray = FindWindowExW(bar,null_mut(),wide("TrayNotifyWnd").as_ptr(),null());
    // Some Windows 11 builds expose an empty legacy TrayNotifyWnd at x=0.
    let end = if !tray.is_null() && IsWindowVisible(tray) != 0 {
        let edge = bounds(tray);
        if edge.left > (r.left+r.right)/2 && edge.right > edge.left && edge.left < r.right {
            edge.left - pad
        } else { r.right - px(d,224) }
    } else { r.right - px(d,224) };
    // UIA can report the clock and tray before the main task list exists.
    if !spans.iter().any(|&(a,b)| a<end && b>r.left) { return Err(State::Unavailable); }
    let (x, width) = fit(r.left+pad, end, dpi, &mut spans).ok_or(State::Full)?;
    Ok(Slot { parent:bar as usize, x, y:r.top+(h-px(dpi,44))/2, dpi, width })
}

#[cfg(not(all(target_env="msvc",target_arch="x86_64")))]
unsafe fn probe() -> Result<Slot, State> { Err(State::Unavailable) }

unsafe extern "system" fn proc_bar(hwnd: HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {BAR.with(|v|v.borrow().paint(hwnd,false));0}
        WM_MOUSEACTIVATE => MA_NOACTIVATE as _,
        _=>DefWindowProcW(hwnd,msg,w,l),
    }
}

#[derive(Default)]
pub(super) struct Band {
    pub child: usize,
    pub slot: Option<Slot>,
    rx: Option<Receiver<Result<Slot,State>>>,
    state: State,
    retry: Option<(Slot,Instant)>,
    active: bool,
    pressed: Option<Cmd>,
    armed: bool,
}
impl Band {
    pub(super) fn status(&self) -> &'static str {
        match self.state {
            State::Looking => "正在定位任务栏",
            State::Attached => "已嵌入任务栏",
            State::Compact => "已嵌入任务栏 · 紧凑",
            State::Full => "任务栏空间不足，已靠上沿",
            State::Unavailable => "未找到可用任务栏，已靠上沿",
            State::Occluded => "任务栏无法显示，已靠上沿",
        }
    }

    unsafe fn detach(&mut self) {
        if self.valid() { DestroyWindow(self.child as HWND); }
        self.child=0;
        self.slot=None;
        self.pressed=None;
    }

    pub unsafe fn stop(&mut self,owner:HWND) {
        if !self.active {return}
        KillTimer(owner,POLL);
        self.detach();
        *self=Self::default();
    }
    unsafe fn valid(&self)->bool {
        self.child!=0 && GetWindowThreadProcessId(self.child as HWND,null_mut())!=0 &&
            self.slot.is_some_and(|s|GetParent(self.child as HWND)==s.parent as HWND)
    }
    pub unsafe fn request(&mut self,owner:HWND) {
        if !self.active || self.rx.is_some() {return}
        let (tx,rx)=mpsc::channel();
        let handle=owner as usize;
        self.rx=Some(rx);
        std::thread::spawn(move || {
            let result=if CoInitializeEx(null(),0)>=0 {
                let value=probe();
                CoUninitialize();
                value
            } else {Err(State::Unavailable)};
            if tx.send(result).is_ok() {PostMessageW(handle as HWND,READY,0,0);}
        });
    }
    unsafe fn install(&mut self,slot:Slot)->bool {
        let class=wide("AgentHub.Taskbar");
        let instance=GetModuleHandleW(null());
        RegisterClassW(&WNDCLASSW{lpfnWndProc:Some(proc_bar),hInstance:instance,
            lpszClassName:class.as_ptr(),hCursor:LoadCursorW(null_mut(),IDC_HAND),..Default::default()});
        let bar=slot.parent as HWND;
        if IsWindow(bar)==0 {return false}
        let mut at=POINT{x:slot.x,y:slot.y};
        if ScreenToClient(bar,&mut at)==0 {return false}
        let create=|extra:u32| CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_NOPARENTNOTIFY|extra,
            class.as_ptr(),wide("AgentHub").as_ptr(),WS_CHILD|WS_CLIPSIBLINGS,
            at.x,at.y,px(slot.dpi,slot.width),px(slot.dpi,44),bar,null_mut(),instance,null());
        let mut hwnd=create(WS_EX_LAYERED);
        // A shell without layered-child support can still host an opaque capsule.
        if hwnd.is_null() || SetLayeredWindowAttributes(hwnd,0,255,LWA_ALPHA)==0 {
            if !hwnd.is_null() {DestroyWindow(hwnd);}
            hwnd=create(0);
        }
        if hwnd.is_null() {return false}
        self.child=hwnd as usize;
        self.slot=Some(slot);
        true
    }
}

impl App {
    pub(super) unsafe fn band_ready(&mut self) {
        let Some(Ok(next)) = self.band.rx.as_ref().map(|r|r.try_recv()) else {return};
        self.band.rx = None;
        // Do not move the selected item out from under an active click.
        if self.band.pressed.is_some() && GetCapture() != self.band.child as HWND {
            self.band.pressed = None;
        }
        if self.press.is_some() || self.band.pressed.is_some() {return}
        let state = match next {
            Ok(slot) => {
                if self.band.slot == Some(slot) && self.band.valid() {
                    self.verify_band();
                    return;
                }
                if self.band.retry.is_some_and(|(s,time)| s == slot && Instant::now() < time) {
                    return;
                }
                self.band.detach();
                if self.band.install(slot) { State::Looking } else {
                    self.band.retry = Some((slot, Instant::now() + Duration::from_secs(20)));
                    State::Occluded
                }
            }
            Err(reason) => {
                if self.band.slot.is_none() && self.band.state == reason {return}
                self.band.detach();
                reason
            }
        };
        self.band.state = state;
        self.refresh();
    }

    // A valid child handle alone does not guarantee a visible capsule. On
    // some shells a XAML surface covers all siblings. Verify the hit target
    // after hiding the old popup and again as Explorer rearranges buttons.
    pub(super) unsafe fn verify_band(&mut self) {
        let Some(slot) = self.band.slot else {return};
        if self.hidden || self.expanded || self.motion.panel.moving() || self.band.pressed.is_some() {
            return;
        }
        let child = self.band.child as HWND;
        let rect = bounds(child);
        let pt = POINT { x:(rect.left+rect.right)/2, y:(rect.top+rect.bottom)/2 };
        let hit = WindowFromPoint(pt);
        if self.band.valid() && IsWindowVisible(child)!=0 && PtInRect(&bounds(child),pt)!=0 {
            if hit == child {
                let status = if slot.width == WIDTH { State::Attached } else { State::Compact };
                if self.band.state != status {
                    self.band.state = status;
                    self.paint_settings();
                }
                return;
            }
            // A foreground menu or a fullscreen app is temporary. Only fall
            // back when Explorer itself keeps intercepting the child.
            if GetAncestor(hit, GA_ROOT) != slot.parent as HWND {return}
            SetWindowPos(child,HWND_TOP,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE);
            if WindowFromPoint(pt) == child {return}
        }
        self.band.detach();
        self.band.retry = Some((slot, Instant::now()+Duration::from_secs(20)));
        self.band.state = State::Occluded;
        self.refresh();
    }

    pub(super) unsafe fn sync_band(&mut self) {
        if self.hidden || self.dock!=Dock::Taskbar || self.prefs.smoke {
            self.band.stop(self.hwnd);
            return;
        }
        if !self.band.active {
            self.band.active=true;
            SetTimer(self.hwnd,POLL,2500,None);
            self.band.request(self.hwnd);
        }
    }

    pub(super) unsafe fn show_band(&mut self) -> bool {
        if !self.band.valid() { return false }
        let child=self.band.child as HWND;
        if self.expanded {
            self.band.pressed = None;
            if GetCapture() == child {ReleaseCapture();}
            ShowWindow(child,SW_HIDE);
            return false;
        }
        let mut frame=self.layout(self.dpi);
        if self.hud_motion_enabled() {
            capsule_motion(&mut frame, &self.snapshot, &self.motion.debouncer,
                &self.motion.stardust, Instant::now());
        }
        frame.cue=VIEW.with(|v|v.borrow().cue);
        let width = px(frame.dpi,frame.strip.2);
        let height = px(frame.dpi,frame.strip.3);
        BAR.with(|v|{v.replace(frame);v.borrow().region(child,1.);});
        SetLayeredWindowAttributes(child,0,self.alpha,LWA_ALPHA);
        if IsWindowVisible(child)==0 {
            self.band.armed=WindowFromPoint(cursor())!=self.hwnd;
        }
        let ok=SetWindowPos(child,HWND_TOP,0,0,width,height,SWP_NOMOVE|SWP_NOACTIVATE|SWP_SHOWWINDOW);
        PostMessageW(self.hwnd,VERIFY,0,0);
        if ok==0 || IsWindowVisible(child)==0 { return false }
        invalidate(child);
        true
    }
    // The timer belongs to the host. Only switch display lists once the
    // taskbar child is visible, never during the final frames of a fold.
    pub(super) unsafe fn slot_surface(&self) -> (HWND, &'static std::thread::LocalKey<RefCell<Frame>>) {
        let child = self.band.child as HWND;
        if !self.expanded && self.band.valid() && IsWindowVisible(child) != 0 {
            (child, &BAR)
        } else {
            (self.hwnd, &VIEW)
        }
    }
    pub(super) unsafe fn band_cue(&self,cue:attention::Cue) {
        if self.band.child!=0 && !self.expanded {
            BAR.with(|v|v.borrow_mut().set_cue(self.band.child as HWND,cue));
        }
    }
    pub(super) unsafe fn band_input(&mut self,m:&MSG)->bool {
        let hit=||BAR.with(|v|{
            let f=v.borrow();
            f.at(m.lParam as i16 as i32,(m.lParam>>16) as i16 as i32).map(|i|f.hits[i].1.clone())
        });
        if self.hidden || self.expanded || IsWindowVisible(m.hwnd)==0 {return false}
        match m.message {
            WM_MOUSEMOVE=>{
                let mut track=TRACKMOUSEEVENT{cbSize:size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags:TME_LEAVE|TME_HOVER,hwndTrack:m.hwnd,
                        dwHoverTime:self.timing_ms(Slider::Enter)};
                TrackMouseEvent(&mut track);
            }
            WM_MOUSELEAVE=>self.band.armed=true,
            WM_CANCELMODE | WM_CAPTURECHANGED=>{self.band.pressed=None;return false}
            WM_MOUSEHOVER if self.band.armed && self.band.pressed.is_none()
                && WindowFromPoint(cursor())==m.hwnd && !Self::mouse_down_now()
                && !self.motion.panel.moving()=>{
                self.band.armed=false;
                self.cancel_exit();
                self.scope_list(None);
                self.page=Page::Tasks;
                self.pinned=false;
                self.expanded=true;
                self.refresh();
                self.track_pointer();
            }
            WM_LBUTTONDOWN=>{self.band.pressed=hit();SetCapture(m.hwnd);}
            WM_LBUTTONUP=>{
                let pressed=self.band.pressed.take();
                if GetCapture()==m.hwnd {
                    ReleaseCapture();
                    if WindowFromPoint(cursor())==m.hwnd {
                        if let Some(cmd)=pressed.filter(|c|Some(c)==hit().as_ref()){self.act(cmd);}
                    }
                }
            }
            WM_RBUTTONUP=>self.popup(false),
            _=>return false,
        }
        true
    }
}
// Exercise the real Win32 child lifecycle without touching the runner's taskbar.
pub(super) unsafe fn smoke(owner:HWND)->bool {
    if fit(6,1400,96,&mut [(600,950),(0,160)])!=Some((160,WIDTH))
        || fit(6,1100,96,&mut [(0,900)])!=Some((900,COMPACT))
        || fit(6,1100,96,&mut [(0,980)]).is_some() {return false}
    for dpi in [96, 120, 144, 192] {
        let idle = content_width(dpi, "AgentHub", -14, 80, WIDTH);
        let short = content_width(dpi, "Codex", 14, 84, WIDTH);
        let long = content_width(dpi, "正在整理测试数据并检查所有桌面会话的更新状态", 14, 104, WIDTH);
        if !(MIN_WIDTH..WIDTH).contains(&idle) || !(MIN_WIDTH..WIDTH).contains(&short)
            || long != WIDTH || content_width(dpi, "测试状态栏自动缩短", 14, 104, COMPACT) > COMPACT {
            return false;
        }
    }
    let mut band=Band{active:true,..Default::default()};
    let mut at=POINT{x:8,y:2};
    ClientToScreen(owner,&mut at);
    if !band.install(Slot{parent:owner as usize,x:at.x,y:at.y,dpi:96,width:WIDTH}) {return false}
    let child=band.child as HWND;
    let r=bounds(child);
    let ok=band.valid() && r.right-r.left==WIDTH && r.bottom-r.top==44
        && GetWindowLongPtrW(child,GWL_STYLE) as u32 & WS_CHILD != 0;
    band.stop(owner);
    ok && IsWindow(child)==0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_motion_updates_only_the_displayed_task() {
        let mut snapshot = json!({
            "sessions": [{"id":"live", "agent":"Codex", "status":"running", "liveHook":true}],
            "pet": {"id":"live", "state":"running"}
        });
        let start = Instant::now();
        let next = start + Duration::from_millis(550);
        let dust = attention::StardustField::default();
        let mut slots = attention::StateDebouncer::default();
        slots.observe("Codex", attention::AgentState::Running, start);
        for dpi in [96, 120, 144, 192] {
            let strip = Area(0, 0, COMPACT, 44);
            let mut f = Frame::with_size(dpi, COMPACT, 44, strip, None);
            assert!(capsule_motion(&mut f, &snapshot, &slots, &dust, start));
            assert!(f.smoke_running_icon("Codex", true));
            let r = f.tick_slots(&slots, &dust, next).unwrap();
            assert!(f.smoke_running_icon("Codex", true));
            assert_eq!((r.left, r.top, r.right, r.bottom), (0, 0, px(dpi, COMPACT), px(dpi, 44)));
        }
        let mut f = Frame::default();
        slots.observe("Codex", attention::AgentState::Pending, next);
        assert!(!capsule_motion(&mut f, &snapshot, &slots, &dust, next));
        slots.observe("Codex", attention::AgentState::Running, next);
        snapshot["notifications"] = json!({"island": false});
        assert!(!capsule_motion(&mut f, &snapshot, &slots, &dust, next));
        assert!(f.tick_slots(&slots, &dust, next).is_none());
    }
    #[test]
    fn avoids_buttons_and_handles_small_gaps() {
        assert_eq!(fit(6,1400,96,&mut [(600,950),(0,160)]),Some((160,WIDTH)));
        assert_eq!(fit(6,1300,96,&mut [(0,900),(850,1010)]),Some((1010,WIDTH)));
        assert_eq!(fit(6,1100,96,&mut [(0,900)]),Some((900,COMPACT)));
        assert_eq!(fit(6,1100,96,&mut [(0,940)]),Some((940,MIN_WIDTH)));
        assert_eq!(fit(6,1100,144,&mut [(0,900)]),None);
        assert_eq!(fit(-1600,-150,144,&mut [(-1600,-1270),(-950,-150)]),Some((-1270,COMPACT)));
    }

    #[test]
    fn drag_bounds_follow_the_grip_even_on_a_negative_monitor() {
        for d in [96, 120, 144, 192] {
            let work = RECT { left: -px(d, 1440), top: 0, right: 0, bottom: px(d, 900) };
            let cursor = POINT { x: work.left + px(d, 80), y: px(d, 120) };
            for grip in [Area(776, 92, 64, 329), Area(267, 562, 339, 62), Area(0, 260, 64, 64)] {
                let grip = grip.scaled(d);
                let center = (grip.left + grip.right) / 2;
                let desired = POINT { x: cursor.x - center, y: cursor.y - grip.top };
                let origin = drag_origin(desired, grip, work, px(d, 8));
                assert_eq!((origin.x + center, origin.y + grip.top), (cursor.x, cursor.y));
            }
            let width = px(d, 339);
            let height = px(d, 62);
            for grab in [0, 164, 329] {
                let anchor = horizontal_drop(cursor, px(d, grab), px(d, 329), width, height);
                assert_eq!(anchor.y + height / 2, cursor.y);
                let offset = cursor.x - (anchor.x - width / 2);
                assert!((0..=width).contains(&offset));
                assert!((offset - px(d, grab) * width / px(d, 329)).abs() <= 1);
            }
        }
    }

    #[test]
    fn free_anchor_clamps_strictly_inside_safe_screen_margins() {
        let wa = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        let tl = clamp_free_anchor(POINT { x: -200, y: -50 }, wa, 16);
        assert_eq!((tl.x, tl.y), (16, 16));
        let br = clamp_free_anchor(POINT { x: 2500, y: 1200 }, wa, 16);
        assert_eq!((br.x, br.y), (1904, 1024));
        let mid = clamp_free_anchor(POINT { x: 960, y: 520 }, wa, 16);
        assert_eq!((mid.x, mid.y), (960, 520));
    }
}
