//! Native MFPlay preview. Media pipeline is created only for a full video preview.
use crate::win::*;
use std::{cell::Cell,ffi::c_void,path::Path,ptr::{null,null_mut},sync::atomic::{AtomicU32,AtomicUsize,Ordering}};
#[link(name="kernel32")] extern "system"{fn LoadLibraryExW(s:*const u16,h:H,flags:u32)->H;fn GetProcAddress(h:H,n:*const u8)->*const c_void;fn FreeLibrary(h:H)->i32;}
#[link(name="user32")] extern "system"{fn SetWindowLongPtrW(h:H,i:i32,v:isize)->isize;fn GetWindowLongPtrW(h:H,i:i32)->isize;fn GetParent(h:H)->H;}
pub const WM_VIDEO_ERROR:u32=0x8002;
pub const WM_VIDEO_TOGGLE:u32=0x8003;
pub const WM_VIDEO_EVENT:u32=0x8004;
pub const WM_VIDEO_SEEK_ERROR:u32=0x8005;
pub const WM_VIDEO_UI_TICK:u32=0x8013;
pub const WM_VIDEO_UI_SEEK:u32=0x8014;
static NEXT:AtomicUsize=AtomicUsize::new(1);
// Opt-in diagnostics; no filesystem writes in ordinary launches.
pub(crate) fn clock_trace(args:std::fmt::Arguments<'_>){
 use std::io::Write;
 if let Some(path)=std::env::var_os("AURORA_PLAYBACK_TRACE"){
  if let Ok(mut file)=std::fs::OpenOptions::new().create(true).append(true).open(path){
   let ms=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d|d.as_millis()).unwrap_or(0);
   let _=writeln!(file,"{} {}",ms,args);
  }
 }
}
#[repr(C)] struct EventHeader{kind:u32,hr:i32,player:*mut c_void,state:i32,store:*mut c_void}
#[repr(C)] struct MediaItemCreated{header:EventHeader,item:*mut c_void,user_data:usize}
#[repr(C)] struct Callback{vt:*const CallbackVt,refs:AtomicU32,parent:H,token:usize,audio:bool,silent:bool}
#[repr(C)] struct CallbackVt{query:unsafe extern "system" fn(*mut Callback,*const Guid,*mut *mut c_void)->i32,addref:unsafe extern "system" fn(*mut Callback)->u32,release:unsafe extern "system" fn(*mut Callback)->u32,event:unsafe extern "system" fn(*mut Callback,*const EventHeader)}
static CALLBACK_VT:CallbackVt=CallbackVt{query:cb_query,addref:cb_add,release:cb_release,event:cb_event};
unsafe extern "system" fn cb_query(c:*mut Callback,g:*const Guid,out:*mut *mut c_void)->i32{if out.is_null(){return 0x80004003u32 as i32;}*out=null_mut();if g.is_null(){return 0x80004003u32 as i32;}let g=&*g;let unknown=g.a==0&&g.b==0&&g.c==0&&g.d==[0xc0,0,0,0,0,0,0,0x46];let callback=g.a==0x766c8ffb&&g.b==0x5fdb&&g.c==0x4fea&&g.d==[0xa2,0x8d,0xb9,0x12,0x99,0x6f,0x51,0xbd];if unknown||callback{*out=c.cast();cb_add(c);0}else{0x80004002u32 as i32}}
unsafe extern "system" fn cb_add(c:*mut Callback)->u32{(*c).refs.fetch_add(1,Ordering::Relaxed)+1}
unsafe extern "system" fn cb_release(c:*mut Callback)->u32{let n=(*c).refs.fetch_sub(1,Ordering::AcqRel)-1;if n==0{drop(Box::from_raw(c));}n}
unsafe extern "system" fn cb_event(c:*mut Callback,event:*const EventHeader){if event.is_null(){return;}clock_trace(format_args!("event token={} kind={} hr=0x{:08x} state={}",(*c).token,(*event).kind,(*event).hr as u32,(*event).state));if (*event).hr<0{PostMessageW((*c).parent,if (*event).kind==3{WM_VIDEO_SEEK_ERROR}else{WM_VIDEO_ERROR},(*c).token,(*event).hr as isize);}else if ((*c).audio||(*c).silent)&&(*event).kind==5{ // MFP_EVENT_TYPE_MEDIAITEM_CREATED
 let e=&*(event as *const MediaItemCreated);let mut hr=0x80004005u32 as i32;
 if !e.header.player.is_null()&&!e.item.is_null(){let vt=*(e.header.player as *mut *const usize);let set:unsafe extern "system" fn(*mut c_void,*mut c_void)->i32=std::mem::transmute(*vt.add(16));hr=if (*c).silent{select_video_only(e.item)}else{0};if hr>=0{hr=set(e.header.player,e.item);}}
 if hr<0{PostMessageW((*c).parent,WM_VIDEO_ERROR,(*c).token,hr as isize);}
}else if matches!((*event).kind,0|1|2|3|6|11){PostMessageW((*c).parent,WM_VIDEO_EVENT,(*c).token,(*event).kind as isize);}}
unsafe fn release(p:*mut c_void){let vt=*(p as *mut *const usize);let f:unsafe extern "system" fn(*mut c_void)->u32=std::mem::transmute(*vt.add(2));f(p);}
// IMFPMediaPlayer ABI: IUnknown followed by methods in Windows SDK mfplay.h.
unsafe fn call(p:*mut c_void,idx:usize)->i32{let vt=*(p as *mut *const usize);let f:unsafe extern "system" fn(*mut c_void)->i32=std::mem::transmute(*vt.add(idx));f(p)}
unsafe fn state(p:*mut c_void)->i32{let vt=*(p as *mut *const usize);let f:unsafe extern "system" fn(*mut c_void,*mut i32)->i32=std::mem::transmute(*vt.add(13));let mut s=0;if f(p,&mut s)<0{-1}else{s}}
#[repr(C,align(8))]
struct Position{vt:u16,reserved:[u16;3],value:i64,tail:u64}
const TIME_GUID:Guid=Guid{a:0,b:0,c:0,d:[0;8]};
#[link(name="ole32")] extern "system"{fn PropVariantClear(p:*mut c_void)->i32;}
// MFPlay getters can return VT_UI8; SetPosition still takes VT_I8.
fn decode_media_time(v:&Position)->Option<i64>{
    match v.vt {20|21 if v.value>=0=>Some(v.value),_=>None}
}
unsafe fn get_time(p:*mut c_void,idx:usize)->Option<i64>{let vt=*(p as *mut *const usize);let f:unsafe extern "system" fn(*mut c_void,*const Guid,*mut Position)->i32=std::mem::transmute(*vt.add(idx));let mut v:Position=std::mem::zeroed();let hr=f(p,&TIME_GUID,&mut v);let result=if hr>=0{decode_media_time(&v)}else{None};clock_trace(format_args!("clock slot={} hr=0x{:08x} vt={} raw={} result={:?}",idx,hr as u32,v.vt,v.value,result));PropVariantClear((&mut v as *mut Position).cast());result}
unsafe fn set_time(p:*mut c_void,t:i64)->bool{let vt=*(p as *mut *const usize);let f:unsafe extern "system" fn(*mut c_void,*const Guid,*const Position)->i32=std::mem::transmute(*vt.add(7));let v=Position{vt:20,reserved:[0;3],value:t,tail:0};let hr=f(p,&TIME_GUID,&v);clock_trace(format_args!("seek target={} hr=0x{:08x}",t,hr as u32));hr>=0}
// Select only video before the topology is constructed; SetMute is insufficient.
const MAJOR_TYPE:Guid=Guid{a:0x48eba18e,b:0xf8c9,c:0x4687,d:[0xbf,0x11,0x0a,0x74,0xc9,0xf9,0x6a,0x8f]};
const VIDEO_TYPE:Guid=Guid{a:0x73646976,b:0,c:0x0010,d:[0x80,0,0,0xaa,0,0x38,0x9b,0x71]};
fn same_guid(a:&Guid,b:&Guid)->bool{a.a==b.a&&a.b==b.b&&a.c==b.c&&a.d==b.d}
unsafe fn select_video_only(item:*mut c_void)->i32{
 let vt=*(item as *mut *const usize);
 let count:unsafe extern "system" fn(*mut c_void,*mut u32)->i32=std::mem::transmute(*vt.add(14));
 let selection:unsafe extern "system" fn(*mut c_void,u32,*mut i32)->i32=std::mem::transmute(*vt.add(15));
 let set:unsafe extern "system" fn(*mut c_void,u32,i32)->i32=std::mem::transmute(*vt.add(16));
 let attr:unsafe extern "system" fn(*mut c_void,u32,*const Guid,*mut Position)->i32=std::mem::transmute(*vt.add(17));
 let has:unsafe extern "system" fn(*mut c_void,*mut i32,*mut i32)->i32=std::mem::transmute(*vt.add(11));
 let mut n=0;let hr=count(item,&mut n);if hr<0{return hr;}if n==0||n>4096{return 0x80004005u32 as i32;}
 let mut first=None;let mut selected_video=false;
 for i in 0..n{let mut v:Position=std::mem::zeroed();let hr=attr(item,i,&MAJOR_TYPE,&mut v);let valid=hr>=0&&v.vt==72&&v.value!=0;
 let video=valid&&same_guid(&*(v.value as usize as *const Guid),&VIDEO_TYPE);PropVariantClear((&mut v as *mut Position).cast());
 if !valid{return if hr<0{hr}else{0x80004005u32 as i32};}
 let mut selected=0;let hr=selection(item,i,&mut selected);if hr<0{return hr;}
 if video{if first.is_none(){first=Some(i);}selected_video|=selected!=0;}else if selected!=0{let hr=set(item,i,0);if hr<0{return hr;}}
 }
 if !selected_video{let Some(i)=first else{return 0x80004005u32 as i32;};let hr=set(item,i,1);if hr<0{return hr;}}
 let(mut audio,mut selected)=(0,0);let hr=has(item,&mut audio,&mut selected);if hr<0{return hr;}if selected!=0{return 0x80004005u32 as i32;}
 clock_trace(format_args!("SILENT VIDEO STREAMS PASS: audio_present={audio} audio_selected={selected}"));0
}

// Separate non-layered owned window: unlike a child of an alpha-blended
// Explorer HWND, its pixels are composited independently. No taskbar entry.
#[link(name="user32")] extern "system"{
 fn IsWindowVisible(h:H)->i32;fn IsIconic(h:H)->i32;fn IsChild(parent:H,child:H)->i32;
 fn GetCursorPos(p:*mut Point)->i32;fn WindowFromPoint(p:Point)->H;fn GetForegroundWindow()->H;
 fn SetTimer(h:H,id:usize,ms:u32,cb:usize)->usize;fn KillTimer(h:H,id:usize)->i32;
}
const SURFACE_TIMER:usize=0xA611;
const CURSOR_IDLE:std::time::Duration=std::time::Duration::from_secs(2);
struct SurfaceState{owner:H,bmp:H,full_video:bool,child:Cell<H>,timeline:Cell<H>,token:Cell<usize>,clock:Cell<(i64,i64)>,seek_preview:Cell<Option<i64>>,show_bar:Cell<bool>,hide_cursor:Cell<bool>,last:Cell<Option<Point>>,moved:Cell<std::time::Instant>,font:H}
pub struct Surface{hwnd:H,data:Box<SurfaceState>,rect:Cell<Option<(i32,i32,i32,i32)>>}
fn seek_fraction(x:i32,left:i32,width:i32,duration:i64)->Option<i64>{if width<=0||duration<=0{return None;}let offset=(x as i64-left as i64).clamp(0,width as i64);Some(((duration as i128*offset as i128)/width as i128).min(duration.saturating_sub(1) as i128)as i64)}
fn clock_label(t:i64)->String{let s=t.max(0)/10_000_000;format!("{:02}:{:02}",s/60,s%60)}
unsafe fn surface_state(h:H)->Option<&'static SurfaceState>{(GetWindowLongPtrW(h,-21)as *const SurfaceState).as_ref()}
unsafe fn timeline_height(h:H)->i32{let dpi=GetDpiForWindow(h).max(96)as i32;(44*dpi+48)/96}
unsafe fn layout_timeline(h:H,s:&SurfaceState){let mut r=Rect::default();GetClientRect(h,&mut r);let bar=s.timeline.get();if bar!=0{let height=timeline_height(h).min(r.h());SetWindowPos(bar,0,0,r.h()-height,r.w(),height,0x10|if s.show_bar.get(){0x40}else{0x80});}}
unsafe fn surface_tick(h:H,s:&SurfaceState){
 let mut pt=Point::default();let active=GetForegroundWindow()==s.owner&&IsWindowVisible(h)!=0&&GetCursorPos(&mut pt)!=0;
 let over=if active{let hit=WindowFromPoint(pt);hit==h||IsChild(h,hit)!=0}else{false};
 let now=std::time::Instant::now();let changed=over&&s.last.get().map_or(true,|p|p.x!=pt.x||p.y!=pt.y);
 if changed{s.last.set(Some(pt));s.moved.set(now);}else if !over{s.last.set(None);}
 let mut r=Rect::default();GetClientRect(h,&mut r);if over{ScreenToClient(h,&mut pt);}
 let show=(over&&pt.y>=r.bottom-timeline_height(h))||(s.timeline.get()!=0&&GetCapture()==s.timeline.get());if show!=s.show_bar.replace(show){layout_timeline(h,s);}
 let hide=over&&!show&&now.saturating_duration_since(s.moved.get())>=CURSOR_IDLE;let was=s.hide_cursor.replace(hide);
 if over&&(changed||hide!=was){SetCursor(if hide{0}else{LoadCursorW(0,32512usize as *const u16)});}
 if show&&s.token.get()!=0{PostMessageW(s.owner,WM_VIDEO_UI_TICK,s.token.get(),0);}
}
unsafe extern "system" fn timeline_wnd(h:H,m:u32,w:W,l:L)->L{let Some(s)=surface_state(GetParent(h))else{return DefWindowProcW(h,m,w,l);};match m{
 0x14=>1,0x21=>3,0x20=>{SetCursor(LoadCursorW(0,32649usize as *const u16));1},
 0xf=>{let mut ps:Paint=std::mem::zeroed();let dc=BeginPaint(h,&mut ps);let mut r=Rect::default();GetClientRect(h,&mut r);fill(dc,r,0x0e0e0e);let u=|n:i32|(n*GetDpiForWindow(h).max(96)as i32+48)/96;let (pos,dur)=s.clock.get();let pos=s.seek_preview.get().unwrap_or(pos);let track=Rect::new(u(14),u(8),(r.w()-u(28)).max(0),u(4).max(2));fill(dc,track,0x3c3c3c);let frac=if dur>0{(pos as f64/dur as f64).clamp(0.,1.)}else{0.};fill(dc,Rect::new(track.left,track.top,(track.w()as f64*frac)as i32,track.h()),0x67e8f9);let old=if s.font!=0{SelectObject(dc,s.font)}else{0};SetBkMode(dc,1);let rr=Rect::new(u(14),u(14),(r.w()-u(28)).max(0),u(25));text(dc,&clock_label(pos),rr,0xe6e6e6,0x24);text(dc,&clock_label(dur),rr,0xe6e6e6,0x26);if old!=0{SelectObject(dc,old);}EndPaint(h,&ps);0},
 0x201|0x200|0x202 if m==0x201||GetCapture()==h=>{if m==0x201{SetCapture(h);}let mut r=Rect::default();GetClientRect(h,&mut r);let pad=(14*GetDpiForWindow(h).max(96)as i32+48)/96;let (_,d)=s.clock.get();let target=seek_fraction(point(l).x,pad,r.w()-2*pad,d);if m==0x202{s.seek_preview.set(None);ReleaseCapture();if let Some(t)=target{PostMessageW(s.owner,WM_VIDEO_UI_SEEK,s.token.get(),t as isize);}}else{s.seek_preview.set(target);}InvalidateRect(h,null(),0);0},0x215|0x1f=>{s.seek_preview.set(None);InvalidateRect(h,null(),0);0},_=>DefWindowProcW(h,m,w,l)}}
unsafe extern "system" fn surface_wnd(h:H,m:u32,w:W,l:L)->L{let Some(s)=surface_state(h)else{return DefWindowProcW(h,m,w,l);};match m{
 0x14=>1,0x21=>3,0x84 if !s.full_video=>-1,
 0x20=>{SetCursor(if s.hide_cursor.get(){0}else{LoadCursorW(0,32512usize as *const u16)});1},
 0xf=>{let mut ps:Paint=std::mem::zeroed();let dc=BeginPaint(h,&mut ps);let mut r=Rect::default();GetClientRect(h,&mut r);fill(dc,r,0x0e0e0e);if s.bmp!=0{draw_bitmap(dc,s.bmp,r,true);}EndPaint(h,&ps);0},
 0x5=>{let mut r=Rect::default();GetClientRect(h,&mut r);let child=s.child.get();if child!=0{SetWindowPos(child,0,0,0,r.w(),r.h(),0x14);}layout_timeline(h,s);0},
 0x113 if w==SURFACE_TIMER=>{surface_tick(h,s);0},_=>DefWindowProcW(h,m,w,l)}}
impl Surface{
 pub unsafe fn new(owner:H,inst:H,bmp:H,full_video:bool)->Result<Self,String>{
  let class=wide("AuroraOpaqueMediaSurface");let wc=WndClass{style:0,proc:Some(surface_wnd),cls_extra:0,wnd_extra:0,instance:inst,icon:0,cursor:0,background:0,menu:null(),name:class.as_ptr()};RegisterClassW(&wc);
  let h=CreateWindowExW(0x08000080,class.as_ptr(),wide("").as_ptr(),0x82000000,0,0,1,1,owner,0,inst,null_mut());if h==0{return Err("Cannot create opaque media surface".into());}
  let font=if full_video{choose_font(GetDpiForWindow(owner).max(96)as i32)}else{0};let data=Box::new(SurfaceState{owner,bmp,full_video,child:Cell::new(0),timeline:Cell::new(0),token:Cell::new(0),clock:Cell::new((0,0)),seek_preview:Cell::new(None),show_bar:Cell::new(false),hide_cursor:Cell::new(false),last:Cell::new(None),moved:Cell::new(std::time::Instant::now()),font});
  SetWindowLongPtrW(h,-21,(&*data as *const SurfaceState)as isize);let out=Self{hwnd:h,data,rect:Cell::new(None)};
  if full_video{let class=wide("AuroraVideoTimeline");let wc=WndClass{style:0,proc:Some(timeline_wnd),cls_extra:0,wnd_extra:0,instance:inst,icon:0,cursor:0,background:0,menu:null(),name:class.as_ptr()};RegisterClassW(&wc);let bar=CreateWindowExW(0,class.as_ptr(),wide("").as_ptr(),0x40000000,0,0,1,1,h,0,inst,null_mut());if bar==0{return Err("Cannot create video timeline".into());}out.data.timeline.set(bar);if SetTimer(h,SURFACE_TIMER,100,0)==0{return Err("Cannot start video controls timer".into());}}
  Ok(out)
 }
 pub fn bitmap(&self)->H{self.data.bmp}
 pub unsafe fn place(&self,r:Rect){if r.w()<=0||r.h()<=0||IsIconic(self.data.owner)!=0||IsWindowVisible(self.data.owner)==0{self.hide();return;}let mut p=Point{x:r.left,y:r.top};ClientToScreen(self.data.owner,&mut p);let next=(p.x,p.y,r.w(),r.h());if self.rect.get()!=Some(next)||IsWindowVisible(self.hwnd)==0{if self.data.full_video&&self.rect.get().is_none(){SetTimer(self.hwnd,SURFACE_TIMER,100,0);}SetWindowPos(self.hwnd,0,p.x,p.y,r.w(),r.h(),0x10|0x4|0x40);self.rect.set(Some(next));}}
 pub unsafe fn hide(&self){if IsWindowVisible(self.hwnd)!=0{ShowWindow(self.hwnd,0);}self.rect.set(None);self.data.hide_cursor.set(false);self.data.last.set(None);if self.data.full_video{KillTimer(self.hwnd,SURFACE_TIMER);self.data.show_bar.set(false);layout_timeline(self.hwnd,&self.data);}}
}
impl Drop for Surface{fn drop(&mut self){unsafe{KillTimer(self.hwnd,SURFACE_TIMER);SetWindowLongPtrW(self.hwnd,-21,0);DestroyWindow(self.hwnd);if self.data.font!=0{DeleteObject(self.data.font);}}}}
unsafe extern "system" fn video_wnd(h:H,m:u32,w:W,l:L)->L{let p=GetWindowLongPtrW(h,-21) as *mut c_void;match m{0x14=>1,0xf=>{let mut ps:Paint=std::mem::zeroed();let dc=BeginPaint(h,&mut ps);if !p.is_null(){if call(p,32)<0{fill(dc,ps.rect,0x0e0e0e);}}else{fill(dc,ps.rect,0x0e0e0e);}EndPaint(h,&ps);0},0x5=>{if !p.is_null(){call(p,32);}0},0x84 if surface_state(GetParent(h)).is_some_and(|s|!s.full_video)=>-1,0x20=>{let hide=surface_state(GetParent(h)).is_some_and(|s|s.hide_cursor.get());SetCursor(if hide{0}else{LoadCursorW(0,32512usize as *const u16)});1},0x201=>{if let Some(s)=surface_state(GetParent(h)){SetFocus(s.owner);PostMessageW(s.owner,WM_VIDEO_TOGGLE,0,0);}0},_=>DefWindowProcW(h,m,w,l)}}
pub struct Video{pub hwnd:H,player:*mut c_void,dll:H,pub token:usize,callback:*mut Callback,restart_pending:Cell<bool>,surface:Option<Surface>,pub silent:bool}
impl Video{
 pub unsafe fn open_mode(parent:H,inst:H,path:&Path,r:Rect,silent:bool)->Result<Self,String>{
 let surface=Surface::new(parent,inst,0,!silent)?;
 let dll=LoadLibraryExW(wide("mfplay.dll").as_ptr(),0,0x800);if dll==0{return Err("Windows Media Foundation is unavailable".into());}let addr=GetProcAddress(dll,b"MFPCreateMediaPlayer\0".as_ptr());if addr.is_null(){FreeLibrary(dll);return Err("MFPlay is unavailable".into());}
 let class=wide("AuroraExplorerVideo");let wc=WndClass{style:0,proc:Some(video_wnd),cls_extra:0,wnd_extra:0,instance:inst,icon:0,cursor:0,background:0,menu:null(),name:class.as_ptr()};RegisterClassW(&wc);
 let h=CreateWindowExW(0,class.as_ptr(),wide("").as_ptr(),0x44000000,0,0,r.w().max(1),r.h().max(1),surface.hwnd,0,inst,null_mut());if h==0{FreeLibrary(dll);return Err("Cannot create video surface".into());}surface.data.child.set(h);
 let f:unsafe extern "system" fn(*const u16,i32,u32,*mut c_void,H,*mut *mut c_void)->i32=std::mem::transmute(addr);let mut player=null_mut();let token=NEXT.fetch_add(1,Ordering::Relaxed);let callback=Box::into_raw(Box::new(Callback{vt:&CALLBACK_VT,refs:AtomicU32::new(1),parent,token,audio:false,silent}));
 let hr=if silent{f(null(),0,0,callback.cast(),h,&mut player)}else{f(pathw(path).as_ptr(),1,0,callback.cast(),h,&mut player)};
 if hr<0||player.is_null(){if !player.is_null(){call(player,38);release(player);}cb_release(callback);DestroyWindow(h);FreeLibrary(dll);return Err(format!("Video codec/open error: {hr:#x}"));}
 if silent{let vt=*(player as *mut *const usize);let create:unsafe extern "system" fn(*mut c_void,*const u16,i32,usize,*mut *mut c_void)->i32=std::mem::transmute(*vt.add(14));let hr=create(player,pathw(path).as_ptr(),0,0,null_mut());if hr<0{call(player,38);release(player);cb_release(callback);DestroyWindow(h);FreeLibrary(dll);return Err(format!("Silent video source error: {hr:#x}"));}}
 SetWindowLongPtrW(h,-21,player as isize);surface.data.token.set(token);ShowWindow(h,5);surface.place(r);Ok(Self{hwnd:h,player,dll,token,callback,restart_pending:Cell::new(false),surface:Some(surface),silent})
 }
 #[cfg(test)] pub unsafe fn open_audio(parent:H,path:&Path)->Result<Self,String>{Self::open_audio_effect(parent,path,None)}
 pub unsafe fn open_audio_effect(parent:H,path:&Path,effect:Option<std::sync::Arc<crate::music_eq::Shared>>)->Result<Self,String>{Self::open_audio_source(parent,&pathw(path),effect)}
 pub unsafe fn open_radio(parent:H,url:&str,effect:Option<std::sync::Arc<crate::music_eq::Shared>>)->Result<Self,String>{Self::open_audio_source(parent,&wide(url),effect)}
 unsafe fn open_audio_source(parent:H,source:&[u16],effect:Option<std::sync::Arc<crate::music_eq::Shared>>)->Result<Self,String>{
 let dll=LoadLibraryExW(wide("mfplay.dll").as_ptr(),0,0x800);if dll==0{return Err("Windows Media Foundation unavailable".into());}let addr=GetProcAddress(dll,b"MFPCreateMediaPlayer\0".as_ptr());if addr.is_null(){FreeLibrary(dll);return Err("MFPlay unavailable".into());}
 let f:unsafe extern "system" fn(*const u16,i32,u32,*mut c_void,H,*mut *mut c_void)->i32=std::mem::transmute(addr);let mut player=null_mut();let token=NEXT.fetch_add(1,Ordering::Relaxed);let callback=Box::into_raw(Box::new(Callback{vt:&CALLBACK_VT,refs:AtomicU32::new(1),parent,token,audio:true,silent:false}));let hr=f(null(),0,0,callback.cast(),0,&mut player);if hr<0||player.is_null(){if !player.is_null(){call(player,38);release(player);}cb_release(callback);FreeLibrary(dll);return Err(format!("Audio open error: {hr:#x}"));}if let Some(effect)=effect{let hr=crate::music_eq_mft::insert(player,effect);clock_trace(format_args!("EQ InsertEffect hr=0x{:08x}",hr as u32));if hr<0{call(player,38);release(player);cb_release(callback);FreeLibrary(dll);return Err(format!("EQ insert failed: {hr:#x}; disable EQ to play original"));}}let vt=*(player as *mut *const usize);let create:unsafe extern "system" fn(*mut c_void,*const u16,i32,usize,*mut *mut c_void)->i32=std::mem::transmute(*vt.add(14));let hr=create(player,source.as_ptr(),0,0,null_mut());if hr<0{call(player,38);release(player);cb_release(callback);FreeLibrary(dll);return Err(format!("Audio source error: {hr:#x}"));}Ok(Self{hwnd:0,player,dll,token,callback,restart_pending:Cell::new(false),surface:None,silent:false})}
 pub unsafe fn play(&self)->bool{call(self.player,3)>=0}
 pub unsafe fn pause(&self)->bool{call(self.player,4)>=0}
 pub unsafe fn playing(&self)->bool{state(self.player)==2}
 pub unsafe fn seek_absolute(&self,t:i64)->bool{let Some(d)=get_time(self.player,9)else{return false;};set_time(self.player,t.clamp(0,d.saturating_sub(1).max(0)))}
 pub unsafe fn resize(&self,r:Rect){if let Some(s)=&self.surface{s.place(r);}}
 pub unsafe fn hide_surface(&self){if let Some(s)=&self.surface{s.hide();}}
 pub unsafe fn update_timeline(&self){if let Some(s)=&self.surface{if s.data.show_bar.get(){if let Some(t)=self.times(){s.data.clock.set(t);}let h=s.data.timeline.get();if h!=0{InvalidateRect(h,null(),0);}}}}
 pub unsafe fn position(&self)->Option<i64>{get_time(self.player,8)}
 pub unsafe fn duration(&self)->Option<i64>{get_time(self.player,9)}
 pub unsafe fn times(&self)->Option<(i64,i64)>{Some((self.position()?,self.duration()?))}
 pub fn cancel_restart(&self)->bool{self.restart_pending.replace(false)}
 pub unsafe fn seek_relative(&self,seconds:i64)->bool{let Some(pos)=get_time(self.player,8)else{return false;};let Some(duration)=get_time(self.player,9)else{return false;};let target=aurora_explorer::seek_target(pos,duration,seconds);set_time(self.player,target)}
 pub unsafe fn restart(&self)->bool{self.restart_pending.set(true);if set_time(self.player,0){true}else{self.restart_pending.set(false);false}}
 pub unsafe fn position_set(&self)->bool{if self.restart_pending.replace(false){call(self.player,3)>=0}else{true}}
 pub unsafe fn try_audio(&self,volume:f32,muted:bool)->bool{let vt=*(self.player as *mut *const usize);let vol:unsafe extern "system" fn(*mut c_void,f32)->i32=std::mem::transmute(*vt.add(20));let mute:unsafe extern "system" fn(*mut c_void,i32)->i32=std::mem::transmute(*vt.add(24));let a=vol(self.player,volume.clamp(0.,1.));let b=mute(self.player,muted as i32);a>=0&&b>=0}
 pub unsafe fn audio(&self,volume:f32,muted:bool){if !self.silent{let _=self.try_audio(volume,muted);}}
 #[cfg(test)] pub unsafe fn stream_volume(&self)->Option<f32>{let vt=*(self.player as *mut *const usize);let get:unsafe extern "system" fn(*mut c_void,*mut f32)->i32=std::mem::transmute(*vt.add(19));let mut v=0.;if get(self.player,&mut v)>=0{Some(v)}else{None}}
 pub unsafe fn toggle(&self){if state(self.player)==2{call(self.player,4);}else{call(self.player,3);}}
}
impl Drop for Video{fn drop(&mut self){unsafe{if let Some(s)=&self.surface{s.data.token.set(0);s.data.child.set(0);s.hide();}if self.hwnd!=0{SetWindowLongPtrW(self.hwnd,-21,0);}call(self.player,38);release(self.player);cb_release(self.callback);if self.hwnd!=0{DestroyWindow(self.hwnd);}FreeLibrary(self.dll);}}}

#[cfg(test)] mod tests{use super::*;#[test]fn position_layout(){assert_eq!(std::mem::size_of::<Position>(),24);assert_eq!(std::mem::align_of::<Position>(),8);assert_eq!(std::mem::size_of::<EventHeader>(),32);assert_eq!(std::mem::size_of::<MediaItemCreated>(),48);}}

#[cfg(test)] mod clock_tests {
 use super::*;
 fn value(vt:u16,value:i64)->Position {Position{vt,reserved:[0;3],value,tail:0}}
 #[test] fn signed_and_unsigned_media_times(){
  assert_eq!(decode_media_time(&value(20,12_345_678)),Some(12_345_678));
  assert_eq!(decode_media_time(&value(21,60_000_000)),Some(60_000_000));
  assert_eq!(decode_media_time(&value(21,0)),Some(0));
  assert_eq!(decode_media_time(&value(21,i64::MIN)),None);
  assert_eq!(decode_media_time(&value(20,-1)),None);
  assert_eq!(decode_media_time(&value(0,123)),None);
 }
 unsafe extern "system" fn unsigned_position(_: *mut c_void,_: *const Guid,out:*mut Position)->i32{*out=value(21,15_000_000);0}
 unsafe extern "system" fn unsigned_duration(_: *mut c_void,_: *const Guid,out:*mut Position)->i32{*out=value(21,60_000_000);0}
 unsafe extern "system" fn unavailable(_: *mut c_void,_: *const Guid,_:*mut Position)->i32{0x80004005u32 as i32}
 #[test] fn mfplay_getter_contract(){unsafe{
  let mut table=[0usize;10];
  table[8]=unsigned_position as *const () as usize;
  table[9]=unsigned_duration as *const () as usize;
  let mut object=table.as_ptr();
  let p=(&mut object as *mut *const usize).cast::<c_void>();
  assert_eq!(get_time(p,8),Some(15_000_000));
  assert_eq!(get_time(p,9),Some(60_000_000));
  table[9]=unavailable as *const () as usize;
  object=table.as_ptr();
  let p=(&mut object as *mut *const usize).cast::<c_void>();
  assert_eq!(get_time(p,8),Some(15_000_000));
  assert_eq!(get_time(p,9),None);
 }}
}

// Real Windows integration gate: same async MFPlay audio path as the UI.
// No mocked clock, no wall-clock substitution, no changes to user playlists.
#[cfg(test)] mod live_clock_test {
 use super::*;
 use std::time::{Duration,Instant};
 #[link(name="user32")] extern "system" {fn PeekMessageW(msg:*mut Msg,h:H,min:u32,max:u32,flags:u32)->i32;}
 struct Apartment;
 impl Drop for Apartment {fn drop(&mut self){unsafe{CoUninitialize();}}}
 struct Window(H);
 impl Drop for Window {fn drop(&mut self){unsafe{DestroyWindow(self.0);}}}
 unsafe fn pump(v:&Video,h:H,ready:&mut bool,seeked:&mut bool){
  let mut m:Msg=std::mem::zeroed();
  while PeekMessageW(&mut m,0,0,0,1)!=0{
   if m.hwnd==h && m.wparam==v.token {
    if m.message==WM_VIDEO_ERROR || m.message==WM_VIDEO_SEEK_ERROR {panic!("MFPlay callback error: 0x{:08x}",m.lparam as u32);}
    if m.message==WM_VIDEO_EVENT {
     if m.lparam==6{*ready=true;}
     if m.lparam==3{*seeked=true;}
     continue;
    }
   }
   TranslateMessage(&m);DispatchMessageW(&m);
  }
 }
 // Opt-in live source gate: muted output, actual decoded nonzero PCM, no
 // playlist files, and no synthesized spectrum. Try two independent providers.
 #[test] #[ignore = "requires internet and Windows audio output"]
 fn radio_live_probe(){unsafe{
  use crate::music_eq::{Shared,Settings};use std::sync::atomic::Ordering;
  let hr=CoInitializeEx(null_mut(),2);assert!(hr>=0,"COM init: {hr:#x}");let _apartment=Apartment;
  let h=CreateWindowExW(0,wide("STATIC").as_ptr(),wide("Aurora Radio QA").as_ptr(),0x80000000,0,0,1,1,0,0,GetModuleHandleW(null()),null_mut());assert_ne!(h,0);let _window=Window(h);
  let mut passed=0;
  for (name,url) in [("ChillSynth FM","https://stream.nightride.fm/chillsynth.mp3"),("I Love Chillhop","https://play.ilovemusic.de/ilm_ilovechillhop/mp3-192/")]{
   let effect=Shared::new(Settings::default());effect.tap_enable(true);
   let v=match Video::open_radio(h,url,Some(effect.clone())){Ok(v)=>v,Err(e)=>{println!("RADIO LIVE UNAVAILABLE {name}: {e}");continue;}};
   let mut ready=false;let mut error=None;let mut success=false;let until=Instant::now()+Duration::from_secs(25);
   while Instant::now()<until{
    let mut m:Msg=std::mem::zeroed();
    while PeekMessageW(&mut m,0,0,0,1)!=0{
     if m.hwnd==h&&m.wparam==v.token{
      if m.message==WM_VIDEO_ERROR||m.message==WM_VIDEO_SEEK_ERROR{error=Some(format!("MFPlay {:#x}",m.lparam as i32));break;}
      if m.message==WM_VIDEO_EVENT{if m.lparam==6&&!ready{ready=true;if !v.try_audio(0.,true)||!v.play(){error=Some("muted Play failed".into());break;}}if m.lparam==11{error=Some("stream ended".into());break;}continue;}
     }
     TranslateMessage(&m);DispatchMessageW(&m);
    }
    if error.is_some(){break;}
    if ready&&v.playing()&&effect.frames.load(Ordering::Relaxed)>=4096&&effect.snapshot().is_some_and(|(pcm,_,_)|pcm.iter().any(|x|x.is_finite()&&x.abs()>0.001)){success=true;break;}
    std::thread::sleep(Duration::from_millis(30));
   }
   if success{assert_eq!(effect.changed.load(Ordering::Relaxed),0,"Flat changed PCM");println!("RADIO LIVE PCM PASS {name}");passed+=1;}else{println!("RADIO LIVE UNAVAILABLE {name}: {}",error.unwrap_or_else(||"timeout without nonzero decoded PCM".into()));}
   drop(v);
  }
  assert!(passed>0,"No compatible live radio source on this system");println!("RADIO LIVE GATE PASS {passed}/2");
 }}
 #[test] fn real_silent_video_preview(){unsafe{
  let hr=CoInitializeEx(null_mut(),2);assert!(hr>=0,"COM init: {hr:#x}");let _apartment=Apartment;
  let inst=GetModuleHandleW(null());let h=CreateWindowExW(0,wide("STATIC").as_ptr(),wide("Aurora silent video QA").as_ptr(),0x80000000,30,30,320,240,0,0,inst,null_mut());assert_ne!(h,0);let _window=Window(h);ShowWindow(h,4);
  let path=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("sample.mp4");let v=Video::open_mode(h,inst,&path,Rect::new(0,0,320,240),true).expect("silent H264/AAC source");
  let s=v.surface.as_ref().unwrap();assert_eq!(GetWindowLongPtrW(s.hwnd,-20)&0x80000,0,"surface must not be layered");assert_eq!(s.data.owner,h);assert_eq!(s.data.timeline.get(),0);
  let(mut ready,mut seeked)=(false,false);let until=Instant::now()+Duration::from_secs(12);while !ready&&Instant::now()<until{pump(&v,h,&mut ready,&mut seeked);std::thread::sleep(Duration::from_millis(20));}assert!(ready,"silent media item not selected");assert!(v.play());
  let until=Instant::now()+Duration::from_secs(8);let mut advancing=false;while Instant::now()<until{pump(&v,h,&mut ready,&mut seeked);if v.times().is_some_and(|(p,d)|p>2_000_000&&d>60_000_000){advancing=true;break;}std::thread::sleep(Duration::from_millis(25));}assert!(advancing,"silent video clock did not advance");
  assert!(v.seek_absolute(40_000_000));let until=Instant::now()+Duration::from_secs(5);while Instant::now()<until{pump(&v,h,&mut ready,&mut seeked);if seeked&&v.position().is_some_and(|p|p>30_000_000){break;}std::thread::sleep(Duration::from_millis(25));}assert!(seeked,"silent video seek not acknowledged");
  println!("REAL SILENT VIDEO PREVIEW PASS");
 }}
 #[test] fn real_mp3_playback_clock_and_seek(){unsafe{
  let hr=CoInitializeEx(null_mut(),2);assert!(hr>=0,"COM init: {hr:#x}");let _apartment=Apartment;
  let h=CreateWindowExW(0,wide("STATIC").as_ptr(),wide("Aurora clock QA").as_ptr(),0x80000000,0,0,1,1,0,0,GetModuleHandleW(null()),null_mut());
  assert_ne!(h,0,"QA window creation failed");let _window=Window(h);
  let path=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("aurora-tone-2.mp3");
  let v=Video::open_audio(h,&path).expect("Real MFPlay audio open");
  let(mut ready,mut seeked)=(false,false);
  let until=Instant::now()+Duration::from_secs(12);
  while !ready&&Instant::now()<until{pump(&v,h,&mut ready,&mut seeked);std::thread::sleep(Duration::from_millis(20));}
  assert!(ready,"MFPlay MEDIAITEM_SET not delivered");
  v.audio(0.,true);assert!(v.play(),"Real MFPlay Play failed");
  let until=Instant::now()+Duration::from_secs(8);let mut times=None;
  while Instant::now()<until{
   pump(&v,h,&mut ready,&mut seeked);times=v.times();
   if times.is_some_and(|(p,d)|p>=5_000_000&&d>=80_000_000){break;}
   std::thread::sleep(Duration::from_millis(40));
  }
  let(p,d)=times.expect("MFPlay GetPosition/GetDuration failed; see trace");
  assert!(p>=5_000_000&&d>=80_000_000,"Real clock did not advance: position={p} duration={d}");
  assert!(v.seek_absolute(40_000_000),"Real MFPlay SetPosition failed");
  let until=Instant::now()+Duration::from_secs(5);let mut pos=None;
  while Instant::now()<until{pump(&v,h,&mut ready,&mut seeked);pos=v.position();if seeked&&pos.is_some_and(|p|p>=35_000_000&&p<=85_000_000){break;}std::thread::sleep(Duration::from_millis(40));}
  assert!(seeked&&pos.is_some_and(|p|p>=35_000_000&&p<=85_000_000),"Real seek not confirmed: event={seeked} pos={pos:?}");
  eprintln!("REAL MFPLAY PASS: first={p}, duration={d}, seek={pos:?}");
 }}
 #[test] fn real_eq_audio_effect(){unsafe{
  use crate::music_eq::{Settings,Shared};use std::sync::atomic::Ordering;
  let hr=CoInitializeEx(null_mut(),2);assert!(hr>=0,"COM init: {hr:#x}");let _apartment=Apartment;
  let h=CreateWindowExW(0,wide("STATIC").as_ptr(),wide("Aurora EQ QA").as_ptr(),0x80000000,0,0,1,1,0,0,GetModuleHandleW(null()),null_mut());assert_ne!(h,0);let _window=Window(h);
  for file in ["aurora-tone-2.mp3","aurora-tone-3.flac"]{
   let path=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(file);
   let mut settings=Settings{auto:false,..Settings::default()};settings.bands[if file.ends_with("mp3"){4}else{3}]=6;let shared=Shared::new(settings);
   let v=Video::open_audio_effect(h,&path,Some(shared.clone())).expect("MFPlay required EQ insert");let(mut ready,mut seeked)=(false,false);
   let until=Instant::now()+Duration::from_secs(12);while !ready&&Instant::now()<until{pump(&v,h,&mut ready,&mut seeked);std::thread::sleep(Duration::from_millis(20));}assert!(ready,"EQ MEDIAITEM_SET missing: {file}");v.audio(0.,true);assert!(v.play());
   let until=Instant::now()+Duration::from_secs(8);while Instant::now()<until{pump(&v,h,&mut ready,&mut seeked);if shared.changed.load(Ordering::Relaxed)>1000&&v.position().is_some_and(|p|p>5_000_000){break;}std::thread::sleep(Duration::from_millis(30));}
   let frames=shared.frames.load(Ordering::Relaxed);let changed=shared.changed.load(Ordering::Relaxed);assert!(frames>1000&&changed>1000,"EQ not processing real samples: {file} frames={frames} changed={changed}");assert!(v.position().is_some_and(|p|p>5_000_000));
   shared.set(Settings::default());assert!(v.seek_absolute(40_000_000));let until=Instant::now()+Duration::from_secs(5);while !seeked&&Instant::now()<until{pump(&v,h,&mut ready,&mut seeked);std::thread::sleep(Duration::from_millis(30));}assert!(seeked,"EQ seek not confirmed");
   // After the seek, Flat must continue processing frames without modifying them.
   let until=Instant::now()+Duration::from_millis(250);while Instant::now()<until{pump(&v,h,&mut ready,&mut seeked);std::thread::sleep(Duration::from_millis(20));}let base_frames=shared.frames.load(Ordering::Relaxed);let base_changed=shared.changed.load(Ordering::Relaxed);let until=Instant::now()+Duration::from_secs(3);while Instant::now()<until{pump(&v,h,&mut ready,&mut seeked);if shared.frames.load(Ordering::Relaxed)>base_frames+1000{break;}std::thread::sleep(Duration::from_millis(30));}assert!(shared.frames.load(Ordering::Relaxed)>base_frames+1000,"EQ stopped after Flat/seek");assert_eq!(shared.changed.load(Ordering::Relaxed),base_changed,"Flat mutated PCM");eprintln!("REAL EQ PASS {file}: frames={frames} changed={changed}");
  }
 }}

 #[test] fn real_replaygain_audio_effect(){unsafe{
  use crate::music_eq::{Settings,Shared};use std::sync::atomic::Ordering;
  let hr=CoInitializeEx(null_mut(),2);assert!(hr>=0);let _apartment=Apartment;
  let h=CreateWindowExW(0,wide("STATIC").as_ptr(),wide("Aurora RG QA").as_ptr(),0x80000000,0,0,1,1,0,0,GetModuleHandleW(null()),null_mut());assert_ne!(h,0);let _window=Window(h);
  for file in ["aurora-rg.mp3","aurora-rg.flac"]{
   let path=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(file);
   let db=crate::music_rg::read(&path).db().expect("ReplayGain tag");assert_eq!(db,-7.25);
   let shared=Shared::new(Settings::default());shared.set_rg(db);shared.tap_enable(true);
   let v=Video::open_audio_effect(h,&path,Some(shared.clone())).expect("RG MFT insert");let(mut ready,mut seeked)=(false,false);
   let until=Instant::now()+Duration::from_secs(12);while !ready&&Instant::now()<until{pump(&v,h,&mut ready,&mut seeked);std::thread::sleep(Duration::from_millis(20));}assert!(ready,"RG MEDIAITEM_SET missing: {file}");v.audio(0.,true);assert!(v.play());
   let until=Instant::now()+Duration::from_secs(8);let mut measured=None;
   while Instant::now()<until{pump(&v,h,&mut ready,&mut seeked);if v.position().is_some_and(|p|p>5_000_000){if let Some((pcm,rate,ch))=shared.snapshot(){if pcm.len()/ch>=1024{let rms=(pcm.iter().map(|&v|v as f64*v as f64).sum::<f64>()/pcm.len()as f64).sqrt();let bars=crate::music::spectrum_channels(&pcm,rate,ch);if rms>0.005{measured=Some((rms,bars));break;}}}}std::thread::sleep(Duration::from_millis(30));}
   let(rms,bars)=measured.expect("No real post-DSP PCM");assert!((0.012..0.040).contains(&rms),"Unexpected normalized RMS: {file}: {rms}");assert!(bars.iter().any(|&x|x>0.03));assert!(shared.changed.load(Ordering::Relaxed)>1000);assert_eq!(shared.clipped.load(Ordering::Relaxed),0);shared.tap_enable(false);assert!(shared.snapshot().is_none());eprintln!("REAL RG PASS {file}: gain={db} dB rms={rms:.6}");
  }
 }}

}

#[cfg(test)]mod media_surface_tests{use super::*;#[test]fn timeline_seek_bounds(){assert_eq!(seek_fraction(0,10,100,1000),Some(0));assert_eq!(seek_fraction(60,10,100,1000),Some(500));assert_eq!(seek_fraction(110,10,100,1000),Some(999));assert_eq!(seek_fraction(60,10,0,1000),None);assert_eq!(seek_fraction(60,10,100,0),None);println!("MEDIA TIMELINE SEEK BOUNDS PASS");}}
