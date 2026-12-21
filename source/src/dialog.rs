//! Aurora's own modal notices, including ordinary file conflicts.
use crate::win::*;
use std::{cell::RefCell, collections::BTreeSet, path::{Path,PathBuf}, rc::Rc, ptr::{null, null_mut}};

const BG: u32 = 0x0e0e0e;
const SURFACE: u32 = 0x161616;
const LINE: u32 = 0x242424;
const TEXT: u32 = 0xe6e6e6;
const CYAN: u32 = 0x67e8f9;
const SEL: u32 = 0x1c3c44;
const WARN: u32 = 0xe5b76a;
const ERROR: u32 = 0xe38b8b;

#[repr(C)]
struct MonitorInfo { size: u32, monitor: Rect, work: Rect, flags: u32 }
#[link(name="user32")]
extern "system" {
    fn EnableWindow(hwnd:H, enabled:i32)->i32;
    fn IsWindowEnabled(hwnd:H)->i32;
    fn IsWindow(hwnd:H)->i32;
    fn SetActiveWindow(hwnd:H)->H;
    fn MonitorFromWindow(hwnd:H, flags:u32)->H;
    fn GetMonitorInfoW(monitor:H, info:*mut MonitorInfo)->i32;
    fn GetSystemMetrics(index:i32)->i32;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { Delete, PermanentDelete, Move, Exclusive, Error, Collision, Merge, SameCopy, SameMove, TypeMismatch, Menu, OpenWith, Picker, Properties }
impl Kind {
    fn is_list(self)->bool{matches!(self,Self::Menu|Self::OpenWith|Self::Picker)}
    fn is_transient(self)->bool{matches!(self,Self::Menu|Self::OpenWith)}
    fn is_conflict(self)->bool{matches!(self,Self::Collision|Self::Merge|Self::SameCopy|Self::SameMove|Self::TypeMismatch)}
    fn title(self)-> &'static str { match self { Self::Delete=>"Delete files", Self::PermanentDelete=>"Delete permanently", Self::Move=>"Move files", Self::Exclusive=>"Aurora Exclusive", Self::Error=>"Aurora Explorer / Error", Self::Collision=>"File already exists", Self::Merge=>"Folder already exists", Self::SameCopy=>"Copy to the same location", Self::SameMove=>"Move to the same location", Self::TypeMismatch=>"Name already in use", Self::Menu=>"Aurora Explorer", Self::OpenWith=>"Aurora Explorer / Open with", Self::Picker=>"Add music", Self::Properties=>"Aurora Explorer / Properties" } }
    fn action(self)-> &'static str { match self { Self::Delete|Self::PermanentDelete=>"Delete", Self::Move=>"Move", Self::Exclusive=>"Enable", Self::Error|Self::Properties=>"OK", Self::Collision=>"Replace", Self::Merge=>"Merge", Self::SameCopy|Self::TypeMismatch=>"Keep both", Self::SameMove=>"Skip", Self::Menu|Self::OpenWith=>"Cancel", Self::Picker=>"Add" } }
    fn button_count(self)->usize { match self { Self::Error|Self::Menu|Self::OpenWith|Self::Properties=>1, Self::Collision|Self::Merge=>4, Self::SameCopy|Self::TypeMismatch=>3, _=>2 } }
    fn control_count(self)->usize{self.button_count()+if self.is_conflict(){1}else{0}}
    fn label(self,i:usize)-> &'static str {
        if i==0{return self.action();}
        match (self,i){(Self::Collision|Self::Merge,1)=>"Keep both",(Self::Collision|Self::Merge,2)|(Self::SameCopy|Self::TypeMismatch,1)=>"Skip",_=>"Cancel"}
    }
    fn default_button(self)->usize { match self { Self::Delete|Self::PermanentDelete|Self::Error|Self::Menu=>0, _=>self.button_count()-1 } }
}
// Hard-wrap long paths as well as ordinary words. No characters are discarded.
fn wrap(s:&str, columns:usize)->Vec<String>{
    let cols=columns.max(1);
    let mut lines=Vec::new();
    for paragraph in s.split('\n') {
        let chars:Vec<char>=paragraph.trim_end_matches('\r').chars().collect();
        if chars.is_empty(){lines.push(String::new());continue;}
        let mut start=0;
        while start<chars.len(){
            let mut end=(start+cols).min(chars.len());
            if end<chars.len(){
                if let Some(i)=chars[start..end].iter().rposition(|c|c.is_whitespace()) { if i>0 {end=start+i+1;} }
            }
            lines.push(chars[start..end].iter().collect());start=end;
        }
    }
    lines
}
pub(crate) struct MenuEntry { pub id:i32, pub label:String, pub enabled:bool, pub checked:bool }
struct Picker {
    folder:Option<PathBuf>, items:Vec<(PathBuf,bool)>, selected:BTreeSet<PathBuf>, all_files:bool, error:Option<String>,
}
impl Picker {
    fn new(folder:&Path)->Self{
        let folder=if folder.is_dir(){Some(folder.to_path_buf())}else{std::env::var_os("USERPROFILE").map(PathBuf::from).filter(|p|p.is_dir())};
        let mut p=Self{folder,items:vec![],selected:BTreeSet::new(),all_files:false,error:None};p.reload();p
    }
    fn reload(&mut self){
        self.items.clear();self.error=None;
        if let Some(dir)=&self.folder{
            match std::fs::read_dir(dir){
                Ok(list)=>for e in list{match e{
                    Ok(e)=>{let p=e.path();let is_dir=e.file_type().map(|t|if t.is_symlink(){p.is_dir()}else{t.is_dir()}).unwrap_or(false);
                        if is_dir||self.all_files||aurora_explorer::is_audio(&p){self.items.push((p,is_dir));}},
                    Err(e)=>{self.error=Some(e.to_string());}
                }},
                Err(e)=>self.error=Some(e.to_string()),
            }
            self.items.sort_by_cached_key(|(p,d)|(!*d,p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().to_lowercase()));
        }else{
            let drives=unsafe{GetLogicalDrives()};for i in 0..26{if drives&(1<<i)!=0{self.items.push((PathBuf::from(format!("{}:\\",(b'A'+i as u8) as char)),true));}}
        }
    }
    fn entries(&self)->Vec<MenuEntry>{
        let entry=|id,label:String,enabled,checked|MenuEntry{id,label,enabled,checked};
        let mut e=vec![entry(10,self.folder.as_ref().map_or("This PC".into(),|p|p.display().to_string()),false,false),
            entry(1,"Parent folder".into(),self.folder.is_some(),false),entry(2,"This PC / drives".into(),self.folder.is_some(),false),
            entry(3,if self.all_files{"Show audio files only".into()}else{"Show all files".into()},self.folder.is_some(),false),
            entry(4,"Clear selected files".into(),!self.selected.is_empty(),false),entry(5,"Select all files in this folder".into(),self.items.iter().any(|(_,d)|!*d),false)];
        if let Some(error)=&self.error{e.push(entry(11,format!("Cannot read folder: {error}"),false,false));}
        for(i,(path,dir))in self.items.iter().enumerate(){
            if i>i32::MAX as usize-100{break;}
            let name=path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            e.push(entry(100+i as i32,if *dir{format!("[Folder] {name}")}else{name.into_owned()},true,self.selected.contains(path)));
        }
        e
    }
    // Return true if navigation reset the list; simple file toggles keep scroll.
    fn activate(&mut self,id:i32)->bool{
        match id{
            1=>{self.folder=self.folder.as_ref().and_then(|p|p.parent().map(Path::to_path_buf));self.reload();true},
            2=>{self.folder=None;self.reload();true},
            3=>{self.all_files=!self.all_files;self.reload();true},
            4=>{self.selected.clear();false},
            5=>{self.selected.extend(self.items.iter().filter(|(_,d)|!*d).map(|(p,_)|p.clone()));false},
            n if n>=100=>{if let Some((p,dir))=self.items.get((n-100)as usize).cloned(){if dir{self.folder=Some(p);self.reload();return true;}if !self.selected.remove(&p){self.selected.insert(p);}}false},
            _=>false,
        }
    }
}
struct Dialog {
    kind:Kind, lines:Vec<String>, report:Option<MediaReport>, copy_notice:Option<&'static str>, font:H, width:i32, height:i32,
    dpi:i32, row:i32, visible:usize, scroll:usize, focus:usize, scroll_drag:Option<i32>,
    pressed:Option<usize>, result:Option<usize>, apply_all:bool, menu:Vec<MenuEntry>, selected:Option<usize>, menu_pressed:Option<usize>, picker:Option<Rc<RefCell<Picker>>>,
}
impl Dialog {
    fn u(&self,n:i32)->i32{(n*self.dpi+48)/96}
    fn buttons(&self)->[Rect;5]{
        let margin=self.u(18);let gap=self.u(8);let count=self.kind.button_count();
        let bw=self.u(112).min((self.width-2*margin-gap*(count as i32-1)).max(count as i32)/count as i32);
        let y=self.height-self.u(49);let mut buttons=[Rect::default();5];
        for (i,r) in buttons.iter_mut().take(count).enumerate(){
            *r=Rect::new(self.width-margin-bw-(count-1-i) as i32*(bw+gap),y,bw,self.u(32));
        }
        if self.kind.is_conflict(){buttons[count]=Rect::new(margin,y-self.u(33),self.width-2*margin,self.u(26));}
        buttons
    }
    fn hit(&self,p:Point)->Option<usize>{self.buttons().iter().position(|r|r.has(p.x,p.y))}
    fn choose(&mut self,i:usize){
        if i<self.kind.button_count(){self.result=Some(i|if self.kind.is_conflict()&&self.apply_all{0x100}else{0});}
        else if self.kind.is_conflict()&&i==self.kind.button_count(){self.apply_all=!self.apply_all;}
    }
    fn scroll_by(&mut self,delta:i32){if self.kind.is_list(){self.selected=None;}self.scroll=(self.scroll as i64+delta as i64).clamp(0,(if self.kind.is_list(){self.menu.len()}else{self.lines.len()}).saturating_sub(self.visible) as i64) as usize;}
    fn scrollbar(&self)->Option<VScroll>{let total=if self.kind.is_list(){self.menu.len()}else{self.lines.len()};VScroll::new(Rect::new(0,self.u(56),self.width-self.u(12),self.visible as i32*self.row),self.dpi,self.visible,total.saturating_sub(self.visible),self.scroll)}
    fn menu_hit(&self,p:Point)->Option<usize>{
        let area=Rect::new(self.u(12),self.u(56),self.width-self.u(24),self.row*self.visible as i32);
        if !area.has(p.x,p.y){return None;}
        let i=self.scroll+((p.y-area.top)/self.row) as usize;
        self.menu.get(i).filter(|e|e.enabled).map(|_|i)
    }
    fn update_hover(&mut self,p:Point)->bool {
        let next=self.menu_hit(p);
        if self.selected==next{return false;}
        self.selected=next;true
    }
    fn outside_menu(&self,p:Point)->bool {
        self.kind.is_transient()&&!Rect::new(0,0,self.width,self.height).has(p.x,p.y)
    }
    fn menu_step(&mut self,down:bool){
        let len=self.menu.len();if len==0{return;}
        let start=self.selected.unwrap_or(if down{len-1}else{0});
        for step in 1..=len{
            let i=if down{(start+step)%len}else{(start+len-step)%len};
            if self.menu[i].enabled{self.selected=Some(i);if i<self.scroll{self.scroll=i;}else if i>=self.scroll+self.visible{self.scroll=i+1-self.visible;}break;}
        }
    }
    fn menu_choose(&mut self){
        if let Some(i)=self.selected{
            if let Some(e)=self.menu.get(i).filter(|e|e.enabled){
                if let Some(picker)=&self.picker{
                    let mut p=picker.borrow_mut();let reset=p.activate(e.id);self.menu=p.entries();
                    if reset{self.scroll=0;self.selected=None;}else{self.scroll=self.scroll.min(self.menu.len().saturating_sub(self.visible));}
                }else{self.result=Some(i+1);}
            }
        }else if self.kind==Kind::Picker{self.choose(self.focus);}
    }
    unsafe fn paint(&self,hwnd:H){
        let mut ps:Paint=std::mem::zeroed();let screen=BeginPaint(hwnd,&mut ps);if screen==0{return;}
        // Draw the complete frame off-screen, then present it in one blit.
        // Fall back to direct painting only if a GDI allocation fails.
        let mem=CreateCompatibleDC(screen);
        let bitmap=if mem!=0{CreateCompatibleBitmap(screen,self.width,self.height)}else{0};
        let previous=if bitmap!=0{SelectObject(mem,bitmap)}else{0};
        let buffered=previous!=0&&previous != -1;
        let dc=if buffered{mem}else{screen};
        let r=Rect::new(0,0,self.width,self.height);let old=if self.font!=0{SelectObject(dc,self.font)}else{0};
        SetBkMode(dc,1);fill(dc,r,BG);
        fill(dc,Rect::new(0,0,r.w(),1),CYAN);fill(dc,Rect::new(0,r.h()-1,r.w(),1),LINE);
        fill(dc,Rect::new(0,0,1,r.h()),LINE);fill(dc,Rect::new(r.w()-1,0,1,r.h()),LINE);
        let m=self.u(18);let top=self.u(15);
        let accent=if self.kind.is_list()||self.kind==Kind::Properties{CYAN}else if matches!(self.kind,Kind::Error|Kind::PermanentDelete){ERROR}else{WARN};
        let title=if let Some(p)=&self.picker{format!("Add music — {} selected",p.borrow().selected.len())}else if let Some(notice)=self.copy_notice{notice.to_string()}else{self.kind.title().to_string()};
        text(dc,&title,Rect::new(m,top,r.w()-2*m,self.u(25)),accent,0x24);
        fill(dc,Rect::new(m,self.u(46),r.w()-2*m,1),LINE);
        if self.kind.is_list(){
            for (j,e) in self.menu.iter().skip(self.scroll).take(self.visible).enumerate(){
                let i=j+self.scroll;let y=self.u(56)+j as i32*self.row;
                if e.id==0{fill(dc,Rect::new(m,y+self.row/2,r.w()-2*m,1),LINE);continue;}
                if self.selected==Some(i)&&e.enabled{fill(dc,Rect::new(self.u(12),y,r.w()-self.u(24),self.row),SEL);}
                let col=if e.enabled{TEXT}else{0x777777};
                if e.checked{text(dc,"✓",Rect::new(m,y,self.u(20),self.row),CYAN,0x24);}
                let (label,shortcut)=e.label.split_once('\t').unwrap_or((e.label.as_str(),""));
                let sw=if shortcut.is_empty(){0}else{self.u(130).min(r.w()/3)};
                text(dc,label,Rect::new(m+self.u(22),y,r.w()-2*m-self.u(30)-sw,self.row),col,0x8024);
                if sw>0{text(dc,shortcut,Rect::new(r.w()-m-sw,y,sw-self.u(8),self.row),0x9a9a9a,0x26);}
            }
        }else{
            for (i,line) in self.lines.iter().skip(self.scroll).take(self.visible).enumerate(){
                let rect=Rect::new(m,self.u(56)+i as i32*self.row,r.w()-2*m-self.u(8),self.row);
                if self.kind==Kind::Properties{
                    if let Some((label,value))=line.split_once(": "){
                        let lw=self.u(142).min(rect.w()/2);
                        text(dc,label,Rect::new(rect.left,rect.top,lw,rect.h()),0x9a9a9a,0x24);
                        text(dc,value,Rect::new(rect.left+lw,rect.top,rect.w()-lw,rect.h()),TEXT,0x24);
                    }else{text(dc,line,rect,TEXT,0x24);}
                }else{text(dc,line,rect,TEXT,0x20);}
            }
        }
        if let Some(bar)=self.scrollbar(){bar.draw(dc);}
        for(i,b)in self.buttons().into_iter().enumerate(){
            if b.w()==0{continue;}
            if self.kind.is_conflict()&&i==self.kind.button_count(){
                if self.focus==i{fill(dc,b,SEL);}
                let square=Rect::new(b.left+self.u(3),b.top+self.u(4),self.u(18),self.u(18));
                fill(dc,square,if self.apply_all{CYAN}else{LINE});
                if self.apply_all{text(dc,"✓",square,BG,0x25);}
                else{fill(dc,Rect::new(square.left+1,square.top+1,square.w()-2,square.h()-2),BG);}
                text(dc,"Apply to all conflicts of this type",Rect::new(b.left+self.u(28),b.top,b.w()-self.u(28),b.h()),TEXT,0x24);
                continue;
            }
            fill(dc,b,if self.focus==i{SEL}else{SURFACE});
            fill(dc,Rect::new(b.left,b.bottom-1,b.w(),1),if self.focus==i{CYAN}else{LINE});
            text(dc,self.kind.label(i),b,if i==0&&matches!(self.kind,Kind::Delete|Kind::PermanentDelete){ERROR}else{TEXT},0x25);
        }
        if old!=0&&old != -1{SelectObject(dc,old);}
        if buffered{
            BitBlt(screen,0,0,self.width,self.height,mem,0,0,0x00cc0020);
            SelectObject(mem,previous);
        }
        if bitmap!=0{DeleteObject(bitmap);}
        if mem!=0{DeleteDC(mem);}
        EndPaint(hwnd,&ps);
    }
}
thread_local!{static DIALOG:RefCell<Option<Dialog>>=const{RefCell::new(None)};}
unsafe extern "system" fn dialog_proc(hwnd:H,msg:u32,w:W,l:L)->L{
    if msg==0x14{return 1;}
    if msg==0x87{return 4;} // DLGC_WANTALLKEYS
    let handled=DIALOG.with(|cell|{
        let Ok(mut state)=cell.try_borrow_mut()else{return false;};let Some(d)=state.as_mut()else{return false;};
        match msg{
            0xf=>d.paint(hwnd),
            0x6 if d.kind.is_transient()&&w&0xffff==0=>d.result=Some(usize::MAX), // WM_ACTIVATE: inactive
            0x1c if d.kind.is_transient()&&w==0=>d.result=Some(usize::MAX), // WM_ACTIVATEAPP
            0x215|0x1f|0x8 if d.kind.is_transient()=>d.result=Some(usize::MAX), // capture lost, cancel mode, focus lost
            0x10|2=>d.result=Some(usize::MAX), // Close, including Alt+F4, never confirms.
            0x100=>match w {
                0x43|0x57|0x50 if d.kind==Kind::Properties&&key(0x11)=>{
                    let content=d.report.as_ref().and_then(|r|match w{0x43=>Some(r.text.as_str()),0x57 if key(0x10)=>r.workflow.as_deref(),0x50 if key(0x10)=>r.prompt.as_deref(),_=>None});
                    d.copy_notice=Some(match content{Some(s) if copy_text(hwnd,s)=>"Copied to clipboard",Some(_)=>"Clipboard unavailable",None=>"Metadata not available"});
                },
                27=>d.result=Some(usize::MAX),
                13|32=>{if l & (1isize<<30)==0{if d.kind.is_list(){d.menu_choose();}else{d.choose(d.focus);}}},
                9|37|39=>{if d.kind==Kind::Picker{d.selected=None;}let count=d.kind.control_count();let backwards=w==37||(w==9&&key(0x10));d.focus=(d.focus+if backwards{count-1}else{1})%count;},
                38=>if d.kind.is_list(){d.menu_step(false)}else{d.scroll_by(-1)},40=>if d.kind.is_list(){d.menu_step(true)}else{d.scroll_by(1)},33=>d.scroll_by(-(d.visible as i32)),34=>d.scroll_by(d.visible as i32),
                _=>return false,
            },
            0x200 if d.scroll_drag.is_some()=>{if w&1!=0{if let (Some(bar),Some(offset))=(d.scrollbar(),d.scroll_drag){d.scroll=bar.position(point(l).y,offset);d.selected=None;}}},
            0x200 if d.kind.is_list()=>{if !d.update_hover(point(l)){return true;}},
            // Capture routes outside mouse clicks to the menu in client coordinates.
            // Only transient menus dismiss on an outside click; confirmations remain modal.
            0x202 if d.scroll_drag.is_some()=>{if let (Some(bar),Some(offset))=(d.scrollbar(),d.scroll_drag.take()){d.scroll=bar.position(point(l).y,offset);}if !d.kind.is_transient()&&GetCapture()==hwnd{ReleaseCapture();}},
            0x201|0x202|0x204|0x205|0x207|0x208|0x20b|0x20c if d.outside_menu(point(l))=>d.result=Some(usize::MAX),
            0x201=>{if let Some((bar,offset))=d.scrollbar().and_then(|b|b.grab(point(l)).map(|o|(b,o))){d.scroll_drag=Some(offset);d.pressed=None;d.menu_pressed=None;d.selected=None;if !bar.thumb.has(point(l).x,point(l).y){d.scroll=bar.position(point(l).y,offset);}if !d.kind.is_transient(){SetCapture(hwnd);}InvalidateRect(hwnd,null(),0);return true;}d.pressed=d.hit(point(l));if let Some(i)=d.pressed{d.focus=i;}if d.kind.is_list(){d.menu_pressed=d.menu_hit(point(l));d.selected=d.menu_pressed;}},
            0x202=>{let pressed=d.pressed.take();if pressed.is_some()&&pressed==d.hit(point(l)){d.choose(pressed.unwrap());}let item=d.menu_pressed.take();if d.kind.is_list()&&item.is_some()&&item==d.menu_hit(point(l)){d.selected=item;d.menu_choose();}},
            0x215|0x1f|0x8=>{d.scroll_drag=None;d.pressed=None;d.menu_pressed=None;},
            0x20a=>{let delta=((w>>16) as u16 as i16) as i32;d.scroll_by(if delta>0{-3}else if delta<0{3}else{0});},
            _=>return false,
        }
        if msg!=0xf&&msg!=2&&d.result.is_none(){InvalidateRect(hwnd,null(),0);}true
    });
    if handled{0}else{DefWindowProcW(hwnd,msg,w,l)}
}
unsafe fn work_area(owner:H)->Rect{
    let mut mi=MonitorInfo{size:std::mem::size_of::<MonitorInfo>() as u32,monitor:Rect::default(),work:Rect::default(),flags:0};
    if GetMonitorInfoW(MonitorFromWindow(owner,2),&mut mi)!=0&&mi.work.w()>0&&mi.work.h()>0{mi.work}else{Rect::new(0,0,GetSystemMetrics(0),GetSystemMetrics(1))}
}

// Properties is read-only. All filesystem IO (including directory enumeration)
// runs on a worker. No following junctions or symlinks during size calculation.
use std::sync::{Arc, atomic::{AtomicBool,Ordering}, mpsc};
use std::os::windows::{fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle};
#[repr(C)]
struct StandardInfo{allocation:i64,end:i64,links:u32,delete_pending:u8,directory:u8}
#[link(name="kernel32")]
extern "system"{fn GetFileInformationByHandleEx(file:H,class:u32,info:*mut std::ffi::c_void,size:u32)->i32;}
#[link(name="user32")]
extern "system"{fn SetTimer(hwnd:H,id:usize,ms:u32,callback:usize)->usize;fn KillTimer(hwnd:H,id:usize)->i32;}
fn allocation_size(path:&Path)->Option<u64>{
    let file=std::fs::OpenOptions::new().access_mode(0x80).share_mode(7).open(path).ok()?;
    let mut info:StandardInfo=unsafe{std::mem::zeroed()};
    let ok=unsafe{GetFileInformationByHandleEx(file.as_raw_handle() as H,1,(&mut info as *mut StandardInfo).cast(),std::mem::size_of::<StandardInfo>() as u32)};
    if ok==0||info.allocation<0{None}else{Some(info.allocation as u64)}
}
fn prop_size(n:u64)->String{format!("{} ({} bytes)",aurora_explorer::human_size(n),n)}
#[derive(Default)]
struct PropTotals{files:u64,folders:u64,bytes:u64,errors:u64,links:u64}
fn property_totals(paths:&[PathBuf],stop:&AtomicBool)->PropTotals{
    let mut totals=PropTotals::default();
    // A stack of directory iterators avoids collecting every file into RAM.
    let mut pending=paths.iter().cloned();let mut stack:Vec<std::fs::ReadDir>=Vec::new();
    loop{
        if stop.load(Ordering::Relaxed){break;}
        let next=if let Some(dir)=stack.last_mut(){match dir.next(){Some(Ok(e))=>Some(e.path()),Some(Err(_))=>{totals.errors+=1;continue;},None=>{stack.pop();continue;}}}else{pending.next()};
        let Some(path)=next else{break;};
        match std::fs::symlink_metadata(&path){
            Ok(m) if m.file_attributes()&0x400!=0=>{totals.links+=1;},
            Ok(m) if m.is_dir()=>{totals.folders+=1;match std::fs::read_dir(&path){Ok(d)=>stack.push(d),Err(_)=>totals.errors+=1,}},
            Ok(m) if m.is_file()=>{totals.files+=1;totals.bytes=totals.bytes.saturating_add(m.len());},
            Ok(_)=>totals.errors+=1,Err(_)=>totals.errors+=1,
        }
    }totals
}
fn clean_property(s:&str)->String{s.chars().map(|c|if c.is_control(){' '}else{c}).collect()}
fn attributes(mask:u32)->String{
    let mut names=Vec::new();for (bit,name) in [(1,"Read-only"),(2,"Hidden"),(4,"System"),(0x20,"Archive"),(0x200,"Sparse"),(0x400,"Reparse point"),(0x800,"Compressed"),(0x4000,"Encrypted")]{if mask&bit!=0{names.push(name);}}
    if names.is_empty(){"None".into()}else{names.join(", ")}
}
fn properties_text(paths:&[PathBuf],stop:&AtomicBool)->String{
    let Some(path)=paths.first()else{return "No selection".into();};
    if paths.len()>1{
        let t=property_totals(paths,stop);
        return format!("Selection: {} items\n\nFiles: {}\nFolders: {}\nTotal size: {}\nLinks skipped: {}\nUnreadable items: {}\n\nTotals include readable contents. Junctions and symlinks are not followed.",paths.len(),t.files,t.folders,prop_size(t.bytes),t.links,t.errors);
    }
    let name=clean_property(&path.file_name().unwrap_or(path.as_os_str()).to_string_lossy());
    let location=clean_property(&path.parent().unwrap_or(path).display().to_string());
    let m=match std::fs::symlink_metadata(path){Ok(m)=>m,Err(e)=>return format!("Name: {name}\nLocation: {location}\n\nCannot read properties: {e}")};
    let mask=m.file_attributes();let link=mask&0x400!=0;
    let kind=if link{"Reparse point".to_string()}else if m.is_dir(){"Folder".to_string()}else{path.extension().map(|v|format!("{} file (.{})",v.to_string_lossy().to_uppercase(),v.to_string_lossy())).unwrap_or("File".into())};
    let mut s=format!("Name: {name}\nType: {kind}\nLocation: {location}\n");
    if m.is_dir()&&!link{
        let t=property_totals(paths,stop);
        s.push_str(&format!("Size: {}\nContains: {} files, {} folders\nLinks skipped: {}\nUnreadable items: {}\n",prop_size(t.bytes),t.files,t.folders.saturating_sub(1),t.links,t.errors));
    }else if !link{
        s.push_str(&format!("Size: {}\nSize on disk: {}\n",prop_size(m.len()),allocation_size(path).map(prop_size).unwrap_or("Unavailable".into())));
        if aurora_explorer::is_image(path)&&!stop.load(Ordering::Relaxed){if let Some((w,h))=unsafe{image_dimensions(path)}{s.push_str(&format!("Dimensions: {w} x {h} px\n"));}}
    }else{s.push_str("Size: Not followed (link)\n");}
    s.push_str(&format!("\nCreated: {}\nModified: {}\nAccessed: {}\n\nAttributes: {}",unsafe{date(m.created().ok())},unsafe{date(m.modified().ok())},unsafe{date(m.accessed().ok())},attributes(mask)));
    s
}
// Read-only media metadata. No decoding or network access is requested.
const MEDIA_TEXT_LIMIT: usize = 8 * 1024 * 1024;
#[derive(Default)]
struct MediaReport { text: String, workflow: Option<String>, prompt: Option<String> }
fn metadata_value(s: &str) -> String {
    clean_property(&s.chars().take(512).collect::<String>())
}
fn metadata_line(out: &mut String, name: &str, value: &str) {
    if !value.is_empty() && !matches!(value, "N/A" | "unknown" | "und" | "0/0") {
        out.push_str(&format!("\n{name}: {}", metadata_value(value)));
    }
}
fn locate_media_tool(env: &str, name: &str) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(env).map(PathBuf::from).filter(|p| p.is_absolute() && p.is_file()) { return Some(p); }
    std::env::var_os("PATH").into_iter().flat_map(|v| std::env::split_paths(&v).collect::<Vec<_>>())
        .filter(|p| p.is_absolute()).map(|p| p.join(name)).find(|p| p.is_file())
}
fn media_probe(path: &Path, stop: &AtomicBool) -> Result<String, &'static str> {
    use std::{io::Read, os::windows::process::CommandExt, process::{Command, Stdio}, time::{Duration, Instant}};
    let exe = locate_media_tool("AURORA_FFPROBE", "ffprobe.exe").or_else(|| {
        locate_media_tool("AURORA_FFMPEG", "ffmpeg.exe").and_then(|p| p.parent().map(|d| d.join("ffprobe.exe"))).filter(|p| p.is_file())
    }).ok_or("FFprobe not found (PATH or AURORA_FFPROBE)")?;
    if stop.load(Ordering::Relaxed) { return Err("Cancelled"); }
    let mut child = Command::new(exe).creation_flags(0x08000000).stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped())
        .args(["-v", "error", "-protocol_whitelist", "file,pipe", "-probesize", "5000000", "-analyzeduration", "3000000", "-show_entries",
            "stream=index,codec_name,codec_type,width,height,avg_frame_rate,r_frame_rate,pix_fmt,color_range,color_space,color_transfer,color_primaries,bit_rate,sample_rate,channels,channel_layout,duration:format=format_name,duration,bit_rate:format_tags=creation_time,title,encoder:stream_tags=rotate,language",
            "-of", "flat", "-i"]).arg(path).spawn().map_err(|_| "Cannot start FFprobe")?;
    let Some(stdout) = child.stdout.take() else { let _ = child.kill(); let _ = child.wait(); return Err("No FFprobe output"); };
    // Drain stdout concurrently to avoid a full-pipe deadlock; bound the output.
    let reader = match std::thread::Builder::new().name("aurora-probe-output".into()).spawn(move || {
        let mut data = Vec::new(); stdout.take(262_145).read_to_end(&mut data).map(|_| data)
    }) { Ok(r) => r, Err(_) => { let _ = child.kill(); let _ = child.wait(); return Err("Cannot start output reader"); } };
    let start = Instant::now();
    let ok = loop {
        if stop.load(Ordering::Relaxed) || start.elapsed() >= Duration::from_secs(6) { let _ = child.kill(); let _ = child.wait(); break false; }
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => { let _ = child.kill(); let _ = child.wait(); break false; }
        }
    };
    let data = reader.join().map_err(|_| "FFprobe output reader stopped")?.map_err(|_| "Cannot read FFprobe output")?;
    if !ok { return Err("FFprobe failed, timed out or cancelled"); }
    if data.len() > 262_144 { return Err("FFprobe output exceeded limit"); }
    Ok(String::from_utf8_lossy(&data).into_owned())
}
fn flat_value(s: &str) -> String {
    let s = s.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(s);
    let mut out = String::new(); let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' { match chars.next() { Some('n' | 'r' | 't') => out.push(' '), Some(c) => out.push(c), None => out.push('\\') } }
        else { out.push(c); }
    }
    out
}
fn media_fps(v: &str) -> Option<String> {
    let (a,b) = v.split_once('/')?;
    let (a,b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
    let fps = a / b;
    (fps.is_finite() && fps > 0.0).then(|| format!("{fps:.3} ({v})"))
}
fn format_probe(data: &str) -> String {
    use std::collections::BTreeMap;
    let mut fmt = BTreeMap::<String,String>::new();
    let mut streams = BTreeMap::<usize,BTreeMap<String,String>>::new();
    for line in data.lines() {
        let Some((k,v)) = line.split_once('=') else { continue; };
        if let Some(k) = k.strip_prefix("format.") { fmt.insert(k.into(), flat_value(v)); }
        else if let Some((n,k)) = k.strip_prefix("streams.stream.").and_then(|s| s.split_once('.')) {
            if let Ok(n) = n.parse::<usize>() { if n < 64 { streams.entry(n).or_default().insert(k.into(), flat_value(v)); } }
        }
    }
    let mut out = String::from("\n\n--- Media ---");
    let get = |key: &str| fmt.get(key).map(String::as_str).unwrap_or("");
    metadata_line(&mut out,"Container",get("format_name"));
    if let Ok(d) = get("duration").parse::<f64>() { if d.is_finite() && d >= 0.0 { metadata_line(&mut out,"Duration",&format!("{d:.3} s")); } }
    if let Ok(b) = get("bit_rate").parse::<u64>() { metadata_line(&mut out,"Total bitrate",&format!("{:.1} kb/s",b as f64/1000.0)); }
    for (k,label) in [("tags.creation_time","Media created"),("tags.title","Title"),("tags.encoder","Encoder")] { metadata_line(&mut out,label,get(k)); }
    for (n,stream) in streams {
        let get = |key: &str| stream.get(key).map(String::as_str).unwrap_or("");
        let kind = get("codec_type");
        out.push_str(&format!("\n\n--- Stream {n}: {} ---",metadata_value(kind)));
        metadata_line(&mut out,"Codec",get("codec_name"));
        if kind == "video" {
            if !get("width").is_empty() && !get("height").is_empty() { metadata_line(&mut out,"Resolution",&format!("{} x {} px",get("width"),get("height"))); }
            if let Some(fps) = media_fps(get("avg_frame_rate")) { metadata_line(&mut out,"Average FPS",&fps); }
            if let Some(fps) = media_fps(get("r_frame_rate")) { metadata_line(&mut out,"Nominal FPS",&fps); }
            for (k,label) in [("pix_fmt","Pixel format"),("color_range","Color range"),("color_space","Color matrix"),("color_transfer","Transfer"),("color_primaries","Primaries"),("tags.rotate","Rotation")] { metadata_line(&mut out,label,get(k)); }
        } else if kind == "audio" {
            if !get("sample_rate").is_empty() { metadata_line(&mut out,"Sample rate",&format!("{} Hz",get("sample_rate"))); }
            metadata_line(&mut out,"Channels",get("channels")); metadata_line(&mut out,"Channel layout",get("channel_layout"));
        }
        if let Ok(b) = get("bit_rate").parse::<u64>() { metadata_line(&mut out,"Stream bitrate",&format!("{:.1} kb/s",b as f64/1000.0)); }
        metadata_line(&mut out,"Language",get("tags.language"));
    }
    out
}
// TIFF IFD parser: only selected scalar/rational/ASCII fields, no recursive IFD chain.
struct Exif<'a> { data: &'a [u8], little: bool }
impl<'a> Exif<'a> {
    fn u16(&self,p:usize)->Option<u16>{let a: [u8;2]=self.data.get(p..p.checked_add(2)?)?.try_into().ok()?;Some(if self.little{u16::from_le_bytes(a)}else{u16::from_be_bytes(a)})}
    fn u32(&self,p:usize)->Option<u32>{let a: [u8;4]=self.data.get(p..p.checked_add(4)?)?.try_into().ok()?;Some(if self.little{u32::from_le_bytes(a)}else{u32::from_be_bytes(a)})}
    fn value(&self,p:usize,typ:u16,count:usize)->Option<usize>{let size=match typ{2=>1,3=>2,4=>4,5=>8,_=>return None};let n=count.checked_mul(size)?;if n==0||n>4096{return None;}let v=if n<=4{p.checked_add(8)?}else{self.u32(p.checked_add(8)?)? as usize};self.data.get(v..v.checked_add(n)?)?;Some(v)}
    fn field(&self,p:usize,typ:u16,count:usize)->Option<String>{let v=self.value(p,typ,count)?;match typ{2=>Some(String::from_utf8_lossy(self.data.get(v..v.checked_add(count)?)?).trim_matches('\0').trim().to_string()),3=>Some(self.u16(v)?.to_string()),4=>Some(self.u32(v)?.to_string()),5=>{let a=self.u32(v)?;let b=self.u32(v.checked_add(4)?)?;if b==0{None}else{Some(format!("{:.4} ({a}/{b})",a as f64/b as f64))}},_=>None}}
    fn ifd(&self,offset:usize,sub:bool,out:&mut String)->Option<usize>{
        let mut next=None;let count=(self.u16(offset)? as usize).min(256);
        for i in 0..count{let p=offset.checked_add(2+i*12)?;let Some(tag)=self.u16(p)else{break;};let Some(typ)=self.u16(p+2)else{break;};let Some(n)=self.u32(p+4)else{break;};
            if tag==0x8769&&!sub&&typ==4&&n==1{next=self.u32(p+8).map(|v|v as usize);continue;}
            let label=match (sub,tag){(false,0x010f)=>"Camera make",(false,0x0110)=>"Camera model",(false,0x0112)=>"EXIF orientation",(false,0x0131)=>"Software",(false,0x0132)=>"EXIF modified",(true,0x9003)=>"Date taken",(true,0x829a)=>"Exposure (s)",(true,0x829d)=>"F-number",(true,0x8827)=>"ISO",(true,0x920a)=>"Focal length (mm)",(true,0xa434)=>"Lens",_=>continue};
            if let Some(v)=self.field(p,typ,n as usize){metadata_line(out,label,&v);}
        }next
    }
}
fn exif_text(data:&[u8])->String{
    let data=data.strip_prefix(b"Exif\0\0").unwrap_or(data);
    let little=match data.get(..2){Some(b"II")=>true,Some(b"MM")=>false,_=>return String::new()};
    let e=Exif{data,little};if e.u16(2)!=Some(42){return String::new();}let Some(offset)=e.u32(4)else{return String::new();};
    let mut out=String::new();if let Some(next)=e.ifd(offset as usize,false,&mut out){let _=e.ifd(next,true,&mut out);}
    if !out.is_empty(){out.insert_str(0,"\n\n--- EXIF ---");}out
}
fn jpeg_exif(path:&Path,stop:&AtomicBool)->String{
    use std::io::{Read,Seek,SeekFrom};
    let Ok(mut f)=std::fs::File::open(path)else{return String::new();};let mut marker=[0u8;2];
    if f.read_exact(&mut marker).is_err()||marker!=[0xff,0xd8]{return String::new();}
    for _ in 0..256{if stop.load(Ordering::Relaxed)||f.read_exact(&mut marker).is_err()||marker[0]!=0xff{break;}
        let mut code=marker[1];while code==0xff{let mut b=[0];if f.read_exact(&mut b).is_err(){return String::new();}code=b[0];}
        if matches!(code,0xda|0xd9|0x00){break;}if matches!(code,0x01|0xd0..=0xd7){continue;}
        let mut len=[0;2];if f.read_exact(&mut len).is_err(){break;}let n=u16::from_be_bytes(len) as usize;if n<2{break;}
        if code==0xe1{let mut b=vec![0;n-2];if f.read_exact(&mut b).is_err(){break;}if b.starts_with(b"Exif\0\0"){return exif_text(&b);}}
        else if f.seek(SeekFrom::Current((n-2) as i64)).is_err(){break;}
    }String::new()
}
fn png_text<'a>(kind:&[u8;4],data:&'a[u8])->Option<(&'a str,&'a str)>{
    let i=data.iter().position(|&b|b==0)?;let key=std::str::from_utf8(&data[..i]).ok()?;let mut text=&data[i+1..];
    if kind==b"iTXt"{if !text.starts_with(&[0,0]){return None;}text=&text[2..];for _ in 0..2{let n=text.iter().position(|&b|b==0)?;text=&text[n+1..];}}
    else if kind!=b"tEXt"{return None;}
    let value=std::str::from_utf8(text).ok()?;if value.contains('\0'){return None;}Some((key,value))
}
fn png_media(path:&Path,stop:&AtomicBool,report:&mut MediaReport){
    use std::io::{Read,Seek,SeekFrom};
    let Ok(mut f)=std::fs::File::open(path)else{return;};let Ok(m)=f.metadata()else{return;};let mut sig=[0;8];
    if f.read_exact(&mut sig).is_err()||sig!=*b"\x89PNG\r\n\x1a\n"{return;}
    let mut skipped=false;let mut exif_seen=false;let mut remaining=2*MEDIA_TEXT_LIMIT;
    for _ in 0..16384{if stop.load(Ordering::Relaxed){return;}let mut h=[0;8];if f.read_exact(&mut h).is_err(){break;}
        let n=u32::from_be_bytes([h[0],h[1],h[2],h[3]]) as usize;let kind=[h[4],h[5],h[6],h[7]];
        let Ok(pos)=f.stream_position()else{break;};let Some(end)=pos.checked_add(n as u64+4)else{break;};if end>m.len(){break;}
        if &kind==b"IEND"{break;}
        if &kind==b"zTXt"{skipped=true;}
        if matches!(&kind,b"tEXt"|b"iTXt"|b"eXIf"){
            if n>MEDIA_TEXT_LIMIT||n>remaining{skipped=true;}else{
                remaining-=n;let mut data=vec![0;n];if f.read_exact(&mut data).is_err(){break;}
                if &kind==b"eXIf"&&!exif_seen{report.text.push_str(&exif_text(&data));exif_seen=true;}
                else if let Some((key,value))=png_text(&kind,&data){match key{"workflow" if report.workflow.is_none()=>report.workflow=Some(value.to_owned()),"prompt" if report.prompt.is_none()=>report.prompt=Some(value.to_owned()),_=>{}}}
                else if &kind==b"iTXt"{skipped=true;}
            }
        }
        if f.seek(SeekFrom::Start(end)).is_err(){break;}
    }
    if report.workflow.is_some()||report.prompt.is_some(){report.text.push_str("\n\n--- ComfyUI PNG ---");}
    if let Some(v)=&report.workflow{metadata_line(&mut report.text,"Workflow",&format!("{} bytes - Ctrl+Shift+W to copy JSON",v.len()));}
    if let Some(v)=&report.prompt{metadata_line(&mut report.text,"API prompt",&format!("{} bytes - Ctrl+Shift+P to copy JSON",v.len()));}
    if skipped{report.text.push_str("\nPNG note: compressed, unsupported or oversized metadata skipped.");}
}
fn media_report(paths:&[PathBuf],stop:&AtomicBool)->MediaReport{
    let mut report=MediaReport{text:properties_text(paths,stop),..MediaReport::default()};
    if paths.len()!=1||stop.load(Ordering::Relaxed){return report;}
    let path=&paths[0];let Ok(m)=std::fs::symlink_metadata(path)else{return report;};if !m.is_file()||m.file_attributes()&0x400!=0{return report;}
    let ext=path.extension().map(|s|s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str(){"png"=>png_media(path,stop,&mut report),"jpg"|"jpeg"=>report.text.push_str(&jpeg_exif(path,stop)),_=>{}}
    if aurora_explorer::is_video(path)||aurora_explorer::is_audio(path){match media_probe(path,stop){Ok(data)=>report.text.push_str(&format_probe(&data)),Err(e)=>metadata_line(&mut report.text,"Media probe",e)}}
    report
}
#[cfg(test)]
mod media_tests{
    use super::*;
    #[test]fn probe_report(){let v=format_probe("streams.stream.0.codec_type=\"video\"\nstreams.stream.0.codec_name=\"h264\"\nstreams.stream.0.width=1920\nstreams.stream.0.height=1080\nstreams.stream.0.avg_frame_rate=\"30000/1001\"\nformat.duration=\"12.5\"\nformat.bit_rate=\"1000000\"\n");assert!(v.contains("29.970")&&v.contains("1920 x 1080")&&v.contains("1000.0 kb/s"));assert!(media_fps("0/0").is_none());}
    #[test]fn png_metadata_text(){assert_eq!(png_text(b"tEXt",b"workflow\0{\"x\":1}"),Some(("workflow","{\"x\":1}")));assert_eq!(png_text(b"iTXt",b"prompt\0\0\0\0\0{}"),Some(("prompt","{}")));assert!(png_text(b"iTXt",b"prompt\0\x01\0\0\0{}" ).is_none());}
    #[test]fn exif_orientation(){let b=b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";assert!(exif_text(b).contains("EXIF orientation: 6"));for i in 0..b.len(){let _=exif_text(&b[..i]);}}
}

fn properties_lines(message:&str,columns:usize,value_columns:usize)->Vec<String>{
    let mut lines=Vec::new();for line in message.split('\n'){
        if let Some((label,value))=line.split_once(": "){
            let parts=wrap(value,value_columns);for(i,part)in parts.into_iter().enumerate(){lines.push(format!("{}: {}",if i==0{label}else{""},part));}
        }else{lines.extend(wrap(line,columns));}
    }lines
}
pub(crate) unsafe fn show_properties(owner:H,paths:Vec<PathBuf>){
    if !paths.is_empty(){let _=show_impl(owner,Kind::Properties,"Reading properties…",vec![],None,None,Some(paths));}
}

unsafe fn show(owner:H,kind:Kind,message:&str)->Option<usize>{show_impl(owner,kind,message,vec![],None,None,None)}
unsafe fn show_impl(owner:H,kind:Kind,message:&str,menu:Vec<MenuEntry>,anchor:Option<Point>,picker:Option<Rc<RefCell<Picker>>>,properties:Option<Vec<PathBuf>>)->Option<usize>{
    if DIALOG.with(|s|s.borrow().is_some()){return None;}
    let inst=GetModuleHandleW(null());let class=wide("AuroraExplorerModalDialog");
    let wc=WndClass{style:0,proc:Some(dialog_proc),cls_extra:0,wnd_extra:0,instance:inst,icon:0,cursor:LoadCursorW(0,32512usize as *const u16),background:0,menu:null(),name:class.as_ptr()};
    // Registration is process-wide. Re-registering an existing class is harmless.
    RegisterClassW(&wc);
    let dpi=if owner!=0{GetDpiForWindow(owner).max(96) as i32}else{96};let u=|n:i32|(n*dpi+48)/96;
    let work=work_area(owner);let width=u(if kind==Kind::Menu{420}else if kind==Kind::Properties{680}else{540}).min(work.w()-u(24));
    if width<u(300)||work.h()<u(180){return None;}
    let font=choose_font(dpi);let (cell,row)=cell_size(owner,font);let row=row.max(u(if kind.is_list(){26}else{19}));
    // Reserve padding for wide glyphs and a scroll indicator.
    let lines=wrap(message,((width-u(50))/cell.max(1)).max(1) as usize);
    let extra=if kind.is_conflict(){33}else{0};
    if work.h()<u(145+extra)+row{if font!=0{DeleteObject(font);}return None;}
    let max_rows=((work.h()-u(145+extra))/row).clamp(1,18) as usize;
    let visible=(if kind==Kind::Picker||kind==Kind::Properties{max_rows.min(18)}else if kind.is_transient(){menu.len()}else{lines.len()}).max(1).min(max_rows);
    let height=u(116+extra)+row*visible as i32;
    let mut bounds=work;if owner!=0{let mut r=Rect::default();if GetWindowRect(owner,&mut r)!=0{bounds=r;}}
    let x=anchor.map_or(bounds.left+(bounds.w()-width)/2,|p|p.x).clamp(work.left,work.right-width);
    let y=anchor.map_or(bounds.top+(bounds.h()-height)/2,|p|p.y).clamp(work.top,work.bottom-height);
    DIALOG.with(|s|*s.borrow_mut()=Some(Dialog{kind,lines,report:None,copy_notice:None,font,width,height,dpi,row,visible,scroll:0,scroll_drag:None,focus:kind.default_button(),pressed:None,result:None,apply_all:false,menu,selected:None,menu_pressed:None,picker}));
    // Owned tool popup: no system caption, taskbar button, or extra process.
    let hwnd=CreateWindowExW(0x80,class.as_ptr(),wide(kind.title()).as_ptr(),0x80000000,x,y,width,height,owner,0,inst,null_mut());
    if hwnd==0{DIALOG.with(|s|{s.borrow_mut().take();});if font!=0{DeleteObject(font);}return None;}
    let before=GetFocus();let enabled=owner!=0&&IsWindowEnabled(owner)!=0;
    if enabled{EnableWindow(owner,0);}
    ShowWindow(hwnd,5);SetActiveWindow(hwnd);SetFocus(hwnd);UpdateWindow(hwnd);
    // A menu is transient even though its owner is disabled for the nested loop.
    // Capture lets clicks on that disabled owner dismiss the menu reliably.
    if kind.is_transient(){
        SetCapture(hwnd);
        if GetCapture()!=hwnd{
            DIALOG.with(|s|{if let Some(d)=s.borrow_mut().as_mut(){d.result=Some(usize::MAX);}});
        }
    }
    let stop=Arc::new(AtomicBool::new(false));
    let (rx,mut timer)=if let Some(paths)=properties{
        let (tx,rx)=mpsc::channel();let stop_worker=Arc::clone(&stop);
        let timer=SetTimer(hwnd,1,100,0);
        if timer!=0{
            let worker=std::thread::Builder::new().name("aurora-properties".into()).spawn(move||{let _=tx.send(media_report(&paths,&stop_worker));});
            if worker.is_err(){/* Disconnected receiver reports the error. */}
            (Some(rx),timer)
        }else{DIALOG.with(|s|{if let Some(d)=s.borrow_mut().as_mut(){d.lines=vec!["Cannot start properties timer.".into()];}});InvalidateRect(hwnd,null(),0);(None,0)}
    }else{(None,0)};
    let mut m:Msg=std::mem::zeroed();let mut quit=None;let mut deferred=Vec::new();
    let result=loop{
        if let Some(result)=DIALOG.with(|s|s.borrow().as_ref().and_then(|d|d.result)){break Some(result);}
        if IsWindow(hwnd)==0{break Some(usize::MAX);}
        let status=GetMessageW(&mut m,0,0,0);
        if status==0{quit=Some(m.wparam as i32);break Some(usize::MAX);}if status<0{break Some(usize::MAX);}
        if timer!=0&&m.hwnd==hwnd&&m.message==0x113&&m.wparam==timer{
            if let Some(rx)=&rx{
                let result=match rx.try_recv(){Ok(s)=>Some(s),Err(mpsc::TryRecvError::Disconnected)=>Some(MediaReport{text:"Cannot read properties: worker stopped.".into(),..MediaReport::default()}),Err(mpsc::TryRecvError::Empty)=>None};
                if let Some(s)=result{
                    KillTimer(hwnd,timer);timer=0;
                    let columns=((width-u(50))/cell.max(1)).max(1) as usize;
                    let values=((width-u(50)-u(142))/cell.max(1)).max(1) as usize;
                    DIALOG.with(|state|{if let Some(d)=state.borrow_mut().as_mut(){d.lines=properties_lines(&format!("Ctrl+C: Copy properties\n{}",s.text),columns,values);d.report=Some(s);d.scroll=0;}});
                    InvalidateRect(hwnd,null(),0);
                }
            }continue;
        }
        // The caller may hold App's RefCell during this modal loop. Retain
        // asynchronous worker notifications and close/resize requests for later.
        if owner!=0&&m.hwnd==owner{
            // A mouse button message already queued to the owner can predate capture.
            // Dismiss rather than reenter App while its state is borrowed.
            if kind.is_transient()&&matches!(m.message,0x201|0x204|0x207|0x20b|0xa1|0xa4|0xa7|0xab|0x7b){break Some(usize::MAX);}
            if m.message==0x233{DragFinish(m.wparam as H);continue;} // no file drops during confirmation
            if m.message==0x10{deferred.push((m.message,m.wparam,m.lparam));break Some(usize::MAX);}
            // These app notifications and WM_SIZE carry only scalar values.
            // Never retain a borrowed pointer such as WM_DPICHANGED's RECT.
            if matches!(m.message,0x8001..=0x8005|0x8009|0x800a|0x8010|0x5){
                deferred.push((m.message,m.wparam,m.lparam));continue;
            }
        }
        TranslateMessage(&m);DispatchMessageW(&m);
    };
    stop.store(true,Ordering::Relaxed);if timer!=0{KillTimer(hwnd,timer);}
    let restore_focus=GetForegroundWindow()==hwnd;
    // Release only our own capture, never a capture acquired by another window.
    if GetCapture()==hwnd{ReleaseCapture();}
    if enabled&&IsWindow(owner)!=0{EnableWindow(owner,1);}
    if restore_focus&&owner!=0&&IsWindow(owner)!=0{SetActiveWindow(owner);SetFocus(if before!=0&&IsWindow(before)!=0{before}else{owner});}
    if IsWindow(hwnd)!=0{DestroyWindow(hwnd);}
    DIALOG.with(|s|{s.borrow_mut().take();});if font!=0{DeleteObject(font);}
    if owner!=0&&IsWindow(owner)!=0{InvalidateRect(owner,null(),0);for (msg,w,l)in deferred{PostMessageW(owner,msg,w,l);}}
    if let Some(code)=quit{PostQuitMessage(code);}
    result
}

pub(crate) unsafe fn show_menu(owner:H,entries:Vec<MenuEntry>,anchor:Point)->i32{
    let ids:Vec<i32>=entries.iter().map(|e|if e.enabled{e.id}else{0}).collect();
    let Some(i)=show_impl(owner,Kind::Menu,"",entries,Some(anchor),None,None)else{return 0;};
    i.checked_sub(1).and_then(|n|ids.get(n)).copied().unwrap_or(0)
}
pub(crate) unsafe fn show_open_with(owner:H,entries:Vec<MenuEntry>)->i32{
    let ids:Vec<i32>=entries.iter().map(|e|if e.enabled{e.id}else{0}).collect();
    let Some(i)=show_impl(owner,Kind::OpenWith,"",entries,None,None,None)else{return 0;};
    i.checked_sub(1).and_then(|n|ids.get(n)).copied().unwrap_or(0)
}
pub(crate) unsafe fn choose_music_files(owner:H,folder:&Path)->Vec<PathBuf>{
    let picker=Rc::new(RefCell::new(Picker::new(folder)));let entries=picker.borrow().entries();
    if show_impl(owner,Kind::Picker,"",entries,None,Some(Rc::clone(&picker)),None)!=Some(0){return vec![];}
    let selected=picker.borrow().selected.iter().filter(|p|p.is_file()).cloned().collect();selected
}
pub unsafe fn confirm_delete(owner:H,message:&str,permanent:bool)->bool{show(owner,if permanent{Kind::PermanentDelete}else{Kind::Delete},message)==Some(0)}
pub unsafe fn confirm_exclusive(owner:H)->bool{show(owner,Kind::Exclusive,"Direct PCM bypasses software volume. Set a safe hardware volume before enabling Exclusive.\n\nCompatible WAV/FLAC at unity gain with EQ, RG, Fade and Mute off uses Direct PCM. Other tracks use Exclusive DSP when supported.\n\nEnable Exclusive preference?")==Some(0)}
pub unsafe fn confirm_move(owner:H,message:&str)->bool{show(owner,Kind::Move,message)==Some(0)}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum ConflictChoice { Replace, Merge, KeepBoth, Skip, Cancel }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum ConflictKind { File, Folder, SameCopy, SameMove, TypeMismatch }
impl ConflictKind {
    pub fn index(self)->usize { match self{Self::File=>0,Self::Folder=>1,Self::SameCopy=>2,Self::SameMove=>3,Self::TypeMismatch=>4} }
    fn dialog(self)->Kind {match self{Self::File=>Kind::Collision,Self::Folder=>Kind::Merge,Self::SameCopy=>Kind::SameCopy,Self::SameMove=>Kind::SameMove,Self::TypeMismatch=>Kind::TypeMismatch}}
    pub fn allows(self,choice:ConflictChoice)->bool{
        use ConflictChoice::*;
        match choice{Replace=>self==Self::File,Merge=>self==Self::Folder,KeepBoth=>self!=Self::SameMove,Skip|Cancel=>true}
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct ConflictDecision {pub choice:ConflictChoice,pub apply_all:bool}
fn conflict_choice(kind:ConflictKind,result:Option<usize>)->ConflictDecision {
    use ConflictChoice::*;
    let Some(raw)=result.filter(|r|*r!=usize::MAX&&*r&!0x103==0)else{return ConflictDecision{choice:Cancel,apply_all:false};};
    let choice=match (kind,raw&0xff){
        (ConflictKind::File,0)=>Replace,(ConflictKind::Folder,0)=>Merge,
        (ConflictKind::File|ConflictKind::Folder,1)|(ConflictKind::SameCopy|ConflictKind::TypeMismatch,0)=>KeepBoth,
        (ConflictKind::File|ConflictKind::Folder,2)|(ConflictKind::SameCopy|ConflictKind::TypeMismatch,1)|(ConflictKind::SameMove,0)=>Skip,
        _=>Cancel,
    };
    ConflictDecision{choice,apply_all:choice!=Cancel&&raw&0x100!=0}
}
pub unsafe fn resolve_conflict(owner:H,kind:ConflictKind,message:&str)->ConflictDecision {
    conflict_choice(kind,show(owner,kind.dialog(),message))
}
pub unsafe fn alert(owner:H,message:&str){
    if show(owner,Kind::Error,message).is_none(){
        // Last-resort error reporting if the window cannot be created.
        MessageBoxW(owner,wide(message).as_ptr(),wide("Aurora Explorer").as_ptr(),0x30);
    }
}

// Short-lived owned progress window. CopyFileEx callbacks update it on the
// calling thread; no secondary process or independent rendering thread.
#[link(name="user32")] extern "system" {
    fn PeekMessageW(msg:*mut Msg,hwnd:H,min:u32,max:u32,remove:u32)->i32;
}
struct ProgressState { name:String, font:H, width:i32, height:i32, dpi:i32, total:u64, done:u64, cancel:bool }
thread_local!{static PROGRESS:RefCell<Option<ProgressState>>=const{RefCell::new(None)};}
impl ProgressState{
    fn u(&self,n:i32)->i32{(n*self.dpi+48)/96}
    fn cancel_rect(&self)->Rect{Rect::new(self.width-self.u(130),self.height-self.u(49),self.u(112),self.u(32))}
    unsafe fn paint(&self,hwnd:H){
        let mut ps:Paint=std::mem::zeroed();let dc=BeginPaint(hwnd,&mut ps);if dc==0{return;}
        let r=Rect::new(0,0,self.width,self.height);let old=if self.font!=0{SelectObject(dc,self.font)}else{0};
        SetBkMode(dc,1);fill(dc,r,BG);fill(dc,Rect::new(0,0,r.w(),1),CYAN);
        let m=self.u(18);let w=r.w()-2*m;
        text(dc,"Copying file",Rect::new(m,self.u(15),w,self.u(25)),CYAN,0x24);
        fill(dc,Rect::new(m,self.u(46),w,1),LINE);
        text(dc,&self.name,Rect::new(m,self.u(56),w,self.u(24)),TEXT,0x8024);
        let pct=if self.total==0{0}else{((self.done.min(self.total)as u128*100)/self.total as u128)as u32};
        let info=format!("{:.1} / {:.1} MiB  —  {}%",self.done as f64/1048576.,self.total as f64/1048576.,pct);
        text(dc,&info,Rect::new(m,self.u(86),w,self.u(22)),TEXT,0x24);
        fill(dc,Rect::new(m,self.u(116),w,self.u(8)),LINE);
        fill(dc,Rect::new(m,self.u(116),((w as i64*pct as i64)/100)as i32,self.u(8)),CYAN);
        let b=self.cancel_rect();fill(dc,b,SEL);text(dc,if self.cancel{"Canceling…"}else{"Cancel"},b,TEXT,0x25);
        if old!=0{SelectObject(dc,old);}EndPaint(hwnd,&ps);
    }
}
unsafe extern "system" fn progress_proc(hwnd:H,msg:u32,w:W,l:L)->L{
    if msg==0x14{return 1;}
    let handled=PROGRESS.with(|s|{
        let Ok(mut state)=s.try_borrow_mut()else{return false;};let Some(p)=state.as_mut()else{return false;};
        match msg{
            0xf=>p.paint(hwnd),
            0x10|2=>p.cancel=true,
            0x100 if w==27=>p.cancel=true,
            0x202 if p.cancel_rect().has(point(l).x,point(l).y)=>p.cancel=true,
            _=>return false,
        }
        true
    });
    if handled{0}else{DefWindowProcW(hwnd,msg,w,l)}
}
pub(crate) struct CopyProgress { hwnd:H, owner:H, enabled:bool, focus:H, last:std::time::Instant }
impl CopyProgress {
    pub(crate) unsafe fn new(owner:H,source:&Path,total:u64)->Option<Self>{
        if owner==0||total<16*1024*1024||PROGRESS.with(|s|s.borrow().is_some()){return None;}
        let inst=GetModuleHandleW(null());let class=wide("AuroraExplorerCopyProgress");
        let wc=WndClass{style:0,proc:Some(progress_proc),cls_extra:0,wnd_extra:0,instance:inst,icon:0,cursor:LoadCursorW(0,32512usize as *const u16),background:0,menu:null(),name:class.as_ptr()};
        RegisterClassW(&wc);
        let dpi=GetDpiForWindow(owner).max(96) as i32;let u=|n:i32|(n*dpi+48)/96;let work=work_area(owner);
        let width=u(480).min(work.w()-u(24));let height=u(196);
        if width<u(300)||height>work.h(){return None;}
        let mut bounds=work;if GetWindowRect(owner,&mut bounds)==0{bounds=work;}
        let x=(bounds.left+(bounds.w()-width)/2).clamp(work.left,work.right-width);
        let y=(bounds.top+(bounds.h()-height)/2).clamp(work.top,work.bottom-height);
        let font=choose_font(dpi);let name=source.file_name().unwrap_or(source.as_os_str()).to_string_lossy().into_owned();
        PROGRESS.with(|s|*s.borrow_mut()=Some(ProgressState{name,font,width,height,dpi,total,done:0,cancel:false}));
        let hwnd=CreateWindowExW(0x80,class.as_ptr(),wide("Aurora Explorer / Copying").as_ptr(),0x80000000,x,y,width,height,owner,0,inst,null_mut());
        if hwnd==0{PROGRESS.with(|s|{s.borrow_mut().take();});if font!=0{DeleteObject(font);}return None;}
        let focus=GetFocus();let enabled=IsWindowEnabled(owner)!=0;if enabled{EnableWindow(owner,0);}
        ShowWindow(hwnd,5);SetActiveWindow(hwnd);SetFocus(hwnd);UpdateWindow(hwnd);
        Some(Self{hwnd,owner,enabled,focus,last:std::time::Instant::now()})
    }
    pub(crate) unsafe fn update(&mut self,total:u64,done:u64)->bool{
        let mut msg:Msg=std::mem::zeroed();
        // Pump only the progress window, so the caller's borrowed App state
        // cannot be reentered by another file operation.
        while PeekMessageW(&mut msg,self.hwnd,0,0,1)!=0{
            if msg.message==0x12{PostQuitMessage(msg.wparam as i32);return false;}
            TranslateMessage(&msg);DispatchMessageW(&msg);
        }
        let cancel=PROGRESS.with(|s|{let mut s=s.borrow_mut();if let Some(p)=s.as_mut(){p.total=total;p.done=done;p.cancel}else{true}});
        if self.last.elapsed()>=std::time::Duration::from_millis(50)||done>=total||cancel{
            self.last=std::time::Instant::now();InvalidateRect(self.hwnd,null(),0);UpdateWindow(self.hwnd);
        }
        !cancel&&IsWindow(self.hwnd)!=0
    }
}
impl Drop for CopyProgress {
    fn drop(&mut self){unsafe{
        let restore=GetForegroundWindow()==self.hwnd;
        if self.enabled&&IsWindow(self.owner)!=0{EnableWindow(self.owner,1);}
        if IsWindow(self.hwnd)!=0{DestroyWindow(self.hwnd);}
        if restore&&IsWindow(self.owner)!=0{SetActiveWindow(self.owner);SetFocus(if self.focus!=0&&IsWindow(self.focus)!=0{self.focus}else{self.owner});}
        PROGRESS.with(|s|{if let Some(p)=s.borrow_mut().take(){if p.font!=0{DeleteObject(p.font);}}});
        if IsWindow(self.owner)!=0{InvalidateRect(self.owner,null(),0);}
    }}
}
#[cfg(test)] mod tests {
    use super::*;
    #[test]fn collision_defaults_to_cancel(){
        use ConflictKind::*;use ConflictChoice::*;
        assert_eq!(Kind::Collision.button_count(),4);assert_eq!(Kind::Collision.default_button(),3);
        assert_eq!(Kind::Merge.default_button(),3);assert_eq!(Kind::Merge.label(0),"Merge");assert_eq!(Kind::Collision.label(0),"Replace");assert_eq!(Kind::Collision.label(1),"Keep both");assert_eq!(Kind::Collision.label(2),"Skip");assert_eq!(Kind::Collision.label(3),"Cancel");
        assert_eq!(conflict_choice(File,Some(0)).choice,Replace);assert_eq!(conflict_choice(Folder,Some(0)).choice,Merge);
        assert_eq!(conflict_choice(File,Some(0x101)),ConflictDecision{choice:KeepBoth,apply_all:true});
        assert_eq!(conflict_choice(File,Some(0x102)).choice,Skip);assert_eq!(conflict_choice(File,Some(0x103)),ConflictDecision{choice:Cancel,apply_all:false});
        assert_eq!(conflict_choice(SameCopy,Some(0)).choice,KeepBoth);assert_eq!(conflict_choice(SameMove,Some(0)).choice,Skip);
        assert!(!SameCopy.allows(Replace));assert!(!SameMove.allows(KeepBoth));assert!(!TypeMismatch.allows(Merge));
        for kind in [File,Folder,SameCopy,SameMove,TypeMismatch]{assert_eq!(conflict_choice(kind,None).choice,Cancel);assert_eq!(conflict_choice(kind,Some(usize::MAX)).choice,Cancel);assert_eq!(conflict_choice(kind,Some(kind.dialog().default_button())).choice,Cancel);}
    }
    #[test]fn menu_hover_and_outside_click_scope(){
        let mut d=Dialog{kind:Kind::Menu,lines:vec![],report:None,copy_notice:None,font:0,width:420,height:200,dpi:96,row:26,visible:2,scroll:0,scroll_drag:None,focus:0,pressed:None,result:None,apply_all:false,menu:vec![MenuEntry{id:1,label:"Open".into(),enabled:true,checked:false},MenuEntry{id:2,label:"Copy".into(),enabled:true,checked:false}],selected:None,menu_pressed:None,picker:None};
        assert!(d.update_hover(Point{x:50,y:60}));assert_eq!(d.selected,Some(0));
        assert!(!d.update_hover(Point{x:51,y:61}));
        assert!(d.update_hover(Point{x:50,y:86}));assert_eq!(d.selected,Some(1));
        assert!(d.update_hover(Point{x:-1,y:60}));assert_eq!(d.selected,None);
        assert!(!d.update_hover(Point{x:-2,y:60}));
        assert!(d.outside_menu(Point{x:-1,y:50}));assert!(d.outside_menu(Point{x:420,y:50}));assert!(d.outside_menu(Point{x:10,y:200}));
        assert!(!d.outside_menu(Point{x:419,y:199}));
        d.kind=Kind::Picker;assert!(!d.outside_menu(Point{x:-1,y:50}));
        d.kind=Kind::Collision;assert!(!d.outside_menu(Point{x:-1,y:50}));
    }
    #[test]fn picker_selection_and_filter(){
        let root=std::env::temp_dir().join(format!("aurora-picker-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);impl Drop for Cleanup{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
        let _cleanup=Cleanup(root.clone());let song=root.join("song.flac");let other=root.join("readme.txt");
        std::fs::write(&song,b"audio").unwrap();std::fs::write(&other,b"text").unwrap();
        let mut p=Picker::new(&root);assert_eq!(p.items.len(),1);assert!(!p.activate(100));assert!(p.selected.contains(&song));
        assert!(p.activate(3));assert_eq!(p.items.len(),2);assert!(p.selected.contains(&song));
        p.activate(4);assert!(p.selected.is_empty());assert_eq!(Kind::Picker.default_button(),1);
    }
    #[test]fn delete_defaults(){assert_eq!(Kind::Delete.default_button(),0);assert_eq!(Kind::PermanentDelete.default_button(),0);assert_eq!(Kind::Move.default_button(),1);assert_eq!(Kind::Exclusive.default_button(),1);assert_eq!(Kind::Error.default_button(),0);}
    #[test]fn wrap_preserves_long_paths(){let s=r"C:\ComfyUI\models\a_very_long_file_name.safetensors";let lines=wrap(s,10);assert!(lines.iter().all(|s|s.chars().count()<=10));assert_eq!(lines.concat(),s);}
    #[test]fn wrap_preserves_unicode_and_paragraphs(){let s="Ошибка пути\n\nфайл.png";let lines=wrap(s,30);assert_eq!(lines,vec!["Ошибка пути","","файл.png"]);}
}

#[cfg(test)]
mod properties_tests{
    use super::*;
    #[test]fn properties_nested_totals(){
        let root=std::env::temp_dir().join(format!("aurora-properties-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(root.join("nested")).unwrap();
        std::fs::write(root.join("a.txt"),b"abc").unwrap();
        std::fs::write(root.join("nested/b.txt"),b"12345").unwrap();
        let stop=AtomicBool::new(false);let t=property_totals(std::slice::from_ref(&root),&stop);
        assert_eq!((t.files,t.folders,t.bytes,t.errors),(2,2,8,0));
        stop.store(true,Ordering::Relaxed);assert_eq!(property_totals(std::slice::from_ref(&root),&stop).files,0);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]fn property_wrapping_and_attributes(){
        let lines=properties_lines("Name: abcdefghij",40,5);assert_eq!(lines,vec!["Name: abcde",": fghij"]);
        assert_eq!(attributes(3),"Read-only, Hidden");assert_eq!(attributes(0),"None");
        assert_eq!(std::mem::size_of::<StandardInfo>(),24);
    }
}
