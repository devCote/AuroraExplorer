//! Synchronous, one-input/one-output in-place Media Foundation audio effect.
//! COM state is serialized; DSP parameters are shared with the UI, not COM pointers.
use crate::{music_eq::{self,Dsp,Format,Shared},win::{Guid,H,wide}};
use std::{ffi::c_void,ptr::{null_mut},sync::{Arc,Mutex,atomic::{AtomicU32,Ordering}}};
type P=*mut c_void;type Hr=i32;
const OK:Hr=0;const FAIL:Hr=0x80004005u32 as Hr;const NI:Hr=0x80004001u32 as Hr;const PTR:Hr=0x80004003u32 as Hr;const ARG:Hr=0x80070057u32 as Hr;const NOIF:Hr=0x80004002u32 as Hr;
const STREAM:Hr=0xc00d36b3u32 as Hr;const BADTYPE:Hr=0xc00d36b4u32 as Hr;const NOTACCEPT:Hr=0xc00d36b5u32 as Hr;const NOMORE:Hr=0xc00d36b9u32 as Hr;const TYPE_NOT_SET:Hr=0xc00d6d60u32 as Hr;const NEED_INPUT:Hr=0xc00d6d72u32 as Hr;const CANNOT_CHANGE:Hr=0xc00d6d74u32 as Hr;
const UNKNOWN:Guid=Guid{a:0,b:0,c:0,d:[0xc0,0,0,0,0,0,0,0x46]};
const TRANSFORM:Guid=Guid{a:0xbf94c121,b:0x5b05,c:0x4e6f,d:[0x80,0,0xba,0x59,0x89,0x61,0x41,0x4d]};
const MARSHAL:Guid=Guid{a:3,b:0,c:0,d:[0xc0,0,0,0,0,0,0,0x46]};
const AGILE:Guid=Guid{a:0x94ea2b94,b:0xe9cc,c:0x49e0,d:[0xc0,0xff,0xee,0x64,0xca,0x8f,0x5b,0x90]};
const MAJOR:Guid=Guid{a:0x48eba18e,b:0xf8c9,c:0x4687,d:[0xbf,0x11,0x0a,0x74,0xc9,0xf9,0x6a,0x8f]};
const SUB:Guid=Guid{a:0xf7e34c9a,b:0x42e8,c:0x4714,d:[0xb7,0x4b,0xcb,0x29,0xd7,0x2c,0x35,0xe5]};
const RATE:Guid=Guid{a:0x5faeeae7,b:0x0290,c:0x4c31,d:[0x9e,0x8a,0xc5,0x34,0xf6,0x8d,0x9d,0xba]};
const CHANNELS:Guid=Guid{a:0x37e48bf5,b:0x645e,c:0x4c5b,d:[0x89,0xde,0xad,0xa9,0xe2,0x9b,0x69,0x6a]};
const BITS:Guid=Guid{a:0xf2deb57f,b:0x40fa,c:0x4764,d:[0xaa,0x33,0xed,0x4f,0x2d,0x1f,0xf6,0x69]};
const ALIGN:Guid=Guid{a:0x322de230,b:0x9eeb,c:0x43bd,d:[0xab,0x7a,0xff,0x41,0x22,0x51,0x54,0x1d]};
const VALID:Guid=Guid{a:0xd9bf8d6a,b:0x9530,c:0x4b7c,d:[0x9d,0xdf,0xff,0x6f,0xd5,0x8b,0xbd,0x06]};
const MASK:Guid=Guid{a:0x55fb5765,b:0x644a,c:0x4caf,d:[0x84,0x79,0x93,0x89,0x83,0xbb,0x15,0x88]};
const fn wave(a:u32)->Guid{Guid{a,b:0,c:0x10,d:[0x80,0,0,0xaa,0,0x38,0x9b,0x71]}}
const AUDIO:Guid=wave(0x73647561);const PCM:Guid=wave(1);const FLOAT:Guid=wave(3);
fn eq(a:&Guid,b:&Guid)->bool{a.a==b.a&&a.b==b.b&&a.c==b.c&&a.d==b.d}
unsafe fn slot(p:P,i:usize)->usize{*(*(p as *mut *const usize)).add(i)}
unsafe fn add(p:P){if !p.is_null(){let f:unsafe extern "system" fn(P)->u32=std::mem::transmute(slot(p,1));f(p);}}
unsafe fn release(p:P){if !p.is_null(){let f:unsafe extern "system" fn(P)->u32=std::mem::transmute(slot(p,2));f(p);}}
struct Com(P);impl Drop for Com{fn drop(&mut self){unsafe{release(self.0);}}}
#[link(name="kernel32")]extern "system"{fn LoadLibraryExW(n:*const u16,h:H,flags:u32)->H;fn GetProcAddress(h:H,n:*const u8)->*const c_void;fn FreeLibrary(h:H)->i32;}
type Make=unsafe extern "system" fn(*mut P)->Hr;
struct Platform{dll:H,make:Make}
impl Platform{unsafe fn new()->Option<Self>{let dll=LoadLibraryExW(wide("mfplat.dll").as_ptr(),0,0x800);if dll==0{return None;}let p=GetProcAddress(dll,b"MFCreateMediaType\0".as_ptr());if p.is_null(){FreeLibrary(dll);return None;}Some(Self{dll,make:std::mem::transmute(p)})}}
impl Drop for Platform{fn drop(&mut self){unsafe{FreeLibrary(self.dll);}}}
unsafe fn get_guid(p:P,k:&Guid)->Option<Guid>{let f:unsafe extern "system" fn(P,*const Guid,*mut Guid)->Hr=std::mem::transmute(slot(p,10));let mut g:Guid=std::mem::zeroed();if f(p,k,&mut g)<0{None}else{Some(g)}}
unsafe fn get_u32(p:P,k:&Guid)->Option<u32>{let f:unsafe extern "system" fn(P,*const Guid,*mut u32)->Hr=std::mem::transmute(slot(p,7));let mut n=0;if f(p,k,&mut n)<0{None}else{Some(n)}}
unsafe fn set_guid(p:P,k:&Guid,g:&Guid)->Hr{let f:unsafe extern "system" fn(P,*const Guid,*const Guid)->Hr=std::mem::transmute(slot(p,24));f(p,k,g)}
unsafe fn format(p:P)->Option<Format>{if p.is_null()||!eq(&get_guid(p,&MAJOR)?,&AUDIO){return None;}let g=get_guid(p,&SUB)?;let float=eq(&g,&FLOAT);if !float&&!eq(&g,&PCM){return None;}let bits=get_u32(p,&BITS)?;if !matches!(bits,8|16|24|32){return None;}let valid=get_u32(p,&VALID).filter(|&v|v>0).unwrap_or(bits);let f=Format{rate:get_u32(p,&RATE)?,channels:get_u32(p,&CHANNELS)? as usize,bytes:(bits/8)as usize,float,valid_bits:valid};if !f.valid()||get_u32(p,&ALIGN)? as usize!=f.bytes*f.channels{return None;}Some(f)}
struct State{input:P,output:P,pending:P,dsp:Dsp,format:Option<Format>}
impl State{fn new()->Self{Self{input:null_mut(),output:null_mut(),pending:null_mut(),dsp:Dsp::new(),format:None}}unsafe fn flush(&mut self){release(self.pending);self.pending=null_mut();self.dsp.reset();}}
impl Drop for State{fn drop(&mut self){unsafe{self.flush();release(self.input);release(self.output);}}}
#[repr(C)]struct Obj{vt:*const Vt,refs:AtomicU32,state:Mutex<State>,shared:Arc<Shared>,marshal:P,platform:Platform}
impl Drop for Obj{fn drop(&mut self){unsafe{release(self.marshal);}}}
#[link(name="ole32")]extern "system"{fn CoCreateFreeThreadedMarshaler(outer:P,out:*mut P)->Hr;}
// MFPlay can call from any thread. The object owns its COM references and all
// mutable state is serialized. No UI pointers or thread-bound objects retained.
#[repr(C)]struct InInfo{latency:i64,flags:u32,size:u32,lookahead:u32,align:u32}
#[repr(C)]struct OutInfo{flags:u32,size:u32,align:u32}
#[repr(C)]struct OutBuffer{id:u32,sample:P,status:u32,events:P}
#[repr(C)]struct Vt{
 query:unsafe extern "system" fn(*mut Obj,*const Guid,*mut P)->Hr,addref:unsafe extern "system" fn(*mut Obj)->u32,release:unsafe extern "system" fn(*mut Obj)->u32,
 limits:unsafe extern "system" fn(*mut Obj,*mut u32,*mut u32,*mut u32,*mut u32)->Hr,count:unsafe extern "system" fn(*mut Obj,*mut u32,*mut u32)->Hr,ids:unsafe extern "system" fn(*mut Obj,u32,*mut u32,u32,*mut u32)->Hr,
 in_info:unsafe extern "system" fn(*mut Obj,u32,*mut InInfo)->Hr,out_info:unsafe extern "system" fn(*mut Obj,u32,*mut OutInfo)->Hr,
 attrs:unsafe extern "system" fn(*mut Obj,*mut P)->Hr,in_attrs:unsafe extern "system" fn(*mut Obj,u32,*mut P)->Hr,out_attrs:unsafe extern "system" fn(*mut Obj,u32,*mut P)->Hr,delete:unsafe extern "system" fn(*mut Obj,u32)->Hr,add:unsafe extern "system" fn(*mut Obj,u32,*const u32)->Hr,
 in_avail:unsafe extern "system" fn(*mut Obj,u32,u32,*mut P)->Hr,out_avail:unsafe extern "system" fn(*mut Obj,u32,u32,*mut P)->Hr,in_set:unsafe extern "system" fn(*mut Obj,u32,P,u32)->Hr,out_set:unsafe extern "system" fn(*mut Obj,u32,P,u32)->Hr,
 in_current:unsafe extern "system" fn(*mut Obj,u32,*mut P)->Hr,out_current:unsafe extern "system" fn(*mut Obj,u32,*mut P)->Hr,in_status:unsafe extern "system" fn(*mut Obj,u32,*mut u32)->Hr,out_status:unsafe extern "system" fn(*mut Obj,*mut u32)->Hr,
 bounds:unsafe extern "system" fn(*mut Obj,i64,i64)->Hr,event:unsafe extern "system" fn(*mut Obj,u32,P)->Hr,message:unsafe extern "system" fn(*mut Obj,u32,usize)->Hr,input:unsafe extern "system" fn(*mut Obj,u32,P,u32)->Hr,output:unsafe extern "system" fn(*mut Obj,u32,u32,*mut OutBuffer,*mut u32)->Hr,
}
static VT:Vt=Vt{query,addref,release:drop_ref,limits,count,ids,in_info,out_info,attrs,in_attrs:stream_attrs,out_attrs:stream_attrs,delete,add:add_stream,in_avail,out_avail,in_set,out_set,in_current,out_current,in_status,out_status,bounds,event,message,input,output};
unsafe extern "system" fn query(o:*mut Obj,g:*const Guid,out:*mut P)->Hr{if out.is_null()||g.is_null(){return PTR;}*out=null_mut();if eq(&*g,&UNKNOWN)||eq(&*g,&TRANSFORM)||eq(&*g,&AGILE){*out=o.cast();addref(o);OK}else if eq(&*g,&MARSHAL)&&!(&*o).marshal.is_null(){let m=(&*o).marshal;let f:unsafe extern "system" fn(P,*const Guid,*mut P)->Hr=std::mem::transmute(slot(m,0));f(m,g,out)}else{NOIF}}
unsafe extern "system" fn addref(o:*mut Obj)->u32{(&*o).refs.fetch_add(1,Ordering::Relaxed)+1}
unsafe extern "system" fn drop_ref(o:*mut Obj)->u32{let n=(&*o).refs.fetch_sub(1,Ordering::AcqRel)-1;if n==0{drop(Box::from_raw(o));}n}
unsafe extern "system" fn limits(_: *mut Obj,a:*mut u32,b:*mut u32,c:*mut u32,d:*mut u32)->Hr{if [a,b,c,d].iter().any(|p|p.is_null()){return PTR;}*a=1;*b=1;*c=1;*d=1;OK}
unsafe extern "system" fn count(_: *mut Obj,a:*mut u32,b:*mut u32)->Hr{if a.is_null()||b.is_null(){return PTR;}*a=1;*b=1;OK}
unsafe extern "system" fn ids(_: *mut Obj,_:u32,_:*mut u32,_:u32,_:*mut u32)->Hr{NI}
unsafe extern "system" fn in_info(o:*mut Obj,id:u32,p:*mut InInfo)->Hr{if id!=0{return STREAM;}if p.is_null(){return PTR;}let s=(&*o).state.lock().unwrap_or_else(|e|e.into_inner());let size=format(s.input).map_or(0,|f|(f.bytes*f.channels)as u32);*p=InInfo{latency:0,flags:0x1|0x800,size,lookahead:0,align:0};OK}
unsafe extern "system" fn out_info(_: *mut Obj,id:u32,p:*mut OutInfo)->Hr{if id!=0{return STREAM;}if p.is_null(){return PTR;}*p=OutInfo{flags:0x1|0x100,size:0,align:0};OK}
unsafe extern "system" fn attrs(_: *mut Obj,p:*mut P)->Hr{if p.is_null(){return PTR;}*p=null_mut();NI}
unsafe extern "system" fn stream_attrs(o:*mut Obj,id:u32,p:*mut P)->Hr{if id!=0{return STREAM;}attrs(o,p)}
unsafe extern "system" fn delete(_: *mut Obj,_:u32)->Hr{NI}
unsafe extern "system" fn add_stream(_: *mut Obj,_:u32,_:*const u32)->Hr{NI}
unsafe fn available(o:*mut Obj,id:u32,index:u32,p:*mut P,is_input:bool)->Hr{if id!=0{return STREAM;}if p.is_null(){return PTR;}*p=null_mut();let s=(&*o).state.lock().unwrap_or_else(|e|e.into_inner());let opposite=if is_input{s.output}else{s.input};if !opposite.is_null(){if index!=0{return NOMORE;}add(opposite);*p=opposite;return OK;}if index>1{return NOMORE;}let mut ty=null_mut();let hr=((&*o).platform.make)(&mut ty);if hr<0||ty.is_null(){return if hr<0{hr}else{FAIL};}let hr=set_guid(ty,&MAJOR,&AUDIO);let hr=if hr<0{hr}else{set_guid(ty,&SUB,if index==0{&FLOAT}else{&PCM})};if hr<0{release(ty);return hr;}*p=ty;OK}
unsafe extern "system" fn in_avail(o:*mut Obj,id:u32,i:u32,p:*mut P)->Hr{available(o,id,i,p,true)}
unsafe extern "system" fn out_avail(o:*mut Obj,id:u32,i:u32,p:*mut P)->Hr{available(o,id,i,p,false)}
unsafe fn set_type(o:*mut Obj,id:u32,p:P,flags:u32,is_input:bool)->Hr{if id!=0{return STREAM;}if flags&!1!=0{return ARG;}let mut s=(&*o).state.lock().unwrap_or_else(|e|e.into_inner());let opposite=if is_input{s.output}else{s.input};if !p.is_null(){let Some(f)=format(p)else{return BADTYPE;};if !opposite.is_null(){if format(opposite)!=Some(f){return BADTYPE;}if let (Some(a),Some(b))=(get_u32(p,&MASK),get_u32(opposite,&MASK)){if a!=0&&b!=0&&a!=b{return BADTYPE;}}}}if flags&1!=0{return OK;}crate::video::clock_trace(format_args!("EQ SetType input={} cleared={} format={:?}",is_input,p.is_null(),format(p)));if !s.pending.is_null(){return CANNOT_CHANGE;}let target=if is_input{&mut s.input}else{&mut s.output};add(p);release(*target);*target=p;s.format=if s.input.is_null()||s.output.is_null(){None}else{format(s.input)};s.dsp.reset();OK}
unsafe extern "system" fn in_set(o:*mut Obj,id:u32,p:P,flags:u32)->Hr{set_type(o,id,p,flags,true)}
unsafe extern "system" fn out_set(o:*mut Obj,id:u32,p:P,flags:u32)->Hr{set_type(o,id,p,flags,false)}
unsafe fn current(o:*mut Obj,id:u32,p:*mut P,is_input:bool)->Hr{if id!=0{return STREAM;}if p.is_null(){return PTR;}*p=null_mut();let s=(&*o).state.lock().unwrap_or_else(|e|e.into_inner());let ty=if is_input{s.input}else{s.output};if ty.is_null(){return TYPE_NOT_SET;}add(ty);*p=ty;OK}
unsafe extern "system" fn in_current(o:*mut Obj,id:u32,p:*mut P)->Hr{current(o,id,p,true)}
unsafe extern "system" fn out_current(o:*mut Obj,id:u32,p:*mut P)->Hr{current(o,id,p,false)}
unsafe extern "system" fn in_status(o:*mut Obj,id:u32,p:*mut u32)->Hr{if id!=0{return STREAM;}if p.is_null(){return PTR;}let s=(&*o).state.lock().unwrap_or_else(|e|e.into_inner());*p=(!s.input.is_null()&&!s.output.is_null()&&s.pending.is_null())as u32;OK}
unsafe extern "system" fn out_status(o:*mut Obj,p:*mut u32)->Hr{if p.is_null(){return PTR;}let s=(&*o).state.lock().unwrap_or_else(|e|e.into_inner());*p=(!s.pending.is_null())as u32;OK}
unsafe extern "system" fn bounds(_: *mut Obj,_:i64,_:i64)->Hr{NI}
unsafe extern "system" fn event(_: *mut Obj,_:u32,_:P)->Hr{NI}
unsafe extern "system" fn message(o:*mut Obj,msg:u32,_:usize)->Hr{let mut s=(&*o).state.lock().unwrap_or_else(|e|e.into_inner());match msg{0|0x10000001=>{s.flush();(&*o).shared.tap_clear();},0x10000003=>{s.dsp.reset();(&*o).shared.tap_clear();},2=>return NI,_=>{}}OK}
unsafe extern "system" fn input(o:*mut Obj,id:u32,p:P,flags:u32)->Hr{if id!=0{return STREAM;}if p.is_null(){return PTR;}if flags!=0{return ARG;}let mut s=(&*o).state.lock().unwrap_or_else(|e|e.into_inner());if s.input.is_null()||s.output.is_null(){return TYPE_NOT_SET;}if !s.pending.is_null(){return NOTACCEPT;}add(p);s.pending=p;OK}
unsafe fn process_sample(p:P,dsp:&mut Dsp,fmt:Format,shared:&Shared)->Result<(u64,u64,u64),Hr>{let contiguous:unsafe extern "system" fn(P,*mut P)->Hr=std::mem::transmute(slot(p,41));let mut b=null_mut();let hr=contiguous(p,&mut b);if hr<0||b.is_null(){return Err(if hr<0{hr}else{FAIL});}let b=Com(b);let lock:unsafe extern "system" fn(P,*mut *mut u8,*mut u32,*mut u32)->Hr=std::mem::transmute(slot(b.0,3));let unlock:unsafe extern "system" fn(P)->Hr=std::mem::transmute(slot(b.0,4));let mut data=null_mut();let mut n=0;let hr=lock(b.0,&mut data,null_mut(),&mut n);if hr<0{return Err(hr);}let res=if n==0{Some((0,0,0))}else if data.is_null()||n>32*1024*1024{None}else{{let pcm=std::slice::from_raw_parts_mut(data,n as usize);let res=music_eq::process_rg(dsp,fmt,shared.get(),shared.rg(),pcm);if res.is_some(){shared.capture(fmt,pcm);}res}};let hr=unlock(b.0);if hr<0{return Err(hr);}res.ok_or(BADTYPE)}
unsafe extern "system" fn output(o:*mut Obj,flags:u32,n:u32,p:*mut OutBuffer,status:*mut u32)->Hr{if flags!=0||n!=1{return ARG;}if p.is_null()||status.is_null(){return PTR;}*status=0;if (*p).id!=0||!(*p).sample.is_null(){return ARG;}(*p).status=0;(*p).events=null_mut();let mut s=(&*o).state.lock().unwrap_or_else(|e|e.into_inner());if s.input.is_null()||s.output.is_null(){return TYPE_NOT_SET;}if s.pending.is_null(){return NEED_INPUT;}let Some(fmt)=s.format else{return BADTYPE;};let sample=s.pending;match process_sample(sample,&mut s.dsp,fmt,&(&*o).shared){Ok((frames,changed,clipped))=>{(&*o).shared.frames.fetch_add(frames,Ordering::Relaxed);(&*o).shared.changed.fetch_add(changed,Ordering::Relaxed);(&*o).shared.clipped.fetch_add(clipped,Ordering::Relaxed);s.pending=null_mut();(*p).sample=sample;OK},Err(hr)=>{s.flush();hr}}}
/// Caller owns one reference. MFPlay AddRefs the transform on successful insertion.
pub unsafe fn insert(player:P,shared:Arc<Shared>)->Hr{let Some(platform)=Platform::new()else{return FAIL;};let obj=Box::into_raw(Box::new(Obj{vt:&VT,refs:AtomicU32::new(1),state:Mutex::new(State::new()),shared,marshal:null_mut(),platform}));let hr=CoCreateFreeThreadedMarshaler(obj.cast(),std::ptr::addr_of_mut!((*obj).marshal));if hr<0{drop_ref(obj);return hr;}let f:unsafe extern "system" fn(P,P,i32)->Hr=std::mem::transmute(slot(player,35));let hr=f(player,obj.cast(),0);drop_ref(obj);hr}
#[cfg(test)]mod tests{use super::*;#[test]fn abi(){assert_eq!(std::mem::size_of::<Vt>(),26*8);assert_eq!(std::mem::size_of::<InInfo>(),24);assert_eq!(std::mem::size_of::<OutInfo>(),12);assert_eq!(std::mem::size_of::<OutBuffer>(),32);}}
