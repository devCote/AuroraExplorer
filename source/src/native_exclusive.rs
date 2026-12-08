//! Isolated exclusive-mode qualification path. Does not change the Player's Shared/MFPlay transports.
//! Direct integer WAV / qualified FLAC PCM: no float conversion or DSP.
use super::{guid,ok,Com,Event,Apartment,Wave,Guid,P,ENUM_CLS,ENUM_IID,CLIENT_IID,RENDER_IID,CLOCK_IID,CoCreateInstance,CreateEventW,WaitForSingleObject};
use std::{ffi::c_void,fs::File,io::{Read,Seek,SeekFrom},path::Path,ptr::{null,null_mut},time::{Duration,Instant}};
#[link(name="ole32")]
extern "system" { fn CoTaskMemFree(p:*mut c_void); }
#[link(name="avrt")]
extern "system" {fn AvSetMmThreadCharacteristicsW(name:*const u16,index:*mut u32)->P;fn AvRevertMmThreadCharacteristics(task:P)->i32;}
struct Mmcss(P);
impl Mmcss {unsafe fn enter()->Self{let name:Vec<u16>="Pro Audio\0".encode_utf16().collect();let mut index=0;Self(AvSetMmThreadCharacteristicsW(name.as_ptr(),&mut index))}}
impl Drop for Mmcss{fn drop(&mut self){if !self.0.is_null(){unsafe{AvRevertMmThreadCharacteristics(self.0);}}}}
const PCM_GUID:Guid=guid(1,0,0x0010,[0x80,0,0,0xaa,0,0x38,0x9b,0x71]);
const PCM_GUID_BYTES:[u8;16]=[1,0,0,0,0,0,0x10,0,0x80,0,0,0xaa,0,0x38,0x9b,0x71];
#[derive(Clone,Copy,Debug,PartialEq,Eq)]struct Format{rate:u32,ch:u16,bits:u16}
impl Format{
 fn valid(self)->bool{matches!(self.ch,1|2)&&matches!(self.bits,16|24|32)&&(8000..=192000).contains(&self.rate)}
 fn align(self)->usize{self.ch as usize*(self.bits as usize/8)}
 fn descriptor(self,extended:bool)->WaveExt{WaveExt{base:Wave{tag:if extended{0xfffe}else{1},channels:self.ch,rate:self.rate,average:self.rate*self.align()as u32,align:self.align()as u16,bits:self.bits,extra:if extended{22}else{0}},valid:self.bits,mask:if self.ch==1{4}else{3},sub:PCM_GUID}}
}
#[repr(C,packed(2))]struct WaveExt{base:Wave,valid:u16,mask:u32,sub:Guid}
fn u16le(b:&[u8],i:usize)->u16{u16::from_le_bytes([b[i],b[i+1]])}
fn u32le(b:&[u8],i:usize)->u32{u32::from_le_bytes([b[i],b[i+1],b[i+2],b[i+3]])}
fn read<R:Read>(r:&mut R,b:&mut[u8])->Result<(),String>{r.read_exact(b).map_err(|e|e.to_string())}
struct Pcm{file:File,format:Format,remaining:u64,total:u64,start:u64}
impl Pcm{
 fn open(path:&Path)->Result<Self,String>{
  let mut file=File::open(path).map_err(|e|e.to_string())?;let file_len=file.metadata().map_err(|e|e.to_string())?.len();let mut h=[0u8;12];read(&mut file,&mut h)?;
  if &h[..4]!=b"RIFF"||&h[8..]!=b"WAVE"{return Err("Only RIFF/WAVE integer PCM is supported by this QA path".into());}
  let end=8+u32le(&h,4)as u64;if end>file_len||end<12{return Err("Invalid RIFF size".into());}
  let(mut pos,mut fmt,mut data)=(12u64,None,None);
  while pos+8<=end{file.seek(SeekFrom::Start(pos)).map_err(|e|e.to_string())?;let mut c=[0u8;8];read(&mut file,&mut c)?;let len=u32le(&c,4)as u64;let body=pos+8;let next=body+len+(len&1);if next>end{return Err("Truncated WAV chunk".into());}
   if &c[..4]==b"fmt "{if fmt.is_some()||len<16||len>65536{return Err("Invalid fmt chunk".into());}let mut f=[0u8;40];read(&mut file,&mut f[..(len.min(40)as usize)])?;
    let tag=u16le(&f,0);let q=Format{rate:u32le(&f,4),ch:u16le(&f,2),bits:u16le(&f,14)};
    if !q.valid()||u16le(&f,12)as usize!=q.align()||u32le(&f,8)!=q.rate*q.align()as u32{return Err("Unsupported or inconsistent PCM format".into());}
    if tag!=1&&(tag!=0xfffe||len<40||u16le(&f,16)<22||u16le(&f,18)!=q.bits||f[24..40]!=PCM_GUID_BYTES||!matches!((q.ch,u32le(&f,20)),(1,0|4)|(2,0|3))){return Err("Unsupported WAV subtype, valid bits or channel mask".into());}fmt=Some(q);
   }else if &c[..4]==b"data"{if data.is_some(){return Err("Multiple data chunks unsupported".into());}data=Some((body,len));}
   pos=next;if fmt.is_some()&&data.is_some(){break;}
  }
  let format=fmt.ok_or("Missing fmt")?;let(start,total)=data.ok_or("Missing data")?;if total==0||total%format.align()as u64!=0{return Err("Empty or unaligned PCM".into());}file.seek(SeekFrom::Start(start)).map_err(|e|e.to_string())?;Ok(Self{file,format,remaining:total,total,start})
 }
 fn seek_frame(&mut self,frame:u64)->Result<u64,String>{let frame=frame.min(self.total/self.format.align()as u64);let off=frame*self.format.align()as u64;self.file.seek(SeekFrom::Start(self.start+off)).map_err(|e|e.to_string())?;self.remaining=self.total-off;Ok(frame)}
 fn packet(&mut self,buf:&mut[u8])->Result<usize,String>{if buf.len()%self.format.align()!=0{return Err("Unaligned packet".into());}let n=self.remaining.min(buf.len()as u64)as usize;read(&mut self.file,&mut buf[..n])?;buf[n..].fill(0);self.remaining-=n as u64;Ok(n)}
}
// Native FLAC STREAMINFO is the source format authority. Only ordinary
// 16/24-bit mono/stereo native FLAC with known total frames qualifies here.
#[derive(Clone,Copy,Debug)]struct FlacInfo{format:Format,frames:u64}
impl FlacInfo{
 fn read(path:&Path)->Result<Self,String>{
  let mut f=File::open(path).map_err(|e|e.to_string())?;let mut b=[0u8;42];read(&mut f,&mut b)?;
  if &b[..4]!=b"fLaC"||b[4]&0x7f!=0||b[5..8]!=[0,0,34]{return Err("Missing native FLAC STREAMINFO".into());}
  let v=u64::from_be_bytes(b[18..26].try_into().map_err(|_|"Invalid STREAMINFO")?);
  let format=Format{rate:(v>>44)as u32,ch:(((v>>41)&7)+1)as u16,bits:(((v>>36)&31)+1)as u16};
  let frames=v&0xf_ffff_ffff;
  if !format.valid()||!matches!(format.bits,16|24)||frames==0{return Err("FLAC direct requires known-length 16/24-bit mono/stereo PCM".into());}
  Ok(Self{format,frames})
 }
}
struct FlacPcm{decoder:crate::music_decode::Decoder,info:FlacInfo,packet:Vec<u8>,offset:usize,consumed:u64,next_frame:u64}
impl FlacPcm{
 unsafe fn open(path:&Path)->Result<Self,String>{
  let info=FlacInfo::read(path)?;let fmt=info.format;
  let decoder=crate::music_decode::Decoder::open(path).ok_or("FLAC decoder unavailable")?;
  if !decoder.raw_matches(fmt.rate,fmt.ch as usize,fmt.bits){return Err("FLAC native integer format not negotiated; direct output refused".into());}
  Ok(Self{decoder,info,packet:Vec::new(),offset:0,consumed:0,next_frame:0})
 }
 fn remaining(&self)->u64{(self.info.frames-self.consumed)*self.info.format.align()as u64}
 fn frame_at(&self,stamp:i64)->Result<u64,String>{
  let n=(stamp as i128*self.info.format.rate as i128+5_000_000).div_euclid(10_000_000);
  u64::try_from(n).map_err(|_|"Negative FLAC PCM timestamp".into())
 }
 unsafe fn refill(&mut self)->Result<(),String>{
  if self.offset<self.packet.len(){return Ok(());}
  let(stamp,p)=self.decoder.raw_next()?.ok_or("FLAC ended before STREAMINFO frame count")?;
  let start=self.frame_at(stamp)?;let frames=(p.len()/self.info.format.align())as u64;
  if start!=self.next_frame||frames==0||start.saturating_add(frames)>self.info.frames{return Err(format!("FLAC discontinuity: expected {} got {start}+{frames}",self.next_frame));}
  self.next_frame=start+frames;self.packet=p;self.offset=0;Ok(())
 }
 unsafe fn seek_frame(&mut self,frame:u64)->Result<u64,String>{
  let target=frame.min(self.info.frames);if target==self.consumed{return Ok(target);}
  self.packet.clear();self.offset=0;
  if target==self.info.frames{self.consumed=target;self.next_frame=target;return Ok(target);}
  let rate=u64::from(self.info.format.rate);let stride=self.info.format.align();
  self.decoder.raw_seek(target.saturating_sub(rate))?;
  let mut count=0u64;let mut previous=None;
  for _ in 0..4096{
   let(stamp,p)=self.decoder.raw_next()?.ok_or("FLAC EOF before seek target")?;
   let start=self.frame_at(stamp)?;let frames=(p.len()/stride)as u64;let end=start.saturating_add(frames);
   count=count.saturating_add(frames);
   if count>rate*4||frames==0||start>target||end>self.info.frames||previous.is_some_and(|n|n!=start){return Err("FLAC direct seek exceeded bounds or landed discontinuously".into());}
   previous=Some(end);
   if target>=end{continue;}
   self.offset=(target-start)as usize*stride;self.packet=p;self.consumed=target;self.next_frame=end;return Ok(target);
  }
  Err("FLAC direct seek packet limit".into())
 }
 unsafe fn packet(&mut self,out:&mut[u8])->Result<usize,String>{
  let stride=self.info.format.align();if out.len()%stride!=0{return Err("Unaligned FLAC packet".into());}
  let limit=self.remaining().min(out.len()as u64)as usize;let mut n=0;
  while n<limit{self.refill()?;let take=(limit-n).min(self.packet.len()-self.offset);out[n..n+take].copy_from_slice(&self.packet[self.offset..self.offset+take]);self.offset+=take;n+=take;self.consumed+=(take/stride)as u64;}
  out[n..].fill(0);Ok(n)
 }
}
enum ExactSource{Wav(Pcm),Flac(FlacPcm)}
impl ExactSource{
 unsafe fn open(path:&Path)->Result<Self,String>{if FlacInfo::read(path).is_ok(){Ok(Self::Flac(FlacPcm::open(path)?))}else{Ok(Self::Wav(Pcm::open(path)?))}}
 fn format(&self)->Format{match self{Self::Wav(p)=>p.format,Self::Flac(p)=>p.info.format}}
 fn frames(&self)->u64{match self{Self::Wav(p)=>p.total/p.format.align()as u64,Self::Flac(p)=>p.info.frames}}
 fn remaining(&self)->u64{match self{Self::Wav(p)=>p.remaining,Self::Flac(p)=>p.remaining()}}
 unsafe fn seek_frame(&mut self,frame:u64)->Result<u64,String>{match self{Self::Wav(p)=>p.seek_frame(frame),Self::Flac(p)=>p.seek_frame(frame)}}
 unsafe fn packet(&mut self,buf:&mut[u8])->Result<usize,String>{match self{Self::Wav(p)=>p.packet(buf),Self::Flac(p)=>p.packet(buf)}}
}
unsafe fn enumerator()->Result<Com,String>{let mut p=null_mut();let hr=CoCreateInstance(&ENUM_CLS,null_mut(),1,&ENUM_IID,&mut p);Com::checked(hr,p,"MMDeviceEnumerator")}
unsafe fn device(id:Option<&str>)->Result<Com,String>{let en=enumerator()?;let mut p=null_mut();let hr=if let Some(id)=id{if id.contains('\0'){return Err("Invalid device ID".into());}let w:Vec<u16>=id.encode_utf16().chain(Some(0)).collect();let f:unsafe extern "system" fn(P,*const u16,*mut P)->i32=std::mem::transmute(en.slot(5));f(en.0,w.as_ptr(),&mut p)}else{let f:unsafe extern "system" fn(P,i32,i32,*mut P)->i32=std::mem::transmute(en.slot(4));f(en.0,0,1,&mut p)};Com::checked(hr,p,"Audio endpoint")}
unsafe fn endpoint_id(dev:&Com)->Result<String,String>{let f:unsafe extern "system" fn(P,*mut *mut u16)->i32=std::mem::transmute(dev.slot(5));let mut p=null_mut();ok(f(dev.0,&mut p),"GetId")?;if p.is_null(){return Err("Null endpoint ID".into());}let mut n=0;while n<32768&&*p.add(n)!=0{n+=1;}let result=if n==32768{Err("Endpoint ID too long".into())}else{Ok(String::from_utf16_lossy(std::slice::from_raw_parts(p,n)))};CoTaskMemFree(p.cast());result}
unsafe fn endpoints()->Result<Vec<String>,String>{let e=enumerator()?;let f:unsafe extern "system" fn(P,i32,u32,*mut P)->i32=std::mem::transmute(e.slot(3));let mut p=null_mut();let hr=f(e.0,0,1,&mut p);let c=Com::checked(hr,p,"EnumAudioEndpoints")?;let count:unsafe extern "system" fn(P,*mut u32)->i32=std::mem::transmute(c.slot(3));let item:unsafe extern "system" fn(P,u32,*mut P)->i32=std::mem::transmute(c.slot(4));let mut n=0;ok(count(c.0,&mut n),"GetCount")?;if n>1024{return Err("Too many devices".into());}let mut out=Vec::new();for i in 0..n{p=null_mut();let hr=item(c.0,i,&mut p);let dev=Com::checked(hr,p,"Device item")?;out.push(endpoint_id(&dev)?);}Ok(out)}
unsafe fn activate(dev:&Com)->Result<Com,String>{let f:unsafe extern "system" fn(P,*const Guid,u32,P,*mut P)->i32=std::mem::transmute(dev.slot(3));let mut p=null_mut();let hr=f(dev.0,&CLIENT_IID,23,null_mut(),&mut p);Com::checked(hr,p,"IAudioClient")}
unsafe fn supported(c:&Com,fmt:Format,ext:bool)->i32{let f:unsafe extern "system" fn(P,i32,*const Wave,*mut *mut Wave)->i32=std::mem::transmute(c.slot(7));let w=fmt.descriptor(ext);f(c.0,1,std::ptr::addr_of!(w.base),null_mut())}
unsafe fn buffer_size(c:&Com)->Result<u32,String>{let f:unsafe extern "system" fn(P,*mut u32)->i32=std::mem::transmute(c.slot(4));let mut n=0;ok(f(c.0,&mut n),"GetBufferSize")?;Ok(n)}
unsafe fn service(c:&Com,iid:&Guid)->Result<Com,String>{let f:unsafe extern "system" fn(P,*const Guid,*mut P)->i32=std::mem::transmute(c.slot(14));let mut p=null_mut();let hr=f(c.0,iid,&mut p);Com::checked(hr,p,"GetService")}
struct Exclusive{clock:Com,render:Com,client:Com,event:Event,capacity:u32,fmt:Format,extended:bool,started:bool}
impl Exclusive{
 unsafe fn open(dev:&Com,fmt:Format)->Result<Self,String>{
  let mut client=activate(dev)?;let plain=supported(&client,fmt,false);let ext=supported(&client,fmt,true);let extended=if ext==0{true}else if plain==0{false}else{return Err(format!("Exact format unsupported: WAVEFORMATEX={plain:#010x}, WAVEFORMATEXTENSIBLE={ext:#010x}"));};
  let period:unsafe extern "system" fn(P,*mut i64,*mut i64)->i32=std::mem::transmute(client.slot(9));let(mut default,mut minimum)=(0,0);ok(period(client.0,&mut default,&mut minimum),"GetDevicePeriod")?;
  let mut hns=default.max(minimum).max(200_000);if hns>2_000_000{return Err("Endpoint period outside QA bounds".into());}
  let w=fmt.descriptor(extended);let init=|c:&Com,t:i64|->i32{let f:unsafe extern "system" fn(P,i32,u32,i64,i64,*const Wave,*const Guid)->i32=std::mem::transmute(c.slot(3));f(c.0,1,0x00040000,t,t,std::ptr::addr_of!(w.base),null())};
  let mut hr=init(&client,hns);if hr as u32==0x88890019{let n=buffer_size(&client)?;if n==0||n>fmt.rate/2{return Err("Invalid aligned buffer size".into());}hns=((10_000_000u64*n as u64+fmt.rate as u64/2)/fmt.rate as u64)as i64;drop(client);client=activate(dev)?;hr=init(&client,hns);}ok(hr,"Exclusive Initialize")?;
  let capacity=buffer_size(&client)?;if capacity==0||capacity>fmt.rate/2{return Err("Invalid exclusive buffer capacity".into());}
  let event=Event(CreateEventW(null_mut(),0,0,null()));if event.0.is_null(){return Err("CreateEventW failed".into());}let set:unsafe extern "system" fn(P,P)->i32=std::mem::transmute(client.slot(13));ok(set(client.0,event.0),"SetEventHandle")?;
  let render=service(&client,&RENDER_IID)?;let clock=service(&client,&CLOCK_IID)?;Ok(Self{clock,render,client,event,capacity,fmt,extended,started:false})
 }
 unsafe fn submit(&self,packet:&[u8],real:usize)->Result<(),String>{if packet.len()!=self.capacity as usize*self.fmt.align()||real>packet.len(){return Err("Wrong exclusive packet length".into());}let get:unsafe extern "system" fn(P,u32,*mut *mut u8)->i32=std::mem::transmute(self.render.slot(3));let release:unsafe extern "system" fn(P,u32,u32)->i32=std::mem::transmute(self.render.slot(4));let mut p=null_mut();ok(get(self.render.0,self.capacity,&mut p),"Exclusive GetBuffer")?;if p.is_null(){let _=release(self.render.0,self.capacity,2);return Err("Null render buffer".into());}std::ptr::copy_nonoverlapping(packet.as_ptr(),p,packet.len());let exact=std::slice::from_raw_parts(p,packet.len())==packet;ok(release(self.render.0,self.capacity,if real==0{2}else{0}),"Exclusive ReleaseBuffer")?;if !exact{return Err("Render buffer bytes differ".into());}Ok(())}
 unsafe fn clock(&self)->Result<(u64,u64),String>{let frequency:unsafe extern "system" fn(P,*mut u64)->i32=std::mem::transmute(self.clock.slot(3));let pos:unsafe extern "system" fn(P,*mut u64,*mut u64)->i32=std::mem::transmute(self.clock.slot(4));let(mut f,mut n)=(0,0);ok(frequency(self.clock.0,&mut f),"GetFrequency")?;ok(pos(self.clock.0,&mut n,null_mut()),"GetPosition")?;if f==0{return Err("Zero clock frequency".into());}Ok((n,f))}
 unsafe fn start(&mut self)->Result<(),String>{let f:unsafe extern "system" fn(P)->i32=std::mem::transmute(self.client.slot(10));ok(f(self.client.0),"Exclusive Start")?;self.started=true;Ok(())}
 unsafe fn stop(&mut self)->Result<(),String>{if self.started{let f:unsafe extern "system" fn(P)->i32=std::mem::transmute(self.client.slot(11));ok(f(self.client.0),"Exclusive Stop")?;self.started=false;}Ok(())}
 unsafe fn reset(&mut self)->Result<(),String>{self.stop()?;let f:unsafe extern "system" fn(P)->i32=std::mem::transmute(self.client.slot(12));ok(f(self.client.0),"Exclusive Reset")?;let _=WaitForSingleObject(self.event.0,0);Ok(())}
 fn wait(&self)->Result<(),String>{let r=unsafe{WaitForSingleObject(self.event.0,2000)};if r==0{Ok(())}else{Err(format!("Exclusive event wait {r:#x}"))}}
}
impl Drop for Exclusive{fn drop(&mut self){unsafe{let _=self.stop();}}}
fn hash_add(mut h:u64,bytes:&[u8])->u64{for b in bytes{h^=*b as u64;h=h.wrapping_mul(1099511628211);}h}
const HASH_INIT:u64=14695981039346656037;
unsafe fn play(path:&Path,id:Option<&str>)->Result<String,String>{
 let mut pcm=Pcm::open(path)?;let fmt=pcm.format;let frames=pcm.total/fmt.align()as u64;let duration=frames as f64/fmt.rate as f64;if duration>30.{return Err("QA playback limited to 30 seconds; use the supplied quiet fixture".into());}
 let dev=device(id)?;let device_name=endpoint_id(&dev)?;let mut output=Exclusive::open(&dev,fmt)?;let mut packet=vec![0u8;output.capacity as usize*fmt.align()];let mut reference=Pcm::open(path)?;let mut ref_buf=vec![0u8;64*1024/fmt.align()*fmt.align()];let mut expected=HASH_INIT;while reference.remaining>0{let n=reference.packet(&mut ref_buf)?;expected=hash_add(expected,&ref_buf[..n]);}drop(reference);
 let mut hash=HASH_INIT;let mut bytes=0u64;let mut tail=0usize;let mut blocks=0u64;
 let _task=Mmcss::enter();let n=pcm.packet(&mut packet)?;hash=hash_add(hash,&packet[..n]);bytes+=n as u64;tail+=packet.len()-n;output.submit(&packet,n)?;blocks+=1;output.start()?;let(first,freq)=output.clock()?;let deadline=Instant::now()+Duration::from_secs_f64(duration+8.);
 loop{if Instant::now()>=deadline{return Err("Exclusive playback deadline".into());}output.wait()?;let n=pcm.packet(&mut packet)?;output.submit(&packet,n)?;if n==0{break;}hash=hash_add(hash,&packet[..n]);bytes+=n as u64;tail+=packet.len()-n;blocks+=1;}
 // A final silent packet drains the ping-pong buffer, as in the SDK example.
 std::thread::sleep(Duration::from_secs_f64(output.capacity as f64/fmt.rate as f64));let(end,_)=output.clock()?;output.stop()?;
 if bytes!=pcm.total||hash!=expected||end<=first{return Err(format!("PCM or clock mismatch: bytes={bytes} hash={hash:016x} expected={expected:016x} clock={first}..{end}"));}
 Ok(format!("REAL WASAPI EXCLUSIVE PASS\nendpoint={device_name}\nformat={fmt:?} extensible={}\nsource_frames={frames} bytes={bytes} blocks={blocks} buffer_frames={} tail_padding_frames={} final_silent_frames={}\nsource_fnv64={expected:016x} submitted_fnv64={hash:016x}\nclock={first}..{end} frequency={freq}\nPCM bytes checked before ReleaseBuffer; not an external hardware loopback proof.\n",output.extended,output.capacity,tail/fmt.align(),output.capacity))
}
unsafe fn probe(id:Option<&str>)->Result<String,String>{let dev=device(id)?;let mut out=format!("selected={}\nactive endpoint IDs:\n",endpoint_id(&dev)?);for id in endpoints()?{out.push_str(&format!("  {id}\n"));}let c=activate(&dev)?;for rate in [44100,48000,88200,96000,176400,192000]{for ch in [1,2]{for bits in [16,24,32]{let fmt=Format{rate,ch,bits};let a=supported(&c,fmt,false);let b=supported(&c,fmt,true);out.push_str(&format!("{rate} Hz {ch}ch {bits}bit: {} (plain={:#010x} ext={:#010x})\n",if a==0||b==0{"SUPPORTED"}else{"NO"},a as u32,b as u32));}}}out.push_str("EXCLUSIVE PROBE COMPLETE (format support is not a playback test)\n");Ok(out)}
pub(super) fn run_cli()->i32{
 let a:Vec<_>=std::env::args_os().skip(2).collect();if !(3..=4).contains(&a.len()){return 2;}
 let mode=a[0].to_string_lossy();let id=a.get(3).map(|s|s.to_string_lossy());
 let result=unsafe{(||->Result<String,String>{let _apt=Apartment::new()?;match mode.as_ref(){"probe"=>probe(id.as_deref()),"play"=>play(Path::new(&a[1]),id.as_deref()),_=>Err("Expected probe or play".into())}})()};
 let(code,text)=match result{Ok(s)=>(0,s),Err(e)=>(1,format!("NATIVE EXCLUSIVE QA FAIL: {e}\nShared/MFPlay unchanged; no silent fallback.\n"))};if std::fs::write(Path::new(&a[2]),text).is_err(){3}else{code}
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn wave_descriptor_abi(){assert_eq!(std::mem::size_of::<Wave>(),18);assert_eq!(std::mem::size_of::<WaveExt>(),40);let f=Format{rate:96000,ch:2,bits:24};let w=f.descriptor(true);let b=unsafe{std::slice::from_raw_parts((&w as *const WaveExt).cast::<u8>(),40)};assert_eq!(u16le(b,0),0xfffe);assert_eq!(u16le(b,12),6);assert_eq!(u16le(b,16),22);assert_eq!(u16le(b,18),24);assert_eq!(u32le(b,20),3);assert_eq!(&b[24..],&PCM_GUID_BYTES);println!("EXCLUSIVE FORMAT ABI PASS");}
 #[test]fn exact_integer_wav_packets(){let root=super::super::fixtures();for (file,bits) in [("native-a.wav",16),("exclusive-24.wav",24),("exclusive-32.wav",32)]{let path=root.join(file);let mut pcm=Pcm::open(&path).unwrap();assert_eq!(pcm.format.bits,bits);let mut all=Vec::new();let align=pcm.format.align();let mut packet=vec![0u8;997*align];while pcm.remaining>0{let n=pcm.packet(&mut packet).unwrap();all.extend_from_slice(&packet[..n]);assert!(packet[n..].iter().all(|x|*x==0));}assert_eq!(pcm.packet(&mut packet).unwrap(),0);assert!(packet.iter().all(|x|*x==0));let raw=std::fs::read(&path).unwrap();let mut pos=12;let expected=loop{let len=u32le(&raw,pos+4)as usize;if &raw[pos..pos+4]==b"data"{break &raw[pos+8..pos+8+len];}pos+=8+len+(len&1);};assert_eq!(all.as_slice(),expected);assert_eq!(all.len()as u64,pcm.total);println!("EXCLUSIVE EXACT PCM PASS {bits}: bytes={} hash={:016x}",all.len(),hash_add(HASH_INIT,&all));}}
 #[test]fn rejects_truncated_or_inexact_pcm(){let root=super::super::fixtures();let original=std::fs::read(root.join("exclusive-24.wav")).unwrap();let path=std::env::temp_dir().join(format!("aurora-exclusive-invalid-{}.wav",std::process::id()));struct Remove(std::path::PathBuf);impl Drop for Remove{fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}let _remove=Remove(path.clone());std::fs::write(&path,&original[..original.len()-1]).unwrap();assert!(Pcm::open(&path).is_err());let mut broken=original;broken[20..22].copy_from_slice(&3u16.to_le_bytes());std::fs::write(&path,broken).unwrap();assert!(Pcm::open(&path).is_err());println!("EXCLUSIVE INVALID PCM PASS");}
}

// Exact WAV/FLAC transport used by the Player. COM objects stay on this worker.
// No software gain, resampling, DSP, or automatic gain increase is permitted.
use super::mixing::{GuiCommand,GuiSnapshot};
use std::sync::{Arc,Mutex,atomic::{AtomicU32,Ordering},mpsc::{Receiver,TryRecvError,RecvTimeoutError}};
use std::path::PathBuf;
fn to_ticks(frame:u64,rate:u32)->i64{(frame as u128*10_000_000/rate as u128)as i64}
fn to_frame(t:i64,rate:u32,total:u64)->u64{((t.max(0)as u128*rate as u128/10_000_000)as u64).min(total.saturating_sub(1))}
fn packet_bars(packet:&[u8],fmt:Format)->[f32;32]{let mut pcm=[0f32;2048*2];let mut count=0;for x in packet.chunks_exact(fmt.bits as usize/8).take(2048*fmt.ch as usize).take(pcm.len()){pcm[count]=match fmt.bits{16=>i16::from_le_bytes([x[0],x[1]])as f32/32768.,24=>i32::from_le_bytes([0,x[0],x[1],x[2]])as f32/2147483648.,32=>i32::from_le_bytes([x[0],x[1],x[2],x[3]])as f32/2147483648.,_=>0.};count+=1;}crate::music::spectrum_channels(&pcm[..count],fmt.rate,fmt.ch as usize)}
pub(super) fn exact_file(path:&Path)->bool{Pcm::open(path).is_ok()||FlacInfo::read(path).is_ok()}
pub(super) fn player(path:PathBuf,id:Option<String>,resume:i64,mut paused:bool,rx:Receiver<GuiCommand>,report:Arc<Mutex<Result<Option<GuiSnapshot>,String>>>,visual:Arc<AtomicU32>)->Result<(),String>{unsafe{
 let _apt=Apartment::new()?;let mut pcm=ExactSource::open(&path)?;let fmt=pcm.format();let total=pcm.frames();let dev=device(id.as_deref())?;let mut out=Exclusive::open(&dev,fmt)?;let _task=Mmcss::enter();let mut packet=vec![0;out.capacity as usize*fmt.align()];let mut base=pcm.seek_frame(to_frame(resume,fmt.rate,total))?;let mut origin=0;let mut submitted=0u64;let mut bars=[0.;32];let mut last_event=Instant::now();let mut last_fft=Instant::now();let mut drain_since:Option<Instant>=None;
 let pos=|out:&Exclusive,base:u64,origin:u64,submitted:u64|->Result<u64,String>{if !out.started{return Ok(base);}let(n,f)=out.clock()?;Ok(base+(((n.saturating_sub(origin))as u128*fmt.rate as u128/f as u128)as u64).min(submitted).min(total-base))};
 let publish=|frame:u64,paused:bool,ended:bool,bars:[f32;32]|{*report.lock().unwrap()=Ok(Some(GuiSnapshot{index:0,position:to_ticks(frame,fmt.rate),duration:to_ticks(total,fmt.rate),paused,ended,bars,#[cfg(test)]underruns:0}));};
 crate::video::clock_trace(format_args!("EXCLUSIVE PLAYER OPEN {:?}",fmt));publish(base,paused,false,bars);
 loop{
  let command=if paused{match rx.recv_timeout(Duration::from_millis(50)){Ok(c)=>Some(c),Err(RecvTimeoutError::Timeout)=>None,Err(RecvTimeoutError::Disconnected)=>return Ok(())}}else{match rx.try_recv(){Ok(c)=>Some(c),Err(TryRecvError::Empty)=>None,Err(TryRecvError::Disconnected)=>return Ok(())}};
  if let Some(c)=command{match c{
   GuiCommand::Pause=>{if !paused{let at=pos(&out,base,origin,submitted)?;out.reset()?;base=pcm.seek_frame(at)?;submitted=0;drain_since=None;bars=[0.;32];paused=true;}},
   GuiCommand::Play=>paused=false,
   GuiCommand::Seek(i,t)=>{if i!=0{return Err("Exclusive single-track index".into());}out.reset()?;base=pcm.seek_frame(to_frame(t,fmt.rate,total))?;submitted=0;drain_since=None;bars=[0.;32];},
   GuiCommand::Volume(v,m)=>{if v!=100||m{return Err("Exclusive direct output requires unity gain and no mute".into());}},
  }publish(pos(&out,base,origin,submitted)?,paused,false,bars);continue;}
  if paused{continue;}
  if !out.started{if base==total{publish(total,false,true,[0.;32]);return Ok(());}let n=pcm.packet(&mut packet)?;submitted=n as u64/fmt.align()as u64;out.submit(&packet,n)?;origin=out.clock()?.0;out.start()?;last_event=Instant::now();}
  let wait=WaitForSingleObject(out.event.0,10);if wait==0{last_event=Instant::now();let frame=pos(&out,base,origin,submitted)?;if pcm.remaining()==0&&frame>=total{out.stop()?;publish(total,false,true,[0.;32]);return Ok(());}if pcm.remaining()==0{let since=drain_since.get_or_insert_with(Instant::now);if since.elapsed()>Duration::from_secs(2){return Err("Exclusive drain clock stalled".into());}}let n=pcm.packet(&mut packet)?;out.submit(&packet,n)?;submitted+=n as u64/fmt.align()as u64;let interval=visual.load(Ordering::Relaxed);if interval!=0&&last_fft.elapsed()>=Duration::from_millis(interval as u64){bars=packet_bars(&packet[..n],fmt);last_fft=Instant::now();}else if interval==0{bars=[0.;32];}publish(frame,false,false,bars);
  }else if wait!=258||last_event.elapsed()>Duration::from_secs(2){return Err(format!("Exclusive render event timeout/status {wait:#x}"));}
 }
}}
#[test]fn exclusive_direct_seek_bytes(){let path=super::fixtures().join("exclusive-32.wav");let mut p=Pcm::open(&path).unwrap();let align=p.format.align();let mut first=vec![0;997*align];p.seek_frame(137).unwrap();p.packet(&mut first).unwrap();let raw=std::fs::read(path).unwrap();assert_eq!(&first[..],&raw[p.start as usize+137*align..p.start as usize+1134*align]);assert_eq!(to_frame(5_000_000,48000,48000),24000);assert_eq!(to_ticks(24000,48000),5_000_000);println!("EXCLUSIVE DIRECT SEEK PASS");}

// Explicit hardware qualification: not run automatically on arbitrary endpoints.
#[test]
#[ignore = "Requires available exclusive endpoint; plays a quiet fixture at unity gain"]
fn real_exclusive_player_transport(){
 use super::mixing::Gui;
 let g=Gui::open_exact(super::fixtures().join("native-a.wav"),0,true,None).unwrap();g.visual(true);
 fn until(g:&Gui,f:impl Fn(GuiSnapshot)->bool)->GuiSnapshot{let deadline=Instant::now()+Duration::from_secs(8);loop{if let Some(s)=g.snapshot().unwrap(){if f(s){return s;}}assert!(Instant::now()<deadline,"Exclusive player timeout");std::thread::sleep(Duration::from_millis(10));}}
 let initial=until(&g,|s|s.paused&&s.duration==10_000_000);assert_eq!(initial.position,0);assert!(g.exact());
 g.send(GuiCommand::Seek(0,2_000_000));until(&g,|s|s.paused&&s.position==2_000_000);
 g.send(GuiCommand::Play);until(&g,|s|!s.paused&&s.position>3_000_000);g.send(GuiCommand::Pause);let stopped=until(&g,|s|s.paused);std::thread::sleep(Duration::from_millis(80));assert_eq!(g.snapshot().unwrap().unwrap().position,stopped.position);
 g.send(GuiCommand::Seek(0,5_000_000));until(&g,|s|s.paused&&s.position==5_000_000);g.send(GuiCommand::Play);let end=until(&g,|s|s.ended);assert_eq!(end.position,end.duration);drop(g);println!("REAL EXCLUSIVE PLAYER TRANSPORT PASS");
}

#[test]fn exact_flac_reference_and_seek(){unsafe{
 let _apt=Apartment::new().unwrap();let root=super::fixtures();
 for bits in [16,24]{let stem=format!("direct-flac-{bits}");let path=root.join(format!("{stem}.flac"));let raw=std::fs::read(root.join(format!("{stem}.pcm"))).unwrap();
  assert!(exact_file(&path));let mut p=ExactSource::open(&path).unwrap();let fmt=p.format();assert_eq!(fmt,Format{rate:48000,ch:2,bits});let stride=fmt.align();assert_eq!(p.frames()*stride as u64,raw.len()as u64);
  let mut packet=vec![0u8;997*stride];let mut offset=0;while p.remaining()>0{let n=p.packet(&mut packet).unwrap();assert!(n>0);assert_eq!(&packet[..n],&raw[offset..offset+n]);assert!(packet[n..].iter().all(|&x|x==0));offset+=n;}
  assert_eq!(offset,raw.len());assert_eq!(p.packet(&mut packet).unwrap(),0);assert!(packet.iter().all(|&x|x==0));
  for frame in [112_137u64,137,72_001,0,167_999]{assert_eq!(p.seek_frame(frame).unwrap(),frame);let n=p.packet(&mut packet).unwrap();let i=frame as usize*stride;assert_eq!(&packet[..n],&raw[i..i+n]);assert_eq!(n,(raw.len()-i).min(packet.len()));}
  println!("EXACT FLAC PCM SEEK PASS {bits}: bytes={} hash={:016x}",raw.len(),hash_add(HASH_INIT,&raw));
 }
}}
#[test]fn direct_flac_header_policy(){let root=super::fixtures();assert!(FlacInfo::read(&root.join("direct-flac-16.flac")).is_ok());assert!(FlacInfo::read(&root.join("processed-48.mp3")).is_err());assert!(FlacInfo::read(&root.join("native-a.wav")).is_err());println!("DIRECT FLAC HEADER PASS");}
#[test]
#[ignore = "Requires exclusive endpoint; quiet 16-bit 48 kHz FLAC at unity gain"]
fn real_exclusive_flac_transport(){
 use super::mixing::Gui;
 let g=Gui::open_exact(super::fixtures().join("direct-flac-16.flac"),0,true,None).unwrap();g.visual(true);
 fn until(g:&Gui,f:impl Fn(GuiSnapshot)->bool)->GuiSnapshot{let deadline=Instant::now()+Duration::from_secs(8);loop{if let Some(s)=g.snapshot().unwrap(){if f(s){return s;}}assert!(Instant::now()<deadline,"Direct FLAC player timeout");std::thread::sleep(Duration::from_millis(10));}}
 let s=until(&g,|s|s.paused&&s.duration==35_000_000);assert_eq!(s.position,0);assert!(g.exact()&&g.exclusive());
 g.send(GuiCommand::Seek(0,20_000_000));until(&g,|s|s.paused&&s.position==20_000_000);
 g.send(GuiCommand::Play);until(&g,|s|!s.paused&&s.position>22_000_000);g.send(GuiCommand::Pause);let s=until(&g,|s|s.paused);std::thread::sleep(Duration::from_millis(80));assert_eq!(g.snapshot().unwrap().unwrap().position,s.position);
 g.send(GuiCommand::Seek(0,30_000_000));until(&g,|s|s.paused&&s.position==30_000_000);g.send(GuiCommand::Play);let s=until(&g,|s|s.ended);assert_eq!(s.position,s.duration);drop(g);println!("REAL EXCLUSIVE FLAC PASS");
}
