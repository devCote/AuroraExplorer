//! Shared WASAPI endpoint selection and nonblocking Core Audio notifications.
use super::{guid,ok,Com,Guid,P,ENUM_CLS,ENUM_IID,CoCreateInstance};
use crate::win::{H,PostMessageW};
use std::{ptr::null_mut,sync::atomic::{AtomicU32,AtomicBool,AtomicIsize,Ordering},path::Path};
pub(crate) const WM_AUDIO_DEVICE:u32=0x800a;
const NOTIFY_IID:Guid=guid(0x7991eec9,0x7e89,0x4d85,[0x83,0x90,0x6c,0x70,0x3c,0xec,0x60,0xc0]);
const UNKNOWN_IID:Guid=guid(0,0,0,[0xc0,0,0,0,0,0,0,0x46]);
#[repr(C)]struct Key{fmt:Guid,pid:u32}
const FRIENDLY:Key=Key{fmt:guid(0xa45c254e,0xdf1c,0x4efd,[0x80,0x20,0x67,0xd1,0x46,0xa8,0x50,0xe0]),pid:14};
#[link(name="ole32")]extern "system"{fn CoTaskMemFree(p:P);fn PropVariantClear(p:P)->i32;}
#[repr(C)]struct Variant{vt:u16,r1:u16,r2:u16,r3:u16,data:[usize;2]}
fn equal(a:&Guid,b:&Guid)->bool{a.a==b.a&&a.b==b.b&&a.c==b.c&&a.d==b.d}
unsafe fn enumerator()->Result<Com,String>{let mut p=null_mut();let hr=CoCreateInstance(&ENUM_CLS,null_mut(),1,&ENUM_IID,&mut p);Com::checked(hr,p,"MMDeviceEnumerator")}
unsafe fn read_wide(p:*const u16)->Option<String>{if p.is_null(){return None;}let mut n=0;while n<32768&&*p.add(n)!=0{n+=1;}if n==32768{None}else{Some(String::from_utf16_lossy(std::slice::from_raw_parts(p,n)))}}
unsafe fn id(dev:&Com)->Result<String,String>{let f:unsafe extern "system" fn(P,*mut *mut u16)->i32=std::mem::transmute(dev.slot(5));let mut p=null_mut();let hr=f(dev.0,&mut p);let out=if hr<0{Err(format!("GetId: {:#010x}",hr as u32))}else{read_wide(p).ok_or_else(||"Invalid endpoint ID".into())};if !p.is_null(){CoTaskMemFree(p.cast());}out}
unsafe fn state(dev:&Com)->Result<u32,String>{let f:unsafe extern "system" fn(P,*mut u32)->i32=std::mem::transmute(dev.slot(6));let mut n=0;ok(f(dev.0,&mut n),"GetState")?;Ok(n)}
unsafe fn friendly(dev:&Com)->String{let open:unsafe extern "system" fn(P,u32,*mut P)->i32=std::mem::transmute(dev.slot(4));let mut p=null_mut();let hr=open(dev.0,0,&mut p);let Ok(store)=Com::checked(hr,p,"OpenPropertyStore")else{return String::new();};let get:unsafe extern "system" fn(P,*const Key,*mut Variant)->i32=std::mem::transmute(store.slot(5));let mut v:Variant=std::mem::zeroed();let hr=get(store.0,&FRIENDLY,&mut v);let name=if hr>=0&&v.vt==31{read_wide(v.data[0]as *const u16).unwrap_or_default()}else{String::new()};PropVariantClear((&mut v as *mut Variant).cast());name}
unsafe fn get(en:&Com,chosen:Option<&str>)->Result<Com,String>{let mut p=null_mut();let hr=if let Some(s)=chosen{if s.is_empty()||s.contains('\0'){return Err("Invalid endpoint ID".into());}let w:Vec<u16>=s.encode_utf16().chain(Some(0)).collect();let f:unsafe extern "system" fn(P,*const u16,*mut P)->i32=std::mem::transmute(en.slot(5));f(en.0,w.as_ptr(),&mut p)}else{let f:unsafe extern "system" fn(P,i32,i32,*mut P)->i32=std::mem::transmute(en.slot(4));f(en.0,0,1,&mut p)};let dev=Com::checked(hr,p,"Audio endpoint")?;if state(&dev)?&1==0{return Err("Audio endpoint not active".into());}Ok(dev)}
pub(super) unsafe fn get_device(chosen:Option<&str>)->Result<Com,String>{get(&enumerator()?,chosen)}
#[derive(Clone,Debug,PartialEq,Eq)]pub(crate) struct Device{pub id:String,pub name:String}
fn describe(dev:&Com)->Result<Device,String>{unsafe{let id=id(dev)?;let name=friendly(dev);Ok(Device{name:if name.is_empty(){id.clone()}else{name},id})}}
pub(crate) fn list()->Result<Vec<Device>,String>{unsafe{let en=enumerator()?;let f:unsafe extern "system" fn(P,i32,u32,*mut P)->i32=std::mem::transmute(en.slot(3));let mut p=null_mut();let hr=f(en.0,0,1,&mut p);let c=Com::checked(hr,p,"EnumAudioEndpoints")?;let count:unsafe extern "system" fn(P,*mut u32)->i32=std::mem::transmute(c.slot(3));let item:unsafe extern "system" fn(P,u32,*mut P)->i32=std::mem::transmute(c.slot(4));let mut n=0;ok(count(c.0,&mut n),"GetCount")?;if n>1024{return Err("Too many endpoints".into());}let mut out=Vec::new();for i in 0..n{p=null_mut();let hr=item(c.0,i,&mut p);let dev=Com::checked(hr,p,"Endpoint item")?;if let Ok(d)=describe(&dev){out.push(d);}}out.sort_by(|a,b|a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(||a.id.cmp(&b.id)));Ok(out)}}
#[derive(Clone,Debug,PartialEq,Eq)]pub(crate) struct Settings{pub id:Option<String>,pub recovery:bool,pub fallback:bool}
impl Default for Settings{fn default()->Self{Self{id:None,recovery:true,fallback:true}}}
impl Settings{
 fn parse(s:&str)->Self{let mut l=s.lines();if l.next()!=Some("AURORA-DEVICE-1"){return Self::default();}let recovery=l.next().map_or(true,|x|x!="0");let fallback=l.next().map_or(true,|x|x!="0");let id=l.next().filter(|x|!x.is_empty()&&!x.contains('\0')&&x.len()<32768).map(str::to_string);Self{id,recovery,fallback}}
 fn encode(&self)->String{format!("AURORA-DEVICE-1\n{}\n{}\n{}\n",u8::from(self.recovery),u8::from(self.fallback),self.id.as_deref().unwrap_or(""))}
 pub fn load(p:&Path)->Self{std::fs::read_to_string(p).map(|s|Self::parse(&s)).unwrap_or_default()}
 pub fn save(&self,p:&Path)->Result<(),String>{if let Some(parent)=p.parent(){std::fs::create_dir_all(parent).map_err(|e|e.to_string())?;}std::fs::write(p,self.encode()).map_err(|e|e.to_string())}
 pub fn resolve(&self)->Result<Device,String>{unsafe{let en=enumerator()?;match get(&en,self.id.as_deref()){Ok(dev)=>describe(&dev),Err(e) if self.id.is_some()&&self.fallback=>{let dev=get(&en,None).map_err(|x|format!("Selected endpoint unavailable: {e}; default: {x}"))?;describe(&dev)},Err(e)=>Err(e)}}}
}
pub(crate) fn invalidated(e:&str)->bool{let s=e.to_ascii_lowercase();["0x88890004","0x88890026","0x88890010","0x80070490","audio endpoint not active"].iter().any(|x|s.contains(*x))}
// Callback only sets an atomic flag and posts a message. No Core Audio calls,
// blocking locks, or release of other COM objects from a callback.
#[repr(C)]struct Notify{vt:*const Vtable,refs:AtomicU32,dirty:AtomicBool,hwnd:AtomicIsize}
#[repr(C)]struct Vtable{query:unsafe extern "system" fn(*mut Notify,*const Guid,*mut P)->i32,add:unsafe extern "system" fn(*mut Notify)->u32,release:unsafe extern "system" fn(*mut Notify)->u32,state:unsafe extern "system" fn(*mut Notify,*const u16,u32)->i32,added:unsafe extern "system" fn(*mut Notify,*const u16)->i32,removed:unsafe extern "system" fn(*mut Notify,*const u16)->i32,default:unsafe extern "system" fn(*mut Notify,i32,i32,*const u16)->i32,property:unsafe extern "system" fn(*mut Notify,*const u16,Key)->i32}
static VT:Vtable=Vtable{query,add,release,state:changed_state,added:changed,removed:changed,default:changed_default,property:changed_property};
unsafe extern "system" fn query(this:*mut Notify,iid:*const Guid,out:*mut P)->i32{if out.is_null(){return 0x80004003u32 as i32;}*out=null_mut();if iid.is_null(){return 0x80004003u32 as i32;}if equal(&*iid,&UNKNOWN_IID)||equal(&*iid,&NOTIFY_IID){*out=this.cast();add(this);0}else{0x80004002u32 as i32}}
unsafe extern "system" fn add(this:*mut Notify)->u32{(*this).refs.fetch_add(1,Ordering::Relaxed)+1}
unsafe extern "system" fn release(this:*mut Notify)->u32{let n=(*this).refs.fetch_sub(1,Ordering::AcqRel)-1;if n==0{drop(Box::from_raw(this));}n}
unsafe fn signal(this:*mut Notify){if !(*this).dirty.swap(true,Ordering::AcqRel){let h=(*this).hwnd.load(Ordering::Acquire);if h!=0{PostMessageW(h,WM_AUDIO_DEVICE,0,0);}}}
unsafe extern "system" fn changed_state(this:*mut Notify,_:*const u16,_:u32)->i32{signal(this);0}
unsafe extern "system" fn changed(this:*mut Notify,_:*const u16)->i32{signal(this);0}
unsafe extern "system" fn changed_default(this:*mut Notify,flow:i32,role:i32,_:*const u16)->i32{if flow==0&&role==1{signal(this);}0}
unsafe extern "system" fn changed_property(_:*mut Notify,_:*const u16,_:Key)->i32{0}
pub(crate) struct Watch{en:Com,notify:*mut Notify}
impl Watch{pub fn new(hwnd:H)->Result<Self,String>{unsafe{let en=enumerator()?;let notify=Box::into_raw(Box::new(Notify{vt:&VT,refs:AtomicU32::new(1),dirty:AtomicBool::new(false),hwnd:AtomicIsize::new(hwnd)}));let reg:unsafe extern "system" fn(P,P)->i32=std::mem::transmute(en.slot(6));let hr=reg(en.0,notify.cast());if hr<0{release(notify);return Err(format!("RegisterEndpointNotificationCallback: {:#010x}",hr as u32));}Ok(Self{en,notify})}}pub fn take_changed(&self)->bool{unsafe{(*self.notify).dirty.swap(false,Ordering::AcqRel)}}}
impl Drop for Watch{fn drop(&mut self){unsafe{(*self.notify).hwnd.store(0,Ordering::Release);let unreg:unsafe extern "system" fn(P,P)->i32=std::mem::transmute(self.en.slot(7));let hr=unreg(self.en.0,self.notify.cast());if hr>=0{release(self.notify);}else{ // Preserve callback lifetime if Windows refuses to unregister.
 crate::video::clock_trace(format_args!("DEVICE UNREGISTER FAILED {:#010x}",hr as u32));
}}}}
#[test]fn device_settings_roundtrip(){let s=Settings{id:Some("{device-id}".into()),recovery:false,fallback:true};assert_eq!(Settings::parse(&s.encode()),s);assert_eq!(Settings::parse("garbage"),Settings::default());assert!(invalidated("GetCurrentPadding: HRESULT 0x88890004"));assert!(!invalidated("PCM producer underrun"));println!("DEVICE SETTINGS PASS");}
#[test]fn device_callback_abi(){unsafe{assert_eq!(std::mem::size_of::<Key>(),20);assert_eq!(std::mem::size_of::<Variant>(),24);let p=Box::into_raw(Box::new(Notify{vt:&VT,refs:AtomicU32::new(1),dirty:AtomicBool::new(false),hwnd:AtomicIsize::new(0)}));let mut out=null_mut();assert_eq!(query(p,&NOTIFY_IID,&mut out),0);assert_eq!(out,p.cast());assert_eq!(release(p),1);changed_default(p,1,1,std::ptr::null());assert!(!(*p).dirty.load(Ordering::Acquire));changed_default(p,0,1,std::ptr::null());assert!((*p).dirty.swap(false,Ordering::AcqRel));changed_state(p,std::ptr::null(),8);assert!((*p).dirty.load(Ordering::Acquire));assert_eq!(release(p),0);println!("DEVICE CALLBACK ABI PASS");}}
#[test]fn real_device_enumeration(){unsafe{let _apt=super::Apartment::new().unwrap();let d=Settings::default().resolve().unwrap();let all=list().unwrap();assert!(all.iter().any(|x|x.id==d.id));let explicit=Settings{id:Some(d.id.clone()),recovery:true,fallback:false};assert_eq!(explicit.resolve().unwrap().id,d.id);let bad=Settings{id:Some("Aurora-invalid-endpoint-QA".into()),recovery:true,fallback:false};assert!(bad.resolve().is_err());let fallback=Settings{fallback:true,..bad};assert_eq!(fallback.resolve().unwrap().id,d.id);let w=Watch::new(0).unwrap();drop(w);let mut out=super::Output::open_on(48000,2,Some(&d.id)).unwrap();out.submit(&vec![0.;out.capacity as usize*2]).unwrap();out.start().unwrap();out.stop().unwrap();println!("REAL DEVICE ENUMERATION PASS: {} ({} devices)",d.name,all.len());}}
