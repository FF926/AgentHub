// Auto-opened cards do not take focus. Listen only while a card is visible,
// without capturing the mouse or suppressing the destination's click.
use super::*;
use windows_sys::Win32::UI::Input::*;

impl App {
    pub(super) unsafe fn mouse_down_now()->bool {
        [VK_LBUTTON,VK_RBUTTON,VK_MBUTTON].iter().any(|k| GetAsyncKeyState(*k as i32)<0)
    }
    pub(super) unsafe fn watch_outside(&mut self) {
        let active = (self.expanded || self.preview.is_some()) && !self.hidden;
        if self.watching_outside == active {
            return;
        }
        // Remote and synthesized pointer clicks can omit WM_INPUT.
        if active {
            self.outside_held=Self::mouse_down_now();
            SetTimer(self.hwnd,OUTSIDE_TICK,20,None);
        } else {
            KillTimer(self.hwnd,OUTSIDE_TICK);
        }
        let mouse = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: if active {
                RIDEV_INPUTSINK
            } else {
                RIDEV_REMOVE
            },
            hwndTarget: if active { self.hwnd } else { null_mut() },
        };
        RegisterRawInputDevices(&mouse, 1, size_of::<RAWINPUTDEVICE>() as u32);
        self.watching_outside = active;
    }

    pub(super) unsafe fn outside_input(&mut self, msg: &MSG) {
        if (!self.expanded && self.preview.is_none()) || self.hidden {
            return;
        }
        let mut data = RAWINPUT::default();
        let mut len = size_of::<RAWINPUT>() as u32;
        if GetRawInputData(
            msg.lParam as HRAWINPUT,
            RID_INPUT,
            (&mut data as *mut RAWINPUT).cast(),
            &mut len,
            size_of::<RAWINPUTHEADER>() as u32,
        ) == u32::MAX
            || data.header.dwType != RIM_TYPEMOUSE
        {
            return;
        }
        let down =
            RI_MOUSE_LEFT_BUTTON_DOWN | RI_MOUSE_RIGHT_BUTTON_DOWN | RI_MOUSE_MIDDLE_BUTTON_DOWN;
        if data.data.mouse.Anonymous.Anonymous.usButtonFlags as u32 & down != 0 {
            self.outside_at(msg.pt);
        }
    }

    pub(super) unsafe fn outside_at(&mut self,mut point:POINT) {
        let under=WindowFromPoint(point);
        if under==self.hwnd {
            ScreenToClient(self.hwnd,&mut point);
            let inside=VIEW.with(|view| {
                let f=view.borrow();
                PtInRect(&f.strip.scaled(f.dpi),point)!=0 ||
                    f.panel.is_some_and(|a|PtInRect(&a.scaled(f.dpi),point)!=0)
            });
            if !inside { self.outside_click(GetDesktopWindow()); }
        } else { self.outside_click(under); }
    }

    pub(super) unsafe fn outside_click(&mut self, under: HWND) {
        if (!self.expanded && self.preview.is_none())
            || self.hidden
            || (self.press.is_some() && GetCapture()==self.hwnd)
            || IsWindowEnabled(self.hwnd) == 0
            || under == self.hwnd
            || IsChild(self.hwnd, under) != 0
            || (under != self.prefs.hwnd && GetAncestor(under, GA_ROOTOWNER) == self.hwnd)
        {
            return;
        }
        self.press=None;
        for (_,alert,_) in &mut self.settled { alert.popup=false; }
        KillTimer(self.hwnd,AUTO_CLOSE);
        self.fold();
        self.refresh();
    }
}
