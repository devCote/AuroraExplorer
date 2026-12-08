//! Aurora's own modal notices. Shell confirmation/collision dialogs remain native.
use crate::win::*;
use std::{cell::RefCell, ptr::{null, null_mut}};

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
enum Kind { Delete, PermanentDelete, Move, Exclusive, Error }
impl Kind {
    fn title(self)-> &'static str { match self { Self::Delete=>"Delete files", Self::PermanentDelete=>"Delete permanently", Self::Move=>"Move files", Self::Exclusive=>"Aurora Exclusive", Self::Error=>"Aurora Explorer / Error" } }
    fn action(self)-> &'static str { match self { Self::Delete|Self::PermanentDelete=>"Delete", Self::Move=>"Move", Self::Exclusive=>"Enable", Self::Error=>"OK" } }
    fn confirm(self)->bool { self!=Self::Error }
    fn default_button(self)->usize { match self { Self::Delete|Self::PermanentDelete|Self::Error=>0, Self::Move|Self::Exclusive=>1 } }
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
struct Dialog {
    kind:Kind, lines:Vec<String>, font:H, width:i32, height:i32,
    dpi:i32, row:i32, visible:usize, scroll:usize, focus:usize,
    pressed:Option<usize>, result:Option<bool>,
}
impl Dialog {
    fn u(&self,n:i32)->i32{(n*self.dpi+48)/96}
    fn buttons(&self)->[Rect;2]{
        let margin=self.u(18);let gap=self.u(10);
        let bw=self.u(112).min((self.width-2*margin-gap).max(2)/2);
        let y=self.height-self.u(49);
        let right=Rect::new(self.width-margin-bw,y,bw,self.u(32));
        let left=Rect::new(right.left-gap-bw,y,bw,self.u(32));
        if self.kind.confirm(){[left,right]}else{[right,Rect::default()]}
    }
    fn hit(&self,p:Point)->Option<usize>{self.buttons().iter().position(|r|r.has(p.x,p.y))}
    fn choose(&mut self,i:usize){self.result=Some(i==0);}
    fn scroll_by(&mut self,delta:i32){self.scroll=(self.scroll as i64+delta as i64).clamp(0,self.lines.len().saturating_sub(self.visible) as i64) as usize;}
    unsafe fn paint(&self,hwnd:H){
        let mut ps:Paint=std::mem::zeroed();let dc=BeginPaint(hwnd,&mut ps);if dc==0{return;}
        let r=Rect::new(0,0,self.width,self.height);let old=if self.font!=0{SelectObject(dc,self.font)}else{0};
        SetBkMode(dc,1);fill(dc,r,BG);
        fill(dc,Rect::new(0,0,r.w(),1),CYAN);fill(dc,Rect::new(0,r.h()-1,r.w(),1),LINE);
        fill(dc,Rect::new(0,0,1,r.h()),LINE);fill(dc,Rect::new(r.w()-1,0,1,r.h()),LINE);
        let m=self.u(18);let top=self.u(15);
        let accent=if matches!(self.kind,Kind::Error|Kind::PermanentDelete){ERROR}else{WARN};
        text(dc,self.kind.title(),Rect::new(m,top,r.w()-2*m,self.u(25)),accent,0x24);
        fill(dc,Rect::new(m,self.u(46),r.w()-2*m,1),LINE);
        for (i,line) in self.lines.iter().skip(self.scroll).take(self.visible).enumerate(){
            text(dc,line,Rect::new(m,self.u(56)+i as i32*self.row,r.w()-2*m-self.u(8),self.row),TEXT,0x20);
        }
        if self.lines.len()>self.visible{
            let h=(self.visible as i32*self.row).max(1);let track=Rect::new(r.w()-m,self.u(56),self.u(3).max(1),h);
            fill(dc,track,LINE);
            let bar=(h as i64*self.visible as i64/self.lines.len() as i64).max(3).min(h as i64) as i32;
            let max=self.lines.len().saturating_sub(self.visible).max(1);
            let y=((h-bar) as i64*self.scroll as i64/max as i64) as i32;
            fill(dc,Rect::new(track.left,track.top+y,track.w(),bar),CYAN);
        }
        for(i,b)in self.buttons().into_iter().enumerate(){
            if b.w()==0{continue;}
            fill(dc,b,if self.focus==i{SEL}else{SURFACE});
            fill(dc,Rect::new(b.left,b.bottom-1,b.w(),1),if self.focus==i{CYAN}else{LINE});
            text(dc,if i==0{self.kind.action()}else{"Cancel"},b,if i==0&&matches!(self.kind,Kind::Delete|Kind::PermanentDelete){ERROR}else{TEXT},0x25);
        }
        if old!=0{SelectObject(dc,old);}EndPaint(hwnd,&ps);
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
            0x10|2=>d.result=Some(false), // Close, including Alt+F4, never confirms.
            0x100=>match w {
                27=>d.result=Some(false),
                13|32=>{if l & (1isize<<30)==0{d.choose(d.focus);}},
                9|37|39=>{if d.kind.confirm(){d.focus=1-d.focus;}},
                38=>d.scroll_by(-1),40=>d.scroll_by(1),33=>d.scroll_by(-(d.visible as i32)),34=>d.scroll_by(d.visible as i32),
                _=>return false,
            },
            0x201=>{d.pressed=d.hit(point(l));if let Some(i)=d.pressed{d.focus=i;}},
            0x202=>{let pressed=d.pressed.take();if pressed.is_some()&&pressed==d.hit(point(l)){d.choose(pressed.unwrap());}},
            0x215|0x1f|0x8=>d.pressed=None,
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
unsafe fn show(owner:H,kind:Kind,message:&str)->Option<bool>{
    if DIALOG.with(|s|s.borrow().is_some()){return None;}
    let inst=GetModuleHandleW(null());let class=wide("AuroraExplorerModalDialog");
    let wc=WndClass{style:0,proc:Some(dialog_proc),cls_extra:0,wnd_extra:0,instance:inst,icon:0,cursor:LoadCursorW(0,32512usize as *const u16),background:0,menu:null(),name:class.as_ptr()};
    // Registration is process-wide. Re-registering an existing class is harmless.
    RegisterClassW(&wc);
    let dpi=if owner!=0{GetDpiForWindow(owner).max(96) as i32}else{96};let u=|n:i32|(n*dpi+48)/96;
    let work=work_area(owner);let width=u(540).min(work.w()-u(24));
    if width<u(300)||work.h()<u(180){return None;}
    let font=choose_font(dpi);let (cell,row)=cell_size(owner,font);let row=row.max(u(19));
    // Reserve padding for wide glyphs and a scroll indicator.
    let lines=wrap(message,((width-u(50))/cell.max(1)).max(1) as usize);
    let max_rows=((work.h()-u(145))/row).clamp(1,18) as usize;
    let visible=lines.len().max(1).min(max_rows);
    let height=u(116)+row*visible as i32;
    let mut bounds=work;if owner!=0{let mut r=Rect::default();if GetWindowRect(owner,&mut r)!=0{bounds=r;}}
    let x=(bounds.left+(bounds.w()-width)/2).clamp(work.left,work.right-width);
    let y=(bounds.top+(bounds.h()-height)/2).clamp(work.top,work.bottom-height);
    DIALOG.with(|s|*s.borrow_mut()=Some(Dialog{kind,lines,font,width,height,dpi,row,visible,scroll:0,focus:kind.default_button(),pressed:None,result:None}));
    // Owned tool popup: no system caption, taskbar button, or extra process.
    let hwnd=CreateWindowExW(0x80,class.as_ptr(),wide(kind.title()).as_ptr(),0x80000000,x,y,width,height,owner,0,inst,null_mut());
    if hwnd==0{DIALOG.with(|s|{s.borrow_mut().take();});if font!=0{DeleteObject(font);}return None;}
    let before=GetFocus();let enabled=owner!=0&&IsWindowEnabled(owner)!=0;
    if enabled{EnableWindow(owner,0);}
    ShowWindow(hwnd,5);SetActiveWindow(hwnd);SetFocus(hwnd);UpdateWindow(hwnd);
    let mut m:Msg=std::mem::zeroed();let mut quit=None;let mut deferred=Vec::new();
    let result=loop{
        if let Some(result)=DIALOG.with(|s|s.borrow().as_ref().and_then(|d|d.result)){break Some(result);}
        if IsWindow(hwnd)==0{break Some(false);}
        let status=GetMessageW(&mut m,0,0,0);
        if status==0{quit=Some(m.wparam as i32);break Some(false);}if status<0{break Some(false);}
        // The caller may hold App's RefCell during this modal loop. Retain
        // asynchronous worker notifications and close/resize requests for later.
        if owner!=0&&m.hwnd==owner{
            if m.message==0x233{DragFinish(m.wparam as H);continue;} // no file drops during confirmation
            if m.message==0x10{deferred.push((m.message,m.wparam,m.lparam));break Some(false);}
            // These app notifications and WM_SIZE carry only scalar values.
            // Never retain a borrowed pointer such as WM_DPICHANGED's RECT.
            if matches!(m.message,0x8001..=0x8005|0x8009|0x800a|0x8010|0x5){
                deferred.push((m.message,m.wparam,m.lparam));continue;
            }
        }
        TranslateMessage(&m);DispatchMessageW(&m);
    };
    let restore_focus=GetForegroundWindow()==hwnd;
    if enabled&&IsWindow(owner)!=0{EnableWindow(owner,1);}
    if restore_focus&&owner!=0&&IsWindow(owner)!=0{SetActiveWindow(owner);SetFocus(if before!=0&&IsWindow(before)!=0{before}else{owner});}
    if IsWindow(hwnd)!=0{DestroyWindow(hwnd);}
    DIALOG.with(|s|{s.borrow_mut().take();});if font!=0{DeleteObject(font);}
    if owner!=0&&IsWindow(owner)!=0{InvalidateRect(owner,null(),0);for (msg,w,l)in deferred{PostMessageW(owner,msg,w,l);}}
    if let Some(code)=quit{PostQuitMessage(code);}
    result
}

pub unsafe fn confirm_delete(owner:H,message:&str,permanent:bool)->bool{show(owner,if permanent{Kind::PermanentDelete}else{Kind::Delete},message)==Some(true)}
pub unsafe fn confirm_exclusive(owner:H)->bool{show(owner,Kind::Exclusive,"Direct PCM bypasses software volume. Set a safe hardware volume before enabling Exclusive.\n\nCompatible WAV/FLAC at unity gain with EQ, RG, Fade and Mute off uses Direct PCM. Other tracks use Exclusive DSP when supported.\n\nEnable Exclusive preference?")==Some(true)}
pub unsafe fn confirm_move(owner:H,message:&str)->bool{show(owner,Kind::Move,message)==Some(true)}
pub unsafe fn alert(owner:H,message:&str){
    if show(owner,Kind::Error,message).is_none(){
        // Last-resort error reporting if the window cannot be created.
        MessageBoxW(owner,wide(message).as_ptr(),wide("Aurora Explorer").as_ptr(),0x30);
    }
}

#[cfg(test)] mod tests {
    use super::*;
    #[test]fn delete_defaults(){assert_eq!(Kind::Delete.default_button(),0);assert_eq!(Kind::PermanentDelete.default_button(),0);assert_eq!(Kind::Move.default_button(),1);assert_eq!(Kind::Exclusive.default_button(),1);assert_eq!(Kind::Error.default_button(),0);}
    #[test]fn wrap_preserves_long_paths(){let s=r"C:\ComfyUI\models\a_very_long_file_name.safetensors";let lines=wrap(s,10);assert!(lines.iter().all(|s|s.chars().count()<=10));assert_eq!(lines.concat(),s);}
    #[test]fn wrap_preserves_unicode_and_paragraphs(){let s="Ошибка пути\n\nфайл.png";let lines=wrap(s,30);assert_eq!(lines,vec!["Ошибка пути","","файл.png"]);}
}
