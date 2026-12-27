//! A single native, selectable transcript. Only the expanded card owns text.
//! SetWindowTextW receives plain UTF-16. Formatting is applied by ranges, never
//! by interpreting user/model output as RTF, HTML or commands.
use super::*;
use super::layout::ACTIVITY_HEIGHT;
mod tables;
mod reader;
pub(super) mod links;
pub(super) enum TranscriptAction {
    Copy(String),
    Expand(TableSnapshot),
}

pub(super) struct TableSnapshot {
    rows: Vec<Vec<String>>,
    links: Vec<(usize, usize, links::Link)>,
}

pub(super) fn reader_owns(hwnd: HWND) -> bool {
    reader::owns(hwnd)
}

pub(super) unsafe fn open_table(parent: HWND, table: TableSnapshot) -> bool {
    reader::open(parent, table.rows, table.links, false)
}
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;
use windows_sys::Win32::{
    System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
    UI::Controls::{EM_GETFIRSTVISIBLELINE, EM_GETSEL, EM_LINEFROMCHAR, EM_LINEINDEX},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(super) enum Avatar {
    Hidden = 0,
    Agent = 1,
    Pet = 2,
}

impl Avatar {
    pub(super) const ALL: [Self; 3] = [Self::Hidden, Self::Agent, Self::Pet];

    pub(super) fn from_setting(value: u8) -> Self {
        Self::ALL.get(value as usize).copied().unwrap_or(Self::Agent)
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Hidden => "隐藏",
            Self::Agent => "智能体图标",
            Self::Pet => "桌面宠物",
        }
    }

    fn inset(self) -> i32 {
        if self == Self::Hidden { 16 } else { 46 }
    }

    fn bubble_inset(self) -> i32 {
        if self == Self::Hidden { 3 } else { 36 }
    }
}

// The rich-edit messages and CHARFORMAT2W layout are defined in richedit.h.
const EM_EXGETSEL: u32 = WM_USER + 52;
const EM_EXLINEFROMCHAR: u32 = WM_USER + 54;
const EM_EXSETSEL: u32 = WM_USER + 55;
const EM_EXLIMITTEXT: u32 = WM_USER + 53;
const EM_SETBKGNDCOLOR: u32 = WM_USER + 67;
const EM_SETPARAFORMAT: u32 = WM_USER + 71;
const EM_SETCHARFORMAT: u32 = WM_USER + 68;
const EM_SETUNDOLIMIT: u32 = WM_USER + 82;
const EM_SETZOOM: u32 = WM_USER + 225;
const FOOTER_DIP: i32 = 20;
const PROCESS_INSET: i32 = 20;
const ACTIVITY_GAP: i32 = 13;
const BUBBLE_PAD: i32 = 11;
const SCF_SELECTION: usize = 1;
const SCF_ALL: usize = 4;
// Up to 256 rendered 64 KiB messages, including Markdown table padding
// plus headers. Raising the control limit does not allocate the space.
const TRANSCRIPT_LIMIT: usize = 17 * 1024 * 1024;
#[repr(C)]
#[derive(Default)]
struct CharFormat {
    size: u32,
    mask: u32,
    effects: u32,
    height: i32,
    offset: i32,
    color: u32,
    charset: u8,
    pitch: u8,
    face: [u16; 32],
    weight: u16,
    spacing: i16,
    back: u32,
    lcid: u32,
    reserved: u32,
    style: i16,
    kerning: u16,
    underline: u8,
    animation: u8,
    author: u8,
    underline_color: u8,
}

// PARAFORMAT2 layout from richedit.h. Only the tab stops, leading and
// inter-paragraph spacing fields are enabled in the mask.
#[repr(C)]
#[derive(Default)]
struct ParaFormat {
    size: u32,
    mask: u32,
    numbering: u16,
    effects: u16,
    indents: [i32; 3],
    alignment: u16,
    tab_count: i16,
    stops: [i32; 32],
    before: i32,
    after: i32,
    line_spacing: i32,
    style: i16,
    rule: u8,
    level: u8,
    unused: [u16; 8],
}

#[derive(Clone, Copy)]
struct Mark {
    start: i32,
    end: i32,
    style: u32,
}

impl Mark {
    fn format(self) -> CharFormat {
        let b = self.style;
        let code = b & (4 | 8) != 0;
        let title = b & 16 != 0;
        let table = b & (256 | tables::LABEL) != 0;
        let mut fmt = CharFormat {
            size: size_of::<CharFormat>() as u32,
            // CFM_COLOR | CFM_SIZE | CFM_BOLD | CFM_ITALIC |
            // CFM_STRIKEOUT | CFM_UNDERLINE. Never set CFM_LINK.
            mask: 0xc000000f,
            effects: u32::from(b & (1 | 16 | tables::HEADER) != 0)
                | (b & 2)
                | (u32::from(b & 128 != 0) << 3),
            height: if title {
                250
            } else if code || table {
                195
            } else {
                210
            },
            color: rgb(draw::themed(if b & tables::LABEL != 0 {
                FAINT
            } else if b & tables::HEADER != 0 {
                0xc8c9ce
            } else if code {
                0xc1dfff
            } else if b & (64 | 128) != 0 {
                0xb4baca
            } else {
                WHITE
            })),
            ..CharFormat::default()
        };
        if code {
            fmt.mask |= 0x2000_0000; // CFM_FACE
            caption(&mut fmt.face, "Consolas");
        }
        if code {
            fmt.mask |= 0x0400_0000; // CFM_BACKCOLOR
            fmt.back = rgb(draw::themed(0x283240));
        }
        fmt
    }
}

#[derive(Clone, Copy)]
struct Span {
    slot: usize,
    start: i32,
    end: i32, // Exclusive. A CR and a dedicated footer follow each RichEdit body.
    breaks: usize,
    fold: Option<u64>,
    expanded: bool,
    time_end: i32,
    body: i32,
    epoch:u64,
    process:bool,
    mine: bool,
    key: u64,
}

impl Span {
    fn body_start(&self) -> i32 {
        self.body
    }
}

pub(super) struct Chat {
    pub(super) hwnd: HWND,
    rich: bool,
    pub(super) source: bool,
    displayed_source: bool,
    displayed_theme: usize,
    id: String,
    signature: u64,
    opened: Vec<u64>,
    jump_fold:Option<u64>,
    spans: Vec<Span>,
    last_top: i32,
    text_len: i32,
    // Include DPI and viewport size. Rewrapping should keep the same text visible.
    bounds: (i32, i32, i32),
}

fn fingerprint(row: &Value) -> u64 {
    let mut h = DefaultHasher::new();
    s(row, "role").hash(&mut h);
    n(row, "at").hash(&mut h);
    s(row, "text").hash(&mut h);
    row["md"]["links"].hash(&mut h);
    h.finish()
}

/// Rich Edit 4.1 stores a hard break as one CR. EDIT stores CRLF. Selection
/// positions are code-unit offsets, not UTF-8 indices or Unicode characters.
#[cfg(test)]
fn transcript(rows:&[Value],_:&str,rich:bool,source:bool,width:i32)->(Vec<u16>,Vec<Span>,Vec<Mark>,Vec<tables::Tabs>){
    let (text, spans, marks, tabs, _) = project(rows,&[],rich,source,width,0);
    (text, spans, marks, tabs)
}

pub(super) fn work_time(seconds: u64) -> String {
    match seconds {
        0 => "工作过程".into(),
        1..60 => format!("用时 {seconds}秒"),
        _ if seconds % 60 == 0 => format!("用时 {}分钟", seconds / 60),
        _ => format!("用时 {}分钟 {}秒", seconds / 60, seconds % 60),
    }
}

// The only source of a status line is the core's approved activity. Some
// clients also append it verbatim as the latest assistant message.
fn echoes_activity(rows: &[Value], rich: bool, activity: &str) -> bool {
    for row in rows.iter().rev() {
        let role = s(row, "role");
        if !matches!(role, "assistant" | "user") { continue }
        let md = s(&row["md"], "text");
        let text = if rich && role == "assistant" && !md.is_empty() { md } else { s(row, "text") };
        if !text.is_empty() {
            return role == "assistant" && text.trim() == activity;
        }
    }
    false
}

fn project(
    rows: &[Value],
    opened: &[u64],
    rich: bool,
    source: bool,
    width: i32,
    fallback_seconds: u64,
) -> (Vec<u16>, Vec<Span>, Vec<Mark>, Vec<tables::Tabs>, Vec<links::Link>) {
    let br: &[u16] = if rich { &[13] } else { &[13, 10] };
    let mut text = Vec::new();
    let mut spans = Vec::new();
    let mut marks = Vec::new();
    let mut tabs = Vec::new();
    let mut links = Vec::new();
    let mut skip=0;
    let mut last_end=0;
    for (i,row) in rows.iter().enumerate() {
        if i<skip {continue}
        let mut fold=None;
        let mut label=String::new();
        let mut expanded = false;
        let mut summary = String::new();
        if i>=last_end && s(row,"role")=="assistant" {
            last_end=i+rows[i..].iter().take_while(|r|s(r,"role")=="assistant").count();
            let answer = &rows[last_end - 1];
            // Only the bridge's public aggregate and chat messages belong
            // here. No tool input, model reasoning or inferred wall times.
            let brief = s(answer, "workSummary").trim();
            let seconds = answer["workSeconds"].as_u64().filter(|&s| s > 0).unwrap_or_else(|| {
                if last_end == rows.len() { fallback_seconds } else { 0 }
            });
            let has_steps = last_end > i + 1 || !brief.is_empty();
            if has_steps || seconds > 0 {
                label = work_time(seconds);
            }
            if has_steps {
                let key=fingerprint(row) ^ (i as u64).rotate_left(32);
                expanded=opened.contains(&key);
                fold=Some(key);
                if expanded {
                    summary = brief.chars().filter(|c| !c.is_control()).take(256).collect();
                } else {
                    skip = last_end - 1;
                }
            }
        }
        let slot = i.max(skip);
        let row=&rows[slot];
        if skip>i { skip+=1; }
        let mine = match s(row, "role") {
            "user" => true,
            "assistant" => false,
            _ => continue,
        };
        let md = &row["md"];
        // Rendering is opt-in per message. Approval arguments and drafts
        // always use untouched text, even when they contain Markdown.
        let styled = rich && !source && !mine && !s(md, "text").is_empty();
        let body = if styled {
            s(md, "text")
        } else {
            s(row, "text")
        };
        if body.is_empty() {
            continue;
        }
        if !spans.is_empty() {
            text.extend(br);
            text.extend(br);
        }
        let start = text.len() as i32;
        text.extend(label.encode_utf16());
        let time_end = text.len() as i32;
        if !label.is_empty(){text.extend(br);}
        if !summary.is_empty() {
            text.extend(summary.encode_utf16());
            text.extend(br);
        }
        let base = text.len();
        let mut was_cr = false;
        for unit in body.encode_utf16() {
            match unit {
                0 => text.push(0x2400),
                10 if was_cr => (),
                10 | 13 => text.extend(br),
                _ => text.push(unit),
            }
            was_cr = unit == 13;
        }
        let process = i + 1 < last_end && skip <= i;
        if styled {
            // Rust supplies UTF-16 positions in the rendered LF string. Each
            // LF is now one CR. Bound native calls for very dense documents.
            let first = marks.len();
            let units = &text[base..];
            let boundary =
                |i: usize| i <= units.len() && !matches!(units.get(i), Some(0xdc00..=0xdfff));
            for run in md["runs"].as_array().into_iter().flatten() {
                if marks.len() >= 3072 {
                    break;
                }
                let start = n(run, "start") as usize;
                let end = start.saturating_add(n(run, "len") as usize);
                let style = n(run, "style") as u32;
                if end > start && style != 0 && boundary(start) && boundary(end) {
                    marks.push(Mark {
                        start: (base + start) as i32,
                        end: (base + end) as i32,
                        style,
                    });
                }
            }
            let mut local = links::parse(md, units);
            let available = width - if process { PROCESS_INSET } else { 0 };
            tables::reflow(md, available, &mut text, base, &mut marks, first, &mut tabs, &mut local);
            for mut link in local {
                if links.len() >= links::MAX_LINKS {break}
                link.start += base as i32;
                link.end += base as i32;
                links.push(link);
            }
        }
        spans.push(Span {
            slot,
            start,
            end: text.len() as i32,
            breaks: text[base..].iter().filter(|&&unit| unit == 13).count(),
            fold,
            expanded,
            time_end,
            body: base as i32,
            epoch:row["at"].as_f64().unwrap_or_default() as u64,
            process,
            mine,
            key: fingerprint(row),
        });
    }
    text.push(0);
    (text, spans, marks, tabs, links)
}

// Preserve offsets within a message when earlier history has been prepended.
// Resolve repeated identical messages from the end on prepend, otherwise from
// the beginning. Never carry text selection across different threads.
fn relocate(old: &[Span], next: &[Span], at: i32) -> Option<i32> {
    let index = old.partition_point(|p| p.start <= at).checked_sub(1)?;
    let span = &old[index];
    let prefix = old.len() <= next.len() && old.iter().zip(next).all(|(a, b)| a.key == b.key);
    let estimate = if prefix {
        index
    } else {
        (index + next.len()).saturating_sub(old.len())
    };
    next.iter()
        .enumerate()
        .filter(|(_, p)| p.key == span.key)
        .min_by_key(|(i, _)| i.abs_diff(estimate))
        .map(|(_, p)| if at >= span.body {
            // Keep anchors on the blank footer as well as in the body.
            (p.body + (at - span.body)).min(p.end + 1)
        } else {
            (p.start + (at - span.start)).min(p.body)
        })
}

thread_local! {
    static GLIDE:RefCell<Option<Glide>>=const{RefCell::new(None)};
    static DECOR:RefCell<Option<Decoration>>=const {RefCell::new(None)};
    static LAST_HOVER:Cell<Option<Hover>>=const {Cell::new(None)};
    static SMOKE_MOUSE:Cell<Option<POINT>>=const {Cell::new(None)};
    static CHAT_BUF:RefCell<Option<draw::ChatBackbuf>>=const {RefCell::new(None)};
}

struct Decoration {
    owner: Option<Target>,
    spans: Vec<Span>,
    activity: Option<(i32, String)>,
    agent: String,
    dpi: i32,
    avatar: Avatar,
    rules: Vec<(i32, bool)>,
    tables: Vec<tables::Tabs>,
    links: Vec<links::Link>,
}

unsafe fn process_rect(hwnd: HWND, item: &Span, dpi: i32) -> RECT {
    let a = char_point(hwnd, item.start);
    let b = char_point(hwnd, item.time_end);
    // RichEdit line height varies with fallback fonts and zoom. Keep the
    // disclosure out of the next paragraph, including an expanded summary.
    let next = char_point(hwnd, item.time_end + 1);
    RECT { left: a.x - px(dpi, 4), top: a.y - px(dpi, 2),
        right: b.x + px(dpi, 21), bottom: (b.y + px(dpi, 21)).min(next.y) }
}
fn inside(rect: RECT, pt: POINT) -> bool {
    pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < rect.bottom
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Hover {
    Link(usize),
    Fold(usize),
    Message(usize, bool),
    Table(usize, u8), // 0 = table, 1 = copy, 2 = expand
}

unsafe fn table_buttons(hwnd: HWND, tab: &tables::Tabs, right: i32, dpi: i32) -> [RECT; 2] {
    let top = char_point(hwnd, tab.start).y + px(dpi, 2);
    let edge = px(dpi, 25);
    let rect = |x| RECT {left: x, top, right: x + edge, bottom: top + edge};
    [rect(right - px(dpi, 61)), rect(right - px(dpi, 33))]
}

fn message_button(right: i32, bottom: i32, mine: bool, d: i32, pad: i32) -> RECT {
    let left = if mine {right - pad - px(d, 22)} else {pad - px(d, 2)};
    RECT {left, right: left + px(d, 22), top: bottom, bottom: bottom + px(d, FOOTER_DIP)}
}

fn portrait(spans: &[Span], index: usize, avatar: Avatar, right: i32, top: i32, d: i32) -> Option<RECT> {
    let mine = spans[index].mine;
    if avatar == Avatar::Hidden || (!mine && index > 0 && !spans[index - 1].mine) {
        return None;
    }
    let left = if mine { right - px(d, 29) } else { px(d, 1) };
    let top = top + px(d, if mine { 5 } else { 2 });
    Some(RECT { left, top, right: left + px(d, 28), bottom: top + px(d, 28) })
}

unsafe fn message_body(hwnd: HWND, item: &Span, right: i32, top: i32, bottom: i32, d: i32, pad: i32) -> RECT {
    let mut body = if item.mine {
        RECT { left: px(d, 26), right: right - pad, top, bottom }
    } else {
        RECT { left: pad - px(d, 3), right, top, bottom }
    };
    fit_bubble(hwnd, item, d, &mut body);
    body
}

// Recompute hit regions from native scroll positions on click. A stale
// paint, an offscreen row or a changed owner can never select old text.
unsafe fn hover_key(hwnd: HWND, mouse: POINT) -> Option<Hover> {
    DECOR.with(|v| {
        let Ok(state) = v.try_borrow() else { return None };
        let Some(Decoration {spans, dpi, avatar, tables, links, ..}) = state.as_ref() else { return None };
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client);
        if mouse.x < 0 || mouse.x >= client.right || mouse.y < 0 || mouse.y >= client.bottom {
            return None;
        }
        let pad = px(*dpi, avatar.inset());
        if let Some(index) = links::hit(hwnd, links, mouse, *dpi) {return Some(Hover::Link(index))}
        for (i, tab) in tables.iter().enumerate() {
            let [copy, expand] = table_buttons(hwnd, tab, client.right, *dpi);
            if mouse.y < copy.top - px(*dpi, 2) {break}
            if mouse.x >= pad && mouse.y < char_point(hwnd, tab.end + 1).y {
                return Some(Hover::Table(i, if inside(copy, mouse) {1} else if inside(expand, mouse) {2} else {0}));
            }
        }
        for (i, item) in spans.iter().enumerate() {
            let start = item.body_start();
            if item.end <= start { continue }
            let top = char_point(hwnd, item.start).y;
            if top - px(*dpi, 2) > mouse.y { break }
            if item.fold.is_some() && inside(process_rect(hwnd, item, *dpi), mouse) {
                return Some(Hover::Fold(i));
            }
            if item.process { continue }
            let bottom = char_point(hwnd, item.end + 1).y;
            let footer = bottom + px(*dpi, FOOTER_DIP);
            if mouse.y >= footer { continue }
            let pad = if item.mine { px(*dpi, avatar.bubble_inset()) } else { pad };
            let button = message_button(client.right, bottom, item.mine, *dpi, pad);
            if inside(button, mouse) {
                return Some(Hover::Message(i, true));
            }
            if portrait(spans, i, *avatar, client.right, top, *dpi).is_some_and(|r| inside(r, mouse)) {
                return Some(Hover::Message(i, false));
            }
            let body = char_point(hwnd, start).y;
            if mouse.y >= body && mouse.y < bottom
                && inside(message_body(hwnd, item, client.right, body, bottom, *dpi, pad), mouse)
            {
                return Some(Hover::Message(i, false));
            }
        }
        None
    })
}
fn format_stamp(t: &SYSTEMTIME, today: &SYSTEMTIME) -> String {
    if (t.wYear, t.wMonth, t.wDay) == (today.wYear, today.wMonth, today.wDay) {
        format!("{:02}:{:02}", t.wHour, t.wMinute)
    } else {
        format!("{:02}/{:02}  {:02}:{:02}", t.wMonth, t.wDay, t.wHour, t.wMinute)
    }
}
unsafe fn local_stamp(epoch:u64)->String{
    #[link(name="kernel32")]
    extern "system" {
        fn FileTimeToLocalFileTime(src:*const FILETIME,dst:*mut FILETIME)->i32;
        fn FileTimeToSystemTime(src:*const FILETIME,dst:*mut SYSTEMTIME)->i32;
        fn GetLocalTime(dst: *mut SYSTEMTIME);
    }
    if epoch==0 || epoch>253402300799{return String::new()}
    let ticks=(epoch+11644473600)*10000000;
    let utc=FILETIME{dwLowDateTime:ticks as u32,dwHighDateTime:(ticks>>32) as u32};
    let mut file=FILETIME::default();
    let mut t=SYSTEMTIME::default();
    if FileTimeToLocalFileTime(&utc,&mut file)==0 || FileTimeToSystemTime(&file,&mut t)==0{return String::new()}
    let mut today = SYSTEMTIME::default();
    GetLocalTime(&mut today);
    format_stamp(&t, &today)
}
const CHAT_TIMER:usize=0x45a9;
struct Glide {
    from:TranscriptImage,
    to:TranscriptImage,
    started:Instant,
    distance:i32,
}
impl Glide {
    fn remaining(&self)->i32 {
        (self.distance as f64 * scroll::glide_remaining(self.started.elapsed().as_secs_f64()/0.155)).round() as i32
    }
}

unsafe fn stop_glide(hwnd:HWND){
    if GLIDE.with(|slot|slot.try_borrow_mut().ok().and_then(|mut g|g.take())).is_some(){
        KillTimer(hwnd,CHAT_TIMER);
        invalidate(hwnd);
    }
}

unsafe fn char_point(hwnd:HWND,index:i32)->POINT {
    let mut p=POINT::default();
    SendMessageW(hwnd,WM_USER+38,&mut p as *mut POINT as usize,index as isize);
    p
}

// Only shrink a bubble when every displayed line has a measurable hard end.
// On a soft wrap, EM_POSFROMCHAR at the break belongs to the *next* line.
// RichEdit's paragraph indents already give those answers their full width.
unsafe fn fit_bubble(hwnd: HWND, item: &Span, dpi: i32, rect: &mut RECT) {
    if item.breaks > 24 {
        return;
    }
    let line = |at| SendMessageW(hwnd, EM_EXLINEFROMCHAR, 0, at as isize);
    let first = line(item.body_start());
    if first < 0 || line(item.end) - first != item.breaks as isize {
        return;
    }
    let inset = px(dpi, if item.mine { BUBBLE_PAD } else { 3 });
    let mut edge = if item.mine { rect.right } else { rect.left };
    let mut start = item.body_start();
    for i in 0..=item.breaks {
        let end = if i == item.breaks {
            item.end
        } else {
            let at = SendMessageW(hwnd, EM_LINEINDEX, first as usize + i + 1, 0) as i32;
            if at <= start || at > item.end {
                return;
            }
            at - 1
        };
        if item.mine {
            edge = edge.min(char_point(hwnd, start).x - inset);
        } else {
            edge = edge.max(char_point(hwnd, end).x + inset);
        }
        start = end + 1;
    }
    let minimum = px(dpi, 32);
    if item.mine {
        rect.left = rect.left.max(edge.min(rect.right - minimum));
    } else {
        rect.right = rect.right.min(edge.max(rect.left + minimum));
    }
}

unsafe extern "system" fn chat_paint(hwnd:HWND,msg:u32,w:WPARAM,l:LPARAM,_:usize,_:usize)->LRESULT {
    if let Some(result) = links::pointer(hwnd, msg, w, l) {return result}
    if msg==WM_ERASEBKGND {
        return 1;
    }
    if msg == WM_SETCURSOR {
        let mut pt = cursor();
        ScreenToClient(hwnd, &mut pt);
        if matches!(hover_key(hwnd, pt), Some(Hover::Link(_) | Hover::Fold(_) | Hover::Table(_,1|2) | Hover::Message(_,true))) {
            SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            return 1;
        }
    }
    if msg==WM_TIMER && w==CHAT_TIMER {
        if GLIDE.with(|v|v.borrow().as_ref().is_none_or(|g|g.remaining()==0)){
            stop_glide(hwnd);
        } else {invalidate(hwnd)}
        return 0
    }
    if matches!(msg,WM_LBUTTONDOWN|WM_RBUTTONDOWN|WM_KEYDOWN|WM_SIZE|WM_DESTROY|WM_KILLFOCUS){
        stop_glide(hwnd);
        if msg == WM_DESTROY {
            LAST_HOVER.set(None);
            CHAT_BUF.with(|b| *b.borrow_mut() = None);
        }
    }
    if msg==WM_PAINT && w==0 && GLIDE.with(|v|{
        let Ok(g)=v.try_borrow() else{return false};
        let Some(glide)=g.as_ref() else{return false};
        let mut ps=PAINTSTRUCT::default();
        let dc=BeginPaint(hwnd,&mut ps);
        if !dc.is_null(){glide.from.present(dc,&glide.to,glide.distance,glide.remaining());}
        EndPaint(hwnd,&ps);
        true
    }) {return 0}
    // Atomic offscreen double-buffered WM_PAINT: RichEdit renders into CHAT_BUF first,
    // then message bubbles, avatars, and footers are composited onto that SAME offscreen
    // buffer before a single atomic BitBlt to screen — zero intermediate raw-text flash!
    if msg == WM_PAINT && w == 0 {
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client);
        let cw = client.right - client.left;
        let ch = client.bottom - client.top;
        if cw > 0 && ch > 0 {
            let has_spans = DECOR.with(|v| v.try_borrow().ok().is_some_and(|s| s.as_ref().is_some_and(|d| !d.spans.is_empty())));
            let mut ps = PAINTSTRUCT::default();
            let dest = BeginPaint(hwnd, &mut ps);
            if !dest.is_null() {
                let mut mouse = cursor();
                ScreenToClient(hwnd, &mut mouse);
                // Take ChatBackbuf out of RefCell before DefSubclassProc/decorate (re-entrancy safe).
                let mut buf = CHAT_BUF
                    .with(|slot| slot.borrow_mut().take())
                    .unwrap_or_else(draw::ChatBackbuf::new);
                let painted = if let Some(dc) = buf.prepare(cw, ch, themed(CHAT_BASE)) {
                    DefSubclassProc(hwnd, WM_PRINTCLIENT, dc as WPARAM, (0x04 | 0x08) as LPARAM);
                    if has_spans && buf.is_solid(themed(CHAT_BASE)) {
                        render_visible(hwnd, dc, cw, ch);
                    }
                    decorate(hwnd, dc, mouse);
                    let r = ps.rcPaint;
                    let (x, y) = (r.left.max(0), r.top.max(0));
                    let (bw, bh) = (r.right.min(cw) - x, r.bottom.min(ch) - y);
                    if bw > 0 && bh > 0 {
                        BitBlt(dest, x, y, bw, bh, dc, x, y, SRCCOPY);
                    }
                    true
                } else {
                    false
                };
                CHAT_BUF.with(|slot| *slot.borrow_mut() = Some(buf));
                EndPaint(hwnd, &ps);
                if painted {
                    return 0;
                }
            } else {
                EndPaint(hwnd, &ps);
                return 0;
            }
        }
    }
    if msg == WM_MOUSEMOVE {
        let result = DefSubclassProc(hwnd, msg, w, l);
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        TrackMouseEvent(&mut track);
        let pt = POINT {
            x: l as i16 as i32,
            y: (l >> 16) as i16 as i32,
        };
        let next = hover_key(hwnd, pt);
        if LAST_HOVER.replace(next) != next {
            invalidate(hwnd);
        }
        return result;
    }
    if msg == WM_MOUSELEAVE {
        let result = DefSubclassProc(hwnd, msg, w, l);
        if LAST_HOVER.take().is_some() {
            invalidate(hwnd);
        }
        return result;
    }
    let result = if msg == WM_PAINT && w != 0 {
        DefSubclassProc(hwnd, WM_PRINTCLIENT, w, 0x04 | 0x08) // PRF_CLIENT | PRF_ERASEBKGND
    } else {
        DefSubclassProc(hwnd, msg, w, l)
    };
    // Print clients (including accessibility snapshots and native UI tests)
    // must see the exact same message surfaces and fold controls as WM_PAINT.
    if !matches!(msg, WM_PAINT | WM_PRINTCLIENT) {
        return result;
    }
    let mut mouse = cursor();
    ScreenToClient(hwnd, &mut mouse);
    let dc = w as HDC;
    if !dc.is_null() {
        decorate(hwnd, dc, SMOKE_MOUSE.get().unwrap_or(mouse));
    }
    result
}
unsafe fn decorate(hwnd:HWND,dc:HDC,mouse:POINT) {
    DECOR.with(|v|{
        let Ok(state)=v.try_borrow() else{return};
        let Some(Decoration {spans, agent, dpi, avatar, rules, tables, links, activity, ..}) = state.as_ref() else {return};
        let mut client=RECT::default();
        GetClientRect(hwnd,&mut client);
        let point=|index:i32|char_point(hwnd,index);
        let pad = px(*dpi, avatar.inset());
        let brush = GetStockObject(DC_BRUSH) as HBRUSH;
        for &(at, header) in rules {
            let y = point(at).y;
            if y >= client.bottom {break}
            if y < 0 {continue}
            SetDCBrushColor(dc, rgb(if header {0x404045} else {0x29292c}));
            FillRect(dc, &RECT {left: pad, right: client.right - px(*dpi, 8),
                top: y, bottom: y + px(*dpi, 1).max(1)}, brush);
        }
        let hover = hover_key(hwnd, mouse);
        if let Some(Hover::Table(index, active)) = hover {
            let [copy, expand] = table_buttons(hwnd, &tables[index], client.right, *dpi);
            draw::chat_button(dc, copy, *dpi, "copy", active == 1);
            draw::chat_button(dc, expand, *dpi, "expand", active == 2);
        }
        let latest_answer = spans.iter().rposition(|item| !item.mine && !item.process);
        for (i,item) in spans.iter().enumerate(){
            let start = item.body_start();
            if item.end <= start {continue}
            let a=point(start);
            let top = point(item.start).y;
            if top >= client.bottom {break}
            if item.fold.is_some() && top >= -px(*dpi, 24) {
                let rect = process_rect(hwnd, item, *dpi);
                draw::process_arrow(dc, rect.right - px(*dpi, 17), top + px(*dpi, 3),
                    *dpi, item.expanded, inside(rect, mouse));
            }
            if a.y>=client.bottom {break}
            // EM_POSFROMCHAR returns a line origin, not the glyph bottom.
            // The next paragraph starts after all leading, fallback fonts,
            // headings and row padding, even when the last line wraps.
            let bottom = point(item.end + 1).y;
            let footer = bottom + px(*dpi, FOOTER_DIP);
            if footer <= 0 || bottom <= a.y {continue}
            let pad = if item.mine { px(*dpi, avatar.bubble_inset()) } else { pad };
            if item.process {
                draw::process_rail(dc, pad + px(*dpi, 6), a.y, bottom, *dpi);
            } else if item.mine && bottom > 0 {
                let bubble = message_body(hwnd, item, client.right, a.y, bottom, *dpi, pad);
                draw::message_surface(dc, bubble, *dpi, client.bottom);
            }
            // Use the same native hit test as click handling, including after a
            // scroll. The empty space alongside a short reply isn't its body.
            let hovered = match hover {
                Some(Hover::Message(index, _)) => index == i,
                Some(Hover::Link(index)) => (start..item.end).contains(&links[index].start),
                Some(Hover::Table(index, _)) => (start..item.end).contains(&tables[index].start),
                _ => false,
            };
            if !item.process && (hovered || latest_answer == Some(i)) {
                let button = message_button(client.right, bottom, item.mine, *dpi, pad);
                draw::chat_button(dc, button, *dpi, "copy", inside(button, mouse));
                let line = if hovered { local_stamp(item.epoch) } else { String::new() };
                if !line.is_empty() {
                    let mut r = RECT {left: if item.mine {0} else {button.right + px(*dpi, 3)},
                        right: if item.mine {button.left - px(*dpi, 3)} else {client.right},
                        top: bottom, bottom: footer};
                    let small=draw::font(*dpi,11);
                    let old=SelectObject(dc,small);
                    SetBkMode(dc,TRANSPARENT as i32);
                    SetTextColor(dc,rgb(themed(FAINT)));
                    DrawTextW(dc,wide(&line).as_mut_ptr(),-1,&mut r,DT_SINGLELINE|DT_VCENTER|if item.mine{DT_RIGHT}else{DT_LEFT});
                    SelectObject(dc,old);DeleteObject(small);
                }
            }
            if let Some(r) = portrait(spans, i, *avatar, client.right, top, *dpi).filter(|r| r.bottom > 0) {
                draw::chat_avatar(hwnd,dc,r.left,r.top,*dpi,item.mine,agent,*avatar);
            }
        }
        if let Some((at, text)) = activity {
            let top = point(*at).y + px(*dpi, ACTIVITY_GAP);
            let bottom = top + px(*dpi, ACTIVITY_HEIGHT);
            if bottom > 0 && top < client.bottom {
                let icon = if text.starts_with("正在搜索") { "search" } else { "pulse" };
                let glyph = RECT { left: pad, top, right: pad + px(*dpi, 16), bottom };
                draw::chat_button(dc, glyph, *dpi, icon, false);
                let mut r = RECT { left: pad + px(*dpi, 22), top, right: client.right - px(*dpi, 8), bottom };
                let small = draw::font(*dpi, -13);
                let old = SelectObject(dc, small);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, rgb(themed(FAINT)));
                DrawTextW(dc, wide(text).as_mut_ptr(), -1, &mut r,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
                SelectObject(dc, old);
                DeleteObject(small);
            }
        }
        if let Some(Hover::Link(index)) = hover {
            links::address(hwnd, dc, client, &links[index], mouse, *dpi);
        }
    });
}
impl Chat {
    pub(super) unsafe fn create(parent: HWND) -> Self {
        // Restrict the search to Windows' own installation, not the project.
        // The class stays loaded for the lifetime of the application's one HUD.
        let library = LoadLibraryExW(
            wide("msftedit.dll").as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        let create = |class: &str| {
            CreateWindowExW(
                0,
                wide(class).as_ptr(),
                null(),
                WS_CHILD | WS_TABSTOP | (ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY) as u32,
                0,
                0,
                1,
                1,
                parent,
                13 as HMENU,
                GetModuleHandleW(null()),
                null(),
            )
        };
        let mut hwnd = if library.is_null() {
            null_mut()
        } else {
            create("RICHEDIT50W")
        };
        let rich = !hwnd.is_null();
        if rich {
            SetWindowSubclass(hwnd,Some(chat_paint),1,0);
            SendMessageW(hwnd, EM_SETUNDOLIMIT, 0, 0);
            SendMessageW(hwnd, EM_EXLIMITTEXT, 0, TRANSCRIPT_LIMIT as isize);
            SendMessageW(hwnd, EM_SETBKGNDCOLOR, 0, rgb(draw::themed(CHAT_BASE)) as _);
        } else {
            hwnd = create("EDIT");
            if !hwnd.is_null() {
                SendMessageW(hwnd, EM_SETLIMITTEXT, TRANSCRIPT_LIMIT, 0);
            }
        }
        Self {
            hwnd,
            rich,
            source: false,
            displayed_source: false,
            displayed_theme: draw::theme(),
            id: String::new(),
            signature: 0,
            opened: Vec::new(),
            jump_fold:None,
            spans: Vec::new(),
            last_top: 0,
            text_len: 0,
            bounds: (0, 0, 0),
        }
    }

    unsafe fn format(&self, scope: usize, color: u32, twips: i32, bold: bool) {
        let fmt = CharFormat {
            size: size_of::<CharFormat>() as u32,
            mask: 0xc400000f, // Include all character effects and CFM_BACKCOLOR.
            effects: u32::from(bold),
            height: twips,
            color: rgb(draw::themed(color)),
            back: rgb(draw::themed(CHAT_BASE)),
            ..CharFormat::default()
        };
        SendMessageW(
            self.hwnd,
            EM_SETCHARFORMAT,
            scope,
            &fmt as *const _ as isize,
        );
    }

    unsafe fn set_paragraph(&self, mut fmt: ParaFormat) {
        fmt.size = size_of::<ParaFormat>() as u32;
        SendMessageW(self.hwnd, EM_SETPARAFORMAT, 0, &fmt as *const _ as isize);
    }

    unsafe fn paragraphs(&self, stops: &[i32], after: i32, inset: i32) {
        let mut fmt = ParaFormat {
            mask: 0x10 | 0x40 | 0x80 | 0x100, // tab stops, spacing before/after, native single leading
            tab_count: stops.len() as i16,
            before: if stops.is_empty() {0} else {75},
            after,
            ..ParaFormat::default()
        };
        // RichEdit measures tab stops from the formatting rectangle, while
        // the table computes column widths from its indented first cell.
        for (slot, stop) in fmt.stops.iter_mut().zip(stops) {
            *slot = stop + inset * 15;
        }
        self.set_paragraph(fmt);
    }

    // Only empty paragraphs use fixed leading. Text always grows with the font.
    unsafe fn spacer(&self, start: i32, end: i32, dip: i32) {
        self.select(start, end);
        self.set_paragraph(ParaFormat {
            mask: 0x100,
            rule: 4,
            line_spacing: dip * 15,
            ..ParaFormat::default()
        });
    }

    unsafe fn select(&self, from: i32, to: i32) {
        if self.rich {
            let range = [from, to];
            SendMessageW(self.hwnd, EM_EXSETSEL, 0, range.as_ptr() as isize);
        } else {
            SendMessageW(self.hwnd, EM_SETSEL, from as _, to as _);
        }
    }
    unsafe fn line(&self, at: i32) -> i32 {
        if self.rich {
            SendMessageW(self.hwnd, EM_EXLINEFROMCHAR, 0, at as isize).max(0) as i32
        } else {
            SendMessageW(self.hwnd, EM_LINEFROMCHAR, at as _, 0).max(0) as i32
        }
    }
    pub(super) unsafe fn first(&self) -> i32 {
        SendMessageW(self.hwnd, EM_GETFIRSTVISIBLELINE, 0, 0).max(0) as i32
    }
    pub(super) unsafe fn wheel(&mut self,lines:i32,smooth:bool) {
        if !smooth || !self.rich || self.id.is_empty() || GetCapture()==self.hwnd {
            self.scroll(lines);
            return
        }
        let hwnd=self.hwnd;
        let mut client=RECT::default();
        GetClientRect(hwnd,&mut client);
        let anchor=SendMessageW(hwnd,EM_LINEINDEX,self.first() as usize,0) as i32;
        if anchor<0 || client.bottom<1 {self.scroll(lines);return}
        let before=char_point(hwnd,anchor);
        let render=||TranscriptImage::render(hwnd,client,|dc|decorate(hwnd,dc,POINT{x:-1,y:-1}));
        let (frame,remaining)=if let Some(last)=GLIDE.take(){
            KillTimer(hwnd,CHAT_TIMER);
            let left=last.remaining();
            (last.from.current(&last.to,last.distance,left),left)
        }else{(render(),0)};
        // RichEdit remains the authority for line breaks, caret and selection.
        // Interpolate between its viewport renders, without truncating large
        // transcripts to EM_GETSCROLLPOS's 16-bit coordinates.
        SendMessageW(hwnd,EM_LINESCROLL,0,lines as isize);
        let distance=before.y.saturating_sub(char_point(hwnd,anchor).y).saturating_add(remaining);
        invalidate(hwnd);
        let Some(from)=frame else{return};
        if distance==0 || distance.saturating_abs()>=client.bottom {return}
        let Some(to)=render() else{return};
        if SetTimer(hwnd,CHAT_TIMER,12,None)!=0 {
            GLIDE.set(Some(Glide{from,to,distance,started:Instant::now()}));
        }
    }
    pub(super) unsafe fn scroll(&mut self, lines: i32) {
        stop_glide(self.hwnd);
        SendMessageW(self.hwnd, EM_LINESCROLL, 0, lines as isize);
        // The pointer stays still as the text moves. Re-evaluate the hover
        // footer for this viewport even when smooth scrolling is disabled.
        invalidate(self.hwnd);
    }
    pub(super) unsafe fn bottom(&mut self) {
        stop_glide(self.hwnd);
        // An enormous EM_LINESCROLL can place the last line at the very top
        // in an EDIT. Scrolling the final caret keeps the viewport filled.
        self.select(self.text_len, self.text_len);
        SendMessageW(self.hwnd, EM_SCROLLCARET, 0, 0);
        SendMessageW(self.hwnd, WM_VSCROLL, SB_BOTTOM as usize, 0);
        self.last_top = self.first();
        invalidate(self.hwnd);
    }
    pub(super) unsafe fn action(&self, rows: &[Value], point: POINT) -> Option<TranscriptAction> {
        if !self.rich {return None}
        let hit = hover_key(self.hwnd, point)?;
        let (item, table, expand) = match hit {
            Hover::Message(index, true) => (self.spans.get(index)?, None, false),
            Hover::Table(index, button @ (1 | 2)) => {
                let (at, ordinal) = DECOR.with(|v| {
                    let state = v.try_borrow().ok()?;
                    let tab = state.as_ref()?.tables.get(index)?;
                    Some((tab.start, tab.ordinal))
                })?;
                (self.spans.iter().find(|s| s.body <= at && s.end > at)?, Some(ordinal), button == 2)
            }
            _ => return None,
        };
        let row = rows.get(item.slot).filter(|r| fingerprint(r) == item.key)?;
        if let Some(index) = table {
            let values = tables::fields(&row["md"], index)?;
            Some(if expand {TranscriptAction::Expand(values)}
                else {TranscriptAction::Copy(tables::tsv(&values.rows))})
        } else {
            Some(TranscriptAction::Copy(s(row, "text").into()))
        }
    }

    pub(super) unsafe fn toggle_process(&mut self,l:LPARAM)->bool {
        stop_glide(self.hwnd);
        let pt=POINT{x:l as i16 as i32,y:(l>>16) as i16 as i32};
        let key = if self.rich {
            self.spans.iter().find_map(|item| {
                item.fold.filter(|_| inside(process_rect(self.hwnd, item, self.bounds.2), pt))
            })
        } else {
            let at = (SendMessageW(self.hwnd, 0x00d7, 0, l) & 65535) as i32;
            self.spans.iter().find_map(|item| item.fold.filter(|_| at >= item.start && at < item.time_end))
        };
        let Some(key) = key else {return false};
        self.jump_fold=Some(key);
        if self.opened.contains(&key){self.opened.retain(|k|*k!=key)}else{self.opened.push(key)}
        true
    }
    pub(super) unsafe fn hide(&mut self) {
        if self.id.is_empty() {
            return;
        }
        stop_glide(self.hwnd);
        links::cancel();
        LAST_HOVER.set(None);
        ShowWindow(self.hwnd, SW_HIDE);
        SetWindowTextW(self.hwnd, wide("").as_ptr());
        self.id.clear();
        self.spans.clear();
        DECOR.with(|v|*v.borrow_mut()=None);
        self.last_top = 0;
        self.text_len = 0;
    }

    pub(super) fn follow_id(&mut self, old: &str, new: &str) {
        if self.id == old { self.id = new.to_owned(); }
    }

    pub(super) unsafe fn smoke_work_toggle(&mut self) -> bool {
        let Some(item) = self.spans.iter().rev().find(|s| s.fold.is_some()) else {return false};
        let point = char_point(self.hwnd, item.time_end);
        let mut client = RECT::default();
        GetClientRect(self.hwnd, &mut client);
        inside(client, point) && self.toggle_process((point.x | (point.y << 16)) as LPARAM)
    }

    pub(super) unsafe fn smoke_table(&self, rows: &[Value], capture: impl FnOnce() -> bool) -> bool {
        let mut client = RECT::default();
        GetClientRect(self.hwnd, &mut client);
        let Some([copy, expand]) = DECOR.with(|v| {
            let state = v.borrow();
            let decoration = state.as_ref()?;
            Some(table_buttons(self.hwnd, decoration.tables.last()?, client.right, decoration.dpi))
        }) else {return false};
        let center = |r:RECT| POINT{x:(r.left+r.right)/2, y:(r.top+r.bottom)/2};
        let Some(TranscriptAction::Copy(tsv)) = self.action(rows, center(copy)) else {return false};
        let Some(TranscriptAction::Expand(values)) = self.action(rows, center(expand)) else {return false};
        let Some(answer) = self.spans.iter().rfind(|item| !item.mine && !item.process) else {return false};
        let bottom = char_point(self.hwnd, answer.end + 1).y;
        let button = message_button(client.right, bottom, false, self.bounds.2, px(self.bounds.2, Avatar::Agent.inset()));
        if !matches!(self.action(rows, center(button)), Some(TranscriptAction::Copy(raw))
            if raw == s(&rows[answer.slot], "text") && raw.contains("**1.9")) {
            return false;
        }
        let mut newer = rows.to_vec();
        newer[answer.slot]["text"] = json!("新回复");
        if [copy, expand, button].iter().any(|r| self.action(&newer, center(*r)).is_some()) {
            return false;
        }
        if !tsv.starts_with("区域\t新增面积\t状态\n西岸\t0.7 km²\t已核实") || tsv != tables::tsv(&values.rows) {
            return false;
        }
        SMOKE_MOUSE.set(Some(center(expand)));
        let ok = capture();
        SMOKE_MOUSE.set(None);
        ok && reader::open(GetParent(self.hwnd), values.rows, values.links, true)
    }

    pub(super) fn has_activity(&self, text: &str) -> bool {
        DECOR.with(|v| v.borrow().as_ref().and_then(|d| d.activity.as_ref())
            .is_some_and(|(_, label)| label == text))
    }

    pub(super) unsafe fn show(
        &mut self,
        area: Area,
        dpi: i32,
        font: HFONT,
        id: &str,
        rows: &[Value],
        agent: &str,
        avatar: Avatar,
        fallback_seconds: u64,
        activity: Option<&str>,
        owner: Option<&Target>,
    ) -> bool {
        if self.id!=id {self.opened.clear();self.jump_fold=None;}
        let mut h = DefaultHasher::new();
        avatar.hash(&mut h);
        self.opened.hash(&mut h);
        agent.hash(&mut h);
        draw::CUSTOM.get().hash(&mut h);
        self.source.hash(&mut h);
        let activity = activity.filter(|text| !self.source && !echoes_activity(rows, self.rich, text));
        activity.is_some().hash(&mut h);
        if !self.rich { activity.hash(&mut h); }
        fallback_seconds.hash(&mut h);
        owner.hash(&mut h);
        for row in rows {
            fingerprint(row).hash(&mut h);
            s(row, "workSummary").hash(&mut h);
            row["workSeconds"].as_u64().hash(&mut h);
        }
        let signature = h.finish();
        let same = self.id == id && !id.is_empty();
        let bounds = (area.2, area.3, dpi);
        let recolor = self.displayed_theme != draw::theme();
        if same && !recolor && self.signature == signature && self.bounds == bounds {
            if let Some(text) = activity.filter(|text| self.rich && !self.has_activity(text)) {
                DECOR.with(|v| {
                    if let Some((_, label)) = v.borrow_mut().as_mut().and_then(|d| d.activity.as_mut()) {
                        text.clone_into(label);
                    }
                });
                invalidate(self.hwnd);
            }
            place_child(self.hwnd, area, dpi);
            return true;
        }
        stop_glide(self.hwnd);
        let first = self.first();
        let anchor = SendMessageW(self.hwnd, EM_LINEINDEX, first as _, 0) as i32;
        let mut range = [0i32; 2];
        if self.rich {
            SendMessageW(self.hwnd, EM_EXGETSEL, 0, range.as_mut_ptr() as isize);
        } else {
            SendMessageW(
                self.hwnd,
                EM_GETSEL,
                range.as_mut_ptr() as usize,
                range.as_mut_ptr().add(1) as isize,
            );
        }
        let [a, b] = range;
        let selected = same && self.source == self.displayed_source && a != b;
        let follow = !same || (first >= self.last_top && !selected);
        links::cancel();
        let (mut content, spans, marks, tabs, mut links) = project(rows, &self.opened, self.rich,
            self.source, area.2 - avatar.inset() - 15, fallback_seconds);
        // A cached transcript stays readable while the new owner is loading.
        if owner.is_none() { links.clear() }
        let mut rules = Vec::new();
        if self.rich && !spans.is_empty(){content.insert(content.len()-1,13);}
        // A native empty paragraph anchors the status below the final footer.
        // It scrolls with the transcript without becoming selectable message text.
        let activity = activity.and_then(|text| {
            content.pop();
            if self.rich {
                if !spans.is_empty() { content.push(13); }
                let at = content.len() as i32;
                content.push(0);
                Some((at, text.to_owned()))
            } else {
                if !spans.is_empty() { content.extend([13, 10]); }
                content.extend(wide(text));
                None
            }
        });
        // Defer the native paint until ranges, selection and viewport agree.
        place_child(self.hwnd, area, dpi);
        SendMessageW(self.hwnd, WM_SETREDRAW, 0, 0);
        SendMessageW(self.hwnd, WM_SETFONT, font as usize, 0);
        if SetWindowTextW(self.hwnd, content.as_ptr()) == 0 {
            // Never show text from the previous session under a new title.
            SendMessageW(self.hwnd, WM_SETREDRAW, 1, 0);
            ShowWindow(self.hwnd, SW_HIDE);
            self.hide();
            return false;
        }
        if self.rich {
            SendMessageW(self.hwnd, EM_SETBKGNDCOLOR, 0, rgb(draw::themed(CHAT_BASE)) as _);
            // Native twips already include monitor DPI. Apply only the extra
            // zoom used by the popup, including the work-area size cap.
            let native = GetDpiForWindow(self.hwnd).max(1);
            SendMessageW(self.hwnd, EM_SETZOOM, dpi as usize, native as isize);
            self.format(SCF_ALL, WHITE, 210, false);
            self.select(0, -1);
            self.paragraphs(&[], 0, 0);
            for tab in &tabs {
                if tab.stacked {continue}
                self.select(tab.body, tab.end);
                let row = &spans[spans.partition_point(|p| p.end < tab.body)];
                let inset = avatar.inset() + if row.process { PROCESS_INSET } else { 0 };
                self.paragraphs(&tab.stops, 90, inset);
                let mut header = true;
                for at in tab.body..tab.end {
                    if content[at as usize] == 13 {
                        rules.push((at + 1, header));
                        header = false;
                    }
                }
            }
            let mut gap_budget = 512;
            for p in &spans {
                let start = p.body_start();
                if p.end <= start {continue}
                self.select(p.start, p.end);
                self.set_paragraph(ParaFormat {
                    mask: 8 | 1 | 2, // alignment and indents, preserving table stops
                    indents: if p.mine {
                        [(26 + BUBBLE_PAD) * 15, (avatar.bubble_inset() + BUBBLE_PAD) * 15, 0]
                    } else {
                        [avatar.inset() * 15, 120, 0]
                    },
                    alignment:if p.mine {2} else {1}, ..ParaFormat::default()
                });
                // Pad the outer edges once per bubble, never every hard break.
                self.select(start, start + 1);
                self.set_paragraph(ParaFormat {mask: 0x40, before: if p.mine { 120 } else { 80 }, ..ParaFormat::default()});
                self.select(p.end - 1, p.end);
                self.set_paragraph(ParaFormat {mask: 0x80, after: if p.mine { 120 } else { 90 }, ..ParaFormat::default()});
                let footer = p.end + 1;
                self.spacer(footer, (footer + 1).min(content.len() as i32 - 1), FOOTER_DIP);
                // Keep paragraph and stacked-table separators selectable, but
                // don't spend a full text line on each blank row in preview.
                if !self.source && p.breaks > 1 && gap_budget > 0 {
                    for (offset, pair) in content[start as usize..p.end as usize].windows(2).enumerate() {
                        if pair == [13, 13] {
                            let at = start + offset as i32 + 1;
                            self.spacer(at, at + 1, 8);
                            gap_budget -= 1;
                            if gap_budget == 0 {break}
                        }
                    }
                }
                if p.process {
                    self.select(start,p.end);
                    self.format(SCF_SELECTION,FAINT,178,false);
                    let offset=ParaFormat{
                        size:size_of::<ParaFormat>() as u32,mask:1,
                        indents:[(avatar.inset()+PROCESS_INSET)*15,0,0],
                        ..ParaFormat::default()
                    };
                    SendMessageW(self.hwnd,EM_SETPARAFORMAT,0,&offset as *const _ as isize);
                }
                if p.time_end>p.start {
                    self.select(p.start,p.time_end);
                    self.format(SCF_SELECTION,FAINT,185,false);
                    self.set_paragraph(ParaFormat {mask: 0x80, after: 65, ..ParaFormat::default()});
                    if start > p.time_end + 1 {
                        self.select(p.time_end + 1, start - 1);
                        self.format(SCF_SELECTION,FAINT,185,false);
                        self.set_paragraph(ParaFormat {mask: 0x80, after: 45, ..ParaFormat::default()});
                    }
                }
            }
            // Restore a dedicated toolbar line after compacting blank paragraphs.
            for tab in &tabs {
                if tab.start < tab.body { self.spacer(tab.start, tab.body, 27) }
            }
            for mark in marks {
                self.select(mark.start, mark.end);
                let fmt = mark.format();
                SendMessageW(
                    self.hwnd,
                    EM_SETCHARFORMAT,
                    SCF_SELECTION,
                    &fmt as *const _ as isize,
                );
            }
            if let Some((at, _)) = activity.as_ref() {
                self.spacer(*at, *at, ACTIVITY_HEIGHT + ACTIVITY_GAP);
            }
            links::format(self, &links);
        }
        self.displayed_source = self.source;
        self.displayed_theme = draw::theme();
        self.text_len = (content.len() - 1) as i32;
        DECOR.with(|v|*v.borrow_mut()=Some(Decoration { owner: owner.cloned(), spans: spans.clone(),
            agent: agent.to_owned(), dpi, avatar, rules, tables: tabs, links, activity }));
        SendMessageW(self.hwnd, WM_SETREDRAW, 1, 0);
        self.bottom();
        let shift = |at| relocate(&self.spans, &spans, at);
        if selected {
            if let (Some(x), Some(y)) = (shift(a), shift(b)) {
                self.select(x, y);
            }
        }
        if !follow {
            let target = shift(anchor).map_or(first, |at| self.line(at));
            self.scroll(target - self.first());
        }
        if let Some(key)=self.jump_fold.take() {
            if let Some(item)=spans.iter().find(|p|p.fold==Some(key)) {
                // Bring a newly revealed timeline into view without losing the
                // user's place when the whole turn already fits.
                let top=char_point(self.hwnd,item.start).y;
                if top<0 || top>=px(dpi,area.3-24) {
                    // The first visible paragraph can itself be clipped by
                    // RichEdit's fractional scroll. Leave a line of headroom.
                    self.scroll(self.line(item.start) - self.first() - 1);
                }
            }
        }
        self.id = id.to_owned();
        self.signature = signature;
        self.bounds = bounds;
        self.spans = spans;
        invalidate(self.hwnd);
        true
    }
}

/// Some msftedit versions ignore WM_PRINTCLIENT. Prefer a native paint into
/// the provided off-screen DC. As a last resort ask the control to lay out its
/// visible text there, using its own styles. No desktop pixels are read.
pub(super) unsafe fn render_visible(hwnd: HWND, dc: HDC, width: i32, height: i32) {
    const EM_FORMATRANGE: u32 = WM_USER + 57;
    #[repr(C, packed(4))]
    struct Range {
        dest: HDC,
        target: HDC,
        area: RECT,
        page: RECT,
        start: i32,
        end: i32,
    }
    let first = SendMessageW(hwnd, EM_GETFIRSTVISIBLELINE, 0, 0);
    let index = SendMessageW(hwnd, EM_LINEINDEX, first as usize, 0) as i32;
    let rect = RECT {
        left: 0,
        top: 0,
        right: width * 1440 / GetDeviceCaps(dc, LOGPIXELSX as i32).max(1),
        bottom: height * 1440 / GetDeviceCaps(dc, LOGPIXELSY as i32).max(1),
    };
    let range = Range {
        dest: dc,
        target: dc,
        area: rect,
        page: rect,
        start: index.max(0),
        end: -1,
    };
    SetBkColor(dc, rgb(draw::themed(CHAT_BASE)));
    SetTextColor(dc, rgb(draw::themed(WHITE)));
    SendMessageW(hwnd, EM_FORMATRANGE, 1, &range as *const _ as isize);
    SendMessageW(hwnd, EM_FORMATRANGE, 0, 0);
}

// The application has one RichEdit on an STA thread. Exercise that same
// lifecycle in the parallel test harness, including on assertion failures.
// Destroy HWNDs before thread-local paint state is torn down.
#[cfg(test)]
struct NativeChat {
    _guard: std::sync::MutexGuard<'static, ()>,
    host: HWND,
    font: HFONT,
    chat: Chat,
}

#[cfg(test)]
impl NativeChat {
    unsafe fn new() -> Self {
        static UI: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let guard = UI.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        let host = CreateWindowExW(0, wide("STATIC").as_ptr(), null(), WS_POPUP,
            0, 0, 800, 800, null_mut(), null_mut(), GetModuleHandleW(null()), null());
        if host.is_null() {
            CoUninitialize();
            panic!("could not create native chat test host");
        }
        let fixture = Self {
            _guard: guard,
            host,
            font: draw::font(96, 14),
            chat: Chat::create(host),
        };
        assert!(fixture.chat.rich && !fixture.font.is_null());
        fixture
    }
}

#[cfg(test)]
impl Drop for NativeChat {
    fn drop(&mut self) {
        unsafe {
            self.chat.hide();
            DestroyWindow(self.host);
            DeleteObject(self.font);
            CoUninitialize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_time_uses_the_local_calendar_day() {
        let today = SYSTEMTIME { wYear: 2026, wMonth: 12, wDay: 2, ..SYSTEMTIME::default() };
        let mut sent = SYSTEMTIME { wHour: 9, wMinute: 6, ..today };
        assert_eq!(format_stamp(&sent, &today), "09:06");
        sent.wDay = 1;
        assert_eq!(format_stamp(&sent, &today), "12/01  09:06");
        sent.wDay = 2;
        sent.wYear -= 1;
        assert_eq!(format_stamp(&sent, &today), "12/02  09:06");
        unsafe {
            assert!(local_stamp(0).is_empty());
            assert!(local_stamp(u64::MAX).is_empty());
        }
    }

    #[test]
    fn only_the_last_visible_assistant_reply_can_replace_an_activity() {
        let activity = "正在搜索网页";
        let mut rows = vec![
            json!({"role":"assistant", "text":"**正在搜索网页**", "md":{"text":"正在搜索网页\n"}}),
            json!({"role":"tool", "text":"ignored"}),
        ];
        assert!(echoes_activity(&rows, true, activity));
        assert!(!echoes_activity(&rows, false, activity));
        assert!(!echoes_activity(&rows, true, "正在搜索网页 · 地图"));
        rows.push(json!({"role":"user","text":activity}));
        assert!(!echoes_activity(&rows, true, activity));
    }

    #[test]
    fn live_activity_scrolls_after_the_last_message_without_entering_its_text() {
        let rows: Vec<_> = (0..20).map(|n| json!({"role":"user","text":format!("问题 {n}")})).collect();
        unsafe {
            let mut fixture = NativeChat::new();
            let font = fixture.font;
            let chat = &mut fixture.chat;
            let show = |chat: &mut Chat, hint| chat.show(Area(0, 0, 380, 160), 96, font,
                "activity", &rows, "Codex", Avatar::Agent, 0, hint, None);
            assert!(show(chat, Some("正在思考")));
            assert_eq!(chat.spans.len(), rows.len());
            let at = chat.spans.last().unwrap().end + 2;
            assert_eq!(chat.text_len, at);
            let y = char_point(chat.hwnd, at).y;
            assert!((0..160).contains(&y));
            assert!((y - char_point(chat.hwnd, at - 1).y - FOOTER_DIP).abs() <= 1);
            chat.scroll(-10);
            let first = chat.first();
            assert!(char_point(chat.hwnd, at).y >= 160);
            assert!(show(chat, Some("正在搜索网页")));
            assert!(chat.has_activity("正在搜索网页"));
            assert_eq!(chat.first(), first);
            chat.source = true;
            assert!(show(chat, Some("正在搜索网页")));
            assert!(!chat.has_activity("正在搜索网页"));
            chat.source = false;
            assert!(show(chat, None));
            assert_eq!(chat.text_len, at - 1);
        }
    }

    #[test]
    fn native_bubble_footer_and_compact_rows_follow_popup_zoom() {
        let rows = [
            json!({"role":"user","text":"显示示例"}),
            json!({"role":"assistant","text":"准备中"}),
            json!({"role":"assistant","text":"North\n北区\n\nSouth\n南区"}),
            json!({"role":"user","text":"完成"}),
        ];
        unsafe {
            // A hidden host exercises the same RichEdit used on screen.
            let mut fixture = NativeChat::new();
            let font = fixture.font;
            let chat = &mut fixture.chat;
            for (dpi, avatar) in [96, 120, 144].into_iter().flat_map(|dpi| Avatar::ALL.map(|a| (dpi, a))) {
                assert!(chat.show(Area(0, 0, 436, 440), dpi, font, "layout", &rows, "Codex", avatar, 0, None, None));
                assert_eq!(chat.spans.len(), 3);
                let point = |i| char_point(chat.hwnd, i);
                let item = &chat.spans[1];
                assert!(item.fold.is_some());
                let footer = point(item.end + 1).y;
                let gap = point(chat.spans[2].start).y - footer;
                assert!((gap - px(dpi, FOOTER_DIP)).abs() <= 1);
                assert!((point(item.start).x - px(dpi, avatar.inset())).abs() <= px(dpi, 4));
                let hit = process_rect(chat.hwnd, item, dpi);
                assert!(inside(hit, point(item.time_end)));
                assert!(!inside(hit, point(item.body)));
                let mine = &chat.spans[2];
                let right = px(dpi, 436);
                let pad = px(dpi, avatar.bubble_inset());
                let rect = message_body(chat.hwnd, mine, right, point(mine.start).y,
                    point(mine.end + 1).y, dpi, pad);
                assert!(rect.left < point(mine.start).x && rect.left > px(dpi, 260),
                    "dpi={dpi}, avatar={avatar:?}, bubble={}, text={}", rect.left, point(mine.start).x);
                let middle = |r: RECT| POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
                let bubble = middle(rect);
                assert!(matches!(hover_key(chat.hwnd, bubble), Some(Hover::Message(2, false))));
                assert!(hover_key(chat.hwnd, POINT { x: px(dpi, 100), ..bubble }).is_none());
                let body = point(item.body);
                assert!(hover_key(chat.hwnd, POINT { x: right - px(dpi, 30), y: body.y + px(dpi, 5) }).is_none());
                let icon = portrait(&chat.spans, 2, avatar, right, rect.top, dpi);
                assert_eq!(icon.is_none(), avatar == Avatar::Hidden);
                if let Some(icon) = icon {
                    assert!(rect.right < icon.left);
                    assert!(matches!(hover_key(chat.hwnd, middle(icon)), Some(Hover::Message(2, false))));
                }
                let button = message_button(right, rect.bottom, true, dpi, pad);
                assert!(matches!(chat.action(&rows, middle(button)), Some(TranscriptAction::Copy(raw)) if raw == "完成"));
                // Exercise compact line metrics even when the local fallback font is taller.
                chat.select(item.start, item.time_end);
                chat.set_paragraph(ParaFormat {mask: 0x80 | 0x100, rule: 4,
                    line_spacing: 14 * 15, ..ParaFormat::default()});
                let compact = process_rect(chat.hwnd, item, dpi);
                assert!(inside(compact, point(item.time_end)));
                assert!(!inside(compact, point(item.body)), "dpi={dpi}, header bottom={}, body y={}",
                    compact.bottom, point(item.body).y);
            }
        }
    }

    #[test]
    fn native_table_toolbar_has_its_own_line_when_stacked() {
        let src = "简述\n\n|片区|备注|\n|---|---|\n|北岸|复核<br>完成|\n\n|姓名|数目|\n|---|---|\n|A|2|";
        let rows = [json!({"role":"assistant","text":src,"md":agenthub::markdown(src)})];
        unsafe {
            let mut fixture = NativeChat::new();
            let font = fixture.font;
            let chat = &mut fixture.chat;
            for (dpi, avatar) in [96, 120, 144, 192].into_iter().flat_map(|dpi| Avatar::ALL.map(|a| (dpi, a))) {
                assert!(chat.show(Area(0, 0, 380, 360), dpi, font, "stacked", &rows, "Codex", avatar, 0, None, None));
                DECOR.with(|state| {
                    let state = state.borrow();
                    let tables = &state.as_ref().unwrap().tables;
                    assert_eq!(tables.len(), 2);
                    assert!(tables[0].stacked && !tables[1].stacked);
                    for (i, table) in tables.iter().enumerate() {
                        let [copy, expand] = table_buttons(chat.hwnd, table, px(dpi, 380), dpi);
                        if table.stacked {
                            assert!(char_point(chat.hwnd, table.body).y + 1 >= copy.bottom);
                        } else {
                            let first = char_point(chat.hwnd, table.body);
                            let second = char_point(chat.hwnd, table.body + 3); // 姓名 + tab
                            let width = px(dpi, table.stops[0] / 15);
                            assert_eq!(second.y, first.y);
                            assert!((second.x - first.x - width).abs() <= px(dpi, 4),
                                "dpi={dpi}, avatar={avatar:?}, first={}, second={}, width={width}", first.x, second.x);
                            assert!(char_point(chat.hwnd, table.body + 5).x < copy.left);
                        }
                        let point = POINT{x:expand.left + 2, y:expand.top + 2};
                        let Some(TranscriptAction::Expand(fields)) = chat.action(&rows, point) else {panic!()};
                        assert_eq!(fields.rows[0][0], ["片区", "姓名"][i]);
                    }
                });
            }
        }
    }

    #[test]
    fn anchors_follow_utf16_and_prepended_messages() {
        assert_eq!(size_of::<CharFormat>(), 116);
        assert_eq!(size_of::<ParaFormat>(), 188);
        let rows = [
            json!({"role":"user","text":"旧记录"}),
            json!({"role":"assistant","text":"比例尺 🌏\r\n已确认"}),
            json!({"role":"user","text":"下一轮"}),
            json!({"role":"tool","text":"hidden"}),
        ];
        for rich in [true, false] {
            let (text, next, _, _) = transcript(&rows, "Antigravity", rich, false, 424);
            let (_, before, _, _) = transcript(&rows[1..], "Antigravity", rich, false, 424);
            assert_eq!(next.len(), 3);
            let body = String::from_utf16(&text).unwrap();
            assert!(!body.contains("hidden"));
            assert_eq!(text[next[2].start as usize], '下' as u16);
            let at = before[0].time_end + 4;
            assert_eq!(relocate(&before, &next, at), Some(next[1].time_end + 4));
        }
    }
    #[test]
    fn markdown_marks_are_local_utf16_and_never_cross_messages() {
        let rows = [
            json!({"role":"user","text":"**照抄**","md":{"text":"照抄"}}),
            json!({"role":"assistant","text":"🌏\n**湖泊**","md":{"text":"🌏\n湖泊","runs":[
                {"start":1,"len":1,"style":16},
                {"start":3,"len":2,"style":1},
                {"start":1,"len":4000,"style":8},
            ]}}),
            json!({"role":"user","text":"继续"}),
        ];
        let (text, _, marks, _) = transcript(&rows, "ZCode", true, false, 424);
        assert_eq!(marks.len(), 1);
        let m = marks[0];
        assert_eq!(
            String::from_utf16(&text[m.start as usize..m.end as usize]).unwrap(),
            "湖泊"
        );
        assert_eq!(m.format().effects, 1);
        let rendered = String::from_utf16(&text).unwrap();
        assert!(rendered.contains("**照抄**"));
        assert!(rendered.contains("🌏\r湖泊"));
        for (rich, source) in [(true, true), (false, false)] {
            let (text, _, marks, _) = transcript(&rows, "ZCode", rich, source, 424);
            assert!(String::from_utf16(&text).unwrap().contains("**湖泊**"));
            assert!(marks.is_empty());
        }
    }

    #[test]
    fn fold_only_intermediate_messages() {
        let rows=[json!({"role":"user","text":"问题"}),json!({"role":"assistant","text":"步骤甲"}),
                  json!({"role":"assistant","text":"步骤乙"}),json!({"role":"assistant","text":"答案"})];
        let (v,spans,_,_,_)=project(&rows,&[],true,false,420,0);
        let body=String::from_utf16(&v).unwrap();
        assert!(body.contains("工作过程"));
        assert!(body.contains("问题") && body.contains("答案") && !body.contains("步骤"));
        assert!(spans.iter().all(|s|!s.process));
        let (v,open,_,_,_)=project(&rows,&[spans[1].fold.unwrap()],true,false,420,0);
        assert_eq!(open.iter().map(|s|s.process).collect::<Vec<_>>(),[false,true,true,false]);
        let body=String::from_utf16(&v).unwrap();
        assert!(!body.contains("收起过程") && !body.contains("条"));
        assert!(body.find("步骤甲").unwrap()<body.find("步骤乙").unwrap() && body.find("步骤乙").unwrap()<body.find("答案").unwrap());
    }
    #[test]
    fn work_summary_uses_only_public_details_and_the_last_turn_measurement() {
        let rows = [
            json!({"role":"assistant","text":"旧消息","at":1,"workSeconds":12}),
            json!({"role":"user","text":"再来一次","at":50}),
            json!({"role":"assistant","text":"结果","at":77777,"workSummary":"执行了 1 条命令",
                "reasoning":"hidden","arguments":"hidden"}),
        ];
        for rich in [false, true] {
            let (v, spans, _, _, _) = project(&rows, &[], rich, false, 420, 89);
            let body = String::from_utf16(&v).unwrap();
            assert!(body.contains("用时 12秒") && body.contains("用时 1分钟 29秒"));
            assert!(!body.contains("执行了") && spans[0].fold.is_none());
            let (v, expanded, _, _, _) = project(&rows, &[spans[2].fold.unwrap()], rich, false, 420, 89);
            let body = String::from_utf16(&v).unwrap();
            assert!(body.contains("执行了 1 条命令") && !body.contains("hidden"));
            assert_eq!(v[expanded[2].body as usize], '结' as u16);
            assert_eq!(relocate(&spans, &expanded, spans[2].body), Some(expanded[2].body));
            let (v, _, _, _, _) = project(&rows, &[], rich, false, 420, 0);
            let body = String::from_utf16(&v).unwrap();
            assert!(body.contains("工作过程") && body.matches("用时").count() == 1);
            let (v, _, _, _, _) = project(&rows[..2], &[], rich, false, 420, 89);
            assert!(!String::from_utf16(&v).unwrap().contains("1分钟 29秒"));
            let mut measured = rows.clone();
            measured[2]["workSeconds"] = json!(174);
            let (v, _, _, _, _) = project(&measured, &[], rich, false, 420, 184);
            let body = String::from_utf16(&v).unwrap();
            assert!(body.contains("用时 2分钟 54秒") && !body.contains("3分钟 4秒"));
        }
    }

    #[test]
    fn table_links_use_utf16_offsets_within_each_expanded_cell() {
        let md = agenthub::markdown("[前言](https://example.org/)\n\n|列|链接|\n|---|---|\n|🌏|🌙[甲](https://example.org/a)[乙](https://example.org/b)|");
        let table = tables::fields(&md, 0).unwrap();
        assert_eq!(table.rows[1][1], "🌙甲乙");
        assert_eq!(table.links.len(), 2);
        for (i, (row, col, link)) in table.links.iter().enumerate() {
            assert_eq!((*row, *col, link.start, link.end), (1, 1, i as i32 + 2, i as i32 + 3));
            assert_eq!(&*link.target, ["https://example.org/a", "https://example.org/b"][i]);
        }
    }

    #[test]
    fn table_actions_preserve_empty_cells_emoji_and_embedded_newlines() {
        let src = "|片区|备注|\n|---|---|\n|🌙||\n|A\\|B|含\"引号\"<br>第二行|";
        let md = agenthub::markdown(src);
        let values = tables::fields(&md, 0).unwrap();
        assert_eq!(tables::tsv(&values.rows), "片区\t备注\n🌙\t\nA|B\t\"含\"\"引号\"\"\n第二行\"");
        assert!(tables::fields(&md, 1).is_none());
        let bad = json!({"text":"🌏", "tables":[[[[0,1]]]]});
        assert!(tables::fields(&bad, 0).is_none());
    }

    #[test]
    fn tables_follow_the_viewport_and_keep_the_original_source() {
        let src = "|地区|面积|状态|\n|---|---|---|\n|北岸|1.2 km²|**已核实**|\n|🌏||待复核|\n\n**结尾**";
        let rows = [json!({"role":"assistant","text":src,"md":agenthub::markdown(src)})];
        let (v, _, _, tabs) = transcript(&rows, "Codex", true, false, 424);
        let body = String::from_utf16(&v).unwrap();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].stops.len(), 2);
        assert!(body.contains("地区\t面积\t状态\r北岸\t1.2 km²\t已核实"));
        assert!(body.contains("🌏\t—\t待复核"));
        let (v, _, marks, tabs) = transcript(&rows, "Codex", true, false, 120);
        assert!(tabs[0].stacked);
        let body = String::from_utf16(&v).unwrap();
        assert!(body.contains("状态\u{2002}待复核"));
        for value in ["结尾", "已核实"] {
            assert!(marks.iter().any(|m| m.style & 1 != 0 &&
                String::from_utf16(&v[m.start as usize..m.end as usize]).unwrap() == value));
        }
        let (v, _, _, tabs) = transcript(&rows, "Codex", true, true, 120);
        assert!(tabs.is_empty());
        assert!(String::from_utf16(&v).unwrap().contains("|北岸|1.2 km²|**已核实**|"));
    }

    #[test]
    fn multiline_escaped_and_long_cells_keep_their_column_names() {
        let long = "中文段落".repeat(50);
        let src = format!("|名称|说明|\n|---|---|\n|A\\|B|{long}<br>第二行|");
        let rows = [json!({"role":"assistant","text":src,"md":agenthub::markdown(&src)})];
        let (v, _, _, tabs) = transcript(&rows, "Codex", true, false, 424);
        assert!(tabs[0].stacked);
        let body = String::from_utf16(&v).unwrap();
        assert!(body.contains("名称\u{2002}A|B"));
        let expected = format!("说明\u{2002}{long}\r第二行");
        assert!(body.contains(expected.as_str()));
    }
}
