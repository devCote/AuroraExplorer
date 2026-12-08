//! Desktop SMTC publisher. No audio processing, global hooks, or polling thread.
//! ABI verified against Windows SDK SystemMediaTransportControlsInterop.h and
//! Windows.Media / Windows.Storage.Streams metadata. All calls on GUI STA;
//! agile delegates only post token-tagged messages to the owning HWND.
use crate::win::{H,Guid,Bitmap,GetObjectW,CreateCompatibleDC,DeleteDC,PostMessageW};
use std::{ffi::c_void,ptr::null_mut,sync::atomic::{AtomicU32,AtomicUsize,Ordering},time::Instant};
type P=*mut c_void;
type R<T>=Result<T,String>;
pub const WM_SMTC_BUTTON:u32=0x8011;
pub const WM_SMTC_SEEK:u32=0x8012;
const E_POINTER:i32=0x80004003u32 as i32;
const E_NOINTERFACE:i32=0x80004002u32 as i32;
const fn guid(n:u128)->Guid{let b=n.to_be_bytes();Guid{a:(n>>96)as u32,b:(n>>80)as u16,c:(n>>64)as u16,d:[b[8],b[9],b[10],b[11],b[12],b[13],b[14],b[15]]}}
const INTEROP:Guid=guid(0xddb0472dc9114a1f86d9dc3d71a95f5a);
const CONTROL:Guid=guid(0x99fa3ff4174242a6902e087d41f965ec);
const CONTROL2:Guid=guid(0xea98d2f67f3c4af2a58672889808efb1);
const TIMELINE:Guid=guid(0x5125316ac3a2475b850793534dc88f15);
const MUSIC2:Guid=guid(0x0036846297d344b9b00f008afcefaf18);
const STREAM:Guid=guid(0x905a0fe1bc5311df8c49001e4fc686da);
const STREAM_REF:Guid=guid(0x857309dc3fbf4e7d986fef3b1a07a964);
const UNKNOWN:Guid=guid(0x0000000000000000c000000000000046);
const AGILE:Guid=guid(0x94ea2b94e9cc49e0c0ffee64ca8f5b90);
const MARSHAL:Guid=guid(0x0000000300000000c000000000000046);
// UUIDv5 of the canonical WinRT TypedEventHandler runtime-class signatures.
const BUTTON_HANDLER:Guid=guid(0x0557e9967b235baeaa81ea0d671143a4);
const SEEK_HANDLER:Guid=guid(0x44e34f15bdc050a7ace439e91fb753f1);
#[link(name="runtimeobject")]
extern "system"{fn RoInitialize(kind:u32)->i32;fn RoUninitialize();fn RoGetActivationFactory(class:P,iid:*const Guid,out:*mut P)->i32;fn RoActivateInstance(class:P,out:*mut P)->i32;fn WindowsCreateString(s:*const u16,n:u32,out:*mut P)->i32;fn WindowsDeleteString(s:P)->i32;}
#[link(name="ole32")]extern "system"{fn CoCreateFreeThreadedMarshaler(outer:P,out:*mut P)->i32;}
#[link(name="shlwapi")]extern "system"{fn SHCreateMemStream(data:*const u8,len:u32)->P;}
#[link(name="shcore")]extern "system"{fn CreateRandomAccessStreamOverStream(stream:P,options:u32,iid:*const Guid,out:*mut P)->i32;}
#[link(name="gdi32")]extern "system"{fn GetDIBits(dc:H,bmp:H,start:u32,lines:u32,bits:P,info:P,usage:u32)->i32;}
fn hr(code:i32,label:&str)->R<()>{if code<0{Err(format!("SMTC {label}: 0x{:08x}",code as u32))}else{Ok(())}}
pub(crate) fn report(msg:&str){trace(msg)}
fn trace(msg:&str){if let Some(path)=std::env::var_os("AURORA_SMTC_TRACE"){use std::io::Write;if let Ok(mut f)=std::fs::OpenOptions::new().create(true).append(true).open(path){let _=writeln!(f,"{msg}");}}}
unsafe fn slot(p:P,n:usize)->usize{*(*(p as *const *const usize)).add(n)}
struct Com(P);
impl Com{unsafe fn own(p:P)->R<Self>{if p.is_null(){Err("SMTC null COM interface".into())}else{Ok(Self(p))}}
 unsafe fn query(&self,id:&Guid)->R<Self>{let mut p=null_mut();let f:unsafe extern "system" fn(P,*const Guid,*mut P)->i32=std::mem::transmute(slot(self.0,0));hr(f(self.0,id,&mut p),"QueryInterface")?;Self::own(p)}
 unsafe fn get(&self,n:usize)->R<Self>{let mut p=null_mut();let f:unsafe extern "system" fn(P,*mut P)->i32=std::mem::transmute(slot(self.0,n));hr(f(self.0,&mut p),"get interface")?;Self::own(p)}
 unsafe fn set_i32(&self,n:usize,v:i32)->R<()>{let f:unsafe extern "system" fn(P,i32)->i32=std::mem::transmute(slot(self.0,n));hr(f(self.0,v),"set enum")}
 unsafe fn set_bool(&self,n:usize,v:bool)->R<()>{let f:unsafe extern "system" fn(P,u8)->i32=std::mem::transmute(slot(self.0,n));hr(f(self.0,v as u8),"set boolean")}
 unsafe fn set_i64(&self,n:usize,v:i64)->R<()>{let f:unsafe extern "system" fn(P,i64)->i32=std::mem::transmute(slot(self.0,n));hr(f(self.0,v),"set time")}
 unsafe fn set_ptr(&self,n:usize,v:P)->R<()>{let f:unsafe extern "system" fn(P,P)->i32=std::mem::transmute(slot(self.0,n));hr(f(self.0,v),"set object")}
 unsafe fn set_text(&self,n:usize,s:&str)->R<()>{let s=Hs::new(s)?;self.set_ptr(n,s.0)}
 unsafe fn call(&self,n:usize)->R<()>{let f:unsafe extern "system" fn(P)->i32=std::mem::transmute(slot(self.0,n));hr(f(self.0),"call")}
 unsafe fn add(&self,n:usize,h:&Com)->R<i64>{let mut token=0;let f:unsafe extern "system" fn(P,P,*mut i64)->i32=std::mem::transmute(slot(self.0,n));hr(f(self.0,h.0,&mut token),"subscribe")?;Ok(token)}
}
impl Drop for Com{fn drop(&mut self){unsafe{let f:unsafe extern "system" fn(P)->u32=std::mem::transmute(slot(self.0,2));f(self.0);}}}
struct Hs(P);impl Hs{unsafe fn new(s:&str)->R<Self>{let v:Vec<u16>=s.encode_utf16().collect();let mut p=null_mut();hr(WindowsCreateString(v.as_ptr(),v.len()as u32,&mut p),"HSTRING")?;Ok(Self(p))}}
impl Drop for Hs{fn drop(&mut self){unsafe{WindowsDeleteString(self.0);}}}
struct Apartment;impl Apartment{unsafe fn new()->R<Self>{hr(RoInitialize(0),"RoInitialize STA")?;Ok(Self)}}impl Drop for Apartment{fn drop(&mut self){unsafe{RoUninitialize();}}}
unsafe fn factory(name:&str,iid:&Guid)->R<Com>{let s=Hs::new(name)?;let mut p=null_mut();hr(RoGetActivationFactory(s.0,iid,&mut p),"activation factory")?;Com::own(p)}
unsafe fn activate(name:&str,iid:&Guid)->R<Com>{let s=Hs::new(name)?;let mut p=null_mut();hr(RoActivateInstance(s.0,&mut p),"activate")?;Com::own(p)?.query(iid)}
fn same(a:&Guid,b:&Guid)->bool{a.a==b.a&&a.b==b.b&&a.c==b.c&&a.d==b.d}
#[repr(C)]struct Handler{vt:&'static HandlerVt,refs:AtomicU32,hwnd:H,generation:usize,seek:bool,marshaler:Option<Com>}
#[repr(C)]struct HandlerVt{query:unsafe extern "system" fn(*mut Handler,*const Guid,*mut P)->i32,add:unsafe extern "system" fn(*mut Handler)->u32,release:unsafe extern "system" fn(*mut Handler)->u32,invoke:unsafe extern "system" fn(*mut Handler,P,P)->i32}
unsafe extern "system" fn query(h:*mut Handler,iid:*const Guid,out:*mut P)->i32{if out.is_null(){return E_POINTER;}*out=null_mut();if iid.is_null(){return E_POINTER;}let expected=if (*h).seek{&SEEK_HANDLER}else{&BUTTON_HANDLER};if same(&*iid,&UNKNOWN)||same(&*iid,&AGILE)||same(&*iid,expected){*out=h.cast();add_ref(h);0}else if same(&*iid,&MARSHAL){
    // Aggregate the system FTM; the inner IUnknown owns the marshaler, while
    // the returned IMarshal uses the delegate's controlling IUnknown.
    if let Some(m)=&(*h).marshaler{
        let f:unsafe extern "system" fn(P,*const Guid,*mut P)->i32=std::mem::transmute(slot(m.0,0));
        f(m.0,iid,out)
    }else{E_NOINTERFACE}
}else{E_NOINTERFACE}}
unsafe extern "system" fn add_ref(h:*mut Handler)->u32{(*h).refs.fetch_add(1,Ordering::Relaxed)+1}
unsafe extern "system" fn release(h:*mut Handler)->u32{let n=(*h).refs.fetch_sub(1,Ordering::Release)-1;if n==0{std::sync::atomic::fence(Ordering::Acquire);drop(Box::from_raw(h));}n}
fn allowed_button(n:i32)->bool{matches!(n,0|1|2|4|5|6|7)}
unsafe extern "system" fn invoke(h:*mut Handler,_sender:P,args:P)->i32{if args.is_null(){return E_POINTER;}let h=&*h;if h.seek{let mut pos=0i64;let f:unsafe extern "system" fn(P,*mut i64)->i32=std::mem::transmute(slot(args,6));let r=f(args,&mut pos);if r>=0{PostMessageW(h.hwnd,WM_SMTC_SEEK,h.generation,pos.max(0)as isize);}r}else{let mut n=0i32;let f:unsafe extern "system" fn(P,*mut i32)->i32=std::mem::transmute(slot(args,6));let r=f(args,&mut n);if r>=0&&allowed_button(n){PostMessageW(h.hwnd,WM_SMTC_BUTTON,h.generation,n as isize);}r}}
static VT:HandlerVt=HandlerVt{query,add:add_ref,release,invoke};
fn delegate(hwnd:H,generation:usize,seek:bool)->R<Com>{unsafe{
    let h=Box::into_raw(Box::new(Handler{vt:&VT,refs:AtomicU32::new(1),hwnd,generation,seek,marshaler:None}));
    // Keep one outer reference during construction and release it on failure.
    let outer=Com(h.cast());
    let mut p=null_mut();
    hr(CoCreateFreeThreadedMarshaler(outer.0,&mut p),"create delegate marshaler")?;
    (*h).marshaler=Some(Com::own(p)?);
    Ok(outer)
}}
static GENERATION:AtomicUsize=AtomicUsize::new(1);
// Reuse the already loaded thumbnail, encode a bounded 24-bit BMP into memory.
// Failure to publish artwork never prevents title or transport controls.
unsafe fn thumbnail(bmp:H)->R<Com>{let mut b:Bitmap=std::mem::zeroed();if bmp==0||GetObjectW(bmp,std::mem::size_of::<Bitmap>()as i32,(&mut b as *mut Bitmap).cast())==0||!(1..=512).contains(&b.width)||!(1..=512).contains(&b.height){return Err("SMTC no usable thumbnail".into());}let stride=(b.width as usize*3+3)&!3;let bytes=stride*b.height as usize;let mut info=[0u32;10];info[0]=40;info[1]=b.width as u32;info[2]=b.height as u32;info[3]=1|(24<<16);info[5]=bytes as u32;let mut data=vec![0u8;54+bytes];data[..2].copy_from_slice(b"BM");data[2..6].copy_from_slice(&((54+bytes)as u32).to_le_bytes());data[10..14].copy_from_slice(&54u32.to_le_bytes());let dc=CreateCompatibleDC(0);if dc==0{return Err("SMTC bitmap DC failed".into());}let lines=GetDIBits(dc,bmp,0,b.height as u32,data[54..].as_mut_ptr().cast(),info.as_mut_ptr().cast(),0);DeleteDC(dc);if lines!=b.height{return Err("SMTC bitmap read failed".into());}for (i,v) in info.iter().enumerate(){data[14+i*4..18+i*4].copy_from_slice(&v.to_le_bytes());}let stream=Com::own(SHCreateMemStream(data.as_ptr(),data.len()as u32))?;let mut ras=null_mut();hr(CreateRandomAccessStreamOverStream(stream.0,0,&STREAM,&mut ras),"thumbnail stream")?;let ras=Com::own(ras)?;let f=factory("Windows.Storage.Streams.RandomAccessStreamReference",&STREAM_REF)?;let mut r=null_mut();let make:unsafe extern "system" fn(P,P,*mut P)->i32=std::mem::transmute(slot(f.0,8));hr(make(f.0,ras.0,&mut r),"thumbnail reference")?;Com::own(r)}
#[derive(Clone,Copy)]struct Clock{status:i32,position:i64,duration:i64,at:Instant}
fn bounded(pos:i64,dur:i64)->(i64,i64){let d=dur.max(0);(pos.clamp(0,d),d)}
fn clock_due(old:Option<Clock>,status:i32,pos:i64,dur:i64,force:bool,now:Instant)->bool{let Some(c)=old else{return true;};if !force&&c.status==status&&c.duration==dur&&c.position==pos{return false;}let elapsed=now.saturating_duration_since(c.at);let expected=if c.status==3{c.position.saturating_add((elapsed.as_nanos()/100).min(i64::MAX as u128)as i64).min(c.duration)}else{c.position};force||c.status!=status||c.duration!=dur||expected.abs_diff(pos)>7_500_000||elapsed.as_secs()>=10}
pub struct Session{control:Com,updater:Com,control2:Option<Com>,timeline:Option<Com>,button_token:Option<i64>,seek_token:Option<i64>,generation:usize,meta:Option<(String,String,String,H)>,clock:Option<Clock>,timeline_ok:bool,status:i32,_apartment:Apartment}
impl Session{
 pub fn new(hwnd:H)->R<Self>{unsafe{let apartment=Apartment::new()?;let f=factory("Windows.Media.SystemMediaTransportControls",&INTEROP)?;let mut p=null_mut();let get:unsafe extern "system" fn(P,H,*const Guid,*mut P)->i32=std::mem::transmute(slot(f.0,6));hr(get(f.0,hwnd,&CONTROL,&mut p),"GetForWindow")?;let control=Com::own(p)?;drop(f);let updater=control.get(8)?;let control2=control.query(&CONTROL2).ok();let timeline=control2.as_ref().and_then(|_|activate("Windows.Media.SystemMediaTransportControlsTimelineProperties",&TIMELINE).ok());let generation=GENERATION.fetch_add(1,Ordering::Relaxed);let mut s=Self{control,updater,control2,timeline,button_token:None,seek_token:None,generation,meta:None,clock:None,timeline_ok:false,status:-1,_apartment:apartment};s.control.set_bool(11,false)?;for n in [13,15,17,21,23,25,27]{s.control.set_bool(n,true)?;}let handler=delegate(hwnd,generation,false)?;s.button_token=Some(s.control.add(32,&handler).map_err(|e|format!("ButtonPressed: {e}"))?);trace("SMTC ButtonPressed subscribed");if let (Some(c),Some(_))=(&s.control2,&s.timeline){match delegate(hwnd,generation,true).and_then(|d|c.add(13,&d)){Ok(t)=>{s.seek_token=Some(t);trace("SMTC seek subscribed");},Err(e)=>trace(&format!("PlaybackPositionChangeRequested: {e}"))}}trace("SMTC session registered");Ok(s)}}
 pub fn generation(&self)->usize{self.generation}
 pub fn update(&mut self,title:&str,artist:&str,album:&str,bmp:H,playing:bool,position:i64,duration:i64)->R<()>{unsafe{let changed=self.meta.as_ref().map_or(true,|m|m.0!=title||m.1!=artist||m.2!=album||m.3!=bmp);let status=if playing{3}else{4};if changed{self.updater.call(16)?;self.updater.set_i32(7,1)?;let music=self.updater.get(12)?;music.set_text(7,title)?;music.set_text(11,artist)?;if let Ok(m)=music.query(&MUSIC2){let _=m.set_text(7,album);}if bmp!=0{match thumbnail(bmp).and_then(|t|self.updater.set_ptr(11,t.0)){Ok(())=>{},Err(e)=>trace(&e)}}self.updater.call(17)?;self.meta=Some((title.into(),artist.into(),album.into(),bmp));trace(&format!("SMTC metadata: {title}"));}if self.status!=status{self.control.set_i32(7,status)?;self.control.set_bool(11,true)?;self.status=status;trace(&format!("SMTC status {status}"));}let (position,duration)=bounded(position,duration);let now=Instant::now();if duration>0&&clock_due(self.clock,status,position,duration,changed,now){if let (Some(c),Some(t))=(&self.control2,&self.timeline){let result=(||->R<()>{t.set_i64(7,0)?;t.set_i64(9,duration)?;t.set_i64(11,0)?;t.set_i64(13,duration)?;t.set_i64(15,position)?;c.set_ptr(12,t.0)})();if result.is_ok()&&!self.timeline_ok{trace("SMTC timeline published");}self.timeline_ok=result.is_ok();if let Err(e)=result{trace(&e);}self.clock=Some(Clock{status,position,duration,at:now});}}Ok(())}}
}
impl Drop for Session{fn drop(&mut self){unsafe{let _=self.control.set_bool(11,false);let _=self.control.set_i32(7,0);let _=self.updater.call(16);let _=self.updater.call(17);if let Some(t)=self.button_token.take(){let _=self.control.set_i64(33,t);}if let (Some(c),Some(t))=(&self.control2,self.seek_token.take()){let _=c.set_i64(14,t);}trace("SMTC session cleared");}}}
#[cfg(test)]mod tests{use super::*;
 #[test]fn smtc_contract(){unsafe{
    let _apartment=Apartment::new().unwrap();
    assert_eq!(std::mem::size_of::<Guid>(),16);
    assert_eq!(std::mem::size_of::<HandlerVt>(),4*std::mem::size_of::<usize>());
    assert!(allowed_button(0)&&allowed_button(7));assert!(!allowed_button(3)&&!allowed_button(8));
    // Independently specified ABI values, from WinRT signatures and objidl.h.
    let button=Guid{a:0x0557e996,b:0x7b23,c:0x5bae,d:[0xaa,0x81,0xea,0x0d,0x67,0x11,0x43,0xa4]};
    let seek=Guid{a:0x44e34f15,b:0xbdc0,c:0x50a7,d:[0xac,0xe4,0x39,0xe9,0x1f,0xb7,0x53,0xf1]};
    let agile=Guid{a:0x94ea2b94,b:0xe9cc,c:0x49e0,d:[0xc0,0xff,0xee,0x64,0xca,0x8f,0x5b,0x90]};
    let marshal=Guid{a:3,b:0,c:0,d:[0xc0,0,0,0,0,0,0,0x46]};
    for (is_seek,expected,other) in [(false,&button,&seek),(true,&seek,&button)]{
        let h=delegate(0,1,is_seek).unwrap();
        let initial_refs=(*(h.0 as *mut Handler)).refs.load(Ordering::Acquire);
        assert_eq!(h.query(expected).unwrap().0,h.0);
        assert_eq!(h.query(&agile).unwrap().0,h.0);
        assert!(h.query(other).is_err());
        let m=h.query(&marshal).expect("real system IMarshal");
        assert_eq!(m.query(&UNKNOWN).unwrap().0,h.0);
        drop(m);
        assert_eq!((*(h.0 as *mut Handler)).refs.load(Ordering::Acquire),initial_refs);
    }
    println!("SMTC DELEGATE ABI PASS");
 }}
 #[test]fn smtc_clock_policy(){use std::time::Duration;let now=Instant::now();let old=Some(Clock{status:3,position:10_000_000,duration:100_000_000,at:now});assert!(!clock_due(old,3,20_000_000,100_000_000,false,now+Duration::from_secs(1)));assert!(clock_due(old,3,70_000_000,100_000_000,false,now+Duration::from_secs(1)));assert!(clock_due(old,4,10_000_000,100_000_000,false,now));assert_eq!(bounded(-5,10),(0,10));assert_eq!(bounded(20,10),(10,10));println!("SMTC TIMELINE POLICY PASS");}
 #[test]#[ignore="requires interactive Windows media session"]fn real_smtc_publish(){unsafe{use crate::win::{CreateWindowExW,DestroyWindow,GetModuleHandleW,wide};let _apartment=Apartment::new().unwrap();let h=CreateWindowExW(0,wide("STATIC").as_ptr(),wide("Aurora SMTC QA").as_ptr(),0x80000000,0,0,1,1,0,0,GetModuleHandleW(std::ptr::null()),null_mut());assert_ne!(h,0);let control;{let mut s=Session::new(h).expect("SMTC Session::new");assert!(s.button_token.is_some());control=s.control.query(&CONTROL).unwrap();s.update("Aurora SMTC QA","Aurora","QA",0,true,10_000_000,100_000_000).unwrap();let get:unsafe extern "system" fn(P,*mut i32)->i32=std::mem::transmute(slot(s.control.0,6));let mut state=-1;assert!(get(s.control.0,&mut state)>=0);assert_eq!(state,3);s.update("Aurora SMTC QA","Aurora","QA",0,false,20_000_000,100_000_000).unwrap();assert!(get(s.control.0,&mut state)>=0);assert_eq!(state,4);assert!(s.timeline.is_some());assert!(s.timeline_ok);assert!(s.seek_token.is_some());}let mut enabled=1u8;let get:unsafe extern "system" fn(P,*mut u8)->i32=std::mem::transmute(slot(control.0,10));assert!(get(control.0,&mut enabled)>=0);assert_eq!(enabled,0);drop(control);DestroyWindow(h);println!("REAL SMTC PUBLISH PASS");}}
}
