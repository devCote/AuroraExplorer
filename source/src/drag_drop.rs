//! Native OLE file drag and drop. External transfers advertise COPY only;
//! internal Shift+drop keeps the existing explicit move confirmation.
use crate::win::{self,H,Guid,Point};
use std::{ffi::c_void,path::PathBuf,ptr::null_mut,sync::atomic::{AtomicU32,Ordering}};
type P=*mut c_void;
const COPY:u32=1;
const UNKNOWN:Guid=Guid{a:0,b:0,c:0,d:[0xc0,0,0,0,0,0,0,0x46]};
const DROP_TARGET:Guid=Guid{a:0x00000122,b:0,c:0,d:[0xc0,0,0,0,0,0,0,0x46]};
const DATA_OBJECT:Guid=Guid{a:0x0000010e,b:0,c:0,d:[0xc0,0,0,0,0,0,0,0x46]};
const BHID_DATA:Guid=Guid{a:0xb8c0bd9f,b:0xed24,c:0x455c,d:[0x83,0xe6,0xd5,0x39,0x0c,0x4f,0xe8,0xc4]};
#[link(name="ole32")] extern "system"{
 fn OleInitialize(r:P)->i32;fn OleUninitialize();fn RegisterDragDrop(h:H,target:P)->i32;fn RevokeDragDrop(h:H)->i32;
 fn ReleaseStgMedium(m:*mut Medium);
}
#[link(name="shell32")] extern "system"{
 fn ILCreateFromPathW(path:*const u16)->P;fn ILFree(p:P);
 fn SHCreateShellItemArrayFromIDLists(count:u32,ids:*const P,out:*mut P)->i32;
 fn SHDoDragDrop(h:H,data:P,source:P,effects:u32,result:*mut u32)->i32;
}
pub struct Apartment(bool);
impl Apartment{pub unsafe fn new()->Self{Self(OleInitialize(null_mut())>=0)}pub fn ready(&self)->bool{self.0}}
impl Drop for Apartment{fn drop(&mut self){if self.0{unsafe{OleUninitialize();}}}}
fn same(a:&Guid,b:&Guid)->bool{a.a==b.a&&a.b==b.b&&a.c==b.c&&a.d==b.d}
unsafe fn slot(p:P,n:usize)->usize{*(*(p as *const *const usize)).add(n)}
struct Com(P);
impl Drop for Com{fn drop(&mut self){if !self.0.is_null(){unsafe{let f:unsafe extern "system" fn(P)->u32=std::mem::transmute(slot(self.0,2));f(self.0);}}}}
struct Ids(Vec<P>);
impl Drop for Ids{fn drop(&mut self){for &p in &self.0{unsafe{ILFree(p);}}}}
unsafe fn data_object(paths:&[PathBuf])->Result<Com,String>{
 if paths.is_empty()||paths.len()>100000||paths.iter().any(|p|!p.is_absolute()||!p.exists()){return Err("Drag source is not a real filesystem item".into());}
 let mut ids=Ids(Vec::with_capacity(paths.len()));for p in paths{let id=ILCreateFromPathW(win::pathw(p).as_ptr());if id.is_null(){return Err(format!("Cannot create Shell item: {}",p.display()));}ids.0.push(id);}
 let mut a=Com(null_mut());let hr=SHCreateShellItemArrayFromIDLists(ids.0.len()as u32,ids.0.as_ptr(),&mut a.0);if hr<0||a.0.is_null(){return Err(format!("Shell item array: {hr:#x}"));}
 let bind:unsafe extern "system" fn(P,P,*const Guid,*const Guid,*mut P)->i32=std::mem::transmute(slot(a.0,3));let mut d=Com(null_mut());let hr=bind(a.0,null_mut(),&BHID_DATA,&DATA_OBJECT,&mut d.0);if hr<0||d.0.is_null(){return Err(format!("Shell data object: {hr:#x}"));}Ok(d)
}
pub unsafe fn start(h:H,paths:&[PathBuf])->Result<(),String>{let d=data_object(paths)?;let mut effect=0;let hr=SHDoDragDrop(h,d.0,null_mut(),COPY,&mut effect);if hr<0{Err(format!("Shell drag failed: {hr:#x}"))}else{Ok(())}}
#[repr(C)]struct Format{format:u16,target:P,aspect:u32,index:i32,tymed:u32}
#[repr(C)]struct Medium{tymed:u32,data:H,release:P}
fn format()->Format{Format{format:15,target:null_mut(),aspect:1,index:-1,tymed:1}}
unsafe fn supports(data:P)->bool{if data.is_null(){return false;}let f:unsafe extern "system" fn(P,*const Format)->i32=std::mem::transmute(slot(data,5));f(data,&format())==0}
unsafe fn paths(data:P)->Vec<PathBuf>{if data.is_null(){return vec![];}let f:unsafe extern "system" fn(P,*const Format,*mut Medium)->i32=std::mem::transmute(slot(data,3));let mut m:Medium=std::mem::zeroed();if f(data,&format(),&mut m)<0{return vec![];}let out=if m.tymed==1&&m.data!=0{win::read_drop(m.data)}else{vec![]};ReleaseStgMedium(&mut m);out}
#[repr(C)]struct Target{vt:*const Vt,refs:AtomicU32,hwnd:H,has_files:bool}
#[repr(C)]struct Vt{
 query:unsafe extern "system" fn(*mut Target,*const Guid,*mut P)->i32,
 add:unsafe extern "system" fn(*mut Target)->u32,
 release:unsafe extern "system" fn(*mut Target)->u32,
 enter:unsafe extern "system" fn(*mut Target,P,u32,Point,*mut u32)->i32,
 over:unsafe extern "system" fn(*mut Target,u32,Point,*mut u32)->i32,
 leave:unsafe extern "system" fn(*mut Target)->i32,
 drop_files:unsafe extern "system" fn(*mut Target,P,u32,Point,*mut u32)->i32,
}
unsafe extern "system" fn query(t:*mut Target,iid:*const Guid,out:*mut P)->i32{if out.is_null(){return 0x80004003u32 as i32;}*out=null_mut();if iid.is_null(){return 0x80004003u32 as i32;}if same(&*iid,&UNKNOWN)||same(&*iid,&DROP_TARGET){*out=t.cast();add(t);0}else{0x80004002u32 as i32}}
unsafe extern "system" fn add(t:*mut Target)->u32{(*t).refs.fetch_add(1,Ordering::Relaxed)+1}
unsafe extern "system" fn release(t:*mut Target)->u32{let n=(*t).refs.fetch_sub(1,Ordering::AcqRel)-1;if n==0{drop(Box::from_raw(t));}n}
unsafe fn effect(t:*mut Target,mut p:Point,e:*mut u32)->i32{if e.is_null(){return 0x80004003u32 as i32;}let allowed=*e&COPY!=0;*e=0;if allowed&&(*t).has_files&&win::ScreenToClient((*t).hwnd,&mut p)!=0&&crate::app::ole_can_drop(p){*e=COPY;}0}
unsafe extern "system" fn enter(t:*mut Target,d:P,_keys:u32,p:Point,e:*mut u32)->i32{(*t).has_files=supports(d);effect(t,p,e)}
unsafe extern "system" fn over(t:*mut Target,_keys:u32,p:Point,e:*mut u32)->i32{effect(t,p,e)}
unsafe extern "system" fn leave(t:*mut Target)->i32{(*t).has_files=false;0}
unsafe extern "system" fn drop_files(t:*mut Target,d:P,_keys:u32,mut p:Point,e:*mut u32)->i32{
 if e.is_null(){return 0x80004003u32 as i32;}let allowed=*e&COPY!=0;*e=0;(*t).has_files=false;
 if allowed&&win::ScreenToClient((*t).hwnd,&mut p)!=0&&crate::app::ole_can_drop(p){let files=paths(d);if !files.is_empty()&&crate::app::ole_receive(p,files){*e=COPY;}}0
}
static VT:Vt=Vt{query,add,release,enter,over,leave,drop_files};
pub struct Registration(H);
impl Registration{pub unsafe fn new(h:H)->Option<Self>{let t=Box::into_raw(Box::new(Target{vt:&VT,refs:AtomicU32::new(1),hwnd:h,has_files:false}));let hr=RegisterDragDrop(h,t.cast());release(t);if hr>=0{Some(Self(h))}else{None}}pub unsafe fn revoke(&mut self){if self.0!=0{RevokeDragDrop(self.0);self.0=0;}}}
impl Drop for Registration{fn drop(&mut self){unsafe{self.revoke();}}}
#[cfg(test)]mod tests{use super::*;
 #[test]fn native_data_object_and_target_abi(){unsafe{
  assert_eq!(std::mem::size_of::<Format>(),32);assert_eq!(std::mem::size_of::<Medium>(),24);assert_eq!(std::mem::size_of::<Point>(),8);
  let apt=Apartment::new();assert!(apt.ready());let root=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures");let selected=vec![root.join("browse.zip"),root.join("browse.7z")];let d=data_object(&selected).unwrap();assert!(supports(d.0));let actual=paths(d.0);assert_eq!(actual.len(),2);for p in &selected{assert!(actual.iter().any(|a|a==p||std::fs::canonicalize(a).ok()==std::fs::canonicalize(p).ok()));}
  let h=win::CreateWindowExW(0,win::wide("STATIC").as_ptr(),win::wide("Aurora OLE QA").as_ptr(),0x80000000,0,0,1,1,0,0,win::GetModuleHandleW(std::ptr::null()),null_mut());assert_ne!(h,0);let mut reg=Registration::new(h).expect("RegisterDragDrop");reg.revoke();win::DestroyWindow(h);println!("NATIVE OLE FILE DRAG DROP PASS");
 }}
}
