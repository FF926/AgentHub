// Auto-opened cards do not take focus. Listen only while a card is visible,
// without capturing the mouse or suppressing the destination's click.
use super::*;
use windows_sys::Win32::UI::Input::*;

impl App {
    pub(super) unsafe fn watch_outside(&mut self) {
        let active = self.expanded && !self.hidden;
        if self.watching_outside == active {
            return;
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
        if RegisterRawInputDevices(&mouse, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0 {
            self.watching_outside = active;
        }
    }

    pub(super) unsafe fn outside_input(&mut self, msg: &MSG) {
        if !self.expanded || self.hidden {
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
            self.outside_click(WindowFromPoint(msg.pt));
        }
    }

    pub(super) unsafe fn outside_click(&mut self, under: HWND) {
        if !self.expanded
            || self.hidden
            || self.press.is_some()
            || IsWindowEnabled(self.hwnd) == 0
            || under.is_null()
            || under == self.hwnd
            || IsChild(self.hwnd, under) != 0
            || GetAncestor(under, GA_ROOTOWNER) == self.hwnd
        {
            return;
        }
        self.fold();
        self.refresh();
    }
}
