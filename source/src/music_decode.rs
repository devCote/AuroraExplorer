//! Read-only spectrum decoder. All COM objects and MF lifetime stay on the
//! analysis worker. No audio output or changes to the MFPlay transport.
use crate::win::{Guid,H,wide,pathw};
use std::{ffi::c_void,path::Path,ptr::{null,null_mut}};
#[link(name="kernel32")]
extern "system" {
    fn LoadLibraryExW(name:*const u16,file:H,flags:u32)->H;
    fn GetProcAddress(h:H,name:*const u8)->*const c_void;
    fn FreeLibrary(h:H)->i32;
}
type P=*mut c_void;
const AUDIO:u32=0xffff_fffd;
const ALL:u32=0xffff_fffe;
const N:usize=2048;
const TICKS:i64=10_000_000;
// Give compressed codecs time to rebuild their history before the requested PCM.
const PREROLL:i64=TICKS;
const MAJOR:Guid=Guid{a:0x48eba18e,b:0xf8c9,c:0x4687,d:[0xbf,0x11,0x0a,0x74,0xc9,0xf9,0x6a,0x8f]};
const SUB:Guid=Guid{a:0xf7e34c9a,b:0x42e8,c:0x4714,d:[0xb7,0x4b,0xcb,0x29,0xd7,0x2c,0x35,0xe5]};
const RATE:Guid=Guid{a:0x5faeeae7,b:0x0290,c:0x4c31,d:[0x9e,0x8a,0xc5,0x34,0xf6,0x8d,0x9d,0xba]};
const CHANNELS:Guid=Guid{a:0x37e48bf5,b:0x645e,c:0x4c5b,d:[0x89,0xde,0xad,0xa9,0xe2,0x9b,0x69,0x6a]};
const BITS:Guid=Guid{a:0xf2deb57f,b:0x40fa,c:0x4764,d:[0xaa,0x33,0xed,0x4f,0x2d,0x1f,0xf6,0x69]};
const ALIGN:Guid=Guid{a:0x322de230,b:0x9eeb,c:0x43bd,d:[0xab,0x7a,0xff,0x41,0x22,0x51,0x54,0x1d]};
const fn wave_guid(a:u32)->Guid{Guid{a,b:0,c:0x10,d:[0x80,0,0,0xaa,0,0x38,0x9b,0x71]}}
const AUDIO_MAJOR:Guid=wave_guid(0x73647561);
const PCM:Guid=wave_guid(1);
const ZERO:Guid=Guid{a:0,b:0,c:0,d:[0;8]};
fn same(a:&Guid,b:&Guid)->bool{a.a==b.a&&a.b==b.b&&a.c==b.c&&a.d==b.d}
struct Dll(H);
impl Dll{unsafe fn open(n:&str)->Option<Self>{let h=LoadLibraryExW(wide(n).as_ptr(),0,0x800);if h==0{None}else{Some(Self(h))}} unsafe fn sym(&self,n:&[u8])->Option<*const c_void>{let p=GetProcAddress(self.0,n.as_ptr());if p.is_null(){None}else{Some(p)}}}
impl Drop for Dll{fn drop(&mut self){unsafe{FreeLibrary(self.0);}}}
struct Com(P);
impl Com{fn new(p:P)->Option<Self>{if p.is_null(){None}else{Some(Self(p))}} unsafe fn slot(&self,i:usize)->usize{*(*(self.0 as *const *const usize)).add(i)}}
impl Drop for Com{fn drop(&mut self){unsafe{let f:unsafe extern "system" fn(P)->u32=std::mem::transmute(self.slot(2));f(self.0);}}}
type Shutdown=unsafe extern "system" fn()->i32;
struct Mf{shutdown:Shutdown,_reader_dll:Dll,_platform:Dll}
impl Mf{unsafe fn start()->Option<Self>{let platform=Dll::open("mfplat.dll")?;let reader=Dll::open("mfreadwrite.dll")?;let start:unsafe extern "system" fn(u32,u32)->i32=std::mem::transmute(platform.sym(b"MFStartup\0")?);let shutdown:Shutdown=std::mem::transmute(platform.sym(b"MFShutdown\0")?);if start(0x20070,0)<0{return None;}Some(Self{shutdown,_reader_dll:reader,_platform:platform})}}
impl Drop for Mf{fn drop(&mut self){unsafe{(self.shutdown)();}}}
#[derive(Clone,Copy,PartialEq,Eq)]
struct Format{rate:u32,channels:usize,bytes:usize}
unsafe fn get_u32(m:&Com,key:&Guid)->Option<u32>{let f:unsafe extern "system" fn(P,*const Guid,*mut u32)->i32=std::mem::transmute(m.slot(7));let mut n=0;if f(m.0,key,&mut n)<0{None}else{Some(n)}}
unsafe fn get_format(reader:&Com)->Option<Format>{let f:unsafe extern "system" fn(P,u32,*mut P)->i32=std::mem::transmute(reader.slot(6));let mut p=null_mut();let hr=f(reader.0,AUDIO,&mut p);let m=Com::new(p)?;if hr<0{return None;}let get:unsafe extern "system" fn(P,*const Guid,*mut Guid)->i32=std::mem::transmute(m.slot(10));let mut subtype=ZERO;if get(m.0,&SUB,&mut subtype)<0||!same(&subtype,&PCM){return None;}let rate=get_u32(&m,&RATE)?;let channels=get_u32(&m,&CHANNELS)? as usize;let bits=get_u32(&m,&BITS)?;let bytes=(bits/8)as usize;if !matches!(bits,8|16|24|32)||!(8000..=192000).contains(&rate)||!(1..=8).contains(&channels)||get_u32(&m,&ALIGN)? as usize!=channels*bytes{return None;}Some(Format{rate,channels,bytes})}
#[repr(C,align(8))]struct Position{vt:u16,reserved:[u16;3],value:i64,tail:u64}
// Fields drop in declaration order: reader before MFShutdown/DLL unload.
pub struct Decoder{reader:Com,_mf:Mf,format:Format,cache:Vec<f32>,origin:i64,fresh:bool,stream_eof:bool}
impl Decoder{
    pub unsafe fn open(path:&Path)->Option<Self>{
        let mf=Mf::start()?;
        let create:unsafe extern "system" fn(*const u16,P,*mut P)->i32=std::mem::transmute(mf._reader_dll.sym(b"MFCreateSourceReaderFromURL\0")?);
        let mut p=null_mut();let hr=create(pathw(path).as_ptr(),null_mut(),&mut p);let reader=Com::new(p)?;if hr<0{return None;}
        let select:unsafe extern "system" fn(P,u32,i32)->i32=std::mem::transmute(reader.slot(4));if select(reader.0,ALL,0)<0||select(reader.0,AUDIO,1)<0{return None;}
        let make:unsafe extern "system" fn(*mut P)->i32=std::mem::transmute(mf._platform.sym(b"MFCreateMediaType\0")?);let mut p=null_mut();let hr=make(&mut p);let ty=Com::new(p)?;if hr<0{return None;}
        let guid:unsafe extern "system" fn(P,*const Guid,*const Guid)->i32=std::mem::transmute(ty.slot(24));if guid(ty.0,&MAJOR,&AUDIO_MAJOR)<0||guid(ty.0,&SUB,&PCM)<0{return None;}
        let set:unsafe extern "system" fn(P,u32,*const u32,P)->i32=std::mem::transmute(reader.slot(7));if set(reader.0,AUDIO,null(),ty.0)<0{return None;}
        let format=get_format(&reader)?;
        Some(Self{reader,_mf:mf,format,cache:Vec::new(),origin:0,fresh:true,stream_eof:false})
    }
    pub unsafe fn duration(&self)->i64 {
        const D:Guid=Guid{a:0x6c990d33,b:0xbb8e,c:0x477a,d:[0x85,0x98,0x0d,0x5d,0x96,0xfc,0xd8,0x8a]};
        #[link(name="ole32")] extern "system"{fn PropVariantClear(p:*mut c_void)->i32;}
        let get:unsafe extern "system" fn(P,u32,*const Guid,*mut Position)->i32=std::mem::transmute(self.reader.slot(12));
        let mut v:Position=std::mem::zeroed();let hr=get(self.reader.0,0xffffffff,&D,&mut v);
        let n=if hr>=0&&matches!(v.vt,20|21){v.value.max(0)}else{0};PropVariantClear((&mut v as *mut Position).cast());n
    }
    // Dedicated reader for a sequential stream. Do not interleave with bars()/seek.
    pub fn stream_format(&self)->(u32,usize){(self.format.rate,self.format.channels)}
    pub unsafe fn next_pcm(&mut self)->Result<Option<Vec<f32>>,String>{
        Ok(self.next_pcm_timed()?.map(|(_,pcm)|pcm))
    }
    unsafe fn next_pcm_timed(&mut self)->Result<Option<(i64,Vec<f32>)>,String>{
        if self.stream_eof{return Ok(None);}
        let read:unsafe extern "system" fn(P,u32,u32,*mut u32,*mut u32,*mut i64,*mut P)->i32=std::mem::transmute(self.reader.slot(9));
        let fmt=self.format;let stride=fmt.channels*fmt.bytes;
        for _ in 0..192 {
            let(mut flags,mut stamp,mut p)=(0u32,0i64,null_mut());
            let hr=read(self.reader.0,AUDIO,0,null_mut(),&mut flags,&mut stamp,&mut p);
            let sample=Com::new(p);
            if hr<0||flags&1!=0{return Err(format!("ReadSample hr={hr:#x} flags={flags:#x}"));}
            if flags&0x30!=0&&get_format(&self.reader)!=Some(fmt){return Err("PCM format changed".into());}
            if let Some(sample)=sample {
                let contiguous:unsafe extern "system" fn(P,*mut P)->i32=std::mem::transmute(sample.slot(41));
                let mut p=null_mut();let hr=contiguous(sample.0,&mut p);
                let buffer=Com::new(p).ok_or("Missing media buffer")?;if hr<0{return Err(format!("Contiguous hr={hr:#x}"));}
                let lock:unsafe extern "system" fn(P,*mut *mut u8,*mut u32,*mut u32)->i32=std::mem::transmute(buffer.slot(3));
                let unlock:unsafe extern "system" fn(P)->i32=std::mem::transmute(buffer.slot(4));
                let(mut data,mut size)=(null_mut(),0u32);
                let hr=lock(buffer.0,&mut data,null_mut(),&mut size);if hr<0{return Err(format!("Lock hr={hr:#x}"));}
                let valid=size<=16*1024*1024&&size as usize%stride==0&&(size==0||!data.is_null());
                let out=if valid&&size>0{std::slice::from_raw_parts(data,size as usize).chunks_exact(fmt.bytes).map(pcm).collect()}else{Vec::new()};
                unlock(buffer.0);
                if !valid{return Err("Invalid PCM packet".into());}
                if !out.is_empty(){self.stream_eof=flags&2!=0;return Ok(Some((stamp,out)));}
            }
            if flags&2!=0{self.stream_eof=true;return Ok(None);}
        }
        Err("Too many empty PCM packets".into())
    }
    // Exact integer branch: never convert to float or negotiate a different
    // rate/channel count/valid-bit depth. Used only by the direct FLAC source.
    pub unsafe fn raw_matches(&self,rate:u32,ch:usize,bits:u16)->bool{
        let expected=Format{rate,channels:ch,bytes:usize::from(bits/8)};
        if self.format!=expected||get_format(&self.reader)!=Some(expected){return false;}
        let f:unsafe extern "system" fn(P,u32,*mut P)->i32=std::mem::transmute(self.reader.slot(6));
        let mut p=null_mut();let hr=f(self.reader.0,AUDIO,&mut p);let Some(m)=Com::new(p)else{return false;};if hr<0{return false;}
        const VALID:Guid=Guid{a:0xd9bf8d6a,b:0x9530,c:0x4b7c,d:[0x9d,0xdf,0xff,0x6f,0xd5,0x8b,0xbd,0x06]};
        const MASK:Guid=Guid{a:0x55fb5765,b:0x644a,c:0x4caf,d:[0x84,0x79,0x93,0x89,0x83,0xbb,0x15,0x88]};
        get_u32(&m,&VALID).map_or(true,|v|v==u32::from(bits))&&get_u32(&m,&MASK).map_or(true,|v|v==0||v==(if ch==1{4}else{3}))
    }
    pub unsafe fn raw_seek(&mut self,frame:u64)->Result<(),String>{
        let value=((frame as u128*TICKS as u128)/self.format.rate as u128).min(i64::MAX as u128)as i64;
        let p=Position{vt:20,reserved:[0;3],value,tail:0};
        let seek:unsafe extern "system" fn(P,*const Guid,*const Position)->i32=std::mem::transmute(self.reader.slot(8));
        let hr=seek(self.reader.0,&ZERO,&p);if hr<0{return Err(format!("Direct FLAC seek HRESULT {hr:#x}"));}
        self.stream_eof=false;self.fresh=false;self.cache.clear();Ok(())
    }
    pub unsafe fn raw_next(&mut self)->Result<Option<(i64,Vec<u8>)>,String>{
        if self.stream_eof{return Ok(None);}
        let read:unsafe extern "system" fn(P,u32,u32,*mut u32,*mut u32,*mut i64,*mut P)->i32=std::mem::transmute(self.reader.slot(9));
        let fmt=self.format;let stride=fmt.channels*fmt.bytes;
        for _ in 0..192 {
            let(mut flags,mut stamp,mut p)=(0u32,0i64,null_mut());
            let hr=read(self.reader.0,AUDIO,0,null_mut(),&mut flags,&mut stamp,&mut p);let sample=Com::new(p);
            if hr<0||flags&1!=0||flags&0x100!=0{return Err(format!("Direct FLAC ReadSample hr={hr:#x} flags={flags:#x}"));}
            if flags&0x30!=0&&!self.raw_matches(fmt.rate,fmt.channels,(fmt.bytes*8)as u16){return Err("Direct FLAC PCM format changed".into());}
            if let Some(sample)=sample{
                let contiguous:unsafe extern "system" fn(P,*mut P)->i32=std::mem::transmute(sample.slot(41));
                let mut p=null_mut();let hr=contiguous(sample.0,&mut p);let buffer=Com::new(p).ok_or("Missing direct FLAC media buffer")?;if hr<0{return Err(format!("Direct FLAC contiguous hr={hr:#x}"));}
                let lock:unsafe extern "system" fn(P,*mut *mut u8,*mut u32,*mut u32)->i32=std::mem::transmute(buffer.slot(3));let unlock:unsafe extern "system" fn(P)->i32=std::mem::transmute(buffer.slot(4));
                let(mut data,mut size)=(null_mut(),0u32);let hr=lock(buffer.0,&mut data,null_mut(),&mut size);if hr<0{return Err(format!("Direct FLAC Lock hr={hr:#x}"));}
                let valid=size<=16*1024*1024&&size as usize%stride==0&&(size==0||!data.is_null());
                let out=if valid&&size>0{std::slice::from_raw_parts(data,size as usize).to_vec()}else{Vec::new()};unlock(buffer.0);
                if !valid{return Err("Invalid direct FLAC PCM packet".into());}
                if !out.is_empty(){self.stream_eof=flags&2!=0;return Ok(Some((stamp,out)));}
            }
            if flags&2!=0{self.stream_eof=true;return Ok(None);}
        }
        Err("Too many empty direct FLAC packets".into())
    }
    // Direct seek: request one second of codec preroll, then trim by the actual
    // sample timestamp. Reject late/missing timestamps rather than play wrong PCM.
    // Work is bounded independently of the requested position in the track.
    pub unsafe fn seek_pcm_frame(&mut self,target:u64)->Result<(Vec<f32>,u64),String>{
        let rate=self.format.rate as u64;let ch=self.format.channels;
        let seek_frame=target.saturating_sub(rate);
        let value=((seek_frame as u128*TICKS as u128)/rate as u128).min(i64::MAX as u128)as i64;
        let pos=Position{vt:20,reserved:[0;3],value,tail:0};
        let seek:unsafe extern "system" fn(P,*const Guid,*const Position)->i32=std::mem::transmute(self.reader.slot(8));
        let hr=seek(self.reader.0,&ZERO,&pos);if hr<0{return Err(format!("Native SetCurrentPosition hr={hr:#x}"));}
        self.stream_eof=false;self.fresh=false;self.cache.clear();self.origin=0;
        let mut decoded=0u64;
        for _ in 0..4096{
            let Some((stamp,mut packet))=self.next_pcm_timed()? else{return Err("EOF before direct seek target".into());};
            let frames=(packet.len()/ch)as u64;decoded=decoded.saturating_add(frames);
            if decoded>rate*4{return Err("Direct seek preroll exceeded four seconds of PCM".into());}
            // Round to the nearest PCM frame; MF timestamps have 100 ns resolution.
            let start=(stamp as i128*rate as i128+TICKS as i128/2).div_euclid(TICKS as i128);
            let wanted=target as i128;
            if start>wanted{return Err(format!("Direct seek landed late: {start} > {wanted}"));}
            if wanted-start>=frames as i128{continue;}
            let skip=(wanted-start)as usize*ch;
            if skip>0{packet.drain(..skip);}
            return Ok((packet,decoded));
        }
        Err("Direct seek packet limit".into())
    }
    fn index(&self,t:i64)->Option<usize>{let delta=t.saturating_sub(self.origin);if delta<0{return None;}let n=(delta as i128*self.format.rate as i128/TICKS as i128) as usize;if n.checked_add(N)?<=self.cache.len()/self.format.channels{Some(n)}else{None}}
    pub fn bars(&mut self,t:i64)->Option<[f32;32]>{let t=t.max(0);let index=if let Some(i)=self.index(t){i}else{if unsafe{self.refill(t)}.is_none(){self.cache.clear();return None;}if self.origin>t{if self.origin-t>500_000{return None;}0}else{((t-self.origin)as i128*self.format.rate as i128/TICKS as i128)as usize}};let channels=self.format.channels;let slice=self.cache.get(index.checked_mul(channels)?..)?;if slice.len()/channels<32{return None;}Some(super::music::spectrum_channels(&slice[..slice.len().min(N*channels)],self.format.rate,channels))}
    unsafe fn refill(&mut self,t:i64)->Option<()>{
        self.cache.clear();self.origin=t;
        let seek:unsafe extern "system" fn(P,*const Guid,*const Position)->i32=std::mem::transmute(self.reader.slot(8));let seek_t=t.saturating_sub(PREROLL).max(0);
        let pos=Position{vt:20,reserved:[0;3],value:seek_t,tail:0};
        // A newly opened reader is already at the beginning: avoid flushing it.
        let must_seek=!self.fresh||seek_t!=0;
        self.fresh=false;
        if must_seek&&seek(self.reader.0,&ZERO,&pos)<0{return None;}
        #[cfg(test)] eprintln!("PCM refill: target={t} seek={seek_t} explicit_seek={must_seek} rate={} channels={} bytes/sample={}",self.format.rate,self.format.channels,self.format.bytes);
        let read:unsafe extern "system" fn(P,u32,u32,*mut u32,*mut u32,*mut i64,*mut P)->i32=std::mem::transmute(self.reader.slot(9));
        let fmt=self.format;let limit=(fmt.rate as usize/2).max(N);let stride=fmt.channels*fmt.bytes;
        // Bound work even for files returning tiny packets or repeated empty samples.
        for _ in 0..192{
            let(mut flags,mut stamp,mut p)=(0u32,0i64,null_mut());let hr=read(self.reader.0,AUDIO,0,null_mut(),&mut flags,&mut stamp,&mut p);let sample=Com::new(p);if hr<0||flags&1!=0{self.cache.clear();return None;}if flags&0x30!=0&&get_format(&self.reader)!=Some(fmt){self.cache.clear();return None;}
            if let Some(sample)=sample{
                let contiguous:unsafe extern "system" fn(P,*mut P)->i32=std::mem::transmute(sample.slot(41));let mut p=null_mut();let hr=contiguous(sample.0,&mut p);let buffer=Com::new(p)?;if hr<0{return None;}
                let lock:unsafe extern "system" fn(P,*mut *mut u8,*mut u32,*mut u32)->i32=std::mem::transmute(buffer.slot(3));let unlock:unsafe extern "system" fn(P)->i32=std::mem::transmute(buffer.slot(4));let(mut data,mut size)=(null_mut(),0u32);if lock(buffer.0,&mut data,null_mut(),&mut size)<0{return None;}
                if !data.is_null()&&size<=16*1024*1024{
                    let bytes=std::slice::from_raw_parts(data,size as usize);let frames=bytes.len()/stride;
                    let skip=if self.cache.is_empty(){(((t.saturating_sub(stamp).max(0)as i128*fmt.rate as i128+TICKS as i128-1)/TICKS as i128).min(frames as i128))as usize}else{0};
                    if skip<frames{
                        let first=stamp.saturating_add((skip as i64*TICKS)/fmt.rate as i64);
                        if self.cache.is_empty(){self.origin=first;}else{let expected=self.origin.saturating_add((self.cache.len()/fmt.channels)as i64*TICKS/fmt.rate as i64);if first.abs_diff(expected)>200_000{unlock(buffer.0);break;}}
                        for frame in bytes.chunks_exact(stride).skip(skip).take(limit-self.cache.len()/fmt.channels){
                            // Preserve channel samples independently for the FFT.
                            self.cache.extend(frame.chunks_exact(fmt.bytes).map(pcm));
                        }
                    }
                }
                unlock(buffer.0);
            }
            if flags&2!=0||self.cache.len()/fmt.channels>=limit{break;}
        }
        #[cfg(test)] {
            let peak=self.cache.iter().fold(0f32,|a,&x|a.max(x.abs()));
            eprintln!("PCM cache: origin={} frames={} peak={peak:.6}",self.origin,self.cache.len()/fmt.channels);
        }
        if self.cache.len()/fmt.channels>=32{Some(())}else{None}
    }
}
fn pcm(c:&[u8])->f32{match c.len(){1=>(c[0]as f32-128.)/128.,2=>i16::from_le_bytes([c[0],c[1]])as f32/32768.,3=>((i32::from_le_bytes([0,c[0],c[1],c[2]]))as f64/2147483648.)as f32,4=>(i32::from_le_bytes([c[0],c[1],c[2],c[3]])as f64/2147483648.)as f32,_=>0.}}
#[cfg(test)]mod tests{
 use super::*;use crate::win::{CoInitializeEx,CoUninitialize};
 #[test]fn pcm_conversion(){assert_eq!(pcm(&[128]),0.);assert_eq!(pcm(&[0,128]),-1.);assert_eq!(pcm(&[0,0,128]),-1.);assert_eq!(pcm(&[0,0,0,128]),-1.);assert_eq!(std::mem::size_of::<Position>(),24);}
 #[test]fn compressed_fixtures_decode(){unsafe{let hr=CoInitializeEx(null_mut(),2);assert!(hr>=0);struct Apartment;impl Drop for Apartment{fn drop(&mut self){unsafe{CoUninitialize();}}}let _apartment=Apartment;for (file,hz) in [("aurora-tone-2.mp3",660f32),("aurora-tone-3.flac",330f32)]{let p=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(file);let mut d=Decoder::open(&p).unwrap_or_else(||panic!("System decoder unavailable: {file}"));for t in [10_000_000,11_600_000,40_000_000,10_000_000]{let b=d.bars(t).unwrap_or_else(||panic!("No PCM at {t} in {file}"));assert!(b.iter().all(|v|v.is_finite()&&*v>=0.&&*v<=1.));assert!(b.iter().any(|v|*v>0.03),"Silent spectrum: {file} at {t}; origin={} rate={} channels={} bytes/sample={} cache_peak={:.6} bars={b:?}",d.origin,d.format.rate,d.format.channels,d.format.bytes,d.cache.iter().fold(0f32,|a,&x|a.max(x.abs())));let peak=b.iter().enumerate().max_by(|a,b|a.1.total_cmp(b.1)).unwrap().0;let high=(d.format.rate as f32*0.45).min(16000.);let expected=((hz/50.).ln()/(high/50.).ln()*32.).floor()as usize;assert!(peak.abs_diff(expected)<=1,"Wrong spectral peak: {file}: {peak} vs {expected}");}}}}
}
