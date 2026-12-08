//! Native WASAPI output and qualification helpers, shared by the Player RC.
//! One WASAPI client for two sequential PCM tracks. No new dependencies.
use crate::{music_decode::Decoder,win::{Guid,CoInitializeEx,CoUninitialize}};
use std::{ffi::c_void,path::Path,ptr::{null,null_mut},time::{Duration,Instant}};
type P=*mut c_void;
const fn guid(a:u32,b:u16,c:u16,d:[u8;8])->Guid{Guid{a,b,c,d}}
const ENUM_CLS:Guid=guid(0xbcde0395,0xe52f,0x467c,[0x8e,0x3d,0xc4,0x57,0x92,0x91,0x69,0x2e]);
const ENUM_IID:Guid=guid(0xa95664d2,0x9614,0x4f35,[0xa7,0x46,0xde,0x8d,0xb6,0x36,0x17,0xe6]);
const CLIENT_IID:Guid=guid(0x1cb9ad4c,0xdbfa,0x4c32,[0xb1,0x78,0xc2,0xf5,0x68,0xa7,0x03,0xb2]);
const RENDER_IID:Guid=guid(0xf294acfc,0x3146,0x4483,[0xa7,0xbf,0xad,0xdc,0xa7,0xc2,0x60,0xe2]);
const CLOCK_IID:Guid=guid(0xcd63314f,0x3fba,0x4a1b,[0x81,0x2c,0xef,0x96,0x35,0x87,0x28,0xe7]);
#[link(name="ole32")]
extern "system"{fn CoCreateInstance(clsid:*const Guid,outer:P,ctx:u32,iid:*const Guid,out:*mut P)->i32;}
#[link(name="kernel32")]
extern "system"{fn CreateEventW(attrs:P,manual:i32,initial:i32,name:*const u16)->P;fn CloseHandle(h:P)->i32;fn WaitForSingleObject(h:P,ms:u32)->u32;}
fn ok(hr:i32,op:&str)->Result<(),String>{if hr<0{Err(format!("{op}: HRESULT {:#010x}",hr as u32))}else{Ok(())}}
struct Com(P);
impl Com{fn checked(hr:i32,p:P,op:&str)->Result<Self,String>{ok(hr,op)?;if p.is_null(){Err(format!("{op}: null interface"))}else{Ok(Self(p))}}unsafe fn slot(&self,i:usize)->usize{*(*(self.0 as *const *const usize)).add(i)}}
impl Drop for Com{fn drop(&mut self){unsafe{let f:unsafe extern "system" fn(P)->u32=std::mem::transmute(self.slot(2));f(self.0);}}}
struct Event(P);
impl Drop for Event{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
struct Apartment;
impl Apartment{unsafe fn new()->Result<Self,String>{ok(CoInitializeEx(null_mut(),2),"CoInitializeEx")?;Ok(Self)}}
impl Drop for Apartment{fn drop(&mut self){unsafe{CoUninitialize();}}}
#[repr(C,packed(2))]
struct Wave{tag:u16,channels:u16,rate:u32,average:u32,align:u16,bits:u16,extra:u16}
// The processed exclusive path uses a single timer-serviced endpoint buffer.
// Unlike event-driven exclusive, partial packets and GetCurrentPadding are valid.
#[repr(C,packed(2))]
struct ProcessedWave{base:Wave,valid:u16,mask:u32,sub:Guid}
fn processed_wave(rate:u32,ch:usize,bits:u16)->ProcessedWave{let align=ch as u16*(bits/8);ProcessedWave{base:Wave{tag:0xfffe,channels:ch as u16,rate,average:rate*u32::from(align),align,bits,extra:22},valid:bits,mask:if ch==1{4}else{3},sub:guid(1,0,0x10,[0x80,0,0,0xaa,0,0x38,0x9b,0x71])}}
// Round to nearest representable signed PCM, saturating the positive endpoint.
// No dither: this path is explicitly processed, not a bit-perfect claim.
fn quantized_pcm(x:f32,bits:u16)->i32{let scale=(1i64<<(bits-1)) as f64;let y=if x.is_finite(){x as f64}else{0.};(y*scale).round().clamp(-scale,scale-1.) as i32}
fn write_processed_pcm(pcm:&[f32],bits:u16,out:&mut[u8]){let n=usize::from(bits/8);debug_assert_eq!(pcm.len()*n,out.len());for (&x,dst) in pcm.iter().zip(out.chunks_exact_mut(n)){dst.copy_from_slice(&quantized_pcm(x,bits).to_le_bytes()[..n]);}}
struct Output{clock:Com,render:Com,client:Com,event:Event,capacity:u32,channels:usize,started:bool,bits:u16}
impl Output{
 unsafe fn open(rate:u32,channels:usize)->Result<Self,String>{Self::open_on(rate,channels,None)}
 unsafe fn open_on(rate:u32,channels:usize,endpoint:Option<&str>)->Result<Self,String>{Self::open_mode(rate,channels,endpoint,false)}
 unsafe fn open_mode(rate:u32,channels:usize,endpoint:Option<&str>,exclusive:bool)->Result<Self,String>{
    if !(1..=2).contains(&channels)||!(8000..=192000).contains(&rate){return Err("QA supports mono/stereo PCM only".into());}
    let device=devices::get_device(endpoint)?;
    let mut p;
    let activate:unsafe extern "system" fn(P,*const Guid,u32,P,*mut P)->i32=std::mem::transmute(device.slot(3));
    p=null_mut();let hr=activate(device.0,&CLIENT_IID,23,null_mut(),&mut p);let client=Com::checked(hr,p,"IAudioClient")?;
    let wave=Wave{tag:3,channels:channels as u16,rate,average:rate*channels as u32*4,align:channels as u16*4,bits:32,extra:0};
    let init:unsafe extern "system" fn(P,i32,u32,i64,i64,*const Wave,*const Guid)->i32=std::mem::transmute(client.slot(3));
    // Shared, event-driven; Windows performs endpoint format conversion when needed.
    let bits=if exclusive{
      let support:unsafe extern "system" fn(P,i32,*const Wave,*mut *mut Wave)->i32=std::mem::transmute(client.slot(7));
      let bits=[32u16,24,16].into_iter().find(|&bits|{let w=processed_wave(rate,channels,bits);support(client.0,1,std::ptr::addr_of!(w.base),null_mut())==0}).ok_or("Exclusive processed PCM format unsupported")?;
      let w=processed_wave(rate,channels,bits);
      // Non-event exclusive permits padding-based variable-length writes. 100 ms
      // buffer, default hardware period, no AUTOCONVERTPCM or shared mixer.
      ok(init(client.0,1,0,1_000_000,0,std::ptr::addr_of!(w.base),null()),"Processed Exclusive Initialize")?;
      crate::video::clock_trace(format_args!("PROCESSED EXCLUSIVE OPEN {rate} Hz {channels}ch {bits}bit"));bits
    }else{ok(init(client.0,0,0x80000000|0x08000000|0x00040000,1_000_000,0,&wave,null()),"IAudioClient::Initialize")?;0};
    let event=Event(CreateEventW(null_mut(),0,0,null()));if event.0.is_null(){return Err("CreateEventW failed".into());}
    if !exclusive{let set:unsafe extern "system" fn(P,P)->i32=std::mem::transmute(client.slot(13));ok(set(client.0,event.0),"SetEventHandle")?;}
    let size:unsafe extern "system" fn(P,*mut u32)->i32=std::mem::transmute(client.slot(4));let mut capacity=0;ok(size(client.0,&mut capacity),"GetBufferSize")?;
    if capacity==0||capacity>rate*2{return Err(format!("Unexpected endpoint capacity {capacity}"));}
    let service:unsafe extern "system" fn(P,*const Guid,*mut P)->i32=std::mem::transmute(client.slot(14));
    p=null_mut();let hr=service(client.0,&RENDER_IID,&mut p);let render=Com::checked(hr,p,"IAudioRenderClient")?;
    p=null_mut();let hr=service(client.0,&CLOCK_IID,&mut p);let clock=Com::checked(hr,p,"IAudioClock")?;
    Ok(Self{clock,render,client,event,capacity,channels,started:false,bits})
 }
 unsafe fn reset(&mut self)->Result<(),String>{self.stop()?;let f:unsafe extern "system" fn(P)->i32=std::mem::transmute(self.client.slot(12));ok(f(self.client.0),"Reset")}
 unsafe fn frequency(&self)->Result<u64,String>{let f:unsafe extern "system" fn(P,*mut u64)->i32=std::mem::transmute(self.clock.slot(3));let mut n=0;ok(f(self.clock.0,&mut n),"IAudioClock::GetFrequency")?;if n==0{return Err("Zero clock frequency".into());}Ok(n)}
 unsafe fn padding(&self)->Result<u32,String>{let f:unsafe extern "system" fn(P,*mut u32)->i32=std::mem::transmute(self.client.slot(6));let mut n=0;ok(f(self.client.0,&mut n),"GetCurrentPadding")?;if n>self.capacity{return Err("Padding exceeds capacity".into());}Ok(n)}
 unsafe fn clock(&self)->Result<u64,String>{let f:unsafe extern "system" fn(P,*mut u64,*mut u64)->i32=std::mem::transmute(self.clock.slot(4));let mut n=0;ok(f(self.clock.0,&mut n,null_mut()),"IAudioClock::GetPosition")?;Ok(n)}
 unsafe fn submit(&self,pcm:&[f32])->Result<(),String>{
    if pcm.is_empty(){return Ok(());}if pcm.len()%self.channels!=0||pcm.len()/self.channels>self.capacity as usize{return Err("Invalid render packet".into());}
    let n=(pcm.len()/self.channels)as u32;let get:unsafe extern "system" fn(P,u32,*mut *mut u8)->i32=std::mem::transmute(self.render.slot(3));let release:unsafe extern "system" fn(P,u32,u32)->i32=std::mem::transmute(self.render.slot(4));
    let mut p=null_mut();ok(get(self.render.0,n,&mut p),"Render GetBuffer")?;
    if p.is_null(){let _=release(self.render.0,0,0);return Err("Null render buffer".into());}
    if self.bits==0{std::ptr::copy_nonoverlapping(pcm.as_ptr().cast::<u8>(),p,pcm.len()*4);}else{let bytes=std::slice::from_raw_parts_mut(p,pcm.len()*usize::from(self.bits/8));write_processed_pcm(pcm,self.bits,bytes);}
    ok(release(self.render.0,n,0),"Render ReleaseBuffer")
 }
 unsafe fn start(&mut self)->Result<(),String>{let f:unsafe extern "system" fn(P)->i32=std::mem::transmute(self.client.slot(10));ok(f(self.client.0),"Start")?;self.started=true;Ok(())}
 unsafe fn stop(&mut self)->Result<(),String>{if self.started{let f:unsafe extern "system" fn(P)->i32=std::mem::transmute(self.client.slot(11));ok(f(self.client.0),"Stop")?;self.started=false;}Ok(())}
 fn wait(&self)->Result<(),String>{let r=unsafe{WaitForSingleObject(self.event.0,1000)};if r==0{Ok(())}else{Err(format!("WASAPI event wait {r:#x}"))}}
}
impl Drop for Output{fn drop(&mut self){unsafe{let _=self.stop();}}}
// Each reader owns only one packet, and the next reader is opened/prefetched before output starts.
struct Track{decoder:Decoder,packet:Vec<f32>,offset:usize,eof:bool}
impl Track{
 unsafe fn open(path:&Path)->Result<Self,String>{let decoder=Decoder::open(path).ok_or_else(||format!("Decode open: {}",path.display()))?;let mut t=Self{decoder,packet:Vec::new(),offset:0,eof:false};t.refill()?;Ok(t)}
 fn format(&self)->(u32,usize){self.decoder.stream_format()}
 unsafe fn seek_frame(&mut self,frame:u64)->Result<u64,String>{let (packet,decoded)=self.decoder.seek_pcm_frame(frame)?;self.packet=packet;self.offset=0;self.eof=false;Ok(decoded)}
 unsafe fn refill(&mut self)->Result<(),String>{if self.offset<self.packet.len()||self.eof{return Ok(());}match self.decoder.next_pcm()?{Some(p)=>{self.packet=p;self.offset=0;},None=>{self.eof=true;self.packet.clear();self.offset=0;}}Ok(())}
 unsafe fn append(&mut self,n:usize,out:&mut Vec<f32>)->Result<usize,String>{let before=out.len();while out.len()-before<n{self.refill()?;if self.eof{break;}let take=(n-(out.len()-before)).min(self.packet.len()-self.offset);out.extend_from_slice(&self.packet[self.offset..self.offset+take]);self.offset+=take;}Ok(out.len()-before)}
}
struct Join{a:Track,b:Track,first:bool,channels:usize,submitted:u64,boundary:Option<u64>}
impl Join{
 unsafe fn open(a:&Path,b:&Path)->Result<Self,String>{let a=Track::open(a)?;let b=Track::open(b)?;if a.format()!=b.format(){return Err("Different PCM formats: conversion not yet qualified".into());}let channels=a.format().1;Ok(Self{a,b,first:true,channels,submitted:0,boundary:None})}
 unsafe fn fill(&mut self,frames:usize,out:&mut Vec<f32>)->Result<(),String>{out.clear();let n=frames.checked_mul(self.channels).ok_or("Frame overflow")?;if self.first{self.a.append(n,out)?;self.a.refill()?;if self.a.eof{self.first=false;self.boundary=Some(self.submitted+(out.len()/self.channels)as u64);}}if !self.first{self.b.append(n-out.len(),out)?;self.b.refill()?;}self.submitted+=(out.len()/self.channels)as u64;Ok(())}
}
#[cfg(test)]
fn fixtures()->std::path::PathBuf{Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")}
#[test]fn native_sequential_compressed(){unsafe{
 let _apt=Apartment::new().unwrap();for file in ["aurora-tone-2.mp3","aurora-tone-3.flac"]{let mut d=Decoder::open(&fixtures().join(file)).unwrap();let(rate,ch)=d.stream_format();let(mut frames,mut peak)=(0usize,0f32);while let Some(packet)=d.next_pcm().unwrap(){assert_eq!(packet.len()%ch,0);assert!(packet.iter().all(|x|x.is_finite()));frames+=packet.len()/ch;peak=packet.iter().fold(peak,|a,x|a.max(x.abs()));assert!(frames<rate as usize*30);}assert!(frames>rate as usize&&peak>0.03);println!("NATIVE DECODE PASS {file}: rate={rate} channels={ch} frames={frames} peak={peak:.5}");}
}}
#[test]fn native_pcm_join_exact(){unsafe{
 let _apt=Apartment::new().unwrap();let f=fixtures();let mut j=Join::open(&f.join("native-a.wav"),&f.join("native-b.wav")).unwrap();let mut all=Vec::new();let mut packet=Vec::new();loop{j.fill(997,&mut packet).unwrap();if packet.is_empty(){break;}all.extend_from_slice(&packet);assert!(all.len()<=192000,"Too many decoded samples");}assert_eq!(j.boundary,Some(48000));assert_eq!(j.submitted,96000);assert_eq!(all.len(),192000);let reference=std::fs::read(f.join("native-reference.pcm")).unwrap();assert_eq!(reference.len(),all.len()*2);for(x,b)in all.iter().zip(reference.chunks_exact(2)){assert_eq!(*x,i16::from_le_bytes([b[0],b[1]])as f32/32768.);}println!("NATIVE PCM JOIN PASS: exact frame boundary=48000 total=96000");
}}
// The optional executable QA mode exercises exactly the same renderer as the unit test.
// Fixed attenuation is for safe listening in QA only, not the production DSP.
#[derive(Debug)]struct Report{frames:u64,boundary:u64,first:u64,end:u64,underruns:u32}
impl std::fmt::Display for Report{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{write!(f,"frames={} boundary={} clock={}..{} underruns={}",self.frames,self.boundary,self.first,self.end,self.underruns)}}
unsafe fn play_join(a:&Path,b:&Path,limit:Duration)->Result<Report,String>{
 let _apt=Apartment::new()?;let mut j=Join::open(a,b)?;let(rate,ch)=j.a.format();let mut o=Output::open(rate,ch)?;
 let cap=o.capacity as usize;let mut packet=Vec::with_capacity(cap*ch);
 let submit=|o:&Output,packet:&mut Vec<f32>|->Result<(),String>{for v in packet.iter_mut(){*v*=0.25;}unsafe{o.submit(packet)}};
 j.fill(cap,&mut packet)?;if packet.is_empty(){return Err("No audio frames".into());}submit(&o,&mut packet)?;
 o.start()?;let first=o.clock()?;let deadline=Instant::now()+limit;let mut empty=!j.first&&j.b.eof;let mut underruns=0u32;
 loop{
    if Instant::now()>=deadline{return Err("Native audio deadline".into());}o.wait()?;let pad=o.padding()?;
    if empty&&pad==0{break;}
    if !empty{if pad==0{underruns+=1;}let free=(o.capacity-pad)as usize;if free>0{j.fill(free,&mut packet)?;if pad>0&&o.padding()?==0{underruns+=1;}submit(&o,&mut packet)?;empty=!j.first&&j.b.eof;}}
 }
 let end=o.clock()?;o.stop()?;if end<=first{return Err("WASAPI clock did not advance".into());}
 let boundary=j.boundary.ok_or("First track never ended")?;if boundary==0||boundary>=j.submitted{return Err("One of the tracks was empty".into());}
 let r=Report{frames:j.submitted,boundary,first,end,underruns};if underruns>0{return Err(format!("Endpoint queue drained before EOF: {r}"));}Ok(r)
}
#[test]fn real_wasapi_shared_join(){let f=fixtures();let r=unsafe{play_join(&f.join("native-a.wav"),&f.join("native-b.wav"),Duration::from_secs(12))}.unwrap();assert_eq!(r.boundary,48000);assert_eq!(r.frames,96000);println!("REAL WASAPI SHARED PASS: {r}");}
pub fn run_cli()->i32{
 let args:Vec<_>=std::env::args_os().skip(2).collect();if args.len()!=3{return 2;}
 let log=Path::new(&args[2]);let r=unsafe{play_join(Path::new(&args[0]),Path::new(&args[1]),Duration::from_secs(1800))};
 let (code,text)=match r{Ok(r)=>(0,format!("NATIVE QA PASS: {r}\n")),Err(e)=>(1,format!("NATIVE QA FAIL: {e}\n"))};
 if std::fs::write(log,text).is_err(){3}else{code}
}

#[path="native_mix.rs"] mod mixing;
pub fn run_mix_cli()->i32{mixing::run_cli()}

pub fn run_control_cli()->i32{mixing::run_control_cli()}
pub(crate) use mixing::{Gui,GuiCommand,Options};

#[path="native_exclusive.rs"] mod exclusive;
pub fn run_exclusive_cli()->i32{exclusive::run_cli()}
pub(crate) fn exact_file(path:&Path)->bool{exclusive::exact_file(path)}

#[path="native_resample.rs"] mod resample;

#[path="native_devices.rs"] pub(crate) mod devices;

#[test]fn processed_pcm_quantization(){
 assert_eq!(std::mem::size_of::<ProcessedWave>(),40);
 for bits in [16u16,24,32]{let scale=1i64<<(bits-1);let a=[-1.5,-1.,-0.5,0.,0.5,1.,1.5,f32::NAN];let mut out=vec![0;a.len()*usize::from(bits/8)];write_processed_pcm(&a,bits,&mut out);let n=usize::from(bits/8);let got:Vec<i64>=out.chunks_exact(n).map(|v|{let mut b=[if v[n-1]&128!=0{255}else{0};4];b[..n].copy_from_slice(v);i32::from_le_bytes(b)as i64}).collect();assert_eq!(got,[-scale,-scale,-scale/2,0,scale/2,scale-1,scale-1,0]);}
 println!("PROCESSED EXCLUSIVE PCM PASS");
}
