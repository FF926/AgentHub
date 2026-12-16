//! Event-driven Win32 shell. Callbacks draw the last display list and defer
//! actions to the main loop. Only the latter owns the mutable view model.
mod chat;
mod document;
mod draw;
mod kinetics;
mod layout;
mod model;
mod motion;
use draw::*;
use layout::{MAX_HEIGHT, MAX_WIDTH};
use model::*;
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    mem::size_of,
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED},
        LibraryLoader::GetModuleHandleW,
        Threading::CreateMutexW,
    },
    UI::{
        Controls::{
            EM_LINESCROLL, EM_SCROLLCARET, EM_SETLIMITTEXT, EM_SETSEL, WM_MOUSEHOVER, WM_MOUSELEAVE,
        },
        HiDpi::*,
        Input::KeyboardAndMouse::*,
        Shell::*,
        WindowsAndMessaging::*,
    },
};
const CHANGE: u32 = WM_APP + 61;
const TRAY: u32 = CHANGE + 1;
const REFLOW: u32 = CHANGE + 2;
const HIDE: u32 = CHANGE + 3;
const POPUP: u32 = CHANGE + 4;
const REOPEN: u32 = CHANGE + 5;
const TRAY_LOST: u32 = CHANGE + 6;
const AUTO_CLOSE: usize = 41;
const PET_ANIM: usize = 42;
const PANEL_ANIM: usize = 45;
const COPY_ACK: usize = 43;
const PROMPT_TICK: usize = 57;
const QUOTA_EXPIRY: usize = 44;
static PENDING: AtomicBool = AtomicBool::new(false);
thread_local! {
 static VIEW:RefCell<Frame>=RefCell::new(Frame::default());
 static PET_VIEW:RefCell<Frame>=RefCell::new(Frame::default());
 static TASKBAR:Cell<u32>=const{Cell::new(0)};
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dock {
    Free,
    Top,
    Left,
    Right,
}
#[derive(Clone, PartialEq, Eq, Hash)]
enum Page {
    Tasks,
    Settings,
    Appearance,
    Connections,
    Usage,
    Start(&'static str),
    Project(&'static str, Target, String, bool),
    Detail(Target),
}
#[derive(Clone, PartialEq, Eq)]
enum Cmd {
    Toggle,
    Fold,
    New,
    StartWith(&'static str),
    Refresh(Option<&'static str>),
    CancelQueue(Target),
    Verify(Target),
    Recheck(Target),
    CopyDiagnostic,
    LoadEarlier(Target),
    Latest(Target),
    HistoryView(Target),
    CopyDraft(Target),
    Markdown(Target, bool),
    Export(Target, bool),
    Setup(&'static str),
    CopyPath,
    WithContext(Target),
    Project(Target),
    Browse,
    Back,
    Usage,
    Meter(&'static str),
    Settings,
    Tab(u8),
    Open(Target),
    Choose(Target, usize),
    Other(Target),
    Skip(Target),
    ReturnNative(Target),
    NextPrompt(Target),
    Connections,
    CopyCodexConfig,
    Approve(Target, bool),
    Send(Page),
    More,
    Scroll(bool),
    Notice(String),
    Quit,
    Hide,
    Dock(Dock),
    Pin,
    Pet,
    Appearance,
    PetTheme(&'static str),
    PetMode(&'static str),
    ImportSkin,
    ResetSkin,
    Quiet,
    Watch,
    Demo,
    Dismiss(Target),
}
#[derive(PartialEq, Eq)]
enum Feedback {
    Draft,
    Markdown,
    Saved,
    Diagnostic,
    CodexConfig,
    Checking,
    Path,
}
struct Press {
    point: POINT,
    origin: RECT,
    cmd: Cmd,
    drag: bool,
    draggable: bool,
    hwnd: HWND,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PetFrame {
    dpi: i32,
    x: i32,
    y: i32,
    count: u64,
    sprite: (u8, u8),
    revision: u64,
}

struct App {
    hwnd: HWND,
    pet: HWND,
    input: HWND,
    detail: HWND,
    chat: chat::Chat,
    chat_target: Option<Target>,
    history_id: Option<String>,
    reading: bool,
    feedback: Option<Feedback>,
    awaiting: HashMap<String, String>,
    delta: i32,
    font: HFONT,
    dpi: i32,
    icon: HICON,
    tray_ok: bool,
    demo_launch: bool,
    snapshot: Value,
    error: String,
    cwd: String,
    page: Page,
    drafts: HashMap<Page, String>,
    bound: Option<Page>,
    rendered: Option<(Target, String)>,
    prompt_gate: PromptGate,
    detail_value: String,
    choice: Option<usize>,
    choice_base: usize,
    dock: Dock,
    tab: u8,
    preview: Option<&'static str>,
    expanded: bool,
    pinned: bool,
    offset: usize,
    quiet: bool,
    pet_on: bool,
    pet_frame: Option<PetFrame>,
    motion: motion::Motion,
    hidden: bool,
    press: Option<Press>,
    position: POINT,
    pet_pos: POINT,
    balloon: Option<Target>,
    focused: Option<usize>,
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
unsafe fn read_text(hwnd: HWND) -> String {
    let mut buf = vec![0; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}
unsafe fn work(pt: POINT) -> RECT {
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
        mi.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: GetSystemMetrics(SM_CXSCREEN),
            bottom: GetSystemMetrics(SM_CYSCREEN),
        }
    }
}
unsafe fn bounds(h: HWND) -> RECT {
    let mut r = RECT::default();
    GetWindowRect(h, &mut r);
    r
}
unsafe fn cursor() -> POINT {
    let mut p = POINT::default();
    GetCursorPos(&mut p);
    p
}
fn clamp(x: i32, low: i32, high: i32) -> i32 {
    x.clamp(low, high.max(low))
}
unsafe fn invalidate(h: HWND) {
    InvalidateRect(h, null(), 0);
}
fn caption(dst: &mut [u16], text: &str) {
    for (slot, c) in dst.iter_mut().zip(text.encode_utf16()) {
        *slot = c
    }
    if let Some(last) = dst.last_mut() {
        *last = 0
    }
}
fn is_pet(hwnd: HWND) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 1 }
}

// No borrowed App in a Win32 callback. Modal folder pickers, tray menus and
// standard EDIT controls can dispatch nested synchronous messages.
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let pet = is_pet(hwnd);
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let view = if pet { &PET_VIEW } else { &VIEW };
            view.with(|v| v.borrow().paint(hwnd, pet));
            0
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let dc = w as HDC;
            SetTextColor(dc, rgb(WHITE));
            let bg = rgb(if msg == WM_CTLCOLOREDIT { INPUT } else { TILE });
            SetBkColor(dc, bg);
            SetDCBrushColor(dc, bg);
            GetStockObject(DC_BRUSH) as _
        }
        WM_CLOSE => {
            if !pet {
                PostMessageW(hwnd, HIDE, 0, 0);
            }
            0
        }
        WM_POWERBROADCAST if !pet => {
            PostMessageW(hwnd, REFLOW, 0, 0);
            1
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            PostMessageW(hwnd, REFLOW, 0, 0);
            0
        }
        WM_TIMECHANGE if !pet => {
            PostMessageW(hwnd, CHANGE, 1, 0);
            0
        }
        WM_SETCURSOR if l as u16 == HTCLIENT as u16 => {
            let hot = pet || VIEW.with(|v| v.borrow().hover.is_some());
            SetCursor(LoadCursorW(
                null_mut(),
                if hot { IDC_HAND } else { IDC_ARROW },
            ));
            1
        }
        WM_CONTEXTMENU => {
            PostMessageW(hwnd, POPUP, 0, 0);
            0
        }
        WM_DESTROY => {
            if !pet {
                PostQuitMessage(0)
            }
            0
        }
        // A nested modal loop may consume CHANGE. Clear the latch so an update
        // after the modal closes is never suppressed.
        CHANGE => {
            PENDING.store(false, Ordering::Release);
            0
        }
        x if x != 0 && !pet && TASKBAR.get() == x => {
            PostMessageW(hwnd, TRAY_LOST, 0, 0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

impl App {
    fn demo(&self) -> bool {
        self.snapshot["demo"] == true
    }
    fn watching(&self) -> bool {
        self.snapshot["watching"] == true
    }
    fn queued(&self) -> bool {
        sessions(&self.snapshot)
            .iter()
            .any(|v| v["relay"] == "queued" || v["delivery"] == "pending")
    }
    unsafe fn tray(&mut self, op: u32, info: Option<&str>) {
        let mut n = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: self.icon,
            ..Default::default()
        };
        caption(&mut n.szTip, "AgentHub · 单击展开，右键查看菜单");
        if let Some(text) = info {
            n.uFlags |= NIF_INFO;
            n.dwInfoFlags = NIIF_INFO;
            caption(&mut n.szInfoTitle, "AgentHub");
            caption(&mut n.szInfo, text);
        }
        let ok = Shell_NotifyIconW(op, &n) != 0;
        if op == NIM_ADD {
            self.tray_ok = ok;
            if !ok {
                self.hidden = false;
            }
        }
    }
    fn selected_cwd(&self) -> &str {
        match &self.page {
            Page::Project(_, _, path, _) => path,
            _ => &self.cwd,
        }
    }
    unsafe fn snapshot(&mut self) -> Value {
        self.apply_snapshot(agenthub::request(json!({"op":"snapshot"})))
    }

    // Quotas can expire with no new agent event. A one-shot timer reads the
    // current projection, without scheduling any provider probes.
    unsafe fn arm_expiry(&self) {
        KillTimer(self.hwnd, QUOTA_EXPIRY);
        let time = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
        if let Some(end) = next_expiry(&self.snapshot, time.as_secs()) {
            let ms = end
                .saturating_mul(1000)
                .saturating_sub(time.as_millis() as u64);
            SetTimer(
                self.hwnd,
                QUOTA_EXPIRY,
                ms.clamp(10, i32::MAX as u64) as u32,
                None,
            );
        }
    }

    unsafe fn apply_snapshot(&mut self, next: Value) -> Value {
        let before = std::mem::replace(&mut self.snapshot, next);
        self.arm_expiry();
        let count = filtered(&self.snapshot, self.tab).len();
        self.offset = self.offset.min(count.saturating_sub(1) / 4 * 4);
        // Verification and dispatch are asynchronous. Follow only an exact
        // observed identity, even if the user moved away from its open card.
        for old in sessions(&before) {
            let old_page = Page::Detail(target(old));
            if self.page != old_page && !self.drafts.contains_key(&old_page) {
                continue;
            }
            let Some(new) = sessions(&self.snapshot)
                .iter()
                .find(|new| follows_thread(old, new))
            else {
                continue;
            };
            let next = Page::Detail(target(new));
            // Acknowledgements can arrive while the user has another
            // conversation open. Only clear drafts we submitted ourselves.
            let acknowledged = if self
                .awaiting
                .get(s(new, "id"))
                .is_some_and(|id| id == s(new, "sourceId"))
                && matches!(s(new, "delivery"), "accepted" | "rejected" | "unknown")
            {
                self.awaiting.remove(s(new, "id"));
                new["delivery"] == "accepted"
            } else {
                false
            };
            let clear = acknowledged || new["relay"] == "delivered";
            if self.page == old_page {
                self.page = next.clone();
                if self.bound.as_ref() == Some(&old_page) {
                    self.bound = if clear { None } else { Some(next.clone()) };
                }
                if old["request"] != new["request"] {
                    self.focused = None;
                }
            }
            if let Some(text) = self.drafts.remove(&old_page) {
                if !clear {
                    self.drafts.insert(next, text);
                }
            }
        }
        self.awaiting.retain(|id, source| {
            sessions(&self.snapshot)
                .iter()
                .any(|row| row["id"] == id.as_str() && row["sourceId"] == source.as_str())
        });
        before
    }
    // An incoming question can expand the island, but may not grab keyboard
    // focus, replace an active draft, or dismiss another open request.
    unsafe fn reveal_prompt(&mut self, before: &Value) {
        if self.quiet
            || self.hidden
            || self.demo() != (before["demo"] == true)
            || self.press.is_some()
        {
            return;
        }
        // If the original client already resolved the visible request, the
        // next card may have been in the queue for some time.
        let completed = self.expanded
            && matches!(&self.page, Page::Detail(k)
                if resolve(before, k).is_some_and(actionable)
                    && !resolve(&self.snapshot, k).is_some_and(actionable));
        let key = if completed {
            prompt_queue(&self.snapshot).into_iter().next()
        } else {
            new_prompt(&self.snapshot, before)
        };
        let Some(key) = key else {
            return;
        };
        if self.expanded && self.page != Page::Tasks {
            let Page::Detail(previous) = &self.page else {
                return;
            };
            // A new question can replace the stale "running" view of its
            // own session, never a live question or a draft being edited.
            if self.reading
                || !completed
                    && (key.id != previous.id
                        || resolve(&self.snapshot, previous).is_some()
                        || resolve(before, previous).is_none_or(pending))
                || self.bound.is_some() && !read_text(self.input).is_empty()
            {
                return;
            }
        }
        self.error.clear();
        self.navigate(Page::Detail(key), false);
    }
    unsafe fn update(&mut self, conditional: bool) {
        PENDING.store(false, Ordering::Release);
        let before =
            if let Some(revision) = self.snapshot["revision"].as_u64().filter(|_| conditional) {
                let response = agenthub::request(json!({"op":"snapshot","ifRevision":revision}));
                if response["ok"] == true && response["unchanged"] == true {
                    return;
                }
                if response["ok"] == true {
                    self.apply_snapshot(response)
                } else {
                    self.snapshot()
                }
            } else {
                self.snapshot()
            };
        self.reveal_prompt(&before);
        if !self.quiet && self.demo() == (before["demo"] == true) {
            let event = sessions(&self.snapshot)
                .iter()
                .filter(|t| {
                    let status = s(t, "status");
                    let incoming = t["liveHook"] == true && status != "running";
                    if !incoming && !pending(t) && !matches!(status, "done" | "error") {
                        return false;
                    }
                    let last = if pending(t) {
                        resolve(&before, &target(t))
                    } else {
                        sessions(&before).iter().find(|v| v["id"] == t["id"])
                    };
                    last.map_or(incoming || pending(t), |v| {
                        v["status"] != t["status"]
                            || (pending(t) && v["request"] != t["request"])
                            || (incoming && n(t, "hookAt") > n(v, "hookAt"))
                    })
                })
                .min_by_key(|row| queue_key(row));
            if let Some(t) = event {
                self.balloon = Some(target(t));
                let description = match s(t, "status") {
                    "question" => "有问题等待回答",
                    "approval" => "有操作等待审批",
                    "done" => "本轮已结束",
                    "stale" => "有新通知",
                    _ => "任务遇到问题",
                };
                let text = format!(
                    "{} · {}\r\n{description}。点击查看。",
                    s(t, "agent"),
                    headline(t)
                );
                self.tray(NIM_MODIFY, Some(&text));
            }
        }
        self.refresh();
    }
    unsafe fn save_draft(&mut self) {
        if let Some(page) = self.bound.as_ref() {
            let text = read_text(self.input);
            if text.is_empty() {
                self.drafts.remove(page);
            } else {
                self.drafts.insert(page.clone(), text);
            }
        }
    }
    unsafe fn page(&mut self, p: Page) {
        self.navigate(p, true);
    }
    unsafe fn navigate(&mut self, p: Page, focus: bool) {
        self.save_draft();
        self.page = p;
        self.chat.source = false;
        self.reading = false;
        self.feedback = None;
        self.delta = 0;
        self.choice = None;
        self.choice_base = 0;
        self.pinned = true;
        self.expanded = true;
        self.hidden = false;
        self.preview = None;
        self.focused = None;
        if focus {
            SetFocus(self.hwnd);
        }
        KillTimer(self.hwnd, AUTO_CLOSE);
    }
    // The core keeps only one history window alive. Changes in the rest of
    // the HUD must not cause file reads or reset an in-progress scroll.
    fn sync_history(&mut self) {
        let next = match &self.page {
            Page::Detail(k)
                if self.expanded && !self.hidden && resolve(&self.snapshot, k).is_some() =>
            {
                Some(k.id.clone())
            }
            _ => None,
        };
        if next == self.history_id {
            return;
        }
        if let Some(id) = self.history_id.take() {
            let _ = agenthub::request(json!({"op":"historyClose","id":id}));
        }
        self.reading = false;
        self.delta = 0;
        if let Some(id) = next {
            if let Some(row) = sessions(&self.snapshot).iter().find(|t| t["id"] == id) {
                if !self.demo() || history(row).is_empty() {
                    if let Some(cmd) = history_request(row, false) {
                        self.operation(cmd);
                    }
                }
                self.history_id = Some(id);
            }
        }
    }
    // A visible card alone needs this timer. Ticking neither requests a new
    // snapshot nor changes the scrollable disclosure or keyboard focus.
    unsafe fn arm_prompt(&mut self) {
        KillTimer(self.hwnd, PROMPT_TICK);
        let visible = match &self.page {
            Page::Detail(k) if self.expanded && !self.hidden => resolve(&self.snapshot, k)
                .filter(|r| actionable(r) && (!self.reading || history(r).is_empty()))
                .map(|r| (k, r)),
            _ => None,
        };
        let now = std::time::Instant::now();
        self.prompt_gate.show(visible.map(|(k, _)| k), now);
        if let Some((key, row)) = visible {
            let delay = self.prompt_gate.remaining(key, now).unwrap_or_default();
            if let Some(ms) = prompt_tick(delay, deadline_left(row, wall_ms())) {
                SetTimer(self.hwnd, PROMPT_TICK, ms, None);
            }
        }
    }
    fn can_decide(&self, key: &Target, row: &Value) -> bool {
        self.prompt_gate.ready(key, std::time::Instant::now())
            && deadline_left(row, wall_ms()) != Some(0)
    }
    unsafe fn refresh(&mut self) {
        self.sync_history();
        self.arm_prompt();
        self.draw_pet(false);
        let Some((amount, animate)) = self.panel_position() else {
            return;
        };
        let r = work(self.position);
        let d = (GetDpiForWindow(self.hwnd).clamp(72, 480) as i32)
            .min(96 * (r.right - r.left) / MAX_WIDTH)
            .min(96 * (r.bottom - r.top) / MAX_HEIGHT)
            .max(48);
        let mut f = self.layout(d);
        let (w, h) = (px(d, f.width), px(d, f.height));
        let (x, y) = match self.dock {
            Dock::Free => (self.position.x - w / 2, self.position.y),
            Dock::Top => ((r.left + r.right - w) / 2, r.top),
            Dock::Left => (r.left + 8, (r.top + r.bottom - h) / 2),
            Dock::Right => (r.right - w - 8, (r.top + r.bottom - h) / 2),
        };
        let (x, y) = (clamp(x, r.left, r.right - w), clamp(y, r.top, r.bottom - h));
        let reflow = VIEW.with(|v| {
            let last = v.borrow();
            last.dpi != f.dpi
                || last.width != f.width
                || last.height != f.height
                || last.strip.0 != f.strip.0
                || last.strip.1 != f.strip.1
                || last.strip.2 != f.strip.2
                || last.strip.3 != f.strip.3
                || last.panel.map(|v| (v.0, v.1, v.2, v.3)) != f.panel.map(|v| (v.0, v.1, v.2, v.3))
        });
        if reflow || animate {
            f.region(self.hwnd, amount);
        }
        if self.dpi != d {
            let new = font(d, 14);
            self.chat.hide();
            for ctrl in [self.input, self.detail] {
                SendMessageW(ctrl, WM_SETFONT, new as usize, 1);
            }
            DeleteObject(self.font);
            self.font = new;
            self.dpi = d;
        }
        if self.hidden {
            ShowWindow(self.hwnd, SW_HIDE);
        } else {
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        if let Some(area) = f.input {
            if self.bound.as_ref() != Some(&self.page) {
                self.save_draft();
                let v = self.drafts.get(&self.page).map_or("", String::as_str);
                SetWindowTextW(self.input, wide(v).as_ptr());
                self.bound = Some(self.page.clone());
                // Reopening a draft resumes editing at its end.
                SendMessageW(self.input, EM_SETSEL, usize::MAX, -1);
                SendMessageW(self.input, EM_SCROLLCARET, 0, 0);
            }
            place_child(self.input, area, d);
        } else {
            self.save_draft();
            self.bound = None;
            ShowWindow(self.input, SW_HIDE);
        }
        if let Some((area, text)) = &f.detail {
            if text != &self.detail_value || read_text(self.detail) != *text {
                if SetWindowTextW(self.detail, wide(text).as_ptr()) == 0
                    || read_text(self.detail) != *text
                {
                    self.error = "详情显示不完整，已禁用提交。请到原客户端处理。".into();
                    self.rendered = None;
                    self.detail_value.clear();
                } else {
                    self.detail_value = text.clone();
                }
            }
            if *text == self.detail_value {
                self.rendered = if let Page::Detail(key) = &self.page {
                    Some((key.clone(), text.clone()))
                } else {
                    None
                };
            } else {
                f.hits.retain(|(_, c)| {
                    !matches!(
                        c,
                        Cmd::Approve(..) | Cmd::Send(..) | Cmd::Skip(_) | Cmd::ReturnNative(_)
                    )
                });
            }
            place_child(self.detail, *area, d);
        } else {
            self.rendered = None;
            ShowWindow(self.detail, SW_HIDE);
        }
        self.chat_target = None;
        if let (Some(area), Page::Detail(key)) = (f.chat, &self.page) {
            if let Some(row) = resolve(&self.snapshot, key) {
                if self
                    .chat
                    .show(area, d, self.font, &key.id, history(row), s(row, "agent"))
                {
                    self.chat_target = Some(key.clone());
                } else {
                    self.error = "记录显示失败，请重新打开会话。".into();
                    f.hits.retain(|(_, c)| !matches!(c, Cmd::Send(..)));
                }
            }
        } else {
            self.chat.hide();
        }
        // Reordering cannot move keyboard focus onto a different action.
        self.focused = self.focused.filter(|&i| {
            VIEW.with(|old| {
                old.borrow().hits.get(i).map(|h| &h.1) == f.hits.get(i).map(|h| &h.1)
                    && i < f.hits.len()
            })
        });
        f.focus = self.focused;
        f.cache_transition(self.motion.panel.moving());
        VIEW.with(|v| v.replace(f));
        invalidate(self.hwnd);
    }
    fn operation(&mut self, j: Value) -> bool {
        let r = agenthub::request(j);
        if r["ok"] != true {
            self.error = s(&r, "error").into();
            return false;
        }
        true
    }
    unsafe fn presented(&self, key: &Target, t: &Value) -> bool {
        if self.hidden || !self.expanded || self.page != Page::Detail(key.clone()) {
            return false;
        }
        let text = if actionable(t) {
            prompt_body(t)
        } else {
            disclosure(t)
        };
        self.rendered.as_ref() == Some(&(key.clone(), text.clone()))
            && read_text(self.detail) == text
    }
    unsafe fn send(&mut self, p: Page) {
        if self.page != p {
            return;
        }
        let typed = if self.bound.as_ref() == Some(&p) {
            read_text(self.input)
        } else {
            String::new()
        };
        let cmd = match &p {
            Page::Start(agent) | Page::Project(agent, ..) => {
                let cwd = self.selected_cwd();
                if !cwd.is_empty() && read_text(self.detail) != cwd {
                    self.error = "请重新选择并核对项目目录。".into();
                    return;
                }
                let Some(req) = start_command(&self.snapshot, agent, cwd, &typed) else {
                    self.error = if provider(&self.snapshot, agent)["canStart"] != true {
                        format!("{agent} 暂不可用，请查看接入说明。")
                    } else {
                        "请先选择项目目录并输入任务。".into()
                    };
                    return;
                };
                if matches!(p, Page::Project(_, _, _, true)) {
                    let prompt = format!(
                        "将把编辑框中的历史节选和消息发送给 {agent}，创建独立新会话。请核对内容和目录，避免分享敏感信息。\r\n\r\n{cwd}\r\n\r\n确认新建并发送吗？"
                    );
                    if !confirm(self.hwnd, &prompt) {
                        return;
                    }
                }
                req
            }
            Page::Detail(key) => {
                let Some(t) = resolve(&self.snapshot, key) else {
                    return;
                };
                let chat_visible = self.chat_target.as_ref() == Some(key) && !pending(t);
                if !chat_visible && !self.presented(key, t) {
                    self.error = "请重新核对完整请求。".into();
                    return;
                }
                if matches!(
                    s(t, "relay"),
                    "verify"
                        | "verifying"
                        | "sending"
                        | "delivered"
                        | "agyCheck"
                        | "agyChecking"
                        | "agyUnsupported"
                ) {
                    self.error = "请先确认连接状态，再手动发送。".into();
                    return;
                }
                let text = if t["status"] == "question" {
                    answer_text(t, self.choice, &typed).unwrap_or("")
                } else {
                    &typed
                };
                let Some(req) = submitted(t, text) else {
                    self.error = "请填写回复或选择有效选项。".into();
                    return;
                };
                if t["relay"] == "desktop" {
                    let info = if t["delivery"] == "unknown" {
                        "上条消息未收到回执，可能已经送达。请先检查原窗口，避免重复发送。"
                    } else if t["agent"] == "ZCode" {
                        "通过本机 ZCode 扩展发送。正在处理其他消息时会由 ZCode 排队。"
                    } else {
                        "通过 Antigravity App 的本机扩展发送到这条对话。"
                    };
                    let preview: String = text.chars().take(140).collect();
                    let tail = if preview.len() < text.len() {
                        "…"
                    } else {
                        ""
                    };
                    let prompt=format!(
                      "{} · {}\r\n{}\r\n会话 {}\r\n\r\n{info}\r\n\r\n你的消息\r\n{preview}{tail}\r\n\r\n可能消耗账户额度。确认发送至原会话？",
                      s(t,"agent"),s(t,"project"),headline(t),s(t,"sessionId")
                    );
                    if !confirm(self.hwnd, &prompt) {
                        return;
                    }
                } else if matches!(s(t, "relay"), "resume" | "queue" | "enqueue" | "agyResume") {
                    let timing = if t["relay"] == "agyResume" {
                        "将通过 agy 继续此 CLI 会话。请先确认原客户端已停止执行。"
                    } else if t["relay"] == "enqueue" {
                        "提交至原客户端队列，使用原会话的权限。已提交的消息退出后仍然保留。"
                    } else if t["relay"] == "queue" {
                        "本轮正常结束后自动续聊。排队 30 分钟后过期，关闭观察或退出将取消。"
                    } else {
                        "将恢复这条历史会话，请确认原窗口已停止操作。"
                    };
                    let session = if s(t, "sessionId").is_empty() {
                        s(t, "sourceId")
                    } else {
                        s(t, "sessionId")
                    };
                    let prompt=format!(
                        "{} · {}\r\n{}\r\n\r\n{timing}\r\n\r\n本机 CLI 发送消息可能消耗账户额度。请确认项目和会话无误。继续吗？",
                        s(t,"agent"), if session.is_empty(){s(t,"id")}else{session}, s(t,"cwd")
                    );
                    if !confirm(self.hwnd, &prompt) {
                        return;
                    }
                }
                req
            }
            _ => return,
        };
        let native = matches!(&p, Page::Detail(key) if resolve(&self.snapshot,key).is_some_and(|v|v["relay"]=="enqueue"));
        if self.operation(cmd) {
            if let Page::Detail(key) = &p {
                if let Some(t) =
                    resolve(&self.snapshot, key).filter(|row| row["relay"] == "desktop")
                {
                    self.awaiting
                        .insert(key.id.clone(), s(t, "sourceId").into());
                    self.save_draft();
                    return;
                }
            }
            if native {
                self.save_draft();
                return;
            }
            if let Page::Project(_, original, ..) = &p {
                self.drafts.remove(&Page::Detail(original.clone()));
            }
            self.bound = None;
            self.drafts.remove(&p);
            SetWindowTextW(self.input, wide("").as_ptr());
            self.tab = 0;
            self.offset = 0;
            self.page(Page::Tasks);
        }
    }
    // Switching a draft's directory or provider only updates the explicitly
    // labelled new-session composer. Never transmit while changing a target.
    unsafe fn retarget_project(&mut self, agent: &'static str, key: Target, path: String) {
        self.save_draft();
        let prev = self.page.clone();
        let context = matches!(prev, Page::Project(_, _, _, true));
        self.page(Page::Project(agent, key, path, context));
        if let Some(draft) = self.drafts.remove(&prev) {
            self.drafts.insert(self.page.clone(), draft);
        }
        self.bound = None;
    }
    unsafe fn acknowledge(&mut self, feedback: Feedback) {
        self.feedback = Some(feedback);
        SetTimer(self.hwnd, COPY_ACK, 2100, None);
    }
    unsafe fn copy_source(&mut self, text: &str, feedback: Feedback) {
        if document::copy(self.hwnd, text) {
            self.acknowledge(feedback);
        } else {
            self.error = "剪贴板暂不可用，请重试或手动复制。".into();
        }
    }

    unsafe fn setup(&mut self, action: &str) {
        if self.demo() || !matches!(self.page, Page::Settings | Page::Connections) {
            return;
        }
        let prompt=match action {
            "installAgyReview"=>"启用反重力问答和命令复核？将备份并更新用户 hooks.json 和 mcp_config.json。App、CLI、IDE 的普通命令将在执行前弹出复核卡。原客户端调用 agenthub_ask 时可直接作答，内置问卷仍由原客户端作答。请重启原客户端。",
            "removeAgyReview"=>"移除反重力问答和命令复核？将移除 AgentHub 在用户 hooks.json 和 mcp_config.json 中添加的问答接入。请重启原客户端。",
            "installZReview"=>"启用 ZCode 本机问答？将备份并更新 ~/.zcode/cli/config.json，接收问题及单次审批。重启 ZCode 后生效，无需安装 Node.js。",
            "removeZReview"=>"移除 ZCode 本机问答？将移除 AgentHub 在 ~/.zcode/cli/config.json 中添加的问答和审批接入。重启 ZCode 后生效。",
            "installAgy"=>"将向 Antigravity 的本机配置添加 AgentHub 扩展，允许你向已有 App 对话发送消息。请保留当前程序路径，启用后重新启动 Antigravity App。继续吗？",
            "removeAgy"=>"将从 Antigravity 本机配置中移除 AgentHub 扩展。重启 Antigravity App 后生效。继续吗？",
            "exportZcode"=>"将 AgentHub 扩展导出为 ZCode 本地插件市场。完成后需在 ZCode 中添加此目录，安装扩展并确认会话读写权限。继续吗？",
            _=>return,
        };
        if !confirm(self.hwnd, prompt) {
            return;
        }
        let response = agenthub::request(json!({"op":"desktopSetup","action":action}));
        if response["ok"] != true {
            self.error = s(&response, "error").to_owned();
            return;
        }
        let mut note = s(&response, "message").to_owned();
        if action == "exportZcode" {
            let path = s(&response, "path");
            note.push_str(&format!("\r\n\r\n{path}\r\n\r\n在 ZCode 插件市场中选「添加插件市场」，选择上述本地目录。确认安装的是新版 AgentHub，在启动页「扩展」确认激活，允许会话读写并重新加载扩展。请开启 AgentHub 本机观察。"));
        }
        MessageBoxW(
            self.hwnd,
            wide(&note).as_ptr(),
            wide("AgentHub · 原会话接入").as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }

    unsafe fn act(&mut self, c: Cmd) {
        // Check here too. Ctrl+Enter, queued key events and stale mouse
        // captures must obey the same guard as a fresh hit on a button.
        let handling_prompt = match &c {
            Cmd::Approve(k, _)
            | Cmd::Skip(k)
            | Cmd::ReturnNative(k)
            | Cmd::Send(Page::Detail(k)) => {
                let live = resolve(&self.snapshot, k).filter(|r| actionable(r));
                if live.is_some_and(|row| !self.can_decide(k, row)) {
                    return;
                }
                live.is_some()
            }
            _ => false,
        };
        let handoff = matches!(&c, Cmd::ReturnNative(_));
        let focus_editor = matches!(
            c,
            Cmd::Open(_)
                | Cmd::StartWith(_)
                | Cmd::New
                | Cmd::Project(_)
                | Cmd::WithContext(_)
                | Cmd::Verify(_)
                | Cmd::Recheck(_)
                | Cmd::Other(_)
        );
        let other_requested = matches!(c, Cmd::Other(_));
        let with_context = matches!(c, Cmd::WithContext(_));
        self.error.clear();
        self.feedback = None;
        self.focused = None;
        self.preview = None;
        match c {
            Cmd::Toggle | Cmd::Fold => {
                if self.hidden || !self.expanded || (c == Cmd::Toggle && !self.pinned) {
                    self.hidden = false;
                    self.pinned = true;
                    self.expanded = true
                } else {
                    self.save_draft();
                    self.expanded = false;
                    self.pinned = false;
                }
            }
            Cmd::Tab(t) => {
                self.tab = t;
                self.offset = 0;
                self.page(Page::Tasks);
            }
            Cmd::Open(key) => {
                let auto = resolve(&self.snapshot, &key).and_then(|t| {
                    if self.demo()
                        || external_agy(t)
                        || !s(t, "verifyError").is_empty()
                        || provider(&self.snapshot, "Codex")["canStart"] != true
                    {
                        None
                    } else {
                        verify_command(t)
                    }
                });
                self.page(Page::Detail(key));
                if let Some(req) = auto {
                    self.operation(req);
                }
            }
            Cmd::Recheck(key) => {
                if self.page == Page::Detail(key.clone())
                    && !self.demo()
                    && self.operation(json!({"op":"desktopRecheck","id":key.id}))
                {
                    self.feedback = Some(Feedback::Checking);
                }
            }
            Cmd::CopyDiagnostic => {
                let note = s(&self.snapshot["desktop"], "diagnosis").to_owned();
                if !note.is_empty() {
                    self.copy_source(&note, Feedback::Diagnostic);
                }
            }
            Cmd::Verify(key) => {
                if self.page == Page::Detail(key.clone()) && !self.demo() {
                    if let Some(req) = resolve(&self.snapshot, &key).and_then(verify_command) {
                        self.operation(req);
                    } else {
                        self.error = "会话已更新，请重新确认目标。".into();
                    }
                }
            }
            Cmd::Latest(key) => {
                if self.chat_target.as_ref() == Some(&key) {
                    self.chat.bottom();
                    self.delta = 0;
                }
            }
            Cmd::LoadEarlier(key) => {
                if self.chat_target.as_ref() == Some(&key) {
                    if let Some(cmd) =
                        resolve(&self.snapshot, &key).and_then(|r| history_request(r, true))
                    {
                        self.operation(cmd);
                    }
                }
            }
            Cmd::HistoryView(key) => {
                if self.page == Page::Detail(key.clone())
                    && resolve(&self.snapshot, &key)
                        .is_some_and(|r| pending(r) && !history(r).is_empty())
                {
                    self.reading = !self.reading;
                    self.delta = 0;
                }
            }
            Cmd::Markdown(key, source) => {
                if self.chat_target.as_ref() == Some(&key) {
                    self.chat.source = source;
                }
            }
            Cmd::Export(key, save) => {
                if self.chat_target.as_ref() == Some(&key) {
                    if let Some(reply) = resolve(&self.snapshot, &key)
                        .and_then(latest_reply)
                        .map(str::to_owned)
                    {
                        if save {
                            match document::save_markdown(self.hwnd, &reply) {
                                Ok(true) => self.acknowledge(Feedback::Saved),
                                Ok(false) => {}
                                Err(e) => self.error = e,
                            }
                        } else {
                            self.copy_source(&reply, Feedback::Markdown);
                        }
                    }
                }
            }
            Cmd::CopyPath => {
                if self.page == Page::Settings && !self.demo() {
                    let path = s(&self.snapshot["desktop"], "zcodePath").to_owned();
                    if !path.is_empty() {
                        self.copy_source(&path, Feedback::Path);
                    }
                }
            }
            Cmd::Setup(action) => self.setup(action),
            Cmd::CopyDraft(key) => {
                if self.page == Page::Detail(key.clone())
                    && self.bound.as_ref() == Some(&self.page)
                    && resolve(&self.snapshot, &key).is_some_and(local_composer)
                {
                    let text = read_text(self.input);
                    if text.trim().is_empty() {
                        self.error = "请先输入要复制的消息。".into();
                        SetFocus(self.input);
                    } else {
                        self.copy_source(&text, Feedback::Draft);
                    }
                }
            }
            Cmd::Project(key) | Cmd::WithContext(key) => {
                if self.page != Page::Detail(key.clone()) {
                    return;
                }
                if self.demo() {
                    self.error = "演示模式不会创建会话。请先在设置中退出演示。".into();
                    self.refresh();
                    return;
                }
                let Some(t) = resolve(&self.snapshot, &key) else {
                    return;
                };
                let Some(agent) = project_agent(t) else {
                    return;
                };
                let next = Page::Project(agent, key.clone(), s(t, "cwd").to_owned(), with_context);
                if with_context {
                    if !can_copy_context(&self.snapshot, t) {
                        return;
                    }
                    let result = agenthub::request(json!({"op":"historyDraft","id":key.id}));
                    if result["ok"] != true || s(&result, "draft").is_empty() {
                        self.error = if s(&result, "error").is_empty() {
                            "暂时无法读取历史节选，请稍后重试。".into()
                        } else {
                            s(&result, "error").into()
                        };
                        self.refresh();
                        return;
                    }
                    self.save_draft();
                    let body = self.drafts.get(&self.page).map_or("", String::as_str);
                    let preview = with_history(s(&result, "draft"), body);
                    if let Some(preview) = preview {
                        self.drafts.insert(next.clone(), preview);
                    } else {
                        self.error = "历史节选和草稿合计过长。请先缩短草稿。".into();
                        self.refresh();
                        return;
                    }
                } else {
                    self.save_draft();
                    if let Some(text) = self.drafts.get(&self.page).cloned() {
                        self.drafts.insert(next.clone(), text);
                    } else {
                        self.drafts.remove(&next);
                    }
                }
                self.page(next);
            }
            Cmd::Usage | Cmd::Meter(_) => {
                self.offset = 0;
                self.page(Page::Usage)
            }
            Cmd::Settings => self.page(Page::Settings),
            Cmd::Appearance => self.page(Page::Appearance),
            Cmd::PetTheme(theme) => {
                self.operation(json!({"op":"petSettings","theme":theme}));
            }
            Cmd::PetMode(mode) => {
                self.operation(json!({"op":"petSettings","mode":mode}));
            }
            Cmd::ResetSkin => {
                self.operation(json!({"op":"petSettings","reset":true}));
            }
            Cmd::ImportSkin => self.import_skin(),
            Cmd::Connections => self.page(Page::Connections),
            Cmd::CopyCodexConfig => {
                let config = s(&self.snapshot["desktop"], "codexHookConfig").to_owned();
                if self.page == Page::Connections && !self.demo() && !config.is_empty() {
                    self.copy_source(&config, Feedback::CodexConfig);
                }
            }
            Cmd::New => {
                if !matches!(self.page, Page::Start(_)) {
                    self.page(Page::Start(default_agent(&self.snapshot)));
                }
            }
            Cmd::StartWith(agent) => {
                if let Page::Project(_, k, path, _) = self.page.clone() {
                    self.retarget_project(agent, k, path);
                } else {
                    self.page(Page::Start(agent));
                }
            }
            Cmd::Refresh(agent) => {
                if let Some(req) = refresh_command(&self.snapshot, agent) {
                    self.operation(req);
                }
            }
            Cmd::CancelQueue(key) => {
                let task = resolve(&self.snapshot, &key);
                if self.page == Page::Detail(key) {
                    if let Some(req) = task.and_then(cancel_queue) {
                        if self.operation(req) {
                            self.page(Page::Tasks);
                        }
                    } else {
                        self.error = "这条排队消息已失效。".into();
                    }
                }
            }
            Cmd::Browse => {
                if let Some(path) = folder(self.hwnd) {
                    if let Page::Project(agent, k, ..) = self.page.clone() {
                        self.retarget_project(agent, k, path);
                    } else {
                        self.cwd = path;
                    }
                }
            }
            Cmd::Back => {
                if matches!(self.page, Page::Connections | Page::Appearance) {
                    self.page(Page::Settings);
                } else if self.reading {
                    self.reading = false;
                } else if let Page::Project(_, key, ..) = &self.page {
                    if resolve(&self.snapshot, key).is_some() {
                        self.page(Page::Detail(key.clone()));
                    } else {
                        self.page(Page::Tasks);
                    }
                } else {
                    self.page(Page::Tasks);
                }
            }
            Cmd::Choose(k, j) => {
                if self.page == Page::Detail(k.clone())
                    && resolve(&self.snapshot, &k).is_some_and(|t| {
                        actionable(t) && t["status"] == "question" && j < choices(t).len()
                    })
                {
                    self.choice = Some(j);
                    self.choice_base = j / layout::GROUP * layout::GROUP;
                    SetFocus(self.hwnd);
                }
            }
            Cmd::Other(k) => {
                if self.page == Page::Detail(k.clone())
                    && resolve(&self.snapshot, &k)
                        .is_some_and(|t| actionable(t) && t["status"] == "question" && can_edit(t))
                {
                    self.choice = None;
                }
            }
            Cmd::NextPrompt(k) => {
                if self.page == Page::Detail(k.clone()) {
                    if let Some(next) = next_prompt(&self.snapshot, &k) {
                        self.page(Page::Detail(next));
                    }
                }
            }
            Cmd::Skip(k) | Cmd::ReturnNative(k) => {
                let request = resolve(&self.snapshot, &k)
                    .filter(|t| self.presented(&k, t))
                    .and_then(if handoff {
                        return_request
                    } else {
                        skip_request
                    });
                if let Some(op) = request {
                    if self.operation(op) {
                        self.bound = None;
                        self.drafts.remove(&self.page);
                        self.page(Page::Tasks);
                    }
                } else if handoff {
                    self.error = "请求已变更或不支持交回原客户端。".into();
                } else {
                    self.error = "请求已变更或不支持跳过。".into();
                }
            }
            Cmd::More => {
                if let Page::Detail(key) = &self.page {
                    if let Some(t) = resolve(&self.snapshot, key) {
                        self.choice = None;
                        self.choice_base += layout::GROUP;
                        if self.choice_base >= choices(t).len() {
                            self.choice_base = 0;
                        }
                    }
                }
            }
            Cmd::Approve(k, allow) => {
                if let Some(t) = resolve(&self.snapshot, &k) {
                    let valid = self.page == Page::Detail(k.clone())
                        && actionable(t)
                        && s(t, "status") == "approval"
                        && self.presented(&k, t);
                    if valid {
                        if self.operation(
                            json!({"op":"approve","id":k.id,"request":k.request,"allow":allow}),
                        ) {
                            self.page(Page::Tasks);
                        }
                    } else {
                        self.error = "请求已变更，请重新核对。".into();
                    }
                }
            }
            Cmd::Send(page) => self.send(page),
            Cmd::Dismiss(k) => {
                if resolve(&self.snapshot, &k).is_some_and(|row| row["delivery"] != "pending")
                    && self.operation(json!({"op":"dismiss","id":k.id}))
                {
                    self.page(Page::Tasks);
                }
            }
            Cmd::Scroll(next) => {
                if next {
                    self.offset += 4
                } else {
                    self.offset = self.offset.saturating_sub(4)
                }
            }
            Cmd::Dock(mode) => {
                self.hidden = false;
                self.dock = mode;
            }
            Cmd::Pin => {
                self.pinned = !self.pinned;
                if self.pinned {
                    KillTimer(self.hwnd, AUTO_CLOSE);
                }
            }
            Cmd::Pet => self.pet_on = !self.pet_on,
            Cmd::Quiet => self.quiet = !self.quiet,
            Cmd::Watch => {
                let on = !self.watching();
                let proceed = if on {
                    confirm(self.hwnd, concat!(
                    "启用后读取本机会话、目录和用量，点开详情时按需读取聊天正文。CLI 会查询可用额度。",
                    "下次启动时自动恢复。只有你主动发送或排队的消息才会提交。是否启用？"
                ))
                } else {
                    !self.queued()
                        || confirm(
                            self.hwnd,
                            "关闭本机观察会取消排队回复。发往原客户端的消息可能已送达，请核对原窗口。继续关闭吗？",
                        )
                };
                if proceed && self.operation(json!({"op":"watch","enabled":on})) && on {
                    self.tab = 0;
                    self.offset = 0;
                    self.page(Page::Tasks);
                }
            }
            Cmd::Demo => {
                if self.operation(json!({"op":"demo","enabled":!self.demo()})) {
                    self.tab = 0;
                    self.offset = 0;
                    self.page(Page::Tasks);
                    if self.demo_launch && self.snapshot["demo"] == true {
                        self.demo_launch = false;
                        self.operation(json!({"op":"init"}));
                        if let Err(e) = agenthub::listen() {
                            self.error = e.to_string();
                        }
                    }
                }
            }
            Cmd::Hide => {
                self.save_draft();
                if self.tray_ok {
                    self.hidden = true
                } else {
                    self.expanded = false;
                    self.error = "托盘不可用，可右键退出。".into();
                }
            }
            Cmd::Notice(text) => {
                MessageBoxW(
                    self.hwnd,
                    wide(&text).as_ptr(),
                    wide("AgentHub").as_ptr(),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
            Cmd::Quit => {
                let busy = self.queued()
                    || sessions(&self.snapshot).iter().any(|t| {
                        t["readonly"] == false && (pending(t) || t["status"] == "running")
                    });
                if !busy
                    || self.demo()
                    || confirm(self.hwnd, "退出会断开托管会话并取消排队回复。发往原客户端的消息可能已送达，请核对原窗口。仍要退出吗？")
                {
                    DestroyWindow(self.hwnd);
                    return;
                }
            }
        }
        let before = self.snapshot();
        if handling_prompt && self.page == Page::Tasks && self.error.is_empty() {
            if let Some(next) = prompt_queue(&self.snapshot).into_iter().next() {
                self.navigate(Page::Detail(next), false);
            }
        } else {
            self.reveal_prompt(&before);
        }
        self.refresh();
        let answering_by_number = matches!(&self.page,Page::Detail(key) if resolve(&self.snapshot,key)
            .is_some_and(|t|t["status"]=="question"&&!choices(t).is_empty()));
        if focus_editor
            && self.bound.as_ref() == Some(&self.page)
            && (!answering_by_number || other_requested)
        {
            SetFocus(self.input);
        }
    }

    unsafe fn smoke_usage(&mut self) -> bool {
        // These readings are confined to this demo frame. Never probe a
        // real provider in the UI smoke test.
        let original = self.snapshot.clone();
        let Some(rows) = self.snapshot["providers"].as_array_mut() else {
            return false;
        };
        for row in rows {
            match s(row, "agent") {
                "Antigravity" => {
                    *row = json!({"agent":"Antigravity","source":"演示","quotaAmount":0,"weeklyAmount":451});
                }
                "ZCode" => {
                    *row = json!({"agent":"ZCode","source":"演示","usageDetail":"MCP 剩余 0 / 100 次"});
                }
                _ => {}
            }
        }
        self.refresh();
        if !VIEW.with(|v| v.borrow().smoke_named(self.hwnd, "agenthub-usage.bmp")) {
            return false;
        }
        let usage = self.layout(96);
        if usage.hits.iter().filter(|(_,c)| matches!(c,Cmd::Meter(_))).count() < AGENTS.len()
            || !usage.hits.iter().any(|(_,c)| matches!(c,Cmd::Notice(text) if text.contains("MCP 剩余 0 / 100 次") && text.contains("模型额度未知")))
            || !usage.hits.iter().any(|(_,c)| matches!(c,Cmd::Notice(text) if text.contains("剩余 0") && text.contains("剩余 451"))) {
            return false;
        }
        // Check hit testing at different scale factors without executing a click.
        self.snapshot["demo"] = json!(false);
        for dpi in [96, 144, 192] {
            let frame = self.layout(dpi);
            for target in std::iter::once(None).chain(AGENTS.into_iter().map(Some)) {
                let Some((area, _)) = frame
                    .hits
                    .iter()
                    .find(|(_, cmd)| *cmd == Cmd::Refresh(target))
                else {
                    return false;
                };
                let hit = frame.at(px(dpi, area.0 + area.2 / 2), px(dpi, area.1 + area.3 / 2));
                if hit
                    .and_then(|i| frame.hits.get(i))
                    .is_none_or(|(_, cmd)| *cmd != Cmd::Refresh(target))
                {
                    return false;
                }
            }
        }
        self.snapshot = original;
        true
    }

    // The smoke branch has no message pump. Deliver the same one-shot timer
    // the live loop would process, after the real protection window.
    unsafe fn smoke_ready(&mut self) {
        std::thread::sleep(PROMPT_DELAY + std::time::Duration::from_millis(25));
        self.handle(&MSG {
            message: WM_TIMER,
            hwnd: self.hwnd,
            wParam: PROMPT_TICK,
            ..Default::default()
        });
    }

    unsafe fn smoke_approval(&mut self, a: &Target) -> bool {
        use windows_sys::Win32::UI::Controls::EM_GETFIRSTVISIBLELINE;
        self.smoke_ready();
        let shot = VIEW.with(|v| {
            let frame = v.borrow();
            if !frame.smoke_named(self.hwnd, "agenthub-approval.bmp")
                || !frame
                    .hits
                    .iter()
                    .any(|(_, c)| *c == Cmd::ReturnNative(a.clone()))
                || frame.hits.iter().any(|(_, c)| matches!(c, Cmd::Skip(_)))
            {
                return None;
            }
            let (i, (r, _)) = frame
                .hits
                .iter()
                .enumerate()
                .find(|(_, (_, c))| *c == Cmd::Approve(a.clone(), true))?;
            let x = px(frame.dpi, r.0 + r.2 / 2);
            let y = px(frame.dpi, r.1 + r.3 / 2);
            Some((i, ((y << 16) | x) as isize))
        });
        let Some((i, at)) = shot else {
            return false;
        };
        self.focused = Some(i);
        for code in [VK_RETURN, VK_SPACE] {
            if !self.key(&MSG {
                message: WM_KEYDOWN,
                hwnd: self.hwnd,
                wParam: code as usize,
                lParam: 1 << 30,
                ..Default::default()
            }) || resolve(&self.snapshot, a).is_none()
            {
                return false;
            }
        }
        // Simulate the client resolving A and immediately issuing B in
        // the same thread, at the same coordinates. B is local to this test.
        let original = self.snapshot.clone();
        let Some(index) = sessions(&original).iter().position(|r| target(r) == *a) else {
            return false;
        };
        let row = &mut self.snapshot["sessions"][index];
        row["request"] = json!("demo-next");
        let b = target(row);
        self.reveal_prompt(&original);
        self.refresh();
        self.mouse(&MSG {
            message: WM_LBUTTONDOWN,
            hwnd: self.hwnd,
            lParam: at,
            ..Default::default()
        });
        if self.press.is_some() || self.page != Page::Detail(b.clone()) {
            return false;
        }
        self.smoke_ready();
        if !VIEW.with(|v| {
            v.borrow()
                .hits
                .iter()
                .any(|(_, c)| *c == Cmd::Approve(b.clone(), true))
        }) {
            return false;
        }
        let row = &mut self.snapshot["sessions"][index];
        row["deadlineMs"] = json!(wall_ms());
        row["detail"] = json!(format!("{}最后一项", "核对参数\n".repeat(500)));
        self.refresh();
        if !read_text(self.detail).ends_with("最后一项")
            || VIEW.with(|v| {
                v.borrow()
                    .hits
                    .iter()
                    .any(|(_, c)| matches!(c, Cmd::Approve(..) | Cmd::ReturnNative(_)))
            })
        {
            return false;
        }
        SendMessageW(self.detail, EM_LINESCROLL, 0, 8);
        let top = SendMessageW(self.detail, EM_GETFIRSTVISIBLELINE, 0, 0);
        self.refresh();
        if top <= 0 || SendMessageW(self.detail, EM_GETFIRSTVISIBLELINE, 0, 0) != top {
            return false;
        }
        let old = std::mem::replace(&mut self.snapshot, original);
        self.reveal_prompt(&old);
        self.refresh();
        self.smoke_ready();
        self.page == Page::Detail(a.clone())
    }

    // CI exercises the actual native controls against isolated data, including
    // two equal project names, a hidden draft, readback, and a single approval.
    unsafe fn smoke_actions(&mut self) -> bool {
        if !self.demo() || !self.smoke_pet() {
            return false;
        }
        let find = |status: &str| {
            sessions(&self.snapshot)
                .iter()
                .find(|t| s(t, "status") == status)
                .map(target)
        };
        let (Some(q), Some(a)) = (find("question"), find("approval")) else {
            return false;
        };
        self.act(Cmd::Fold);
        if !VIEW.with(|v| v.borrow().smoke_named(self.hwnd, "agenthub-pill.bmp")) {
            return false;
        }
        // Validate input-free, nonactivating hover previews on each docking edge.
        let old_dock = self.dock;
        self.preview = Some("Codex");
        for dock in [Dock::Free, Dock::Top, Dock::Left, Dock::Right] {
            self.dock = dock;
            let tip = self.layout(144);
            if tip.panel.is_none()
                || tip.input.is_some()
                || tip.detail.is_some()
                || tip.hits.iter().any(|(a, _)| {
                    a.0 < 0 || a.1 < 0 || a.0 + a.2 > tip.width || a.1 + a.3 > tip.height
                })
            {
                return false;
            }
        }
        self.dock = old_dock;
        self.preview = None;
        // Fictional observed session, never passed to the bridge. Exercise the
        // exact detail composer, including native edits, without contacting a CLI.
        let mut history = Vec::new();
        for (idx, (user, agent)) in [
            (
                "帮我核对这两期影像的时间。",
                "第一期为 6 月 18 日，第二期为 9 月 20 日。",
            ),
            (
                "两期的覆盖范围一致吗？",
                "西北角有少量缺失，建议按共同覆盖区域统计。",
            ),
            (
                "把云层和阴影也过滤掉。",
                "已排除云层及阴影，剩余有效区域 42.6 平方公里。",
            ),
            (
                "哪里变化最明显？",
                "西岸和北侧河口变化明显。北侧连续斑块面积最大。",
            ),
            (
                "能按区域汇总一下吗？",
                "## 水面变化汇总\n- 西岸新增 **0.7 km²**\n- 北侧河口新增 **1.2 km²**\n\n已整理为 \x60湖区变化.md\x60。",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let stamp = 1800000000u64 + idx as u64 * 120;
            history.push(json!({"role":"user","text":user,"at":stamp}));
            history.push(json!({"role":"assistant","text":agent,"at":stamp+45,"md":agenthub::markdown(agent)}));
        }
        let sample = json!({
            "id":"display-only","agent":"Antigravity","project":"湖区变化监测","title":"两期影像的水面变化",
            "cwd":"","sourceId":"antigravity:01234567-89ab-4cde-8000-000000000001",
            "status":"done","summary":"本轮已结束","agyOrigin":"app",
            "canReply":false,"canText":false,"readonly":true,"verified":false,"relay":"agyUnsupported",
            "request":"display-only","options":[],"history":history,"historyMore":true,"historyLimit":32,
            "replyHint":"桌面会话可在此回看，复制草稿到原窗口或开新对话。"
        });
        let shown = Page::Detail(target(&sample));
        let Some(rows) = self.snapshot["sessions"].as_array_mut() else {
            return false;
        };
        rows.push(sample);
        self.page(shown.clone());
        self.refresh();
        if self.bound.as_ref() != Some(&shown)
            || self.chat_target.is_none()
            || self.rendered.is_some()
        {
            return false;
        }
        let example = "把变化最明显的区域标在地图上。";
        SetWindowTextW(self.input, wide(example).as_ptr());
        let end = self.chat.first();
        self.chat.scroll(-4);
        let earlier = self.chat.first();
        if end <= 0 || earlier >= end {
            return false;
        }
        self.refresh();
        if self.chat.first() != earlier || read_text(self.input) != example {
            return false;
        }
        self.chat.bottom();
        let actions = self.layout(self.dpi);
        if actions
            .hits
            .iter()
            .any(|(_, c)| matches!(c, Cmd::New | Cmd::Project(_) | Cmd::WithContext(_)))
        {
            return false;
        }
        for action in ["copy", "latest", "earlier"] {
            let exists = actions.hits.iter().any(|(_, cmd)| {
                matches!(
                    (action, cmd),
                    ("copy", Cmd::CopyDraft(_))
                        | ("latest", Cmd::Latest(_))
                        | ("earlier", Cmd::LoadEarlier(_))
                )
            });
            if !exists {
                return false;
            }
        }
        if self.chat.first() <= earlier {
            return false;
        }
        // Switch the same in-memory conversation to a verified desktop target.
        // Inspect controls without submitting, saving files or touching the clipboard.
        let Some(sample) = self.snapshot["sessions"]
            .as_array_mut()
            .and_then(|rows| rows.last_mut())
        else {
            return false;
        };
        sample["relay"] = json!("desktop");
        sample["verified"] = json!(true);
        sample["canReply"] = json!(true);
        sample["canText"] = json!(true);
        sample["readonly"] = json!(false);
        sample["sessionId"] = json!("01234567-89ab-4cde-8000-000000000001");
        sample["replyHint"] = json!("将发送到原 Antigravity App 对话。");
        self.chat.source = true;
        self.refresh();
        // Rich Edit's reported length may count CR while WM_GETTEXT
        // returns CRLF. Give this small fixture ample space for both.
        let read_fixture = |hwnd| {
            let mut buf = [0u16; 4096];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        };
        let raw = read_fixture(self.chat.hwnd);
        self.chat.source = false;
        self.refresh();
        self.chat.bottom();
        let formatted = read_fixture(self.chat.hwnd);
        if !raw.contains("**0.7")
            || formatted.contains("**0.7")
            || !formatted.contains("水面变化汇总")
            || read_text(self.input) != example
        {
            return false;
        }
        let actions = self.layout(self.dpi);
        for action in ["source", "copy", "save", "send"] {
            if !actions.hits.iter().any(|(_, cmd)| {
                matches!(
                    (action, cmd),
                    ("source", Cmd::Markdown(_, true))
                        | ("copy", Cmd::Export(_, false))
                        | ("save", Cmd::Export(_, true))
                        | ("send", Cmd::Send(_))
                )
            }) {
                return false;
            }
        }
        if !VIEW.with(|v| v.borrow().smoke_named(self.hwnd, "agenthub-detail.bmp")) {
            return false;
        }
        self.bound = None;
        self.page = Page::Tasks;
        self.snapshot();
        let empty = json!({"sessions":[],"demo":true});
        self.quiet = true;
        self.reveal_prompt(&empty);
        self.quiet = false;
        if self.page != Page::Tasks {
            return false;
        }
        let mut prior = self.snapshot.clone();
        prior["sessions"]
            .as_array_mut()
            .unwrap()
            .retain(|v| target(v) != q);
        self.reveal_prompt(&prior);
        if self.page != Page::Detail(q.clone()) {
            return false;
        }
        self.refresh();
        if self.rendered.is_none() || self.bound.is_none() {
            return false;
        }
        // The chosen row must remain bound to the original nonce and retain
        // the custom draft when the user returns to the text form.
        SetWindowTextW(self.input, wide("自己的选项").as_ptr());
        let h = self.hwnd;
        let key = |code: u16| MSG {
            message: WM_KEYDOWN,
            wParam: code as usize,
            hwnd: h,
            ..Default::default()
        };
        let right = key(VK_2);
        if !self.prompt_key(&right, VK_2, false) || self.choice != Some(1) || self.bound.is_some() {
            return false;
        }
        self.smoke_ready();
        let mut held = key(VK_RETURN);
        held.lParam = 1 << 30;
        if !self.prompt_key(&held, VK_RETURN, false) || resolve(&self.snapshot, &q).is_none() {
            return false;
        }
        if !VIEW.with(|v| v.borrow().smoke_named(self.hwnd, "agenthub-question.bmp")) {
            return false;
        }
        self.act(Cmd::NextPrompt(q.clone()));
        if self.page != Page::Detail(a.clone()) {
            return false;
        }
        self.act(Cmd::NextPrompt(a.clone()));
        if self.page != Page::Detail(q.clone()) || read_text(self.input) != "自己的选项" {
            return false;
        }
        let stale = Target {
            id: q.id.clone(),
            request: "expired".into(),
        };
        self.act(Cmd::Skip(stale));
        if self.error.is_empty() || resolve(&self.snapshot, &q).is_none() {
            return false;
        }
        self.act(Cmd::Open(q.clone()));
        let draft = "先重试 3 次，仍然失败就记录图幅编号。";
        SetWindowTextW(self.input, wide(draft).as_ptr());
        self.act(Cmd::Fold);
        if self.expanded || resolve(&self.snapshot, &q).is_none() {
            return false;
        }
        self.act(Cmd::Fold);
        self.update(true);
        if read_text(self.input) != draft {
            return false;
        }
        self.act(Cmd::Usage);
        if !self.smoke_usage() {
            return false;
        }
        self.act(Cmd::Open(q.clone()));
        if read_text(self.input) != draft {
            return false;
        }
        self.smoke_ready();
        self.act(Cmd::Send(Page::Detail(q.clone())));
        if !self.error.is_empty()
            || resolve(&self.snapshot, &q).is_some()
            || self.page != Page::Detail(a.clone())
        {
            return false;
        }
        if !self.smoke_approval(&a) {
            return false;
        }
        let changed = "注入的过期请求";
        SetWindowTextW(self.detail, wide(changed).as_ptr());
        self.act(Cmd::Approve(a.clone(), true));
        if self.error.is_empty() || resolve(&self.snapshot, &a).is_none() {
            return false;
        }
        self.detail_value.clear();
        self.refresh();
        self.act(Cmd::Approve(a.clone(), false));
        self.error.is_empty() && resolve(&self.snapshot, &a).is_none()
    }
    unsafe fn popup(&mut self) {
        let menu = CreatePopupMenu();
        let p = cursor();
        let commands = [
            ("显示会话", Cmd::Tab(0)),
            ("查看用量", Cmd::Usage),
            ("悬浮窗设置", Cmd::Settings),
            (
                if self.pet_on {
                    "隐藏桌宠"
                } else {
                    "显示桌宠"
                },
                Cmd::Pet,
            ),
            (
                if self.quiet {
                    "启用通知"
                } else {
                    "静音通知"
                },
                Cmd::Quiet,
            ),
            ("自由悬浮", Cmd::Dock(Dock::Free)),
            ("顶部吸附", Cmd::Dock(Dock::Top)),
            ("左侧停靠", Cmd::Dock(Dock::Left)),
            ("右侧停靠", Cmd::Dock(Dock::Right)),
            ("最小化到托盘", Cmd::Hide),
            ("退出 AgentHub", Cmd::Quit),
        ];
        for (i, (text, _)) in commands.iter().enumerate() {
            AppendMenuW(menu, MF_STRING, i + 1, wide(text).as_ptr());
        }
        SetForegroundWindow(self.hwnd);
        let i = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            p.x,
            p.y,
            0,
            self.hwnd,
            null(),
        );
        DestroyMenu(menu);
        if i > 0 {
            if let Some((_, cmd)) = commands.get(i as usize - 1) {
                self.act(cmd.clone());
            }
        }
    }
    unsafe fn alert_open(&mut self, notify: bool) {
        let key = if notify {
            self.balloon.clone()
        } else {
            first_pending(&self.snapshot)
        };
        // A passive log view should not hide a real request when the pet
        // is clicked. Preserve an explicitly selected card or an editor.
        let live = key
            .as_ref()
            .and_then(|k| resolve(&self.snapshot, k))
            .is_some_and(actionable);
        let draft = self.drafts.contains_key(&self.page)
            || self.bound.as_ref() == Some(&self.page) && !read_text(self.input).is_empty();
        let stay = match &self.page {
            Page::Start(_) | Page::Project(..) => self.expanded || draft,
            Page::Detail(k) => resolve(&self.snapshot, k)
                .is_some_and(|row| draft || self.expanded && (actionable(row) || !live)),
            _ => false,
        };
        if stay {
            self.hidden = false;
            self.pinned = true;
            self.expanded = true;
            self.refresh();
        } else {
            let cmd = key
                .filter(|k| resolve(&self.snapshot, k).is_some())
                .map_or(Cmd::Tab(0), Cmd::Open);
            self.act(cmd);
        }
        SetForegroundWindow(self.hwnd);
    }
    unsafe fn mouse(&mut self, m: &MSG) -> bool {
        let (x, y) = (m.lParam as i16 as i32, (m.lParam >> 16) as i16 as i32);
        let pet = m.hwnd == self.pet;
        let hit = || {
            VIEW.with(|v| {
                let frame = v.borrow();
                frame.at(x, y).map(|i| frame.hits[i].1.clone())
            })
        };
        match m.message {
            WM_LBUTTONDOWN => {
                let c = if pet {
                    self.wake_pet();
                    Cmd::Toggle
                } else if let Some(c) = hit() {
                    c
                } else {
                    return true;
                };
                self.focused = None;
                self.press = Some(Press {
                    point: cursor(),
                    origin: bounds(m.hwnd),
                    cmd: c,
                    drag: false,
                    draggable: pet
                        || VIEW.with(|view| {
                            let f = view.borrow();
                            f.dpi > 0 && f.strip.contains(x * 96 / f.dpi, y * 96 / f.dpi)
                        }),
                    hwnd: m.hwnd,
                });
                SetCapture(m.hwnd);
            }
            WM_MOUSEMOVE => {
                if let Some(p) = self.press.as_mut() {
                    if GetCapture() != p.hwnd {
                        self.press = None;
                        return true;
                    }
                    let at = cursor();
                    let dx = at.x - p.point.x;
                    let dy = at.y - p.point.y;
                    if p.draggable && (dx.abs() + dy.abs() >= px(self.dpi, 5) || p.drag) {
                        p.drag = true;
                        SetWindowPos(
                            m.hwnd,
                            HWND_TOPMOST,
                            p.origin.left + dx,
                            p.origin.top + dy,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                } else if !pet {
                    KillTimer(self.hwnd, AUTO_CLOSE);
                    let mut tm = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE | TME_HOVER,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 210,
                    };
                    TrackMouseEvent(&mut tm);
                    if self.preview.is_some() {
                        match hit() {
                            Some(Cmd::Meter(name)) if self.preview != Some(name) => {
                                self.preview = Some(name);
                                self.refresh();
                            }
                            Some(Cmd::Meter(_)) => {}
                            _ if self.expanded => {
                                self.preview = None;
                                self.refresh();
                            }
                            _ => {}
                        }
                    }
                    VIEW.with(|v| {
                        let mut frame = v.borrow_mut();
                        let h = frame.at(x, y);
                        if h != frame.hover {
                            frame.hover = h;
                            invalidate(self.hwnd);
                        }
                    });
                }
            }
            WM_LBUTTONUP => {
                let Some(p) = self.press.take() else {
                    return true;
                };
                ReleaseCapture();
                if p.drag {
                    let pos = bounds(p.hwnd);
                    let at = cursor();
                    let r = work(at);
                    if pet {
                        self.pet_frame = None;
                        self.pet_pos = POINT {
                            x: pos.left,
                            y: pos.top,
                        };
                    } else {
                        self.position = POINT {
                            x: (pos.left + pos.right) / 2,
                            y: pos.top,
                        };
                        self.dock = if at.y <= r.top + 24 {
                            Dock::Top
                        } else if at.x <= r.left + 24 {
                            Dock::Left
                        } else if at.x >= r.right - 24 {
                            Dock::Right
                        } else {
                            Dock::Free
                        };
                    }
                    self.preview = None;
                    self.refresh();
                } else if pet {
                    self.alert_open(false)
                } else if hit() == Some(p.cmd.clone()) {
                    self.act(p.cmd);
                }
            }
            WM_MOUSEHOVER if !pet && self.press.is_none() => {
                // Hover does not grab focus or expose a previous draft.
                if let Some(Cmd::Meter(name)) = hit() {
                    if self.preview != Some(name) {
                        self.preview = Some(name);
                        self.refresh();
                    }
                } else if !self.expanded && matches!(hit(), Some(Cmd::Tab(_) | Cmd::Toggle)) {
                    self.preview = None;
                    self.page = Page::Tasks;
                    self.expanded = true;
                    self.pinned = false;
                    self.refresh();
                }
            }
            WM_MOUSELEAVE if !pet => {
                VIEW.with(|v| v.borrow_mut().hover = None);
                invalidate(self.hwnd);
                if self.preview.is_some() && self.expanded {
                    self.preview = None;
                    self.refresh();
                }
                if self.press.is_none()
                    && (self.preview.is_some()
                        || (self.expanded
                            && !self.pinned
                            && matches!(self.page, Page::Tasks | Page::Usage)))
                {
                    SetTimer(self.hwnd, AUTO_CLOSE, 340, None);
                }
            }
            WM_MOUSEWHEEL if !pet && self.page == Page::Tasks => {
                self.act(Cmd::Scroll(((m.wParam >> 16) as i16) < 0));
            }
            _ => return false,
        }
        true
    }
    unsafe fn prompt_key(&mut self, m: &MSG, key: u16, ctrl: bool) -> bool {
        let Page::Detail(target) = &self.page else {
            return false;
        };
        if self.hidden || !self.expanded || self.reading {
            return false;
        }
        let Some(row) = resolve(&self.snapshot, target).filter(|r| actionable(r)) else {
            return false;
        };
        let repeated = m.lParam & (1 << 30) != 0;
        if key == VK_ESCAPE {
            if !repeated {
                self.act(Cmd::Fold);
            }
            return true;
        }
        // Only a deliberate click or keyboard activation of a focused
        // approval button can accept a tool operation. No global hotkeys.
        if row["status"] != "question"
            || m.hwnd != self.hwnd
            || ctrl
            || GetKeyState(VK_MENU as i32) < 0
        {
            return false;
        }
        let count = choices(row).len();
        let index = match key {
            VK_1..=VK_9 => Some((key - VK_1) as usize),
            VK_NUMPAD1..=VK_NUMPAD9 => Some((key - VK_NUMPAD1) as usize),
            VK_UP if count > 0 => Some(self.choice.map_or(count - 1, |i| (i + count - 1) % count)),
            VK_DOWN if count > 0 => Some(self.choice.map_or(0, |i| (i + 1) % count)),
            VK_RETURN if self.focused.is_none() && self.choice.is_some() => {
                if !repeated {
                    self.act(Cmd::Send(self.page.clone()));
                }
                return true;
            }
            _ => None,
        };
        if let Some(i) = index {
            if !repeated || matches!(key, VK_UP | VK_DOWN) {
                if i < count {
                    self.act(Cmd::Choose(target.clone(), i));
                } else if i == count && can_edit(row) {
                    self.act(Cmd::Other(target.clone()));
                }
            }
            return true;
        }
        false
    }

    unsafe fn key(&mut self, m: &MSG) -> bool {
        let key = m.wParam as u16;
        let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
        if self.prompt_key(m, key, ctrl) {
            return true;
        }
        if ctrl && key == VK_A && [self.chat.hwnd, self.input, self.detail].contains(&m.hwnd) {
            SendMessageW(m.hwnd, EM_SETSEL, 0, -1);
            return true;
        }
        if self.chat_target.is_some() {
            match key {
                VK_PRIOR | VK_NEXT => {
                    self.chat.scroll(if key == VK_PRIOR { -9 } else { 9 });
                    return true;
                }
                VK_END if ctrl && m.hwnd != self.input => {
                    self.chat.bottom();
                    return true;
                }
                _ => {}
            }
        }
        if key == VK_ESCAPE {
            if self.page != Page::Tasks {
                self.act(Cmd::Back)
            } else {
                self.pinned = true;
                self.act(Cmd::Toggle);
            }
            return true;
        }
        if ctrl && key == VK_N && !self.demo() {
            self.act(Cmd::New);
            return true;
        }
        if ctrl && key == VK_U {
            self.act(Cmd::Usage);
            return true;
        }
        if ctrl && key == VK_R && self.page == Page::Usage {
            self.act(Cmd::Refresh(None));
            return true;
        }
        if m.hwnd == self.input && key == VK_RETURN && ctrl {
            if m.lParam & (1 << 30) == 0 {
                if let Page::Detail(k) = &self.page {
                    if let Some(t) = resolve(&self.snapshot, k) {
                        if matches!(s(t, "relay"), "verify" | "agyCheck") {
                            self.act(Cmd::Verify(k.clone()));
                            return true;
                        }
                        if local_composer(t) && !can_edit(t) {
                            self.error = "原会话未连接。草稿已保留，可复制到原窗口。".into();
                            self.refresh();
                            return true;
                        }
                    }
                }
                self.act(Cmd::Send(self.page.clone()))
            }
            return true;
        }
        if key == VK_TAB {
            let backwards = GetKeyState(VK_SHIFT as i32) < 0;
            let (count, input, detail) = VIEW.with(|v| {
                let f = v.borrow();
                (
                    f.hits.len(),
                    f.input.is_some(),
                    f.detail.is_some() || f.chat.is_some(),
                )
            });
            let len = count + usize::from(detail) + usize::from(input);
            if len == 0 {
                return true;
            }
            let idx = if m.hwnd == self.input {
                Some(len - 1)
            } else if m.hwnd == self.detail || m.hwnd == self.chat.hwnd {
                Some(count)
            } else {
                self.focused
            };
            let next = if backwards {
                (idx.unwrap_or(0) + len - 1) % len
            } else {
                idx.map_or(0, |i| (i + 1) % len)
            };
            self.focused = (next < count).then_some(next);
            SetFocus(if next < count {
                self.hwnd
            } else if next == count && detail {
                if self.chat_target.is_some() {
                    self.chat.hwnd
                } else {
                    self.detail
                }
            } else {
                self.input
            });
            VIEW.with(|v| v.borrow_mut().focus = self.focused);
            invalidate(self.hwnd);
            return true;
        }
        if m.hwnd == self.hwnd && (key == VK_SPACE || key == VK_RETURN) {
            if let Some(i) = self.focused {
                let cmd = VIEW.with(|v| v.borrow().hits.get(i).map(|(_, c)| c.clone()));
                if let Some(c) = cmd {
                    if m.lParam & (1 << 30) == 0 {
                        self.act(c);
                    }
                }
                return true;
            }
        }
        false
    }
    unsafe fn handle(&mut self, m: &MSG) -> bool {
        if self.motion.panel.moving() && self.block_during_motion(m) {
            return true;
        }
        match m.message {
            CHANGE => self.update(m.wParam == 0),
            TRAY => match m.lParam as u32 {
                WM_LBUTTONUP | NIN_SELECT => self.alert_open(false),
                NIN_BALLOONUSERCLICK => self.alert_open(true),
                WM_RBUTTONUP | WM_CONTEXTMENU => self.popup(),
                _ => {}
            },
            REOPEN => self.alert_open(false),
            TRAY_LOST => {
                self.tray(NIM_ADD, None);
                self.refresh();
            }
            REFLOW => {
                self.motion.system_settings();
                if self.press.is_none() {
                    self.refresh()
                }
            }
            HIDE => self.act(Cmd::Hide),
            POPUP => self.popup(),
            WM_KEYDOWN => return self.key(m),
            WM_MOUSEWHEEL
                if m.hwnd == self.input
                    || m.hwnd == self.detail
                    || m.hwnd == self.chat.hwnd
                    || (m.hwnd == self.hwnd
                        && (self.rendered.is_some() || self.chat_target.is_some())) =>
            {
                let lines = wheel_lines(&mut self.delta, (m.wParam >> 16) as i16);
                if lines != 0 {
                    if self.chat_target.is_some()
                        && (m.hwnd != self.input
                            || PtInRect(&bounds(self.chat.hwnd), cursor()) != 0)
                    {
                        self.chat.scroll(lines);
                    } else {
                        let ctrl = if m.hwnd == self.input {
                            self.input
                        } else {
                            self.detail
                        };
                        SendMessageW(ctrl, EM_LINESCROLL, 0, lines as isize);
                    }
                }
            }
            WM_TIMER if m.hwnd == self.hwnd && m.wParam == PROMPT_TICK => self.refresh(),
            WM_TIMER if m.hwnd == self.hwnd && m.wParam == COPY_ACK => {
                KillTimer(self.hwnd, COPY_ACK);
                if self.feedback.is_some() {
                    self.feedback = None;
                    self.refresh();
                }
            }
            WM_TIMER if m.hwnd == self.hwnd && m.wParam == AUTO_CLOSE => {
                KillTimer(self.hwnd, AUTO_CLOSE);
                let mut at = cursor();
                ScreenToClient(self.hwnd, &mut at);
                let inside = VIEW.with(|v| {
                    let f = v.borrow();
                    let strip = f.strip.scaled(f.dpi);
                    let panel = f.panel.map(|a| a.scaled(f.dpi));
                    PtInRect(&strip, at) != 0 || panel.is_some_and(|r| PtInRect(&r, at) != 0)
                });
                if self.press.is_none()
                    && !inside
                    && (self.preview.is_some()
                        || (!self.pinned && matches!(self.page, Page::Tasks | Page::Usage)))
                {
                    self.preview = None;
                    self.expanded = false;
                    self.refresh();
                }
            }
            WM_TIMER if m.hwnd == self.hwnd && m.wParam == PET_ANIM => {
                self.draw_pet(true);
            }
            WM_TIMER if m.hwnd == self.hwnd && m.wParam == PANEL_ANIM => self.panel_tick(),
            WM_TIMER if m.hwnd == self.hwnd && m.wParam == QUOTA_EXPIRY => self.update(false),
            _ if m.hwnd == self.hwnd || m.hwnd == self.pet => return self.mouse(m),
            _ => return false,
        }
        true
    }
}

unsafe fn confirm(hwnd: HWND, text: &str) -> bool {
    MessageBoxW(
        hwnd,
        wide(text).as_ptr(),
        wide("AgentHub").as_ptr(),
        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
    ) == IDYES
}
unsafe fn place_child(h: HWND, a: Area, d: i32) {
    let r = a.scaled(d);
    SetWindowPos(
        h,
        null_mut(),
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
}
unsafe fn folder(hwnd: HWND) -> Option<String> {
    let mut name = [0u16; 260];
    let title = wide("选择会话的项目目录");
    let bi = BROWSEINFOW {
        hwndOwner: hwnd,
        pszDisplayName: name.as_mut_ptr(),
        lpszTitle: title.as_ptr(),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
        ..Default::default()
    };
    let pidl = SHBrowseForFolderW(&bi);
    if pidl.is_null() {
        return None;
    }
    let ok = SHGetPathFromIDListW(pidl, name.as_mut_ptr());
    CoTaskMemFree(pidl.cast());
    if ok == 0 {
        return None;
    }
    let end = name.iter().position(|&x| x == 0)?;
    String::from_utf16(&name[..end]).ok()
}
unsafe fn icon() -> HICON {
    let ico = include_bytes!("../assets/agenthub.ico");
    let u32_at = |i: usize| u32::from_le_bytes(ico[i..i + 4].try_into().unwrap()) as usize;
    let offset = u32_at(18);
    let size = u32_at(14);
    let h = CreateIconFromResourceEx(
        ico[offset..offset + size].as_ptr(),
        size as u32,
        1,
        0x30000,
        32,
        32,
        0,
    );
    if h.is_null() {
        LoadIconW(null_mut(), IDI_APPLICATION)
    } else {
        h
    }
}
unsafe fn create(smoke: bool) -> Option<App> {
    let class = wide("AgentHub.HUD.1");
    let instance = GetModuleHandleW(null());
    let icon = icon();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        hIcon: icon,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..Default::default()
    };
    if RegisterClassW(&wc) == 0 {
        return None;
    }
    let pos = cursor();
    let wa = work(pos);
    let popup = |title: &str, extra: u32| {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | extra,
            class.as_ptr(),
            wide(title).as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
            pos.x,
            pos.y,
            16,
            16,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    };
    let hwnd = popup("AgentHub", 0);
    let pet = popup("AgentHub 桌面宠物", WS_EX_LAYERED | WS_EX_NOACTIVATE);
    if hwnd.is_null() || pet.is_null() {
        return None;
    }
    SetWindowLongPtrW(pet, GWLP_USERDATA, 1);
    SetLayeredWindowAttributes(pet, rgb(KEY), 0, LWA_COLORKEY);
    let edit = |extra: i32, id: usize| {
        CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            null(),
            WS_CHILD | WS_TABSTOP | (ES_MULTILINE | ES_AUTOVSCROLL | extra) as u32,
            0,
            0,
            1,
            1,
            hwnd,
            id as HMENU,
            instance,
            null(),
        )
    };
    let input = edit(ES_WANTRETURN, 11);
    let detail = edit(ES_READONLY, 12);
    let chat = chat::Chat::create(hwnd);
    if input.is_null() || detail.is_null() || chat.hwnd.is_null() {
        return None;
    }
    SendMessageW(input, EM_SETLIMITTEXT, 32768, 0);
    SendMessageW(detail, EM_SETLIMITTEXT, 2 * 1024 * 1024, 0);
    let snapshot = agenthub::request(json!({"op":"snapshot"}));
    let demo_launch = snapshot["demo"] == true;
    let mut app = App {
        hwnd,
        pet,
        input,
        detail,
        chat,
        chat_target: None,
        history_id: None,
        reading: false,
        feedback: None,
        awaiting: HashMap::new(),
        delta: 0,
        font: null_mut(),
        dpi: 0,
        icon,
        tray_ok: false,
        demo_launch,
        snapshot,
        error: String::new(),
        cwd: String::new(),
        page: Page::Tasks,
        drafts: HashMap::new(),
        bound: None,
        rendered: None,
        prompt_gate: PromptGate::default(),
        detail_value: String::new(),
        choice: None,
        choice_base: 0,
        dock: Dock::Free,
        tab: 0,
        preview: None,
        expanded: true,
        pinned: true,
        offset: 0,
        quiet: false,
        pet_on: demo_launch && !smoke,
        pet_frame: None,
        motion: motion::Motion::new(hwnd, smoke),
        hidden: false,
        press: None,
        position: POINT {
            x: (wa.left + wa.right) / 2,
            y: wa.top + 36,
        },
        pet_pos: POINT {
            x: wa.right - 180,
            y: wa.bottom - 198,
        },
        balloon: None,
        focused: None,
    };
    let handle = hwnd as usize;
    agenthub::set_waker(move || {
        if !PENDING.swap(true, Ordering::AcqRel) {
            PostMessageW(handle as HWND, CHANGE, 0, 0);
        }
    });
    TASKBAR.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
    if !smoke {
        if !demo_launch {
            app.operation(json!({"op":"init"}));
            if let Err(error) = agenthub::listen() {
                app.error = format!("本机通信服务未开启 · {error}");
            }
        }
        app.tray(NIM_ADD, None);
    }
    app.snapshot();
    app.refresh();
    Some(app)
}

pub fn run() {
    unsafe {
        let smoke = std::env::args().any(|a| a == "--ui-smoke");
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let singleton = if smoke {
            null_mut()
        } else {
            let h = CreateMutexW(null(), 0, wide(r"Local\AgentHub.HUD.1").as_ptr());
            if !h.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
                let existing =
                    FindWindowW(wide("AgentHub.HUD.1").as_ptr(), wide("AgentHub").as_ptr());
                if !existing.is_null() {
                    PostMessageW(existing, REOPEN, 0, 0);
                }
                CloseHandle(h);
                return;
            }
            h
        };
        let com = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let Some(mut app) = create(smoke) else {
            if !smoke {
                MessageBoxW(
                    null_mut(),
                    wide("无法创建桌面窗口。").as_ptr(),
                    wide("AgentHub").as_ptr(),
                    MB_ICONERROR,
                );
            }
            std::process::exit(2)
        };
        if smoke {
            UpdateWindow(app.hwnd);
            let ok = VIEW.with(|v| v.borrow().smoke(app.hwnd));
            if !ok {
                std::process::exit(3)
            }
            if !app.smoke_actions() {
                std::process::exit(4)
            }
            DestroyWindow(app.hwnd);
        } else {
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if !app.handle(&msg) {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            app.tray(NIM_DELETE, None);
        }
        DestroyWindow(app.pet);
        DeleteObject(app.font);
        DestroyIcon(app.icon);
        if !singleton.is_null() {
            CloseHandle(singleton);
        }
        if com {
            CoUninitialize();
        }
    }
}
