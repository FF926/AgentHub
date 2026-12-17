use super::*;

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const i32, size: u32) -> i32;
}
thread_local! {
    static CONTENT: RefCell<Frame> = RefCell::new(Frame::default());
}
pub(super) struct Preferences {
    pub hwnd: HWND,
    pub tab: usize,
    pub values: [u8;4],
    pub smoke: bool,
    dpi: i32,
    pressed: Option<Cmd>,
}

pub(super) const THEMES: [&str;3] = ["湖光", "瓷白", "暮色"];
const IDS: [&str;3] = ["lake", "porcelain", "twilight"];

fn selected(value: Option<&str>) -> usize {
    IDS.iter().position(|&id| Some(id) == value.map(str::trim)).unwrap_or(2)
}

fn theme_path() -> Option<std::path::PathBuf> {
    Some(path()?.with_file_name("theme-v1"))
}

fn path() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("AgentHub").join("appearance-v1"))
}
unsafe extern "system" fn settings_proc(hwnd: HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT {
    match msg {
        WM_PAINT => { CONTENT.with(|f|f.borrow().paint(hwnd,false)); 0 }
        WM_CLOSE => { ShowWindow(hwnd,SW_HIDE); 0 }
        WM_ERASEBKGND => 1,
        _=>DefWindowProcW(hwnd,msg,w,l)
    }
}
impl Preferences {
    pub fn new(smoke:bool)->Self {
        let mut values=[4,4,4,1];
        if !smoke {
            if let Some(v)=path().and_then(|p| std::fs::read(p).ok()).filter(|v|v.len()==4 && v.iter().all(|n|*n<=4)) {
                values.copy_from_slice(&v);
            }
        }
        // Keep the previous four opacity/motion choices unchanged on upgrade.
        let saved = if smoke { None } else {
            theme_path().and_then(|p| std::fs::read_to_string(p).ok())
        };
        draw::set_theme(selected(saved.as_deref()));
        Self{hwnd:null_mut(),tab:0,values,smoke,dpi:96,pressed:None}
    }
}
impl App {
    pub(super) unsafe fn choose_theme(&mut self, index:usize) {
        let Some(id) = IDS.get(index) else {return};
        if !self.prefs.smoke {
            let write = theme_path().ok_or_else(||std::io::Error::other("无本地配置目录"))
                .and_then(|p| {
                    std::fs::create_dir_all(p.parent().unwrap())?;
                    std::fs::write(p, id.as_bytes())
                });
            if let Err(e) = write { self.error=format!("无法保存主题 · {e}"); }
        }
        draw::set_theme(index);
        if !self.prefs.hwnd.is_null() {
            let dark = i32::from(index != 1);
            DwmSetWindowAttribute(self.prefs.hwnd, 20, &dark, size_of::<i32>() as u32);
        }
        // Only repaint. Never navigate, resubmit a draft, or reload history.
        self.refresh();
        for hwnd in [self.input, self.detail, self.chat.hwnd] { invalidate(hwnd); }
    }
    pub(super) unsafe fn show_settings(&mut self) {
        self.fold();
        self.refresh();
        if self.prefs.hwnd.is_null() {
            let class=wide("AgentHub.Preferences");
            let instance=GetModuleHandleW(null());
            RegisterClassW(&WNDCLASSW{lpfnWndProc:Some(settings_proc),hInstance:instance,lpszClassName:class.as_ptr(),hCursor:LoadCursorW(null_mut(),IDC_ARROW),..Default::default()});
            let r=work(cursor());
            let d=(GetDpiForWindow(self.hwnd) as i32).max(96).min((r.right-r.left)*96/700).min((r.bottom-r.top)*96/650).max(48);
            self.prefs.dpi=d;
            let style=WS_OVERLAPPED|WS_CAPTION|WS_SYSMENU|WS_MINIMIZEBOX;
            let mut b=RECT{left:0,top:0,right:px(d,664),bottom:px(d,562)};
            AdjustWindowRectExForDpi(&mut b,style,0,0,d as u32);
            let (w,h)=(b.right-b.left,b.bottom-b.top);
            self.prefs.hwnd=CreateWindowExW(0,class.as_ptr(),wide("AgentHub 设置").as_ptr(),style,
                (r.left+r.right-w)/2,(r.top+r.bottom-h)/2,w,h,null_mut(),null_mut(),instance,null());
        }
        let hwnd=self.prefs.hwnd;
        if hwnd.is_null(){self.page(Page::Settings);self.refresh();return}
        let enabled = i32::from(draw::theme()!=1);
        // Immersive dark caption, with the system default on older builds.
        DwmSetWindowAttribute(hwnd, 20, &enabled, size_of::<i32>() as u32);
        ShowWindow(hwnd,SW_RESTORE);
        self.paint_settings();
        SetForegroundWindow(hwnd);
    }
    pub(super) unsafe fn paint_settings(&self) {
        let hwnd=self.prefs.hwnd;
        if hwnd.is_null() || IsWindowVisible(hwnd)==0{return}
        let mut next=self.preferences_frame(self.prefs.dpi);
        CONTENT.with(|v| {
            let mut old=v.borrow_mut();
            next.inherit_hover(&old,0,0);
            next.focus=old.focus.filter(|&i| old.hits.get(i)==next.hits.get(i));
            *old=next;
        });
        invalidate(hwnd);
    }
    pub(super) unsafe fn preferences_message(&mut self,m:&MSG)->bool {
        if m.message==WM_KEYDOWN && m.wParam==VK_ESCAPE as usize {ShowWindow(m.hwnd,SW_HIDE);return true}
        let hit=CONTENT.with(|v|{
            let mut f=v.borrow_mut();
            let x=m.lParam as i16 as i32;
            let y=(m.lParam>>16) as i16 as i32;
            match m.message {
                WM_MOUSEMOVE | WM_MOUSELEAVE => {
                    let next=if m.message==WM_MOUSEMOVE {
                        let mut track=TRACKMOUSEEVENT{cbSize:size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags:TME_LEAVE,hwndTrack:m.hwnd,dwHoverTime:0};
                        TrackMouseEvent(&mut track);
                        f.at(x,y)
                    } else {None};
                    f.set_hover(m.hwnd,next);
                    None
                }
                WM_KEYDOWN if m.wParam==VK_TAB as usize && !f.hits.is_empty() => {
                    let count=f.hits.len();
                    let prev=GetKeyState(VK_SHIFT as i32)<0;
                    f.focus=Some(if prev { (f.focus.unwrap_or(0)+count-1)%count }
                        else { f.focus.map_or(0,|i|(i+1)%count) });
                    invalidate(m.hwnd);
                    None
                }
                WM_KEYDOWN if matches!(m.wParam as u16, VK_RETURN | VK_SPACE)
                    && m.lParam & (1<<30)==0 => f.focus.and_then(|i|f.hits.get(i).map(|v|v.1.clone())),
                WM_LBUTTONDOWN | WM_LBUTTONUP => {
                    f.focus=None;
                    f.at(x,y).map(|i|f.hits[i].1.clone())
                }
                _=>None,
            }
        });
        if m.message==WM_LBUTTONDOWN { self.prefs.pressed=hit;return true }
        if m.message==WM_LBUTTONUP && self.prefs.pressed.take()!=hit{return true}
        let Some(c)=hit else{return false};
        match c {
            Cmd::Preference("section",i)=>self.prefs.tab=i,
            Cmd::Preference("appearance-local",i)=>{
                self.prefs.values[i/5]=(i%5) as u8;
                if !self.prefs.smoke {
                    if let Some(p)=path(){
                        if let Err(e)=std::fs::create_dir_all(p.parent().unwrap()).and_then(|_|std::fs::write(p,self.prefs.values)){
                            self.error=e.to_string();
                        }
                    }
                }
                self.refresh();
            }
            Cmd::Appearance=>self.prefs.tab=4,
            Cmd::Notifications=>self.prefs.tab=3,
            Cmd::Display=>self.prefs.tab=1,
            Cmd::Connections=>self.prefs.tab=5,
            Cmd::Hide=>{
                ShowWindow(m.hwnd,SW_HIDE);
                self.act(Cmd::Hide);
            }
            other=>self.act(other),
        }
        self.paint_settings();
        true
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;
    #[test]
    fn existing_opacity_settings_do_not_determine_the_theme() {
        for (i,id) in IDS.iter().enumerate() {
            assert_eq!(selected(Some(id)),i);
        }
        for invalid in [None, Some(""), Some("material"), Some("5")] {
            assert_eq!(selected(invalid),2);
        }
    }
}
