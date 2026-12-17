use super::*;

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
        Self{hwnd:null_mut(),tab:0,values,smoke,dpi:96,pressed:None}
    }
}
impl App {
    pub(super) unsafe fn show_settings(&mut self) {
        self.fold();
        self.refresh();
        if self.prefs.hwnd.is_null() {
            let class=wide("AgentHub.Preferences");
            let instance=GetModuleHandleW(null());
            RegisterClassW(&WNDCLASSW{lpfnWndProc:Some(settings_proc),hInstance:instance,lpszClassName:class.as_ptr(),hCursor:LoadCursorW(null_mut(),IDC_ARROW),..Default::default()});
            let r=work(cursor());
            let d=self.dpi.min((r.right-r.left)*96/700).min((r.bottom-r.top)*96/650).max(48);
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
        ShowWindow(hwnd,SW_RESTORE);
        self.paint_settings();
        SetForegroundWindow(hwnd);
    }
    pub(super) unsafe fn paint_settings(&self) {
        let hwnd=self.prefs.hwnd;
        if hwnd.is_null() || IsWindowVisible(hwnd)==0{return}
        let f=self.preferences_frame(self.prefs.dpi);
        CONTENT.with(|v| *v.borrow_mut()=f);
        invalidate(hwnd);
    }
    pub(super) unsafe fn preferences_message(&mut self,m:&MSG)->bool {
        if m.message==WM_KEYDOWN && m.wParam==VK_ESCAPE as usize {ShowWindow(m.hwnd,SW_HIDE);return true}
        if !matches!(m.message,WM_LBUTTONDOWN|WM_LBUTTONUP){return false}
        let hit=CONTENT.with(|v|{
            let f=v.borrow();
            f.at(m.lParam as i16 as i32,(m.lParam>>16) as i16 as i32).map(|i| f.hits[i].1.clone())
        });
        if m.message==WM_LBUTTONDOWN { self.prefs.pressed=hit;return true }
        if self.prefs.pressed.take()!=hit{return true}
        let Some(c)=hit else{return true};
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
            Cmd::Appearance=>self.prefs.tab=3,
            Cmd::Notifications=>self.prefs.tab=2,
            Cmd::Display=>self.prefs.tab=1,
            Cmd::Connections=>self.prefs.tab=5,
            other=>self.act(other),
        }
        self.paint_settings();
        true
    }
}
