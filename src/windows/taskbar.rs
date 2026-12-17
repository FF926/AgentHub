// Explorer owns only the compact child. Editors, cards and the tray owner stay
// in AgentHub, so Explorer can clip or recreate its band without losing drafts.
use super::*;
use std::sync::mpsc::{self, Receiver};
pub(super) const READY: u32 = WM_APP + 151;
pub(super) const POLL: usize = 0x7145;
pub(super) const WIDTH: i32 = 276;
thread_local! { static BAR: RefCell<Frame> = RefCell::new(Frame::default()); }

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Slot { parent: usize, pub x:i32, pub y:i32, pub dpi:i32 }

fn gap(left:i32, right:i32, width:i32, spans:&mut [(i32,i32)]) -> Option<i32> {
    spans.sort_unstable();
    let mut start = left;
    for &(a,b) in spans.iter() {
        if a.min(right)-start >= width { return Some(start); }
        start = start.max(b);
    }
    (right-start >= width).then_some(start)
}

#[cfg(all(target_env="msvc",target_arch="x86_64"))]
extern "C" { fn agenthub_ranges(bar: HWND, output: *mut RECT, capacity: i32) -> i32; }

#[cfg(all(target_env="msvc",target_arch="x86_64"))]
unsafe fn probe() -> Option<Slot> {
    let bar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
    if bar.is_null() || IsWindowVisible(bar)==0 {return None}
    let r = bounds(bar);
    let d = GetDpiForWindow(bar) as i32;
    let h = r.bottom-r.top;
    let mut mi = MONITORINFO{cbSize:size_of::<MONITORINFO>() as u32,..Default::default()};
    if GetMonitorInfoW(MonitorFromWindow(bar,MONITOR_DEFAULTTONEAREST),&mut mi)==0
        || (mi.rcMonitor.bottom-r.bottom).abs()>2 || h<30 || h>px(d,100) || d<72 {return None}
    let dpi = d.min((h-2)*96/44);
    let mut rects = [RECT::default();512];
    let n = agenthub_ranges(bar,rects.as_mut_ptr(),512);
    if n<=0 || bounds(bar).top!=r.top {return None}
    let pad = px(d,6);
    let mut spans: Vec<_> = rects[..n as usize].iter()
        .filter(|a|a.bottom>r.top && a.top<r.bottom)
        .map(|a|(a.left-pad,a.right+pad)).collect();
    if spans.is_empty() { return None }
    let tray = FindWindowExW(bar,null_mut(),wide("TrayNotifyWnd").as_ptr(),null());
    let end = if tray.is_null() {r.right-px(d,224)} else {bounds(tray).left-pad};
    let x = gap(r.left+pad,end,px(dpi,WIDTH),&mut spans)?;
    Some(Slot{parent:bar as usize,x,y:r.top+(h-px(dpi,44))/2,dpi})
}
#[cfg(not(all(target_env="msvc",target_arch="x86_64")))]
unsafe fn probe() -> Option<Slot> {None}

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
    rx: Option<Receiver<Option<Slot>>>,
    active: bool,
    pressed: Option<Cmd>,
    armed: bool,
}
impl Band {
    pub unsafe fn stop(&mut self,owner:HWND) {
        if !self.active {return}
        KillTimer(owner,POLL);
        if self.valid() {DestroyWindow(self.child as HWND);}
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
            } else {None};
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
            at.x,at.y,px(slot.dpi,WIDTH),px(slot.dpi,44),bar,null_mut(),instance,null());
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
        let Some(Ok(next))=self.band.rx.as_ref().map(|r|r.try_recv()) else {return};
        self.band.rx=None;
        if next==self.band.slot && (next.is_none() || self.band.valid()) {return}
        if self.band.valid(){DestroyWindow(self.band.child as HWND);}
        self.band.child=0;
        self.band.slot=None;
        self.band.pressed=None;
        if let Some(s)=next {self.band.install(s);}
        self.refresh();
    }
    pub(super) unsafe fn sync_band(&mut self) {
        if self.hidden || self.dock!=Dock::Taskbar || self.prefs.smoke {
            self.band.stop(self.hwnd);return
        }
        if !self.band.active {
            self.band.active=true;
            SetTimer(self.hwnd,POLL,2500,None);
            self.band.request(self.hwnd);
        }
    }
    pub(super) unsafe fn show_band(&mut self)->bool {
        if !self.band.valid() {return false}
        let child=self.band.child as HWND;
        if self.expanded {ShowWindow(child,SW_HIDE);return false}
        let mut frame=self.layout(self.dpi);
        frame.cue=VIEW.with(|v|v.borrow().cue);
        frame.region(child,1.);
        BAR.with(|v|{v.replace(frame);});
        SetLayeredWindowAttributes(child,0,self.alpha,LWA_ALPHA);
        if IsWindowVisible(child)==0 {
            self.band.armed=WindowFromPoint(cursor())!=self.hwnd;
        }
        SetWindowPos(child,HWND_TOP,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_SHOWWINDOW);
        invalidate(child);
        true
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
        match m.message {
            WM_MOUSEMOVE=>{
                let mut track=TRACKMOUSEEVENT{cbSize:size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags:TME_LEAVE|TME_HOVER,hwndTrack:m.hwnd,
                    dwHoverTime:[70,220,450,800][self.option("enter").min(3)]};
                TrackMouseEvent(&mut track);
            }
            WM_MOUSELEAVE=>self.band.armed=true,
            WM_MOUSEHOVER if self.band.armed && self.band.pressed.is_none()
                && WindowFromPoint(cursor())==m.hwnd && !self.expanded=>{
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
                    if let Some(cmd)=pressed.filter(|c|Some(c)==hit().as_ref()){self.act(cmd);}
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
    if gap(6,1400,276,&mut [(600,950),(0,160)])!=Some(160)
        || gap(6,1100,276,&mut [(0,900)]).is_some() {return false}
    let mut band=Band{active:true,..Default::default()};
    let mut at=POINT{x:8,y:2};
    ClientToScreen(owner,&mut at);
    if !band.install(Slot{parent:owner as usize,x:at.x,y:at.y,dpi:96}) {return false}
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
    fn avoids_buttons_and_handles_small_gaps() {
        assert_eq!(gap(6,1400,276,&mut [(600,950),(0,160)]),Some(160));
        assert_eq!(gap(6,1300,276,&mut [(0,900),(850,1010)]),Some(1010));
        assert_eq!(gap(6,1100,276,&mut [(0,900)]),None);
    }
}
