//! Native two-track PCM mixer and the asynchronous GUI transport.
use super::{Apartment,Output,Track};
use crate::{music_eq::{Dsp,Settings},music_fade,music_rg,music::spectrum_channels};
use std::{path::Path,time::{Duration,Instant}};
#[derive(Clone,Copy,Default)]
pub(crate) struct Options{pub fade_ms:u32,pub eq:Settings,pub rg:bool}
struct Buffered{track:Track,buf:Vec<f32>,pos:usize,dsp:Dsp,eq:Settings,rg:i32,clipped:u64,raw:bool,tag_rg:i32,conversion:Option<super::resample::Converter>,converted_format:Option<(u32,usize)>,input:Vec<f32>}
impl Buffered{
 unsafe fn open(path:&Path,opt:Options)->Result<Self,String>{let track=Track::open(path)?;let tag_rg=(music_rg::read(path).db().unwrap_or(0.)*100.).round()as i32;let rg=if opt.rg{tag_rg}else{0};Ok(Self{track,buf:Vec::new(),pos:0,dsp:Dsp::new(),eq:opt.eq,rg,clipped:0,raw:false,tag_rg,conversion:None,converted_format:None,input:Vec::new()})}
 fn format(&self)->(u32,usize){self.converted_format.unwrap_or_else(||self.track.format())}
 fn eof(&self)->bool{self.conversion.as_ref().map_or(self.track.eof,|c|c.done())}
 fn convert_to(&mut self,rate:u32,ch:usize)->Result<(),String>{let(src,ic)=self.track.format();if (src,ic)!=(rate,ch){self.conversion=Some(super::resample::Converter::new(src,ic,rate,ch)?);self.converted_format=Some((rate,ch));}Ok(())}
 unsafe fn append(&mut self,n:usize)->Result<(),String>{
  let Some(c)=&mut self.conversion else{self.track.append(n,&mut self.buf)?;return Ok(());};
  let ic=self.track.format().1;let oc=self.converted_format.unwrap().1;let target=self.buf.len()+n;
  while self.buf.len()<target&&!c.done(){c.pull((target-self.buf.len())/oc,&mut self.buf);if self.buf.len()==target||c.done(){break;}self.input.clear();self.track.append(2048*ic,&mut self.input)?;c.push(&self.input)?;if self.track.eof{c.finish();}}
  Ok(())
 }
 fn available(&self)->usize{self.buf.len()-self.pos}
 unsafe fn ensure(&mut self,n:usize)->Result<(),String>{
    if self.available()>=n{return Ok(());}
    // Amortized compaction; consumed data never grows with track duration.
    if self.pos>0&&(self.pos>=self.available()||self.pos>=n.max(8192)){self.buf.copy_within(self.pos..,0);self.buf.truncate(self.buf.len()-self.pos);self.pos=0;}
    let need=n-self.available();let old=self.buf.len();self.append(need)?;
    let(rate,ch)=self.format();if !self.raw{self.clipped+=self.dsp.process_native(rate,ch,self.eq,self.rg,&mut self.buf[old..]);}Ok(())
 }
 fn take_live(&mut self,n:usize,out:&mut Vec<f32>,opt:Options)->u64{let at=out.len();self.take(n,out);let(rate,ch)=self.format();let c=self.dsp.process_native(rate,ch,opt.eq,if opt.rg{self.tag_rg}else{0},&mut out[at..]);self.clipped+=c;c}
 fn take(&mut self,n:usize,out:&mut Vec<f32>){out.extend_from_slice(&self.buf[self.pos..self.pos+n]);self.pos+=n;}
}
struct Mixer{a:Buffered,b:Buffered,rate:u32,ch:usize,overlap:usize,phase:u8,fade_total:usize,fade_done:usize,frames:u64,boundary:Option<u64>}
impl Mixer{
 unsafe fn open(a:&Path,b:&Path,opt:Options)->Result<Self,String>{
    if opt.fade_ms>15000{return Err("Crossfade exceeds 15 seconds".into());}
    let mut a=Buffered::open(a,opt)?;let mut b=Buffered::open(b,opt)?;let(rate,ch)=a.track.format();
    if b.track.format().1>ch{return Err("Stereo needs a stereo output segment".into());}
    b.convert_to(rate,ch)?;
    if !(1..=2).contains(&ch)||!(8000..=192000).contains(&rate){return Err("Native mixer requires mono/stereo PCM".into());}
    let requested=(u64::from(rate)*u64::from(opt.fade_ms)/1000)as usize;
    b.ensure(requested.max(1)*ch)?;a.ensure(ch)?;
    if a.available()==0||b.available()==0{return Err("Empty track".into());}
    let overlap=requested.min(b.available()/ch);
    Ok(Self{a,b,rate,ch,overlap,phase:0,fade_total:0,fade_done:0,frames:0,boundary:None})
 }
 unsafe fn fill(&mut self,frames:usize,out:&mut Vec<f32>)->Result<(),String>{
    out.clear();let ch=self.ch;let target=frames.checked_mul(ch).ok_or("Frame overflow")?;
    while out.len()<target{
      let want=target-out.len();
      match self.phase{
       0=>{
          // Retain at most the desired overlap before EOF; no duration estimate or timestamp needed.
          self.a.ensure(want+self.overlap*ch)?;
          let plain=self.a.available().saturating_sub(self.overlap*ch).min(want);
          self.a.take(plain,out);
          if out.len()==target{break;}
          if !self.a.eof(){return Err("Incomplete PCM lookahead".into());}
          self.fade_total=self.a.available()/ch;
          if self.fade_total>self.overlap{return Err("Unexpected overlap length".into());}
          self.boundary=Some(self.frames+(out.len()/ch)as u64);
          self.phase=if self.fade_total==0{2}else{1};
       },
       1=>{
          let n=(want/ch).min(self.fade_total-self.fade_done);
          for i in 0..n{
            let at=self.fade_done+i;
            let t=if self.fade_total==1{0.5}else{at as f64/(self.fade_total-1)as f64};
            let(ga,gb)=music_fade::gains(t);
            for c in 0..ch{let x=self.a.buf[self.a.pos+i*ch+c];let y=self.b.buf[self.b.pos+i*ch+c];out.push((x*ga+y*gb).clamp(-1.,1.));}
          }
          self.a.pos+=n*ch;self.b.pos+=n*ch;self.fade_done+=n;
          if self.fade_done==self.fade_total{self.phase=2;}
       },
       _=>{
          self.b.ensure(want)?;let n=want.min(self.b.available());self.b.take(n,out);if n==0{break;}
       }
      }
    }
    self.frames+=(out.len()/ch)as u64;Ok(())
 }
}
struct Tap{pcm:Vec<f32>,cap:usize}
impl Tap{fn new(ch:usize)->Self{Self{pcm:Vec::with_capacity(2048*ch),cap:2048*ch}}fn push(&mut self,p:&[f32]){let p=&p[p.len().saturating_sub(self.cap)..];let n=(self.pcm.len()+p.len()).saturating_sub(self.cap);if n>0{self.pcm.drain(..n);}self.pcm.extend_from_slice(p);}fn peak(&self,rate:u32,ch:usize)->f32{spectrum_channels(&self.pcm,rate,ch).into_iter().fold(0.,f32::max)}}
#[derive(Debug)]struct Report{frames:u64,boundary:u64,overlap:usize,clock_start:u64,clock_end:u64,underruns:u32,peak:f32,clipped:u64,rg_a:i32,rg_b:i32}
impl std::fmt::Display for Report{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{write!(f,"frames={} boundary={} overlap={} clock={}..{} underruns={} spectrum_peak={:.5} dsp_clipped={} rg_a_db={:.2} rg_b_db={:.2}",self.frames,self.boundary,self.overlap,self.clock_start,self.clock_end,self.underruns,self.peak,self.clipped,self.rg_a as f64/100.,self.rg_b as f64/100.)}}
unsafe fn play(a:&Path,b:&Path,opt:Options,limit:Duration)->Result<Report,String>{
 let _apt=Apartment::new()?;let mut m=Mixer::open(a,b,opt)?;let mut o=Output::open(m.rate,m.ch)?;let cap=o.capacity as usize;let mut packet=Vec::with_capacity(cap*m.ch);let(rate,ch)=(m.rate,m.ch);let mut tap=Tap::new(ch);let mut peak=0f32;let mut last_fft=Instant::now()-Duration::from_secs(1);
 let mut submit=|o:&Output,p:&mut Vec<f32>|->Result<(),String>{
    tap.push(p);if last_fft.elapsed()>=Duration::from_millis(160){peak=peak.max(tap.peak(rate,ch));last_fft=Instant::now();}
    for v in p.iter_mut(){*v*=0.25;}o.submit(p)
 };
 m.fill(cap,&mut packet)?;if packet.is_empty(){return Err("No frames".into());}submit(&o,&mut packet)?;o.start()?;let first=o.clock()?;let deadline=Instant::now()+limit;let mut eof=false;let mut underruns=0;
 loop{if Instant::now()>=deadline{return Err("Native mix deadline".into());}o.wait()?;let pad=o.padding()?;if eof&&pad==0{break;}if !eof{let free=(o.capacity-pad)as usize;if free>0{m.fill(free,&mut packet)?;if packet.is_empty(){eof=true;}else{if pad==0||o.padding()?==0{underruns+=1;}submit(&o,&mut packet)?;if packet.len()/m.ch<free{eof=true;}}}}}
 let end=o.clock()?;o.stop()?;drop(submit);let r=Report{frames:m.frames,boundary:m.boundary.ok_or("No boundary")?,overlap:m.fade_total,clock_start:first,clock_end:end,underruns,peak,clipped:m.a.clipped+m.b.clipped,rg_a:m.a.rg,rg_b:m.b.rg};if end<=first||underruns>0{return Err(format!("Native mix output failed: {r}"));}Ok(r)
}
#[cfg(test)]mod tests{
 use super::*;use super::super::fixtures;
 unsafe fn collect(m:&mut Mixer,block:usize)->Vec<f32>{let mut out=Vec::new();let mut p=Vec::new();loop{m.fill(block,&mut p).unwrap();if p.is_empty(){break;}out.extend_from_slice(&p);assert!(out.len()<4_000_000);}out}
 #[test]fn native_mix_sample_exact(){unsafe{
  let _apt=Apartment::new().unwrap();let f=fixtures();let reference=std::fs::read(f.join("native-reference.pcm")).unwrap();let r:Vec<f32>=reference.chunks_exact(2).map(|b|i16::from_le_bytes([b[0],b[1]])as f32/32768.).collect();
  for(ms,block)in [(0,997),(250,127),(250,8192),(1500,997)]{let mut m=Mixer::open(&f.join("native-a.wav"),&f.join("native-b.wav"),Options{fade_ms:ms,..Options::default()}).unwrap();let out=collect(&mut m,block);let overlap=(48*ms as usize).min(48000);let boundary=48000-overlap;assert_eq!(m.boundary,Some(boundary as u64));assert_eq!(m.fade_total,overlap);assert_eq!(out.len(),(96000-overlap)*2);assert_eq!(&out[..boundary*2],&r[..boundary*2]);for i in 0..overlap{let(ga,gb)=music_fade::gains(i as f64/(overlap-1)as f64);for c in 0..2{let x=r[(boundary+i)*2+c]*ga+r[(48000+i)*2+c]*gb;assert!((out[(boundary+i)*2+c]-x).abs()<1e-7);}}assert_eq!(&out[48000*2..],&r[(48000+overlap)*2..]);}
  println!("NATIVE MIX SAMPLE PASS: gapless, 250ms overlap, short tracks, varying blocks");
 }}
 #[test]fn native_mix_dsp_and_tap(){unsafe{
  let _apt=Apartment::new().unwrap();let f=fixtures();for file in ["aurora-rg.mp3","aurora-rg.flac"]{let p=f.join(file);let mut raw=Mixer::open(&p,&p,Options::default()).unwrap();let mut dsp=Mixer::open(&p,&p,Options{rg:true,eq:Settings{preamp:-3,auto:false,..Settings::default()},..Options::default()}).unwrap();let(mut x,mut y)=(Vec::new(),Vec::new());raw.fill(4096,&mut x).unwrap();dsp.fill(4096,&mut y).unwrap();assert_eq!(x.len(),y.len());assert_eq!(dsp.a.rg,-725);let scale=10f32.powf(-10.25/20.);assert!(x.iter().any(|v|v.abs()>0.01));for(a,b)in x.iter().zip(&y){assert!((*a*scale-*b).abs()<1e-6);}let mut tap=Tap::new(dsp.ch);tap.push(&y);assert_eq!(tap.pcm.len(),2048*dsp.ch);assert!(tap.peak(dsp.rate,dsp.ch)>0.01);println!("NATIVE MIX DSP PASS {file}: RG -7.25dB, preamp -3dB, real postmix FFT");}
 }}
 #[test]fn native_mix_independent_replaygain(){unsafe{
  let _apt=Apartment::new().unwrap();let f=fixtures();let(a,b)=(f.join("aurora-rg.mp3"),f.join("aurora-tone-2.mp3"));let mut reference=Mixer::open(&a,&b,Options::default()).unwrap();let raw=collect(&mut reference,4096);let edge=reference.boundary.unwrap()as usize;let ch=reference.ch;
  let mut m=Mixer::open(&a,&b,Options{fade_ms:250,rg:true,..Options::default()}).unwrap();let out=collect(&mut m,997);let overlap=m.fade_total;let start=edge-overlap;assert_eq!((m.a.rg,m.b.rg),(-725,0));assert_eq!(m.boundary,Some(start as u64));assert_eq!(out.len(),raw.len()-overlap*ch);let gain=10f32.powf(-7.25/20.);
  for(i,y)in out.iter().enumerate(){let frame=i/ch;let c=i%ch;let x=if frame<start{raw[i]*gain}else if frame<edge{let k=frame-start;let(ga,gb)=music_fade::gains(k as f64/(overlap-1)as f64);raw[i]*gain*ga+raw[(edge+k)*ch+c]*gb}else{raw[i+overlap*ch]};assert!((x-*y).abs()<2e-6,"frame {frame}");}
  println!("NATIVE MIX INDEPENDENT RG PASS: tagged/untagged MP3");
 }}
 #[test]fn real_wasapi_native_crossfade(){let f=fixtures();let r=unsafe{play(&f.join("native-a.wav"),&f.join("native-b.wav"),Options{fade_ms:250,eq:Settings{preamp:-3,..Settings::default()},rg:false},Duration::from_secs(12))}.unwrap();assert_eq!((r.frames,r.boundary,r.overlap),(84000,36000,12000));assert!(r.peak>0.01);println!("REAL NATIVE CROSSFADE PASS: {r}");}
}
pub(super) fn run_cli()->i32{
 let args:Vec<_>=std::env::args_os().skip(2).collect();if args.len()!=5{return 2;}
 let log=Path::new(&args[2]);let Some(ms)=args[3].to_str().and_then(|s|s.parse::<u32>().ok()).filter(|n|*n<=15000)else{return 2;};let opt=match args[4].to_str(){Some("flat")=>Options{fade_ms:ms,..Options::default()},Some("dsp")=>Options{fade_ms:ms,eq:Settings{preamp:-3,auto:false,..Settings::default()},rg:true},_=>return 2};
 let r=unsafe{play(Path::new(&args[0]),Path::new(&args[1]),opt,Duration::from_secs(1800))};let(code,text)=match r{Ok(r)=>(0,format!("NATIVE MIX QA PASS: {r}\n")),Err(e)=>(1,format!("NATIVE MIX QA FAIL: {e}\n"))};if std::fs::write(log,text).is_err(){3}else{code}
}

mod control { include!("native_control.rs"); }
pub(super) fn run_control_cli()->i32{control::run_cli()}
pub(crate) use control::{Gui,GuiCommand,GuiSnapshot};
