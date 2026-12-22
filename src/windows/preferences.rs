use super::*;

#[link(name = "dwmapi")]
extern "system" {
    pub(super) fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const i32, size: u32) -> i32;
}
thread_local! {
    static SCALE: Cell<i32> = const { Cell::new(96) };
    pub(super) static CONTENT: RefCell<Frame> = RefCell::new(Frame::default());
    static GLASS: Cell<u8> = const { Cell::new(50) };
}
pub(super) fn glass_strength() -> u8 { GLASS.get() }
pub(super) fn preview_glass(value: u8) { GLASS.set(value.min(100)); }
pub(super) struct Preferences {
    pub hwnd: HWND,
    pub tab: usize,
    pub values: [u8;12],
    pub drag: Option<sliders::Drag>,
    pub color_editor: Option<usize>,
    pub smoke: bool,
    pressed: Option<Cmd>,
}

pub(super) const THEMES: [&str;4] = ["湖光", "瓷白", "暮色", "黑曜"];
const IDS: [&str;4] = ["lake", "porcelain", "twilight", "obsidian"];

fn selected(value: Option<&str>) -> usize {
    IDS.iter().position(|&id| Some(id) == value.map(str::trim)).unwrap_or(3)
}

fn theme_path() -> Option<std::path::PathBuf> {
    Some(path()?.with_file_name("theme-v1"))
}

fn path() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("AgentHub").join("appearance-v1"))
}
pub(super) const WIDTH: i32 = 664;
pub(super) const HEIGHT: i32 = 562;
pub(super) const MINIMIZE: Area = Area(570, 12, 38, 36);
pub(super) const CLOSE: Area = Area(610, 12, 38, 36);
pub(super) const RESET_SLIDERS: Area = Area(464, 14, 92, 32);

fn scale(dpi: i32, screen: RECT) -> i32 {
    dpi.clamp(72, 480)
        .min((screen.right - screen.left) * 96 / (WIDTH + 32))
        .min((screen.bottom - screen.top) * 96 / (HEIGHT + 32))
        .max(48)
}

fn caption(dpi: i32, p: POINT) -> bool {
    let inside = |a: Area| {
        let r = a.scaled(dpi);
        (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
    };
    inside(Area(0, 0, WIDTH, 56)) && !inside(MINIMIZE) && !inside(CLOSE) && !inside(RESET_SLIDERS)
}

unsafe fn pet_timer(hwnd: HWND) {
    let interval=if gallery::active(){gallery::interval()}else{studio::needs_timer().then_some(100)};
    if let Some(ms)=interval.filter(|_|IsWindowVisible(hwnd)!=0 && IsIconic(hwnd)==0){
        SetTimer(hwnd, gallery::TIMER, ms, None);
    } else {
        KillTimer(hwnd, gallery::TIMER);
    }
}

unsafe fn close_pets(hwnd: HWND) {
    KillTimer(hwnd, gallery::TIMER);
    gallery::close();
    gallery::search::close();
    studio::close();
}

unsafe extern "system" fn settings_proc(hwnd: HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT {
    match msg {
        WM_COMMAND if (w >> 16)==0x0300 && gallery::search::owns(l as HWND)=>{
            PostMessageW(hwnd,gallery::search::EDIT_CHANGED,0,0);
            0
        }
        WM_CTLCOLOREDIT if gallery::search::owns(l as HWND)=>gallery::search::brush(w as HDC),
        WM_CAPTURECHANGED => {gallery::pointer(msg,0,0);PostMessageW(hwnd,sliders::LOST_CAPTURE,0,0);0}
        WM_DESTROY=>{glass::settings_material(hwnd,false,255);close_pets(hwnd);0}
        // The caption and its two controls live in the same client surface
        // as the sidebar. Windows still owns the drag loop and Alt+F4.
        WM_NCHITTEST => {
            let mut p = POINT { x: l as i16 as i32, y: (l >> 16) as i16 as i32 };
            ScreenToClient(hwnd, &mut p);
            if caption(SCALE.get(), p) { HTCAPTION as LRESULT } else { HTCLIENT as LRESULT }
        }
        WM_DPICHANGED if l != 0 => {
            let r = &*(l as *const RECT);
            let screen = work(POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 });
            let d = scale((w & 0xffff) as i32, screen);
            let (width, height) = (px(d, WIDTH), px(d, HEIGHT));
            SCALE.set(d);
            gallery::search::sync(hwnd,d);
            CONTENT.with(|v| v.borrow_mut().dpi = d);
            SetWindowPos(hwnd, null_mut(), r.left.min(screen.right - width).max(screen.left),
                r.top.min(screen.bottom - height).max(screen.top), width, height,
                SWP_NOZORDER | SWP_NOACTIVATE);
            invalidate(hwnd);
            0
        }
        WM_PAINT => { CONTENT.with(|f|f.borrow().paint(hwnd,false)); 0 }
        WM_CLOSE => { close_pets(hwnd); ShowWindow(hwnd,SW_HIDE); 0 }
        WM_SIZE => { pet_timer(hwnd); DefWindowProcW(hwnd,msg,w,l) }
        WM_ERASEBKGND => 1,
        _=>DefWindowProcW(hwnd,msg,w,l)
    }
}
impl Preferences {
    pub fn new(smoke:bool)->Self {
        draw::lake::init(smoke);
        if !smoke {draw::restore_sheet();}
        let values=if smoke {sliders::DEFAULTS} else {
            path().and_then(|p| {
                std::fs::read(p.with_file_name("appearance-v2")).ok()
                    .and_then(|bytes| sliders::decode(&bytes))
                    .or_else(||std::fs::read(p).ok().and_then(|bytes| sliders::decode(&bytes)))
            }).unwrap_or(sliders::DEFAULTS)
        };
        GLASS.set(values[5]);
        let saved = if smoke { None } else {
            theme_path().and_then(|p| std::fs::read_to_string(p).ok())
        };
        draw::set_theme(selected(saved.as_deref()));
        load_palette(smoke);
        Self{hwnd:null_mut(),tab:0,values,smoke,pressed:None,drag:None,color_editor:None}
    }
    pub(super) fn save_values(&self) -> std::io::Result<()> {
        GLASS.set(self.values[5]);
        if self.smoke {return Ok(())}
        let p=path().ok_or_else(||std::io::Error::other("无本地配置目录"))?.with_file_name("appearance-v2");
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(p,self.values)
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
        load_palette(self.prefs.smoke);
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
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(settings_proc),
                hInstance: instance,
                hIcon: self.icon,
                lpszClassName: class.as_ptr(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                ..Default::default()
            });
            let r=work(cursor());
            let d = scale(GetDpiForWindow(self.hwnd) as i32, r);
            SCALE.set(d);
            let style = WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
            let (w, h) = (px(d, WIDTH), px(d, HEIGHT));
            self.prefs.hwnd=CreateWindowExW(WS_EX_APPWINDOW,class.as_ptr(),wide("AgentHub 设置").as_ptr(),style,
                (r.left+r.right-w)/2,(r.top+r.bottom-h)/2,w,h,null_mut(),null_mut(),instance,null());
            // The tray and the current HUD may be on monitors of different scale.
            let hwnd = self.prefs.hwnd;
            if !hwnd.is_null() {
                let local = scale(GetDpiForWindow(hwnd) as i32, r);
                if local != d {
                    SCALE.set(local);
                    let (width, height) = (px(local, WIDTH), px(local, HEIGHT));
                    SetWindowPos(hwnd, null_mut(), (r.left + r.right - width) / 2,
                        (r.top + r.bottom - height) / 2, width, height,
                        SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
        }
        let hwnd=self.prefs.hwnd;
        if hwnd.is_null(){self.page(Page::Settings);self.refresh();return}
        let enabled = i32::from(draw::theme()!=1);
        // Request native corner clipping when supported. There is no second
        // system title or disabled maximize button above the custom header.
        let round = 2i32;
        DwmSetWindowAttribute(hwnd, 33, &round, size_of::<i32>() as u32);
        DwmSetWindowAttribute(hwnd, 20, &enabled, size_of::<i32>() as u32);
        ShowWindow(hwnd,SW_RESTORE);
        if self.prefs.tab == 4 && !self.prefs.smoke {
            gallery::close();
            studio::open();
            pet_timer(hwnd);
        }
        self.paint_settings();
        SetForegroundWindow(hwnd);
    }
    pub(super) unsafe fn paint_settings(&self) {
        let hwnd=self.prefs.hwnd;
        if hwnd.is_null() || IsWindowVisible(hwnd)==0{return}
        glass::settings_material(
            hwnd, !self.prefs.smoke && draw::theme() == 3 && glass_strength() > 0,
            Slider::Panel.alpha(self),
        );
        gallery::search::sync(hwnd,SCALE.get());
        let mut next=self.preferences_frame(SCALE.get());
        CONTENT.with(|v| {
            let mut old=v.borrow_mut();
            next.inherit_hover(&old,0,0);
            next.focus=old.focus.filter(|&i| old.hits.get(i)==next.hits.get(i));
            *old=next;
        });
        invalidate(hwnd);
    }
    pub(super) unsafe fn gallery_edit_message(&mut self,m:&MSG)->bool {
        if m.message==WM_KEYDOWN && m.wParam==VK_A as usize && GetKeyState(VK_CONTROL as i32)<0 {
            SendMessageW(m.hwnd,EM_SETSEL,0,-1);return true
        }
        if m.message==WM_MOUSEWHEEL || (m.message==WM_KEYDOWN &&
            matches!(m.wParam as u16,VK_TAB|VK_ESCAPE|VK_PRIOR|VK_NEXT|VK_UP|VK_DOWN)) {
            let mut routed=*m;
            routed.hwnd=self.prefs.hwnd;
            if m.wParam==VK_TAB as usize {SetFocus(routed.hwnd);}
            self.preferences_message(&routed);
            return true
        }
        false
    }
    pub(super) unsafe fn preferences_message(&mut self,m:&MSG)->bool {
        if (matches!(self.prefs.tab,1|2) || self.prefs.drag.is_some()) && self.slider_message(m,true) {return true}
        if m.message==WM_TIMER && m.wParam==gallery::TIMER {
            if self.prefs.tab!=4 || IsWindowVisible(m.hwnd)==0 || IsIconic(m.hwnd)!=0 {
                KillTimer(m.hwnd,gallery::TIMER);
            } else {
                if gallery::active() {
                    let update=gallery::tick(self.mode()==kinetics::Mode::Auto);
                    if let Some(reason)=update.error{self.error=reason.into();}
                    if update.installed{studio::open();self.pet_frame=None;self.refresh();}
                    else if update.dirty{self.paint_settings();}
                } else {studio::tick();self.paint_settings();}
                pet_timer(m.hwnd);
            }
            return true
        }
        if gallery::active() {
            let mut handled=true;
            match m.message{
                gallery::search::EDIT_CHANGED=>gallery::search::filter(),
                WM_MOUSEWHEEL=>{
                    let smooth = self.prefs.values[7]!=0 && self.mode()==kinetics::Mode::Auto;
                    gallery::wheel((m.wParam>>16) as i16,smooth);
                }
                WM_KEYDOWN if m.wParam==VK_ESCAPE as usize=>gallery::back(),
                WM_KEYDOWN if gallery::keyboard(m.wParam as u16)=>{},
                WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP=>{
                    let coord=|v:isize| (v as i16 as i32)*96/SCALE.get();
                    handled=gallery::pointer(m.message,coord(m.lParam),coord(m.lParam>>16));
                    if handled && m.message==WM_LBUTTONDOWN {self.prefs.pressed=None;SetCapture(m.hwnd);}
                    if handled && m.message==WM_LBUTTONUP && GetCapture()==m.hwnd {ReleaseCapture();}
                }
                _=>handled=false,
            }
            if handled {
                self.paint_settings();
                pet_timer(m.hwnd);
                return true
            }
        }
        if self.prefs.tab==4 && !gallery::active() && m.message==WM_CHAR && studio::input(m.wParam as u32) {
            self.paint_settings();return true
        }
        if m.message==WM_KEYDOWN && m.wParam==VK_ESCAPE as usize {
            if self.prefs.color_editor.take().is_some() { self.paint_settings(); return true; }
            close_pets(m.hwnd);ShowWindow(m.hwnd,SW_HIDE);return true
        }
        let mut changed_preview = false;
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
                    if self.prefs.tab == 4 && !gallery::active() {
                        changed_preview = studio::hover(next.map(|i| &f.hits[i].1), self.mode()==kinetics::Mode::Auto);
                    }
                    None
                }
                WM_KEYDOWN if m.wParam==VK_TAB as usize && !f.hits.is_empty() => {
                    let count=f.hits.len();
                    let prev=GetKeyState(VK_SHIFT as i32)<0;
                    f.focus=Some(if prev { (f.focus.unwrap_or(0)+count-1)%count }
                        else { f.focus.map_or(0,|i|(i+1)%count) });
                    if self.prefs.tab == 4 && !gallery::active() {
                        changed_preview = studio::hover(f.focus.map(|i| &f.hits[i].1), self.mode()==kinetics::Mode::Auto);
                    }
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
        if changed_preview {
            pet_timer(m.hwnd);
            self.paint_settings();
        }
        if m.message == WM_LBUTTONDOWN {
            self.prefs.pressed = hit;
            if self.prefs.pressed.is_some() { SetCapture(m.hwnd); }
            return true;
        }
        if m.message == WM_LBUTTONUP {
            let pressed = self.prefs.pressed.take();
            if GetCapture() != m.hwnd { return true; }
            ReleaseCapture();
            if pressed != hit { return true; }
        }
        let Some(c)=hit else{return false};
        match c {
            Cmd::Preference("minimize", _) => { ShowWindow(m.hwnd, SW_MINIMIZE); return true; }
            Cmd::Preference("close", _) => { close_pets(m.hwnd); ShowWindow(m.hwnd, SW_HIDE); return true; }
            Cmd::Preference("section",i)=>{
                close_pets(m.hwnd);
                self.prefs.tab=i;
                self.prefs.color_editor=None;
                if i==4 && !self.prefs.smoke {studio::open();}
            }
            Cmd::Preference("gallery",i)=>{
                self.error.clear();
                gallery::command(i);
                if i==4{gallery::search::clear();}
            }
            Cmd::Preference("studio",i)=>{
                self.error.clear();
                if i == studio::CHOOSE_FILE {
                    self.pick_pet_sheet(true);
                } else if matches!(i, studio::IMPORT_PACK | studio::EXPORT_CODEX) {
                    self.pick_pet_pack(i == studio::IMPORT_PACK);
                } else {
                    match studio::command(i) {
                        Ok(true)=>{self.pet_frame=None;self.refresh();}
                        Err(reason)=>self.error=reason.into(),
                        _=>{}
                    }
                }
            }
            Cmd::Preference("palette",i @ 0..=2)=>self.prefs.color_editor=Some(i),
            Cmd::Preference("picker",i)=>self.edit_palette(i),
            Cmd::Preference("color-done",_)=>self.prefs.color_editor=None,
            Cmd::Preference("reset-sliders",_)=>self.reset_sliders(),
            Cmd::Preference("appearance-local",i)=>{
                self.prefs.values[i/5]=(i%5) as u8;
                if let Err(e)=self.prefs.save_values(){self.error=e.to_string();}
                self.refresh();
            }
            Cmd::Appearance=>{ self.prefs.tab=4; if !self.prefs.smoke {studio::open();} },
            Cmd::Notifications=>self.prefs.tab=3,
            Cmd::Display=>self.prefs.tab=1,
            Cmd::Connections=>self.prefs.tab=5,
            Cmd::Hide=>{
                ShowWindow(m.hwnd,SW_HIDE);
                self.act(Cmd::Hide);
            }
            other=>self.act(other),
        }
        if self.prefs.tab == 4 { pet_timer(m.hwnd); }
        else { close_pets(m.hwnd); }
        self.paint_settings();
        true
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;
    #[test]
    fn the_title_drags_except_for_its_controls_at_each_scale() {
        for dpi in [72, 96, 120, 144, 192, 240] {
            let point = |x, y| POINT { x: px(dpi, x), y: px(dpi, y) };
            assert!(caption(dpi, point(64, 30)));
            assert!(caption(dpi, point(420, 20)));
            assert!(!caption(dpi, point(90, 62)));
            for button in [MINIMIZE, CLOSE, RESET_SLIDERS] {
                assert!(!caption(dpi, point(button.0 + 10, button.1 + 10)));
            }
        }
    }

    #[test]
    fn existing_opacity_settings_do_not_determine_the_theme() {
        for (i,id) in IDS.iter().enumerate() {
            assert_eq!(selected(Some(id)),i);
        }
        for invalid in [None, Some(""), Some("material"), Some("5")] {
            assert_eq!(selected(invalid),3);
        }
    }
}

fn palette_path()->Option<std::path::PathBuf> {
    Some(path()?.with_file_name(format!("palette-{}.json",draw::theme())))
}
fn load_palette(smoke:bool) {
    let mut colors:[Option<u32>;3]=[None;3];
    if !smoke {
        if let Some(saved)=palette_path().and_then(|p|std::fs::read(p).ok())
            .and_then(|data|serde_json::from_slice::<[Option<u32>;3]>(&data).ok()) {
            colors=saved.map(|c|c.filter(|v|*v<=0xffffff));
        }
    }
    draw::CUSTOM.set(colors);
}
impl App {
    pub(super) unsafe fn edit_palette(&mut self,index:usize) {
        use windows_sys::Win32::UI::Controls::Dialogs::{CHOOSECOLORW,ChooseColorW};
        let mut colors=draw::CUSTOM.get();
        match index {
            0..=2=>{
                let mut wells=[0xffffffu32;16];
                let mut picker:CHOOSECOLORW=std::mem::zeroed();
                picker.lStructSize=size_of::<CHOOSECOLORW>() as u32;
                picker.hwndOwner=if self.in_preferences(){self.prefs.hwnd}else{self.hwnd};
                picker.Flags=3; // CC_RGBINIT | CC_FULLOPEN
                picker.lpCustColors=wells.as_mut_ptr();
                picker.rgbResult=draw::rgb(draw::themed([draw::BASE,draw::PRIMARY,draw::WHITE][index]));
                if ChooseColorW(&mut picker)==0{return}
                colors[index]=Some(draw::rgb(picker.rgbResult));
            }
            3=>colors[2]=None,
            4=>colors=[None;3],
            _=>return,
        }
        self.save_palette(colors)
    }
    pub(super) unsafe fn save_palette(&mut self,colors:[Option<u32>;3]) {
        if !self.prefs.smoke {
            if let Some(p)=palette_path() {
                if let Err(e)=std::fs::create_dir_all(p.parent().unwrap()).and_then(|_|std::fs::write(p,serde_json::json!(colors).to_string())){
                    self.error=format!("无法保存配色 · {e}");
                }
            }
        }
        draw::CUSTOM.set(colors);
        self.refresh();
        invalidate(self.hwnd);
    }
}
