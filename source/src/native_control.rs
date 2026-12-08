// 0.6.5-D: native asynchronous transport and Win32 Player bridge.
use super::*;
use std::{path::PathBuf,sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU32,AtomicU64,Ordering},mpsc::{self,Receiver,SyncSender,TryRecvError,TrySendError}},thread};
const BLOCK:usize=2048;
const DEPTH:usize=8;
#[derive(Clone,Copy,Debug)]struct Mark{index:usize,at:u64,offset:u64,duration:i64}
type Marks=Arc<Mutex<Vec<Mark>>>;
#[derive(Clone)]struct Live{opt:Arc<Mutex<Options>>,visual:Arc<AtomicU32>,volume:u8,muted:bool,resume:i64,paused:bool,stats:Arc<Stats>,endpoint:Option<String>,exclusive:bool}
#[derive(Default)]struct Stats{frames:AtomicU64,clipped:AtomicU64}
impl Stats{fn add(&self,frames:usize,clipped:u64){self.frames.fetch_add(frames as u64,Ordering::Relaxed);self.clipped.fetch_add(clipped,Ordering::Relaxed);}}
fn mark_at(marks:&[Mark],frame:u64)->Option<Mark>{marks.iter().rev().find(|m|m.at<=frame).copied()}
fn ticks(frames:u64,rate:u32)->i64{((frames as u128*10_000_000)/rate.max(1)as u128).min(i64::MAX as u128)as i64}

// Keep at most two active decoders and a bounded tail/head lookahead.
struct Queue {
 paths:Arc<Vec<PathBuf>>, opt:Options, current:Option<Buffered>, next:Option<Buffered>,
 index:usize, rate:u32,ch:usize, overlap:usize, fade:Option<(usize,usize)>, frames:u64,marks:Marks,live:Option<Live>,
}
impl Queue {
 #[cfg(test)] unsafe fn new(paths:Arc<Vec<PathBuf>>,start:usize,opt:Options)->Result<Self,String>{
  Self::with_live(paths,start,opt,Arc::new(Mutex::new(Vec::new())),None)
 }
 unsafe fn with_live(paths:Arc<Vec<PathBuf>>,start:usize,opt:Options,marks:Marks,live:Option<Live>)->Result<Self,String>{
  if paths.len()>4096 || opt.fade_ms>15000{return Err("Queue or fade limit".into());}
  let path=paths.get(start).ok_or("Invalid queue index")?;
  let mut current=Buffered::open(path,opt)?;current.raw=live.is_some();let(rate,ch)=current.track.format();let duration=current.track.decoder.duration();
  if !(1..=2).contains(&ch)||!(8000..=192000).contains(&rate){return Err("Unsupported native PCM format".into());}
  marks.lock().unwrap().push(Mark{index:start,at:0,offset:0,duration});let mut q=Self{paths,opt,current:Some(current),next:None,index:start,rate,ch,overlap:0,fade:None,frames:0,marks,live};q.prepare_next()?;Ok(q)
 }
 // Seek in the selected source's own timeline, before any track mixing.
 // Warm the EQ with 250 ms of real audio (not silence) and keep that state.
 unsafe fn fast_seek(&mut self,frame:u64)->Result<u64,String>{
  let a=self.current.as_mut().ok_or("Missing seek track")?;
  let opt=self.live.as_ref().map(|l|*l.opt.lock().unwrap()).unwrap_or(self.opt);
  let warm=frame.min(self.rate as u64/4);let from=frame-warm;
  let decoded=a.track.seek_frame(from)?;a.buf.clear();a.pos=0;a.dsp=crate::music_eq::Dsp::new();
  let mut prefix=Vec::new();let n=warm as usize*self.ch;
  if a.track.append(n,&mut prefix)?!=n{return Err("EOF during DSP seek warmup".into());}
  let _=a.dsp.process_native(self.rate,self.ch,opt.eq,if opt.rg{a.tag_rg}else{0},&mut prefix);
  self.frames=frame;Ok(decoded+warm)
 }
 unsafe fn prepare_next(&mut self)->Result<(),String>{
  self.overlap=0;self.fade=None;
  self.next=if let Some(path)=self.paths.get(self.index+1){
   let mut b=match Buffered::open(path,self.opt){Ok(b)=>b,Err(e)=>{if self.live.is_some(){self.next=None;return Ok(());}return Err(e);}};
   b.raw=self.live.is_some();
   // Never silently collapse a stereo recording into mono. The GUI opens
   // a fresh stereo segment at this boundary instead.
   if b.track.format().1>self.ch{if self.live.is_some(){self.next=None;return Ok(());}return Err("Stereo needs a stereo output segment".into());}
   if let Err(e)=b.convert_to(self.rate,self.ch){if self.live.is_some(){self.next=None;return Ok(());}return Err(e);}
   let mut wanted=(u64::from(self.rate)*u64::from(self.opt.fade_ms)/1000)as usize;
   // GUI avoids consuming an entire short song in one transition. Metadata is
   // advisory; the actual tail/head is still bounded by decoded PCM.
   if self.live.is_some(){for d in [self.current.as_ref().map(|c|c.track.decoder.duration()).unwrap_or(0),b.track.decoder.duration()]{if d>0{wanted=wanted.min((d as u128*self.rate as u128/20_000_000)as usize);}}}
   if let Err(e)=b.ensure(wanted.max(1)*self.ch){if self.live.is_some(){self.next=None;return Ok(());}return Err(e);}
   if b.available()==0{if self.live.is_some(){self.next=None;return Ok(());}return Err("Empty next track".into());}
   self.overlap=wanted.min(b.available()/self.ch);if self.live.is_some()&&b.eof(){self.overlap=self.overlap.min(b.available()/self.ch/2);}Some(b)
  }else{None};Ok(())
 }
 unsafe fn advance(&mut self,at:u64,offset:u64)->Result<(),String>{
  self.current=self.next.take();self.index+=1;
  if let Some(c)=&self.current{let duration=c.track.decoder.duration();self.marks.lock().unwrap().push(Mark{index:self.index,at,offset,duration});self.prepare_next()?;}else{self.fade=None;self.overlap=0;}Ok(())
 }
 unsafe fn fill(&mut self,frames:usize,out:&mut Vec<f32>)->Result<(),String>{
  out.clear();let ch=self.ch;let target=frames.checked_mul(ch).ok_or("Queue frame overflow")?;let opt=self.live.as_ref().map(|l|*l.opt.lock().unwrap()).unwrap_or(self.opt);
  while out.len()<target && self.current.is_some(){
   let want=target-out.len();
   if let Some((done,total))=self.fade{
    let n=(want/ch).min(total-done);
    let a=self.current.as_mut().ok_or("Missing fade A")?;let b=self.next.as_mut().ok_or("Missing fade B")?;
    let(mut aa,mut bb)=(Vec::new(),Vec::new());if let Some(l)=&self.live{let ca=a.take_live(n*ch,&mut aa,opt);let cb=b.take_live(n*ch,&mut bb,opt);l.stats.add(n*2,ca+cb);}
    for i in 0..n{let t=if total==1{0.5}else{(done+i)as f64/(total-1)as f64};let(ga,gb)=music_fade::gains(t);for c in 0..ch{let (x,y)=if self.live.is_some(){(aa[i*ch+c],bb[i*ch+c])}else{(a.buf[a.pos+i*ch+c],b.buf[b.pos+i*ch+c])};out.push((x*ga+y*gb).clamp(-1.,1.));}}
    if self.live.is_none(){a.pos+=n*ch;b.pos+=n*ch;}
    if done+n==total{self.advance(self.frames+(out.len()/ch)as u64,total as u64)?;}else{self.fade=Some((done+n,total));}
   }else{
    let a=self.current.as_mut().ok_or("Missing current track")?;
    a.ensure(want+self.overlap*ch)?;
    let n=a.available().saturating_sub(self.overlap*ch).min(want);if let Some(l)=&self.live{let c=a.take_live(n,out,opt);l.stats.add(n/ch,c);}else{a.take(n,out);}
    if out.len()==target{break;}
    if !a.eof(){return Err("Incomplete queue lookahead".into());}
    let tail=a.available()/ch;
    if tail==0{self.advance(self.frames+(out.len()/ch)as u64,0)?;}else{self.fade=Some((0,tail));}
   }
  }self.frames+=(out.len()/ch)as u64;Ok(())
 }
}
// Producer cancellation is checked between decode blocks and while waiting for space.
// COM and all MF readers remain on the producer thread.
enum Packet{Ready(u32,usize,u64),Data(Vec<f32>),End,Error(String)}
fn send_packet(tx:&SyncSender<Packet>,cancel:&AtomicBool,mut p:Packet)->bool{
 loop{if cancel.load(Ordering::Acquire){return false;}match tx.try_send(p){Ok(())=>return true,Err(TrySendError::Full(v))=>{p=v;thread::sleep(Duration::from_millis(2));},Err(TrySendError::Disconnected(_))=>return false}}
}
struct Source{rx:Receiver<Packet>,cancel:Arc<AtomicBool>,join:Option<thread::JoinHandle<()>>,rate:u32,ch:usize,marks:Marks,initial_frame:u64}
impl Source{
 #[cfg(test)] fn open(paths:Arc<Vec<PathBuf>>,start:usize,opt:Options,skip:u64)->Result<Self,String>{
  Self::with_live(paths,start,opt,skip,None,None)
 }
 fn with_live(paths:Arc<Vec<PathBuf>>,start:usize,opt:Options,skip:u64,live:Option<Live>,initial:Option<i64>)->Result<Self,String>{
  let marks=Arc::new(Mutex::new(Vec::new()));let producer_marks=marks.clone();
  let(tx,rx)=mpsc::sync_channel(DEPTH);let cancel=Arc::new(AtomicBool::new(false));let c=cancel.clone();
  let join=thread::Builder::new().name("aurora-pcm-decode".into()).spawn(move||{
   let r=(||->Result<(),String>{unsafe{
    let _apt=Apartment::new()?;let mut q=Queue::with_live(paths.clone(),start,opt,producer_marks.clone(),live.clone())?;
    let duration=q.marks.lock().unwrap().first().map(|m|m.duration).unwrap_or(0);let start_frame=initial.map(|t|{let t=if duration>0{t.clamp(0,duration.saturating_sub(500_000))}else{t.max(0)};(t as u128*q.rate as u128/10_000_000)as u64}).unwrap_or(skip);let(mut left,mut p)=(start_frame,Vec::new());
    // Preserve exact historical scan for offline/QA calls and short seeks.
    // Long GUI seeks use MF timestamp seeking; unsupported sources fall back
    // to the original exact scan, with an opt-in trace explaining why.
    if live.is_some()&&start_frame>2*q.rate as u64{
     let begin=Instant::now();match q.fast_seek(start_frame){
      Ok(decoded)=>{left=0;crate::video::clock_trace(format_args!("NATIVE FAST SEEK frame={start_frame} decoded_bound={decoded} ms={}",begin.elapsed().as_millis()));},
      Err(e)=>{crate::video::clock_trace(format_args!("NATIVE SEEK FALLBACK frame={start_frame}: {e}"));drop(q);producer_marks.lock().unwrap().clear();q=Queue::with_live(paths,start,opt,producer_marks,live)?;}
     }
    }
    while left>0{if c.load(Ordering::Acquire){return Ok(());}q.fill(left.min(BLOCK as u64)as usize,&mut p)?;let n=(p.len()/q.ch)as u64;if n==0{return Err("Seek past queue end".into());}left-=n;}
    if !send_packet(&tx,&c,Packet::Ready(q.rate,q.ch,start_frame)){return Ok(());}
    loop{if c.load(Ordering::Acquire){break;}q.fill(BLOCK,&mut p)?;if p.is_empty(){send_packet(&tx,&c,Packet::End);break;}
     if !send_packet(&tx,&c,Packet::Data(std::mem::take(&mut p))){break;}
    }Ok(())
   }})();if let Err(e)=r{send_packet(&tx,&c,Packet::Error(e));}
  }).map_err(|e|e.to_string())?;
  let mut s=Self{rx,cancel,join:Some(join),rate:0,ch:0,marks,initial_frame:0};
  match s.rx.recv_timeout(Duration::from_secs(15)){Ok(Packet::Ready(rate,ch,initial_frame))=>{s.rate=rate;s.ch=ch;s.initial_frame=initial_frame;Ok(s)},Ok(Packet::Error(e))=>Err(e),_=>Err("PCM producer startup timeout or protocol error".into())}
 }
}
impl Drop for Source{fn drop(&mut self){self.cancel.store(true,Ordering::Release);if let Some(j)=self.join.take(){let _=j.join();}}}
// Gain changes happen on the rendered samples, not the decoder lookahead.
struct Gain{current:f32,target:f32,step:f32,left:u32}
impl Gain{
 fn new()->Self{Self{current:0.25,target:0.25,step:0.,left:0}}
 fn set(&mut self,target:f32,rate:u32){self.target=target.clamp(0.,1.);self.left=(rate/50).max(1);self.step=(self.target-self.current)/self.left as f32;}
 fn apply(&mut self,ch:usize,p:&mut[f32])->f32{let mut peak=0f32;for frame in p.chunks_exact_mut(ch){if self.left>0{self.current+=self.step;self.left-=1;if self.left==0{self.current=self.target;}}for x in frame{*x*=self.current;peak=peak.max(x.abs());}}peak}
}
// Copy only the bounded, real pre-volume PCM into the visual tap. This is
// post mix/EQ/ReplayGain, but independent of the playback volume slider.
fn capture_visual_pcm(tap:&mut Vec<f32>,packet:&[f32],ch:usize){
 let cap=2048*ch;let p=&packet[packet.len().saturating_sub(cap)..];
 let drop=(tap.len()+p.len()).saturating_sub(cap);
 if drop>0{tap.drain(..drop);}tap.extend_from_slice(p);
}
#[derive(Clone,Copy,Debug)]struct Snapshot{start:usize,frame:u64,rate:u32,paused:bool,ended:bool,gain:f32,peak:f32,underruns:u32,track:usize,position:i64,duration:i64,bars:[f32;32]}
enum Cmd{Pause,Play,Seek(u64),Select(usize),SelectSeek(usize,i64),Volume(u8),Mute(bool),Status,Stop}
struct Request{cmd:Cmd,reply:mpsc::Sender<Result<Snapshot,String>>}
struct State{
 paths:Arc<Vec<PathBuf>>,opt:Options,source:Source,output:Option<Output>,freq:u64,
 pending:Vec<f32>,offset:usize,packet:Vec<f32>,start:usize,base:u64,submitted:u64,
 paused:bool,eof:bool,ended:bool,volume:u8,muted:bool,gain:Gain,peak:f32,underruns:u32,live:Option<Live>,tap:Vec<f32>,bars:[f32;32],last_fft:Instant,
}
impl State{
 unsafe fn with_live(paths:Arc<Vec<PathBuf>>,opt:Options,live:Option<Live>)->Result<Self,String>{
  let source=Source::with_live(paths.clone(),0,opt,0,live.clone(),live.as_ref().map(|l|l.resume))?;let output=Output::open_mode(source.rate,source.ch,live.as_ref().and_then(|l|l.endpoint.as_deref()),live.as_ref().is_some_and(|l|l.exclusive))?;let freq=output.frequency()?;
  let mut s=Self{paths,opt,source,output:Some(output),freq,pending:Vec::new(),offset:0,packet:Vec::new(),start:0,base:0,submitted:0,paused:false,eof:false,ended:false,volume:100,muted:false,gain:Gain::new(),peak:0.,underruns:0,live,tap:Vec::new(),bars:[0.;32],last_fft:Instant::now()};
  if let Some(l)=&s.live{s.volume=l.volume;s.muted=l.muted;s.paused=l.paused;s.base=s.source.initial_frame;s.gain.current=if l.muted{0.}else{l.volume as f32/100.};s.gain.target=s.gain.current;}
  s.prime()?;if !s.paused{s.output.as_mut().unwrap().start()?;}Ok(s)
 }
 unsafe fn snapshot(&self)->Result<Snapshot,String>{
  let clock=self.output.as_ref().unwrap().clock()?;let frame=((clock as u128*self.source.rate as u128)/self.freq as u128).min(self.submitted as u128)as u64;
  let absolute=self.base+frame;let marks=self.source.marks.lock().unwrap();let m=mark_at(&marks,absolute).unwrap_or(Mark{index:self.start,at:0,offset:0,duration:0});
  Ok(Snapshot{start:self.start,frame:absolute,rate:self.source.rate,paused:self.paused,ended:self.ended,gain:self.gain.current,peak:self.peak,underruns:self.underruns,track:m.index,position:ticks(absolute.saturating_sub(m.at)+m.offset,self.source.rate),duration:m.duration,bars:self.bars})
 }
 fn collect(&mut self,frames:usize,blocking:bool)->Result<(),String>{
  self.packet.clear();let n=frames*self.source.ch;
  while self.packet.len()<n && !self.eof{
   if self.offset==self.pending.len(){
    let next=if blocking{match self.source.rx.recv_timeout(Duration::from_secs(5)){Ok(p)=>Some(p),Err(_)=>return Err("PCM prebuffer timeout".into())}}else{match self.source.rx.try_recv(){Ok(p)=>Some(p),Err(TryRecvError::Empty)=>None,Err(TryRecvError::Disconnected)=>return Err("PCM producer disconnected".into())}};
    match next{Some(Packet::Data(p))=>{if p.is_empty()||p.len()%self.source.ch!=0||p.len()>BLOCK*self.source.ch{return Err("Invalid producer packet".into());}self.pending=p;self.offset=0;},Some(Packet::End)=>{self.eof=true;break;},Some(Packet::Error(e))=>return Err(e),Some(Packet::Ready(..))=>return Err("Unexpected Ready".into()),None=>break}
   }
   let take=(n-self.packet.len()).min(self.pending.len()-self.offset);self.packet.extend_from_slice(&self.pending[self.offset..self.offset+take]);self.offset+=take;
  }Ok(())
 }
 unsafe fn submit(&mut self)->Result<(),String>{
  if self.packet.is_empty(){return Ok(());}
  let interval=self.live.as_ref().map_or(0,|l|l.visual.load(Ordering::Relaxed));
  if interval!=0{capture_visual_pcm(&mut self.tap,&self.packet,self.source.ch);}
  self.peak=self.gain.apply(self.source.ch,&mut self.packet);
  self.output.as_ref().unwrap().submit(&self.packet)?;
  if interval!=0{if self.last_fft.elapsed()>=Duration::from_millis(interval as u64){self.bars=spectrum_channels(&self.tap,self.source.rate,self.source.ch);self.last_fft=Instant::now();}}else{self.tap.clear();self.bars=[0.;32];}
  self.submitted+=(self.packet.len()/self.source.ch)as u64;Ok(())
 }
 unsafe fn prime(&mut self)->Result<(),String>{self.collect(self.output.as_ref().unwrap().capacity as usize,true)?;if self.packet.is_empty(){return Err("No PCM remaining at requested position".into());}self.submit()}
 unsafe fn restart(&mut self,index:usize,frame:u64,initial:Option<i64>)->Result<(),String>{
  // Stop and reset the same IAudioClient. The GUI source seeks by timestamp
  // when supported. Offline reference mode retains exact mixed-prefix scanning.
  let began=Instant::now();
  self.output.as_mut().unwrap().reset()?;
  let initial=if self.live.is_some(){initial}else{None};
  let new=Source::with_live(self.paths.clone(),index,self.opt,frame,self.live.clone(),initial)?;
  if (new.rate,new.ch)!=(self.source.rate,self.source.ch){
   // An exclusive client holds its endpoint even when stopped. Release it before opening another format.
   if self.live.as_ref().is_some_and(|l|l.exclusive){drop(self.output.take());}let replacement=Output::open_mode(new.rate,new.ch,self.live.as_ref().and_then(|l|l.endpoint.as_deref()),self.live.as_ref().is_some_and(|l|l.exclusive))?;self.freq=replacement.frequency()?;self.output=Some(replacement);self.gain.set(self.gain.target,new.rate);}
  self.source=new;self.tap.clear();self.bars=[0.;32];self.pending.clear();self.offset=0;self.start=index;self.base=self.source.initial_frame;self.submitted=0;self.eof=false;self.ended=false;self.peak=0.;
  self.prime()?;if !self.paused{self.output.as_mut().unwrap().start()?;}
  crate::video::clock_trace(format_args!("NATIVE SEEK READY index={index} frame={frame} total_ms={}",began.elapsed().as_millis()));Ok(())
 }
 unsafe fn tick(&mut self)->Result<(),String>{
  if self.paused||self.ended{return Ok(());}
  let pad=self.output.as_ref().unwrap().padding()?;
  if self.eof&&pad==0{self.output.as_mut().unwrap().stop()?;self.ended=true;return Ok(());}
  let free=(self.output.as_ref().unwrap().capacity-pad)as usize;
  if free>0&&!self.eof{self.collect(free,false)?;if !self.packet.is_empty(){if pad==0||self.output.as_ref().unwrap().padding()?==0{self.underruns+=1;}self.submit()?;}else if !self.eof&&pad==0{self.underruns+=1;return Err("PCM producer underrun".into());}}
  Ok(())
 }
 unsafe fn command(&mut self,cmd:Cmd)->Result<Snapshot,String>{
  match cmd{
   Cmd::Pause=>{self.output.as_mut().unwrap().stop()?;self.paused=true;},
   Cmd::Play=>{if self.ended{self.paused=false;self.restart(self.start,0,None)?;}else if self.paused{self.output.as_mut().unwrap().start()?;self.paused=false;}},
   Cmd::Seek(frame)=>self.restart(self.start,frame,None)?,
   Cmd::Select(index)=>self.restart(index,0,None)?,
   Cmd::SelectSeek(index,time)=>{let frame=(time.max(0)as u128*self.source.rate as u128/10_000_000)as u64;self.restart(index,frame,Some(time))?;},
   Cmd::Volume(v)=>{self.volume=v.min(100);self.update_gain();},
   Cmd::Mute(m)=>{self.muted=m;self.update_gain();},
   Cmd::Status=>{},Cmd::Stop=>{self.output.as_mut().unwrap().stop()?;self.paused=true;}
  }self.snapshot()
 }
 fn update_gain(&mut self){self.gain.set(if self.muted{0.}else{self.volume as f32*if self.live.is_some(){0.01}else{0.0025}},self.source.rate);}
}
struct Transport{tx:mpsc::Sender<Request>,join:Option<thread::JoinHandle<()>>}
impl Transport{
 fn open(paths:Vec<PathBuf>,opt:Options)->Result<Self,String>{
  Self::with_live(paths,opt,None)
 }
 fn with_live(paths:Vec<PathBuf>,opt:Options,live:Option<Live>)->Result<Self,String>{
  let(tx,rx)=mpsc::channel::<Request>();let(ready_tx,ready_rx)=mpsc::channel();
  let join=thread::Builder::new().name("aurora-wasapi-render".into()).spawn(move||unsafe{
   let init=(||->Result<_,String>{let apt=Apartment::new()?;let state=State::with_live(Arc::new(paths),opt,live)?;Ok((apt,state))})();
   let(_apt,mut s)=match init{Ok(v)=>v,Err(e)=>{let _=ready_tx.send(Err(e));return;}};
   if ready_tx.send(Ok(())).is_err(){return;}
   loop{
    let req=if s.paused||s.ended{match rx.recv(){Ok(r)=>Some(r),Err(_)=>break}}else{
     match rx.try_recv(){Ok(r)=>Some(r),Err(TryRecvError::Disconnected)=>break,Err(TryRecvError::Empty)=>None}
    };
    if let Some(r)=req{let stop=matches!(&r.cmd,Cmd::Stop);let result=s.command(r.cmd);let fatal=result.is_err();let _=r.reply.send(result);if stop||fatal{break;}}
    if !s.paused&&!s.ended{
     // Event-driven with a short bounded wait for control messages; not a UI timer.
     let wait=super::super::WaitForSingleObject(s.output.as_ref().unwrap().event.0,10);
     if wait!=0&&wait!=258{let _=s.output.as_mut().unwrap().stop();serve_error(&rx,format!("WASAPI wait failed {wait:#x}"));break;}
     if let Err(e)=s.tick(){let _=s.output.as_mut().unwrap().stop();serve_error(&rx,e);break;}
    }
   }
  }).map_err(|e|e.to_string())?;
  let t=Self{tx,join:Some(join)};ready_rx.recv_timeout(Duration::from_secs(25)).map_err(|_|"Native startup timeout".to_string())??;Ok(t)
 }
 fn call(&self,cmd:Cmd)->Result<Snapshot,String>{let(tx,rx)=mpsc::channel();self.tx.send(Request{cmd,reply:tx}).map_err(|_|"Native transport closed".to_string())?;rx.recv_timeout(Duration::from_secs(25)).map_err(|_|"Native command timeout".to_string())?}
}
fn serve_error(rx:&Receiver<Request>,e:String){if let Ok(r)=rx.recv_timeout(Duration::from_secs(2)){let _=r.reply.send(Err(e));}}
impl Drop for Transport{fn drop(&mut self){let _=self.call(Cmd::Stop);if let Some(j)=self.join.take(){let _=j.join();}}}
fn wait_until(t:&Transport,limit:Duration,condition:impl Fn(Snapshot)->bool)->Result<Snapshot,String>{let deadline=Instant::now()+limit;loop{let s=t.call(Cmd::Status)?;if condition(s){return Ok(s);}if Instant::now()>=deadline{return Err(format!("Native condition timeout: {s:?}"));}thread::sleep(Duration::from_millis(20));}}
fn exercise(paths:Vec<PathBuf>,opt:Options)->Result<String,String>{
 let t=Transport::open(paths,opt)?;
 let a=wait_until(&t,Duration::from_secs(3),|s|s.frame>=s.rate as u64/8)?;
 let p=t.call(Cmd::Pause)?;thread::sleep(Duration::from_millis(200));let frozen=t.call(Cmd::Status)?;
 if !p.paused||!frozen.paused||p.frame!=frozen.frame{return Err(format!("Pause clock not frozen: {p:?} {frozen:?}"));}
 let r=t.call(Cmd::Play)?;if r.paused{return Err("Resume failed".into());}wait_until(&t,Duration::from_secs(3),|s|s.frame>p.frame+p.rate as u64/12)?;
 t.call(Cmd::Pause)?;let seek=a.rate as u64/2;let s=t.call(Cmd::Seek(seek))?;if !s.paused||s.frame!=seek{return Err(format!("Seek while paused: {s:?}"));}
 t.call(Cmd::Volume(40))?;t.call(Cmd::Play)?;let v=wait_until(&t,Duration::from_secs(3),|s|(s.gain-0.1).abs()<1e-6)?;
 if v.peak>0.10001{return Err(format!("Volume ceiling failed: {v:?}"));}
 t.call(Cmd::Mute(true))?;let m=wait_until(&t,Duration::from_secs(3),|s|s.gain==0.&&s.peak==0.)?;
 t.call(Cmd::Mute(false))?;wait_until(&t,Duration::from_secs(3),|s|(s.gain-0.1).abs()<1e-6)?;
 let selected=t.call(Cmd::Select(1))?;if selected.start!=1{return Err("Queue selection failed".into());}
 let end=wait_until(&t,Duration::from_secs(10),|s|s.ended)?;
 if end.underruns!=0||end.frame==0||m.underruns!=0{return Err(format!("Unexpected endpoint underruns: {end:?}"));}
 Ok(format!("REAL NATIVE CONTROL PASS: pause_frame={} seek={} rate={} volume_peak={:.6} mute_peak={:.6} queue_index={} end_frame={} underruns={}",p.frame,seek,a.rate,v.peak,m.peak,end.start,end.frame,end.underruns))
}
#[test]fn native_queue_and_seek_reference(){unsafe{
 let _apt=Apartment::new().unwrap();let f=super::super::fixtures();let paths=Arc::new(vec![f.join("native-a.wav"),f.join("native-b.wav"),f.join("native-a.wav")]);
 let raw=std::fs::read(f.join("native-reference.pcm")).unwrap();let reference:Vec<f32>=raw.chunks_exact(2).map(|x|i16::from_le_bytes([x[0],x[1]])as f32/32768.).collect();
 let mut q=Queue::new(paths.clone(),0,Options::default()).unwrap();let mut got=Vec::new();let mut p=Vec::new();loop{q.fill(997,&mut p).unwrap();if p.is_empty(){break;}got.extend_from_slice(&p);assert!(got.len()<=288000);}
 let mut expected=reference.clone();expected.extend_from_slice(&reference[..96000]);assert_eq!(got,expected);
 let source=Source::open(paths.clone(),0,Options::default(),24017).unwrap();let mut tail=Vec::new();loop{match source.rx.recv_timeout(Duration::from_secs(5)).unwrap(){Packet::Data(p)=>tail.extend(p),Packet::End=>break,_=>panic!("Unexpected source packet")}}assert_eq!(tail,expected[24017*2..]);
 // Three-track overlap: each boundary consumes precisely 4800 frames of the next track.
 let overlap=4800usize;let mut q=Queue::new(paths,0,Options{fade_ms:100,..Options::default()}).unwrap();let mut mixed=Vec::new();loop{q.fill(127,&mut p).unwrap();if p.is_empty(){break;}mixed.extend_from_slice(&p);assert!(mixed.len()<=288000);}
 let a=&reference[..96000];let b=&reference[96000..];let mut want=Vec::new();want.extend_from_slice(&a[..(48000-overlap)*2]);
 for (j,(x,y)) in [(a,b),(b,a)].into_iter().enumerate(){for i in 0..overlap{let(ga,gb)=music_fade::gains(i as f64/(overlap-1)as f64);for c in 0..2{want.push(x[(48000-overlap+i)*2+c]*ga+y[i*2+c]*gb);}}let end=if j==0{48000-overlap}else{48000};want.extend_from_slice(&y[overlap*2..end*2]);}
 assert_eq!(mixed.len(),(144000-2*overlap)*2);assert_eq!(mixed,want);
 println!("NATIVE QUEUE SEEK PASS: three tracks, exact PCM tail, bounded async source");
}}
#[test]fn native_gain_ramp(){let mut g=Gain::new();g.set(0.,48000);let mut p=vec![1.;1920];g.apply(2,&mut p);assert_eq!(g.current,0.);assert_eq!(p[1919],0.);for f in p.chunks_exact(2){assert_eq!(f[0],f[1]);}assert!(p.windows(2).all(|w|w[1]<=w[0]+1e-7));g.set(0.1,48000);p.fill(1.);g.apply(2,&mut p);assert!((g.current-0.1).abs()<1e-6);println!("NATIVE GAIN RAMP PASS");}
#[test]fn native_visual_tap_pre_volume(){
 let pcm:Vec<f32>=(0..2048).flat_map(|i|{let x=0.2*(2.*std::f32::consts::PI*440.*i as f32/44100.).sin();[x,x]}).collect();
 let expected=spectrum_channels(&pcm,44100,2);
 assert!(expected.iter().any(|&x|x>0.7));
 for volume in [0.,0.03,0.1,1.]{
  let mut packet=pcm.clone();let mut tap=Vec::new();
  capture_visual_pcm(&mut tap,&packet,2);assert_eq!(packet,pcm);
  let mut g=Gain{current:volume,target:volume,step:0.,left:0};g.apply(2,&mut packet);
  assert!(packet.iter().zip(&pcm).all(|(&x,&y)|x==y*volume));
  assert_eq!(spectrum_channels(&tap,44100,2),expected);
  capture_visual_pcm(&mut tap,&pcm[2048..],2);assert_eq!(tap.len(),4096);assert_eq!(&tap[..2048],&pcm[2048..]);
 }
 println!("SPECTRUM PRE VOLUME TAP PASS");
}
#[test]fn real_native_playback_control(){let f=super::super::fixtures();let paths=vec![f.join("native-a.wav"),f.join("native-b.wav"),f.join("native-a.wav")];let result=exercise(paths,Options{fade_ms:100,..Options::default()}).unwrap();println!("{result}");}
pub(super) fn run_cli()->i32{
 let args:Vec<_>=std::env::args_os().skip(2).collect();if args.len()!=4{return 2;}
 let paths=args[..3].iter().map(PathBuf::from).collect();let log=Path::new(&args[3]);
 let(code,text)=match exercise(paths,Options{fade_ms:100,..Options::default()}){Ok(s)=>(0,s),Err(e)=>(1,format!("NATIVE CONTROL FAIL: {e}"))};if std::fs::write(log,format!("{text}\n")).is_err(){3}else{code}
}

// GUI bridge: all blocking transport calls stay off the Win32 message loop.
#[derive(Clone,Copy,Debug)]pub(crate) struct GuiSnapshot{pub index:usize,pub position:i64,pub duration:i64,pub paused:bool,pub ended:bool,pub bars:[f32;32],#[cfg(test)]pub underruns:u32}
impl From<Snapshot> for GuiSnapshot{fn from(s:Snapshot)->Self{Self{index:s.track,position:s.position,duration:s.duration,paused:s.paused,ended:s.ended,bars:s.bars,#[cfg(test)]underruns:s.underruns}}}
#[derive(Clone,Copy)]pub(crate) enum GuiCommand{Pause,Play,Seek(usize,i64),Volume(u8,bool)}
pub(crate) struct Gui{tx:Option<mpsc::Sender<GuiCommand>>,join:Option<thread::JoinHandle<()>>,latest:Arc<Mutex<Result<Option<GuiSnapshot>,String>>>,opt:Arc<Mutex<Options>>,visual:Arc<AtomicU32>,stats:Arc<Stats>,exact:bool,exclusive:bool}
impl Gui{
 #[cfg(test)]
 pub fn open(paths:Vec<PathBuf>,opt:Options,volume:u8,muted:bool,resume:i64,paused:bool)->Result<Self,String>{
  Self::open_on(paths,opt,volume,muted,resume,paused,None)
 }
 #[cfg(test)]
 pub fn open_on(paths:Vec<PathBuf>,opt:Options,volume:u8,muted:bool,resume:i64,paused:bool,endpoint:Option<String>)->Result<Self,String>{Self::open_mode(paths,opt,volume,muted,resume,paused,endpoint,false)}
 pub fn open_mode(paths:Vec<PathBuf>,opt:Options,volume:u8,muted:bool,resume:i64,paused:bool,endpoint:Option<String>,exclusive:bool)->Result<Self,String>{
  let(tx,rx)=mpsc::channel();let latest=Arc::new(Mutex::new(Ok(None)));let report=latest.clone();let settings=Arc::new(Mutex::new(opt));let visual=Arc::new(AtomicU32::new(0));
  let stats=Arc::new(Stats::default());let live=Live{opt:settings.clone(),visual:visual.clone(),volume,muted,resume,paused,stats:stats.clone(),endpoint,exclusive};
  let join=thread::Builder::new().name("aurora-player-control".into()).spawn(move||{
   let run=(||->Result<(),String>{let t=Transport::with_live(paths,opt,Some(live))?;
    loop{let snap=t.call(Cmd::Status)?;*report.lock().unwrap()=Ok(Some(snap.into()));
     let wait=if snap.paused||snap.ended{Duration::from_millis(250)}else{Duration::from_millis(80)};
     match rx.recv_timeout(wait){
      Ok(c)=>{let s=match c{GuiCommand::Pause=>t.call(Cmd::Pause)?,GuiCommand::Play=>t.call(Cmd::Play)?,GuiCommand::Seek(i,v)=>t.call(Cmd::SelectSeek(i,v))?,GuiCommand::Volume(v,m)=>{t.call(Cmd::Volume(v))?;t.call(Cmd::Mute(m))?}};*report.lock().unwrap()=Ok(Some(s.into()));},
      Err(mpsc::RecvTimeoutError::Timeout)=>{},Err(mpsc::RecvTimeoutError::Disconnected)=>break,
     }
    }Ok(())})();if let Err(e)=run{*report.lock().unwrap()=Err(e);}
  }).map_err(|e|e.to_string())?;
  Ok(Self{tx:Some(tx),join:Some(join),latest,opt:settings,visual,stats,exact:false,exclusive})
 }
 pub fn open_exact(path:PathBuf,resume:i64,paused:bool,endpoint:Option<String>)->Result<Self,String>{
  let(tx,rx)=mpsc::channel();let latest=Arc::new(Mutex::new(Ok(None)));let report=latest.clone();let visual=Arc::new(AtomicU32::new(0));let v=visual.clone();
  let join=thread::Builder::new().name("aurora-exclusive-player".into()).spawn(move||{if let Err(e)=super::super::exclusive::player(path,endpoint,resume,paused,rx,report.clone(),v){*report.lock().unwrap()=Err(e);}}).map_err(|e|e.to_string())?;
  Ok(Self{tx:Some(tx),join:Some(join),latest,opt:Arc::new(Mutex::new(Options::default())),visual,stats:Arc::new(Stats::default()),exact:true,exclusive:true})
 }
 pub fn exact(&self)->bool{self.exact}
 pub fn exclusive(&self)->bool{self.exclusive}
 pub fn snapshot(&self)->Result<Option<GuiSnapshot>,String>{self.latest.lock().unwrap().clone()}
 pub fn send(&self,c:GuiCommand){if let Some(tx)=&self.tx{let _=tx.send(c);}}
 pub fn settings(&self,opt:Options){*self.opt.lock().unwrap()=opt;}
 pub fn stats(&self)->(u64,u64,u64){(self.stats.frames.load(Ordering::Relaxed),0,self.stats.clipped.load(Ordering::Relaxed))}
 #[cfg(test)]
 pub fn visual(&self,on:bool){self.visual_rate(if on{60}else{0});}
 pub fn visual_rate(&self,ms:u32){self.visual.store(ms,Ordering::Relaxed);}
}
impl Drop for Gui{fn drop(&mut self){self.tx.take();if let Some(j)=self.join.take(){let _=j.join();}}}
#[test]fn native_gui_track_clock(){
 let f=super::super::fixtures();let g=Gui::open(vec![f.join("native-a.wav"),f.join("native-b.wav")],Options{fade_ms:100,..Options::default()},20,false,0,false).unwrap();g.visual(true);
 let end=Instant::now()+Duration::from_secs(10);let mut first=false;let mut second=false;let mut spectrum=false;
 loop{if let Some(s)=g.snapshot().unwrap(){assert!(s.duration>0);if s.index==0&&s.position>0{first=true;}if s.index==1{second=true;assert!(s.position>=1_000_000,"offset missing: {s:?}");}spectrum|=s.bars.iter().any(|x|*x>0.01);if s.ended{break;}}
  assert!(Instant::now()<end,"GUI clock timeout");thread::sleep(Duration::from_millis(25));}
 assert!(first&&second&&spectrum);println!("REAL NATIVE GUI CLOCK PASS");
}
#[test]fn native_gui_boundary_and_live_dsp(){unsafe{
 let _apt=Apartment::new().unwrap();let f=super::super::fixtures();let paths=Arc::new(vec![f.join("native-a.wav"),f.join("native-b.wav")]);let marks=Arc::new(Mutex::new(Vec::new()));let opt=Options{fade_ms:100,..Options::default()};let live=Live{opt:Arc::new(Mutex::new(opt)),visual:Arc::new(AtomicU32::new(0)),volume:100,muted:false,resume:0,paused:false,stats:Arc::new(Stats::default()),endpoint:None,exclusive:false};
 let mut q=Queue::with_live(paths,0,opt,marks.clone(),Some(live.clone())).unwrap();let mut out=Vec::new();q.fill(1024,&mut out).unwrap();let mut changed=opt;changed.eq.preamp=-12;*live.opt.lock().unwrap()=changed;
 let raw=std::fs::read(f.join("native-reference.pcm")).unwrap();let expected:Vec<f32>=raw.chunks_exact(2).map(|x|i16::from_le_bytes([x[0],x[1]])as f32/32768.).collect();let mut frames=1024;let mut tested=0;loop{q.fill(997,&mut out).unwrap();if out.is_empty(){break;}if frames>=4000&&frames+out.len()/2<43000{for(i,x)in out.iter().enumerate(){assert!((*x-expected[frames*2+i]*10f32.powf(-12./20.)).abs()<1e-6);tested+=1;}}frames+=out.len()/2;}assert!(tested>10000);let m=marks.lock().unwrap();assert_eq!(frames,91200);assert_eq!(m.len(),2);assert_eq!(m[1].at,48000);assert_eq!(m[1].offset,4800);assert_eq!(mark_at(&m,47999).unwrap().index,0);assert_eq!(mark_at(&m,48000).unwrap().index,1);println!("NATIVE GUI BOUNDARY PASS");
}}

#[test]fn native_gui_mixed_format_segment(){unsafe{
 let _apt=Apartment::new().unwrap();let f=super::super::fixtures();let paths=Arc::new(vec![f.join("native-a.wav"),f.join("resample-44100.wav"),f.join("resample-96000.wav")]);let marks=Arc::new(Mutex::new(Vec::new()));let opt=Options::default();let live=Live{opt:Arc::new(Mutex::new(opt)),visual:Arc::new(AtomicU32::new(0)),volume:100,muted:false,resume:0,paused:false,stats:Arc::new(Stats::default()),endpoint:None,exclusive:false};
 let mut q=Queue::with_live(paths,0,opt,marks.clone(),Some(live)).unwrap();assert!(q.next.is_some());let mut out=Vec::new();let mut frames=0;loop{q.fill(997,&mut out).unwrap();if out.is_empty(){break;}assert!(out.iter().all(|v|v.is_finite()));frames+=out.len()/q.ch;assert!(frames<=144000);}assert_eq!(frames,144000);let m=marks.lock().unwrap();assert_eq!(m.len(),3);assert_eq!(m[1].at,48000);assert_eq!(m[2].at,96000);println!("NATIVE FORMAT SEGMENT PASS: now continuous mixed-rate queue");drop(m);
 // Mixed-rate crossfade has exactly two 4800-frame overlaps.
 let mut mix=Queue::new(Arc::new(vec![f.join("native-a.wav"),f.join("resample-44100.wav"),f.join("resample-96000.wav")]),0,Options{fade_ms:100,..Options::default()}).unwrap();let mut n=0;loop{mix.fill(997,&mut out).unwrap();if out.is_empty(){break;}n+=out.len()/2;assert!(n<=144000);}assert_eq!(n,134400);
 let live=Live{opt:Arc::new(Mutex::new(opt)),visual:Arc::new(AtomicU32::new(0)),volume:20,muted:false,resume:0,paused:false,stats:Arc::new(Stats::default()),endpoint:None,exclusive:false};let mono=Queue::with_live(Arc::new(vec![f.join("resample-44100.wav"),f.join("native-a.wav")]),0,opt,Arc::new(Mutex::new(Vec::new())),Some(live)).unwrap();assert!(mono.next.is_none(),"Never downmix stereo implicitly");
 println!("NATIVE RESAMPLE QUEUE PASS: 48000 stereo -> 44100 mono -> 96000 stereo, 144000 output frames; mixed fade 134400; stereo preserved");
}}
#[test]fn native_gui_resample_and_seek(){
 let f=super::super::fixtures();let g=Gui::open(vec![f.join("native-a.wav"),f.join("resample-44100-stereo.wav"),f.join("resample-96000.wav")],Options::default(),20,false,0,false).unwrap();
 let deadline=Instant::now()+Duration::from_secs(15);
 loop{if let Some(s)=g.snapshot().unwrap(){if s.index==1&&s.position>1_000_000{break;}}assert!(Instant::now()<deadline);thread::sleep(Duration::from_millis(20));}
 g.send(GuiCommand::Pause);loop{if let Some(s)=g.snapshot().unwrap(){if s.paused{break;}}assert!(Instant::now()<deadline);thread::sleep(Duration::from_millis(20));}
 g.send(GuiCommand::Seek(1,5_000_000));loop{if let Some(s)=g.snapshot().unwrap(){if s.index==1&&s.paused&&(s.position-5_000_000).abs()<=1000{break;}}assert!(Instant::now()<deadline,"Mixed-rate seek timeout");thread::sleep(Duration::from_millis(20));}
 g.send(GuiCommand::Play);loop{if let Some(s)=g.snapshot().unwrap(){if s.index==2&&s.position>0{break;}}assert!(Instant::now()<deadline);thread::sleep(Duration::from_millis(20));}
 println!("REAL NATIVE RESAMPLE PASS: mixed-rate WASAPI playback, pause, seek, resume");
}

// The long-file reference test checks decoded work, not wall-clock scheduling.
#[test]fn native_fast_seek_long_wav(){unsafe{
 let _apt=Apartment::new().unwrap();
 let path=std::env::temp_dir().join(format!("aurora-seek-{}.wav",std::process::id()));
 struct Remove(PathBuf);impl Drop for Remove{fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
 let _cleanup=Remove(path.clone());let rate=48000u32;let frames=rate*60;let bytes=frames*2;
 let sample=|i:u32|->i16{((i.wrapping_mul(1103515245).wrapping_add(12345)>>16)as i16)/4};
 let mut wave=Vec::with_capacity(bytes as usize+44);wave.extend_from_slice(b"RIFF");wave.extend_from_slice(&(36+bytes).to_le_bytes());wave.extend_from_slice(b"WAVEfmt ");wave.extend_from_slice(&16u32.to_le_bytes());wave.extend_from_slice(&1u16.to_le_bytes());wave.extend_from_slice(&1u16.to_le_bytes());wave.extend_from_slice(&rate.to_le_bytes());wave.extend_from_slice(&(rate*2).to_le_bytes());wave.extend_from_slice(&2u16.to_le_bytes());wave.extend_from_slice(&16u16.to_le_bytes());wave.extend_from_slice(b"data");wave.extend_from_slice(&bytes.to_le_bytes());for i in 0..frames{wave.extend_from_slice(&sample(i).to_le_bytes());}std::fs::write(&path,&wave).unwrap();drop(wave);
 let opt=Options::default();let marks=Arc::new(Mutex::new(Vec::new()));let live=Live{opt:Arc::new(Mutex::new(opt)),visual:Arc::new(AtomicU32::new(0)),volume:20,muted:false,resume:0,paused:true,stats:Arc::new(Stats::default()),endpoint:None,exclusive:false};
 let mut q=Queue::with_live(Arc::new(vec![path.clone()]),0,opt,marks,Some(live.clone())).unwrap();
 let wanted=rate as u64*55+137;let begin=Instant::now();let decoded=q.fast_seek(wanted).unwrap();assert!(decoded<=rate as u64*5,"Decoded too much PCM: {decoded}");let mut got=Vec::new();q.fill(2048,&mut got).unwrap();assert_eq!(got.len(),2048);for (i,x) in got.iter().enumerate(){assert_eq!(*x,sample(wanted as u32+i as u32)as f32/32768.,"Wrong PCM at {i}");}drop(q);
 println!("NATIVE FAST SEEK LONG PASS: target_frames={wanted} decoded_bound={decoded} elapsed_ms={}",begin.elapsed().as_millis());
 let t=Transport::with_live(vec![path],opt,Some(live)).unwrap();let start=Instant::now();let s=t.call(Cmd::SelectSeek(0,550_000_000)).unwrap();assert!(s.paused);assert_eq!(s.position,550_000_000);let elapsed=start.elapsed().as_millis();t.call(Cmd::Play).unwrap();wait_until(&t,Duration::from_secs(3),|s|s.position>551_000_000).unwrap();println!("REAL NATIVE FAST SEEK PASS: 55 s target elapsed_ms={elapsed}");
}}
#[test]fn native_fast_seek_compressed_pcm(){unsafe{
 let _apt=Apartment::new().unwrap();let f=super::super::fixtures();let opt=Options::default();
 for file in ["aurora-tone-2.mp3","aurora-tone-3.flac"]{
  let live=Live{opt:Arc::new(Mutex::new(opt)),visual:Arc::new(AtomicU32::new(0)),volume:20,muted:false,resume:0,paused:true,stats:Arc::new(Stats::default()),endpoint:None,exclusive:false};
  let mut q=Queue::with_live(Arc::new(vec![f.join(file)]),0,opt,Arc::new(Mutex::new(Vec::new())),Some(live)).unwrap();let frame=q.rate as u64*4;let begin=Instant::now();let decoded=q.fast_seek(frame).unwrap();let mut out=Vec::new();q.fill(2048,&mut out).unwrap();assert_eq!(out.len(),2048*q.ch);assert!(out.iter().all(|x|x.is_finite()));assert!(out.iter().any(|x|x.abs()>0.03));assert!(decoded<=q.rate as u64*5);println!("NATIVE FAST SEEK COMPRESSED PASS {file}: frame={frame} decoded_bound={decoded} elapsed_ms={}",begin.elapsed().as_millis());
 }
}}

// Explicit device qualification: use quiet test fixtures and limited software gain.
#[test]
#[ignore = "Requires available exclusive endpoint"]
fn real_processed_exclusive_transport(){
 let f=super::super::fixtures();let mut opt=Options{fade_ms:100,rg:true,..Options::default()};opt.eq.preamp=-6;
 let g=Gui::open_mode(vec![f.join("processed-48.mp3"),f.join("processed-48.flac"),f.join("processed-48.m4a")],opt,20,false,0,true,None,true).unwrap();g.visual(true);
 fn until(g:&Gui, f:impl Fn(GuiSnapshot)->bool)->GuiSnapshot{let end=Instant::now()+Duration::from_secs(15);loop{if let Some(s)=g.snapshot().unwrap(){assert_eq!(s.underruns,0,"Processed exclusive underrun: {s:?}");if f(s){return s;}}assert!(Instant::now()<end,"Processed exclusive timeout");thread::sleep(Duration::from_millis(15));}}
 let initial=until(&g,|s|s.paused&&s.duration>0);assert_eq!(initial.position,0);assert!(g.exclusive()&&!g.exact());
 g.send(GuiCommand::Play);until(&g,|s|!s.paused&&s.position>1_000_000);
 g.send(GuiCommand::Pause);until(&g,|s|s.paused);
 let at=initial.duration.saturating_sub(6_000_000);g.send(GuiCommand::Seek(0,at));until(&g,|s|s.paused&&s.index==0&&(s.position-at).abs()<1000);
 g.send(GuiCommand::Volume(10,false));g.send(GuiCommand::Play);
 let second=until(&g,|s|s.index==1&&s.position>1_000_000);assert!(second.duration>0);until(&g,|s|s.index==2&&s.position>1_000_000);assert!(g.stats().0>0);drop(g);
 println!("REAL PROCESSED EXCLUSIVE PASS");
}
