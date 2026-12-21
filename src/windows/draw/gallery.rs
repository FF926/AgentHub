use super::*;
use std::{io::Read,os::windows::process::CommandExt,process::{Command,Stdio},sync::mpsc::{self,Receiver}};
pub(crate) const TIMER:usize=0x5139;
const ACTIONS:[&str;9]=["待机","右跑","左跑","挥手","跳跃","失败","等待","工作","审核"];

#[derive(Default)]
struct Browser {
    catalog:Vec<(String,String)>,
    query:String,
    page:usize,
    action:usize,
    pin:bool,
    frame:u8,
    pending:Option<Receiver<(usize,Option<Vec<u8>>)>>,
    cards:Vec<Card>,
    failed:bool,
}
#[derive(Default)]
struct Card {
    name:String,
    bytes:Vec<u8>,
    pixels:Vec<u8>,
    failed:bool,
}
thread_local! {static STATE:RefCell<Option<Browser>>=const{RefCell::new(None)};}
thread_local! {static IDLE:Cell<usize>=const{Cell::new(0)};}
pub(crate) fn idle()->usize {IDLE.get()}
pub(crate) fn set_idle(i:usize){
    IDLE.set(i.min(8));
    if let Some(p)=sheet_path(){let _=std::fs::write(p.with_extension("action"),[idle() as u8]);}
}
pub(crate) fn restore_idle(){
    if let Some(p)=sheet_path(){
        if let Some(data)=bounded_bytes(&p.with_extension("action")){if data.len()==1 {IDLE.set(data[0].min(8) as usize)}}
    }
}
pub(crate) fn active()->bool {STATE.with(|s|s.borrow().is_some())}
pub(crate) fn close(){STATE.with(|s|*s.borrow_mut()=None)}
fn fetch(path:&str)->Option<Vec<u8>>{
    #[link(name="kernel32")]
    extern "system" {fn GetSystemDirectoryW(buf:*mut u16,len:u32)->u32;}
    let mut buf=[0u16;512];
    let len=unsafe{GetSystemDirectoryW(buf.as_mut_ptr(),512)} as usize;
    if len==0 || len>=512{return None}
    let tool=std::path::PathBuf::from(String::from_utf16(&buf[..len]).ok()?).join("curl.exe");
    let mut proc=Command::new(tool).args(["-q","--fail","--silent","--max-time","20","--max-filesize","16777216","--proto","=https"])
        .arg(format!("https://agentpet.thenightwatcher.online/api/{path}"))
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x08000000).spawn().ok()?;
    let mut bytes=Vec::new();
    let result=proc.stdout.take()?.take(16777217).read_to_end(&mut bytes);
    let ok=proc.wait().ok()?.success();
    (result.is_ok() && ok && bytes.len()<=16777216 && !bytes.is_empty()).then_some(bytes)
}
fn catalog(data:&[u8])->Vec<(String,String)> {
    let Ok(v)=serde_json::from_slice::<Value>(data) else{return vec![]};
    let mut seen=std::collections::HashSet::new();
    v["pets"].as_array().into_iter().flatten().filter_map(|pet|{
        let slug=pet["slug"].as_str()?;
        if slug.len()>81 || !slug.as_bytes().first()?.is_ascii_alphanumeric() ||
           !slug.bytes().all(|c|c.is_ascii_alphanumeric() || b"._-".contains(&c)) || !seen.insert(slug) {return None}
        Some((slug.to_owned(),pet["name"].as_str().unwrap_or(slug).chars().filter(|c|!c.is_control()).take(64).collect()))
    }).collect()
}
impl Browser{
    fn matches(&self)->impl Iterator<Item=&(String,String)> {
        self.catalog.iter().filter(|(id,n)|self.query.is_empty() || id.to_lowercase().contains(&self.query) || n.to_lowercase().contains(&self.query))
    }
    fn load(&mut self){
        let entries:Vec<_>=self.matches().skip(self.page*6).take(6).cloned().collect();
        self.cards=entries.iter().map(|(_,name)|Card{name:name.clone(),..Default::default()}).collect();
        let (tx,rx)=mpsc::channel();
        self.pending=Some(rx);
        self.failed=false;
        let manifest=self.catalog.is_empty();
        std::thread::spawn(move||{
            if manifest {let _=tx.send((6,fetch("pets.json")));return}
            std::thread::sleep(std::time::Duration::from_millis(250));
            if tx.send((7,None)).is_err(){return}
            for (i,(id,_)) in entries.into_iter().enumerate(){
                if tx.send((i,fetch(&format!("sprite/{id}")))).is_err(){break}
            }
        });
    }
    fn tick(&mut self){
        self.frame=self.frame.wrapping_add(1);
        let Some((i,v))=self.pending.as_ref().and_then(|rx|rx.try_recv().ok()) else{return};
        if i==6{
            self.catalog=catalog(&v.unwrap_or_default());
            if self.catalog.is_empty(){self.failed=true}else{self.load()}
        }else if let Some(card)=self.cards.get_mut(i){
            card.bytes=v.unwrap_or_default();
            if let Some(pixels)=decode_sheet(&card.bytes){card.pixels=pixels}else{card.failed=true}
        }
    }
}
pub(crate) fn tick(){STATE.with(|s|{if let Some(b)=s.borrow_mut().as_mut(){b.tick()}})}
pub(crate) fn input(c:u32)->bool{
    STATE.with(|s|{
        let mut state=s.borrow_mut();
        let Some(b)=state.as_mut() else{return false};
        if b.catalog.is_empty(){return false}
        if c==8 {b.query.pop();}
        else if let Some(ch)=char::from_u32(c).filter(|ch|!ch.is_control() && b.query.len()<64){b.query.push(ch);b.query=b.query.to_lowercase()}
        else{return false}
        b.page=0;b.load();true
    })
}
pub(crate) fn command(i:usize)->Result<bool,()>{
    STATE.with(|s|{
        let mut state=s.borrow_mut();
        if i==0 {let mut b=Browser::default();b.load();*state=Some(b);return Ok(false)}
        if i==1 {*state=None;return Ok(false)}
        let Some(b)=state.as_mut() else{return Ok(false)};
        match i{
            2 if b.page>0=>{b.page-=1;b.load()}
            3 if b.matches().count()>(b.page+1)*6=>{b.page+=1;b.load()}
            4=>b.load(),
            6=>b.pin=!b.pin,
            5=>{b.query.clear();b.page=0;b.load()}
            10..=18=>{b.action=i-10;b.frame=1}
            20..=25=>{
                let c=b.cards.get(i-20).ok_or(())?;
                if c.pixels.is_empty(){return Err(())}
                install_sheet(&c.bytes,c.pixels.clone(),true).ok_or(())?;
                set_idle(if b.pin{b.action}else{0});
                *state=None;return Ok(true)
            }
            _=>{}
        }
        Ok(false)
    })
}
pub(crate) fn paint(f:&mut Frame){
    STATE.with(|s|{
        let state=s.borrow();
        let Some(b)=state.as_ref() else{return};
        let cmd=|i|Cmd::Preference("gallery",i);
        f.button(Area(190,56,86,30),"‹ 返回",SKY,TILE,cmd(1));
        f.text(Area(285,56,295,30),if b.query.is_empty(){"直接键入以搜索皮肤".into()}else{format!("搜索  {}",b.query)},13,FAINT);
        f.button(Area(578,56,62,30),"清空",SKY,TILE,cmd(5));
        for (i,label) in ACTIONS.iter().enumerate(){
            let a=Area(190+i as i32*50,96,48,28);
            f.button(a,*label,WHITE,if i==b.action{SELECTED}else{TILE},cmd(10+i))
        }
        for (i,c) in b.cards.iter().enumerate(){
            let x=190+(i%3) as i32*152;
            let y=134+(i/3) as i32*172;
            f.fill(Area(x,y,144,164),12,TILE);
            f.center(Area(x+4,y+96,136,26),&c.name,13,WHITE);
            if !c.pixels.is_empty(){
                if let Some(p)=tile(&c.pixels,b.action,b.frame){f.ops.push(Op::Sprite(Area(x+24,y,96,96),p))}
                f.button(Area(x+16,y+125,112,30),"应用皮肤",SKY,BASE,cmd(i+20));
            }else if c.failed{f.button(Area(x+16,y+39,112,32),"加载失败 · 重试",FAINT,BASE,cmd(4))}
            else{f.center(Area(x,y+35,144,30),"加载中…",13,FAINT)}
        }
        if b.failed {f.button(Area(270,265,292,34),"图库加载失败，点击重试",SKY,TILE,cmd(4))}
        else if b.cards.is_empty(){f.center(Area(190,255,450,40),if b.catalog.is_empty(){"正在加载图库…"}else{"没有找到相关皮肤"},14,FAINT)}
        f.button(Area(290,492,250,32),if b.pin{"✓ 闲置时使用当前动作"}else{"闲置时使用当前动作"},if b.pin{SKY}else{FAINT},TILE,cmd(6));
        let pages=b.matches().count().div_ceil(6).max(1);
        if b.page>0 {f.button(Area(190,487,86,32),"上一页",SKY,TILE,cmd(2))}
        f.center(Area(280,463,270,26),format!("AgentPet    {} / {}",b.page+1,pages),13,FAINT);
        if b.page+1<pages {f.button(Area(554,487,86,32),"下一页",SKY,TILE,cmd(3))}
    })
}
#[cfg(test)]
mod tests{
    #[test]
    fn accepts_gallery_ids_only(){
        let list=super::catalog(br#"{"pets":[{"slug":"test-1"},{"slug":"test-1"},{"slug":"../a"},{"slug":"a?b"},{"slug":"a.b","name":"Good"}]}"#);
        assert_eq!(list.len(),2);
        assert_eq!(list[1].1,"Good");
    }
}
