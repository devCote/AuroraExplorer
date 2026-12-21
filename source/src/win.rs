#![allow(non_snake_case,dead_code)]
use std::{ffi::c_void, os::windows::ffi::{OsStrExt,OsStringExt},path::{Path,PathBuf},ptr::{null,null_mut}};
pub type H=isize;
pub type W=usize;
pub type L=isize;
#[repr(C)] #[derive(Clone,Copy,Default)] pub struct Rect{pub left:i32,pub top:i32,pub right:i32,pub bottom:i32}
impl Rect {pub fn new(x:i32,y:i32,w:i32,h:i32)->Self{Self{left:x,top:y,right:x+w.max(0),bottom:y+h.max(0)}}pub fn w(self)->i32{self.right-self.left}pub fn h(self)->i32{self.bottom-self.top}pub fn has(self,x:i32,y:i32)->bool{x>=self.left&&x<self.right&&y>=self.top&&y<self.bottom}}
#[repr(C)] #[derive(Clone,Copy,Default)] pub struct Point{pub x:i32,pub y:i32}
// Shared geometry for owner-drawn vertical scrollbars. The hit area is wider than the thumb.
#[derive(Clone,Copy)]
pub struct VScroll{pub track:Rect,pub thumb:Rect,pub max:usize,pos:usize}
impl VScroll{
 pub fn new(area:Rect,scale:i32,visible:usize,max:usize,pos:usize)->Option<Self>{
  if max==0||visible==0||area.h()<2||area.w()<2{return None;}
  let u=|n:i32|(n*scale+48)/96;let width=u(12).max(6).min(area.w());
  let track=Rect::new(area.right-width,area.top,width,area.h());
  let h=((track.h() as u128*visible as u128)/(visible as u128+max as u128)) as i32;
  let h=h.max(u(16)).min(track.h()-1).max(1);let span=track.h()-h;
  let y=track.top+((span as u128*pos.min(max) as u128)/max as u128) as i32;
  Some(Self{track,thumb:Rect::new(track.left,y,width,h),max,pos:pos.min(max)})
 }
 pub fn grab(self,p:Point)->Option<i32>{if !self.track.has(p.x,p.y){return None;}Some(if self.thumb.has(p.x,p.y){p.y-self.thumb.top}else{self.thumb.h()/2})}
 pub fn position(self,y:i32,offset:i32)->usize{if i64::from(y)-i64::from(offset)==i64::from(self.thumb.top){return self.pos;}let span=(self.track.h()-self.thumb.h()).max(1);let px=(i64::from(y)-i64::from(self.track.top)-i64::from(offset)).clamp(0,i64::from(span));((px as u128*self.max as u128+span as u128/2)/span as u128) as usize}
 pub unsafe fn draw(self,dc:H){fill(dc,self.track,0x242424);let inset=(self.track.w()/4).max(1);fill(dc,Rect::new(self.thumb.left+inset,self.thumb.top,(self.thumb.w()-2*inset).max(1),self.thumb.h()),0x67e8f9);}
}
#[cfg(test)]mod scroll_geometry_tests{use super::*;
 #[test]fn bounds_and_grab(){for dpi in [96,144,192]{let b=VScroll::new(Rect::new(0,10,500,400),dpi,20,980,490).unwrap();assert_eq!(b.position(-1000,0),0);assert_eq!(b.position(10000,0),980);let p=Point{x:b.thumb.left,y:b.thumb.top+3};assert_eq!(b.grab(p),Some(3));assert!((b.position(p.y,3) as i64-490).abs()<=3);assert!(b.grab(Point{x:0,y:20}).is_none());}assert!(VScroll::new(Rect::new(0,0,100,100),96,20,0,0).is_none());}
}
#[repr(C)] pub struct Msg{pub hwnd:H,pub message:u32,pub wparam:W,pub lparam:L,pub time:u32,pub pt:Point,pub private:u32}
#[repr(C)] pub struct WndClass{pub style:u32,pub proc:Option<unsafe extern "system" fn(H,u32,W,L)->L>,pub cls_extra:i32,pub wnd_extra:i32,pub instance:H,pub icon:H,pub cursor:H,pub background:H,pub menu:*const u16,pub name:*const u16}
#[repr(C)] pub struct Paint{pub dc:H,pub erase:i32,pub rect:Rect,pub restore:i32,pub inc_update:i32,pub reserved:[u8;32]}
#[repr(C)] pub struct Bitmap{pub kind:i32,pub width:i32,pub height:i32,pub width_bytes:i32,pub planes:u16,pub bits_pixel:u16,pub bits:*mut c_void}
#[repr(C)] pub struct Size{pub cx:i32,pub cy:i32}
#[repr(C)] pub struct FileOp{pub hwnd:H,pub func:u32,pub from:*const u16,pub to:*const u16,pub flags:u16,pub aborted:i32,pub mappings:H,pub title:*const u16}
#[repr(C)] pub struct Guid{pub a:u32,pub b:u16,pub c:u16,pub d:[u8;8]}
#[repr(C)] pub struct Factory{pub vt:*const FactoryVt}
#[repr(C)] pub struct FactoryVt{pub query:usize,pub addref:usize,pub release:unsafe extern "system" fn(*mut Factory)->u32,pub get:unsafe extern "system" fn(*mut Factory,Size,u32,*mut H)->i32}
#[repr(C)] pub struct FileTime{pub lo:u32,pub hi:u32}
#[repr(C)] #[derive(Default)] pub struct SysTime{pub year:u16,pub month:u16,pub dow:u16,pub day:u16,pub hour:u16,pub minute:u16,pub second:u16,pub ms:u16}
#[link(name="user32")] extern "system"{
 pub fn RegisterClassW(c:*const WndClass)->u16;pub fn CreateWindowExW(ex:u32,cl:*const u16,name:*const u16,style:u32,x:i32,y:i32,w:i32,h:i32,parent:H,menu:H,inst:H,param:*mut c_void)->H;pub fn DefWindowProcW(h:H,m:u32,w:W,l:L)->L;pub fn ShowWindow(h:H,n:i32)->i32;pub fn UpdateWindow(h:H)->i32;pub fn GetMessageW(m:*mut Msg,h:H,min:u32,max:u32)->i32;pub fn TranslateMessage(m:*const Msg)->i32;pub fn DispatchMessageW(m:*const Msg)->L;pub fn PostQuitMessage(n:i32);pub fn PostMessageW(h:H,m:u32,w:W,l:L)->i32;pub fn DestroyWindow(h:H)->i32;pub fn LoadCursorW(i:H,n:*const u16)->H;pub fn GetClientRect(h:H,r:*mut Rect)->i32;pub fn BeginPaint(h:H,p:*mut Paint)->H;pub fn EndPaint(h:H,p:*const Paint)->i32;pub fn InvalidateRect(h:H,r:*const Rect,erase:i32)->i32;pub fn FillRect(dc:H,r:*const Rect,brush:H)->i32;pub fn DrawTextW(dc:H,s:*const u16,len:i32,r:*mut Rect,fmt:u32)->i32;pub fn SetFocus(h:H)->H;pub fn SetCapture(h:H)->H;pub fn ReleaseCapture()->i32;pub fn GetKeyState(k:i32)->i16;pub fn ScreenToClient(h:H,p:*mut Point)->i32;pub fn ClientToScreen(h:H,p:*mut Point)->i32;pub fn SetWindowPos(h:H,after:H,x:i32,y:i32,cx:i32,cy:i32,flags:u32)->i32;pub fn GetWindowTextLengthW(h:H)->i32;pub fn GetWindowTextW(h:H,s:*mut u16,n:i32)->i32;pub fn SendMessageW(h:H,m:u32,w:W,l:L)->L;pub fn MessageBoxW(h:H,text:*const u16,title:*const u16,flags:u32)->i32;pub fn CreatePopupMenu()->H;pub fn AppendMenuW(m:H,flags:u32,id:W,text:*const u16)->i32;pub fn DestroyMenu(m:H)->i32;pub fn OpenClipboard(h:H)->i32;pub fn CloseClipboard()->i32;pub fn EmptyClipboard()->i32;pub fn SetClipboardData(fmt:u32,h:H)->H;pub fn GetClipboardData(fmt:u32)->H;pub fn RegisterClipboardFormatW(n:*const u16)->u32;pub fn GetClipboardSequenceNumber()->u32;pub fn SetProcessDpiAwarenessContext(ctx:H)->i32;pub fn GetDpiForWindow(h:H)->u32;pub fn SetCursor(h:H)->H;pub fn GetCursorPos(p:*mut Point)->i32;pub fn GetWindowRect(h:H,r:*mut Rect)->i32;pub fn GetCapture()->H;pub fn IsZoomed(h:H)->i32;
}
#[link(name="gdi32")] extern "system" {pub fn GetStockObject(index:i32)->H;pub fn SetDCBrushColor(dc:H,color:u32)->u32;pub fn SetViewportOrgEx(dc:H,x:i32,y:i32,old:*mut Point)->i32;pub fn SaveDC(dc:H)->i32;pub fn RestoreDC(dc:H,saved:i32)->i32;pub fn IntersectClipRect(dc:H,left:i32,top:i32,right:i32,bottom:i32)->i32;pub fn CreateSolidBrush(c:u32)->H;pub fn DeleteObject(h:H)->i32;pub fn CreateCompatibleDC(h:H)->H;pub fn DeleteDC(h:H)->i32;pub fn CreateCompatibleBitmap(h:H,w:i32,hgt:i32)->H;pub fn SelectObject(dc:H,obj:H)->H;pub fn BitBlt(d:H,x:i32,y:i32,w:i32,h:i32,s:H,sx:i32,sy:i32,rop:u32)->i32;pub fn StretchBlt(d:H,x:i32,y:i32,w:i32,h:i32,s:H,sx:i32,sy:i32,sw:i32,sh:i32,rop:u32)->i32;pub fn SetStretchBltMode(dc:H,m:i32)->i32;pub fn SetTextColor(dc:H,c:u32)->u32;pub fn SetBkMode(dc:H,m:i32)->i32;pub fn CreateFontW(h:i32,w:i32,esc:i32,orient:i32,weight:i32,italic:u32,underline:u32,strike:u32,charset:u32,out:u32,clip:u32,quality:u32,pitch:u32,face:*const u16)->H;pub fn GetObjectW(h:H,n:i32,p:*mut c_void)->i32;}
#[link(name="kernel32")] extern "system"{pub fn GetModuleHandleW(n:*const u16)->H;pub fn GlobalAlloc(flags:u32,n:usize)->H;pub fn GlobalLock(h:H)->*mut c_void;pub fn GlobalUnlock(h:H)->i32;pub fn GlobalFree(h:H)->H;pub fn GlobalSize(h:H)->usize;pub fn GetLogicalDrives()->u32;pub fn FileTimeToLocalFileTime(a:*const FileTime,b:*mut FileTime)->i32;pub fn FileTimeToSystemTime(a:*const FileTime,b:*mut SysTime)->i32;}
#[link(name="shell32")] extern "system"{pub fn ShellExecuteW(h:H,verb:*const u16,file:*const u16,args:*const u16,dir:*const u16,show:i32)->H;pub fn SHFileOperationW(op:*mut FileOp)->i32;pub fn DragAcceptFiles(h:H,accept:i32);pub fn DragQueryFileW(h:H,i:u32,buf:*mut u16,n:u32)->u32;pub fn DragQueryPoint(h:H,p:*mut Point)->i32;pub fn DragFinish(h:H);pub fn SHCreateItemFromParsingName(p:*const u16,ctx:*mut c_void,iid:*const Guid,obj:*mut *mut Factory)->i32;}
#[link(name="ole32")] extern "system"{pub fn CoInitializeEx(r:*mut c_void,mode:u32)->i32;pub fn CoUninitialize();}
pub fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
pub fn pathw(p:&Path)->Vec<u16>{p.as_os_str().encode_wide().chain(Some(0)).collect()}
pub fn rgb(r:u32,g:u32,b:u32)->u32{r|(g<<8)|(b<<16)}
pub fn color(c:u32)->u32{rgb((c>>16)&255,(c>>8)&255,c&255)}
pub fn point(l:L)->Point{Point{x:(l as u16 as i16) as i32,y:((l>>16) as u16 as i16) as i32}}
// DC_BRUSH is owned by Windows. Restore the previous color, preserving DC state.
pub unsafe fn fill(dc:H,r:Rect,c:u32){if r.w()<=0||r.h()<=0{return;}let brush=GetStockObject(18);if brush!=0{let old=SetDCBrushColor(dc,color(c));if old!=u32::MAX{let ok=FillRect(dc,&r,brush);SetDCBrushColor(dc,old);if ok!=0{return;}}}let b=CreateSolidBrush(color(c));if b!=0{FillRect(dc,&r,b);DeleteObject(b);}}
// Stack space covers most list/playlist labels. Long text retains the original path.
fn text_stack(s:&str,buf:&mut [u16;256])->Option<usize>{if s.len()>=buf.len(){return None;}let mut n=0;for u in s.encode_utf16(){buf[n]=u;n+=1;}buf[n]=0;Some(n)}
pub unsafe fn text(dc:H,s:&str,mut r:Rect,c:u32,flags:u32){if r.w()<=0||r.h()<=0{return;}let mut buf=[0u16;256];SetTextColor(dc,color(c));if let Some(n)=text_stack(s,&mut buf){DrawTextW(dc,buf.as_ptr(),n as i32,&mut r,flags|0x800);}else{let a=wide(s);DrawTextW(dc,a.as_ptr(),a.len() as i32-1,&mut r,flags|0x800);}}
pub unsafe fn alert(h:H,s:&str){crate::dialog::alert(h,s);}
pub unsafe fn key(k:i32)->bool{GetKeyState(k)<0}
pub unsafe fn shell_open(h:H,p:&Path){let rc=ShellExecuteW(h,null(),pathw(p).as_ptr(),null(),null(),1);if rc<=32{alert(h,&format!("Cannot open file (Shell error {rc})"));}}
// Shell operations retain Windows progress, error handling and special-case dialogs.
// Only the explicitly confirmed permanent-delete path omits FOF_ALLOWUNDO.
fn shell_flags(func:u32,permanent:bool)->u16 {
    if func==3 { if permanent { 0 } else { 0x0040|0x4000 } } else { 0x0040 }
}
pub unsafe fn shell_op(_h:H,func:u32,paths:&[PathBuf],dest:Option<&Path>)->Result<(),String>{
    if func!=4||paths.len()!=1{return Err("Unsupported rename operation.".into());}
    let source=&paths[0];let target=dest.ok_or("Missing rename destination.")?;
    if !valid_shell_path(source)||!valid_shell_path(target){return Err("Invalid or long rename path.".into());}
    win_move(source,target,false).map_err(|e|format!("Rename failed: {e}"))
}
pub unsafe fn shell_delete(h:H,paths:&[PathBuf],permanent:bool)->Result<(),String>{shell_op_impl(h,3,paths,None,permanent,false)}
unsafe fn shell_op_impl(h:H,func:u32,paths:&[PathBuf],dest:Option<&Path>,permanent:bool,confirmed_replace:bool)->Result<(),String>{if paths.is_empty(){return Ok(());}let check=|p:&Path|p.is_absolute()&&pathw(p).len()<260&&!p.to_string_lossy().chars().any(|c| matches!(c, '*' | '?' | '\0'));if paths.iter().any(|p|!check(p))||dest.is_some_and(|p|!check(p)){return Err("This version does not modify long, wildcard or relative paths.".into());}let mut from:Vec<u16>=paths.iter().flat_map(|p|pathw(p)).collect();from.push(0);let mut to=dest.map(pathw).unwrap_or_default();to.push(0);let mut op=FileOp{hwnd:h,func,from:from.as_ptr(),to:if dest.is_some(){to.as_ptr()}else{null()},flags:shell_flags(func,permanent)|0x0614|if confirmed_replace{0x0010}else{0},aborted:0,mappings:0,title:null()};let rc=SHFileOperationW(&mut op);if rc==0x4c7||(rc==0&&op.aborted!=0){Err("Operation canceled; some items may already have been processed.".into())}else if rc!=0||op.aborted!=0{Err(format!("Shell operation incomplete ({rc:#x}). Refresh and verify the files."))}else{Ok(())}}
// Ordinary collisions never go back to the Shell's confirmation UI.
fn ordinary_file(path:&Path)->Option<std::fs::Metadata>{
    use std::os::windows::fs::MetadataExt;
    let m=std::fs::symlink_metadata(path).ok()?;
    (m.is_file()&&m.file_attributes()&0x400==0).then_some(m)
}
#[link(name="kernel32")]
extern "system" {
    fn GetFileInformationByHandle(file:H,info:*mut u32)->i32;
    fn CopyFileExW(source:*const u16,target:*const u16,progress:Option<unsafe extern "system" fn(i64,i64,i64,i64,u32,u32,H,H,*mut c_void)->u32>,data:*mut c_void,cancel:*mut i32,flags:u32)->i32;
    fn MoveFileExW(source:*const u16,target:*const u16,flags:u32)->i32;
}
fn file_identity(path:&Path)->Option<(u32,u32,u32)>{
    use std::os::windows::io::AsRawHandle;
    // Request metadata access only: a file being played may deny data reads.
    use std::os::windows::fs::OpenOptionsExt;
    let f=std::fs::OpenOptions::new().access_mode(0).share_mode(7).custom_flags(0x02000000).open(path).ok()?;
    let mut info=[0u32;13];
    if unsafe{GetFileInformationByHandle(f.as_raw_handle() as H,info.as_mut_ptr())}==0{return None;}
    Some((info[7],info[11],info[12]))
}
type FileSnapshot=(u64,u64,u32,(u32,u32,u32));
fn file_snapshot(path:&Path)->Option<FileSnapshot>{
    use std::os::windows::fs::MetadataExt;
    let m=ordinary_file(path)?;Some((m.len(),m.last_write_time(),m.file_attributes(),file_identity(path)?))
}
fn valid_shell_path(p:&Path)->bool{
    p.is_absolute()&&pathw(p).len()<260&&!p.to_string_lossy().chars().any(|c|matches!(c,'*'|'?'|'\0'))
}
fn verify_replacement(source:&Path,target:&Path,from:FileSnapshot,to:FileSnapshot)->Result<(),String>{
    if from.3==to.3 || file_snapshot(source)!=Some(from)||file_snapshot(target)!=Some(to){
        return Err("File identity or contents changed; replacement canceled. Refresh and try again.".into());
    }
    Ok(())
}
fn win_move(source:&Path,target:&Path,replace:bool)->std::io::Result<()>{
    // No COPY_ALLOWED: cross-volume replacement is staged explicitly below.
    let flags=if replace{1}else{0};
    if unsafe{MoveFileExW(pathw(source).as_ptr(),pathw(target).as_ptr(),flags)}!=0{Ok(())}else{Err(std::io::Error::last_os_error())}
}
// A single queued transfer owns its cancellation token and progress. The
// synchronous Shell-drop path and existing tests retain their original behavior.
#[derive(Clone,Default)]
pub struct QueueProgress {pub name:String,pub done:u64,pub total:u64,pub speed:f64,pub item:usize,pub items:usize}
pub struct TransferControl {
    pub canceled:std::sync::atomic::AtomicBool,
    pub paused:std::sync::atomic::AtomicBool,
    pub progress:std::sync::Mutex<QueueProgress>,
}
impl TransferControl {
    pub fn new()->Self{Self{canceled:Default::default(),paused:Default::default(),progress:Default::default()}}
    pub fn canceled(&self)->bool{self.canceled.load(std::sync::atomic::Ordering::Relaxed)}
    pub fn paused(&self)->bool{self.paused.load(std::sync::atomic::Ordering::Relaxed)}
    pub fn cancel(&self){self.canceled.store(true,std::sync::atomic::Ordering::Relaxed);}
    pub fn toggle_pause(&self){self.paused.fetch_xor(true,std::sync::atomic::Ordering::Relaxed);}
    fn wait(&self)->bool{while self.paused()&&!self.canceled(){std::thread::sleep(std::time::Duration::from_millis(40));}!self.canceled()}
    pub fn snapshot(&self)->QueueProgress{self.progress.lock().unwrap().clone()}
}
thread_local!{static QUEUED_TRANSFER:std::cell::RefCell<Option<std::sync::Arc<TransferControl>>>=const{std::cell::RefCell::new(None)};}
pub fn queue_identity(path:&Path)->Option<(u32,u32,u32)>{file_identity(path)}
fn transfer_control()->Option<std::sync::Arc<TransferControl>>{QUEUED_TRANSFER.with(|c|c.borrow().clone())}
const QUEUE_CANCEL:&str="Operation canceled; current item may be incomplete. Earlier items may already have been processed.";
fn transfer_checkpoint()->Result<(),String>{if transfer_control().is_some_and(|c|!c.wait()){Err(QUEUE_CANCEL.into())}else{Ok(())}}
struct QueueCopy {control:std::sync::Arc<TransferControl>,last:std::time::Instant,last_bytes:u64}
unsafe extern "system" fn queued_copy_callback(total:i64,done:i64,_stream_size:i64,_stream_done:i64,_stream:u32,_reason:u32,_source:H,_target:H,data:*mut c_void)->u32{
    let state=&mut *data.cast::<QueueCopy>();
    if !state.control.wait(){return 1;}
    let done=done.max(0) as u64;let total=total.max(0) as u64;
    let mut p=state.control.progress.lock().unwrap();p.done=done;p.total=total;
    let elapsed=state.last.elapsed().as_secs_f64();if elapsed>=0.25{p.speed=done.saturating_sub(state.last_bytes) as f64/elapsed;state.last=std::time::Instant::now();state.last_bytes=done;}
    0
}
pub fn queued_transfer(paths:&[PathBuf],dest:&Path,moving:bool,control:std::sync::Arc<TransferControl>,resolver:&mut dyn FnMut(ConflictKind,&str)->ConflictDecision)->Result<bool,String>{
    QUEUED_TRANSFER.with(|c|*c.borrow_mut()=Some(control));
    struct Reset;impl Drop for Reset{fn drop(&mut self){let _=QUEUED_TRANSFER.with(|c|c.borrow_mut().take());}}
    let _reset=Reset;
    unsafe{shell_transfer_with(0,paths,dest,moving,resolver)}
}
unsafe extern "system" fn copy_callback(total:i64,done:i64,_stream_size:i64,_stream_done:i64,_stream:u32,_reason:u32,_source:H,_target:H,data:*mut c_void)->u32{
    if data.is_null(){return 0;}
    let progress=&mut *data.cast::<crate::dialog::CopyProgress>();
    if progress.update(total.max(0)as u64,done.max(0)as u64){0}else{1}
}
fn copy_temp(h:H,source:&Path,temp:&Path,size:u64)->std::io::Result<()>{unsafe{
    if let Some(control)=transfer_control(){
        if !control.wait(){return Err(std::io::Error::from_raw_os_error(1223));}
        {let mut p=control.progress.lock().unwrap();p.name=source.file_name().unwrap_or(source.as_os_str()).to_string_lossy().into_owned();p.total=size;p.done=0;p.speed=0.0;}
        let mut state=QueueCopy{control,last:std::time::Instant::now(),last_bytes:0};
        let rc=CopyFileExW(pathw(source).as_ptr(),pathw(temp).as_ptr(),Some(queued_copy_callback),(&mut state as *mut QueueCopy).cast(),null_mut(),1);
        return if rc==0{Err(std::io::Error::last_os_error())}else{Ok(())};
    }
    let mut progress=crate::dialog::CopyProgress::new(h,source,size);
    let (cb,data)=match progress.as_mut(){Some(p)=>(Some(copy_callback as unsafe extern "system" fn(i64,i64,i64,i64,u32,u32,H,H,*mut c_void)->u32),(p as *mut crate::dialog::CopyProgress).cast()),None=>(None,null_mut())};
    let rc=CopyFileExW(pathw(source).as_ptr(),pathw(temp).as_ptr(),cb,data,null_mut(),1);
    // Read last error before closing the progress window.
    if rc==0{Err(std::io::Error::last_os_error())}else{Ok(())}
}}
fn copy_error(e:std::io::Error)->String{
    if matches!(e.raw_os_error(),Some(995|1223|1235)){"Operation canceled; current file was not published. Earlier items may already have been processed.".into()}else{format!("Copy failed: {e}")}
}
fn staged_replace(h:H,source:&Path,target:&Path,from:FileSnapshot,to:FileSnapshot,moving:bool)->Result<(),String>{
    use std::sync::atomic::{AtomicU64,Ordering};
    static SERIAL:AtomicU64=AtomicU64::new(0);
    let dir=target.parent().ok_or("Destination has no parent directory.")?;
    let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let temp=dir.join(format!(".aurora-transfer-{}-{}-{}.tmp",std::process::id(),now,SERIAL.fetch_add(1,Ordering::Relaxed)));
    // Copy to a unique sibling first. Never write over the existing target until the copy succeeds.
    if let Err(e)=copy_temp(h,source,&temp,from.0){
        // Do not remove a pre-existing file in the extremely unlikely event of a name collision.
        if !matches!(e.raw_os_error(),Some(80|183)){let _=std::fs::remove_file(&temp);}
        return Err(copy_error(e));
    }
    let result=transfer_checkpoint().and_then(|()|verify_replacement(source,target,from,to)).and_then(|()|win_move(&temp,target,true).map_err(|e|format!("Cannot replace destination: {e}")));
    if let Err(e)=result{let _=std::fs::remove_file(&temp);return Err(e);}
    if moving {
        if file_snapshot(source)!=Some(from){return Err("Destination copied; source changed and was not removed.".into());}
        std::fs::remove_file(source).map_err(|e|format!("Destination copied; source retained because deletion failed: {e}"))?;
    }
    Ok(())
}
fn replace_regular(h:H,source:&Path,target:&Path,from:FileSnapshot,to:FileSnapshot,moving:bool)->Result<(),String>{
    transfer_checkpoint()?;
    verify_replacement(source,target,from,to)?;
    if moving {
        match win_move(source,target,true){
            Ok(())=>return Ok(()),
            Err(e) if e.raw_os_error()==Some(17)=>{}, // ERROR_NOT_SAME_DEVICE
            Err(e)=>return Err(format!("Move failed: {e}")),
        }
    }
    staged_replace(h,source,target,from,to,moving)
}
// Preflight every top-level item before changing any files. Reject aliases and
// reparse points rather than following them into unrelated directory trees.
fn same_identity(a:&Path,b:&Path)->bool{
    file_identity(a).zip(file_identity(b)).is_some_and(|(a,b)|a==b)
}
fn plain_metadata(path:&Path)->Result<std::fs::Metadata,String>{
    use std::os::windows::fs::MetadataExt;
    let m=std::fs::symlink_metadata(path).map_err(|e|format!("Cannot inspect {}: {e}",path.display()))?;
    if m.file_attributes()&0x400!=0{return Err(format!("Links, junctions and other reparse points require a separate transfer: {}",path.display()));}
    Ok(m)
}
fn existing_metadata(path:&Path)->Result<Option<std::fs::Metadata>,String>{
    match std::fs::symlink_metadata(path){
        Ok(_)=>plain_metadata(path).map(Some),
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(None),
        Err(e)=>Err(format!("Cannot inspect {}: {e}",path.display())),
    }
}
fn validate_transfer(source:&Path,dest:&Path)->Result<(),String>{
    let meta=plain_metadata(source)?;
    let into=std::fs::canonicalize(dest).map_err(|e|format!("Cannot resolve destination: {e}"))?;
    let from=std::fs::canonicalize(source).map_err(|e|format!("Cannot resolve source: {e}"))?;
    let name=source.file_name().ok_or("Cannot transfer an item without a file name.")?;
    let target=dest.join(name);
    if !valid_shell_path(&target){return Err("Destination path is too long or invalid.".into());}
    if meta.is_dir()&&(into.starts_with(&from)||into.ancestors().any(|p|same_identity(&from,p))){
        return Err("Cannot copy or move a folder into itself or a subfolder.".into());
    }
    if existing_metadata(&target)?.is_some(){
        let resolved=std::fs::canonicalize(&target).map_err(|e|format!("Cannot resolve existing destination: {e}"))?;
        // Same-item conflicts are safe to handle with Keep both / Skip / Cancel.
        if resolved==from||same_identity(source,&target){return Ok(());}
        if meta.is_dir()&&(from.starts_with(&resolved)||from.ancestors().any(|p|same_identity(&resolved,p))){return Err("Cannot merge a folder with its own ancestor.".into());}
    }
    Ok(())
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)] enum TransferResult{Done,Skipped,Canceled}
// Stage new files too: a failed copy must not leave a partial final file or
// overwrite a target created by another process during the transfer.
fn copy_new_regular(h:H,source:&Path,target:&Path,moving:bool)->Result<(),String>{
    use std::sync::atomic::{AtomicU64,Ordering};
    static SERIAL:AtomicU64=AtomicU64::new(0);
    let from=file_snapshot(source).ok_or("Cannot safely inspect incoming file.")?;
    let dir=target.parent().ok_or("Destination has no parent directory.")?;
    let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let temp=dir.join(format!(".aurora-new-{}-{}-{}.tmp",std::process::id(),now,SERIAL.fetch_add(1,Ordering::Relaxed)));
    if let Err(e)=copy_temp(h,source,&temp,from.0){
        if !matches!(e.raw_os_error(),Some(80|183)){let _=std::fs::remove_file(&temp);}
        return Err(copy_error(e));
    }
    if let Err(e)=transfer_checkpoint(){let _=std::fs::remove_file(&temp);return Err(e);}
    if file_snapshot(source)!=Some(from){let _=std::fs::remove_file(&temp);return Err("Source changed during copy; destination not published.".into());}
    if let Err(e)=win_move(&temp,target,false){let _=std::fs::remove_file(&temp);return Err(format!("Cannot publish copied file: {e}"));}
    if moving{
        if file_snapshot(source)!=Some(from){return Err("Destination copied; source changed and was retained.".into());}
        std::fs::remove_file(source).map_err(|e|format!("Destination copied; source retained because deletion failed: {e}"))?;
    }
    Ok(())
}
// Choose a free sibling without losing UTF-16 file name characters. A later
// race is handled by the non-replacing publication/create operations.
fn unique_target(target:&Path,is_dir:bool)->Result<PathBuf,String>{
    use std::ffi::OsString;
    let name=target.file_name().ok_or("Missing destination file name.")?;
    let stem=if is_dir{name}else{target.file_stem().unwrap_or(name)};
    let ext=if is_dir{None}else{target.extension()};
    for n in 1..=10_000{
        let mut next=OsString::from(stem);next.push(format!(" ({n})"));
        if let Some(ext)=ext{next.push(".");next.push(ext);}
        let candidate=target.with_file_name(next);
        if !valid_shell_path(&candidate){return Err("Copy name exceeds supported path length.".into());}
        match std::fs::symlink_metadata(&candidate){
            Ok(_)=>{},
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(candidate),
            Err(e)=>return Err(format!("Cannot inspect {}: {e}",candidate.display())),
        }
    }
    Err("No free copy name found.".into())
}
use crate::dialog::{ConflictChoice,ConflictDecision,ConflictKind};
struct ConflictPolicy<'a>{
    remembered:[Option<ConflictChoice>;5],
    resolver:&'a mut dyn FnMut(ConflictKind,&str)->ConflictDecision,
}
impl ConflictPolicy<'_>{
    fn choose(&mut self,kind:ConflictKind,message:&str)->ConflictChoice{
        if let Some(choice)=self.remembered[kind.index()]{return choice;}
        let decision=(self.resolver)(kind,message);
        // Never allow a remembered replace/merge policy to overwrite the
        // same item, or replace a whole directory with a file.
        if !kind.allows(decision.choice){return ConflictChoice::Cancel;}
        if decision.apply_all&&decision.choice!=ConflictChoice::Cancel{self.remembered[kind.index()]=Some(decision.choice);}
        decision.choice
    }
}
fn same_item(a:&Path,b:&Path)->Result<bool,String>{
    let a_resolved=std::fs::canonicalize(a).map_err(|e|format!("Cannot resolve source: {e}"))?;
    let b_resolved=std::fs::canonicalize(b).map_err(|e|format!("Cannot resolve destination: {e}"))?;
    Ok(a_resolved==b_resolved||same_identity(a,b))
}
unsafe fn transfer_item(h:H,source:&Path,target:&Path,moving:bool,depth:usize,policy:&mut ConflictPolicy<'_>)->Result<TransferResult,String>{
    transfer_checkpoint()?;
    if let Some(c)=transfer_control(){let mut p=c.progress.lock().unwrap();p.name=source.file_name().unwrap_or(source.as_os_str()).to_string_lossy().into_owned();p.total=0;p.done=0;p.speed=0.0;}
    if depth>128||!valid_shell_path(source)||!valid_shell_path(target){return Err("Transfer exceeds supported directory depth or path length.".into());}
    let meta=plain_metadata(source)?;
    if !meta.is_dir()&&!meta.is_file(){return Err("Unsupported filesystem item.".into());}
    let mut target=target.to_path_buf();
    let mut existing=existing_metadata(&target)?;
    if let Some(ref m)=existing{
        let identical=same_item(source,&target)?;
        let kind=if identical{if moving{ConflictKind::SameMove}else{ConflictKind::SameCopy}}
            else if meta.is_dir()!=m.is_dir(){ConflictKind::TypeMismatch}
            else if meta.is_dir(){ConflictKind::Folder}else{ConflictKind::File};
        // Snapshots taken before showing the dialog, not after user consent.
        let snapshots=if kind==ConflictKind::File{
            Some((file_snapshot(source).ok_or("Cannot safely inspect incoming file.")?,file_snapshot(&target).ok_or("Cannot safely inspect existing file.")?))
        }else{None};
        let source_id=file_identity(source).ok_or("Cannot identify source item.")?;
        let target_id=file_identity(&target).ok_or("Cannot identify destination item.")?;
        let message=match kind{
            ConflictKind::SameCopy=>format!("Source and destination are the same item. Keep both creates a separate copy with a new name.\n\n{}",source.display()),
            ConflictKind::SameMove=>format!("Source and destination refer to the same item. Moving it is unnecessary.\n\n{}",source.display()),
            ConflictKind::Folder=>format!("Merge these folders? Existing files need separate confirmation.\n\nIncoming: {}\nModified: {}\n\nExisting: {}\nModified: {}",source.display(),date(meta.modified().ok()),target.display(),date(m.modified().ok())),
            ConflictKind::TypeMismatch=>format!("A file and a folder have the same name. Keep both creates a new name; neither item will be replaced.\n\nIncoming: {}\n\nExisting: {}",source.display(),target.display()),
            ConflictKind::File=>format!("A file with this name already exists.\n\nIncoming: {} bytes · {}\n{}\n\nExisting: {} bytes · {}\n{}",meta.len(),date(meta.modified().ok()),source.display(),m.len(),date(m.modified().ok()),target.display()),
        };
        let choice=policy.choose(kind,&message);
        transfer_checkpoint()?;
        match choice{
            ConflictChoice::Cancel=>return Ok(TransferResult::Canceled),
            ConflictChoice::Skip=>return Ok(TransferResult::Skipped),
            ConflictChoice::KeepBoth=>{
                if file_identity(source)!=Some(source_id){return Err("Source changed during confirmation.".into());}
                target=unique_target(&target,meta.is_dir())?;
                existing=None;
            },
            ConflictChoice::Replace=>{
                let (from,to)=snapshots.ok_or("Replacement is not valid for this conflict.")?;
                replace_regular(h,source,&target,from,to,moving)?;
                return Ok(TransferResult::Done);
            },
            ConflictChoice::Merge=>{
                if kind!=ConflictKind::Folder||file_identity(source)!=Some(source_id)||file_identity(&target)!=Some(target_id){return Err("Directory identity changed during confirmation; merge canceled.".into());}
            },
        }
    }
    if meta.is_dir(){
        if existing.is_none(){
            // Validate the parent again before creating or moving a folder.
            // This also protects Keep both from recursion into the source tree.
            let parent=target.parent().ok_or("Destination has no parent.")?;
            let from=std::fs::canonicalize(source).map_err(|e|e.to_string())?;
            let into=std::fs::canonicalize(parent).map_err(|e|e.to_string())?;
            if into.starts_with(&from)||into.ancestors().any(|p|same_identity(source,p)){return Err("Cannot copy or move a folder into itself or a subfolder.".into());}
            if moving{match win_move(source,&target,false){Ok(())=>return Ok(TransferResult::Done),Err(e) if e.raw_os_error()==Some(17)=>{},Err(e)=>return Err(format!("Move failed: {e}"))}}
            std::fs::create_dir(&target).map_err(|e|format!("Cannot create {}: {e}",target.display()))?;
        }
        // Never follow a newly introduced junction or merge overlapping trees.
        if !plain_metadata(&target)?.is_dir(){return Err("Destination directory changed.".into());}
        let from=std::fs::canonicalize(source).map_err(|e|e.to_string())?;
        let into=std::fs::canonicalize(&target).map_err(|e|e.to_string())?;
        if into.starts_with(&from)||from.starts_with(&into)||into.ancestors().any(|p|same_identity(source,p))||from.ancestors().any(|p|same_identity(&target,p)){return Err("Source and destination directory trees overlap.".into());}
        let children=std::fs::read_dir(source).map_err(|e|e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
        let mut result=TransferResult::Done;
        for child in children{
            match transfer_item(h,&child.path(),&target.join(child.file_name()),moving,depth+1,policy)?{
                TransferResult::Done=>{},TransferResult::Skipped=>result=TransferResult::Skipped,
                TransferResult::Canceled=>return Ok(TransferResult::Canceled),
            }
        }
        // Never recursively delete the source. Only remove empty folders after
        // all children have moved, leaving skipped/canceled source files intact.
        transfer_checkpoint()?;
        if moving&&result==TransferResult::Done{std::fs::remove_dir(source).map_err(|e|format!("Files moved; source folder retained: {e}"))?;}
        return Ok(result);
    }
    // The only file cases reaching here are a new destination or Keep both.
    // Both use a non-replacing move or staged copy, even if a target appears.
    if moving{match win_move(source,&target,false){Ok(())=>return Ok(TransferResult::Done),Err(e) if e.raw_os_error()==Some(17)=>{},Err(e)=>return Err(format!("Move failed: {e}"))}}
    copy_new_regular(h,source,&target,moving)?;
    Ok(TransferResult::Done)
}
/// All in-app copy/move operations use Aurora dialogs, never Shell UI.
pub unsafe fn shell_transfer(h:H,paths:&[PathBuf],dest:&Path,moving:bool)->Result<bool,String>{
    shell_transfer_with(h,paths,dest,moving,&mut |kind,message|crate::dialog::resolve_conflict(h,kind,message))
}
unsafe fn shell_transfer_with(h:H,paths:&[PathBuf],dest:&Path,moving:bool,resolver:&mut dyn FnMut(ConflictKind,&str)->ConflictDecision)->Result<bool,String>{
    if paths.iter().any(|p|!valid_shell_path(p))||!valid_shell_path(dest){return Err("This version does not modify long, wildcard or relative paths.".into());}
    if !plain_metadata(dest)?.is_dir(){return Err("Destination is not a regular folder.".into());}
    for source in paths{transfer_checkpoint()?;validate_transfer(source,dest)?;}
    let mut policy=ConflictPolicy{remembered:[None;5],resolver};
    let mut complete=true;
    for (index,source) in paths.iter().enumerate(){
        transfer_checkpoint()?;
        if let Some(c)=transfer_control(){let mut p=c.progress.lock().unwrap();p.item=index+1;p.items=paths.len();}
        let target=dest.join(source.file_name().ok_or("Missing file name.")?);
        match transfer_item(h,source,&target,moving,0,&mut policy)?{
            TransferResult::Done=>{},TransferResult::Skipped=>complete=false,TransferResult::Canceled=>return Ok(false),
        }
    }
    Ok(complete)
}
#[cfg(test)] mod unified_transfer_tests{
    use super::*;
    use ConflictChoice::*;
    struct Cleanup(PathBuf);impl Drop for Cleanup{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn root()->Cleanup{
        let root=std::env::temp_dir().join(format!("aurora-conflicts-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&root).unwrap();Cleanup(root)
    }
    fn decision(choice:ConflictChoice,apply_all:bool)->ConflictDecision{ConflictDecision{choice,apply_all}}
    fn run(paths:&[PathBuf],dest:&Path,moving:bool,f:&mut dyn FnMut(ConflictKind,&str)->ConflictDecision)->Result<bool,String>{unsafe{shell_transfer_with(0,paths,dest,moving,f)}}
    #[test] fn queued_copy_and_cancel_preserve_files(){
        let tmp=root();let src=tmp.0.join("src");let dst=tmp.0.join("dst");std::fs::create_dir(&src).unwrap();std::fs::create_dir(&dst).unwrap();
        let f=src.join("a.txt");std::fs::write(&f,b"new").unwrap();
        let c=std::sync::Arc::new(TransferControl::new());
        assert!(queued_transfer(std::slice::from_ref(&f),&dst,false,c.clone(),&mut |_,_|panic!("unexpected conflict")).unwrap());
        assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(),b"new");assert!(f.exists());
        c.cancel();assert!(queued_transfer(std::slice::from_ref(&f),&dst,true,c,&mut |_,_|panic!("canceled before conflict")).is_err());
        assert_eq!(std::fs::read(&f).unwrap(),b"new");assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(),b"new");
    }
    #[test] fn same_file_and_directory_keep_both_and_overlap_rejected(){
        let tmp=root();let root=&tmp.0;let src=root.join("src");let child=src.join("child");let dst=root.join("dst");let dst2=root.join("dst2");
        std::fs::create_dir_all(&child).unwrap();std::fs::create_dir(&dst).unwrap();std::fs::create_dir(&dst2).unwrap();
        let f=child.join("keep.txt");std::fs::write(&f,b"keep").unwrap();std::fs::write(child.join("keep (1).txt"),b"existing").unwrap();
        let mut keep=|kind,_:&str|{assert_eq!(kind,ConflictKind::SameCopy);decision(KeepBoth,false)};
        assert!(run(std::slice::from_ref(&f),&child,false,&mut keep).unwrap());
        assert_eq!(std::fs::read(child.join("keep (2).txt")).unwrap(),b"keep");assert_eq!(std::fs::read(&f).unwrap(),b"keep");
        assert_eq!(std::fs::read(child.join("keep (1).txt")).unwrap(),b"existing");
        assert!(run(std::slice::from_ref(&src),root,false,&mut keep).unwrap());
        assert_eq!(std::fs::read(root.join("src (1)/child/keep.txt")).unwrap(),b"keep");
        assert!(run(std::slice::from_ref(&src),&child,true,&mut |_,_|panic!("must reject before dialog")).is_err());
        assert!(run(std::slice::from_ref(&src),&child,false,&mut |_,_|panic!("must reject before dialog")).is_err());
        assert!(!run(std::slice::from_ref(&f),&child,true,&mut |k,_|{assert_eq!(k,ConflictKind::SameMove);decision(Skip,false)}).unwrap());
        assert!(f.exists());
        assert!(run(std::slice::from_ref(&src),&dst,false,&mut |_,_|panic!("unexpected conflict")).unwrap());
        assert_eq!(std::fs::read(dst.join("src/child/keep.txt")).unwrap(),b"keep");
        assert!(run(std::slice::from_ref(&src),&dst2,true,&mut |_,_|panic!("unexpected conflict")).unwrap());
        assert!(!src.exists());assert_eq!(std::fs::read(dst2.join("src/child/keep.txt")).unwrap(),b"keep");
    }
    #[test] fn merge_and_apply_all_are_scoped_and_preserve_originals(){
        let tmp=root();let src=tmp.0.join("src");let dst=tmp.0.join("dst");let folder=src.join("album");let target=dst.join("album");
        std::fs::create_dir_all(&folder).unwrap();std::fs::create_dir_all(&target).unwrap();
        for name in ["a.txt","b.txt"]{std::fs::write(folder.join(name),b"new").unwrap();std::fs::write(target.join(name),b"old").unwrap();}
        std::fs::write(target.join("existing.txt"),b"untouched").unwrap();
        let mut calls=Vec::new();
        assert!(run(std::slice::from_ref(&folder),&dst,false,&mut |kind,_|{calls.push(kind);decision(if kind==ConflictKind::Folder{Merge}else{KeepBoth},true)}).unwrap());
        assert_eq!(calls,vec![ConflictKind::Folder,ConflictKind::File]);
        for stem in ["a","b"]{assert_eq!(std::fs::read(target.join(format!("{stem}.txt"))).unwrap(),b"old");assert_eq!(std::fs::read(target.join(format!("{stem} (1).txt"))).unwrap(),b"new");}
        assert_eq!(std::fs::read(target.join("existing.txt")).unwrap(),b"untouched");
        // A fresh operation does not remember choices from the previous one.
        assert!(run(std::slice::from_ref(&folder),&dst,false,&mut |kind,_|{assert_eq!(kind,ConflictKind::Folder);decision(KeepBoth,false)}).unwrap());
        assert_eq!(std::fs::read(dst.join("album (1)/a.txt")).unwrap(),b"new");
    }
    #[test] fn replace_skip_cancel_and_mismatched_types(){
        let tmp=root();let src=tmp.0.join("src");let dst=tmp.0.join("dst");std::fs::create_dir(&src).unwrap();std::fs::create_dir(&dst).unwrap();
        let f=src.join("a.txt");let g=src.join("b.txt");std::fs::write(&f,b"new").unwrap();std::fs::write(&g,b"next").unwrap();std::fs::write(dst.join("a.txt"),b"old").unwrap();
        assert!(!run(&[f.clone(),g.clone()],&dst,false,&mut |_,_|decision(Cancel,true)).unwrap());assert!(!dst.join("b.txt").exists());
        assert!(!run(&[f.clone(),g.clone()],&dst,false,&mut |_,_|decision(Skip,false)).unwrap());assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(),b"old");assert_eq!(std::fs::read(dst.join("b.txt")).unwrap(),b"next");
        assert!(run(std::slice::from_ref(&f),&dst,true,&mut |kind,_|{assert_eq!(kind,ConflictKind::File);decision(Replace,false)}).unwrap());assert!(!f.exists());assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(),b"new");
        let folder=src.join("a.txt");std::fs::create_dir(&folder).unwrap();std::fs::write(folder.join("child"),b"folder").unwrap();
        assert!(run(std::slice::from_ref(&folder),&dst,true,&mut |kind,_|{assert_eq!(kind,ConflictKind::TypeMismatch);decision(KeepBoth,false)}).unwrap());
        assert_eq!(std::fs::read(dst.join("a.txt (1)/child")).unwrap(),b"folder");assert_eq!(std::fs::read(dst.join("a.txt")).unwrap(),b"new");assert!(!folder.exists());
    }
    #[test] fn keep_both_move_and_same_item_never_replace(){
        let tmp=root();let src=tmp.0.join("src");let dst=tmp.0.join("dst");std::fs::create_dir(&src).unwrap();std::fs::create_dir(&dst).unwrap();
        let f=src.join("a.mp4");std::fs::write(&f,b"new").unwrap();std::fs::write(dst.join("a.mp4"),b"old").unwrap();
        // Invalid decisions are treated as cancellation, not replacement.
        assert!(!run(std::slice::from_ref(&f),&src,false,&mut |_,_|decision(Replace,true)).unwrap());
        assert_eq!(std::fs::read(&f).unwrap(),b"new");
        assert!(run(std::slice::from_ref(&f),&dst,true,&mut |k,_|{assert_eq!(k,ConflictKind::File);decision(KeepBoth,false)}).unwrap());
        assert!(!f.exists());assert_eq!(std::fs::read(dst.join("a.mp4")).unwrap(),b"old");assert_eq!(std::fs::read(dst.join("a (1).mp4")).unwrap(),b"new");
    }
    #[test] fn skipped_nested_move_does_not_remove_source_folder(){
        let tmp=root();let src=tmp.0.join("src");let dst=tmp.0.join("dst");let folder=src.join("album");let target=dst.join("album");std::fs::create_dir_all(&folder).unwrap();std::fs::create_dir_all(&target).unwrap();
        std::fs::write(folder.join("keep"),b"incoming").unwrap();std::fs::write(target.join("keep"),b"existing").unwrap();std::fs::write(folder.join("move"),b"move").unwrap();
        assert!(!run(std::slice::from_ref(&folder),&dst,true,&mut |k,_|decision(if k==ConflictKind::Folder{Merge}else{Skip},true)).unwrap());
        assert_eq!(std::fs::read(folder.join("keep")).unwrap(),b"incoming");assert_eq!(std::fs::read(target.join("keep")).unwrap(),b"existing");assert!(!folder.join("move").exists());assert_eq!(std::fs::read(target.join("move")).unwrap(),b"move");
    }
}
// Keep existing menu construction/command IDs; render its entries in Aurora's
// own compact popup rather than Windows' light TrackPopupMenu surface.
#[link(name="user32")] extern "system" {
    fn GetMenuItemCount(menu:H)->i32;
    fn GetMenuItemID(menu:H,pos:i32)->u32;
    fn GetMenuState(menu:H,item:u32,flags:u32)->u32;
    fn GetMenuStringW(menu:H,item:u32,text:*mut u16,max:i32,flags:u32)->i32;
}
pub unsafe fn TrackPopupMenu(m:H,_flags:u32,x:i32,y:i32,_res:i32,h:H,_r:*const Rect)->i32{
    let count=GetMenuItemCount(m);if count<=0{return 0;}
    let mut entries=Vec::new();
    for i in 0..count{
        let flags=GetMenuState(m,i as u32,0x400);let id=GetMenuItemID(m,i);
        let mut buf=[0u16;2048];let n=GetMenuStringW(m,i as u32,buf.as_mut_ptr(),buf.len() as i32,0x400).max(0) as usize;
        let label=String::from_utf16_lossy(&buf[..n.min(buf.len())]).replace("&&","&");
        if flags==u32::MAX{continue;}
        entries.push(crate::dialog::MenuEntry{id:if flags&0x800!=0||id==u32::MAX{0}else{id as i32},label,enabled:flags&0x803==0&&id!=0&&id!=u32::MAX,checked:flags&8!=0});
    }
    crate::dialog::show_menu(h,entries,Point{x,y})
}
pub unsafe fn read_drop(h:H)->Vec<PathBuf>{let n=DragQueryFileW(h,u32::MAX,null_mut(),0).min(100000);(0..n).filter_map(|i|{let len=DragQueryFileW(h,i,null_mut(),0);if len==0||len>32767{return None;}let mut v=vec![0;len as usize+1];let copied=DragQueryFileW(h,i,v.as_mut_ptr(),len+1);if copied==0{return None;}v.truncate(copied as usize);Some(PathBuf::from(std::ffi::OsString::from_wide(&v)))}).collect()}
unsafe fn alloc_copy(bytes:&[u8])->H{let h=GlobalAlloc(0x42,bytes.len());if h==0{return 0;}let p=GlobalLock(h);if p.is_null(){GlobalFree(h);return 0;}std::ptr::copy_nonoverlapping(bytes.as_ptr(),p.cast(),bytes.len());GlobalUnlock(h);h}
pub unsafe fn clip_write(h:H,paths:&[PathBuf],cut:bool)->Result<(),String>{if paths.is_empty(){return Ok(());}let mut data=vec![0u8;20];data[0..4].copy_from_slice(&20u32.to_le_bytes());data[16..20].copy_from_slice(&1u32.to_le_bytes());for p in paths{for c in pathw(p){data.extend(c.to_le_bytes());}}data.extend([0,0]);let a=alloc_copy(&data);let b=alloc_copy(&(if cut{2u32}else{1u32}).to_le_bytes());if a==0||b==0{if a!=0{GlobalFree(a);}if b!=0{GlobalFree(b);}return Err("Clipboard allocation failed".into());}if OpenClipboard(h)==0{GlobalFree(a);GlobalFree(b);return Err("Clipboard busy".into());}if EmptyClipboard()==0{CloseClipboard();GlobalFree(a);GlobalFree(b);return Err("Clipboard busy".into());}let fmt=RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());let ok=SetClipboardData(15,a)!=0;if !ok{GlobalFree(a);}let effect=ok&&fmt!=0&&SetClipboardData(fmt,b)!=0;if !effect{GlobalFree(b);}CloseClipboard();if !ok||!effect{Err("Clipboard update incomplete; retry.".into())}else{Ok(())}}
pub unsafe fn clip_read(h:H)->(Vec<PathBuf>,bool,u32){if OpenClipboard(h)==0{return(vec![],false,0);}let seq=GetClipboardSequenceNumber();let d=GetClipboardData(15);let paths=if d!=0{read_drop(d)}else{vec![]};let f=RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());let e=GetClipboardData(f);let mut cut=false;if e!=0&&GlobalSize(e)>=4{let p=GlobalLock(e);if !p.is_null(){cut=std::ptr::read_unaligned(p.cast::<u32>())&2!=0;GlobalUnlock(e);}}CloseClipboard();(paths,cut,seq)}
pub unsafe fn clip_clear_if(h:H,seq:u32){if seq!=0&&OpenClipboard(h)!=0{if GetClipboardSequenceNumber()==seq{EmptyClipboard();}CloseClipboard();}}
pub unsafe fn thumbnail_sized(path:&Path,size:i32)->H{let iid=Guid{a:0xbcc18b79,b:0xba16,c:0x442f,d:[0x80,0xc4,0x8a,0x59,0xc3,0x0c,0x46,0x3b]};let mut o:*mut Factory=null_mut();let hr=SHCreateItemFromParsingName(pathw(path).as_ptr(),null_mut(),&iid,&mut o);if hr<0||o.is_null(){return 0;}let vt=&*(*o).vt;let mut bmp=0;let r=(vt.get)(o,Size{cx:size,cy:size},0x8,&mut bmp);(vt.release)(o);if r<0{if bmp!=0{DeleteObject(bmp);}0}else{bmp}}
pub unsafe fn date(t:Option<std::time::SystemTime>)->String{let Some(d)=t.and_then(|t|t.duration_since(std::time::UNIX_EPOCH).ok())else{return "—".into();};let n=(d.as_secs()+11644473600)*10000000+d.subsec_nanos() as u64/100;let a=FileTime{lo:n as u32,hi:(n>>32) as u32};let mut b=FileTime{lo:0,hi:0};let mut s=SysTime::default();if FileTimeToLocalFileTime(&a,&mut b)==0||FileTimeToSystemTime(&b,&mut s)==0{return "—".into();}format!("{:02}.{:02}.{:04} {:02}:{:02}",s.day,s.month,s.year,s.hour,s.minute)}

#[cfg(all(test,target_pointer_width="64"))] mod abi_tests{use super::*;#[test]fn windows_struct_layouts(){assert_eq!(std::mem::size_of::<FileOp>(),56);assert_eq!(std::mem::offset_of!(FileOp,flags),32);assert_eq!(std::mem::offset_of!(FileOp,aborted),36);assert_eq!(std::mem::size_of::<WndClass>(),72);assert_eq!(std::mem::size_of::<Paint>(),72);assert_eq!(std::mem::size_of::<Msg>(),48);assert_eq!(std::mem::size_of::<Bitmap>(),32);}}

#[link(name="user32")] extern "system"{pub fn GetFocus()->H;fn GetDC(h:H)->H;fn ReleaseDC(h:H,dc:H)->i32;pub fn SetWindowTextW(h:H,text:*const u16)->i32;}
#[link(name="gdi32")] extern "system"{fn GetTextFaceW(dc:H,n:i32,s:*mut u16)->i32;}
#[link(name="kernel32")] extern "system"{fn LoadLibraryW(name:*const u16)->H;}
pub unsafe fn choose_font(dpi:i32)->H{let dc=GetDC(0);let mut result=0;for face in ["Segoe UI Variable Text","Segoe UI","Inter","Arial","Consolas"]{let f=CreateFontW(-(17*dpi+48)/96,0,0,0,400,0,0,0,1,0,0,5,0,wide(face).as_ptr());if f==0{continue;}if dc==0||face=="Consolas"{result=f;break;}let old=SelectObject(dc,f);let mut b=[0u16;64];let n=GetTextFaceW(dc,64,b.as_mut_ptr());SelectObject(dc,old);let len=b.iter().position(|&c|c==0).unwrap_or(b.len());if n>0&&String::from_utf16_lossy(&b[..len]).eq_ignore_ascii_case(face){result=f;break;}DeleteObject(f);}if dc!=0{ReleaseDC(0,dc);}result}
pub unsafe fn draw_bitmap(dc:H,bmp:H,r:Rect,upscale:bool){if bmp==0||r.w()<=0||r.h()<=0{return;}let mut b:Bitmap=std::mem::zeroed();if GetObjectW(bmp,std::mem::size_of::<Bitmap>() as i32,(&mut b as *mut Bitmap).cast())==0||b.width<=0||b.height<=0{return;}let mut scale=(r.w() as f64/b.width as f64).min(r.h() as f64/b.height as f64);if !upscale{scale=scale.min(1.0);}let w=(b.width as f64*scale).max(1.) as i32;let h=(b.height as f64*scale).max(1.) as i32;let mem=CreateCompatibleDC(dc);if mem==0{return;}let old=SelectObject(mem,bmp);SetStretchBltMode(dc,4);StretchBlt(dc,r.left+(r.w()-w)/2,r.top+(r.h()-h)/2,w,h,mem,0,0,b.width,b.height,0x00cc0020);SelectObject(mem,old);DeleteDC(mem);}
#[repr(C)] struct GdiStartup{version:u32,debug:usize,no_thread:i32,no_codecs:i32}
#[link(name="gdiplus")] extern "system"{fn GdiplusStartup(token:*mut usize,input:*const GdiStartup,out:*mut c_void)->i32;fn GdiplusShutdown(token:usize);fn GdipCreateBitmapFromFile(path:*const u16,bmp:*mut H)->i32;fn GdipGetImageWidth(img:H,w:*mut u32)->i32;fn GdipGetImageHeight(img:H,h:*mut u32)->i32;fn GdipCreateBitmapFromScan0(w:i32,h:i32,stride:i32,format:i32,scan:*mut u8,bmp:*mut H)->i32;fn GdipGetImageGraphicsContext(img:H,g:*mut H)->i32;fn GdipGraphicsClear(g:H,c:u32)->i32;fn GdipSetInterpolationMode(g:H,mode:i32)->i32;fn GdipDrawImageRectI(g:H,img:H,x:i32,y:i32,w:i32,h:i32)->i32;fn GdipDeleteGraphics(g:H)->i32;fn GdipCreateHBITMAPFromBitmap(img:H,bmp:*mut H,bg:u32)->i32;fn GdipDisposeImage(img:H)->i32;}
/// Read image dimensions using the existing Windows codec backend.
pub(crate) unsafe fn image_dimensions(path:&Path)->Option<(u32,u32)>{
    let mut token=0;let input=GdiStartup{version:1,debug:0,no_thread:0,no_codecs:1};
    if GdiplusStartup(&mut token,&input,null_mut())!=0{return None;}
    let mut image=0;let mut w=0;let mut h=0;
    let ok=GdipCreateBitmapFromFile(pathw(path).as_ptr(),&mut image)==0&&image!=0&&GdipGetImageWidth(image,&mut w)==0&&GdipGetImageHeight(image,&mut h)==0&&w>0&&h>0;
    if image!=0{GdipDisposeImage(image);}GdiplusShutdown(token);
    if ok{Some((w,h))}else{None}
}
/// Decode with Windows GDI+ and bound the returned bitmap to 4096 pixels per side.
/// Unsupported codecs fall back to the Shell image factory in the caller.
pub unsafe fn decode_image(path:&Path,limit:i32)->H{let mut token=0;let input=GdiStartup{version:1,debug:0,no_thread:0,no_codecs:1};if GdiplusStartup(&mut token,&input,null_mut())!=0{return 0;}let mut source=0;let mut out=0;let mut result=0;let mut g=0;if GdipCreateBitmapFromFile(pathw(path).as_ptr(),&mut source)==0&&source!=0{let mut w=0;let mut h=0;if GdipGetImageWidth(source,&mut w)==0&&GdipGetImageHeight(source,&mut h)==0&&w>0&&h>0&&(w as u64)*(h as u64)<=100_000_000{let scale=(limit as f64/w.max(h) as f64).min(1.0);let x=(w as f64*scale).max(1.0) as i32;let y=(h as f64*scale).max(1.0) as i32;if GdipCreateBitmapFromScan0(x,y,0,0x26200a,null_mut(),&mut out)==0&&out!=0&&GdipGetImageGraphicsContext(out,&mut g)==0&&g!=0{GdipGraphicsClear(g,0xff0e0e0e);GdipSetInterpolationMode(g,7);if GdipDrawImageRectI(g,source,0,0,x,y)==0&&GdipCreateHBITMAPFromBitmap(out,&mut result,0xff0e0e0e)!=0{if result!=0{DeleteObject(result);result=0;}}}}}if g!=0{GdipDeleteGraphics(g);}if out!=0{GdipDisposeImage(out);}if source!=0{GdipDisposeImage(source);}GdiplusShutdown(token);result}

#[link(name="gdi32")] extern "system" {fn GetTextExtentPoint32W(dc:H,s:*const u16,n:i32,size:*mut Size)->i32;}
pub unsafe fn cell_size(hwnd:H,font:H)->(i32,i32){let dc=GetDC(hwnd);if dc==0{return(9,19);}let old=SelectObject(dc,font);let mut s=Size{cx:9,cy:19};GetTextExtentPoint32W(dc,wide("M").as_ptr(),1,&mut s);SelectObject(dc,old);ReleaseDC(hwnd,dc);(s.cx.max(1),s.cy.max(1)+2)}
pub unsafe fn copy_text(hwnd:H,s:&str)->bool{if s.is_empty(){return false;}let bytes:Vec<u8>=wide(s).iter().flat_map(|v|v.to_le_bytes()).collect();let h=alloc_copy(&bytes);if h==0{return false;}if OpenClipboard(hwnd)==0{GlobalFree(h);return false;}let ok=EmptyClipboard()!=0&&SetClipboardData(13,h)!=0;CloseClipboard();if !ok{GlobalFree(h);}ok}

#[link(name="dwmapi")] extern "system" {pub fn DwmSetWindowAttribute(hwnd:H,attribute:u32,value:*const std::ffi::c_void,size:u32)->i32;}

#[link(name="user32")] extern "system" {pub fn GetForegroundWindow()->H;}
#[link(name="dwmapi")] extern "system" {pub fn DwmGetWindowAttribute(hwnd:H,attribute:u32,value:*mut std::ffi::c_void,size:u32)->i32;}

#[cfg(test)]
mod deletion_flag_tests {
    use super::shell_flags;
    #[test] fn recycle_and_permanent_are_distinct() {
        assert_eq!(shell_flags(3,false),0x4040);
        assert_eq!(shell_flags(3,true),0);
        for func in [1,2,4] { assert_eq!(shell_flags(func,false),0x40); assert_eq!(shell_flags(func,true),0x40); }
    }
}

#[cfg(test)] mod optimization_gdi_tests {
 use super::*;
 #[link(name="user32")] extern "system" {fn GetDC(hwnd:H)->H;fn ReleaseDC(hwnd:H,dc:H)->i32;}
 #[link(name="gdi32")] extern "system" {fn GetPixel(dc:H,x:i32,y:i32)->u32;}
 #[test] fn stack_encoding_exact(){for s in ["", "Name", "Привет 世界 😀", "a\0b", &"x".repeat(255), &"ю".repeat(300)]{let mut b=[0;256];if let Some(n)=text_stack(s,&mut b){assert_eq!(&b[..=n],wide(s).as_slice());}else{assert!(s.len()>=256);}}println!("OPT UTF16 EXACT PASS");}
 #[test] fn real_gdi_fill_exact(){unsafe{
  let screen=GetDC(0);assert_ne!(screen,0);let a=CreateCompatibleDC(screen);let b=CreateCompatibleDC(screen);assert_ne!(a,0);assert_ne!(b,0);
  let ab=CreateCompatibleBitmap(screen,48,32);let bb=CreateCompatibleBitmap(screen,48,32);assert_ne!(ab,0);assert_ne!(bb,0);let ao=SelectObject(a,ab);let bo=SelectObject(b,bb);
  let before=SetDCBrushColor(b,color(0x123456));assert_ne!(before,u32::MAX);
  for (r,c) in [(Rect::new(0,0,48,32),0x0e0e0e),(Rect::new(3,5,25,10),0x67e8f9),(Rect::new(15,8,20,20),0x1c3c44)]{let brush=CreateSolidBrush(color(c));assert_ne!(brush,0);assert_ne!(FillRect(a,&r,brush),0);DeleteObject(brush);fill(b,r,c);}
  assert_eq!(SetDCBrushColor(b,before),color(0x123456));
  for y in 0..32{for x in 0..48{let expected=GetPixel(a,x,y);assert_ne!(expected,u32::MAX);assert_eq!(GetPixel(b,x,y),expected);}}
  SelectObject(a,ao);SelectObject(b,bo);DeleteObject(ab);DeleteObject(bb);DeleteDC(a);DeleteDC(b);ReleaseDC(0,screen);
 }println!("OPT GDI PIXEL EXACT PASS");}
 #[test] fn real_gdi_dirty_origin(){unsafe{
  let screen=GetDC(0);assert_ne!(screen,0);let full=CreateCompatibleDC(screen);let dirty=CreateCompatibleDC(screen);let output=CreateCompatibleDC(screen);
  let f=CreateCompatibleBitmap(screen,80,60);let d=CreateCompatibleBitmap(screen,32,24);let o=CreateCompatibleBitmap(screen,80,60);assert!(full!=0&&dirty!=0&&output!=0&&f!=0&&d!=0&&o!=0);
  let fo=SelectObject(full,f);let dd=SelectObject(dirty,d);let oo=SelectObject(output,o);assert_ne!(SetViewportOrgEx(dirty,-16,-12,null_mut()),0);
  for dc in [full,dirty]{fill(dc,Rect::new(0,0,80,60),0x0e0e0e);fill(dc,Rect::new(8,8,36,29),0x67e8f9);let saved=SaveDC(dc);assert_ne!(saved,0);IntersectClipRect(dc,20,15,40,30);fill(dc,Rect::new(0,0,80,60),0x1c3c44);RestoreDC(dc,saved);}
  assert_ne!(BitBlt(output,16,12,32,24,dirty,16,12,0x00cc0020),0);
  for y in 12..36{for x in 16..48{let v=GetPixel(full,x,y);assert_ne!(v,u32::MAX);assert_eq!(GetPixel(output,x,y),v);}}
  SelectObject(full,fo);SelectObject(dirty,dd);SelectObject(output,oo);DeleteObject(f);DeleteObject(d);DeleteObject(o);DeleteDC(full);DeleteDC(dirty);DeleteDC(output);ReleaseDC(0,screen);
 }println!("OPT GDI DIRTY EXACT PASS");}
}

#[cfg(test)] mod dark_transfer_tests {
    use super::*;
    #[test] fn replacement_copy_and_move_preserve_expected_contents(){
        let d=std::env::temp_dir().join(format!("aurora-dark-transfer-{}-{:?}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()));
        std::fs::create_dir(&d).unwrap();
        let a=d.join("source.bin");let b=d.join("target.bin");
        std::fs::write(&a,b"incoming").unwrap();std::fs::write(&b,b"old").unwrap();
        let from=file_snapshot(&a).unwrap();let to=file_snapshot(&b).unwrap();
        replace_regular(0,&a,&b,from,to,false).unwrap();
        assert_eq!(std::fs::read(&a).unwrap(),b"incoming");assert_eq!(std::fs::read(&b).unwrap(),b"incoming");
        assert!(verify_replacement(&a,&b,from,to).is_err());
        std::fs::write(&a,b"move").unwrap();let from=file_snapshot(&a).unwrap();let to=file_snapshot(&b).unwrap();
        replace_regular(0,&a,&b,from,to,true).unwrap();assert!(!a.exists());assert_eq!(std::fs::read(&b).unwrap(),b"move");
        std::fs::remove_dir_all(d).unwrap();
    }
}

// Open With: enumerate the Shell's registered handlers, but render the choice
// with Aurora's own popup. Never change the default association.
type OwPtr = *mut c_void;
#[link(name="shell32")]
extern "system" { fn SHAssocEnumHandlers(ext:*const u16,filter:u32,out:*mut OwPtr)->i32; }
#[link(name="ole32")]
extern "system" { fn CoTaskMemFree(p:*mut c_void); }
unsafe fn ow_slot(p:OwPtr,n:usize)->usize{*(*(p as *const *const usize)).add(n)}
struct OwCom(OwPtr);
impl Drop for OwCom{fn drop(&mut self){if !self.0.is_null(){unsafe{let release:unsafe extern "system" fn(OwPtr)->u32=std::mem::transmute(ow_slot(self.0,2));release(self.0);}}}}
unsafe fn ow_name(p:OwPtr,slot:usize)->Option<String>{
    let f:unsafe extern "system" fn(OwPtr,*mut *mut u16)->i32=std::mem::transmute(ow_slot(p,slot));
    let mut s:*mut u16=null_mut();let hr=f(p,&mut s);
    if s.is_null(){return None;}
    let mut n=0;while n<32768&&*s.add(n)!=0{n+=1;}
    let value=if hr>=0&&n<32768{Some(String::from_utf16_lossy(std::slice::from_raw_parts(s,n)))}else{None};
    CoTaskMemFree(s.cast());value.filter(|s|!s.trim().is_empty())
}
struct OwHandler{label:String,recommended:bool,handler:OwCom}
unsafe fn ow_handlers(path:&Path)->Vec<OwHandler>{
    let Some(ext)=path.extension().filter(|s|!s.is_empty())else{return vec![];};
    let mut ext_w=vec![b'.' as u16];ext_w.extend(ext.encode_wide());ext_w.push(0);
    let mut raw=null_mut();let hr=SHAssocEnumHandlers(ext_w.as_ptr(),0,&mut raw);let en=OwCom(raw);
    if hr<0||en.0.is_null(){return vec![];}
    let next:unsafe extern "system" fn(OwPtr,u32,*mut OwPtr,*mut u32)->i32=std::mem::transmute(ow_slot(en.0,3));
    let mut handlers=Vec::new();
    for _ in 0..512{
        let mut raw=null_mut();let mut count=0;
        let hr=next(en.0,1,&mut raw,&mut count);let handler=OwCom(raw);
        if hr!=0||count!=1||handler.0.is_null(){break;}
        let Some(label)=ow_name(handler.0,4).or_else(||ow_name(handler.0,3))else{continue;};
        let recommended:unsafe extern "system" fn(OwPtr)->i32=std::mem::transmute(ow_slot(handler.0,6));
        handlers.push(OwHandler{label:label.replace(['\t','\r','\n']," "),recommended:recommended(handler.0)==0,handler});
    }
    handlers.sort_by_cached_key(|h|(!h.recommended,h.label.to_lowercase()));handlers
}
unsafe fn ow_invoke(path:&Path,handler:&OwCom)->Result<(),String>{
    let iid_item=Guid{a:0x43826d1e,b:0xe718,c:0x42ee,d:[0xbc,0x55,0xa1,0xe2,0x61,0xc3,0x7b,0xfe]};
    let bhid_data=Guid{a:0xb8c0bd9f,b:0xed24,c:0x455c,d:[0x83,0xe6,0xd5,0x39,0x0c,0x4f,0xe8,0xc4]};
    let iid_data=Guid{a:0x0000010e,b:0,c:0,d:[0xc0,0,0,0,0,0,0,0x46]};
    let mut raw:*mut Factory=null_mut();
    let hr=SHCreateItemFromParsingName(pathw(path).as_ptr(),null_mut(),&iid_item,&mut raw);let item=OwCom(raw.cast());
    if hr<0||item.0.is_null(){return Err(format!("Cannot access selected file ({hr:#010x})."));}
    let bind:unsafe extern "system" fn(OwPtr,OwPtr,*const Guid,*const Guid,*mut OwPtr)->i32=std::mem::transmute(ow_slot(item.0,3));
    let mut raw=null_mut();let hr=bind(item.0,null_mut(),&bhid_data,&iid_data,&mut raw);let data=OwCom(raw);
    if hr<0||data.0.is_null(){return Err(format!("Cannot prepare selected file ({hr:#010x})."));}
    let invoke:unsafe extern "system" fn(OwPtr,OwPtr)->i32=std::mem::transmute(ow_slot(handler.0,8));
    let hr=invoke(handler.0,data.0);if hr<0{Err(format!("Cannot open with selected app ({hr:#010x})."))}else{Ok(())}
}
fn ow_entry(id:i32,label:String,enabled:bool)->crate::dialog::MenuEntry{crate::dialog::MenuEntry{id,label,enabled,checked:false}}
fn ow_exe(path:&Path)->bool{path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("exe"))}
// A small native executable browser, with a drive list and parent navigation.
unsafe fn ow_browse(owner:H,path:&Path)->Result<Option<PathBuf>,String>{
    let mut folder=std::env::var_os("ProgramFiles").map(PathBuf::from).filter(|p|p.is_dir()).or_else(||path.parent().map(Path::to_path_buf));
    loop{
        let mut entries=vec![ow_entry(-1,folder.as_ref().map_or("This PC".into(),|p|p.display().to_string()),false),ow_entry(1,"Parent folder".into(),folder.is_some()),ow_entry(2,"This PC / drives".into(),folder.is_some())];
        let mut items=Vec::<(PathBuf,bool)>::new();
        if let Some(dir)=&folder{
            match std::fs::read_dir(dir){
                Ok(list)=>for e in list.flatten(){let p=e.path();let is_dir=p.is_dir();if is_dir||(ow_exe(&p)&&p.is_file()){items.push((p,is_dir));}},
                Err(e)=>entries.push(ow_entry(-2,format!("Cannot read folder: {e}"),false)),
            }
        }else{let drives=GetLogicalDrives();for i in 0..26{if drives&(1<<i)!=0{items.push((PathBuf::from(format!("{}:\\",(b'A'+i as u8) as char)),true));}}}
        items.sort_by_cached_key(|(p,dir)|(!*dir,p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().to_lowercase()));
        for (i,(p,dir)) in items.iter().take(100000).enumerate(){let name=p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();entries.push(ow_entry(100+i as i32,if *dir{format!("[Folder] {name}")}else{name.into_owned()},true));}
        match crate::dialog::show_open_with(owner,entries){
            0=>return Ok(None),
            1=>folder=folder.as_ref().and_then(|p|p.parent().map(Path::to_path_buf)),
            2=>folder=None,
            id if id>=100=>if let Some((p,dir))=items.get((id-100)as usize){if *dir{folder=Some(p.clone());}else{return Ok(Some(p.clone()));}},
            _=>return Ok(None),
        }
    }
}
pub(crate) unsafe fn choose_open_with(owner:H,path:&Path)->Result<(),String>{
    if !path.is_file(){return Err("Select one existing file.".into());}
    // App already owns an OLE apartment on the UI thread. Hold handlers only
    // for this synchronous chooser; release every COM reference before return.
    let handlers=ow_handlers(path);
    let mut entries=vec![ow_entry(-1,format!("File: {}",path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()),false)];
    if handlers.is_empty(){entries.push(ow_entry(-2,"No registered applications found".into(),false));}
    entries.push(ow_entry(1,"Choose another app (.exe)...".into(),true));
    for (i,h) in handlers.iter().enumerate(){entries.push(ow_entry(100+i as i32,h.label.clone(),true));}
    let selected=crate::dialog::show_open_with(owner,entries);
    if selected==1{
        if let Some(exe)=ow_browse(owner,path)?{
            if !exe.is_file()||!ow_exe(&exe){return Err("Select an existing .exe application.".into());}
            std::process::Command::new(&exe).arg(path).spawn().map_err(|e|format!("Cannot start selected application: {e}"))?;
        }
    }else if selected>=100{if let Some(h)=handlers.get((selected-100) as usize){ow_invoke(path,&h.handler)?;}}
    Ok(())
}
#[cfg(test)] mod open_with_tests{
    use super::*;
    #[test] fn executable_filter(){assert!(ow_exe(Path::new("player.EXE")));assert!(!ow_exe(Path::new("player.exe.txt")));assert!(!ow_exe(Path::new("script.bat")));assert!(!ow_exe(Path::new("player")));}
}
