//! A single native, selectable transcript. Only the expanded card owns text.
//! SetWindowTextW receives plain UTF-16. Formatting is applied by ranges, never
//! by interpreting user/model output as RTF, HTML or commands.
use super::*;
mod tables;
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
        if self == Self::Hidden { 3 } else { 34 }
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
const PROCESS_WIDTH: i32 = 71;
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
                | (u32::from(b & 32 != 0) << 2)
                | (u32::from(b & 128 != 0) << 3),
            height: if title {
                235
            } else if code || table {
                182
            } else {
                195
            },
            color: rgb(draw::themed(if b & tables::LABEL != 0 {
                FAINT
            } else if b & tables::HEADER != 0 {
                0xc8c9ce
            } else if code {
                0xc1dfff
            } else if b & 32 != 0 {
                SKY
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
    start: i32,
    end: i32, // Exclusive. A CR and a dedicated footer follow each RichEdit body.
    breaks: usize,
    fold: Option<u64>,
    time_end: i32,
    epoch:u64,
    process:bool,
    mine: bool,
    key: u64,
}

impl Span {
    fn body_start(&self) -> i32 {
        self.time_end + i32::from(self.time_end > self.start)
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
    h.finish()
}

/// Rich Edit 4.1 stores a hard break as one CR. EDIT stores CRLF. Selection
/// positions are code-unit offsets, not UTF-8 indices or Unicode characters.
#[cfg(test)]
fn transcript(rows:&[Value],_:&str,rich:bool,source:bool,width:i32)->(Vec<u16>,Vec<Span>,Vec<Mark>,Vec<tables::Tabs>){
    project(rows,&[],rich,source,width)
}
fn project(
    rows: &[Value],
    opened: &[u64],
    rich: bool,
    source: bool,
    width: i32,
) -> (Vec<u16>, Vec<Span>, Vec<Mark>, Vec<tables::Tabs>) {
    let br: &[u16] = if rich { &[13] } else { &[13, 10] };
    let mut text = Vec::new();
    let mut spans = Vec::new();
    let mut marks = Vec::new();
    let mut tabs = Vec::new();
    let mut skip=0;
    let mut last_end=0;
    for (i,row) in rows.iter().enumerate() {
        if i<skip {continue}
        let mut fold=None;
        let mut label=String::new();
        if i>=last_end && s(row,"role")=="assistant" {
            last_end=i+rows[i..].iter().take_while(|r|s(r,"role")=="assistant").count();
            let count=last_end-i-1;
            if count>0 {
                let key=fingerprint(row) ^ (i as u64).rotate_left(32);
                let expanded=opened.contains(&key);
                fold=Some(key);
                if expanded {label="过程　".to_owned();}
                if !expanded {skip=last_end-1;}
            }
        }
        let row=&rows[i.max(skip)];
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
            tables::reflow(md, width, &mut text, base, &mut marks, first, &mut tabs);
        }
        spans.push(Span {
            start,
            end: text.len() as i32,
            breaks: text[base..].iter().filter(|&&unit| unit == 13).count(),
            fold,
            time_end,
            epoch:row["at"].as_f64().unwrap_or_default() as u64,
            process:i+1<last_end && skip<=i,
            mine,
            key: fingerprint(row),
        });
    }
    text.push(0);
    (text, spans, marks, tabs)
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
        .map(|(_, p)| p.start + (at - span.start))
}

thread_local! {
    static GLIDE:RefCell<Option<Glide>>=const{RefCell::new(None)};
    static HINT:Cell<Option<(i32,i32,i32,i32,u64)>>=const{Cell::new(None)};
    static DECOR:RefCell<Option<(Vec<Span>,String,i32,Avatar)>>=const {RefCell::new(None)};
    static LAST_HOVER:Cell<Option<(i32,bool)>>=const {Cell::new(None)};
    static CHAT_BUF:RefCell<Option<draw::ChatBackbuf>>=const {RefCell::new(None)};
}

/// Compute which message row (if any) and whether the `"过程"` fold button is under `mouse`,
/// so `WM_MOUSEMOVE` never invalidates the RichEdit when hover state hasn't changed.
unsafe fn hover_key(hwnd: HWND, mouse: POINT) -> Option<(i32, bool)> {
    DECOR.with(|v| {
        let Ok(state) = v.try_borrow() else { return None };
        let Some((spans, _, dpi, avatar)) = state.as_ref() else { return None };
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client);
        if mouse.x < 0 || mouse.x >= client.right || mouse.y < 0 || mouse.y >= client.bottom {
            return None;
        }
        let pad = px(*dpi, avatar.inset());
        for (i, item) in spans.iter().enumerate() {
            let start = item.body_start();
            if item.end <= start { continue }
            let a = char_point(hwnd, start);
            if item.time_end > item.start && a.y >= -px(*dpi, 4) && a.y < client.bottom + px(*dpi, 30) {
                let p = char_point(hwnd, item.start);
                if mouse.x >= p.x - px(*dpi, 5)
                    && mouse.x < p.x + px(*dpi, 52)
                    && mouse.y >= p.y - px(*dpi, 3)
                    && mouse.y < p.y + px(*dpi, 18)
                {
                    return Some((i as i32, true));
                }
            }
            if a.y >= client.bottom { break }
            let bottom = char_point(hwnd, item.end + 1).y;
            let footer = bottom + px(*dpi, FOOTER_DIP);
            if footer <= 0 || bottom <= a.y { continue }
            if mouse.y >= a.y && mouse.y < footer {
                let fold = item.fold.filter(|_| item.time_end == item.start);
                let hot = fold.is_some()
                    && mouse.x >= pad
                    && mouse.x < pad + px(*dpi, PROCESS_WIDTH)
                    && mouse.y >= bottom;
                return Some((i as i32, hot));
            }
        }
        None
    })
}
unsafe fn local_stamp(epoch:u64)->String{
    #[link(name="kernel32")]
    extern "system" {
        fn FileTimeToLocalFileTime(src:*const FILETIME,dst:*mut FILETIME)->i32;
        fn FileTimeToSystemTime(src:*const FILETIME,dst:*mut SYSTEMTIME)->i32;
    }
    if epoch==0 || epoch>253402300799{return String::new()}
    let ticks=(epoch+11644473600)*10000000;
    let utc=FILETIME{dwLowDateTime:ticks as u32,dwHighDateTime:(ticks>>32) as u32};
    let mut file=FILETIME::default();
    let mut t=SYSTEMTIME::default();
    if FileTimeToLocalFileTime(&utc,&mut file)==0 || FileTimeToSystemTime(&file,&mut t)==0{return String::new()}
    format!("{:02}/{:02}  {:02}:{:02}",t.wMonth,t.wDay,t.wHour,t.wMinute)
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
    let inset = px(dpi, 11);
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
    if msg==WM_ERASEBKGND {
        return 1;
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
            let has_spans = DECOR.with(|v| v.try_borrow().ok().is_some_and(|s| s.as_ref().is_some_and(|d| !d.0.is_empty())));
            let mut ps = PAINTSTRUCT::default();
            let dest = BeginPaint(hwnd, &mut ps);
            if !dest.is_null() {
                HINT.set(None);
                let mut mouse = cursor();
                ScreenToClient(hwnd, &mut mouse);
                // Take ChatBackbuf out of RefCell before DefSubclassProc/decorate (re-entrancy safe).
                let mut buf = CHAT_BUF
                    .with(|slot| slot.borrow_mut().take())
                    .unwrap_or_else(draw::ChatBackbuf::new);
                let painted = if let Some(dc) = buf.prepare(cw, ch, themed(BASE)) {
                    DefSubclassProc(hwnd, WM_PRINTCLIENT, dc as WPARAM, (0x04 | 0x08) as LPARAM);
                    if has_spans && buf.is_solid(themed(BASE)) {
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
    HINT.set(None);
    let mut mouse = cursor();
    ScreenToClient(hwnd, &mut mouse);
    let dc = w as HDC;
    if !dc.is_null() {
        decorate(hwnd, dc, mouse);
    }
    result
}
unsafe fn decorate(hwnd:HWND,dc:HDC,mouse:POINT) {
    DECOR.with(|v|{
        let Ok(state)=v.try_borrow() else{return};
        let Some((spans,agent,dpi,avatar))=state.as_ref() else{return};
        let mut client=RECT::default();
        GetClientRect(hwnd,&mut client);
        let point=|index:i32|char_point(hwnd,index);
        for (i,item) in spans.iter().enumerate(){
            let start = item.body_start();
            if item.end <= start {continue}
            let a=point(start);
            if item.time_end>item.start && a.y>=-px(*dpi,4) && a.y<client.bottom+px(*dpi,30) {
                let p=point(item.start);
                let hot=mouse.x>=p.x-px(*dpi,5) && mouse.x<p.x+px(*dpi,52)
                    && mouse.y>=p.y-px(*dpi,3) && mouse.y<p.y+px(*dpi,18);
                draw::process_arrow(dc,p.x+px(*dpi,26),p.y+px(*dpi,2),*dpi,true,hot);
                if hot {
                    if let Some(key)=item.fold {
                        HINT.set(Some((p.x-px(*dpi,5),p.y-px(*dpi,3),p.x+px(*dpi,52),p.y+px(*dpi,18),key)));
                    }
                }
            }
            if a.y>=client.bottom {break}
            // EM_POSFROMCHAR returns a line origin, not the glyph bottom.
            // The next paragraph starts after all leading, fallback fonts,
            // headings and row padding, even when the last line wraps.
            let bottom = point(item.end + 1).y;
            let footer = bottom + px(*dpi, FOOTER_DIP);
            if footer <= 0 || bottom <= a.y {continue}
            let pad=px(*dpi,avatar.inset());
            let mut bubble = RECT {
                left: if item.mine { px(*dpi, 26) } else { pad },
                right: client.right - if item.mine { pad } else { px(*dpi, 26) },
                top: a.y,
                bottom,
            };
            if item.process {
                draw::process_rail(dc,pad+px(*dpi,11),a.y,bottom,*dpi);
            } else if bottom > 0 {
                fit_bubble(hwnd, item, *dpi, &mut bubble);
                draw::message_surface(dc,bubble,*dpi,item.mine,client.bottom);
            }
            let hover = mouse.x >= 0 && mouse.x < client.right && mouse.y >= a.y && mouse.y < footer;
            let fold = item.fold.filter(|_| item.time_end == item.start);
            if hover || fold.is_some() {
                let line = if hover { local_stamp(item.epoch) } else { String::new() };
                if !line.is_empty() || fold.is_some() {
                    let mut r=RECT{left:if item.mine {0}else{pad+px(*dpi,5)},right:if item.mine {bubble.right-px(*dpi,5)}else{client.right},top:bottom,bottom:footer};
                    let small=draw::font(*dpi,11);
                    let old=SelectObject(dc,small);
                    SetBkMode(dc,TRANSPARENT as i32);
                    if let Some(key) = fold {
                        let left = r.left;
                        let right = pad + px(*dpi, PROCESS_WIDTH);
                        let hot = hover && mouse.x >= pad && mouse.x < right && mouse.y >= bottom;
                        SetTextColor(dc, rgb(themed(if hot { WHITE } else { SKY_FG })));
                        DrawTextW(dc, wide("查看过程").as_mut_ptr(), -1, &mut r, DT_SINGLELINE | DT_VCENTER | DT_LEFT);
                        draw::process_arrow(dc, left + px(*dpi, 48), bottom + px(*dpi, 4), *dpi, false, hot);
                        if hot {
                            HINT.set(Some((pad, bottom, right, footer, key)));
                        }
                        r.left = right + px(*dpi, 6);
                    }
                    SetTextColor(dc,rgb(themed(FAINT)));
                    DrawTextW(dc,wide(&line).as_mut_ptr(),-1,&mut r,DT_SINGLELINE|DT_VCENTER|if item.mine{DT_RIGHT}else{DT_LEFT});
                    SelectObject(dc,old);DeleteObject(small);
                }
            }
            if *avatar != Avatar::Hidden && (item.mine || i==0 || spans[i-1].mine) && a.y>=-px(*dpi,28) {
                let x = if item.mine { client.right - px(*dpi,29) } else { px(*dpi,1) };
                draw::chat_avatar(hwnd,dc,x,a.y+px(*dpi,2),*dpi,item.mine,agent,*avatar);
            }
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
            SendMessageW(hwnd, EM_SETBKGNDCOLOR, 0, rgb(draw::themed(BASE)) as _);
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
            back: rgb(draw::themed(BASE)),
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

    unsafe fn paragraphs(&self, stops: &[i32], after: i32) {
        let mut fmt = ParaFormat {
            mask: 0x10 | 0x40 | 0x80 | 0x100, // tab stops, spacing before/after, native single leading
            tab_count: stops.len() as i16,
            after,
            ..ParaFormat::default()
        };
        fmt.stops[..stops.len()].copy_from_slice(stops);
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
        HINT.set(None);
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
    pub(super) unsafe fn toggle_process(&mut self,l:LPARAM)->bool {
        stop_glide(self.hwnd);
        let pt=POINT{x:l as i16 as i32,y:(l>>16) as i16 as i32};
        if let Some((x,y,r,b,key))=HINT.get(){
            if pt.x>=x && pt.x<r && pt.y>=y && pt.y<b && self.spans.iter().any(|p|p.fold==Some(key)){
                HINT.set(None);
                if self.opened.contains(&key){self.opened.retain(|k|*k!=key)}else{self.opened.push(key)}
                self.jump_fold=Some(key);
                return true
            }
        }
        let at=if self.rich {SendMessageW(self.hwnd,WM_USER+39,0,&pt as *const _ as isize) as i32}
            else {(SendMessageW(self.hwnd,0x00d7,0,l)&65535) as i32};
        let Some(p)=self.spans.iter().find(|p|p.fold.is_some() && at>=p.start && at<p.time_end) else{return false};
        let key=p.fold.unwrap();
        self.jump_fold=Some(key);
        if self.opened.contains(&key){self.opened.retain(|k|*k!=key)}else{self.opened.push(key)}
        true
    }
    pub(super) unsafe fn hide(&mut self) {
        if self.id.is_empty() {
            return;
        }
        stop_glide(self.hwnd);
        HINT.set(None);
        LAST_HOVER.set(None);
        ShowWindow(self.hwnd, SW_HIDE);
        SetWindowTextW(self.hwnd, wide("").as_ptr());
        self.id.clear();
        self.spans.clear();
        DECOR.with(|v|*v.borrow_mut()=None);
        self.last_top = 0;
        self.text_len = 0;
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
    ) -> bool {
        if self.id!=id {self.opened.clear();self.jump_fold=None;}
        let mut h = DefaultHasher::new();
        let icons = avatar != Avatar::Hidden;
        avatar.hash(&mut h);
        self.opened.hash(&mut h);
        agent.hash(&mut h);
        draw::CUSTOM.get().hash(&mut h);
        self.source.hash(&mut h);
        for row in rows {
            fingerprint(row).hash(&mut h);
        }
        let signature = h.finish();
        let same = self.id == id && !id.is_empty();
        let bounds = (area.2, area.3, dpi);
        let recolor = self.displayed_theme != draw::theme();
        if same && !recolor && self.signature == signature && self.bounds == bounds {
            place_child(self.hwnd, area, dpi);
            return true;
        }
        stop_glide(self.hwnd);
        HINT.set(None);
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
        let (mut content, spans, marks, tabs) = project(rows, &self.opened, self.rich, self.source, area.2-if icons {80}else{48});
        if self.rich && !spans.is_empty(){content.insert(content.len()-1,13);}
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
            SendMessageW(self.hwnd, EM_SETBKGNDCOLOR, 0, rgb(draw::themed(BASE)) as _);
            // Native twips already include monitor DPI. Apply only the extra
            // zoom used by the popup, including the work-area size cap.
            let native = GetDpiForWindow(self.hwnd).max(1);
            SendMessageW(self.hwnd, EM_SETZOOM, dpi as usize, native as isize);
            self.format(SCF_ALL, WHITE, 195, false);
            self.select(0, -1);
            self.paragraphs(&[], 0);
            for tab in &tabs {
                self.select(tab.start, tab.end);
                self.paragraphs(&tab.stops, 30);
            }
            let mut gap_budget = 512;
            for p in &spans {
                let start = p.body_start();
                if p.end <= start {continue}
                self.select(p.start, p.end);
                self.set_paragraph(ParaFormat {
                    mask: 8 | 1 | 2, // alignment and indents, preserving table stops
                    indents:if p.mine {[540,if icons{660}else{195},0]}else{[if icons{660}else{195},540,0]},
                    alignment:if p.mine {2} else {1}, ..ParaFormat::default()
                });
                // Pad the outer edges once per bubble, never every hard break.
                self.select(start, start + 1);
                self.set_paragraph(ParaFormat {mask: 0x40, before: 80, ..ParaFormat::default()});
                self.select(p.end - 1, p.end);
                self.set_paragraph(ParaFormat {mask: 0x80, after: 90, ..ParaFormat::default()});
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
                        indents:[if icons{900}else{435},0,0],
                        ..ParaFormat::default()
                    };
                    SendMessageW(self.hwnd,EM_SETPARAFORMAT,0,&offset as *const _ as isize);
                }
                if p.time_end>p.start {
                    self.select(p.start,p.time_end);
                    self.format(SCF_SELECTION,FAINT,150,false);
                }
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
        }
        self.displayed_source = self.source;
        self.displayed_theme = draw::theme();
        self.text_len = (content.len() - 1) as i32;
        DECOR.with(|v|*v.borrow_mut()=Some((spans.clone(),agent.to_owned(),dpi,avatar)));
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
                    self.scroll(self.line(item.start)-self.first());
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
    SetBkColor(dc, rgb(draw::themed(BASE)));
    SetTextColor(dc, rgb(draw::themed(WHITE)));
    SendMessageW(hwnd, EM_FORMATRANGE, 1, &range as *const _ as isize);
    SendMessageW(hwnd, EM_FORMATRANGE, 0, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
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
            let host = CreateWindowExW(0, wide("STATIC").as_ptr(), null(), WS_POPUP,
                0, 0, 800, 800, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            assert!(!host.is_null());
            let mut chat = Chat::create(host);
            assert!(chat.rich);
            let font = draw::font(96, 14);
            for (dpi, avatar) in [96, 120, 144].into_iter().flat_map(|dpi| Avatar::ALL.map(|a| (dpi, a))) {
                assert!(chat.show(Area(0, 0, 436, 440), dpi, font, "layout", &rows, "Codex", avatar));
                assert_eq!(chat.spans.len(), 3);
                let point = |i| char_point(chat.hwnd, i);
                let item = &chat.spans[1];
                assert!(item.fold.is_some());
                let footer = point(item.end + 1).y;
                let gap = point(chat.spans[2].start).y - footer;
                assert!((gap - px(dpi, FOOTER_DIP)).abs() <= 1);
                let mut rect = RECT { left: px(dpi, avatar.inset()),
                    right: px(dpi, 410), top: point(item.start).y, bottom: footer };
                fit_bubble(chat.hwnd, item, dpi, &mut rect);
                assert!(rect.right > point(item.end).x && rect.right < px(dpi, 240));
                assert!(point(item.start).x >= rect.left + px(dpi, 9));
                assert!(point(item.start).x <= rect.left + px(dpi, 12));
            }
            chat.hide();
            DestroyWindow(host);
            DeleteObject(font);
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
        let (v,spans,_,_)=project(&rows,&[],true,false,420);
        let body=String::from_utf16(&v).unwrap();
        assert!(!body.contains("过程"));
        assert!(body.contains("问题") && body.contains("答案") && !body.contains("步骤"));
        assert!(spans.iter().all(|s|!s.process));
        let (v,open,_,_)=project(&rows,&[spans[1].fold.unwrap()],true,false,420);
        assert_eq!(open.iter().map(|s|s.process).collect::<Vec<_>>(),[false,true,true,false]);
        let body=String::from_utf16(&v).unwrap();
        assert!(!body.contains("收起过程") && !body.contains("条"));
        assert!(body.find("步骤甲").unwrap()<body.find("步骤乙").unwrap() && body.find("步骤乙").unwrap()<body.find("答案").unwrap());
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
        assert!(tabs.is_empty());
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
        assert!(tabs.is_empty());
        let body = String::from_utf16(&v).unwrap();
        assert!(body.contains("名称\u{2002}A|B"));
        let expected = format!("说明\u{2002}{long}\r第二行");
        assert!(body.contains(expected.as_str()));
    }
}
