//! Event-driven Win32 shell. Callbacks draw the last display list and defer
//! actions to the main loop. Only the latter owns the mutable view model.
#[track_caller]
fn smoke_failure() -> bool {
    eprintln!("UI check failed at {}", std::panic::Location::caller());
    false
}

mod attention;
mod chat;
mod document;
mod draw;
mod fold_checks;
mod glass;
mod kinetics;
mod layout;
mod list;
mod model;
mod motion;
mod notice;
mod outline;
mod outside;
mod preferences;
const LOST_FOCUS:u32=WM_APP+118;
const DRAFT_REFLOW:u32=WM_APP+119;
const TASK_SEARCH_CHANGED: u32 = WM_APP + 150;
mod scroll;
mod sliders;
use sliders::Slider;
mod tray;
mod taskbar;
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
        Threading::{CreateMutexW, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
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
const SETTLE_DONE:usize=0x5142;
const OUTSIDE_TICK:usize=79;
const FINISHED_CLOSE: usize = 66;
const AUTO_CLOSE: usize = 41;
const PET_ANIM: usize = 42;
const INBOX_ANIM: usize = 58;
const LIST_ANIM: usize = 59;
const SLOT_ANIM: usize = 60;
const STATE_DEBOUNCE: usize = 61;
const PANEL_ANIM: usize = 45;
const COPY_ACK: usize = 43;
const PROMPT_TICK: usize = 57;
const QUOTA_EXPIRY: usize = 44;
static PENDING: AtomicBool = AtomicBool::new(false);
thread_local! {
 static EDIT_LINES:Cell<i32>=const{Cell::new(1)};
 static EDIT_HAS_TEXT:Cell<bool>=const{Cell::new(false)};
 static EDIT_REVISION: Cell<u64> = const { Cell::new(0) };
 static COMPOSING: Cell<bool> = const { Cell::new(false) };
 static SEARCH_COMPOSING: Cell<bool> = const { Cell::new(false) };
 static VIEW:RefCell<Frame>=RefCell::new(Frame::default());
 static PET_VIEW:RefCell<Frame>=RefCell::new(Frame::default());
 static TASKBAR:Cell<u32>=const{Cell::new(0)};
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dock {
    Taskbar,
    Free,
    Top,
    Bottom,
    Left,
    Right,
}
#[derive(Clone, PartialEq, Eq, Hash)]
enum Page {
    Tasks,
    Settings,
    Appearance,
    Notifications,
    Display,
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
    Recheck(Target),
    CopyDiagnostic,
    LoadEarlier(Target),
    Latest(Target),
    HistoryView(Target),
    CopyDraft(Target),
    ZCopyBack(Target, Option<NativeLink>),
    ZEnableReview(Target),
    ZRemote,
    DetailMenu(Target),
    ChatAvatarMenu(Target),
    ChatAvatar(Target, chat::Avatar),
    Markdown(Target, bool),
    Export(Target, bool),
    Setup(&'static str),
    CopyPath,
    WithContext(Target),
    ReviewContext(Page, bool),
    Project(Target),
    Browse,
    ProjectFolder(String),
    Back,
    Usage,
    Meter(&'static str),
    SessionMeter(Target),
    Settings,
    TaskSearch,
    ClearTaskSearch,
    EndTaskSearch,
    Tab(u8),
    Group(GroupMode),
    Open(Target),
    Jump(NativeLink),
    Choose(Target, usize),
    Other(Target),
    Skip(Target),
    ReturnNative(Target),
    NextPrompt(Target),
    PreviousPrompt(Target),
    Connections,
    CopyCodexConfig,
    Approve(Target, bool),
    Send(Page),
    More,
    Notice(String),
    Quit,
    Hide,
    Dock(Dock),
    Pin,
    Pet,
    Appearance,
    Notifications,
    Display,
    Preference(&'static str, usize),
    Slider(Slider),
    AllAgents,
    Notification(&'static str),
    Effect(&'static str),
    PreviewSound,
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
    pan: Option<list::ListPan>,
    hwnd: HWND,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PetFrame {
    dpi: i32,
    x: i32,
    y: i32,
    count: u64,
    mood: usize,
    numbered: bool,
    sprite: (u8, u8),
    clip: Option<usize>,
    revision: u64,
}

struct App {
    hwnd: HWND,
    pet: HWND,
    input: HWND,
    search_edit: HWND,
    task_query: Option<String>,
    detail: HWND,
    chat: chat::Chat,
    chat_target: Option<Target>,
    history_id: Option<String>,
    reading: bool,
    feedback: Option<Feedback>,
    // Keep the submitted body out of the editor. Only an explicit failure
    // for this same destination can restore it, never the next snapshot.
    awaiting: HashMap<String, (String, String)>,
    checked_send: Option<CheckedSend>,
    reply_exit: Option<ReplyExit>,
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
    grouping: GroupMode,
    scope: Option<&'static str>,
    dismiss_at: Option<(Target, std::time::Instant)>,
    hover_exit: kinetics::HoverExit,
    outside_held:bool,
    watching_outside: bool,
    band: taskbar::Band,
    prefs: preferences::Preferences,
    alpha: u8,
    backdrop: glass::Backdrop,
    expanded: bool,
    pinned: bool,
    scroll: scroll::Scroll,
    task_order: HashMap<String, usize>,
    quiet: bool,
    settled:Vec<(std::time::Instant,Alert,bool)>,
    alerts: Alerts,
    pet_on: bool,
    pet_frame: Option<PetFrame>,
    motion: motion::Motion,
    attention: attention::Animation,
    hidden: bool,
    press: Option<Press>,
    position: POINT,
    pet_pos: POINT,
    notice: notice::Notice,
    balloon: Option<Target>,
    balloon_native: Option<NativeLink>,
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

// A desktop fallback only raises the application. No window title matching,
// command-line arguments, simulated keystrokes or automatic paste.
unsafe fn zcode_window_pid(hwnd: HWND) -> Option<u32> {
    let mut pid = 0;
    if IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null()
        || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0
        || GetWindowThreadProcessId(hwnd, &mut pid) == 0
    {
        return None;
    }
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if process.is_null() {
        return None;
    }
    let mut path = [0u16; 32768];
    let mut len = path.len() as u32;
    let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
    CloseHandle(process);
    if ok == 0 {
        return None;
    }
    let name = path[..len as usize].rsplit(|&c| c == b'\\' as u16).next()?;
    String::from_utf16_lossy(name).eq_ignore_ascii_case("ZCode.exe").then_some(pid)
}

unsafe fn switch_to_zcode() -> bool {
    type Candidate = Option<(HWND, u32)>;
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> i32 {
        if let Some(pid) = zcode_window_pid(hwnd) {
            // EnumWindows is synchronous. A second window aborts the enumeration.
            let found = &mut *(data as *mut Candidate);
            if found.is_some() { return 0; }
            *found = Some((hwnd, pid));
        }
        1
    }
    let mut found: Candidate = None;
    if EnumWindows(Some(collect), &mut found as *mut Candidate as LPARAM) == 0 {
        return false;
    }
    let Some((hwnd, pid)) = found else { return false };
    if zcode_window_pid(hwnd) != Some(pid) || IsWindowEnabled(hwnd) == 0 {
        return false;
    }
    if IsIconic(hwnd) != 0 && ShowWindowAsync(hwnd, SW_RESTORE) == 0 {
        return false;
    }
    SetForegroundWindow(hwnd) != 0
}

fn zcode_local_draft(row: &Value) -> bool {
    row["agent"] == "ZCode" && local_composer(row) && row["delivery"] != "pending"
        && !matches!(s(row, "relay"), "sending" | "queued" | "zHook")
        && matches!(s(row, "status"), "done" | "running" | "error")
        && !s(row, "id").is_empty()
        && s(row, "sourceId").strip_prefix("zcode:").is_some_and(|sid| {
            !sid.is_empty() && (s(row, "sessionId").is_empty() || row["sessionId"] == sid)
        })
}

fn zcode_draft_matches(shown: &Value, fresh: &Value, key: &Target) -> bool {
    if shown["demo"] == true || fresh["demo"] == true { return false; }
    let Some(old) = resolve(shown, key) else { return false };
    let Some(new) = resolve(fresh, key) else { return false };
    zcode_local_draft(old) && zcode_local_draft(new) && follows_thread(old, new)
}

#[test]
fn zcode_draft_actions_require_the_same_readonly_session() {
    let row = json!({"id":"task", "request":"", "status":"done", "readonly":true,
        "agent":"ZCode", "sourceId":"zcode:sess_a", "sessionId":"sess_a", "cwd":"C:/work"});
    let key = target(&row);
    let shown = json!({"demo":false, "sessions":[row]});
    assert!(zcode_draft_matches(&shown, &shown, &key));
    for (field, value) in [
        ("readonly", json!(false)), ("request", json!("next")), ("status", json!("approval")),
        ("status", json!("stale")), ("agent", json!("Codex")), ("cwd", json!("C:/other")),
        ("sourceId", json!("zcode:sess_b")), ("sessionId", json!("sess_b")),
        ("relay", json!("desktop")), ("relay", json!("zHook")), ("delivery", json!("pending")),
    ] {
        let mut fresh = shown.clone();
        fresh["sessions"][0][field] = value;
        assert!(!zcode_draft_matches(&shown, &fresh, &key), "{field}");
    }
    let mut demo = shown.clone();
    demo["demo"] = json!(true);
    assert!(!zcode_draft_matches(&shown, &demo, &key));
    assert!(!zcode_draft_matches(&demo, &shown, &key));
    assert!(!zcode_draft_matches(&shown, &json!({"sessions":[]}), &key));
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
unsafe fn redraw_panel(hwnd: HWND) {
    // Complete the buffered parent and native children in one paint pass.
    RedrawWindow(
        hwnd,
        null(),
        null_mut(),
        RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW | RDW_NOERASE,
    );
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

// EM_SETCUEBANNER only works on single-line EDIT controls. Keep the multiline
// cue out of the text, clipboard, undo stack and draft revisions entirely.
unsafe fn visible_reply_hint(hwnd: HWND) -> Option<String> {
    if COMPOSING.get() || GetWindowTextLengthW(hwnd) != 0 {
        return None;
    }
    VIEW.with(|v| {
        let frame = v.try_borrow().ok()?;
        (!frame.reply_hint.is_empty()).then(|| frame.reply_hint.clone())
    })
}

unsafe fn paint_reply_hint(hwnd: HWND, dc: HDC, hint: &str) {
    use windows_sys::Win32::UI::Controls::EM_GETRECT;
    let mut area = RECT::default();
    SendMessageW(hwnd, EM_GETRECT, 0, (&mut area as *mut RECT) as isize);
    let font = SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT;
    let saved = SaveDC(dc);
    if saved == 0 { return; }
    SelectObject(dc, font);
    SetBkColor(dc, rgb(draw::themed(CHAT_INPUT)));
    SetTextColor(dc, rgb(draw::themed(MUTED)));
    // Leave the empty editor's insertion caret unobstructed while focused.
    area.left += (area.bottom - area.top).clamp(12, 42) / 14;
    DrawTextW(dc, wide(hint).as_mut_ptr(), -1, &mut area,
        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
    RestoreDC(dc, saved);
}

// No borrowed App in a Win32 callback. Modal folder pickers, tray menus and
// standard EDIT controls can dispatch nested synchronous messages.
// IME start/end are often sent synchronously to the edit control. The
// message pump alone cannot reliably tell a candidate selection from Send.
unsafe extern "system" fn reply_edit(
    hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize,
) -> LRESULT {
    match msg {
        WM_IME_STARTCOMPOSITION => {
            COMPOSING.set(true);
            InvalidateRect(hwnd, null(), 1);
        }
        WM_IME_ENDCOMPOSITION | WM_KILLFOCUS if COMPOSING.replace(false) => {
            InvalidateRect(hwnd, null(), 1);
        }
        _ => {}
    }
    let result = DefSubclassProc(hwnd, msg, w, l);
    if matches!(msg, WM_PAINT | WM_PRINTCLIENT) {
        if let Some(hint) = visible_reply_hint(hwnd) {
            let live = msg == WM_PAINT && w == 0;
            let dc = if live { GetDC(hwnd) } else { w as HDC };
            if !dc.is_null() {
                paint_reply_hint(hwnd, dc, &hint);
                if live { ReleaseDC(hwnd, dc); }
            }
        }
    }
    result
}

// Keep the IME candidate window and the search text independent from the
// reply control. Never resize the list while composing uncommitted text.
unsafe extern "system" fn search_subclass(
    hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize,
) -> LRESULT {
    match msg {
        WM_IME_STARTCOMPOSITION => SEARCH_COMPOSING.set(true),
        WM_IME_ENDCOMPOSITION | WM_KILLFOCUS if SEARCH_COMPOSING.replace(false) => {
            PostMessageW(GetParent(hwnd), TASK_SEARCH_CHANGED, 0, 0);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, w, l)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let pet = is_pet(hwnd);
    match msg {
        WM_CAPTURECHANGED if !pet => { PostMessageW(hwnd, sliders::LOST_CAPTURE, 0, 0); 0 }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let view = if pet { &PET_VIEW } else { &VIEW };
            view.with(|v| {
                if let Ok(frame) = v.try_borrow() {
                    frame.paint(hwnd, pet);
                }
            });
            0
        }
        WM_COMMAND if !pet && w & 0xffff == 14 && (w >> 16) == 0x0300 && l != 0 => {
            if !SEARCH_COMPOSING.get() {
                PostMessageW(hwnd, TASK_SEARCH_CHANGED, 0, 0);
            }
            0
        }
        WM_COMMAND if !pet && w & 0xffff == 11 && (w >> 16) == 0x0300 && l != 0 => {
            EDIT_REVISION.set(EDIT_REVISION.get().wrapping_add(1));
            // EN_CHANGE may be delivered during refresh. Defer geometry changes.
            let lines = edit_lines(l as HWND);
            let filled = !read_text(l as HWND).trim().is_empty();
            let changed = EDIT_HAS_TEXT.replace(filled) != filled;
            if changed {
                // EDIT can invalidate just one character when typing starts.
                InvalidateRect(l as HWND, null(), 1);
            }
            if EDIT_LINES.replace(lines) != lines || changed {
                PostMessageW(hwnd, DRAFT_REFLOW, 0, 0);
            }
            0
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let dc = w as HDC;
            SetTextColor(dc, rgb(draw::themed(WHITE)));
            let bg = rgb(draw::themed(match GetDlgCtrlID(l as HWND) {
                11 if VIEW.with(|v| v.try_borrow().is_ok_and(|f| !f.reply_hint.is_empty())) => CHAT_INPUT,
                11 | 14 => INPUT,
                13 => CHAT_BASE,
                _ => TILE,
            }));
            SetBkColor(dc, bg);
            SetDCBrushColor(dc, bg);
            GetStockObject(DC_BRUSH) as _
        }
        WM_ACTIVATEAPP if !pet && w==0 => {
            PostMessageW(hwnd,LOST_FOCUS,0,0);
            0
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
        WM_SETCURSOR if w as HWND == hwnd && l as u16 == HTCLIENT as u16 => {
            // Windows asks for the cursor before delivering WM_MOUSEMOVE.
            // Hit-test this point instead of using the previous row's hover.
            let hot = pet || VIEW.with(|v| {
                let mut pt = cursor();
                ScreenToClient(hwnd, &mut pt) != 0
                    && v.try_borrow().is_ok_and(|f| f.at(pt.x, pt.y).is_some())
            });
            SetCursor(LoadCursorW(
                null_mut(),
                if hot { IDC_HAND } else { IDC_ARROW },
            ));
            1
        }
        TRAY if !pet => {
            if let Some(action) = tray::command(w, l) {
                PostMessageW(hwnd, action, 0, 0);
            }
            0
        }
        WM_CONTEXTMENU => {
            PostMessageW(hwnd, POPUP, 1, 0);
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

unsafe fn edit_lines(hwnd: HWND) -> i32 {
    (SendMessageW(hwnd, windows_sys::Win32::UI::Controls::EM_GETLINECOUNT, 0, 0) as i32).clamp(1, 4)
}

impl App {
    fn chat_avatar(&self) -> chat::Avatar {
        chat::Avatar::from_setting(self.prefs.values[6])
    }

    fn has_draft(&self) -> bool {
        if self.bound.as_ref() == Some(&self.page) {
            // This is the actual native draft, which can be newer than the saved copy.
            unsafe { !read_text(self.input).trim().is_empty() }
        } else {
            self.drafts.get(&self.page).is_some_and(|text| !text.trim().is_empty())
        }
    }
    fn draft_lines(&self) -> i32 {
        if self.bound.as_ref() == Some(&self.page) {
            // SAFETY: the app owns this EDIT and all layout calls are on its UI thread.
            unsafe { edit_lines(self.input) }
        } else {
            self.drafts.get(&self.page).map_or(1, |s|s.lines().count().clamp(1,4) as i32)
        }
    }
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
            uID: tray::ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: self.icon,
            ..Default::default()
        };
        caption(&mut n.szTip, "AgentHub · 单击展开，右键查看菜单");
        if let Some(text) = info {
            n.uFlags |= NIF_INFO;
            n.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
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
        if !self.prefs.smoke && playback::select_character(&self.snapshot) && !draw::has_sheet() {
            playback::load(None, None, false);
            self.pet_frame = None;
        }
        self.arm_expiry();
        // Keep the open transcript attached to a unique conversation across
        // nonce and turn changes. Pending decisions never inherit its input.
        if before["demo"] != self.snapshot["demo"] {
            self.awaiting.clear();
            self.reply_exit = None;
            self.checked_send = None;
            return before;
        }
        for old in sessions(&before) {
            let old_page = Page::Detail(target(old));
            let id = s(old, "id");
            if self.page != old_page && !self.drafts.contains_key(&old_page)
                && !self.awaiting.contains_key(id) {
                continue;
            }
            let Some(mut new) = next_chat(old, &self.snapshot) else {
                continue;
            };
            let next = Page::Detail(target(new));
            if self.page == old_page && self.history_id.as_deref() == Some(id)
                && old["agent"] == "Codex" && !history(old).is_empty() && history(new).is_empty()
                && (new["historyLoading"] == true || new["history"].is_null())
                && (new["id"] != old["id"] || old["historyLoading"] == true)
            {
                // A freshly selected owner has no page until its asynchronous
                // read returns. Retain only the visible text, never actions.
                let index = sessions(&self.snapshot).iter().position(|r| std::ptr::eq(r, new)).unwrap();
                let row = &mut self.snapshot["sessions"][index];
                row["history"] = old["history"].clone();
                row["historyLimit"] = old["historyLimit"].clone();
                row["historyLoading"] = json!(true);
                new = row;
            }
            if self.page == old_page && old_page != next {
                if id != s(new, "id") {
                    self.chat.follow_id(id, s(new, "id"));
                    self.checked_send = None;
                    self.press = None;
                    self.choice = None;
                }
                self.page = next.clone();
                if self.bound.as_ref() == Some(&old_page) {
                    self.bound = Some(next.clone());
                }
                self.focused = None;
            }
            if old_page != next {
                if let Some(text) = self.drafts.remove(&old_page) {
                    self.drafts.entry(next.clone()).or_insert(text);
                }
            }
            if new["delivery"] != "pending" && !matches!(s(new,"relay"), "sending" | "zPending") {
                if let Some((source, text)) = self.awaiting.remove(id) {
                    let failed = !s(new,"verifyError").is_empty()
                        || matches!(s(new, "delivery"), "rejected" | "unknown");
                    if failed && source == s(new, "sourceId") && follows_thread(old, new) {
                        if self.bound.as_ref() == Some(&next) {
                            if GetWindowTextLengthW(self.input) == 0 && !COMPOSING.get() {
                                SetWindowTextW(self.input, wide(&text).as_ptr());
                                SendMessageW(self.input, EM_SETSEL, usize::MAX, -1);
                            }
                        } else {
                            self.drafts.entry(next).or_insert(text);
                        }
                    }
                }
            }
        }
        self.awaiting.retain(|id, (source, _)| {
            sessions(&self.snapshot)
                .iter()
                .any(|row| row["id"] == id.as_str() && row["sourceId"] == source.as_str())
        });
        self.finish_checked_send(&before);
        before
    }

    unsafe fn finish_checked_send(&mut self, before: &Value) {
        let Some(mut send) = self.checked_send.take() else { return };
        let Page::Detail(key) = &self.page else { return };
        if !self.expanded || self.hidden || self.demo() || !self.watching()
            || self.bound.as_ref() != Some(&self.page) || COMPOSING.get()
        { return; }
        let Some(previous) = resolve(before, &send.key) else { return };
        let Some(row) = resolve(&self.snapshot, key) else { return };
        if !send.matches(previous, row, &read_text(self.input), EDIT_REVISION.get()) {
            return;
        }
        if matches!(s(row, "relay"), "verifying" | "agyChecking") {
            // Only attach to the first verification. Do not follow a retry.
            if matches!(s(previous, "relay"), "verifying" | "agyChecking")
                && send.key != *key { return; }
            send.key = key.clone();
            self.checked_send = Some(send);
            return;
        }
        let Some(cmd) = send.command(row) else { return };
        if self.operation(cmd) {
            self.sent_chat(send.text);
            // This path runs *inside* a snapshot install. Pick up the core's
            // local echo immediately even if its notification was coalesced.
            PostMessageW(self.hwnd, CHANGE, 0, 0);
        }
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
        self.deliver_notices(&before, false, false);
        self.refresh();
    }

    /// SND_SYSTEM routes audio through the system sounds mixer. Shell toasts
    /// have NIIF_NOSOUND so a single event can never ring twice.
    unsafe fn ring_notice(&self, waiting: bool) -> bool {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_SYSTEM};
        let alias = if waiting {
            windows_sys::core::w!("SystemNotification")
        } else {
            windows_sys::core::w!("SystemAsterisk")
        };
        PlaySoundW(alias, null_mut(), SND_ALIAS | SND_SYSTEM | SND_ASYNC) != 0
    }

    // Explicit UI commands also fetch snapshots, so both the command path
    // and the asynchronous update path acknowledge the same event stream.
    unsafe fn deliver_notices(&mut self, before: &Value, submitted: bool, resuming: bool) {
        // On unmute the synchronous snapshot can already contain events that
        // arrived while the settings panel was quiet. Advance silently.
        let event = self.alerts.observe(&self.snapshot, self.quiet || resuming);
        // New completions belong in the attention tab on the same frame.
        if !self.task_order.is_empty() {
            self.remember_list();
            self.scroll.clamp(self.task_order.len());
        }
        if self.quiet || resuming || self.demo() {
            self.settled.clear();
        }
        let snapshot=&self.snapshot;
        // Rotation by a read-only identity check must not lose a completion.
        for (_, alert, _) in &mut self.settled {
            if resolve(snapshot, &alert.key).is_none() {
                if let Some(old) = resolve(before, &alert.key) {
                    if let Some(row) = sessions(snapshot).iter().find(|r| follows_thread(old, r)) {
                        alert.key = target(row);
                    }
                }
            }
        }
        self.settled.retain(|(_,a,_)| stable_done(snapshot,&a.key));
        let immediate=event.filter(|a|a.waiting || stable_done(snapshot,&a.key));
        if let Some(done @ Alert {waiting:false,..})=immediate {
            self.settled.retain(|(_,a,_)|a.key.id!=done.key.id);
            self.settled.push((std::time::Instant::now()+std::time::Duration::from_millis(60),done,false));
            if self.settled.len()==1 && SetTimer(self.hwnd,SETTLE_DONE,30,None)==0 {
                let (_,a,_)=self.settled.pop().unwrap();
                self.present_alert(before,submitted,Some(a));
                return;
            }
            self.present_alert(before,submitted,None);
        } else {
            self.present_alert(before,submitted,immediate);
        }
        if self.settled.is_empty(){KillTimer(self.hwnd,SETTLE_DONE);}
    }

    unsafe fn finish_notices(&mut self) {
        let now=std::time::Instant::now();
        while self.settled.first().is_some_and(|v|v.0<=now) {
            let (_,mut event,submitted)=self.settled.remove(0);
            if self.quiet || self.demo() || !stable_done(&self.snapshot,&event.key){continue}
            event.sound &= notice_option(&self.snapshot,"sound");
            event.popup &= auto_open(&self.snapshot,false);
            let before=self.snapshot.clone();
            self.present_alert(&before,submitted,Some(event));
            self.refresh();
        }
        if self.settled.is_empty(){KillTimer(self.hwnd,SETTLE_DONE);}
    }

    unsafe fn present_alert(&mut self, before: &Value, submitted: bool, event: Option<Alert>) {
        self.notice.sync(&self.snapshot, self.quiet);
        if self.demo() != (before["demo"] == true) {
            self.notice.dismiss();
            self.balloon = None;
            self.balloon_native = None;
            return;
        }
        if let Some(form) = self
            .balloon
            .as_ref()
            .and_then(|key| follow_waiting_preview(before, &self.snapshot, key))
        {
            self.balloon = Some(form);
            self.balloon_native = None;
        }
        let draft = if self.bound.as_ref() == Some(&self.page) {
            GetWindowTextLengthW(self.input) != 0
        } else {
            self.drafts
                .get(&self.page)
                .is_some_and(|text| !text.is_empty())
        };
        let busy = self.press.is_some() || self.reading || self.choice.is_some() || draft
            || COMPOSING.get() || self.checked_send.is_some();
        // Keep the currently displayed conversation up to date even with
        // notifications disabled. A preview can turn into a real form after
        // the host delivers its request token. Never redirect an open draft.
        let mut resolved = false;
        if let Page::Detail(key) = &self.page {
            resolved = self.expanded
                && resolve(before, key).is_some_and(actionable)
                && !resolve(&self.snapshot, key).is_some_and(actionable);
            if !busy {
                if let Some(next) = follow_notice(before, &self.snapshot, key) {
                    self.page = Page::Detail(next);
                    self.choice_base = 0;
                    self.focused = None;
                    self.feedback = None;
                }
            }
        }
        // Open real replies directly, but do not interrupt an active editor,
        // a decision in progress, or a settings page.
        let passive = self.reply_exit.is_none() && match &self.page {
            Page::Tasks => !self.searching_tasks(),
            Page::Detail(k) => !resolve(&self.snapshot, k).is_some_and(waiting_notice)
                && GetFocus() != self.input,
            _ => false,
        };
        let mut popup_allowed = !busy && !self.hidden
            && (!self.expanded || self.error.is_empty() && (passive || resolved));
        if resolved && !submitted && event.is_none() && popup_allowed
            && !self.quiet && auto_open(&self.snapshot, true) {
            if let Some(next) = prompt_queue(&self.snapshot).into_iter().next() {
                self.navigate(Page::Detail(next), false);
                popup_allowed = false;
            }
        }
        let Some(event) = event else {
            return;
        };
        // A completion already visible in its own chat needs no second
        // signal. New questions and permission requests still need attention.
        let visible = self.expanded && !self.hidden && self.page == Page::Detail(event.key.clone());
        if visible && !event.waiting {
            return;
        }
        if !self.demo() {
            self.start_attention(event.waiting, Some(&event.key));
        }
        if event.sound && !self.demo() {
            self.ring_notice(event.waiting);
        }
        if visible {
            return;
        }
        if event.popup && popup_allowed {
            self.error.clear();
            self.navigate(Page::Detail(event.key.clone()), false);
            let ms = self.timing_ms(Slider::Dismiss);
            if !event.waiting && ms > 0 {
                self.dismiss_at = Some((
                    event.key.clone(),
                    std::time::Instant::now() + std::time::Duration::from_millis(ms as u64),
                ));
                SetTimer(self.hwnd, FINISHED_CLOSE, ms, None);
            }
            if !notice_option(&self.snapshot, "banner") {
                return;
            }
        }
        if self.quiet || self.demo() || !notice_option(&self.snapshot, "banner") {
            return;
        }
        let Some(t) = resolve(&self.snapshot, &event.key) else {
            return;
        };
        if self.notice.show(self.hwnd, t) {
            return;
        }
        self.balloon_native = native_link(t);
        self.balloon = Some(event.key);
        let description = match s(t, "status") {
            _ if t["nativePending"] == true => "请回到原会话处理",
            "approval" => "有操作等待审批",
            "question" => "有问题等待回答",
            _ => "本轮已完成",
        };
        let text = format!(
            "{} · {}\r\n{description}。点击查看。",
            s(t, "agent"),
            headline(t)
        );
        self.tray(NIM_MODIFY, Some(&text));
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
    unsafe fn fold(&mut self) {
        self.checked_send = None;
        self.reply_exit = None;
        self.save_draft();
        self.clear_task_search();
        // A previously armed hover must not undo a deliberate click to fold.
        let mut hover = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_CANCEL | TME_HOVER,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        TrackMouseEvent(&mut hover);
        self.cancel_exit();
        self.dismiss_at = None;
        KillTimer(self.hwnd, FINISHED_CLOSE);
        self.expanded = false;
        self.pinned = false;
    }

    unsafe fn finish_submission(&mut self) {
        self.fold();
        self.page = Page::Tasks;
        self.choice = None;
        self.choice_base = 0;
        self.reading = false;
        self.focused = None;
    }

    unsafe fn sent_chat(&mut self, text: String) {
        let Page::Detail(key) = &self.page else { return };
        let Some(row) = resolve(&self.snapshot, key) else { return };
        if matches!(s(row, "relay"), "enqueue" | "delivered" | "desktop" | "zHook") {
            self.awaiting.insert(key.id.clone(), (s(row, "sourceId").into(), text));
        }
        self.drafts.remove(&self.page);
        SetWindowTextW(self.input, wide("").as_ptr());
        self.choice = None;
        self.focused = None;
        self.reading = false;
        self.delta = 0;
        // Force tail-follow even if someone selected or scrolled up before
        // sending. Later manual scrolling remains undisturbed.
        if self.chat_target.is_some() {
            self.chat.bottom();
        }
        self.cancel_exit();
        self.dismiss_at = None;
        KillTimer(self.hwnd, FINISHED_CLOSE);
        self.reply_exit = Some(ReplyExit::default());
        self.track_reply_exit();
    }

    unsafe fn track_reply_exit(&mut self) {
        if self.reply_exit.is_none() { return; }
        let row = match &self.page {
            Page::Detail(key) if self.expanded && !self.hidden => resolve(&self.snapshot, key),
            _ => None,
        };
        if row.is_none_or(pending) {
            self.reply_exit = None;
            return;
        }
        let under = WindowFromPoint(cursor());
        let inside = under == self.hwnd || IsChild(self.hwnd, under) != 0;
        let busy = self.press.is_some() || COMPOSING.get() || self.checked_send.is_some()
            || (self.bound.as_ref() == Some(&self.page) && GetWindowTextLengthW(self.input) != 0)
            || self.drafts.get(&self.page).is_some_and(|v| !v.is_empty());
        let delay = self.timing_ms(Slider::Leave);
        if self.reply_exit.as_mut().is_some_and(|exit|
            exit.observe(std::time::Instant::now(), inside, busy, delay)) {
            self.fold();
            self.refresh();
        }
    }

    unsafe fn page(&mut self, p: Page) {
        self.navigate(p, true);
    }
    unsafe fn navigate(&mut self, p: Page, focus: bool) {
        self.checked_send = None;
        self.reply_exit = None;
        self.dismiss_at = None;
        KillTimer(self.hwnd, FINISHED_CLOSE);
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
        self.focused = None;
        if focus {
            SetFocus(self.hwnd);
        }
        self.cancel_exit();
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
        // A snapshot or quota expiry must not snap a captured drag back
        // to its saved edge. Mouse-up refreshes with the latest snapshot.
        if !self.hidden && self.press.as_ref().is_some_and(|p| {
            p.drag && p.hwnd == self.hwnd && GetCapture() == self.hwnd
        }) {
            return;
        }
        self.sync_band();
        self.watch_outside();
        self.paint_settings();
        if self.hidden || !self.expanded || self.page != Page::Tasks {
            self.stop_list();
            self.task_order.clear();
        } else {
            // Establish the order on the first visible frame, before any wheel
            // input. Subsequent snapshots reconcile IDs without moving peers.
            if self.task_order.is_empty() { self.remember_list(); }
            self.scroll.clamp(self.task_order.len());
            if self.scroll.moving() && !self.hud_motion_enabled() {
                KillTimer(self.hwnd, LIST_ANIM);
                self.scroll.finish();
            }
        }
        if self.expanded && !self.hidden {
            if let Page::Detail(key) = &self.page {
                self.alerts.read(key, &self.snapshot);
            }
        }
        self.sync_history();
        self.arm_prompt();
        self.draw_pet(false);
        self.reconcile_attention();
        self.sync_slots();
        let r = work(self.band.slot.map_or(self.position,|s|POINT{x:s.x,y:s.y}));
        let scale = i32::from(self.prefs.values[4]);
        let d = (GetDpiForWindow(self.hwnd).clamp(72, 480) as i32 * scale / 100)
            .min(96 * (r.right - r.left) / MAX_WIDTH)
            .min(96 * (r.bottom - r.top) / MAX_HEIGHT)
            .max(48);
        let d = self.band.slot.map_or(d,|s|s.dpi);
        let (mut f, host) = self.anchored_layout(d, r);
        let Some((amount, animate)) = self.panel_position(&mut f) else {
            return;
        };
        self.sync_material();
        f.cue = VIEW.with(|v| v.borrow().cue);
        let (x, y) = (host.left, host.top);
        let (w, h) = (host.right - x, host.bottom - y);
        let reflow = VIEW.with(|v| {
            let last = v.borrow();
            last.dpi != f.dpi || last.strip != f.strip || last.panel != f.panel
        });
        // Keep the text and editor intact until the host region excludes
        // them. This also applies to immediate (reduced-motion) closes.
        let defer_hide = !self.hidden && !self.expanded;
        if self.dpi != d {
            let new = font(d, 14);
            if !defer_hide {
                self.chat.hide();
            }
            for ctrl in [self.input, self.search_edit, self.detail] {
                SendMessageW(ctrl, WM_SETFONT, new as usize, 0);
            }
            DeleteObject(self.font);
            self.font = new;
            self.dpi = d;
        }
        if self.hidden {
            self.motion.fringe.hide();
            ShowWindow(self.hwnd, SW_HIDE);
        }
        // The layout has a single editor slot, but search never binds a
        // reply draft or changes its selection, undo stack or revision.
        if let Some(area) = f.input.filter(|_| self.searching_tasks()) {
            place_child(self.search_edit, area, d);
        } else if !defer_hide {
            ShowWindow(self.search_edit, SW_HIDE);
        }
        if let Some(area) = f.input.filter(|_| !self.searching_tasks()) {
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
            // Restored multiline drafts and wrapping after a DPI change.
            let lines = edit_lines(self.input);
            if EDIT_LINES.replace(lines) != lines && matches!(self.page, Page::Detail(_)) {
                PostMessageW(self.hwnd, DRAFT_REFLOW, 0, 0);
            }
        } else {
            self.save_draft();
            self.bound = None;
            if !defer_hide {
                ShowWindow(self.input, SW_HIDE);
            }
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
            if !defer_hide {
                ShowWindow(self.detail, SW_HIDE);
            }
        }
        self.chat_target = None;
        if let (Some(area), Page::Detail(key)) = (f.chat, &self.page) {
            if let Some(row) = resolve(&self.snapshot, key) {
                if self
                    .chat
                    .show(area, d, self.font, &key.id, history(row), s(row, "agent"), self.chat_avatar(),
                        if row["status"] == "done" { n(row, "turnDurationSec") } else { 0 },
                        live_activity(row), (row["historyLoading"] != true).then_some(key))
                {
                    self.chat_target = Some(key.clone());
                } else {
                    self.error = "记录显示失败，请重新打开会话。".into();
                    f.hits.retain(|(_, c)| !matches!(c, Cmd::Send(..)));
                }
            }
        } else if !defer_hide {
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
        let old = bounds(self.hwnd);
        let reveal = IsWindowVisible(self.hwnd) == 0;
        let resize = old.right - old.left != w || old.bottom - old.top != h;
        let present_now = reveal || reflow || animate || resize;
        if !reveal && !self.hidden {
            VIEW.with(|v| f.inherit_hover(&v.borrow(), old.left - x, old.top - y));
        }
        // Prepare the first bitmap while the old surface is still on screen,
        // including when power/accessibility settings suppress the animation.
        f.cache_transition(!self.hidden && present_now);
        // Install the new display list BEFORE changing the visible region or
        // window bounds. Both calls can synchronously dispatch WM_PAINT.
        let previous = VIEW.with(|v| v.replace(f));
        if VIEW.with(|v| previous.reply_hint != v.borrow().reply_hint) {
            InvalidateRect(self.input, null(), 1);
        }
        if self.hidden {return}
        if self.show_band() {
            self.motion.fringe.hide();
            self.backdrop.hide();
            ShowWindow(self.hwnd,SW_HIDE);
            ShowWindow(self.input,SW_HIDE);
            ShowWindow(self.search_edit, SW_HIDE);
            ShowWindow(self.detail,SW_HIDE);
            self.chat.hide();
            return;
        }
        VIEW.with(|v| {
            self.motion
                .fringe
                .present(&v.borrow(), self.hwnd, amount, x, y)
        });
        if reveal || resize || x != old.left || y != old.top {
            let no_copy = if reveal || resize { SWP_NOCOPYBITS } else { 0 };
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | no_copy,
            );
        }
        self.motion.fringe.show();
        self.backdrop.follow(self.hwnd);
        if defer_hide {
            ShowWindow(self.input, SW_HIDE);
            ShowWindow(self.search_edit, SW_HIDE);
            ShowWindow(self.detail, SW_HIDE);
            self.chat.hide();
        }
        if present_now {
            redraw_panel(self.hwnd);
            if !self.motion.panel.moving() {
                VIEW.with(|v| v.borrow_mut().cache_transition(false));
            }
        } else {
            VIEW.with(|v| v.borrow().invalidate_changes(self.hwnd, &previous));
        }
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
        if self.page != p || !self.expanded || self.hidden || COMPOSING.get() {
            return;
        }
        let review = matches!(p, Page::Project(_, _, _, true));
        if review && !self.reading {
            // Enter in the editor advances to review. No operation leaves the
            // process until the user confirms the exact preview on a second step.
            self.review_draft(true);
            return;
        }
        let typed = if review {
            self.drafts.get(&p).cloned().unwrap_or_default()
        } else if self.bound.as_ref() == Some(&p) {
            read_text(self.input)
        } else {
            String::new()
        };
        let cmd = match &p {
            Page::Start(agent) | Page::Project(agent, ..) => {
                let cwd = self.selected_cwd();
                let display = if review {
                    layout::review_document(agent, cwd, &typed)
                } else {
                    cwd.to_owned()
                };
                if !cwd.is_empty() && read_text(self.detail) != display {
                    self.error = "显示内容已变化，请重新核对目录和消息。".into();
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
                if review {
                    let prompt = format!(
                        "将把刚才审阅的内容发送给 {agent}，创建独立新会话。请确认已移除敏感信息。\r\n\r\n{cwd}\r\n\r\n确认新建并发送吗？"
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
                if verify_command(t).is_some() || matches!(s(t, "relay"), "verifying" | "agyChecking") {
                    if self.demo() { return; }
                    // Merely opening a thread must never claim its write lock.
                    let Some(intent) = CheckedSend::new(t, typed, EDIT_REVISION.get()) else { return };
                    if let Some(cmd) = verify_command(t) {
                        if !self.operation(cmd) { return; }
                    } else if !matches!(s(t, "relay"), "verifying" | "agyChecking") {
                        return;
                    }
                    self.checked_send = Some(intent);
                    return;
                }
                if matches!(s(t, "relay"), "sending" | "agyUnsupported") {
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
                req
            }
            _ => return,
        };
        let ordinary = matches!(&p, Page::Detail(key) if resolve(&self.snapshot,key).is_some_and(|v| !pending(v)));
        if self.operation(cmd) {
            if ordinary {
                self.sent_chat(typed);
                return;
            }
            // An edited excerpt is an independent message. It must never
            // clear a different, unfinished reply in the original thread.
            if let Page::Project(_, original, _, false) = &p {
                self.drafts.remove(&Page::Detail(original.clone()));
            }
            self.bound = None;
            self.drafts.remove(&p);
            SetWindowTextW(self.input, wide("").as_ptr());
            self.tab = 0;
            self.reset_list();
            self.finish_submission();
        }
    }
    unsafe fn review_draft(&mut self, preview: bool) {
        if !matches!(self.page, Page::Project(_, _, _, true))
            || self.reading == preview || COMPOSING.get() || self.hidden || !self.expanded
        {
            return;
        }
        if preview {
            if self.bound.as_ref() != Some(&self.page)
                || self.selected_cwd().trim().is_empty()
                || read_text(self.detail) != self.selected_cwd()
            {
                self.error = "请先选择并核对项目目录。".into();
                return;
            }
            self.save_draft();
            if self.drafts.get(&self.page).is_none_or(|text| text.trim().is_empty()) {
                self.error = "请先填写要发送的消息。".into();
                return;
            }
        }
        self.reading = preview;
        SetFocus(self.hwnd);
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
    unsafe fn copy_source(&mut self, text: &str, feedback: Feedback) -> bool {
        if document::copy(self.hwnd, text) {
            self.acknowledge(feedback);
            true
        } else {
            self.error = "剪贴板暂不可用，请重试或手动复制。".into();
            false
        }
    }

    fn active_zcode_draft(&self, key: &Target) -> bool {
        self.expanded && !self.hidden && !self.demo()
            && matches!(&self.page, Page::Detail(current) if current == key)
            && self.bound.as_ref() == Some(&self.page)
            && resolve(&self.snapshot, key).is_some_and(zcode_local_draft)
    }

    unsafe fn copy_back_to_zcode(&mut self, key: &Target, link: Option<NativeLink>) {
        if !self.active_zcode_draft(key) || COMPOSING.get() { return; }
        let text = read_text(self.input);
        if text.trim().is_empty() {
            self.error = "请先输入要复制的消息。".into();
            SetFocus(self.input);
            return;
        }
        let fresh = agenthub::request(json!({"op":"snapshot"}));
        if !zcode_draft_matches(&self.snapshot, &fresh, key)
            || resolve(&fresh, key).is_none_or(|r| r["nativeOpen"] == "pending" || native_link(r) != link)
        {
            self.error = "会话状态已更新，请核对后重试。草稿已保留。".into();
            return;
        }
        let request = match link {
            Some(route) => {
                let Some(req) = navigation_request(&fresh, &route) else { return };
                Some(req)
            }
            None => None,
        };
        if !self.copy_source(&text, Feedback::Draft) { return; }
        self.save_draft();
        let raised = match request {
            Some(req) => self.operation(req),
            None => switch_to_zcode(),
        };
        if raised {
            self.fold();
        } else if self.error.is_empty() {
            self.error = "已复制，未能切回 ZCode。请手动选择原任务粘贴。".into();
        }
    }

    unsafe fn setup(&mut self, action: &str, draft: Option<&Target>) {
        if self.demo() { return; }
        if let Some(key) = draft {
            if action != "installZReview" || !self.active_zcode_draft(key)
                || self.snapshot["desktop"]["zReviewInstalled"] == true
            {
                return;
            }
            self.save_draft();
        } else if !self.in_preferences() && !matches!(self.page, Page::Settings | Page::Connections) {
            return;
        }
        let prompt=match action {
            "installCodexHook"=>"备份并更新 Codex 用户级 hooks.json？适用于所有项目的命令和补丁单次审批。使用自动审查或组织审批时请取消。启用后请在 Codex 核对、信任并重载。",
            "removeCodexHook"=>"仅移除当前 AgentHub 单次审批配置？请重载 Codex。",
            "installAgyReview"=>"启用反重力问答和命令复核？将备份并更新用户 hooks.json 和 mcp_config.json。App、CLI、IDE 的普通命令将在执行前弹出复核卡。原客户端调用 agenthub_ask 时可直接作答，内置问卷仍由原客户端作答。请重启原客户端。",
            "removeAgyReview"=>"移除反重力问答和命令复核？将移除 AgentHub 在用户 hooks.json 和 mcp_config.json 中添加的问答接入。请重启原客户端。",
            "installZReview"=>"启用 ZCode 免插件接入？将备份并更新 ~/.zcode/cli/config.json，接收问答、单次审批和追加指令。已打开的会话请执行 /reload 或重启 ZCode，下轮生效。",
            "removeZReview"=>"移除 ZCode 本机问答、审批和补充消息接入？未交接的补充将取消，重启 ZCode 后生效。",
            "installAgy"=>"将向 Antigravity 的本机配置添加 AgentHub 扩展，允许你向已有 App 对话发送消息。请保留当前程序路径，启用后重新启动 Antigravity App。继续吗？",
            "removeAgy"=>"将从 Antigravity 本机配置中移除 AgentHub 扩展。重启 Antigravity App 后生效。继续吗？",
            "installZInline"=>"添加即时回复扩展？将备份 ZCode 配置并登记本地扩展目录。重启 ZCode 后，请确认激活并授权会话读写。已从市场安装时请勿重复添加。",
            "removeZInline"=>"移除 AgentHub 登记的 ZCode 本地扩展目录？免插件接入与已有会话不受影响。重启 ZCode 后生效。",
            "exportZcode"=>"将 AgentHub 扩展导出为 ZCode 本地插件市场。完成后需在 ZCode 中添加此目录，安装扩展并确认会话读写权限。继续吗？",
            _=>return,
        };
        if !confirm(self.hwnd, prompt) {
            return;
        }
        if let Some(key) = draft {
            let fresh = agenthub::request(json!({"op":"snapshot"}));
            if !zcode_draft_matches(&self.snapshot, &fresh, key)
                || fresh["desktop"]["zReviewInstalled"] == true
            {
                return;
            }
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

    unsafe fn in_preferences(&self)->bool {
        !self.prefs.hwnd.is_null() && GetForegroundWindow()==self.prefs.hwnd
    }

    unsafe fn act(&mut self, c: Cmd) {
        if c==Cmd::Settings && !self.prefs.smoke {self.show_settings();return}
        self.dismiss_at = None;
        KillTimer(self.hwnd, FINISHED_CLOSE);
        // Check here too. Enter, queued key events and stale mouse
        // captures must obey the same guard as a fresh hit on a button.
        let submitting = matches!(
            &c,
            Cmd::Approve(..) | Cmd::Skip(_) | Cmd::ReturnNative(_) | Cmd::Send(_) | Cmd::Jump(_)
        );
        match &c {
            Cmd::Approve(k, _)
            | Cmd::Skip(k)
            | Cmd::ReturnNative(k)
            | Cmd::Send(Page::Detail(k)) => {
                let live = resolve(&self.snapshot, k).filter(|r| actionable(r));
                if live.is_some_and(|row| !self.can_decide(k, row)) {
                    return;
                }
            }
            _ => (),
        }
        let handoff = matches!(&c, Cmd::ReturnNative(_));
        let resuming = self.quiet && c == Cmd::Quiet;
        let preview_effect = matches!(c, Cmd::Effect(_)) && self.page == Page::Notifications;
        let focus_editor = matches!(
            c,
            Cmd::Open(_) | Cmd::SessionMeter(_)
                | Cmd::StartWith(_)
                | Cmd::New
                | Cmd::Project(_)
                | Cmd::WithContext(_)
                | Cmd::ReviewContext(_, false)
                | Cmd::Recheck(_)
                | Cmd::Other(_)
        );
        let other_requested = matches!(c, Cmd::Other(_));
        let refocus_search = matches!(c, Cmd::Back | Cmd::Tab(_) | Cmd::Group(_) | Cmd::AllAgents | Cmd::Meter(_));
        let with_context = matches!(c, Cmd::WithContext(_));
        if !matches!(c, Cmd::ChatAvatarMenu(_) | Cmd::ChatAvatar(..)) {
            self.error.clear();
            self.feedback = None;
        }
        self.focused = None;
        match c {
            Cmd::Toggle | Cmd::Fold => {
                if self.hidden || !self.expanded || (c == Cmd::Toggle && !self.pinned) {
                    if !self.expanded && self.page == Page::Tasks {
                        self.scope_list(None);
                    }
                    self.hidden = false;
                    self.pinned = true;
                    self.expanded = true
                } else {
                    self.fold();
                }
            }
            Cmd::TaskSearch | Cmd::ClearTaskSearch | Cmd::EndTaskSearch => {
                if self.page != Page::Tasks || self.hidden || !self.expanded {
                    return;
                }
                self.cancel_exit();
                self.pinned = true;
                if c == Cmd::EndTaskSearch {
                    SetFocus(self.hwnd);
                    self.clear_task_search();
                } else {
                    if c == Cmd::ClearTaskSearch {
                        self.clear_task_search();
                    }
                    self.task_query.get_or_insert_with(String::new);
                }
                self.refresh();
                if self.searching_tasks() {
                    SetFocus(self.search_edit);
                    SendMessageW(self.search_edit, EM_SETSEL, 0, -1);
                }
                return;
            }
            Cmd::Group(mode) => {
                if self.page == Page::Tasks && self.grouping != mode {
                    self.grouping = mode;
                    self.reset_list();
                }
            }
            Cmd::Tab(t) => {
                self.tab = t;
                self.reset_list();
                self.page(Page::Tasks);
            }
            Cmd::Open(key) => self.page(Page::Detail(key)),
            Cmd::SessionMeter(key) => {
                self.scope_list(None);
                self.tab = 0;
                self.page(Page::Detail(key));
            }
            Cmd::Jump(link) => {
                let request = navigation_request(&self.snapshot, &link);
                self.save_draft();
                if request.is_some_and(|j| self.operation(j)) {
                    self.alerts.read(&link.key, &self.snapshot);
                    self.fold();
                } else {
                    if self.error.is_empty() {
                        self.error = "原会话已变化，请重新选择。".into();
                    }
                    if resolve(&self.snapshot, &link.key).is_some() {
                        self.page(Page::Detail(link.key));
                    } else {
                        self.page(Page::Tasks);
                    }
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
                if (self.in_preferences() || self.page == Page::Settings) && !self.demo() {
                    let path = s(&self.snapshot["desktop"], "zcodePath").to_owned();
                    if !path.is_empty() {
                        self.copy_source(&path, Feedback::Path);
                    }
                }
            }
            Cmd::Setup(action) => self.setup(action, None),
            Cmd::ZEnableReview(key) => self.setup("installZReview", Some(&key)),
            Cmd::ZCopyBack(key, route) => self.copy_back_to_zcode(&key, route),
            Cmd::ZRemote => {
                // ZCode pairs by account and device. No user text or IDs in the URL.
                if !self.demo() {
                    let url = wide("https://zcode.z.ai/remote/v4");
                    if ShellExecuteW(self.hwnd, wide("open").as_ptr(), url.as_ptr(),
                        null(), null(), SW_SHOWNORMAL) as isize <= 32 {
                        self.error = "无法打开官方远控，请检查默认浏览器。".into();
                    }
                }
            }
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
            Cmd::ReviewContext(page, preview) => {
                if page == self.page {
                    self.review_draft(preview);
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
                if with_context && !can_copy_context(&self.snapshot, t) {
                    return;
                }
                if let Some(saved) = self.context_draft(&key).filter(|_| with_context).cloned() {
                    self.page(saved);
                } else if with_context {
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
                    self.page(next);
                } else {
                    self.save_draft();
                    if let Some(text) = self.drafts.get(&self.page).cloned() {
                        self.drafts.insert(next.clone(), text);
                    } else {
                        self.drafts.remove(&next);
                    }
                    self.page(next);
                }
            }
            Cmd::Meter(name) => {
                let collapsed = !self.expanded;
                let (scope, page) = self.meter_destination(name);
                self.scope_list(scope);
                if collapsed { self.tab = 0; }
                self.page(page);
            }
            Cmd::AllAgents => {
                self.scope_list(None);
                if !self.expanded { self.tab = 0; }
                self.page(Page::Tasks);
            }
            Cmd::Display => self.page(Page::Display),
            Cmd::Slider(_) => return, // Handled before ordinary press/click dispatch.
            Cmd::DetailMenu(key) => {
                if self.page == Page::Detail(key.clone()) && resolve(&self.snapshot,&key).is_some() {
                    self.detail_menu(self.detail_actions(&key), None);
                }
                return;
            }
            Cmd::ChatAvatarMenu(ref key) | Cmd::ChatAvatar(ref key, _) => {
                if !self.expanded || self.hidden || self.page != Page::Detail(key.clone())
                    || resolve(&self.snapshot, key).is_none() {
                    return;
                }
                if let Cmd::ChatAvatar(_, mode) = c {
                    if mode != self.chat_avatar() {
                        self.prefs.values[6] = mode as u8;
                        if let Err(err) = self.prefs.save_values() {
                            self.error = format!("无法保存聊天头像设置 · {err}");
                        }
                        self.refresh();
                        self.paint_settings();
                    }
                } else {
                    let choices = chat::Avatar::ALL.into_iter()
                        .map(|a| (a.label().to_owned(), Cmd::ChatAvatar(key.clone(), a)))
                        .collect();
                    self.detail_menu(choices, Some(self.chat_avatar() as usize));
                }
                return;
            }
            Cmd::Preference(key, index) => {
                if self.in_preferences() || self.page == Page::Display {
                    self.operation(json!({"op":"displaySettings",(key):index}));
                }
            }
            Cmd::Usage => {
                self.reset_list();
                self.page(Page::Usage)
            }
            Cmd::Settings => self.page(Page::Settings),
            Cmd::Appearance => self.page(Page::Appearance),
            Cmd::Notifications => self.page(Page::Notifications),
            Cmd::Notification(key) => {
                if self.in_preferences() || self.page == Page::Notifications {
                    self.operation(json!({"op":"notificationSettings",(key):!notice_option(&self.snapshot,key)}));
                }
            }
            Cmd::Effect(effect) => {
                if self.in_preferences() || self.page == Page::Notifications {
                    self.operation(json!({"op":"notificationSettings","effect":effect}));
                }
            }
            Cmd::PreviewSound => {
                if (self.in_preferences() || self.page == Page::Notifications) && !self.quiet && !self.ring_notice(true) {
                    self.error = "提示音播放失败，请检查 Windows 声音设置。".into();
                }
            }
            Cmd::PetTheme(theme) => {
                draw::reset_sheet(); self.pet_frame=None;
                self.operation(json!({"op":"petSettings","theme":theme}));
            }
            Cmd::PetMode(mode) => {
                self.operation(json!({"op":"petSettings","mode":mode}));
            }
            Cmd::ResetSkin => {
                draw::reset_sheet(); self.pet_frame=None;
                self.operation(json!({"op":"petSettings","reset":true}));
            }
            Cmd::ImportSkin => self.import_skin(),
            Cmd::Connections => self.page(Page::Connections),
            Cmd::CopyCodexConfig => {
                let config = s(&self.snapshot["desktop"], "codexHookConfig").to_owned();
                if (self.page == Page::Connections || (self.in_preferences() && self.prefs.tab == 5))
                    && !self.demo() && !config.is_empty()
                {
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
            Cmd::ProjectFolder(path) => {
                if matches!(self.page, Page::Start(_)) && !self.demo() {
                    if layout::recent_projects(&self.snapshot).contains(&path.as_str())
                        && std::path::Path::new(&path).is_dir()
                    {
                        self.cwd = path;
                    } else {
                        self.error = "最近项目已不可用，请重新选择文件夹。".into();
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
                if matches!(
                    self.page,
                    Page::Connections | Page::Appearance | Page::Notifications | Page::Display
                ) {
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
                    self.cancel_exit();
                    self.pinned = true;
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
                    self.cancel_exit();
                    self.pinned = true;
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
            Cmd::PreviousPrompt(k) => {
                if self.page == Page::Detail(k.clone()) {
                    if let Some(previous) = layout::previous_prompt(&self.snapshot, &k) {
                        self.page(Page::Detail(previous));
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
                        self.finish_submission();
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
                        if allow && attention::row_agent_state(t) == attention::AgentState::HighRisk {
                            let message = format!(
                                "高危审批  ·  {}\r\n{}\r\n{}\r\n\r\n请确认已核对操作及完整参数。仅允许本次请求吗？",
                                s(t, "agent"), headline(t), s(t, "cwd")
                            );
                            if !confirm(self.hwnd, &message) {
                                return;
                            }
                        }
                        if allow {
                            let latest = agenthub::request(json!({"op":"snapshot"}));
                            if !same_approval(&latest, t, wall_ms())
                                || latest["demo"] != self.snapshot["demo"]
                                || !self.can_decide(&k, t)
                                || !self.presented(&k, t)
                            {
                                self.error = if latest["ok"] == true {
                                    "请求已变化或到期，请重新核对。"
                                } else {
                                    "无法核对最新请求，未授权。请稍后重试。"
                                }.into();
                                if latest["ok"] == true {
                                    let before = self.apply_snapshot(latest);
                                    self.deliver_notices(&before, false, false);
                                }
                                self.refresh();
                                return;
                            }
                        }
                        if self.operation(
                            json!({"op":"approve","id":k.id,"request":k.request,"allow":allow}),
                        ) {
                            self.finish_submission();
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
            Cmd::Dock(mode) => {
                self.hidden = false;
                if mode == Dock::Taskbar {
                    // A pinned panel hides the compact child. Reveal the chosen
                    // location immediately, preserving any unfinished reply.
                    self.fold();
                    self.band.stop(self.hwnd);
                }
                self.dock = mode;
                taskbar::persist(mode, self.prefs.smoke);
            }
            Cmd::Pin => {
                self.pinned = !self.pinned;
                if self.pinned {
                    self.cancel_exit();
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
                    self.reset_list();
                    self.page(Page::Tasks);
                }
            }
            Cmd::Demo => {
                if self.operation(json!({"op":"demo","enabled":!self.demo()})) {
                    self.clear_task_search();
                    self.tab = 0;
                    self.reset_list();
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
                self.clear_task_search();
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
        self.deliver_notices(&before, submitting && !self.expanded, resuming);
        if preview_effect && self.error.is_empty() {
            self.start_attention(true, None);
        }
        self.refresh();
        let answering_by_number = matches!(&self.page,Page::Detail(key) if resolve(&self.snapshot,key)
            .is_some_and(|t|t["status"]=="question"&&!choices(t).is_empty()));
        if focus_editor
            && self.bound.as_ref() == Some(&self.page)
            && (!answering_by_number || other_requested)
        {
            SetFocus(self.input);
        } else if refocus_search && self.searching_tasks() {
            SetFocus(self.search_edit);
        }
    }

    // The isolated demo never notifies the OS. Route simulated input changes
    // through the actual native panel, including the draft and mute guards.
    unsafe fn reveal_prompt(&mut self, before: &Value) {
        let event = new_prompt(&self.snapshot, before)
            .filter(|_| !self.quiet)
            .map(|key| Alert {
                key,
                waiting: true,
                sound: false,
                popup: auto_open(&self.snapshot, true),
            });
        self.present_alert(before, false, event);
    }

    fn check_display_controls(&self, dpi: i32) -> bool {
        let frame = self.layout(dpi);
        let choices = frame.hits.iter().filter(|(_, c)| matches!(c, Cmd::Preference(..)));
        let expected = [
            ("notch", 2),
            ("character", 5), ("action", 4),
        ];
        // Keep the compact fallback's optical controls and timing sliders
        // reachable at the same scale factors as their settings counterparts.
        let hit = |x, y, cmd: &Cmd| frame.at(px(dpi, x), px(dpi, y))
            .is_some_and(|i| &frame.hits[i].1 == cmd);
        let sliders = [Slider::SilkWidth, Slider::SilkIntensity, Slider::SilkSpeed,
            Slider::Enter, Slider::Leave, Slider::Dismiss];
        frame.hits.iter().filter(|(_, c)| matches!(c, Cmd::Slider(_))).count() == sliders.len()
            && sliders.into_iter().all(|s| frame.hits.iter().any(|(a,c)|
                *c == Cmd::Slider(s) && hit(a.0 + a.2 / 2, a.1 + a.3 / 2, c)))
            && choices.clone().count() == expected.iter().map(|(_, n)| n).sum::<usize>()
            && expected.into_iter().all(|(key, count)| (0..count).all(|i|
                choices.clone().any(|(_, c)| *c == Cmd::Preference(key, i))))
            && choices.into_iter().all(|(a, c)| hit(a.0 + a.2 / 2, a.1 + a.3 / 2, c))
    }

    unsafe fn smoke_notifications(&mut self) -> bool {
        self.act(Cmd::Appearance);
        if !self.layout(96).hits.iter().any(|(_, c)| *c == Cmd::Display) {
            return smoke_failure();
        }
        self.act(Cmd::Display);
        for dpi in [96, 120, 144, 192] {
            if !self.check_display_controls(dpi) {
                return smoke_failure();
            }
        }
        for style in [0, 1] {
            self.act(Cmd::Preference("notch", style));
            if self.option("notch") != style {
                return smoke_failure();
            }
        }
        if !self.smoke_silk_settings() {
            return smoke_failure();
        }
        for (tab, file) in [
            (1, "agenthub-themes.bmp"),
            (2, "agenthub-popup.bmp"),
            (3, "agenthub-settings-notices.bmp"),
            (4, "agenthub-studio.bmp"),
            (5, "agenthub-settings-connections.bmp"),
            (6, "agenthub-keyboard.bmp"),
        ] {
            self.prefs.tab = tab;
            if !self.preferences_frame(96).smoke_named(self.hwnd, file) {
                return smoke_failure();
            }
            for dpi in [96, 120, 144, 192] {
                let frame = self.preferences_frame(dpi);
                if frame.hits.iter().any(|(a, c)| {
                    let hit = frame.at(px(dpi, a.0 + a.2 / 2), px(dpi, a.1 + a.3 / 2));
                    hit.is_none_or(|i| &frame.hits[i].1 != c)
                }) {
                    return smoke_failure();
                }
            }
        }
        self.prefs.tab = 0;
        self.act(Cmd::Settings);
        if !self
            .layout(96)
            .hits
            .iter()
            .any(|(_, c)| *c == Cmd::Notifications)
        {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::Notifications);
        if self.page != Page::Notifications
            || !VIEW.with(|v| {
                v.borrow()
                    .smoke_named(self.hwnd, "agenthub-notifications.bmp")
            })
        {
            return crate::windows::smoke_failure();
        }
        let keys = [
            "island",
            "sound",
            "popupWaiting",
            "popupDone",
            "popup",
            "banner",
            "showCounts",
            "showUsage",
        ];
        let prev = self.dock;
        for dock in [Dock::Free, Dock::Top, Dock::Left, Dock::Right] {
            self.dock = dock;
            for dpi in [96, 144, 192] {
                let f = self.layout(dpi);
                for cmd in keys.map(Cmd::Notification).into_iter().chain([
                    Cmd::Quiet,
                    Cmd::PreviewSound,
                    Cmd::Effect("bounce"),
                    Cmd::Effect("breathe"),
                    Cmd::Effect("off"),
                ]) {
                    let Some((r, _)) = f.hits.iter().find(|(_, c)| *c == cmd) else {
                        return crate::windows::smoke_failure();
                    };
                    if f.at(px(dpi, r.0 + r.2 / 2), px(dpi, r.1 + r.3 / 2))
                        .is_none_or(|i| f.hits[i].1 != cmd)
                    {
                        return crate::windows::smoke_failure();
                    }
                }
            }
        }
        self.dock = prev;
        let original = self.snapshot["notifications"].clone();
        if keys.map(|key| original[key].as_bool())
            != [true, true, true, true, true, true, true, false].map(Some)
        {
            return crate::windows::smoke_failure();
        }
        for style in ["bounce", "off", "breathe"] {
            self.act(Cmd::Effect(style));
            if self.snapshot["notifications"]["effect"] != style {
                return crate::windows::smoke_failure();
            }
        }
        let expanded = self.expanded;
        self.expanded = false;
        if !self.layout(96).smoke_inbox() {
            return crate::windows::smoke_failure();
        }
        let full = self.layout(96).strip.2;
        self.expanded = expanded;
        for key in keys {
            self.act(Cmd::Notification(key));
            if !self.error.is_empty() || self.snapshot["notifications"][key] == original[key] {
                return crate::windows::smoke_failure();
            }
        }
        if self.layout(96).strip.2 <= full || show_badge(&self.snapshot) {
            return crate::windows::smoke_failure();
        }
        for key in keys {
            self.act(Cmd::Notification(key));
        }
        if self.snapshot["notifications"] != original {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::Quiet);
        if self
            .layout(96)
            .hits
            .iter()
            .any(|(_, c)| *c == Cmd::PreviewSound)
        {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::Quiet);
        self.act(Cmd::Back);
        if self.page != Page::Settings {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::Back);
        self.page == Page::Tasks
    }

    // Both common paths use the real panel. Only the fixture is synthetic.
    // Never send a prompt, play audio or open a real ZCode session in CI.
    unsafe fn smoke_zcode_notice(&mut self) -> bool {
        let original = self.snapshot.clone();
        let preview = json!({
            "id":"z-preview","request":"","agent":"ZCode","sourceId":"zcode:sample",
            "project":"笑话创作","cwd":"D:/demo","status":"question","readonly":true,
            "nativePending":true,"summary":"等待回答"
        });
        let form = json!({
            "id":"z-form","request":"z-question","agent":"ZCode","sourceId":"zcode:sample",
            "project":"笑话创作","cwd":"D:/demo","status":"question","readonly":false,
            "questionHeader":"选笑话","summary":"哪个更好笑？选完我接着往下编。",
            "options":["笑话 1《AI 懂我》","笑话 2《稳定运行》"],
            "optionDescriptions":["AI 看穿家庭财政的猫，丈夫败给了一个视频模型","三年不敢重启的服务器，最稳定的部件是集体恐惧"],
            "canText":true,"canSkip":true,"history":[{"role":"user","text":"讲两个笑话。"}]
        });
        let key = target(&form);
        self.snapshot["sessions"] = json!([form]);
        self.snapshot["pet"] = json!({"state":"question","id":form["id"],"request":form["request"],"pose":4,"count":1});
        self.snapshot["notifications"]["popupWaiting"] = json!(false);
        self.reveal_prompt(&original);
        if self.page != Page::Tasks {
            return crate::windows::smoke_failure();
        }
        self.snapshot["notifications"]["popupWaiting"] = json!(true);
        self.reveal_prompt(&original);
        if self.page != Page::Detail(key.clone()) {
            return crate::windows::smoke_failure();
        }
        // A previously opened read-only preview should become an answerable
        // form in place even when a second notification is suppressed.
        self.snapshot["sessions"] = json!([preview]);
        self.snapshot["pet"] =
            json!({"state":"question","id":preview["id"],"request":"","pose":4,"count":1});
        self.page = Page::Detail(target(&preview));
        if self.layout(96).input.is_some() || island_row(&self.snapshot) != Some(&preview) {
            return crate::windows::smoke_failure();
        }
        let hint = self.snapshot.clone();
        self.snapshot["sessions"] = json!([form]);
        self.snapshot["pet"] = json!({"state":"question","id":form["id"],"request":form["request"],"pose":4,"count":1});
        self.quiet = true;
        self.present_alert(&hint, false, None);
        self.quiet = false;
        if self.page != Page::Detail(key.clone()) {
            return crate::windows::smoke_failure();
        }
        self.refresh();
        self.smoke_ready();
        let rendered = island_row(&self.snapshot) == Some(&form)
            && self.bound.as_ref() == Some(&self.page)
            && read_text(self.detail).contains("哪个更好笑")
            && VIEW.with(|v| {
                let f = v.borrow();
                [
                    Cmd::Choose(key.clone(), 0),
                    Cmd::Choose(key.clone(), 1),
                    Cmd::Other(key),
                ]
                .iter()
                .all(|cmd| f.hits.iter().any(|(_, c)| c == cmd))
                    && f.smoke_named(self.hwnd, "agenthub-zcode.bmp")
            });
        self.history_id = None;
        self.snapshot = original;
        self.page(Page::Tasks);
        self.refresh();
        rendered
    }

    unsafe fn smoke_usage(&mut self) -> bool {
        // These readings are confined to this demo frame. Never probe a
        // real provider in the UI smoke test.
        let original = self.snapshot.clone();
        self.snapshot["providers"] = json!([
            {"agent":"Codex","quota":83,"weekly":8,"source":"演示"},
            {"agent":"Claude Code","quota":22,"weekly":64,"source":"演示"},
            {"agent":"ZCode","quota":0,"weekly":41,"source":"演示"},
            {"agent":"Antigravity","quota":67,"weekly":42,"source":"演示"}
        ]);
        let dock = self.dock;
        let expanded = self.expanded;
        self.expanded = false;
        // Unread badges take precedence over numbers. Exercise all
        // providers in the quota-only state.
        self.snapshot["sessions"] = json!([]);
        for numbers in [false, true] {
            self.snapshot["notifications"]["showUsage"] = json!(numbers);
            for (edge, dpi) in [
                (Dock::Left, 96),
                (Dock::Right, 120),
                (Dock::Free, 192),
                (Dock::Top, 144),
            ] {
                self.dock = edge;
                let frame = self.layout(dpi);
                if !frame.smoke_quota_marks(numbers)
                    || (numbers
                        && edge == Dock::Top
                        && !frame.smoke_named(self.hwnd, "agenthub-quota.bmp"))
                {
                    return crate::windows::smoke_failure();
                }
            }
        }
        self.dock = dock;
        self.expanded = expanded;
        self.snapshot.clone_from(&original);
        let Some(rows) = self.snapshot["providers"].as_array_mut() else {
            return crate::windows::smoke_failure();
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
            return crate::windows::smoke_failure();
        }
        let usage = self.layout(96);
        if usage.hits.iter().any(|(_,c)| matches!(c, Cmd::Meter(_) | Cmd::SessionMeter(_)))
            || !usage.hits.iter().any(|(_,c)| matches!(c,Cmd::Notice(text) if text.contains("MCP 剩余 0 / 100 次") && text.contains("模型额度未知")))
            || !usage.hits.iter().any(|(_,c)| matches!(c,Cmd::Notice(text) if text.contains("剩余 0") && text.contains("剩余 451"))) {
            return crate::windows::smoke_failure();
        }
        // Check hit testing at different scale factors without executing a click.
        self.snapshot["demo"] = json!(false);
        self.snapshot["desktop"] = json!({"agyConnected":true,"zcodeConnected":true});
        self.snapshot["sessions"] = json!([
            {"id":"smoke-codex","agent":"Codex","status":"running"},
            {"id":"smoke-claude","agent":"Claude Code","status":"running"},
            {"id":"smoke-pi","agent":"Pi","liveHook":true,"status":"done"}
        ]);
        self.snapshot["providers"].as_array_mut().unwrap().push(json!({
            "agent":"Pi","tokens":8300,"canStart":false
        }));
        self.page = Page::Start("ZCode");
        let unavailable = self.layout(96);
        if unavailable.input.is_some()
            || unavailable.hits.iter().any(|(_, c)| matches!(c, Cmd::Send(_)))
        {
            return smoke_failure();
        }
        self.page = Page::Usage;
        for dpi in [96, 144, 192] {
            let frame = self.layout(dpi);
            if !frame.hits.iter().any(|(_, c)| matches!(c, Cmd::Notice(note)
                if note.contains("Pi") && note.contains("8.3 K")))
                || (dpi == 96 && !frame.smoke_named(self.hwnd, "agenthub-usage-local.bmp"))
            {
                return smoke_failure();
            }
            for target in std::iter::once(None).chain(AGENTS.into_iter().map(Some)) {
                let Some((area, _)) = frame
                    .hits
                    .iter()
                    .find(|(_, cmd)| *cmd == Cmd::Refresh(target))
                else {
                    return crate::windows::smoke_failure();
                };
                let hit = frame.at(px(dpi, area.0 + area.2 / 2), px(dpi, area.1 + area.3 / 2));
                if hit
                    .and_then(|i| frame.hits.get(i))
                    .is_none_or(|(_, cmd)| *cmd != Cmd::Refresh(target))
                {
                    return crate::windows::smoke_failure();
                }
            }
        }
        // Render the actual native path and draft fields from local fixtures.
        // Remain in the demo sandbox and never send a launch command.
        self.snapshot["demo"] = json!(true);
        self.snapshot["providers"][0] = json!({"agent":"Codex","canStart":true,"quota":83});
        self.snapshot["sessions"][0]["cwd"] = json!(r"D:\Projects\AgentHub");
        self.snapshot["sessions"][1]["cwd"] = json!(r"D:\Projects\Desktop");
        let cwd = std::mem::replace(&mut self.cwd, r"D:\Projects\AgentHub".into());
        let page = Page::Start("Codex");
        self.page(page.clone());
        self.refresh();
        for dpi in [96, 120, 144, 192] {
            let frame = self.layout(dpi);
            for command in [
                Cmd::ProjectFolder(r"D:\Projects\Desktop".into()), Cmd::Browse, Cmd::Send(page.clone())
            ].into_iter().chain(AGENTS.map(Cmd::StartWith)) {
                let Some((a, _)) = frame.hits.iter().find(|(_, c)| *c == command) else {
                    return smoke_failure();
                };
                let hit = frame.at(px(dpi, a.0 + a.2 / 2), px(dpi, a.1 + a.3 / 2));
                if hit.is_none_or(|i| frame.hits[i].1 != command) {
                    return smoke_failure();
                }
            }
        }
        let ok = read_text(self.detail) == self.cwd
            && VIEW.with(|v| v.borrow().smoke_named(self.hwnd, "agenthub-start.bmp"));
        self.page(Page::Usage);
        self.cwd = cwd;
        self.snapshot = original;
        self.refresh();
        ok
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
            return crate::windows::smoke_failure();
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
                return crate::windows::smoke_failure();
            }
        }
        // Simulate the client resolving A and immediately issuing B in
        // the same thread, at the same coordinates. B is local to this test.
        let original = self.snapshot.clone();
        let Some(index) = sessions(&original).iter().position(|r| target(r) == *a) else {
            return crate::windows::smoke_failure();
        };
        let row = &mut self.snapshot["sessions"][index];
        row["request"] = json!("demo-next");
        row["highRisk"] = json!(true);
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
            return crate::windows::smoke_failure();
        }
        self.smoke_ready();
        if !VIEW.with(|v| {
            v.borrow()
                .hits
                .iter()
                .any(|(_, c)| *c == Cmd::Approve(b.clone(), true))
        }) {
            return crate::windows::smoke_failure();
        }
        let row = &mut self.snapshot["sessions"][index];
        row["title"] = json!("发布正式环境地图服务");
        row["approvalTarget"] = json!("发布 · 湖区水深图");
        row["summary"] = json!("新版本发布后将立即对所有用户生效。");
        row["detail"] = json!("目标环境　正式环境\n当前版本　v2.7\n发布版本　v2.8\n生效范围　全部用户");
        self.refresh();
        if !VIEW.with(|v| v.borrow().smoke_named(self.hwnd, "agenthub-high-risk.bmp")) {
            return smoke_failure();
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
            return crate::windows::smoke_failure();
        }
        SendMessageW(self.detail, EM_LINESCROLL, 0, 8);
        let top = SendMessageW(self.detail, EM_GETFIRSTVISIBLELINE, 0, 0);
        self.refresh();
        if top <= 0 || SendMessageW(self.detail, EM_GETFIRSTVISIBLELINE, 0, 0) != top {
            return crate::windows::smoke_failure();
        }
        let old = std::mem::replace(&mut self.snapshot, original);
        self.reveal_prompt(&old);
        self.refresh();
        self.smoke_ready();
        self.page == Page::Detail(a.clone())
    }

    /// Run against the actual top-level window with a visible RichEdit and
    /// unsent draft. Inspect native invalidation, not just the view model.
    unsafe fn smoke_hover(&mut self) -> bool {
        let Some((meter, slot, text)) = VIEW.with(|v| {
            let f = v.borrow();
            let (i, (a, _)) = f
                .hits
                .iter()
                .enumerate()
                .find(|(_, (_, c))| matches!(c, Cmd::Back))?;
            Some((a.scaled(f.dpi), i, f.chat?.scaled(f.dpi)))
        }) else {
            return smoke_failure();
        };
        let center = |r: RECT| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let (x, y) = center(meter);
        let (tx, ty) = center(text);
        let mouse = MSG {
            hwnd: self.hwnd,
            message: WM_MOUSEMOVE,
            lParam: (x | (y << 16)) as isize,
            ..MSG::default()
        };
        let dwell = MSG {
            message: WM_MOUSEHOVER,
            ..mouse
        };
        let unchanged = || VIEW.with(|v| v.borrow().hover == Some(slot));
        let isolated = || {
            let region = CreateRectRgn(0, 0, 0, 0);
            if region.is_null() {
                return false;
            }
            let ok =
                GetUpdateRgn(mouse.hwnd, region, 0) != RGN_ERROR && PtInRegion(region, tx, ty) == 0;
            DeleteObject(region);
            ok
        };
        redraw_panel(self.hwnd);
        if !self.mouse(&mouse) || !unchanged() || !isolated() {
            return smoke_failure();
        }
        UpdateWindow(self.hwnd);
        for _ in 0..24 {
            self.mouse(&mouse);
        }
        if GetUpdateRect(self.hwnd, null_mut(), 0) != 0 {
            return smoke_failure();
        }
        let page = self.page.clone();
        self.mouse(&dwell);
        self.refresh();
        if self.page != page || !unchanged() || !isolated() {
            return smoke_failure();
        }
        self.pointer_left(POINT::default(), self.chat.hwnd);
        self.mouse(&dwell); // previously queued hover, now stale
        if self.page != page
            || !self.expanded
            || !isolated()
            || VIEW.with(|v| v.borrow().hover.is_some())
        {
            return smoke_failure();
        }
        true
    }

    // CI exercises the actual native controls against isolated data, including
    // two equal project names, a hidden draft, readback, and a single approval.
    unsafe fn smoke_chat_avatars(&mut self, draft: &str) -> bool {
        use windows_sys::Win32::UI::Controls::EM_GETSEL;
        if !self.prefs.smoke { return false; }
        let Some(key) = self.chat_target.clone() else { return false };
        let original = self.chat_avatar();
        let page = self.page.clone();
        let hwnd = self.hwnd;
        let screenshot = |name, send| VIEW.with(|v| {
            let f = v.borrow();
            f.input.is_some() && f.chat.is_some()
                && f.hits.iter().any(|(_, c)| *c == Cmd::ChatAvatarMenu(key.clone()))
                && f.hits.iter().any(|(_, c)| *c == Cmd::Send(page.clone())) == send
                && f.smoke_named(hwnd, name)
        });

        // Changing decoration while reading must preserve the transcript and
        // the native EDIT selection, without rebinding or submitting the draft.
        self.act(Cmd::ChatAvatar(key.clone(), chat::Avatar::Agent));
        self.chat.bottom();
        if !screenshot("agenthub-detail.bmp", true) { return false; }
        let Some(row) = resolve(&self.snapshot, &key) else {return false};
        if !self.chat.smoke_table(history(row), || screenshot("agenthub-detail-tools.bmp", true)) {
            return smoke_failure();
        }
        if !self.chat.smoke_links(&key, row, || screenshot("agenthub-detail-links.bmp", true)) {
            return smoke_failure();
        }
        if !self.chat.smoke_work_toggle() {return smoke_failure()}
        self.refresh();
        if !screenshot("agenthub-detail-work.bmp", true) || !self.chat.smoke_work_toggle() {
            return smoke_failure();
        }
        self.refresh();
        self.chat.bottom();
        self.chat.scroll(-4);
        let first = self.chat.first();
        SendMessageW(self.input, EM_SETSEL, 2, 4);
        self.act(Cmd::ChatAvatar(key.clone(), chat::Avatar::Pet));
        if self.chat.first() != first || SendMessageW(self.input, EM_GETSEL, 0, 0) != (2 | (4 << 16)) {
            eprintln!("avatar scroll {first} -> {}, selection {}", self.chat.first(), SendMessageW(self.input, EM_GETSEL, 0, 0));
            return smoke_failure();
        }
        SendMessageW(self.input, EM_SETSEL, usize::MAX, -1);
        self.chat.bottom();
        for (mode, name) in [
            (chat::Avatar::Pet, "agenthub-detail-pet.bmp"),
            (chat::Avatar::Hidden, "agenthub-detail-hidden.bmp"),
        ] {
            self.act(Cmd::ChatAvatar(key.clone(), mode));
            if self.chat_avatar() != mode || self.bound.as_ref() != Some(&page)
                || self.chat_target.as_ref() != Some(&key) || read_text(self.input) != draft
                || !screenshot(name, true) {
                return smoke_failure();
            }
        }
        self.act(Cmd::ChatAvatar(key.clone(), original));
        SetWindowTextW(self.input, wide("请对比变化前后的影像，\r\n标出有明显差异的区域，\r\n再按面积排序。").as_ptr());
        self.refresh();
        if self.draft_lines() != 3 || !screenshot("agenthub-detail-multiline.bmp", true) {
            return smoke_failure();
        }
        SetWindowTextW(self.input, wide("   ").as_ptr());
        self.refresh();
        if self.has_draft() {return smoke_failure()}
        SetWindowTextW(self.input, wide("").as_ptr());
        self.refresh();
        let revision = EDIT_REVISION.get();
        if visible_reply_hint(self.input).as_deref() != Some("向 Antigravity 发送消息…")
            || !screenshot("agenthub-detail-empty.bmp", false) {
            return false;
        }
        // Exercise a status change with the same editor, request and draft.
        let Some(index) = sessions(&self.snapshot).iter().position(|row| target(row) == key) else {
            return false;
        };
        let before = self.snapshot["sessions"][index]["status"].take();
        self.snapshot["sessions"][index]["status"] = json!("running");
        self.refresh();
        let running = visible_reply_hint(self.input).as_deref() == Some("补充指令…")
            && screenshot("agenthub-detail-running.bmp", false);
        self.snapshot["sessions"][index]["status"] = before;
        let previous = COMPOSING.replace(true);
        let composing = visible_reply_hint(self.input).is_none();
        COMPOSING.set(previous);
        if !running || !composing || !read_text(self.input).is_empty()
            || revision != EDIT_REVISION.get() {
            return false;
        }
        // Tool activity belongs to the scrolling transcript. Neither native
        // control should change its bounds when the hint appears.
        let saved = self.snapshot["sessions"][index].take();
        let mut codex = saved.clone();
        for (field, value) in [
            ("agent", json!("Codex")), ("status", json!("running")),
            ("sourceId", json!("codex:fixture")), ("relay", json!("enqueue")),
            ("verified", json!(true)), ("readonly", json!(false)),
            ("canReply", json!(true)), ("canText", json!(true)),
        ] { codex[field] = value; }
        self.snapshot["sessions"][index] = codex;
        let quiet = self.layout(144);
        let search = "正在搜索网页 · Sentinel-2 水面提取与季节变化对比";
        self.snapshot["sessions"][index]["liveActivity"] = json!(search);
        self.refresh();
        let active = self.layout(144);
        self.chat.bottom();
        let captured = screenshot("agenthub-detail-search.bmp", false);
        self.chat.scroll(-100);
        let scrolled = screenshot("agenthub-detail-activity-scrolled.bmp", false);
        self.chat.bottom();
        self.chat.source = true;
        let raw = self.layout(144);
        self.chat.source = false;
        self.snapshot["sessions"][index] = saved;
        if !captured || !scrolled || quiet.input != active.input || raw.chat != quiet.chat
            || !self.chat.has_activity(search) || active.smoke_has_text(search) || raw.smoke_has_text(search)
            || self.layout(144).smoke_has_text("已完成")
            || quiet.chat.is_none() || quiet.chat != active.chat
        {
            return smoke_failure();
        }
        SetWindowTextW(self.input, wide(draft).as_ptr());
        self.refresh();
        self.chat_avatar() == original && read_text(self.input) == draft
            && visible_reply_hint(self.input).is_none()
    }

    unsafe fn smoke_actions(&mut self) -> bool {
        if !self.demo()
            || !self.smoke_pet()
            || !self.smoke_notifications()
            || !self.smoke_notice()
            || !self.smoke_zcode_notice()
            || !self.smoke_list()
        {
            return crate::windows::smoke_failure();
        }
        // Regression test: live slot_tick() with synchronous RDW_UPDATENOW must NEVER
        // panic with RefCell double-borrow on VIEW!
        self.slot_tick();
        self.slot_tick();
        let find = |status: &str| {
            sessions(&self.snapshot)
                .iter()
                .find(|t| s(t, "status") == status)
                .map(target)
        };
        let (Some(q), Some(a)) = (find("question"), find("approval")) else {
            return crate::windows::smoke_failure();
        };
        self.act(Cmd::Fold);
        if !self.smoke_shell_motion() || !taskbar::smoke(self.hwnd) || !self.smoke_island()
            || !self.preferences_frame(96).smoke_named(self.hwnd, "agenthub-settings.bmp")
            || !self.smoke_fold_layout()
            || !VIEW.with(|v| v.borrow().smoke_named(self.hwnd, "agenthub-pill.bmp"))
        {
            return crate::windows::smoke_failure();
        }
        // Dwell previews the matching conversation or the inbox without taking focus.
        // Verify the fused Top Notch and Left Edge silhouettes as well.
        let old_dock = self.dock;
        {
            self.dock = Dock::Top;
            self.expanded = false;
            let collapsed_notch = self.layout(144);
            if !collapsed_notch.notch
                || !collapsed_notch.smoke_named(self.hwnd, "agenthub-notch-collapsed.bmp")
            {
                return smoke_failure();
            }
            self.expanded = true;
            self.page = Page::Tasks;
            let mut notch_frame = self.layout(144);
            notch_frame.present_liquid(
                notch_frame.panel.map_or(0.0, |p| p.3 as f32),
                0,
                1.0,
                0.0,
                kinetics::EAR_OPEN,
                0.0,
            );
            if !notch_frame.notch
                || !notch_frame.smoke_named(self.hwnd, "agenthub-notch.bmp")
            {
                return smoke_failure();
            }
            self.dock = Dock::Left;
            let mut left_frame = self.layout(144);
            left_frame.present_liquid(
                left_frame.panel.map_or(0.0, |p| p.3 as f32),
                0,
                1.0,
                0.0,
                kinetics::EAR_OPEN,
                0.0,
            );
            if left_frame.form != outline::ShellForm::Left
                || !left_frame.smoke_named(self.hwnd, "agenthub-left-edge.bmp")
            {
                return smoke_failure();
            }
            self.expanded = false;
        }
        self.dock = old_dock;
        self.refresh();
        let dwell = |app: &mut App, x: i32, y: i32| {
            for message in [WM_MOUSEMOVE, WM_MOUSEHOVER] {
                app.mouse(&MSG {
                    hwnd: app.hwnd,
                    message,
                    lParam: (x | (y << 16)) as isize,
                    ..MSG::default()
                });
            }
        };
        let Some((hit, key)) = VIEW.with(|v| {
            let f = v.borrow();
            f.hits.iter().find_map(|(a, c)| match c {
                Cmd::SessionMeter(key) => Some((a.scaled(f.dpi), key.clone())),
                _ => None,
            })
        }) else { return smoke_failure(); };
        let focus = GetFocus();
        dwell(self, (hit.left + hit.right) / 2, (hit.top + hit.bottom) / 2);
        if !self.can_auto_fold() || self.page != Page::Detail(key) || self.choice.is_some()
            || self.scope.is_some() || self.tab != 0 || GetFocus() != focus
        {
            return smoke_failure();
        }
        self.fold();
        self.refresh();
        let (x, y) = VIEW.with(|v| {
            let f = v.borrow();
            let r = f.strip_bounds();
            (r.left + px(f.dpi, 5), (r.top + r.bottom) / 2)
        });
        dwell(self, x, y);
        if !self.can_auto_fold() || self.page != Page::Tasks || self.scope.is_some() || self.tab != 0 {
            return smoke_failure();
        }
        for dock in [Dock::Free, Dock::Top, Dock::Bottom, Dock::Left, Dock::Right] {
            self.dock = dock;
            let tip = self.layout(144);
            if !tip.hits.iter().any(|(_, c)| matches!(c, Cmd::Open(_)))
                || !tip.hits.iter().any(|(_, c)| matches!(c, Cmd::Usage))
                || tip.smoke_has_text("已完成") || tip.smoke_has_text("用量概览")
            {
                return smoke_failure();
            }
            if dock == Dock::Free && !tip.smoke_named(self.hwnd, "agenthub-preview.bmp") {
                return smoke_failure();
            }
            let Some(a) = tip.panel else {
                return smoke_failure();
            };
            let aligned = match tip.form {
                outline::ShellForm::Bottom => a.1 + a.3 == tip.strip.1 + tip.strip.3,
                outline::ShellForm::Left => a.0 == tip.strip.0,
                outline::ShellForm::Right => a.0 + a.2 == tip.strip.0 + tip.strip.2,
                _ => a.1 == tip.strip.1,
            };
            if !aligned || !tip.joined
                || tip.hits.iter().any(|(_, c)| matches!(c, Cmd::SessionMeter(_) | Cmd::Meter(_)))
                || tip.input.is_some()
                || tip.detail.is_some()
                || tip.hits.iter().any(|(a, _)| {
                    a.0 < 0 || a.1 < 0 || a.0 + a.2 > tip.width || a.1 + a.3 > tip.height
                })
            {
                return crate::windows::smoke_failure();
            }
        }
        self.dock = old_dock;
        self.fold();
        if !self.smoke_context_review() {
            return smoke_failure();
        }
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
                "## 水面变化汇总\n水面新增 **1.9 km²**，详见 [湖区变化.md](D:/project/湖区变化.md)（[Markdown](https://commonmark.org/)）。\n\n|区域|新增面积|状态|\n|---|---:|---|\n|西岸|0.7 km²|已核实|\n|北侧河口|1.2 km²|待复核|",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let stamp = 1800000000u64 + idx as u64 * 120;
            history.push(json!({"role":"user","text":user,"at":stamp}));
            let mut answer = json!({"role":"assistant","text":agent,"at":stamp+89,"md":agenthub::markdown(agent)});
            if idx == 4 {
                history.push(json!({"role":"assistant","text":"正在核对西岸和北侧河口的新增面积。","at":stamp+20}));
                answer["workSeconds"] = json!(174);
                answer["workSummary"] = json!("执行了 1 条命令，搜索了 5 次网页");
            }
            history.push(answer);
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
            return crate::windows::smoke_failure();
        };
        rows.push(sample);
        self.page(shown.clone());
        self.refresh();
        if self.bound.as_ref() != Some(&shown)
            || self.chat_target.is_none()
            || self.rendered.is_some()
        {
            return crate::windows::smoke_failure();
        }
        let example = "把变化最明显的区域标在地图上。";
        SetWindowTextW(self.input, wide(example).as_ptr());
        let end = self.chat.first();
        self.chat.scroll(-4);
        let earlier = self.chat.first();
        if end <= 0 || earlier >= end {
            return crate::windows::smoke_failure();
        }
        self.refresh();
        if !self.smoke_hover() || self.chat.first() != earlier || read_text(self.input) != example {
            return crate::windows::smoke_failure();
        }
        self.chat.bottom();
        let actions = self.layout(self.dpi);
        if actions
            .hits
            .iter()
            .any(|(_, c)| matches!(c, Cmd::New | Cmd::Project(_) | Cmd::WithContext(_) | Cmd::Send(_)))
            || !VIEW.with(|v| v.borrow().smoke_named(self.hwnd, "agenthub-detail-readonly.bmp"))
        {
            return crate::windows::smoke_failure();
        }
        let Page::Detail(ref key) = shown else {return smoke_failure()};
        if !actions.hits.iter().any(|(_,cmd)| cmd==&Cmd::DetailMenu(key.clone())) {
            return smoke_failure();
        }
        let secondary = self.detail_actions(key);
        for action in ["copy", "latest", "earlier"] {
            let exists = actions.hits.iter().map(|(_,cmd)|cmd)
                .chain(secondary.iter().map(|(_,cmd)|cmd)).any(|cmd| {
                matches!(
                    (action, cmd),
                    ("copy", Cmd::CopyDraft(_))
                        | ("latest", Cmd::Latest(_))
                        | ("earlier", Cmd::LoadEarlier(_))
                )
            });
            if !exists {
                return crate::windows::smoke_failure();
            }
        }
        if self.chat.first() <= earlier {
            return crate::windows::smoke_failure();
        }
        // Switch the same in-memory conversation to a verified desktop target.
        // Inspect controls without submitting, saving files or touching the clipboard.
        let Some(sample) = self.snapshot["sessions"]
            .as_array_mut()
            .and_then(|rows| rows.last_mut())
        else {
            return crate::windows::smoke_failure();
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
        if !raw.contains("**1.9")
            || formatted.contains("**1.9")
            || !formatted.contains("水面变化汇总")
            || read_text(self.input) != example
        {
            return crate::windows::smoke_failure();
        }
        let actions = self.layout(self.dpi);
        let Some(key)=self.chat_target.as_ref() else {return smoke_failure()};
        let secondary = self.detail_actions(key);
        for action in ["source", "copy", "save", "send"] {
            if !actions.hits.iter().map(|(_,cmd)|cmd)
                .chain(secondary.iter().map(|(_,cmd)|cmd)).any(|cmd| {
                matches!(
                    (action, cmd),
                    ("source", Cmd::Markdown(_, true))
                        | ("copy", Cmd::Export(_, false))
                        | ("save", Cmd::Export(_, true))
                        | ("send", Cmd::Send(_))
                )
            }) {
                return crate::windows::smoke_failure();
            }
        }
        let active = self.page.clone();
        self.chat.bottom();
        self.dock = Dock::Taskbar;
        self.refresh();
        if self.page != active
            || read_text(self.input) != example
            || read_fixture(self.chat.hwnd) != formatted
            || !VIEW.with(|v| {
                let f = v.borrow();
                f.material == 0
                    && f.cover.is_none()
                    && f.smoke_named(self.hwnd, "agenthub-obsidian.bmp")
            })
        {
            return smoke_failure();
        }
        self.dock = old_dock;
        self.refresh();
        if !self.smoke_chat_avatars(example)
            || !self.smoke_fold_editor(example)
        {
            return crate::windows::smoke_failure();
        }
        self.bound = None;
        self.page = Page::Tasks;
        self.snapshot();
        let empty = json!({"sessions":[],"demo":true});
        self.quiet = true;
        self.reveal_prompt(&empty);
        self.quiet = false;
        if self.page != Page::Tasks {
            return crate::windows::smoke_failure();
        }
        let mut prior = self.snapshot.clone();
        prior["sessions"]
            .as_array_mut()
            .unwrap()
            .retain(|v| target(v) != q);
        self.reveal_prompt(&prior);
        if self.page != Page::Detail(q.clone()) {
            return crate::windows::smoke_failure();
        }
        self.refresh();
        if self.rendered.is_none() || self.bound.is_none() {
            return crate::windows::smoke_failure();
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
            return crate::windows::smoke_failure();
        }
        self.smoke_ready();
        let mut held = key(VK_RETURN);
        held.lParam = 1 << 30;
        if !self.prompt_key(&held, VK_RETURN, false) || resolve(&self.snapshot, &q).is_none() {
            return crate::windows::smoke_failure();
        }
        if !VIEW.with(|v| v.borrow().smoke_named(self.hwnd, "agenthub-question.bmp")) {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::NextPrompt(q.clone()));
        if self.page != Page::Detail(a.clone()) {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::PreviousPrompt(a.clone()));
        if self.page != Page::Detail(q.clone()) || read_text(self.input) != "自己的选项" {
            return crate::windows::smoke_failure();
        }
        let stale = Target {
            id: q.id.clone(),
            request: "expired".into(),
        };
        self.act(Cmd::Skip(stale));
        if self.error.is_empty() || resolve(&self.snapshot, &q).is_none() {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::Open(q.clone()));
        let draft = "先重试 3 次，仍然失败就记录图幅编号。";
        SetWindowTextW(self.input, wide(draft).as_ptr());
        self.outside_click(self.input);
        if !self.expanded {
            return smoke_failure();
        }
        self.outside_click(GetDesktopWindow());
        if self.expanded || resolve(&self.snapshot, &q).is_none() {
            return crate::windows::smoke_failure();
        }
        // A completion with auto-open enabled must not steal the folded
        // editor or replace the user's unfinished answer.
        let Some(done) = sessions(&self.snapshot)
            .iter()
            .find(|row| row["status"] == "done")
            .map(target)
        else {
            return crate::windows::smoke_failure();
        };
        self.present_alert(
            &self.snapshot.clone(),
            false,
            Some(Alert {
                key: done,
                waiting: false,
                sound: false,
                popup: true,
            }),
        );
        if self.expanded || self.page != Page::Detail(q.clone()) {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::Fold);
        self.update(true);
        if read_text(self.input) != draft {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::Usage);
        if !self.smoke_usage() {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::Open(q.clone()));
        if read_text(self.input) != draft {
            return crate::windows::smoke_failure();
        }
        self.smoke_ready();
        self.act(Cmd::Send(Page::Detail(q.clone())));
        if !self.error.is_empty()
            || resolve(&self.snapshot, &q).is_some()
            || self.expanded
            || self.page != Page::Tasks
            || resolve(&self.snapshot, &a).is_none()
        {
            return crate::windows::smoke_failure();
        }
        self.act(Cmd::Open(a.clone()));
        if !self.smoke_approval(&a) {
            return crate::windows::smoke_failure();
        }
        let latest = agenthub::request(json!({"op":"snapshot"}));
        if !resolve(&self.snapshot, &a).is_some_and(|shown| same_approval(&latest, shown, wall_ms())) {
            return crate::windows::smoke_failure();
        }
        let changed = "注入的过期请求";
        SetWindowTextW(self.detail, wide(changed).as_ptr());
        self.act(Cmd::Approve(a.clone(), true));
        if self.error.is_empty() || resolve(&self.snapshot, &a).is_none() {
            return crate::windows::smoke_failure();
        }
        self.detail_value.clear();
        self.refresh();
        self.act(Cmd::Approve(a.clone(), false));
        !self.expanded && self.error.is_empty() && resolve(&self.snapshot, &a).is_none()
    }
    unsafe fn tray_menu(&self, context: Option<Target>) -> Option<(HMENU, Vec<(String, Cmd)>)> {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        let mut commands = Vec::new();
        let selected = match &self.page {
            Page::Detail(key) if resolve(&self.snapshot, key).is_some() => Some(key.clone()),
            _ => None,
        };
        let destination = context
            .or_else(|| selected.clone().filter(|_| self.expanded && !self.hidden))
            .or_else(|| inbox_target(&self.snapshot, &self.alerts))
            .or(selected)
            .or_else(|| self.balloon.clone());
        if let Some(row) = destination
            .as_ref()
            .and_then(|k| resolve(&self.snapshot, k))
        {
            let title = headline(row)
                .chars()
                .filter(|c| !c.is_control())
                .take(23)
                .collect::<String>()
                .replace('&', "&&");
            let (label, action) = if let Some(link) = native_link(row) {
                ("回到原会话", Cmd::Jump(link))
            } else {
                ("查看会话详情", Cmd::Open(target(row)))
            };
            commands.push((format!("{label}  ·  {title}"), action));
        }
        commands.extend(
            [
                ("显示会话", Cmd::AllAgents),
                (if self.dock == Dock::Taskbar && !self.hidden {
                    self.band.status()
                } else { "嵌入任务栏" }, Cmd::Dock(Dock::Taskbar)),
                ("查看用量", Cmd::Usage),
                ("悬浮窗设置", Cmd::Settings),
                ("通知设置", Cmd::Notifications),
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
                ("底部停靠", Cmd::Dock(Dock::Bottom)),
                ("左侧停靠", Cmd::Dock(Dock::Left)),
                ("右侧停靠", Cmd::Dock(Dock::Right)),
                ("最小化到托盘", Cmd::Hide),
                ("退出 AgentHub", Cmd::Quit),
            ]
            .map(|(name, cmd)| (name.to_owned(), cmd)),
        );
        for (i, (text, cmd)) in commands.iter().enumerate() {
            let checked = matches!(cmd, Cmd::Dock(mode) if *mode == self.dock && !self.hidden);
            let flags = if checked { MF_STRING | MF_CHECKED } else { MF_STRING };
            if AppendMenuW(menu, flags, i + 1, wide(text).as_ptr()) == 0 {
                DestroyMenu(menu);
                return None;
            }
        }
        Some((menu, commands))
    }

    unsafe fn popup(&mut self, on_panel: bool) {
        let context = if on_panel && self.expanded && !self.hidden {
            let mut p = cursor();
            ScreenToClient(self.hwnd, &mut p);
            VIEW.with(|v| {
                let frame = v.borrow();
                match &frame.hits[frame.at(p.x, p.y)?].1 {
                    Cmd::Jump(link) => Some(link.key.clone()),
                    Cmd::Open(key) => Some(key.clone()),
                    _ => None,
                }
            })
        } else {
            None
        };
        let Some((menu, commands)) = self.tray_menu(context) else {
            self.alert_open(false);
            return;
        };
        self.run_menu(menu,commands);
    }
    unsafe fn detail_menu(&mut self, commands: Vec<(String, Cmd)>, checked: Option<usize>) {
        if commands.is_empty() { return; }
        let menu = CreatePopupMenu();
        if menu.is_null() { return; }
        for (i, (label, _)) in commands.iter().enumerate() {
            let flags = MF_STRING | if checked == Some(i) { MF_CHECKED } else { 0 };
            if AppendMenuW(menu, flags, i + 1, wide(label).as_ptr()) == 0 {
                DestroyMenu(menu);
                return;
            }
        }
        self.run_menu(menu, commands);
    }

    unsafe fn run_menu(&mut self, menu: HMENU, commands: Vec<(String,Cmd)>) {
        let p = cursor();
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
        // Release the foreground menu loop even after the user dismisses it.
        // Otherwise the next notification-area menu can close immediately.
        PostMessageW(self.hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        if i > 0 {
            if let Some((_, cmd)) = commands.get(i as usize - 1) {
                self.act(cmd.clone());
            }
        }
    }
    // A notification can remain visible while the user is answering the
    // automatically opened request. Keep its choice, scroll and editor.
    unsafe fn open_notified_detail(&mut self, key: Target) {
        if self.page == Page::Detail(key.clone()) {
            self.hidden = false;
            self.pinned = true;
            self.expanded = true;
            self.dismiss_at = None;
            KillTimer(self.hwnd, FINISHED_CLOSE);
            self.refresh();
        } else {
            self.act(Cmd::Open(key));
        }
    }
    unsafe fn alert_open(&mut self, notify: bool) {
        if notify {
            if let Some(key) = self
                .balloon
                .clone()
                .filter(|k| resolve(&self.snapshot, k).is_some())
            {
                if let Some(link) =
                    notification_link(&self.snapshot, &key, self.balloon_native.as_ref())
                        .filter(|_| resolve(&self.snapshot, &key).is_some_and(|t| t["nativePending"] == true))
                {
                    self.act(Cmd::Jump(link));
                    return;
                }
                self.open_notified_detail(key);
            } else {
                // A stale notification is never a shortcut to a different
                // request, even if another card happens to head the queue.
                self.page(Page::Tasks);
                self.tab = 0;
                self.reset_list();
                self.error = "通知对应的会话已变化，请重新选择。".into();
                self.refresh();
            }
            SetForegroundWindow(self.hwnd);
            return;
        }
        let key =
            inbox_target(&self.snapshot, &self.alerts).or_else(|| first_pending(&self.snapshot));
        self.open_inbox(key);
    }

    unsafe fn open_inbox(&mut self, key: Option<Target>) {
        // A passive log view should not hide a real request when the pet
        // is clicked. Preserve an explicitly selected card or an editor.
        let live = key
            .as_ref()
            .and_then(|k| resolve(&self.snapshot, k))
            .is_some_and(|r| waiting_notice(r) || r["status"] == "done");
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
                .map_or(Cmd::AllAgents, Cmd::Open);
            self.act(cmd);
        }
        SetForegroundWindow(self.hwnd);
    }
    unsafe fn cancel_exit(&mut self) {
        if self.hover_exit.cancel() {
            KillTimer(self.hwnd, AUTO_CLOSE);
        }
    }

    unsafe fn track_pointer(&self) {
        let mut tm = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE | TME_HOVER,
            hwndTrack: self.hwnd,
            dwHoverTime: self.timing_ms(Slider::Enter),
        };
        TrackMouseEvent(&mut tm);
    }

    unsafe fn pointer_left(&mut self, mut pt: POINT, dest: HWND) {
        if dest == self.hwnd {
            // A resize or transparent corner can queue LEAVE *after* re-entry.
            self.cancel_exit();
            self.track_pointer();
            return;
        }
        VIEW.with(|v| v.borrow_mut().set_hover(self.hwnd, None));
        if dest == self.input || dest == self.detail || dest == self.search_edit || dest == self.chat.hwnd {
            // Moving from the panel into a native child isn't leaving the HUD.
            self.cancel_exit();
            return;
        }
        if self.press.is_some() || !self.can_auto_fold() {
            return;
        }
        ScreenToClient(self.hwnd, &mut pt);
        let crossing = VIEW.with(|v| v.borrow().crossing(pt));
        let ms = self.timing_ms(Slider::Leave);
        let delay = self.hover_exit.arm_for(
            std::time::Instant::now(),
            if crossing { ms.max(680) } else { ms },
        );
        SetTimer(self.hwnd, AUTO_CLOSE, delay, None);
    }
    fn can_auto_fold(&self) -> bool {
        self.expanded && !self.pinned && matches!(self.page, Page::Tasks | Page::Usage | Page::Detail(_))
    }
    fn meter_destination(&self, name: &'static str) -> (Option<&'static str>, Page) {
        let visible = sessions(&self.snapshot).iter()
            .any(|r| r["agent"] == name && visible_session(&self.snapshot, r));
        let page = single_session(&self.snapshot, name).map_or(Page::Tasks, Page::Detail);
        (visible.then_some(name), page)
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
                    activity_row(&self.snapshot)
                        .map(|row| Cmd::Open(target(row)))
                        .unwrap_or(Cmd::Toggle)
                } else if let Some(c) = hit() {
                    c
                } else if self.dock == Dock::Free && VIEW.with(|view| {
                    let f = view.borrow();
                    f.dpi > 0 && f.panel.is_some_and(|p| {
                        Area(p.0, p.1, p.2, 50).contains(x * 96 / f.dpi, y * 96 / f.dpi)
                    })
                }) {
                    // Empty space in expanded header bar starts a Free Floating drag without clicking anything.
                    Cmd::Toggle
                } else {
                    return true;
                };
                let draggable = pet
                    || VIEW.with(|view| {
                        let f = view.borrow();
                        if f.dpi <= 0 {
                            return false;
                        }
                        let lx = x * 96 / f.dpi;
                        let ly = y * 96 / f.dpi;
                        if !f.joined && f.strip.contains(lx, ly) {
                            return true;
                        }
                        // Free Floating also supports dragging by the expanded command deck header
                        // (top 50 DIPs of the panel) without hijacking interactive controls.
                        self.dock == Dock::Free
                            && f.panel.is_some_and(|p| Area(p.0, p.1, p.2, 50).contains(lx, ly))
                            && matches!(c, Cmd::Toggle)
                    });
                self.focused = None;
                self.press = Some(Press {
                    point: cursor(),
                    origin: bounds(m.hwnd),
                    pan: (!draggable && self.page == Page::Tasks
                        && matches!(c, Cmd::Open(_) | Cmd::Jump(_)))
                        .then(|| list::ListPan::new(y)),
                    cmd: c,
                    drag: false,
                    draggable,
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
                    if let Some(pan) = p.pan.as_mut() {
                        if let Some(delta) = pan.update(y, self.dpi) {
                            self.pan_list(delta);
                        }
                        return true;
                    }
                    let at = cursor();
                    let dx = at.x - p.point.x;
                    let dy = at.y - p.point.y;
                    // Exact 5px Euclidean click/drag anti-mistouch threshold (`Math.hypot(dx, dy) >= 5`).
                    let thresh = px(self.dpi, 5) as f32;
                    let dist = ((dx * dx + dy * dy) as f32).sqrt();
                    if p.draggable && (dist >= thresh || p.drag) {
                        p.drag = true;
                        let wa = work(at);
                        let grip = if pet {
                            RECT {
                                left: 0, top: 0,
                                right: p.origin.right - p.origin.left,
                                bottom: p.origin.bottom - p.origin.top,
                            }
                        } else {
                            VIEW.with(|view| {
                                let frame = view.borrow();
                                frame.strip.scaled(frame.dpi)
                            })
                        };
                        let POINT { x: nx, y: ny } = taskbar::drag_origin(
                            POINT { x: p.origin.left + dx, y: p.origin.top + dy },
                            grip, wa, px(self.dpi, 8),
                        );
                        SetWindowPos(
                            m.hwnd,
                            HWND_TOPMOST,
                            nx,
                            ny,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                        if !pet {
                            self.motion.fringe.align(nx, ny);
                            self.backdrop.follow(self.hwnd);
                        }
                    }
                } else if !pet {
                    // A pointer coming back to the strip can reverse the fold.
                    // The closing card itself must never arm another hover.
                    if !self.expanded && self.motion.panel.moving() && !VIEW.with(|v| {
                        let frame = v.borrow();
                        PtInRect(&frame.strip.scaled(frame.dpi), POINT { x, y }) != 0
                    }) { return true; }
                    self.cancel_exit();
                    self.track_pointer();
                    VIEW.with(|v| {
                        let mut frame = v.borrow_mut();
                        let h = if self.scroll.moving() { None } else { frame.at(x, y) };
                        frame.set_hover(self.hwnd, h);
                    });
                }
            }
            WM_LBUTTONUP => {
                let Some(mut p) = self.press.take() else {
                    return true;
                };
                if GetCapture() != p.hwnd {
                    return true;
                }
                ReleaseCapture();
                // The final position can arrive without a matching mouse-move.
                if let Some(delta) = p.pan.as_mut().and_then(|pan| pan.update(y, self.dpi)) {
                    self.pan_list(delta);
                    return true;
                }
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
                        let old_side = matches!(self.dock, Dock::Left | Dock::Right);
                        let sr = VIEW.with(|view| {
                            let f = view.borrow();
                            f.strip.scaled(f.dpi)
                        });
                        let snap = px(self.dpi, 24);
                        self.dock = if at.y <= r.top + snap {
                            Dock::Top
                        } else if at.y >= r.bottom - snap {
                            Dock::Bottom
                        } else if at.x <= r.left + snap {
                            Dock::Left
                        } else if at.x >= r.right - snap {
                            Dock::Right
                        } else {
                            Dock::Free
                        };
                        let raw_anchor = if old_side && self.dock == Dock::Free {
                            let row = self.anchored_layout(self.dpi, r).0.strip.scaled(self.dpi);
                            taskbar::horizontal_drop(
                                at, p.point.y - p.origin.top - sr.top, sr.bottom - sr.top,
                                row.right - row.left, row.bottom - row.top,
                            )
                        } else {
                            POINT {
                                x: pos.left + (sr.left + sr.right) / 2,
                                y: pos.top + sr.top,
                            }
                        };
                        self.position = taskbar::clamp_free_anchor(raw_anchor, r, px(self.dpi, 16));
                        taskbar::persist(self.dock, self.prefs.smoke);
                        if self.dock == Dock::Free {
                            taskbar::persist_free_anchor(self.position, self.prefs.smoke);
                        }
                    }
                    self.refresh();
                } else if pet {
                    // Matching both edges of the press prevents a new review
                    // arriving under the pointer from taking the old click.
                    let live = activity_row(&self.snapshot).map(target);
                    match (p.cmd, live) {
                        (Cmd::Open(key), Some(current)) if key == current => {
                            self.open_inbox(Some(key));
                        }
                        (Cmd::Toggle, None) => self.alert_open(false),
                        _ => self.refresh(),
                    }
                } else if hit() == Some(p.cmd.clone()) {
                    self.act(p.cmd);
                }
            }
            WM_MOUSEHOVER if !pet && !self.expanded && self.press.is_none() => {
                // Ignore an old hover timer fired after leaving/reflow.
                if !VIEW.with(|v| {
                    let f = v.borrow();
                    PtInRect(&f.strip.scaled(f.dpi), POINT { x, y }) != 0
                        && f.hover.is_some() && f.hover == f.at(x, y)
                }) {
                    return true;
                }
                // Preview exactly the item under the pointer, without activating
                // the window or preselecting an answer in a pending prompt.
                let (scope, page) = match hit() {
                    Some(Cmd::SessionMeter(key) | Cmd::Open(key)) => {
                        if !resolve(&self.snapshot, &key).is_some_and(|r| visible_session(&self.snapshot, r)) {
                            return true;
                        }
                        (None, Page::Detail(key))
                    }
                    Some(Cmd::Meter(name)) => self.meter_destination(name),
                    Some(Cmd::AllAgents | Cmd::Toggle) => (None, Page::Tasks),
                    _ => return true,
                };
                self.scope_list(scope);
                self.tab = 0;
                self.navigate(page, false);
                self.pinned = false;
                self.refresh();
            }
            WM_MOUSELEAVE if !pet => {
                let pt = cursor();
                self.pointer_left(pt, WindowFromPoint(pt));
            }
            WM_MOUSEWHEEL if !pet && self.page == Page::Tasks => {
                self.list_wheel((m.wParam >> 16) as i16);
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
        if m.hwnd == self.search_edit {
            if !self.searching_tasks() || !self.expanded || self.hidden {
                return true;
            }
            if SEARCH_COMPOSING.get() {
                return false;
            }
            if key == VK_RETURN {
                if !ctrl && m.lParam & (1 << 30) == 0 {
                    self.update_task_search();
                    let first = self.task_rows().first().map(|r| target(r));
                    if let Some(key) = first { self.act(Cmd::Open(key)); }
                }
                return true;
            }
        }
        if !ctrl && (m.hwnd == self.hwnd || m.hwnd == self.search_edit)
            && GetKeyState(VK_SHIFT as i32) >= 0 && GetKeyState(VK_MENU as i32) >= 0
            && self.list_key(key)
        {
            return true;
        }
        if ctrl && key == VK_G && self.page == Page::Tasks && self.expanded && !self.hidden {
            self.act(Cmd::Group(match self.grouping {
                GroupMode::Agent => GroupMode::Status,
                GroupMode::Status => GroupMode::Agent,
            }));
            return true;
        }
        if ctrl && key == VK_F && self.page == Page::Tasks && self.expanded && !self.hidden {
            self.act(Cmd::TaskSearch);
            return true;
        }
        if ctrl && key == VK_O && self.expanded && !self.hidden && !self.demo() && !COMPOSING.get() {
            if let Page::Detail(k) = &self.page {
                if let Some(link) = resolve(&self.snapshot, k).and_then(native_link) {
                    self.act(Cmd::Jump(link));
                    return true;
                }
            }
        }
        if self.prompt_key(m, key, ctrl) {
            return true;
        }
        if ctrl && key == VK_A && [self.chat.hwnd, self.input, self.search_edit, self.detail].contains(&m.hwnd) {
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
            if self.searching_tasks() {
                self.act(Cmd::EndTaskSearch);
            } else if self.page != Page::Tasks {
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
        if m.hwnd == self.input && key == VK_RETURN {
            if COMPOSING.get() || GetKeyState(VK_SHIFT as i32) < 0
                || GetKeyState(VK_MENU as i32) < 0 {
                return false;
            }
            if m.lParam & (1 << 30) == 0 && self.expanded && !self.hidden
                && self.bound.as_ref() == Some(&self.page)
            {
                if let Page::Detail(k) = &self.page {
                    let Some(t) = resolve(&self.snapshot, k) else { return true };
                    if t["status"] == "approval" { return true; }
                    if local_composer(t) && !can_edit(t)
                        && !matches!(s(t, "relay"), "agyCheck" | "agyChecking") {
                        self.error = "原会话未连接。草稿已保留，可复制到原窗口。".into();
                        self.refresh();
                        return true;
                    }
                }
                if GetWindowTextLengthW(self.input) > 0 || self.choice.is_some() {
                    self.act(Cmd::Send(self.page.clone()));
                }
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
            let idx = if m.hwnd == self.input || m.hwnd == self.search_edit {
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
            } else if self.searching_tasks() {
                self.search_edit
            } else {
                self.input
            });
            VIEW.with(|v| v.borrow_mut().focus = self.focused);
            invalidate(self.hwnd);
            return true;
        }
        if m.hwnd == self.hwnd && key == VK_SPACE && !self.expanded && !self.hidden {
            if m.lParam & (1 << 30) == 0 { self.act(Cmd::AllAgents); }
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
        if self.notice.owns(m.hwnd) {
            return self.notice_message(m);
        }
        if chat::reader_owns(m.hwnd) {return false}
        // A hover preview becomes a regular conversation on interaction.
        // Native child clicks bypass the parent window's mouse handler.
        if !self.pinned && self.expanded && matches!(self.page, Page::Detail(_))
            && [self.input, self.chat.hwnd, self.detail].contains(&m.hwnd)
            && matches!(m.message, WM_LBUTTONDOWN | WM_KEYDOWN)
        {
            self.pinned = true;
            self.cancel_exit();
        }
        if m.hwnd == self.chat.hwnd && m.message == chat::links::REQUEST {
            self.chat_link();
            return true;
        }
        if m.hwnd == self.chat.hwnd && m.message == WM_LBUTTONDOWN {
            let pt = POINT{x:m.lParam as i16 as i32, y:(m.lParam >> 16) as i16 as i32};
            if let Some(action) = self.chat_target.as_ref()
                .filter(|key| self.page == Page::Detail((*key).clone()) && self.expanded && !self.hidden)
                .and_then(|key| resolve(&self.snapshot, key))
                .filter(|row| row["historyLoading"] != true)
                .and_then(|row| self.chat.action(history(row), pt)) {
                match action {
                    chat::TranscriptAction::Copy(text) => {
                        self.copy_source(&text, Feedback::Markdown);
                        self.refresh();
                    }
                    chat::TranscriptAction::Expand(values) => {
                        if !chat::open_table(self.hwnd, values) {
                            self.error = "无法展开表格，可复制后查看。".into();
                            self.refresh();
                        }
                    }
                }
                return true;
            }
            if self.chat.toggle_process(m.lParam) {
                self.refresh(); return true;
            }
        }
        if self.band.child!=0 && m.hwnd as usize==self.band.child {return self.band_input(m)}
        if gallery::search::owns(m.hwnd) {return self.gallery_edit_message(m)}
        if !m.hwnd.is_null() && m.hwnd==self.prefs.hwnd {return self.preferences_message(m)}
        if m.hwnd==self.hwnd && (self.page==Page::Display || self.prefs.drag.is_some())
            && self.slider_message(m,false) {return true}
        if m.message==LOST_FOCUS {
            self.outside_click(GetForegroundWindow());
            return true;
        }
        if self.scroll.moving()
            && matches!(
                m.message,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_KEYDOWN | POPUP
            )
        {
            self.stop_list();
        }
        if self.motion.panel.moving() && !(m.hwnd == self.search_edit && m.message == WM_KEYDOWN)
            && self.block_during_motion(m) {
            return true;
        }
        match m.message {
            WM_TIMER if m.hwnd==self.hwnd && m.wParam==SETTLE_DONE => self.finish_notices(),
            WM_TIMER if m.hwnd==self.hwnd && m.wParam==OUTSIDE_TICK => {
                let down=Self::mouse_down_now();
                if down && !self.outside_held {self.outside_at(cursor());}
                self.outside_held=down;
                self.track_reply_exit();
                // A native child (transcript or editor) may be the last
                // surface under the pointer. The parent gets no second LEAVE.
                if self.can_auto_fold() && self.press.is_none() && !self.hidden
                    && !self.hover_exit.pending() && !self.motion.panel.moving() {
                    let pt = cursor();
                    let dest = WindowFromPoint(pt);
                    if dest != self.hwnd && IsChild(self.hwnd, dest) == 0 {
                        self.pointer_left(pt, dest);
                    }
                }
            }
            WM_INPUT if m.hwnd == self.hwnd => {
                self.outside_input(m);
                // Foreground raw input still needs DefWindowProc cleanup.
                return false;
            }
            CHANGE => self.update(m.wParam == 0),
            // Posted and synchronous callbacks both pass through WndProc.
            TRAY => return false,
            tray::OPEN_BALLOON => self.alert_open(true),
            REOPEN => self.alert_open(false),
            taskbar::READY if m.hwnd==self.hwnd => self.band_ready(),
            taskbar::VERIFY if m.hwnd==self.hwnd => self.verify_band(),
            WM_TIMER if m.hwnd==self.hwnd && m.wParam==taskbar::POLL => self.band.request(self.hwnd),
            TRAY_LOST => {
                self.band.stop(self.hwnd);
                self.tray(NIM_ADD, None);
                self.refresh();
            }
            TASK_SEARCH_CHANGED if m.hwnd == self.hwnd => self.update_task_search(),
            DRAFT_REFLOW if m.hwnd==self.hwnd => {
                if self.expanded && !self.hidden && matches!(self.page, Page::Detail(_)) {
                    self.refresh();
                }
            }
            REFLOW => {
                self.motion.system_settings();
                self.band.request(self.hwnd);
                if self.press.is_none() {
                    self.refresh()
                }
            }
            HIDE => self.act(Cmd::Hide),
            POPUP => self.popup(m.wParam == 1),
            WM_KEYDOWN => return self.key(m),
            WM_MOUSEWHEEL if m.hwnd == self.search_edit => self.list_wheel((m.wParam >> 16) as i16),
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
                        let smooth = self.hud_motion_enabled() && !self.prefs.smoke;
                        self.chat.wheel(lines, smooth);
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
            WM_TIMER if m.hwnd == self.hwnd && m.wParam == FINISHED_CLOSE => {
                if self
                    .dismiss_at
                    .as_ref()
                    .is_some_and(|(_, deadline)| std::time::Instant::now() < *deadline)
                {
                    return true;
                }
                KillTimer(self.hwnd, FINISHED_CLOSE);
                if let Some((key, _)) = self.dismiss_at.take() {
                    let under = WindowFromPoint(cursor());
                    if self.expanded
                        && self.page == Page::Detail(key.clone())
                        && resolve(&self.snapshot, &key).is_some_and(|r| r["status"] == "done")
                        && self.press.is_none()
                        && self.pinned
                        && under != self.hwnd
                        && IsChild(self.hwnd, under) == 0
                        && GetWindowTextLengthW(self.input) == 0
                        && GetFocus() != self.input
                    {
                        self.act(Cmd::Fold);
                    }
                }
            }
            WM_TIMER if m.hwnd == self.hwnd && m.wParam == AUTO_CLOSE => {
                // KillTimer doesn't retract a WM_TIMER already in the queue.
                if !self.hover_exit.expired(std::time::Instant::now()) {
                    return true;
                }
                self.cancel_exit();
                let at = WindowFromPoint(cursor());
                if self.press.is_none() && at != self.hwnd && IsChild(self.hwnd, at) == 0 {
                    if self.can_auto_fold() {
                        self.expanded = false;
                        self.refresh();
                    }
                }
            }
            WM_TIMER if m.hwnd == self.hwnd && m.wParam == LIST_ANIM => {
                self.list_tick(std::time::Instant::now())
            }
            WM_TIMER if m.hwnd == self.hwnd && m.wParam == INBOX_ANIM => self.inbox_tick(),
            WM_TIMER if m.hwnd == self.hwnd && m.wParam == SLOT_ANIM => self.slot_tick(),
            WM_TIMER if m.hwnd == self.hwnd && m.wParam == STATE_DEBOUNCE => self.debounce_tick(),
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
    let mut old = bounds(h);
    MapWindowPoints(
        null_mut(),
        GetParent(h),
        (&mut old as *mut RECT).cast::<POINT>(),
        2,
    );
    if IsWindowVisible(h) != 0
        && old.left == r.left
        && old.top == r.top
        && old.right == r.right
        && old.bottom == r.bottom
    {
        return;
    }
    SetWindowPos(
        h,
        null_mut(),
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOREDRAW | SWP_NOCOPYBITS,
    );
    invalidate(h);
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
    // Pure Flat opaque double-buffered GDI host (no WS_EX_COMPOSITED/WS_EX_LAYERED DWM flicker).
    let hwnd = popup("AgentHub", 0);
    let pet = popup("AgentHub 桌面宠物", WS_EX_LAYERED | WS_EX_NOACTIVATE);
    if hwnd.is_null() || pet.is_null() {
        return None;
    }
    // Pure Flat Zero Shadow: disable Win11 DWM shadow, non-client border, and frosted backdrop.
    glass::disable_window_shadow(hwnd);
    glass::disable_window_shadow(pet);
    SetWindowLongPtrW(pet, GWLP_USERDATA, 1);
    SetLayeredWindowAttributes(pet, rgb(KEY), 0, LWA_COLORKEY);
    let edit = |extra: i32, id: usize| {
        CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            null(),
            WS_CHILD | WS_TABSTOP | extra as u32,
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
    let input = edit(ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN, 11);
    let detail = edit(ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY, 12);
    let search_edit = edit(ES_AUTOHSCROLL, 14);
    let chat = chat::Chat::create(hwnd);
    if input.is_null() || detail.is_null() || search_edit.is_null() || chat.hwnd.is_null() {
        return None;
    }
    if SetWindowSubclass(input, Some(reply_edit), 1, 0) == 0
        || SetWindowSubclass(search_edit, Some(search_subclass), 1, 0) == 0 {
        return None;
    }
    SendMessageW(search_edit, EM_SETLIMITTEXT, 192, 0);
    SendMessageW(search_edit, 0x1501, 1, wide("搜索项目、智能体或最近消息").as_ptr() as isize); // EM_SETCUEBANNER
    SendMessageW(input, EM_SETLIMITTEXT, 32768, 0);
    SendMessageW(detail, EM_SETLIMITTEXT, 2 * 1024 * 1024, 0);
    let snapshot = agenthub::request(json!({"op":"snapshot"}));
    playback::select_character(&snapshot);
    let demo_launch = snapshot["demo"] == true;
    let dock = taskbar::restore(smoke);
    let mut app = App {
        hwnd,
        pet,
        input,
        search_edit,
        task_query: None,
        grouping: GroupMode::Agent,
        detail,
        chat,
        chat_target: None,
        history_id: None,
        reading: false,
        feedback: None,
        awaiting: HashMap::new(),
        checked_send: None,
        reply_exit: None,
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
        dock,
        tab: 0,
        scope: None,
        dismiss_at: None,
        hover_exit: kinetics::HoverExit::default(),
        outside_held:false,
        watching_outside: false,
        band: taskbar::Band::default(),
        prefs: preferences::Preferences::new(smoke),
        alpha: 255,
        backdrop: glass::Backdrop::default(),
        expanded: dock != Dock::Taskbar,
        pinned: dock != Dock::Taskbar,
        scroll: scroll::Scroll::default(),
        task_order: HashMap::new(),
        quiet: false,
        settled:Vec::new(),
        alerts: Alerts::default(),
        pet_on: demo_launch && !smoke,
        pet_frame: None,
        motion: motion::Motion::new(hwnd, smoke),
        attention: attention::Animation::default(),
        hidden: false,
        press: None,
        position: taskbar::restore_free_anchor(smoke, wa),
        pet_pos: POINT {
            x: wa.right - 180,
            y: wa.bottom - 198,
        },
        notice: notice::Notice::default(),
        balloon: None,
        balloon_native: None,
        focused: None,
    };
    let handle = hwnd as usize;
    agenthub::set_waker(move || {
        if !PENDING.swap(true, Ordering::AcqRel) {
            PostMessageW(handle as HWND, CHANGE, 0, 0);
        }
    });
    TASKBAR.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
    // Establish the baseline before init can publish a live pending form.
    app.alerts.observe(&app.snapshot, true);
    if !smoke {
        if !demo_launch {
            app.operation(json!({"op":"init"}));
            if let Err(error) = agenthub::listen() {
                app.error = format!("本机通信服务未开启 · {error}");
            }
        }
        app.tray(NIM_ADD, None);
    }
    app.update(false);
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
            if !app.smoke_tray() {
                std::process::exit(5)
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
        app.notice.close();
        if !app.prefs.hwnd.is_null(){DestroyWindow(app.prefs.hwnd);}
        app.band.stop(app.hwnd);
        // Release the visual targets while the UI apartment is still alive.
        app.backdrop = glass::Backdrop::default();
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
