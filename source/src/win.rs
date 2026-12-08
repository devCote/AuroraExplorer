#![allow(non_snake_case,dead_code)]
use std::{ffi::c_void, os::windows::ffi::{OsStrExt,OsStringExt},path::{Path,PathBuf},ptr::{null,null_mut}};
pub type H=isize;
pub type W=usize;
pub type L=isize;
#[repr(C)] #[derive(Clone,Copy,Default)] pub struct Rect{pub left:i32,pub top:i32,pub right:i32,pub bottom:i32}
impl Rect {pub fn new(x:i32,y:i32,w:i32,h:i32)->Self{Self{left:x,top:y,right:x+w.max(0),bottom:y+h.max(0)}}pub fn w(self)->i32{self.right-self.left}pub fn h(self)->i32{self.bottom-self.top}pub fn has(self,x:i32,y:i32)->bool{x>=self.left&&x<self.right&&y>=self.top&&y<self.bottom}}
#[repr(C)] #[derive(Clone,Copy,Default)] pub struct Point{pub x:i32,pub y:i32}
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
 pub fn RegisterClassW(c:*const WndClass)->u16;pub fn CreateWindowExW(ex:u32,cl:*const u16,name:*const u16,style:u32,x:i32,y:i32,w:i32,h:i32,parent:H,menu:H,inst:H,param:*mut c_void)->H;pub fn DefWindowProcW(h:H,m:u32,w:W,l:L)->L;pub fn ShowWindow(h:H,n:i32)->i32;pub fn UpdateWindow(h:H)->i32;pub fn GetMessageW(m:*mut Msg,h:H,min:u32,max:u32)->i32;pub fn TranslateMessage(m:*const Msg)->i32;pub fn DispatchMessageW(m:*const Msg)->L;pub fn PostQuitMessage(n:i32);pub fn PostMessageW(h:H,m:u32,w:W,l:L)->i32;pub fn DestroyWindow(h:H)->i32;pub fn LoadCursorW(i:H,n:*const u16)->H;pub fn GetClientRect(h:H,r:*mut Rect)->i32;pub fn BeginPaint(h:H,p:*mut Paint)->H;pub fn EndPaint(h:H,p:*const Paint)->i32;pub fn InvalidateRect(h:H,r:*const Rect,erase:i32)->i32;pub fn FillRect(dc:H,r:*const Rect,brush:H)->i32;pub fn DrawTextW(dc:H,s:*const u16,len:i32,r:*mut Rect,fmt:u32)->i32;pub fn SetFocus(h:H)->H;pub fn SetCapture(h:H)->H;pub fn ReleaseCapture()->i32;pub fn GetKeyState(k:i32)->i16;pub fn ScreenToClient(h:H,p:*mut Point)->i32;pub fn ClientToScreen(h:H,p:*mut Point)->i32;pub fn SetWindowPos(h:H,after:H,x:i32,y:i32,cx:i32,cy:i32,flags:u32)->i32;pub fn GetWindowTextLengthW(h:H)->i32;pub fn GetWindowTextW(h:H,s:*mut u16,n:i32)->i32;pub fn SendMessageW(h:H,m:u32,w:W,l:L)->L;pub fn MessageBoxW(h:H,text:*const u16,title:*const u16,flags:u32)->i32;pub fn CreatePopupMenu()->H;pub fn AppendMenuW(m:H,flags:u32,id:W,text:*const u16)->i32;pub fn TrackPopupMenu(m:H,flags:u32,x:i32,y:i32,res:i32,h:H,r:*const Rect)->i32;pub fn DestroyMenu(m:H)->i32;pub fn OpenClipboard(h:H)->i32;pub fn CloseClipboard()->i32;pub fn EmptyClipboard()->i32;pub fn SetClipboardData(fmt:u32,h:H)->H;pub fn GetClipboardData(fmt:u32)->H;pub fn RegisterClipboardFormatW(n:*const u16)->u32;pub fn GetClipboardSequenceNumber()->u32;pub fn SetProcessDpiAwarenessContext(ctx:H)->i32;pub fn GetDpiForWindow(h:H)->u32;pub fn SetCursor(h:H)->H;pub fn GetCursorPos(p:*mut Point)->i32;pub fn GetWindowRect(h:H,r:*mut Rect)->i32;pub fn GetCapture()->H;pub fn IsZoomed(h:H)->i32;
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
// Shell operations retain Windows confirmation, collision and progress dialogs.
// Only the explicitly confirmed permanent-delete path omits FOF_ALLOWUNDO.
fn shell_flags(func:u32,permanent:bool)->u16 {
    if func==3 { if permanent { 0 } else { 0x0040|0x4000 } } else { 0x0040 }
}
pub unsafe fn shell_op(h:H,func:u32,paths:&[PathBuf],dest:Option<&Path>)->Result<(),String>{shell_op_impl(h,func,paths,dest,false)}
pub unsafe fn shell_delete(h:H,paths:&[PathBuf],permanent:bool)->Result<(),String>{shell_op_impl(h,3,paths,None,permanent)}
unsafe fn shell_op_impl(h:H,func:u32,paths:&[PathBuf],dest:Option<&Path>,permanent:bool)->Result<(),String>{if paths.is_empty(){return Ok(());}let check=|p:&Path|p.is_absolute()&&pathw(p).len()<260&&!p.to_string_lossy().chars().any(|c| matches!(c, '*' | '?' | '\0'));if paths.iter().any(|p|!check(p))||dest.is_some_and(|p|!check(p)){return Err("This version does not modify long, wildcard or relative paths.".into());}let mut from:Vec<u16>=paths.iter().flat_map(|p|pathw(p)).collect();from.push(0);let mut to=dest.map(pathw).unwrap_or_default();to.push(0);let mut op=FileOp{hwnd:h,func,from:from.as_ptr(),to:if dest.is_some(){to.as_ptr()}else{null()},flags:shell_flags(func,permanent),aborted:0,mappings:0,title:null()};let rc=SHFileOperationW(&mut op);if rc!=0||op.aborted!=0{Err(format!("Shell operation canceled or incomplete ({rc:#x}). Refresh and verify the files."))}else{Ok(())}}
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
