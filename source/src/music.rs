//! Lazy native audio player. The shared MFPlay transport has no video surface.
use crate::{win::*,video::Video,music_eq::{self,Shared},music_eq_ui::{self,Command as EqCommand}};
use std::sync::{Arc,atomic::Ordering};
use crate::music_visual::{self,Mode as VisualMode,Frame as VisualFrame};
use crate::{music_fade,native_audio::{Gui,GuiCommand,Options as NativeOptions,devices}};
use aurora_explorer::{is_audio,music_model::Library};
use std::{path::{Path,PathBuf},fs::{self,File},io::{Read,Seek,SeekFrom},sync::mpsc,thread,ffi::c_void,ptr::null_mut,time::{SystemTime,UNIX_EPOCH,Instant,Duration}};
const BG:u32=0x0e0e0e;const LINE:u32=0x242424;const TXT:u32=0xe6e6e6;const DIM:u32=0x9a9a9a;const CYAN:u32=0x67e8f9;const SEL:u32=0x1c3c44;
pub const WM_MUSIC_DATA:u32=0x8009;pub const MUSIC_TIMER:usize=0xA601;pub const VISUAL_TIMER:usize=0xA602;pub const RADIO_TIMER:usize=0xA603;pub const RADIO_VISUAL_TIMER:usize=0xA604;
#[link(name="user32")]extern "system"{fn SetTimer(h:H,id:usize,ms:u32,cb:usize)->usize;fn KillTimer(h:H,id:usize)->i32;fn IsIconic(h:H)->i32;fn IsWindowVisible(h:H)->i32;fn GetCursorPos(p:*mut Point)->i32;}
#[link(name="comdlg32")]extern "system"{fn GetOpenFileNameW(o:*mut OpenFile)->i32;}
#[repr(C)]struct OpenFile{size:u32,owner:H,instance:H,filter:*const u16,custom:*mut u16,max_custom:u32,index:u32,file:*mut u16,max_file:u32,title_file:*mut u16,max_title:u32,initial:*const u16,title:*const u16,flags:u32,offset:u16,ext:u16,default_ext:*const u16,custom_data:isize,hook:usize,template:*const u16,reserved:*mut c_void,reserved2:u32,flags_ex:u32}
#[cfg(test)]mod abi{use super::*;#[test]fn openfile_size(){assert_eq!(std::mem::size_of::<OpenFile>(),152);}}
pub unsafe fn choose_files(hwnd:H,folder:&Path)->Vec<PathBuf>{let mut b=vec![0u16;65536];let filter:Vec<u16>="Audio files\0*.mp3;*.flac;*.wav;*.m4a;*.aac;*.ogg;*.opus;*.wma;*.aiff;*.alac;*.ape;*.mka;*.ac3\0All files\0*.*\0\0".encode_utf16().collect();let initial=pathw(folder);let title=wide("Add music to Aurora");let mut o:OpenFile=std::mem::zeroed();o.size=std::mem::size_of::<OpenFile>()as u32;o.owner=hwnd;o.filter=filter.as_ptr();o.index=1;o.file=b.as_mut_ptr();o.max_file=b.len()as u32;o.initial=initial.as_ptr();o.title=title.as_ptr();o.flags=0x80000|0x200|0x1000|0x800|0x8|0x4; if GetOpenFileNameW(&mut o)==0{return vec![];}use std::os::windows::ffi::OsStringExt;let parts:Vec<_>=b.split(|&c|c==0).take_while(|x|!x.is_empty()).map(std::ffi::OsString::from_wide).collect();if parts.len()==1{vec![PathBuf::from(&parts[0])]}else if parts.len()>1{let dir=PathBuf::from(&parts[0]);parts.iter().skip(1).map(|n|dir.join(n)).collect()}else{vec![]}}
fn store_path()->Option<PathBuf>{std::env::var_os("LOCALAPPDATA").map(|p|PathBuf::from(p).join("AuroraExplorer").join("music-v1.txt"))}
fn name(p:&Path)->String{p.file_stem().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()}
fn clock(t:i64)->String{let s=t.max(0)/10_000_000;format!("{:02}:{:02}",s/60,s%60)}
#[repr(C)]struct PropertyKey{guid:Guid,pid:u32}
#[repr(C,align(8))]struct Variant{bytes:[u8;24]}
#[link(name="shell32")]extern "system"{fn SHGetPropertyStoreFromParsingName(path:*const u16,bind:*mut c_void,flags:u32,iid:*const Guid,out:*mut *mut c_void)->i32;}
#[link(name="propsys")]extern "system"{fn PSGetPropertyKeyFromName(name:*const u16,key:*mut PropertyKey)->i32;fn PropVariantToStringAlloc(v:*const Variant,out:*mut *mut u16)->i32;}
#[link(name="ole32")]extern "system"{#[link_name="PropVariantClear"] fn clear_music_variant(v:*mut c_void)->i32;fn CoTaskMemFree(p:*mut c_void);}
#[derive(Default)]struct Info{title:String,artist:String,album:String,format:String,bmp:H,wave:bool}
impl Drop for Info{fn drop(&mut self){if self.bmp!=0{unsafe{DeleteObject(self.bmp);}}}}
unsafe fn metadata(path:&Path)->Info{let mut info=Info::default();info.title=name(path);info.format=path.extension().unwrap_or_default().to_string_lossy().to_uppercase();let iid=Guid{a:0x886d8eeb,b:0x8cf2,c:0x4446,d:[0x8d,0x02,0xcd,0xba,0x1d,0xbd,0xcf,0x99]};let mut store=null_mut();if SHGetPropertyStoreFromParsingName(pathw(path).as_ptr(),null_mut(),0,&iid,&mut store)>=0&&!store.is_null(){let vt=*(store as *mut *const usize);let get:unsafe extern "system" fn(*mut c_void,*const PropertyKey,*mut Variant)->i32=std::mem::transmute(*vt.add(5));let release:unsafe extern "system" fn(*mut c_void)->u32=std::mem::transmute(*vt.add(2));let read=|s:&str|->String{let mut key:PropertyKey=std::mem::zeroed();if PSGetPropertyKeyFromName(wide(s).as_ptr(),&mut key)<0{return String::new();}let mut v=Variant{bytes:[0;24]};let mut out=null_mut();let result=if get(store,&key,&mut v)>=0&&PropVariantToStringAlloc(&v,&mut out)>=0&&!out.is_null(){let mut n=0;while n<32768&&*out.add(n)!=0{n+=1;}String::from_utf16_lossy(std::slice::from_raw_parts(out,n))}else{String::new()};if !out.is_null(){CoTaskMemFree(out.cast());}clear_music_variant((&mut v as *mut Variant).cast());result};let t=read("System.Title");if !t.is_empty(){info.title=t;}info.artist=read("System.Music.Artist");if info.artist.is_empty(){info.artist=read("System.Music.AlbumArtist");}info.album=read("System.Music.AlbumTitle");let rate=read("System.Audio.SampleRate");let bits=read("System.Audio.SampleSize");if !rate.is_empty(){info.format.push_str(&format!(" · {rate} Hz"));}if !bits.is_empty(){info.format.push_str(&format!(" · {bits} bit"));}release(store);}info.bmp=thumbnail_sized(path,256);if info.bmp==0{if let Some(dir)=path.parent(){for n in ["cover.jpg","folder.jpg","cover.png","folder.png"]{let p=dir.join(n);if p.is_file(){info.bmp=thumbnail_sized(&p,256);if info.bmp!=0{break;}}}}}info}
// Real spectrum, not animated random bars. Bounded analysis of PCM16 WAV
// samples near the current playback position, off the UI thread.
struct Wave{file:File,start:u64,len:u64,rate:u32,channels:usize}
impl Wave{fn open(path:&Path)->Option<Self>{let mut f=File::open(path).ok()?;let total=f.metadata().ok()?.len();let mut h=[0;12];f.read_exact(&mut h).ok()?;if &h[..4]!=b"RIFF"||&h[8..]!=b"WAVE"{return None;}let mut format=None;let mut data=None;for _ in 0..256{let mut c=[0;8];if f.read_exact(&mut c).is_err(){break;}let n=u32::from_le_bytes(c[4..8].try_into().ok()?)as u64;let at=f.stream_position().ok()?;let end=at.checked_add(n)?;if end>total{return None;}if &c[..4]==b"fmt "&&n>=16{let mut a=[0;16];f.read_exact(&mut a).ok()?;let fmt=u16::from_le_bytes(a[0..2].try_into().ok()?);let ch=u16::from_le_bytes(a[2..4].try_into().ok()?)as usize;let rate=u32::from_le_bytes(a[4..8].try_into().ok()?);let align=u16::from_le_bytes(a[12..14].try_into().ok()?)as usize;let bits=u16::from_le_bytes(a[14..16].try_into().ok()?);if fmt!=1||bits!=16||ch==0||ch>8||align!=2*ch||!(8000..=192000).contains(&rate){return None;}format=Some((rate,ch));}else if &c[..4]==b"data"{data=Some((at,n));}if format.is_some()&&data.is_some(){break;}f.seek(SeekFrom::Start(end.checked_add(n%2)?)).ok()?;}let(rate,channels)=format?;let(start,len)=data?;Some(Self{file:f,start,len,rate,channels})}
fn bars(&mut self,t:i64)->[f32;32]{let out=[0f32;32];let frame=((t.max(0)as u128*self.rate as u128)/10_000_000).min(u64::MAX as u128)as u64;let stride=(2*self.channels)as u64;let off=frame.saturating_mul(stride);if off>=self.len{return out;}let count=((self.len-off)/stride).min(2048)as usize;if count<32{return out;}let mut b=vec![0;count*stride as usize];if self.file.seek(SeekFrom::Start(self.start+off)).is_err()||self.file.read_exact(&mut b).is_err(){return out;}let pcm:Vec<f32>=b.chunks_exact(2).map(|s|i16::from_le_bytes([s[0],s[1]])as f32/32768.).collect();spectrum_channels(&pcm,self.rate,self.channels)}}
// FFT of real mono PCM; playback is independent of this read-only analysis.
// Cache FFT geometry and frequency-bin mapping. Visual analysis only.
const FFT_N:usize=2048;
struct FftPlan{hann:[f32;FFT_N],rev:[usize;FFT_N],twiddle:[(f32,f32);FFT_N/2]}
static FFT_PLAN:std::sync::OnceLock<FftPlan>=std::sync::OnceLock::new();
// Log-spaced bands share the nearest measured bin when a low-frequency
// interval is narrower than the FFT resolution. Never synthesize amplitudes.
thread_local!{static BAND_MAP:std::cell::RefCell<(u32,[(usize,usize);32])>=std::cell::RefCell::new((0,[(0,0);32]));}
fn spectrum_band_ranges(rate:u32)->[(usize,usize);32]{
 let high=(rate as f32*0.45).min(16000.);let ratio=high/50.;let bin_scale=FFT_N as f32/rate as f32;
 std::array::from_fn(|i|{
  let low_bin=50.*ratio.powf(i as f32/32.)*bin_scale;
  let high_bin=50.*ratio.powf((i+1)as f32/32.)*bin_scale;
  let start=(low_bin.ceil()as usize).clamp(1,FFT_N/2-1);
  let end=(high_bin.ceil()as usize).clamp(1,FFT_N/2);
  if end>start{(start,end)}else{
   let k=((low_bin*high_bin).sqrt().round()as usize).clamp(1,FFT_N/2-1);(k,k+1)
  }
 })
}
// Single-sided Hann coherent-gain correction: a bin-centered full-scale
// sine maps to 0 dBFS. Display range only; the audio path never uses this.
fn spectrum_level(power:f32,count:usize)->f32{
 if count<32||!power.is_finite()||power<=0.{return 0.;}
 let scale=4./(count-1)as f32;
 let norm=power*scale*scale;
 if norm<=6.3095734e-8{return 0.;} // -72 dBFS
 ((10.*norm.log10()+72.)/72.).clamp(0.,1.)
}
fn spectrum(pcm:&[f32],rate:u32)->[f32;32]{
 let mut out=[0f32;32];let count=pcm.len().min(FFT_N);if count<32||rate<120{return out;}
 let plan=FFT_PLAN.get_or_init(||FftPlan{
  hann:std::array::from_fn(|i|0.5-0.5*(2.*std::f32::consts::PI*i as f32/(FFT_N-1)as f32).cos()),
  rev:std::array::from_fn(|i:usize|i.reverse_bits()>>(usize::BITS-11)),
  twiddle:std::array::from_fn(|k|{let (si,co)=(-2.*std::f32::consts::PI*k as f32/FFT_N as f32).sin_cos();(co,si)})
 });
 let mut re=[0f32;FFT_N];let mut im=[0f32;FFT_N];
 for i in 0..count{let window=if count==FFT_N{plan.hann[i]}else{0.5-0.5*(2.*std::f32::consts::PI*i as f32/(count-1)as f32).cos()};re[plan.rev[i]]=if pcm[i].is_finite(){pcm[i]*window}else{0.};}
 let mut len=2;while len<=FFT_N{let step=FFT_N/len;for base in (0..FFT_N).step_by(len){for k in 0..len/2{let(wr,wi)=plan.twiddle[k*step];let u=base+k;let v=u+len/2;let tr=wr*re[v]-wi*im[v];let ti=wr*im[v]+wi*re[v];let(ur,ui)=(re[u],im[u]);re[u]=ur+tr;im[u]=ui+ti;re[v]=ur-tr;im[v]=ui-ti;}}len*=2;}
 BAND_MAP.with(|cell|{let mut map=cell.borrow_mut();if map.0!=rate{map.1=spectrum_band_ranges(rate);map.0=rate;}for (b,&(start,end)) in map.1.iter().enumerate(){for k in start..end{out[b]=out[b].max(re[k]*re[k]+im[k]*im[k]);}}});
 // Peak aggregation in power space: one logarithm per band, not per bin.
 for x in &mut out{*x=spectrum_level(*x,count);}
 out
}
pub(crate) fn spectrum_channels(pcm:&[f32],rate:u32,channels:usize)->[f32;32]{
 let mut out=[0f32;32];if channels==0||channels>8{return out;}
 let count=(pcm.len()/channels).min(2048);if count<32{return out;}
 if channels==1{return spectrum(&pcm[..count],rate);}
 let mut mono=[0f32;2048];
 for ch in 0..channels{for i in 0..count{mono[i]=pcm[i*channels+ch];}let bars=spectrum(&mono[..count],rate);for i in 0..32{out[i]=out[i].max(bars[i]);}}
 out
}
enum Data{Info(Info),Bars(Option<[f32;32]>)}
struct Analysis{tx:mpsc::SyncSender<i64>,rx:mpsc::Receiver<Data>}
impl Analysis{fn new(hwnd:H,path:PathBuf,effect:Option<Arc<Shared>>)->Self{
 let(tx,requests)=mpsc::sync_channel(1);let(results,rx)=mpsc::channel();
 thread::spawn(move||unsafe{
  let hr=CoInitializeEx(null_mut(),2);
  let mut wave=if effect.is_none(){Wave::open(&path)}else{None};
  let mut info=if hr>=0{metadata(&path)}else{let mut i=Info::default();i.title=name(&path);i};
  // Open the second decoder only after the first visible spectrum request.
  info.wave=true;
  if results.send(Data::Info(info)).is_ok(){
   PostMessageW(hwnd,WM_MUSIC_DATA,0,0);
   let mut decoder=None;let mut attempted=false;
   while let Ok(t)=requests.recv(){
    let bars=if let Some(shared)=&effect{shared.snapshot().map(|(pcm,rate,channels)|spectrum_channels(&pcm,rate,channels))}else if let Some(w)=wave.as_mut(){Some(w.bars(t))}else{
     if !attempted{attempted=true;if hr>=0{decoder=crate::music_decode::Decoder::open(&path);}}
     decoder.as_mut().and_then(|d|d.bars(t))
    };
    crate::video::clock_trace(format_args!("spectrum position={} available={} peak={:.4}",t,bars.is_some(),bars.as_ref().map(|b|b.iter().copied().fold(0f32,f32::max)).unwrap_or(0.)));if results.send(Data::Bars(bars)).is_err(){break;}
   }
   drop(decoder);
  }
  if hr>=0{CoUninitialize();}
 });Self{tx,rx}
}}
#[derive(Clone,Copy)]pub enum Action{Play,Prev,Next,Shuffle,Repeat,Mute,Add,New,Folder,Library,ShowPlaylist,ShowLibrary,Track(usize),List(usize),Seek(i64),Volume(u8),Back,Search,Eq(EqCommand),Fade(i8),Engine,Devices,Visualizer,Radio,LocalMusic,StationRow(usize)}
#[derive(Clone,Copy)]struct Geo{r:Rect,head:Rect,cover:Rect,meta:Rect,spectrum:Rect,progress:Rect,controls:Rect,vol:Rect,tools:Rect,rows:Rect,footer:Rect,row:i32}
impl Geo{fn new(r:Rect,scale:i32,has_cover:bool)->Self{let u=|n:i32|(n*scale+48)/96;let pad=u(14);let x=r.left+pad;let w=(r.w()-2*pad).max(0);let head=Rect::new(x,r.top+u(10),w,u(34));let y=head.bottom+u(10);let cover_w=if has_cover{u(112).min(w/3).min((r.h()/4).max(0))}else{0};let cover=Rect::new(x,y,cover_w,cover_w);let meta_x=if cover_w>0{cover.right+u(12)}else{x};let meta=Rect::new(meta_x,y,(r.right-pad-meta_x).max(0),u(70));let spectrum=Rect::new(meta.left,meta.bottom+u(8),meta.w().min(u(460)),u(56));let py=cover.bottom.max(spectrum.bottom)+u(12);let progress=Rect::new(x,py,w,u(18));let controls=Rect::new(x,progress.bottom+u(18),w,u(34));let vol=Rect::new((controls.right-u(92)).max(controls.left),controls.top+u(8),u(80).min(w/4),u(20));let tools=Rect::new(x,controls.bottom+u(14),w,u(32));let footer=Rect::new(x,r.bottom-u(28),w,u(24));let rows=Rect::new(x,tools.bottom+u(8),w,(footer.top-tools.bottom-u(8)).max(0));Self{r,head,cover,meta,spectrum,progress,controls,vol,tools,rows,footer,row:u(30).max(1)}}fn visible(self)->usize{(self.rows.h()/self.row).max(1)as usize}}
// Native outline icons. Shared geometry for hit-testing and painting.
const TRANSPORT_ACTIONS:[Action;5]=[Action::Shuffle,Action::Prev,Action::Play,Action::Next,Action::Repeat];
fn transport_cells(g:Geo,scale:i32)->[Rect;5]{
 let u=|n:i32|(n*scale+48)/96;
 let left=g.controls.left+u(4);let right=(g.vol.left-u(4)).min(g.controls.right);
 let step=((right-left).max(0)/5).min(u(44));let gap=u(8).min(step/4);
 std::array::from_fn(|i|Rect::new(left+i as i32*step,g.controls.top,(step-gap).max(0),g.controls.h()))
}
fn transport_hit(g:Geo,scale:i32,p:Point)->Option<usize>{transport_cells(g,scale).iter().position(|r|r.has(p.x,p.y))}
fn transport_color(active:bool,hovered:bool)->u32{if active||hovered{CYAN}else{TXT}}
#[repr(C)]struct MouseTrack{size:u32,flags:u32,hwnd:H,hover_time:u32}
#[link(name="user32")]extern "system"{fn TrackMouseEvent(event:*mut MouseTrack)->i32;}
// Radio is an independent, non-seekable source. Never store stream URLs in
// the local library or pass them to file metadata/ReplayGain/seek code.
#[derive(Clone,Debug,PartialEq,Eq)]
struct Station{title:String,url:String}
impl Station{
 fn parse(line:&str)->Option<Self>{
  let (title,url)=line.split_once('|')?;
  let (title,url)=(title.trim(),url.trim());
  let host=url.strip_prefix("https://")?.split('/').next()?;
  if title.is_empty()||title.chars().count()>80||url.len()>2048||host.is_empty()||host.contains('@')||url.chars().any(|c|c.is_control()||c.is_whitespace())||title.chars().any(char::is_control){return None;}
  let host=host.to_ascii_lowercase();
  if host=="youtu.be"||host=="youtube.com"||host.ends_with(".youtube.com")||host.ends_with(".googlevideo.com"){return None;}
  Some(Self{title:title.into(),url:url.into()})
 }
}
const RADIO_DEFAULTS:&str="I Love Chillhop|https://play.ilovemusic.de/ilm_ilovechillhop/mp3-192/\nChillSynth FM|https://stream.nightride.fm/chillsynth.mp3\nNightride FM|https://stream.nightride.fm/nightride.mp3\nSomaFM Fluid|https://ice5.somafm.com/fluid-128-mp3\nDatawave FM|https://stream.nightride.fm/datawave.mp3\nSpacesynth FM|https://stream.nightride.fm/spacesynth.mp3\nSomaFM Groove Salad|https://ice5.somafm.com/groovesalad-128-mp3\nSomaFM Drone Zone|https://ice5.somafm.com/dronezone-128-mp3\nSomaFM Deep Space One|https://ice5.somafm.com/deepspaceone-128-mp3\nSomaFM Space Station|https://ice5.somafm.com/spacestation-128-mp3\nSomaFM Beat Blender|https://ice5.somafm.com/beatblender-128-mp3\nSomaFM DEF CON|https://ice5.somafm.com/defcon-128-mp3";
fn stations()->Vec<Station>{
 let mut result:Vec<_>=RADIO_DEFAULTS.lines().filter_map(Station::parse).collect();
 if let Some(p)=store_path().map(|p|p.with_file_name("radio-stations-v1.txt")){
  if fs::metadata(&p).is_ok_and(|m|m.len()<=65536){if let Ok(data)=fs::read_to_string(p){for station in data.lines().filter_map(Station::parse){if result.len()>=32{break;}if !result.iter().any(|x|x.url==station.url){result.push(station);}}}}
 }result
}

// Short ICY metadata probe. Independent from MFPlay and never on the UI thread.
// Windows TLS and proxy handling are retained; no certificate bypass.
mod radio_metadata {
 use super::*;
 type Http=*mut c_void;
 #[link(name="winhttp")]
 extern "system" {
  fn WinHttpOpen(agent:*const u16,access:u32,proxy:*const u16,bypass:*const u16,flags:u32)->Http;
  fn WinHttpConnect(session:Http,server:*const u16,port:u16,reserved:u32)->Http;
  fn WinHttpOpenRequest(connect:Http,verb:*const u16,object:*const u16,version:*const u16,referer:*const u16,accept:*const *const u16,flags:u32)->Http;
  fn WinHttpSetTimeouts(handle:Http,resolve:i32,connect:i32,send:i32,receive:i32)->i32;
  fn WinHttpSendRequest(request:Http,headers:*const u16,len:u32,optional:*mut c_void,optional_len:u32,total:u32,context:usize)->i32;
  fn WinHttpReceiveResponse(request:Http,reserved:*mut c_void)->i32;
  fn WinHttpQueryHeaders(request:Http,level:u32,name:*const u16,buffer:*mut c_void,len:*mut u32,index:*mut u32)->i32;
  fn WinHttpReadData(request:Http,buffer:*mut c_void,len:u32,read:*mut u32)->i32;
  fn WinHttpCloseHandle(handle:Http)->i32;
 }
 struct Handle(Http);
 impl Handle {fn new(h:Http)->Option<Self>{if h.is_null(){None}else{Some(Self(h))}}}
 impl Drop for Handle{fn drop(&mut self){unsafe{WinHttpCloseHandle(self.0);}}}
 unsafe fn exact(h:Http,mut buf:&mut [u8],deadline:Instant)->Option<()> {
  while !buf.is_empty(){if Instant::now()>=deadline{return None;}let mut n=0u32;
   if WinHttpReadData(h,buf.as_mut_ptr().cast(),buf.len() as u32,&mut n)==0||n==0||n as usize>buf.len(){return None;}
   buf=&mut buf[n as usize..];
  }Some(())
 }
 pub(super) fn fetch(url:&str)->Option<String>{unsafe{
  let tail=url.strip_prefix("https://")?;let (host,path)=tail.split_once('/')?;
  if !host.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'.'||b==b'-'){return None;}
  let deadline=Instant::now()+Duration::from_secs(10);
  let session=Handle::new(WinHttpOpen(wide("Aurora Radio/0.7.2").as_ptr(),4,std::ptr::null(),std::ptr::null(),0))?;
  if WinHttpSetTimeouts(session.0,3000,3000,3000,3000)==0{return None;}
  let conn=Handle::new(WinHttpConnect(session.0,wide(host).as_ptr(),443,0))?;
  let req=Handle::new(WinHttpOpenRequest(conn.0,wide("GET").as_ptr(),wide(&format!("/{path}")).as_ptr(),std::ptr::null(),std::ptr::null(),std::ptr::null(),0x00800000))?;
  let headers=wide("Icy-MetaData: 1\r\n");
  if WinHttpSendRequest(req.0,headers.as_ptr(),(headers.len()-1) as u32,null_mut(),0,0,0)==0||WinHttpReceiveResponse(req.0,null_mut())==0{return None;}
  let mut value=[0u16;32];let mut len=64u32;
  if WinHttpQueryHeaders(req.0,65535,wide("icy-metaint").as_ptr(),value.as_mut_ptr().cast(),&mut len,null_mut())==0{return None;}
  let interval=String::from_utf16_lossy(&value[..(len as usize/2).min(value.len())]).trim_matches('\0').trim().parse::<usize>().ok()?;
  if !(1..=262144).contains(&interval){return None;}
  let mut scratch=[0u8;8192];
  for _ in 0..2{let mut left=interval;while left>0{let n=left.min(scratch.len());exact(req.0,&mut scratch[..n],deadline)?;left-=n;}
   let mut size=[0u8;1];exact(req.0,&mut size,deadline)?;let n=size[0] as usize*16;if n==0{continue;}
   exact(req.0,&mut scratch[..n],deadline)?;
   let text=String::from_utf8_lossy(&scratch[..n]);
   if let Some((_,rest))=text.split_once("StreamTitle='"){if let Some((title,_))=rest.split_once("';"){
    let title:String=title.trim().chars().filter(|c|!c.is_control()).take(300).collect();if !title.is_empty(){return Some(title);}
   }}
  }None
 }}
}
struct RadioProbe{url:String,epoch:u64,result:mpsc::Receiver<Option<String>>}

struct Radio{station:Station,stations:Vec<Station>,scroll:usize,retry_at:Option<Instant>,last_signal:Instant,failures:u8}
fn radio_delay(failures:u8)->Duration{Duration::from_secs(match failures{0|1=>5,2=>10,3=>20,_=>30})}
fn radio_rect(g:Geo,scale:i32)->Option<Rect>{let u=|n:i32|(n*scale+48)/96;if g.head.w()<u(200){return None;}Some(Rect::new(g.head.left,g.head.top,u(64),g.head.h()))}
fn radio_player_rect(g:Geo,scale:i32,full:bool)->Option<Rect>{
 let rr=radio_rect(g,scale)?;let u=|n:i32|(n*scale+48)/96;
 let stop=if full&&g.head.w()>=u(530){u(325)}else if full&&g.head.w()>=u(350){u(194)}else{u(120)};
 let left=rr.right+u(8);let w=(g.head.right-stop-left).clamp(0,u(if full{128}else{64}));(w>0).then(||Rect::new(left,g.head.top,w,g.head.h()))
}
fn radio_first(g:Geo,n:usize,scroll:usize)->usize{scroll.min(n.saturating_sub(g.visible()))}
fn radio_row_at(g:Geo,n:usize,scroll:usize,p:Point)->Option<usize>{
 if !g.rows.has(p.x,p.y)||g.rows.h()<g.row{return None;}
 let row=((p.y-g.rows.top)/g.row)as usize;let i=radio_first(g,n,scroll)+row;
 (row<g.visible()&&i<n).then_some(i)
}
fn radio_index(all:&[Station],url:&str)->Option<usize>{all.iter().position(|s|s.url==url)}
struct Incoming{video:Video,id:(usize,usize),path:PathBuf,eq:Option<Arc<Shared>>,rg:Option<f64>,reset_shuffle:bool,ready:bool,requested:Option<Instant>,start:Option<i64>,end:i64,opened:Instant}
pub struct Music{hwnd:H,radio_player:bool,shared_only:bool,transport_hover:Option<usize>,pub lib:Library,pub visible:bool,pub query:String,pub cursor:usize,pub scroll:usize,selection:Option<std::collections::BTreeSet<usize>>,selection_anchor:Option<usize>,pub selection_drag:Option<usize>,pub library:bool,engine:Option<Video>,playing_id:Option<(usize,usize)>,ready:bool,want_play:bool,resume:Option<i64>,start_after_seek:bool,analysis:Option<Analysis>,info:Info,bars:[f32;32],visual_mode:VisualMode,visual_frame:VisualFrame,visual_ms:u32,visual_at:Instant,visual_request:Instant,pub status:String,position:i64,duration:i64,timer:bool,dirty:bool,loaded:bool,filtered:Vec<usize>,shuffle_list:Option<usize>,shuffle_seen:Vec<usize>,eq:music_eq::State,pub eq_page:bool,eq_preset:usize,eq_selected:usize,eq_live:Option<Arc<Shared>>,rg_db:Option<f64>,pub eq_drag:Option<usize>,fade_seconds:u8,incoming:Option<Incoming>,fade_failed:bool,timer_ms:u32,prefer_native:bool,prefer_exclusive:bool,native:Option<Gui>,native_plan:Vec<(usize,usize)>,native_index:usize,device_settings:devices::Settings,device_watch:Option<devices::Watch>,device_active:Option<devices::Device>,device_pending:Option<((usize,usize),i64,bool)>,device_retried:bool,smtc:Option<crate::music_smtc::Session>,smtc_attempted:bool,radio:Option<Radio>,radio_probe:Option<RadioProbe>,radio_epoch:u64,radio_meta_at:Instant}
impl Music{
 pub fn new(hwnd:H)->Self{Self{hwnd,radio_player:false,shared_only:false,transport_hover:None,lib:Library::default(),visible:false,query:String::new(),cursor:0,scroll:0,selection:None,selection_anchor:None,selection_drag:None,library:false,engine:None,playing_id:None,ready:false,want_play:false,resume:None,start_after_seek:false,analysis:None,info:Info::default(),bars:[0.;32],visual_mode:VisualMode::default(),visual_frame:VisualFrame::default(),visual_ms:0,visual_at:Instant::now(),visual_request:Instant::now(),status:String::new(),position:0,duration:0,timer:false,dirty:false,loaded:false,filtered:vec![],shuffle_list:None,shuffle_seen:vec![],eq:music_eq::State::default(),eq_page:false,eq_preset:music_eq::PRESETS.len()+3,eq_selected:0,eq_live:None,rg_db:None,eq_drag:None,fade_seconds:0,incoming:None,fade_failed:false,timer_ms:0,prefer_native:false,prefer_exclusive:false,native:None,native_plan:Vec::new(),native_index:0,device_settings:devices::Settings::default(),device_watch:None,device_active:None,device_pending:None,device_retried:false,smtc:None,smtc_attempted:false,radio:None,radio_probe:None,radio_epoch:0,radio_meta_at:Instant::now()}}
 // Separate player instance: reuse the existing radio transport and UI, not the local playlist.
 pub fn new_radio(hwnd:H)->Self{let mut m=Self::new(hwnd);m.radio_player=true;m.lib.volume=25;m}
 pub fn is_radio_player(&self)->bool{self.radio_player}
 pub fn wants_play(&self)->bool{self.want_play}
 pub fn timer_id(&self)->usize{if self.radio_player{RADIO_TIMER}else{MUSIC_TIMER}}
 pub fn visual_timer_id(&self)->usize{if self.radio_player{RADIO_VISUAL_TIMER}else{VISUAL_TIMER}}
 pub fn release_smtc(&mut self){if self.smtc.take().is_some(){self.smtc_attempted=false;}}
 pub fn set_shared_only(&mut self,on:bool){
  self.shared_only=on;
  if on&&self.native.as_ref().is_some_and(|g|g.exclusive()){
   self.fallback_shared("Radio playing on shared audio".into());
  }
 }
 pub fn init(&mut self){if !self.loaded{if self.radio_player{
  if let Some(p)=store_path(){let path=p.with_file_name("radio-audio-v1.txt");if path.is_file(){let saved=Library::load(&path);self.lib.volume=saved.volume;self.lib.muted=saved.muted;}if let Ok(v)=fs::read_to_string(p.with_file_name("visualizer-v1.txt")){self.visual_mode=VisualMode::parse(&v);}}
  self.loaded=true;return;
 }if let Some(p)=store_path(){if let Ok(v)=fs::read_to_string(p.with_file_name("visualizer-v1.txt")){self.visual_mode=VisualMode::parse(&v);}self.device_settings=devices::Settings::load(&p.with_file_name("audio-device-v1.txt"));}let mode=store_path().and_then(|p|fs::read_to_string(p.with_file_name("engine-v1.txt")).ok()).unwrap_or_else(||"native".into());self.prefer_native=mode.trim()!="legacy";self.prefer_exclusive=mode.trim()=="exclusive";self.eq=music_eq::State::load();self.fade_seconds=music_fade::load();if let Some(p)=store_path(){self.lib=Library::load(&p);}self.loaded=true;self.rebuild();if let Some(id)=self.lib.last{if let Some(p)=self.lib.get(id){self.playing_id=Some(id);self.info.title=name(p);self.position=self.lib.position;}}}}
 pub fn add(&mut self,paths:Vec<PathBuf>){self.init();self.cancel_fade();let n=self.lib.add(paths.into_iter().filter(|p|p.is_file()));self.status=format!("Added {n} track(s)");self.dirty|=n>0;self.rebuild();self.save();}
 pub fn add_folder(&mut self,path:&Path){let mut paths=Vec::new();if let Ok(entries)=fs::read_dir(path){for e in entries.flatten().take(50_000){let p=e.path();if p.is_file()&&is_audio(&p){paths.push(p);}}}paths.sort_by_key(|p|p.to_string_lossy().to_lowercase());self.add(paths);}
 pub fn save(&mut self){if !self.loaded{return;}self.capture();if !self.dirty{return;}if let Some(p)=store_path(){let p=if self.radio_player{p.with_file_name("radio-audio-v1.txt")}else{p};match self.lib.save(&p){Ok(())=>self.dirty=false,Err(e)=>self.status=format!("Playlist save failed: {e}")}}}
 pub fn radio_active(&self)->bool{self.radio.is_some()}
 pub fn refresh_radio_stations(&mut self){if let Some(r)=&mut self.radio{let mut all=stations();if radio_index(&all,&r.station.url).is_none(){all.push(r.station.clone());}r.scroll=radio_index(&all,&r.station.url).unwrap_or(0);r.stations=all;}}
 fn radio_menu(&mut self){
  self.init();if self.radio.is_some(){if !self.radio_player{self.leave_radio();}return;}
  let all=stations();let last=store_path().and_then(|p|fs::read_to_string(p.with_file_name("radio-last-v1.txt")).ok());
  let i=last.as_deref().and_then(|url|radio_index(&all,url)).unwrap_or(0);
  if let Some(station)=all.get(i).cloned(){self.eq_page=false;self.selection_drag=None;self.start_radio(station,false);}
 }
 fn radio_select(&mut self,i:usize,keep_scroll:bool){
  let Some(r)=&self.radio else{return;};let Some(station)=r.stations.get(i).cloned()else{return;};
  if r.station.url==station.url{if !self.want_play{self.resume_play();}return;}
  self.start_radio(station,keep_scroll);
 }
 fn start_radio(&mut self,station:Station,keep_scroll:bool){
  self.init();self.save();self.stop_timer();self.smtc.take();self.smtc_attempted=false;
  let mut all=self.radio.as_ref().map(|r|r.stations.clone()).unwrap_or_else(stations);
  if radio_index(&all,&station.url).is_none(){all.push(station.clone());}
  let scroll=self.radio.as_ref().filter(|_|keep_scroll).map(|r|r.scroll).unwrap_or_else(||radio_index(&all,&station.url).unwrap_or(0));
  self.device_pending=None;self.device_active=None;self.device_watch.take();self.cancel_fade();self.native.take();self.engine.take();self.analysis.take();self.eq_live=None;
  self.playing_id=None;self.ready=false;self.want_play=true;self.resume=None;self.start_after_seek=false;self.position=0;self.duration=0;self.bars=[0.;32];self.visual_frame.clear();self.rg_db=None;
  self.info=Info::default();self.info.title=station.title.clone();self.info.artist="Internet radio".into();self.info.format="LIVE · MFPlay Shared".into();
  if let Some(p)=store_path(){if let Some(dir)=p.parent(){let _=fs::create_dir_all(dir);}let _=fs::write(p.with_file_name("radio-last-v1.txt"),&station.url);}
  self.radio=Some(Radio{station,stations:all,scroll,retry_at:None,last_signal:Instant::now(),failures:0});self.radio_connect();
 }
 fn radio_connect(&mut self){
  self.radio_epoch=self.radio_epoch.wrapping_add(1);self.radio_meta_at=Instant::now();
  let Some(r)=self.radio.as_mut()else{return;};let url=r.station.url.clone();r.retry_at=None;r.last_signal=Instant::now();self.info.title=r.station.title.clone();self.info.artist="Internet radio".into();
  self.smtc.take();self.smtc_attempted=false;self.engine.take();self.eq_live=None;self.ready=false;self.info.wave=false;self.bars=[0.;32];self.visual_frame.clear();self.status="Connecting to live radio…".into();
  // Tap the actual decoded PCM using our existing in-process MFT. Flat EQ
  // does not modify the PCM. Do not run a separate file decoder for a URL.
  let effect=Shared::new(if !self.radio_player&&self.eq.enabled{self.eq.settings}else{music_eq::Settings::default()});
  match unsafe{Video::open_radio(self.hwnd,&url,Some(effect.clone()))}{
   Ok(v)=>{unsafe{v.audio(self.lib.volume as f32/100.,self.lib.muted);}self.eq_live=Some(effect);self.engine=Some(v);},
   Err(e)=>self.radio_failed(e),
  }
 }
 fn radio_failed(&mut self,reason:String){
  self.smtc.take();self.smtc_attempted=false;self.engine.take();self.eq_live=None;self.ready=false;self.info.wave=false;self.bars=[0.;32];self.visual_frame.clear();
  if let Some(r)=&mut self.radio{r.failures=r.failures.saturating_add(1);let delay=radio_delay(r.failures);if r.failures>=6{self.want_play=false;r.retry_at=None;self.status=format!("{reason} · Play to retry");}else{r.retry_at=if self.want_play{Some(Instant::now()+delay)}else{None};self.status=format!("{reason} · retry in {}s",delay.as_secs());}}
 }
 fn radio_pause(&mut self){
  self.radio_epoch=self.radio_epoch.wrapping_add(1);
  self.want_play=false;self.stop_timer();self.smtc.take();self.smtc_attempted=false;self.engine.take();self.eq_live=None;self.ready=false;self.info.wave=false;self.bars=[0.;32];self.visual_frame.clear();if let Some(r)=&mut self.radio{r.retry_at=None;}self.status="Radio paused · Play to reconnect live".into();self.save();
 }
 fn leave_radio(&mut self){
  self.radio_pause();self.radio=None;self.info=Info::default();self.position=self.lib.position;self.duration=0;self.playing_id=self.lib.last;
  if let Some(p)=self.playing_id.and_then(|id|self.lib.get(id)){self.info.title=name(p);self.info.format=p.extension().unwrap_or_default().to_string_lossy().to_uppercase();}
  self.status="Local music · Play to resume".into();
 }
 fn radio_metadata_tick(&mut self){
  if let Some(probe)=&self.radio_probe{match probe.result.try_recv(){
   Ok(title)=>{let valid=probe.epoch==self.radio_epoch&&self.radio.as_ref().is_some_and(|r|r.station.url==probe.url);self.radio_probe=None;
    if valid{if let Some(title)=title{if let Some(r)=&self.radio{let (artist,track)=title.split_once(" - ").or_else(||title.split_once(" — ")).map_or(("",title.as_str()),|(a,t)|(a.trim(),t.trim()));
     if !track.is_empty(){self.info.title=track.into();self.info.artist=if artist.is_empty(){r.station.title.clone()}else{artist.into()};self.info.album=r.station.title.clone();}
    }}else if let Some(r)=&self.radio{self.info.title=r.station.title.clone();self.info.artist="Internet radio".into();self.info.album.clear();}}
   },Err(mpsc::TryRecvError::Disconnected)=>{self.radio_probe=None;},Err(mpsc::TryRecvError::Empty)=>return,
  }}
  if Instant::now()<self.radio_meta_at{return;}
  let Some(r)=&self.radio else{return;};let url=r.station.url.clone();let worker_url=url.clone();let (tx,rx)=mpsc::channel();
  self.radio_meta_at=Instant::now()+Duration::from_secs(30);
  if thread::Builder::new().name("radio-metadata".into()).spawn(move||{let _=tx.send(radio_metadata::fetch(&worker_url));}).is_ok(){self.radio_probe=Some(RadioProbe{url,epoch:self.radio_epoch,result:rx});}
 }
 fn radio_tick(&mut self){
  if !self.want_play{return;}
  let playing=self.engine.as_ref().is_some_and(|v|unsafe{v.playing()});
  let Some(r)=&mut self.radio else{return;};let now=Instant::now();
  if playing{r.last_signal=now;r.failures=0;self.radio_metadata_tick();return;}
  if r.retry_at.is_some_and(|t|now>=t){self.radio_connect();}else if self.engine.is_some()&&now.saturating_duration_since(r.last_signal)>=Duration::from_secs(30){self.radio_failed("Radio connection timed out".into());}
 }
 fn native_options(&self)->NativeOptions{NativeOptions{fade_ms:u32::from(self.fade_seconds)*1000,eq:if self.eq.enabled{self.eq.settings}else{music_eq::Settings::default()},rg:self.eq.replaygain}}
 fn plan(&self,id:(usize,usize))->Vec<(usize,usize)>{
  let mut ids=vec![id];let Some(list)=self.lib.lists.get(id.0)else{return ids;};
  if self.lib.repeat==2{ids.push(id);return ids;}
  if self.lib.shuffle{let seen=if self.shuffle_list==Some(id.0){self.shuffle_seen.as_slice()}else{&[]};let seen:std::collections::HashSet<_>=seen.iter().copied().collect();let mut rest:Vec<_>=(0..list.tracks.len()).filter(|&i|i!=id.1&&!seen.contains(&i)).collect();let mut seed=random();for i in (1..rest.len()).rev(){seed^=seed<<13;seed^=seed>>7;seed^=seed<<17;rest.swap(i,(seed%(i as u64+1))as usize);}ids.extend(rest.into_iter().take(4095).map(|i|(id.0,i)));}
  else{ids.extend((id.1+1..list.tracks.len()).take(4095).map(|i|(id.0,i)));}ids
 }
 fn toggle_engine(&mut self){if self.radio.is_some(){self.status="Radio uses MFPlay Shared; local engine unchanged".into();return;}self.init();if self.prefer_native&&!self.prefer_exclusive&&!unsafe{crate::dialog::confirm_exclusive(self.hwnd)}{return;}let active=self.active();let playing=self.want_play;self.capture();let id=self.playing_id;let position=if self.duration>0{self.position.min(self.duration.saturating_sub(500_000))}else{self.position};if !self.prefer_native{self.prefer_native=true;self.prefer_exclusive=false;}else if !self.prefer_exclusive{self.prefer_exclusive=true;}else{self.prefer_native=false;self.prefer_exclusive=false;}
  if let Some(p)=store_path(){if let Some(parent)=p.parent(){let _=fs::create_dir_all(parent);}if let Err(e)=fs::write(p.with_file_name("engine-v1.txt"),if self.prefer_exclusive{"exclusive"}else if self.prefer_native{"native"}else{"legacy"}){self.status=format!("Engine preference: {e}");}}
  if active{if let Some(id)=id{self.start_mode(id,position,playing);}}else{self.status=format!("{} selected",self.engine_label());}
 }
 fn exact_allowed(&self)->bool{!self.shared_only&&self.prefer_exclusive&&self.lib.volume==100&&!self.lib.muted&&!self.eq.enabled&&!self.eq.replaygain&&self.fade_seconds==0}
 fn engine_label(&self)->&'static str{if self.radio.is_some(){return "Radio Shared";}if !self.prefer_native{"MFPlay"}else if let Some(g)=&self.native{if g.exclusive(){if !self.ready{"Exclusive opening"}else if g.exact(){"Exclusive PCM"}else{"Exclusive DSP"}}else if self.prefer_exclusive{"Shared fallback"}else{"WASAPI Shared"}}else if self.prefer_exclusive{"Exclusive preferred"}else{"WASAPI Shared"}}
 fn fallback_shared(&mut self,reason:String){self.capture();if let Some(id)=self.playing_id{let pos=self.position;let play=self.want_play;let preferred=self.prefer_exclusive;self.prefer_exclusive=false;self.start_mode(id,pos,play);self.prefer_exclusive=preferred;if self.native.is_some(){self.status=format!("Shared fallback: {reason}");}crate::video::clock_trace(format_args!("EXCLUSIVE FALLBACK {reason}"));}}
 fn ensure_device_watch(&mut self){if self.device_watch.is_none(){match devices::Watch::new(self.hwnd){Ok(w)=>self.device_watch=Some(w),Err(e)=>crate::video::clock_trace(format_args!("DEVICE WATCH: {e}"))}}}
 fn device_wait(&mut self,id:(usize,usize),pos:i64,play:bool,e:String){self.native.take();self.analysis.take();self.device_active=None;self.ready=false;self.bars=[0.;32];self.visual_frame.clear();self.position=pos;self.lib.position=pos;self.dirty=true;self.device_pending=if self.device_settings.recovery{Some((id,pos,play))}else{None};self.want_play=play&&self.device_pending.is_some();self.status=format!("Audio output unavailable: {e}");self.save();}
 fn device_resume(&mut self,force:bool){
  if !self.prefer_native||(!force&&!self.device_settings.recovery){return;}
  let pending=self.device_pending;
  if self.native.is_none()&&pending.is_none(){return;}
  let target=self.device_settings.resolve();
  if !force&&pending.is_none(){if let (Ok(d),Some(a))=(&target,&self.device_active){if d.id==a.id{return;}}}
  let current=self.native.as_ref().and_then(|g|g.snapshot().ok().flatten()).and_then(|snap|self.native_plan.get(snap.index).copied().map(|id|(id,snap.position,self.want_play)));self.capture();let Some((id,pos,play))=pending.or(current).or_else(||self.playing_id.map(|id|(id,self.position,self.want_play)))else{return;};
  match target{Ok(d)=>{crate::video::clock_trace(format_args!("DEVICE RESUME position={pos} endpoint={} play={play}",d.id));self.start_mode(id,pos,play);self.device_retried=true;},Err(e)=>self.device_wait(id,pos,play,e)}
 }
 pub fn device_changed(&mut self){if self.device_watch.as_ref().is_some_and(|w|w.take_changed()){self.device_resume(false);}}
 fn device_menu(&mut self){if self.radio.is_some(){self.status="Radio uses Windows default audio output".into();return;}self.init();let all=match devices::list(){Ok(a)=>a,Err(e)=>{self.status=e;return;}};let default=devices::Settings::default().resolve().ok();let current=self.device_settings.id.clone();let selected=unsafe{let m=CreatePopupMenu();if m==0{return;}let label=match default{Some(d)=>format!("System Default — {}",d.name.replace('&',"&&")),None=>"System Default (unavailable)".into()};AppendMenuW(m,if current.is_none(){8}else{0},1,wide(&label).as_ptr());for(i,d)in all.iter().enumerate(){let label=d.name.replace('&',"&&");AppendMenuW(m,if current.as_deref()==Some(d.id.as_str()){8}else{0},100+i,wide(&label).as_ptr());}if current.is_some()&&!all.iter().any(|d|Some(&d.id)==current.as_ref()){AppendMenuW(m,0x9,4,wide("Selected endpoint unavailable").as_ptr());}AppendMenuW(m,0x800,0,std::ptr::null());AppendMenuW(m,if self.device_settings.recovery{8}else{0},2,wide("Automatic Device Recovery").as_ptr());AppendMenuW(m,if self.device_settings.fallback{8}else{0},3,wide("Fallback to System Default").as_ptr());let mut p=Point{x:16,y:64};ClientToScreen(self.hwnd,&mut p);let selected=TrackPopupMenu(m,0x100|2,p.x,p.y,0,self.hwnd,std::ptr::null());DestroyMenu(m);selected};
  let old=self.device_settings.clone();match selected{1=>self.device_settings.id=None,2=>self.device_settings.recovery=!self.device_settings.recovery,3=>self.device_settings.fallback=!self.device_settings.fallback,n if n>=100=>{if let Some(d)=all.get((n-100)as usize){self.device_settings.id=Some(d.id.clone());}},_=>return}
  if let Some(p)=store_path(){if let Err(e)=self.device_settings.save(&p.with_file_name("audio-device-v1.txt")){self.status=format!("Device settings save: {e}");}}
  if !self.device_settings.recovery&&old.id==self.device_settings.id&&old.fallback==self.device_settings.fallback{self.device_pending=None;if self.native.is_none(){self.want_play=false;}}
  if !self.prefer_native{self.status="Device preference saved (WASAPI only)".into();return;}
  if old.id!=self.device_settings.id||old.fallback!=self.device_settings.fallback{self.device_resume(true);}else if self.device_settings.recovery{self.device_resume(false);}
 }
 fn restart_native(&mut self){if self.native.is_some(){self.capture();if let Some(id)=self.playing_id{let pos=if self.duration>0{self.position.min(self.duration.saturating_sub(500_000))}else{self.position};self.start_mode(id,pos,self.want_play);}}}
 fn native_seek(&mut self,time:i64){let limit=if self.duration>0{self.duration.saturating_sub(500_000)}else{time.max(0)};if let Some(g)=&self.native{g.send(GuiCommand::Seek(self.native_index,time.clamp(0,limit)));}}
 fn tick_native(&mut self,visual:bool){
  let Some(g)=&self.native else{return;};g.visual_rate(if visual&&self.want_play{self.visual_mode.analysis_ms()}else{0});
  let exclusive=g.exclusive();let snap=match g.snapshot(){Ok(Some(s))=>s,Ok(None)=>{self.collect();return;},Err(e)=>{if self.device_settings.recovery&&devices::invalidated(&e){if !self.device_retried{self.device_resume(true);return;}if let Some(id)=self.playing_id{self.device_wait(id,self.position,self.want_play,e);return;}}if exclusive{self.fallback_shared(e);return;}self.native.take();self.analysis.take();self.device_active=None;self.device_watch.take();self.ready=false;self.want_play=false;self.bars=[0.;32];self.visual_frame.clear();self.status=format!("WASAPI: {e} · Ctrl+U for Legacy");return;}};
  if let Some(&id)=self.native_plan.get(snap.index){if self.native_index!=snap.index||self.playing_id!=Some(id){self.native_index=snap.index;self.visual_frame.clear();self.playing_id=Some(id);self.lib.last=Some(id);if self.lib.shuffle{if self.shuffle_list!=Some(id.0){self.shuffle_list=Some(id.0);self.shuffle_seen.clear();}if !self.shuffle_seen.contains(&id.1){self.shuffle_seen.push(id.1);}}if let Some(p)=self.lib.get(id).map(Path::to_path_buf){self.info=Info::default();self.info.title=name(&p);self.info.format=p.extension().unwrap_or_default().to_string_lossy().to_uppercase();self.rg_db=if self.eq.replaygain{crate::music_rg::read(&p).db()}else{None};self.analysis=Some(Analysis::new(self.hwnd,p,None));}if self.lib.current==id.0{if let Some(n)=self.filtered.iter().position(|&n|n==id.1){self.cursor=n;self.scroll=n;}}self.dirty=true;}}
  if !self.ready{if !self.status.starts_with("Shared fallback:"){self.status.clear();}self.ready=true;self.device_retried=false;}self.position=snap.position;self.duration=snap.duration;self.lib.position=self.position;self.dirty=true;self.collect();self.info.wave=true;self.bars=if visual&&self.visual_mode!=VisualMode::Off&&!snap.paused&&self.want_play{snap.bars}else{[0.;32]};
  if snap.ended{let next=if self.want_play{self.native_plan.get(snap.index+1).copied().or_else(||self.next_track(true,true))}else{None};self.native.take();self.device_active=None;if let Some(id)=next{self.start(id,0);}else{self.ready=false;self.want_play=false;self.analysis.take();self.bars=[0.;32];self.visual_frame.clear();self.position=0;self.lib.position=0;self.status="Playback finished".into();self.device_watch.take();self.save();}}
 }
 fn capture(&mut self)->bool{
  if self.radio.is_some(){return false;}
  if let Some(g)=&self.native{if let Ok(Some(s))=g.snapshot(){if s.index==self.native_index{self.position=s.position;self.duration=s.duration;self.lib.position=s.position;self.dirty=true;return true;}}return false;}

  let Some(v)=&self.engine else{return false;};
  // Duration can be available even before the playback clock starts.
  if let Some(d)=unsafe{v.duration()}{if d>0{self.duration=d;}}
  if let Some(p)=unsafe{v.position()}{
   self.position=p;self.lib.position=p;self.dirty=true;true
  }else{false}
 }
 pub fn is_playing(&self)->bool{if self.native.is_some(){return self.want_play;}self.engine.as_ref().is_some_and(|v|unsafe{v.playing()})}
 pub fn pause(&mut self){if self.radio.is_some(){self.radio_pause();return;}self.want_play=false;if let Some(p)=self.device_pending.as_mut(){p.2=false;return;}if let Some(g)=&self.native{g.send(GuiCommand::Pause);self.bars=[0.;32];self.visual_frame.clear();self.save();return;}if self.is_playing(){if let Some(v)=&self.engine{if !unsafe{v.pause()}{self.status="Pause unavailable".into();}}}self.cancel_fade();self.capture();self.save();}
 // MFPlay video uses the shared audio endpoint. Pausing WASAPI exclusive
 // does not release its client; drop/join the transport before opening video.
 // Preserve the current track and last observed clock so Play can reopen it.
 pub fn suspend_for_video(&mut self){
  if self.radio_player{return;}
  let exclusive=self.native.as_ref().is_some_and(|g|g.exclusive());
  if !exclusive&&self.device_pending.is_none(){self.pause();return;}
  let snapshot=self.native.as_ref().and_then(|g|g.snapshot().ok().flatten());
  let resume=snapshot.and_then(|s|self.native_plan.get(s.index).copied().map(|id|(id,s.position,Some(s.duration))))
   .or_else(||self.device_pending.map(|(id,pos,_)|(id,pos,None)))
   .or_else(||self.playing_id.map(|id|(id,self.position,Some(self.duration))));
  self.want_play=false;self.stop_timer();self.smtc.take();self.smtc_attempted=false;
  self.device_pending=None;self.device_watch.take();self.device_active=None;self.device_retried=false;
  self.cancel_fade();self.native.take();self.engine.take();self.analysis.take();self.eq_live=None;
  self.ready=false;self.resume=None;self.start_after_seek=false;self.bars=[0.;32];self.visual_frame.clear();
  if let Some((id,pos,duration))=resume{
   if self.playing_id!=Some(id){self.info=Info::default();if let Some(p)=self.lib.get(id){self.info.title=name(p);self.info.format=p.extension().unwrap_or_default().to_string_lossy().to_uppercase();}self.duration=0;}
   self.playing_id=Some(id);self.lib.last=Some(id);self.position=pos.max(0);self.lib.position=self.position;
   if let Some(d)=duration{self.duration=d.max(0);}
   if self.lib.current==id.0{if let Some(n)=self.filtered.iter().position(|&i|i==id.1){self.cursor=n;}}
   self.dirty=true;
  }
  self.status="Audio released for video · Play to resume".into();self.save();
  crate::video::clock_trace(format_args!("VIDEO AUDIO HANDOFF RELEASED position={}",self.position));
 }
 pub fn resume_play(&mut self){if self.radio.is_some(){if !self.want_play{self.want_play=true;if let Some(r)=&mut self.radio{r.failures=0;}self.radio_connect();}return;}self.want_play=true;if let Some(p)=self.device_pending.as_mut(){p.2=true;self.device_resume(true);return;}if let Some(g)=&self.native{g.send(GuiCommand::Play);return;}if let Some(v)=&self.engine{if self.ready&&!self.is_playing(){if !unsafe{v.play()}{self.status="Play unavailable".into();self.want_play=false;}}}else{self.toggle();}}
 pub fn stop(&mut self){if self.radio.is_some(){if self.radio_player{self.radio_pause();}else{self.leave_radio();}return;}self.smtc.take();self.smtc_attempted=false;self.device_pending=None;self.device_active=None;self.device_watch.take();self.want_play=false;self.native.take();self.cancel_fade();self.engine.take();self.ready=false;self.analysis.take();self.bars=[0.;32];self.visual_frame.clear();self.position=0;self.lib.position=0;self.dirty=true;self.save();}
 pub fn shutdown(&mut self){self.smtc.take();self.smtc_attempted=false;self.device_pending=None;self.device_active=None;self.device_watch.take();self.cancel_fade();self.stop_timer();self.save();self.want_play=false;self.native.take();self.engine.take();self.ready=false;self.analysis.take();}
 pub fn title(&self)->Option<&str>{if self.radio.is_some(){return Some(&self.info.title);}self.playing_id.map(|_|self.info.title.as_str()).filter(|s|!s.is_empty())}
 pub fn active(&self)->bool{self.radio.is_some()||self.engine.is_some()||self.native.is_some()||self.device_pending.is_some()}
 pub fn owns(&self,token:usize)->bool{self.engine.as_ref().is_some_and(|e|e.token==token)||self.incoming.as_ref().is_some_and(|i|i.video.token==token)}
 // Called after dispatching existing GUI messages. No new polling timer.
 pub fn sync_smtc(&mut self){
  if self.native.is_none()&&self.engine.is_none(){self.smtc.take();self.smtc_attempted=false;return;}
  if !self.ready{return;}
  if self.smtc.is_none()&&!self.smtc_attempted{self.smtc_attempted=true;match crate::music_smtc::Session::new(self.hwnd){Ok(s)=>self.smtc=Some(s),Err(e)=>crate::music_smtc::report(&e)}}
  if let Some(s)=&mut self.smtc{if let Err(e)=s.update(&self.info.title,&self.info.artist,&self.info.album,self.info.bmp,self.want_play,self.position,self.duration){crate::music_smtc::report(&e);self.smtc.take();}}
 }
 pub fn smtc_button(&mut self,generation:usize,button:isize)->bool{
  if !self.active()||!self.smtc.as_ref().is_some_and(|s|s.generation()==generation){return false;}
  match button{0=>self.resume_play(),1=>self.pause(),2=>self.stop(),4=>self.seek(5),5=>self.seek(-5),6=>self.step(true),7=>self.step(false),_=>return false};true
 }
 pub fn smtc_seek(&mut self,generation:usize,pos:i64)->bool{if !self.active()||self.duration<=0||!self.smtc.as_ref().is_some_and(|s|s.generation()==generation){return false;}self.action(Action::Seek(pos.clamp(0,self.duration)));true}
 pub fn start_path(&mut self,p:PathBuf){self.init();if self.playing_id.and_then(|id|self.lib.get(id)).is_some_and(|x|x==p.as_path())&&self.active(){self.toggle();return;}self.add(vec![p.clone()]);let l=self.lib.current;if let Some(n)=self.lib.lists[l].tracks.iter().position(|x|x.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy())){self.start((l,n),0);}}
 fn start(&mut self,id:(usize,usize),resume:i64){self.start_mode(id,resume,true);}
 fn start_mode(&mut self,id:(usize,usize),resume:i64,play:bool){if self.smtc.is_none(){self.smtc_attempted=false;}let Some(p)=self.lib.get(id).map(Path::to_path_buf)else{return;};if self.radio.is_some(){self.leave_radio();}self.device_pending=None;self.device_active=None;self.device_retried=false;self.cancel_fade();self.native.take();self.engine.take();self.analysis.take();self.ready=false;self.want_play=play;self.start_after_seek=false;self.position=resume.max(0);self.duration=0;self.bars=[0.;32];self.visual_frame.clear();self.info=Info::default();self.info.title=name(&p);self.info.format=p.extension().unwrap_or_default().to_string_lossy().to_uppercase();self.playing_id=Some(id);if self.lib.shuffle{if self.shuffle_list!=Some(id.0){self.shuffle_list=Some(id.0);self.shuffle_seen.clear();}if !self.shuffle_seen.contains(&id.1){self.shuffle_seen.push(id.1);}}if self.lib.current==id.0{if let Some(pos)=self.filtered.iter().position(|&n|n==id.1){self.cursor=pos;self.scroll=pos;}}self.lib.last=Some(id);self.lib.position=resume.max(0);self.resume=Some(resume.max(0));self.status="Opening…".into();self.dirty=true;self.rg_db=if self.eq.replaygain{crate::music_rg::read(&p).db()}else{None};if self.prefer_native{self.eq_live=None;self.native_plan=self.plan(id);self.native_index=0;let paths=self.native_plan.iter().filter_map(|&i|self.lib.get(i).map(Path::to_path_buf)).collect();self.ensure_device_watch();let dev=match self.device_settings.resolve(){Ok(d)=>d,Err(e)=>{self.device_wait(id,resume.max(0),play,e);return;}};let use_exact=self.exact_allowed()&&crate::native_audio::exact_file(&p);let result=if use_exact{self.native_plan.truncate(1);Gui::open_exact(p.clone(),resume,!play,Some(dev.id.clone()))}else{Gui::open_mode(paths,self.native_options(),self.lib.volume,self.lib.muted,resume,!play,Some(dev.id.clone()),self.prefer_exclusive&&!self.shared_only)};match result{Ok(g)=>{self.device_active=Some(dev);self.native=Some(g);self.analysis=Some(Analysis::new(self.hwnd,p,None));},Err(e)=>{self.status=format!("WASAPI: {e} · Ctrl+U for Legacy");self.want_play=false;}}self.save();return;}self.device_watch.take();self.eq_live=if self.eq.enabled||self.rg_db.is_some_and(|v|v!=0.){let shared=Shared::new(if self.eq.enabled{self.eq.settings}else{music_eq::Settings::default()});shared.set_rg(self.rg_db.unwrap_or(0.));Some(shared)}else{None};match unsafe{Video::open_audio_effect(self.hwnd,&p,self.eq_live.clone())}{Ok(v)=>{unsafe{v.audio(self.lib.volume as f32/100.,self.lib.muted);}self.engine=Some(v);self.analysis=Some(Analysis::new(self.hwnd,p,self.eq_live.clone()));},Err(e)=>{self.status=e;self.resume=None;}}self.save();}
 pub fn toggle(&mut self){self.init();if self.active(){if self.want_play{self.pause();}else{self.resume_play();}return;}if let Some(id)=self.lib.last{self.start(id,self.lib.position);}else{self.play_selected();}}
 pub fn event(&mut self,token:usize,kind:i64){if self.radio.is_some(){
  if !self.engine.as_ref().is_some_and(|v|v.token==token){return;}
  match kind{6=>{self.ready=true;let ok=self.engine.as_ref().is_some_and(|v|unsafe{v.try_audio(self.lib.volume as f32/100.,self.lib.muted)&&v.play()});if !ok{self.radio_failed("Radio Play failed".into());}else{self.info.wave=true;self.status="Buffering live radio…".into();}},0=>{self.status="Live radio".into();if let Some(r)=&mut self.radio{r.last_signal=Instant::now();}},2|11=>self.radio_failed("Radio stream ended".into()),_=>{}}return;
 }if self.incoming.as_ref().is_some_and(|i|i.video.token==token){match kind{6=>{let ok=if let Some(i)=&mut self.incoming{i.ready=true;unsafe{i.video.try_audio(0.,true)}}else{false};if !ok{self.fail_fade();}},11=>{self.fail_fade();},_=>{}}return;}match kind{6=>{if let Some(v)=&self.engine{self.ready=true;unsafe{v.audio(self.lib.volume as f32/100.,self.lib.muted);let resume=self.resume.take().unwrap_or(0);if resume>0&&v.seek_absolute(resume){self.start_after_seek=true;}else if self.want_play{if !v.play(){self.status="Play failed".into();self.want_play=false;return;}}}self.status.clear();}self.capture();},3=>{self.capture();if self.start_after_seek{self.start_after_seek=false;if self.want_play{if let Some(v)=&self.engine{unsafe{v.play();}}}}},11=>{if self.want_play&&self.incoming.as_ref().is_some_and(|i|i.ready)&&self.promote_fade(){return;}let reserved=self.incoming.as_ref().map(|i|(i.id,i.reset_shuffle));self.cancel_fade();let next=if self.want_play{if let Some((id,reset))=reserved{if reset{self.shuffle_seen.clear();}Some(id)}else{self.next_track(true,true)}}else{None};if let Some(n)=next{self.start(n,0);}else{self.engine.take();self.analysis.take();self.ready=false;self.want_play=false;self.bars=[0.;32];self.visual_frame.clear();self.position=0;self.lib.position=0;self.status="Playback finished".into();self.dirty=true;self.save();}},0|1|2=>{if kind==0&&!self.want_play{if let Some(v)=&self.engine{unsafe{v.pause();}}}self.capture();if kind==1{self.bars=[0.;32];self.visual_frame.clear();self.save();}},_=>{}}}
 pub fn error(&mut self,token:usize,hr:i32,seek:bool){if self.radio.is_some(){if self.engine.as_ref().is_some_and(|v|v.token==token){self.radio_failed(format!("Radio error {hr:#x}"));}return;}if self.incoming.as_ref().is_some_and(|i|i.video.token==token){crate::video::clock_trace(format_args!("crossfade incoming error {hr:#x}"));self.fail_fade();return;}self.cancel_fade();if seek{self.status=format!("Seek failed: {hr:#x}");if self.start_after_seek{self.start_after_seek=false;if self.want_play{if let Some(v)=&self.engine{unsafe{v.play();}}}}}else{self.engine.take();self.analysis.take();self.ready=false;self.want_play=false;self.resume=None;self.bars=[0.;32];self.visual_frame.clear();self.status=format!("Audio playback failed: {hr:#x}");} }
 pub fn collect(&mut self){if let Some(a)=&self.analysis{while let Ok(x)=a.rx.try_recv(){match x{Data::Info(i)=>self.info=i,Data::Bars(b)=>{self.bars=b.unwrap_or([0.;32]);self.info.wave=b.is_some();}}}}}
 pub fn set_timer(&mut self,shown:bool){
  self.set_visual_timer(shown);
  if self.radio.is_some(){if self.want_play{let ms=1000;if !self.timer||self.timer_ms!=ms{unsafe{self.timer=SetTimer(self.hwnd,self.timer_id(),ms,0)!=0;}self.timer_ms=ms;}}else if self.timer{self.stop_timer();}return;}
  if self.native.is_some(){let ms=if self.want_play{160}else{250};if !self.timer||self.timer_ms!=ms{unsafe{self.timer=SetTimer(self.hwnd,self.timer_id(),ms,0)!=0;}self.timer_ms=ms;}return;}
  let active=self.engine.is_some()&&(self.want_play||self.start_after_seek||self.is_playing());
  let visual=shown&&self.renderable();
  let need=active&&(visual||self.fade_seconds>0);
  
  let ms=if self.incoming.is_some(){50}else{160};
  if need&&(!self.timer||self.timer_ms!=ms){unsafe{self.timer=SetTimer(self.hwnd,self.timer_id(),ms,0)!=0;}self.timer_ms=ms;}
  else if !need&&self.timer{self.stop_timer();}
 }
 fn visual_menu(&mut self){
  self.init();let selected=unsafe{let menu=CreatePopupMenu();if menu==0{return;}
   for (id,mode,label) in [(1,VisualMode::Off,"Spectrum: Off"),(2,VisualMode::Light,"Light - 24 bars / 20 FPS"),(3,VisualMode::Classic,"Classic - 32 bars / 30 FPS")]{AppendMenuW(menu,if self.visual_mode==mode{8}else{0},id,wide(label).as_ptr());}
   let mut pt=Point::default();GetCursorPos(&mut pt);let selected=TrackPopupMenu(menu,0x100|2,pt.x,pt.y,0,self.hwnd,std::ptr::null());DestroyMenu(menu);selected};
  let mode=match selected{1=>VisualMode::Off,2=>VisualMode::Light,3=>VisualMode::Classic,_=>return};
  self.visual_mode=mode;self.set_visual_timer(false);self.bars=[0.;32];self.visual_frame.clear();
  if let Some(p)=store_path(){let path=p.with_file_name("visualizer-v1.txt");if let Some(parent)=path.parent(){let _=fs::create_dir_all(parent);}if let Err(e)=fs::write(path,mode.key()){self.status=format!("Visualizer setting: {e}");}}
 }
 pub fn transport_hover(&mut self,area:Option<(Rect,i32,Point)>)->bool{
  let next=area.and_then(|(r,scale,p)|{let u=|n:i32|(n*scale+48)/96;if r.h()<u(180)||r.w()<u(140)||!r.has(p.x,p.y){return None;}transport_hit(Geo::new(r,scale,self.info.bmp!=0),scale,p)});
  if next==self.transport_hover{return false;}
  if next.is_some()&&self.transport_hover.is_none(){unsafe{let mut t=MouseTrack{size:std::mem::size_of::<MouseTrack>()as u32,flags:2,hwnd:self.hwnd,hover_time:0};TrackMouseEvent(&mut t);}}
  self.transport_hover=next;true
 }
 unsafe fn draw_transport(&self,dc:H,g:Geo,scale:i32){
  use crate::transport_icons::{self,Icon};
  let icons=[Icon::Shuffle,Icon::Prev,if self.is_playing()||self.radio.is_some()&&self.want_play{Icon::Pause}else{Icon::Play},Icon::Next,if self.lib.repeat==2{Icon::RepeatOne}else{Icon::Repeat}];
  let active=[self.radio.is_none()&&self.lib.shuffle,false,false,false,self.radio.is_none()&&self.lib.repeat!=0];
  for (i,r) in transport_cells(g,scale).into_iter().enumerate(){
   transport_icons::draw(dc,r,scale,icons[i],transport_color(active[i],self.transport_hover==Some(i))==CYAN);
  }
 }
 pub fn spectrum_rect(&self,r:Rect,scale:i32)->Option<Rect>{let u=|n:i32|(n*scale+48)/96;if r.h()<u(180)||r.w()<u(140){return None;}let q=Geo::new(r,scale,self.info.bmp!=0).spectrum;if q.w()<=0||q.h()<=0||q.bottom>r.bottom{return None;}Some(q)}
 pub fn visual_on(&self)->bool{self.visual_mode!=VisualMode::Off}
 pub fn spectrum_fast_paint(&self)->bool{self.visual_on()&&(self.info.wave||!self.active())}
 pub unsafe fn draw_spectrum(&self,dc:H,r:Rect){music_visual::draw(dc,r,self.visual_mode,&self.visual_frame);}
 fn set_visual_timer(&mut self,shown:bool){
  let on=shown&&self.renderable()&&self.ready&&self.want_play&&(self.native.is_some()||self.engine.is_some())&&self.visual_on();
  let ms=if on{self.visual_mode.frame_ms()}else{0};
  if let Some(g)=&self.native{g.visual_rate(if on{self.visual_mode.analysis_ms()}else{0});}
  if let Some(a)=&self.eq_live{a.tap_enable(on);}
  if ms==self.visual_ms{return;}
  unsafe{if self.visual_ms!=0{KillTimer(self.hwnd,self.visual_timer_id());}self.visual_ms=if ms!=0&&SetTimer(self.hwnd,self.visual_timer_id(),ms,0)!=0{ms}else{0};}
  self.visual_at=Instant::now();self.visual_request=self.visual_at;
  if self.visual_ms==0{self.visual_frame.clear();self.bars=[0.;32];}
 }
 pub fn visual_tick(&mut self,shown:bool)->bool{
  if !shown||!self.renderable()||!self.ready||!self.want_play||!self.visual_on(){self.set_visual_timer(false);return false;}
  if self.visual_ms==0{return false;}
  let now=Instant::now();let dt=now.saturating_duration_since(self.visual_at);self.visual_at=now;
  if self.radio.is_some(){
   if now.saturating_duration_since(self.visual_request)>=Duration::from_millis(self.visual_mode.analysis_ms()as u64){self.visual_request=now;self.bars=self.eq_live.as_ref().and_then(|a|a.snapshot()).map_or([0.;32],|(pcm,rate,ch)|spectrum_channels(&pcm,rate,ch));}
   return self.visual_frame.advance(self.visual_mode,&self.bars,dt);
  }
  if let Some(g)=&self.native{if let Ok(Some(s))=g.snapshot(){self.bars=if s.index==self.native_index&&!s.paused&&!s.ended{s.bars}else{[0.;32]};}}
  else if let Some(v)=&self.engine{if now.saturating_duration_since(self.visual_request)>=Duration::from_millis(self.visual_mode.analysis_ms()as u64){self.visual_request=now;if let (Some(a),Some(t))=(&self.analysis,unsafe{v.position()}){let _=a.tx.try_send(t);}}}
  else{self.set_visual_timer(false);return false;}
  if self.native.is_none(){self.collect();}
  self.visual_frame.advance(self.visual_mode,&self.bars,dt)
 }
 pub fn renderable(&self)->bool{unsafe{
  if IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0{return false;}
  let mut cloak=0u32;let hr=DwmGetWindowAttribute(self.hwnd,14,(&mut cloak as *mut u32).cast(),4);
  hr<0||cloak==0
 }}
 pub fn tick(&mut self,visual:bool){if self.radio.is_some(){self.radio_tick();return;}self.device_changed();if self.native.is_some(){self.tick_native(visual);return;}let clock_ok=self.capture();self.collect();let playing=self.is_playing();if playing&&clock_ok{self.advance_fade();}else if visual{self.bars=[0.;32];self.visual_frame.clear();}}
 pub fn stop_timer(&mut self){self.set_visual_timer(false);unsafe{KillTimer(self.hwnd,self.timer_id());}self.timer=false;self.timer_ms=0;}
 fn adjust_fade(&mut self,delta:i8){if self.radio.is_some(){self.status="Crossfade applies to local tracks only".into();return;}self.cancel_fade();self.fade_seconds=music_fade::adjust(self.fade_seconds,delta);self.status=if self.fade_seconds==0{"Crossfade off".into()}else{format!("Crossfade {} s",self.fade_seconds)};if let Err(e)=music_fade::save(self.fade_seconds){self.status=format!("Crossfade save failed: {e}");}self.restart_native();}
 fn cancel_fade(&mut self){let had=self.incoming.take().is_some();self.fade_failed=false;if had{self.fade_volume();}}
 fn fail_fade(&mut self){self.cancel_fade();self.fade_failed=true;}
 fn fade_volume(&self)->bool{let master=self.lib.volume as f32/100.;let (a,b)=self.incoming.as_ref().and_then(|i|i.start.map(|start|music_fade::gains(music_fade::progress(self.position,start,i.end)))).unwrap_or((1.,0.));unsafe{let a_ok=self.engine.as_ref().map_or(true,|v|v.try_audio(master*a,self.lib.muted));let b_ok=self.incoming.as_ref().map_or(true,|i|i.video.try_audio(master*b,self.lib.muted||b==0.));a_ok&&b_ok}}
 fn reserve_next(&self)->Option<((usize,usize),bool)>{let id=self.playing_id?;if self.lib.repeat==2{return Some((id,false));}if self.lib.shuffle{let n=self.lib.lists.get(id.0)?.tracks.len();let empty=[];let seen=if self.shuffle_list==Some(id.0){self.shuffle_seen.as_slice()}else{&empty};let(next,reset)=aurora_explorer::music_model::shuffle_next(n,id.1,seen,true,self.lib.repeat,random());return next.map(|n|((id.0,n),reset));}self.lib.next(id,true,true,0).map(|n|(n,false))}
 fn advance_fade(&mut self){
  if self.fade_seconds==0||!self.want_play||!self.ready||self.start_after_seek||self.duration<=0||self.fade_failed{return;}
  let remaining=self.duration.saturating_sub(self.position);let desired=(i64::from(self.fade_seconds)*10_000_000).min(self.duration/2);
  if self.incoming.is_none(){if remaining>desired+20_000_000||remaining<2_500_000{return;}let Some((id,reset_shuffle))=self.reserve_next()else{self.fade_failed=true;return;};let Some(path)=self.lib.get(id).map(Path::to_path_buf)else{self.fade_failed=true;return;};
   let rg=if self.eq.replaygain{crate::music_rg::read(&path).db()}else{None};let eq=if self.eq.enabled||rg.is_some_and(|v|v!=0.){let a=Shared::new(if self.eq.enabled{self.eq.settings}else{music_eq::Settings::default()});a.set_rg(rg.unwrap_or(0.));Some(a)}else{None};
   match unsafe{Video::open_audio_effect(self.hwnd,&path,eq.clone())}{Ok(video)=>{unsafe{video.audio(0.,true);}self.incoming=Some(Incoming{video,id,path,eq,rg,reset_shuffle,ready:false,requested:None,start:None,end:0,opened:Instant::now()});crate::video::clock_trace(format_args!("crossfade preload {:?}",id));},Err(e)=>{crate::video::clock_trace(format_args!("crossfade preload failed: {e}"));self.fail_fade();return;}}
  }
  let mut failed=false;let mut finished=false;
  if let Some(i)=&mut self.incoming{if !i.ready{failed=i.opened.elapsed()>Duration::from_secs(10);}else if i.requested.is_none(){let next_duration=unsafe{i.video.duration()};let length=desired.min(next_duration.unwrap_or(desired*2)/2);if remaining<=length&&remaining>1_000_000{unsafe{if i.video.try_audio(0.,true)&&i.video.play(){i.requested=Some(Instant::now());}else{failed=true;}}}}else if i.start.is_none(){let running=unsafe{i.video.playing()&&i.video.position().is_some_and(|p|p>0)};if running{i.start=Some(self.position);i.end=self.duration;}else{failed=i.requested.is_some_and(|t|t.elapsed()>Duration::from_secs(3));}}else{finished=self.position>=i.end;}}
  if failed{self.fail_fade();return;}if finished{let _=self.promote_fade();return;}if self.incoming.as_ref().is_some_and(|i|i.start.is_some())&&!self.fade_volume(){self.fail_fade();}
 }
 fn promote_fade(&mut self)->bool{
  let Some(i)=self.incoming.take()else{return false;};if !i.ready||self.lib.get(i.id)!=Some(i.path.as_path()){self.fade_volume();return false;}
  // A preloaded track may not yet have started when the old track ends.
  if i.requested.is_none()&&!unsafe{i.video.play()}{self.fade_volume();return false;}
  self.engine.take();self.analysis.take();if i.reset_shuffle{self.shuffle_seen.clear();}
  if self.lib.shuffle{if self.shuffle_list!=Some(i.id.0){self.shuffle_list=Some(i.id.0);self.shuffle_seen.clear();}if !self.shuffle_seen.contains(&i.id.1){self.shuffle_seen.push(i.id.1);}}
  self.playing_id=Some(i.id);self.lib.last=Some(i.id);self.ready=true;self.want_play=true;self.resume=None;self.start_after_seek=false;self.position=0;self.duration=0;self.lib.position=0;self.bars=[0.;32];self.visual_frame.clear();self.info=Info::default();self.info.title=name(&i.path);self.info.format=i.path.extension().unwrap_or_default().to_string_lossy().to_uppercase();self.rg_db=i.rg;self.eq_live=i.eq;self.analysis=Some(Analysis::new(self.hwnd,i.path,self.eq_live.clone()));self.engine=Some(i.video);self.fade_failed=false;self.status.clear();self.dirty=true;if self.lib.current==i.id.0{if let Some(p)=self.filtered.iter().position(|&n|n==i.id.1){self.cursor=p;self.scroll=p;}}self.fade_volume();self.capture();self.save();crate::video::clock_trace(format_args!("crossfade promoted {:?} position={}",i.id,self.position));true
 }
 pub fn switch(&mut self,index:usize){self.init();if index<self.lib.lists.len(){self.lib.current=index;self.query.clear();self.cursor=0;self.scroll=0;self.rebuild();self.dirty=true;self.save();}}
 pub fn new_list(&mut self){self.init();self.lib.add_list();self.query.clear();self.cursor=0;self.scroll=0;self.rebuild();self.dirty=true;self.save();}
 fn rebuild(&mut self){self.selection=None;self.selection_anchor=None;self.selection_drag=None;self.filtered=self.lib.matching(&self.query);self.cursor=self.cursor.min(self.filtered.len().saturating_sub(1));self.scroll=self.scroll.min(self.filtered.len().saturating_sub(1));}
 fn row_selected(&self,n:usize)->bool{self.selection.as_ref().map_or(n==self.cursor,|s|s.contains(&n))}
 pub fn select_row(&mut self,n:usize,ctrl:bool,shift:bool){if self.radio.is_some()||self.library||n>=self.filtered.len(){return;}
  if shift{let anchor=self.selection_anchor.unwrap_or(self.cursor).min(self.filtered.len()-1);let mut s=if ctrl{self.selection.clone().unwrap_or_else(||[self.cursor].into_iter().collect())}else{std::collections::BTreeSet::new()};s.extend(anchor.min(n)..=anchor.max(n));self.selection=Some(s);self.selection_anchor=Some(anchor);}
  else if ctrl{let mut s=self.selection.take().unwrap_or_else(||[self.cursor].into_iter().collect());if !s.remove(&n){s.insert(n);}self.selection=Some(s);self.selection_anchor=Some(n);}
  else{self.selection=None;self.selection_anchor=Some(n);}self.cursor=n;
 }
 pub fn select_all_rows(&mut self){if self.radio.is_none()&&!self.library&&!(self.visible&&self.eq_page){self.selection=Some((0..self.filtered.len()).collect());self.selection_anchor=Some(self.cursor);}}
 pub fn selection_move(&mut self,r:Rect,scale:i32,p:Point){let Some(anchor)=self.selection_drag else{return;};if self.library||self.filtered.is_empty(){return;}let g=Geo::new(r,scale,self.info.bmp!=0);if g.rows.h()<=0{return;}let max=self.filtered.len().saturating_sub(g.visible());self.scroll=self.scroll.min(max);if p.y<g.rows.top{self.scroll=self.scroll.saturating_sub(1);}else if p.y>=g.rows.bottom{self.scroll=(self.scroll+1).min(max);}let n=(self.scroll+((p.y.clamp(g.rows.top,g.rows.bottom-1)-g.rows.top)/g.row.max(1))as usize).min(self.filtered.len()-1);self.selection_anchor=Some(anchor);self.select_row(n,false,true);}
 pub fn select_step(&mut self,forward:bool,shift:bool,r:Rect,scale:i32){if self.radio.is_some(){self.scroll(r,scale,if forward{-120}else{120});return;}if self.library||self.filtered.is_empty(){return;}let n=if forward{(self.cursor+1).min(self.filtered.len()-1)}else{self.cursor.saturating_sub(1)};self.select_row(n,false,shift);let rows=Geo::new(r,scale,self.info.bmp!=0).visible().max(1);self.scroll=self.scroll.min(self.filtered.len().saturating_sub(rows));if n<self.scroll{self.scroll=n;}else if n>=self.scroll+rows{self.scroll=n+1-rows;}}

 pub fn selected_index(&self)->Option<usize>{self.filtered.get(self.cursor).copied()}
 pub fn play_selected(&mut self){self.init();if self.radio.is_some(){self.resume_play();return;}if self.library{return;}if let Some(i)=self.selected_index(){self.start((self.lib.current,i),0);}}
 pub fn remove_selected(&mut self){if self.radio.is_some()||self.library{return;}let mut ids:Vec<usize>=match &self.selection{Some(s)=>s.iter().filter_map(|&n|self.filtered.get(n).copied()).collect(),None=>self.selected_index().into_iter().collect()};ids.sort_unstable();ids.dedup();if ids.is_empty(){return;}
  if self.device_pending.take().is_some(){self.want_play=false;}self.cancel_fade();let was_native=self.native.is_some();let was_playing=self.want_play;self.capture();if was_native{self.native.take();}let time=self.position;let list=self.lib.current;
  if let Some((l,n))=self.playing_id{if l==list{if ids.binary_search(&n).is_ok(){self.engine.take();self.analysis.take();self.playing_id=None;self.ready=false;self.want_play=false;self.position=0;self.duration=0;self.info=Info::default();self.bars=[0.;32];self.visual_frame.clear();}else{self.playing_id=Some((l,n-ids.iter().filter(|&&i|i<n).count()));}}}
  for i in ids.into_iter().rev(){self.lib.remove((list,i));}self.shuffle_seen.clear();self.shuffle_list=None;self.rebuild();self.dirty=true;if was_native{if let Some(id)=self.playing_id{self.start_mode(id,time,was_playing);}}self.save();}

 fn next_track(&mut self,forward:bool,automatic:bool)->Option<(usize,usize)>{let id=self.playing_id?;if self.lib.shuffle&&forward&&!(automatic&&self.lib.repeat==2){let n=self.lib.lists.get(id.0)?.tracks.len();if self.shuffle_list!=Some(id.0){self.shuffle_list=Some(id.0);self.shuffle_seen.clear();}if !self.shuffle_seen.contains(&id.1){self.shuffle_seen.push(id.1);}let (next,reset)=aurora_explorer::music_model::shuffle_next(n,id.1,&self.shuffle_seen,automatic,self.lib.repeat,random());if reset{self.shuffle_seen.clear();}return next.map(|i|(id.0,i));}self.lib.next(id,forward,automatic,random())}
 pub fn step(&mut self,forward:bool){if let Some(r)=&self.radio{if let Some(i)=radio_index(&r.stations,&r.station.url){let n=r.stations.len();let next=if forward{(i+1)%n}else{(i+n-1)%n};self.radio_select(next,false);}return;}if let Some(id)=self.next_track(forward,false){self.start(id,0);}else{self.play_selected();}}
 pub fn seek(&mut self,delta:i64){if self.radio.is_some(){return;}if let Some(p)=self.device_pending.as_mut(){let t=p.1.saturating_add(delta.saturating_mul(10_000_000)).max(0);p.1=if self.duration>0{t.min(self.duration.saturating_sub(500_000))}else{t};self.position=p.1;self.lib.position=p.1;self.dirty=true;return;}if self.native.is_some(){self.native_seek(self.position.saturating_add(delta.saturating_mul(10_000_000)));return;}self.cancel_fade();if let Some(v)=&self.engine{if !unsafe{v.seek_relative(delta)}{self.status="Seek unavailable".into();}}}
 pub fn volume(&mut self,value:u8){self.lib.volume=value.min(100);self.lib.muted=false;self.apply_volume();}
 fn apply_volume(&mut self){if self.native.as_ref().is_some_and(|g|g.exact())&&!self.exact_allowed(){self.dirty=true;self.restart_native();return;}if let Some(g)=&self.native{g.send(GuiCommand::Volume(self.lib.volume,self.lib.muted));self.dirty=true;self.save();return;}if !self.fade_volume()&&self.incoming.is_some(){self.fail_fade();}self.dirty=true;self.save();}
 pub fn action(&mut self,a:Action){if self.radio.is_some()&&matches!(a,Action::Seek(_)|Action::Shuffle|Action::Repeat|Action::New|Action::Library|Action::ShowPlaylist|Action::ShowLibrary|Action::List(_)|Action::Track(_)){return;}match a{Action::Radio=>self.radio_menu(),Action::LocalMusic=>{if !self.radio_player&&self.radio.is_some(){self.leave_radio();}},Action::StationRow(i)=>self.radio_select(i,true),Action::Play=>self.toggle(),Action::Prev=>self.step(false),Action::Next=>self.step(true),Action::Shuffle=>{self.cancel_fade();self.lib.shuffle=!self.lib.shuffle;self.shuffle_seen.clear();self.shuffle_list=None;self.dirty=true;self.restart_native();self.save();},Action::Repeat=>{self.cancel_fade();self.lib.repeat=(self.lib.repeat+1)%3;self.dirty=true;self.restart_native();self.save();},Action::Mute=>{self.lib.muted=!self.lib.muted;self.apply_volume();},Action::New=>self.new_list(),Action::Library=>{self.library=!self.library;self.scroll=0;},Action::ShowPlaylist=>{self.library=false;self.scroll=0;},Action::ShowLibrary=>{self.library=true;self.scroll=0;},Action::List(i)=>{self.switch(i);self.library=false;},Action::Track(i)=>{self.cursor=i;},Action::Seek(t)=>{if let Some(p)=self.device_pending.as_mut(){p.1=if self.duration>0{t.clamp(0,self.duration.saturating_sub(500_000))}else{t.max(0)};self.position=p.1;self.lib.position=p.1;self.dirty=true;}else if self.native.is_some(){self.native_seek(t);}else{self.cancel_fade();if let Some(v)=&self.engine{unsafe{v.seek_absolute(t);}}}},Action::Volume(v)=>self.volume(v),Action::Eq(c)=>self.eq_command(c),Action::Fade(delta)=>self.adjust_fade(delta),Action::Engine=>self.toggle_engine(),Action::Devices=>self.device_menu(),Action::Visualizer=>self.visual_menu(),_=>{}}}
 pub fn eq_command(&mut self,c:EqCommand){if self.radio_player{return;}self.init();let old_enabled=self.eq.enabled;let old_rg=self.eq.replaygain;let old_settings=self.eq.settings;let count=music_eq::PRESETS.len()+3;match c{
 EqCommand::Page=>{self.eq_page=!self.eq_page;return;},
 EqCommand::Enable=>self.eq.enabled=!self.eq.enabled,
 EqCommand::ReplayGain=>self.eq.replaygain=!self.eq.replaygain,
 EqCommand::Reset=>{self.eq.settings=music_eq::Settings::default();self.eq_preset=0;},
 EqCommand::Auto=>self.eq.settings.auto=!self.eq.settings.auto,
 EqCommand::Preset(delta)=>{let i=if self.eq_preset>=count{if delta<0{count-1}else{0}}else{(self.eq_preset as i32+delta).rem_euclid(count as i32)as usize};self.eq_preset=i;if i<music_eq::PRESETS.len(){self.eq.settings.bands=music_eq::PRESETS[i].1;self.eq.settings.preamp=0;self.eq.settings.auto=true;}else{self.eq.settings=self.eq.slots[i-music_eq::PRESETS.len()];}},
 EqCommand::Save(i)=>{if i<3{self.eq.slots[i]=self.eq.settings;self.eq_preset=music_eq::PRESETS.len()+i;}},
 EqCommand::Load(i)=>{if i<3{self.eq.settings=self.eq.slots[i];self.eq_preset=music_eq::PRESETS.len()+i;}},
 EqCommand::Gain(i,v)=>{if i<10{self.eq.settings.bands[i]=v.clamp(-12,12);self.eq_selected=i;self.eq_preset=count;}},
 EqCommand::Preamp(v)=>{self.eq.settings.preamp=v.clamp(-24,12);self.eq_selected=10;self.eq_preset=count;},
 EqCommand::Select(d)=>{self.eq_selected=(self.eq_selected as i32+d).rem_euclid(11)as usize;return;},
 EqCommand::Adjust(d)=>{let i=self.eq_selected;if i<10{self.eq.settings.bands[i]=(self.eq.settings.bands[i]+d).clamp(-12,12);}else{self.eq.settings.preamp=(self.eq.settings.preamp+d).clamp(-24,12);}self.eq_preset=count;}
 }if self.eq_drag.is_none(){self.save_eq();}if self.radio.is_some(){if let Some(a)=&self.eq_live{a.set(if self.eq.enabled{self.eq.settings}else{music_eq::Settings::default()});}return;}if self.native.as_ref().is_some_and(|g|g.exact())&&!self.exact_allowed(){self.restart_native();return;}if let Some(g)=&self.native{g.settings(self.native_options());if old_rg!=self.eq.replaygain{self.rg_db=if self.eq.replaygain{self.playing_id.and_then(|id|self.lib.get(id)).and_then(|p|crate::music_rg::read(p).db())}else{None};}return;}if old_enabled!=self.eq.enabled||old_rg!=self.eq.replaygain{if self.engine.is_some(){let was=self.want_play;self.capture();if let Some(id)=self.playing_id{let t=self.position;self.start(id,t);self.want_play=was;}}else if !self.eq.enabled{self.eq_live=None;}}else if old_settings!=self.eq.settings{if let Some(a)=&self.eq_live{a.set(if self.eq.enabled{self.eq.settings}else{music_eq::Settings::default()});}if let Some(a)=self.incoming.as_ref().and_then(|i|i.eq.as_ref()){a.set(if self.eq.enabled{self.eq.settings}else{music_eq::Settings::default()});}}}
 fn save_eq(&mut self){if let Err(e)=self.eq.save(){self.status=format!("EQ save failed: {e}");}}
 pub fn eq_drag_move(&mut self,r:Rect,scale:i32,p:Point){if let Some(i)=self.eq_drag{let g=Geo::new(r,scale,self.info.bmp!=0);if let Some(c)=music_eq_ui::drag_value(Rect::new(g.tools.left,g.tools.top,g.tools.w(),(g.footer.bottom-g.tools.top).max(0)),scale,p.y,i){self.eq_command(c);}}}
 pub fn finish_eq_drag(&mut self){if self.eq_drag.take().is_some(){self.save_eq();}}
 pub fn set_query(&mut self,q:String){if self.query!=q{self.query=q;self.cursor=0;self.scroll=0;self.rebuild();}}
 pub fn scroll(&mut self,r:Rect,scale:i32,delta:i32){if self.eq_page&&self.visible{return;}let g=Geo::new(r,scale,self.info.bmp!=0);if let Some(r)=&mut self.radio{let first=radio_first(g,r.stations.len(),r.scroll);r.scroll=(first as i64-(delta/120*3)as i64).clamp(0,r.stations.len().saturating_sub(g.visible())as i64)as usize;return;}let n=if self.library{self.lib.lists.len()}else{self.filtered.len()};self.scroll=(self.scroll as i64-(delta/120*3)as i64).clamp(0,n.saturating_sub(g.visible())as i64)as usize;}
 pub fn search_rect(r:Rect,scale:i32)->Rect{let g=Geo::new(r,scale,false);Rect::new(g.tools.left,g.tools.top,g.tools.w(),g.tools.h())}
 pub unsafe fn draw(&self,dc:H,r:Rect,scale:i32,full:bool,selected:Option<&Path>){let g=Geo::new(r,scale,self.info.bmp!=0);let u=|n:i32|(n*scale+48)/96;fill(dc,g.r,LINE);fill(dc,Rect::new(r.left+1,r.top+1,r.w()-2,r.h()-2),BG);if r.h()<u(180)||r.w()<u(140){text(dc,"Player · Ctrl+Alt+M",r,CYAN,0x25);return;}
 if let Some(rr)=radio_rect(g,scale){let radio=self.radio.is_some();if radio{fill(dc,rr,SEL);}text(dc,"Radio",rr,if radio{CYAN}else{DIM},0x8025);if let Some(pr)=radio_player_rect(g,scale,full){if !radio{fill(dc,pr,SEL);}text(dc,if full{"Aurora Player"}else{"Player"},pr,if radio{DIM}else{CYAN},0x8025);}}else{text(dc,if full{"Aurora Player"}else{"Player · Ctrl+M"},g.head,CYAN,0x8024);}if full{text(dc,"Esc",g.head,DIM,0x8026);}else{text(dc,"Ctrl+W",g.head,DIM,0x8026);}if !self.radio_player&&full&&g.head.w()>=u(350){let er=Rect::new(g.head.right-u(194),g.head.top,u(62),g.head.h());fill(dc,er,if self.eq_page{SEL}else{LINE});text(dc,"EQ",er,if self.eq.enabled||self.eq_page{CYAN}else{DIM},0x8025);}if !self.radio_player&&full&&g.head.w()>=u(530){let fr=Rect::new(g.head.right-u(325),g.head.top,u(122),g.head.h());fill(dc,fr,if self.fade_seconds>0{SEL}else{LINE});let label=if self.fade_seconds==0{"Fade OFF".into()}else if self.incoming.as_ref().is_some_and(|i|i.start.is_some()){format!("Mix {}s",self.fade_seconds)}else{format!("Fade {}s",self.fade_seconds)};text(dc,&label,fr,if self.fade_seconds>0{CYAN}else{DIM},0x8025);}if self.info.bmp!=0&&g.cover.w()>0&&g.cover.h()>0{fill(dc,g.cover,BG);draw_bitmap(dc,self.info.bmp,g.cover,true);}
 let fallback=selected.map(name).unwrap_or_else(||"No track selected".into());let title=if self.info.title.is_empty(){&fallback}else{&self.info.title};text(dc,title,Rect::new(g.meta.left,g.meta.top,g.meta.w(),u(27)),TXT,0x8024);let artist=if self.info.artist.is_empty(){&self.info.album}else{&self.info.artist};text(dc,artist,Rect::new(g.meta.left,g.meta.top+u(28),g.meta.w(),u(22)),DIM,0x8024);let format=if self.radio.is_some(){if self.eq.enabled{format!("{} · LIVE · EQ",self.radio.as_ref().map(|r|r.station.title.as_str()).unwrap_or("Radio"))}else{format!("{} · LIVE",self.radio.as_ref().map(|r|r.station.title.as_str()).unwrap_or("Radio"))}}else if (self.eq_live.is_some()&&self.engine.is_some())||(self.native.is_some()&&(self.eq.enabled||self.eq.replaygain)){format!("{} · DSP",self.info.format)}else{self.info.format.clone()};text(dc,&format,Rect::new(g.meta.left,g.meta.top+u(51),g.meta.w(),u(20)),DIM,0x8024);
 if let Some(q)=self.spectrum_rect(r,scale){if self.active()&&!self.info.wave{fill(dc,q,BG);}else{self.draw_spectrum(dc,q);}}
 let bar=Rect::new(g.progress.left,g.progress.top+u(6),g.progress.w(),u(3));fill(dc,bar,LINE);let frac=if self.duration>0{(self.position as f64/self.duration as f64).clamp(0.,1.)}else{0.};fill(dc,Rect::new(bar.left,bar.top,(bar.w()as f64*frac)as i32,bar.h()),CYAN);let time=Rect::new(bar.left,g.progress.bottom,bar.w(),u(20));if self.radio.is_some(){text(dc,"LIVE · non-seekable",time,CYAN,0x8024);}else{text(dc,&clock(self.position),time,DIM,0x8024);text(dc,&clock(self.duration),time,DIM,0x8026);}
 self.draw_transport(dc,g,scale);
 fill(dc,Rect::new(g.vol.left,g.vol.top+u(14),g.vol.w(),u(3)),LINE);fill(dc,Rect::new(g.vol.left,g.vol.top+u(14),g.vol.w()*self.lib.volume as i32/100,u(3)),if self.lib.muted{DIM}else{CYAN});text(dc,&if self.lib.muted{"Mute".into()}else if self.radio_player{format!("Radio {}%",self.lib.volume)}else{format!("{}%",self.lib.volume)},Rect::new(g.vol.left,g.vol.top-u(7),g.vol.w(),u(20)),DIM,0x26);
 if full&&self.eq_page{let (frames,changed,clipped)=if let Some(g)=&self.native{g.stats()}else if self.engine.is_some(){self.eq_live.as_ref().map(|a|(a.frames.load(Ordering::Relaxed),a.changed.load(Ordering::Relaxed),a.clipped.load(Ordering::Relaxed))).unwrap_or((0,0,0))}else{(0,0,0)};music_eq_ui::draw(dc,Rect::new(g.tools.left,g.tools.top,g.tools.w(),(g.footer.bottom-g.tools.top).max(0)),scale,&self.eq,self.eq_preset,self.eq_selected,frames,changed,clipped,if self.active(){self.rg_db}else{None});if !self.status.is_empty(){fill(dc,g.footer,BG);text(dc,&self.status,g.footer,DIM,0x8024);}return;}
 if let Some(radio)=&self.radio{
  fill(dc,Rect::new(g.tools.left,g.tools.top,g.tools.w(),1),LINE);
  let mid=g.tools.left+g.tools.w()/2;
  text(dc,"Stations",Rect::new(g.tools.left,g.tools.top,mid-g.tools.left,g.tools.h()),CYAN,0x8024);text(dc,"Local music",Rect::new(mid,g.tools.top,g.tools.right-mid,g.tools.h()),DIM,0x8026);
  let n=radio.stations.len();let start=radio_first(g,n,radio.scroll);
  if g.rows.h()>=g.row{for j in start..(start+g.visible()).min(n){
   let rr=Rect::new(g.rows.left,g.rows.top+(j-start)as i32*g.row,g.rows.w(),g.row-1);
   let station=&radio.stations[j];let active=station.url==radio.station.url;
   if active{fill(dc,rr,SEL);}else if j%2==1{fill(dc,rr,0x121212);}
   text(dc,&station.title,Rect::new(rr.left+u(4),rr.top,(rr.w()-u(55)).max(0),rr.h()),if active{CYAN}else{TXT},0x8024);
   if active{text(dc,if self.want_play&&self.ready{"LIVE"}else if self.want_play{"Wait"}else{"Paused"},Rect::new(rr.right-u(52),rr.top,u(48),rr.h()),CYAN,0x8026);}
  }}
  text(dc,&self.status,g.footer,DIM,0x8024);return;
 }
 fill(dc,Rect::new(g.tools.left,g.tools.top,g.tools.w(),1),LINE);let half=g.tools.w()/2;let tab=(half/2).min(u(96));text(dc,"Playlist",Rect::new(g.tools.left,g.tools.top+1,tab,g.tools.h()-1),if !self.library{CYAN}else{DIM},0x8024);text(dc,"Library",Rect::new(g.tools.left+tab,g.tools.top+1,tab,g.tools.h()-1),if self.library{CYAN}else{DIM},0x8024);text(dc,"Find    +    Folder",Rect::new(g.tools.left+half,g.tools.top+1,g.tools.w()-half,g.tools.h()-1),DIM,0x8026);
 let indices=&self.filtered;let n=if self.library{self.lib.lists.len()}else{indices.len()};let start=self.scroll.min(n.saturating_sub(g.visible()));for j in start..(start+g.visible()).min(n){let rr=Rect::new(g.rows.left,g.rows.top+(j-start)as i32*g.row,g.rows.w(),g.row-1);let active=!self.library&&self.playing_id==Some((self.lib.current,indices[j]));if active||(!self.library&&self.row_selected(j))||self.library&&j==self.lib.current{fill(dc,rr,SEL);}else if j%2==1{fill(dc,rr,0x121212);}let label=if self.library{format!("{}  {} ({})",j+1,self.lib.lists[j].name,self.lib.lists[j].tracks.len())}else{let p=&self.lib.lists[self.lib.current].tracks[indices[j]];format!("{} {:02}  {}",if active{"♪"}else{" "},j+1,if active&&!self.info.title.is_empty(){self.info.title.clone()}else{name(p)})};text(dc,&label,Rect::new(rr.left+u(4),rr.top,rr.w()-u(52),rr.h()),if active{CYAN}else{TXT},0x8024);if active{text(dc,&clock(self.duration),Rect::new(rr.right-u(49),rr.top,u(45),rr.h()),DIM,0x8026);}}
 let footer=if !self.status.is_empty(){self.status.clone()}else if let Some(p)=selected.filter(|p|self.playing_id.and_then(|id|self.lib.get(id))!=Some(*p)){format!("Play selected: {}",name(p))}else{format!("{} · {} tracks · {}",self.lib.lists[self.lib.current].name,indices.len(),if self.query.is_empty(){format!("{} · Ctrl+U",self.engine_label())}else{format!("Filter: {}",self.query)})};if full&&g.footer.w()>=u(360){let er=Rect::new(g.footer.right-u(148),g.footer.top,u(148),g.footer.h());let device_w=if g.footer.w()>=u(500){u(124)}else{0};let fr=Rect::new(g.footer.left,g.footer.top,g.footer.w()-u(154)-device_w,g.footer.h());text(dc,&footer,fr,DIM,0x8024);if device_w>0{let dr=Rect::new(er.left-device_w,g.footer.top,device_w-u(4),g.footer.h());fill(dc,dr,LINE);let label=if let Some(d)=&self.device_active{if self.device_settings.id.as_ref().is_some_and(|id|id!=&d.id){"Device: fallback"}else{"Device"}}else{"Device"};text(dc,label,dr,CYAN,0x8025);}fill(dc,er,LINE);text(dc,self.engine_label(),er,CYAN,0x8025);}else{text(dc,&footer,g.footer,DIM,0x8024);}
 }
 pub fn hit(&self,r:Rect,scale:i32,p:Point,full:bool)->Option<Action>{let g=Geo::new(r,scale,self.info.bmp!=0);if radio_rect(g,scale).is_some_and(|rr|rr.has(p.x,p.y)){return Some(Action::Radio);}if self.radio.is_some()&&radio_player_rect(g,scale,full).is_some_and(|rr|rr.has(p.x,p.y)){return Some(Action::LocalMusic);}let u=|n:i32|(n*scale+48)/96;if self.spectrum_rect(r,scale).is_some_and(|q|q.has(p.x,p.y)){return Some(Action::Visualizer);}if self.radio.is_none()&&full&&!self.eq_page&&g.footer.w()>=u(360)&&Rect::new(g.footer.right-u(148),g.footer.top,u(148),g.footer.h()).has(p.x,p.y){return Some(Action::Engine);}if self.radio.is_none()&&full&&!self.eq_page&&g.footer.w()>=u(500)&&Rect::new(g.footer.right-u(148)-u(124),g.footer.top,u(120),g.footer.h()).has(p.x,p.y){return Some(Action::Devices);}if !self.radio_player&&full&&g.head.w()>=u(530)&&Rect::new(g.head.right-u(325),g.head.top,u(122),g.head.h()).has(p.x,p.y){return Some(Action::Fade(1));}if !self.radio_player&&full&&g.head.w()>=u(350)&&Rect::new(g.head.right-u(194),g.head.top,u(62),g.head.h()).has(p.x,p.y){return Some(Action::Eq(EqCommand::Page));}if g.head.has(p.x,p.y)&&p.x>g.head.right-u(120){return if full{Some(Action::Back)}else if self.radio.is_some(){None}else{Some(Action::Search)};}if g.progress.has(p.x,p.y)&&self.duration>0{return Some(Action::Seek((self.duration as f64*((p.x-g.progress.left)as f64/g.progress.w().max(1)as f64)).round()as i64));}if g.vol.has(p.x,p.y){return Some(Action::Volume(((p.x-g.vol.left)*100/g.vol.w().max(1)).clamp(0,100)as u8));}if g.controls.has(p.x,p.y){return transport_hit(g,scale,p).map(|i|TRANSPORT_ACTIONS[i]);}if full&&self.eq_page{return music_eq_ui::hit(Rect::new(g.tools.left,g.tools.top,g.tools.w(),(g.footer.bottom-g.tools.top).max(0)),scale,p).map(Action::Eq);}if let Some(radio)=&self.radio{if g.tools.has(p.x,p.y)&&p.x>=g.tools.left+g.tools.w()/2{return Some(Action::LocalMusic);}return radio_row_at(g,radio.stations.len(),radio.scroll,p).map(Action::StationRow);}if g.tools.has(p.x,p.y){let right=g.tools.right-p.x;let tab=(g.tools.w()/4).min(u(96));return Some(if p.x<g.tools.left+tab{Action::ShowPlaylist}else if p.x<g.tools.left+2*tab{Action::ShowLibrary}else if right<u(55){Action::Folder}else if right<u(90){Action::Add}else if right<u(135){Action::Search}else{Action::Library});}if g.rows.has(p.x,p.y){let n=if self.library{self.lib.lists.len()}else{self.filtered.len()};let start=self.scroll.min(n.saturating_sub(g.visible()));let i=start+((p.y-g.rows.top)/g.row)as usize;if i<n{return Some(if self.library{Action::List(i)}else{Action::Track(i)});}}None}
}
impl Drop for Music{fn drop(&mut self){self.shutdown();}}
fn random()->u64{SystemTime::now().duration_since(UNIX_EPOCH).map(|x|x.as_nanos()as u64).unwrap_or(0)}

#[cfg(test)]mod player_layout_tests{use super::*;
 #[test]fn transport_outline_geometry_and_colors(){
  for dpi in [96,120,144,192,240]{for width in [140,220,320,360,480,960,1920]{
   let g=Geo::new(Rect::new(0,0,width,1000),dpi,false);let cells=transport_cells(g,dpi);
   for (i,r) in cells.iter().enumerate(){if r.w()==0{continue;}
    assert!(r.right<=g.vol.left);assert!(r.left>=g.controls.left);
    let p=Point{x:r.left+r.w()/2,y:r.top+r.h()/2};assert_eq!(transport_hit(g,dpi,p),Some(i));
    if i>0{assert!(cells[i-1].right<=r.left);}
   }
  }}
  assert_eq!(transport_color(false,false),TXT);assert_eq!(transport_color(false,true),CYAN);assert_eq!(transport_color(true,false),CYAN);
  assert_eq!(std::mem::size_of::<MouseTrack>(),24);println!("PLAYER TRANSPORT OUTLINE PASS");
 }
 #[test]fn optional_cover_layout(){
  for scale in [96,120,144,192,240]{for (w,h) in [(160,200),(480,360),(960,690),(1920,1080)]{
   let r=Rect::new(0,0,w,h);let without=Geo::new(r,scale,false);let with=Geo::new(r,scale,true);
   assert_eq!(without.cover.w(),0);assert_eq!(without.cover.h(),0);assert_eq!(without.meta.left,without.head.left);assert_eq!(without.spectrum.left,without.meta.left);
   assert!(with.cover.w()>0);assert!(with.meta.left>with.cover.right);assert!(without.meta.w()>=with.meta.w());
   assert_eq!(without.tools.top,with.tools.top);assert_eq!(without.rows.top,with.rows.top);assert_eq!(without.progress.top,with.progress.top);
   assert!(without.spectrum.right<=without.meta.right);assert!(with.spectrum.right<=with.meta.right);
  }}
  println!("PLAYER OPTIONAL COVER LAYOUT PASS");
 }
}
#[cfg(test)]mod wave_tests{use super::*;#[test]fn genuine_pcm_spectrum(){let path=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("aurora-tone.wav");let mut w=Wave::open(&path).expect("PCM test fixture");let bars=w.bars(10_000_000);assert!(bars.iter().all(|v|v.is_finite()&&*v>=0.&&*v<=1.));assert!(bars.iter().any(|v|*v>0.03));assert_eq!(w.bars(i64::MAX),[0.;32]);}
#[test]fn opposite_phase_stereo_preserved(){let mut pcm=Vec::new();for n in 0..2048{let v=(2.*std::f32::consts::PI*440.*n as f32/44100.).sin()*0.5;pcm.extend([v,-v]);}let b=spectrum_channels(&pcm,44100,2);assert!(b.iter().any(|v|*v>0.2));assert_eq!(spectrum_channels(&[0.;4096],44100,2),[0.;32]);}
#[test]fn spectrum_db_scale_and_band_coverage(){
 let rate=44100;let n=FFT_N;
 let make=|amp:f32,k:usize|->Vec<f32>{(0..n).map(|i|amp*(2.*std::f32::consts::PI*k as f32*i as f32/n as f32).sin()).collect()};
 let peak=|a:&[f32]|spectrum(a,rate).into_iter().fold(0.,f32::max);
 assert!((peak(&make(1.,20))-1.).abs()<0.01);
 assert!((peak(&make(0.01,20))-32./72.).abs()<0.01);
 assert!(peak(&make(0.00001,20))==0.);
 assert_eq!(spectrum(&[0.;FFT_N],rate),[0.;32]);
 assert_eq!(spectrum(&[f32::NAN;FFT_N],rate),[0.;32]);
 for r in [8000,44100,48000,96000,192000]{assert!(spectrum_band_ranges(r).iter().all(|&(a,b)|a>=1&&a<b&&b<=FFT_N/2));}
 let mut mixed=vec![0.;n];
 for k in [5,24,93,372]{for (x,y) in mixed.iter_mut().zip(make(0.12,k)){*x+=y;}}
 let bars=spectrum(&mixed,rate);let ranges=spectrum_band_ranges(rate);
 for k in [5,24,93,372]{assert!(ranges.iter().enumerate().any(|(i,&(a,b))|a<=k&&k<b&&bars[i]>0.6),"missing measured tone bin {k}: {bars:?}");}
 println!("SPECTRUM DB SCALE AND BAND COVERAGE PASS");
}
#[test]fn property_abi(){assert_eq!(std::mem::size_of::<PropertyKey>(),20);assert_eq!(std::mem::size_of::<Variant>(),24);assert_eq!(std::mem::align_of::<Variant>(),8);}}

#[cfg(test)]mod crossfade_live_test{
 use super::*;
 use crate::video::{WM_VIDEO_EVENT,WM_VIDEO_ERROR,WM_VIDEO_SEEK_ERROR};
 #[link(name="user32")]extern "system"{fn PeekMessageW(msg:*mut Msg,h:H,min:u32,max:u32,flags:u32)->i32;}
 struct Apartment;impl Drop for Apartment{fn drop(&mut self){unsafe{CoUninitialize();}}}
 struct Window(H);impl Drop for Window{fn drop(&mut self){unsafe{DestroyWindow(self.0);}}}
 #[test]fn real_crossfade_queue_and_gain(){unsafe{
  let hr=CoInitializeEx(null_mut(),2);assert!(hr>=0);let _a=Apartment;
  let h=CreateWindowExW(0,wide("STATIC").as_ptr(),wide("Aurora crossfade QA").as_ptr(),0x80000000,0,0,1,1,0,0,GetModuleHandleW(std::ptr::null()),null_mut());assert_ne!(h,0);let _w=Window(h);
  let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");let mut m=Music::new(h);
  // Do not call init(): tests must not load or overwrite the user's library/config.
  assert_eq!(m.lib.add([root.join("aurora-rg.mp3"),root.join("aurora-rg.flac")]),2);m.lib.volume=70;m.lib.muted=true;m.fade_seconds=3;m.eq.enabled=true;m.eq.replaygain=true;m.eq.settings.bands[4]=3;m.start((0,0),0);
  let first=m.engine.as_ref().expect("first stream").token;let mut second=None;let mut overlap=0;let mut previous=(0,0);let deadline=Instant::now()+Duration::from_secs(30);
  while Instant::now()<deadline{
   let mut msg:Msg=std::mem::zeroed();while PeekMessageW(&mut msg,0,0,0,1)!=0{
    if msg.hwnd==h&&m.owns(msg.wparam){if msg.message==WM_VIDEO_ERROR||msg.message==WM_VIDEO_SEEK_ERROR{panic!("Crossfade MFPlay error {:08x}",msg.lparam as u32);}if msg.message==WM_VIDEO_EVENT{m.event(msg.wparam,msg.lparam as i64);continue;}}
    TranslateMessage(&msg);DispatchMessageW(&msg);
   }
   m.tick(false);
   if let Some(i)=&m.incoming{second=Some(i.video.token);if let Some(start)=i.start{
    let old=m.engine.as_ref().unwrap();let p=old.position().unwrap_or(0);let q=i.video.position().unwrap_or(0);
    let (a,b)=music_fade::gains(music_fade::progress(m.position,start,i.end));
    if a>0.15&&b>0.15&&p>previous.0&&q>previous.1{
     let av=old.stream_volume().expect("outgoing volume");let bv=i.video.stream_volume().expect("incoming volume");assert!((av-0.7*a).abs()<0.025&&(bv-0.7*b).abs()<0.025,"actual gains: {av}, {bv}; expected {}, {}",0.7*a,0.7*b);assert!(av+bv<=0.701);overlap+=1;previous=(p,q);
    }
   }}
   if m.playing_id==Some((0,1)){break;}std::thread::sleep(Duration::from_millis(40));
  }
  assert!(overlap>=2,"no real overlap: {overlap}");assert_eq!(m.playing_id,Some((0,1)));assert!(m.incoming.is_none());let new=m.engine.as_ref().expect("promoted stream");assert_ne!(new.token,first);assert_eq!(Some(new.token),second,"next stream was reopened instead of promoted");let pos=new.position().unwrap_or(0);assert!(pos>5_000_000,"next clock restarted: {pos}");assert!((new.stream_volume().unwrap()-0.7).abs()<0.025);assert_eq!(m.rg_db,Some(-7.25));assert!(m.eq_live.as_ref().unwrap().frames.load(Ordering::Relaxed)>0);
  m.pause();assert!(!m.want_play&&m.incoming.is_none());m.stop();assert!(m.engine.is_none());eprintln!("REAL CROSSFADE PASS: overlap_ticks={overlap} promoted_position={pos}");
 }}
}

#[cfg(test)]mod native_player_integration_test{
 use super::*;
 struct Apartment;impl Drop for Apartment{fn drop(&mut self){unsafe{CoUninitialize();}}}
 struct Window(H);impl Drop for Window{fn drop(&mut self){unsafe{DestroyWindow(self.0);}}}
 fn until(m:&mut Music,condition:impl Fn(&Music)->bool){let end=Instant::now()+Duration::from_secs(15);loop{m.tick(true);if condition(m){return;}assert!(Instant::now()<end,"Player integration timed out: {}",m.status);assert!(m.native.is_some(),"Native transport stopped: {}",m.status);std::thread::sleep(Duration::from_millis(20));}}
 #[test]fn exclusive_policy(){let mut m=Music::new(0);m.prefer_native=true;m.prefer_exclusive=true;m.lib.volume=100;m.lib.muted=false;m.eq.enabled=false;m.eq.replaygain=false;m.fade_seconds=0;assert!(m.exact_allowed());m.lib.volume=99;assert!(!m.exact_allowed());m.lib.volume=100;m.lib.muted=true;assert!(!m.exact_allowed());m.lib.muted=false;m.eq.enabled=true;assert!(!m.exact_allowed());m.eq.enabled=false;m.eq.replaygain=true;assert!(!m.exact_allowed());m.eq.replaygain=false;m.fade_seconds=1;assert!(!m.exact_allowed());println!("EXCLUSIVE PLAYER POLICY PASS");}
 #[test]fn real_native_relative_seek(){unsafe{
  let hr=CoInitializeEx(null_mut(),2);assert!(hr>=0);let _a=Apartment;
  let h=CreateWindowExW(0,wide("STATIC").as_ptr(),wide("Relative Seek QA").as_ptr(),0x80000000,0,0,1,1,0,0,GetModuleHandleW(std::ptr::null()),null_mut());assert_ne!(h,0);let _w=Window(h);
  let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");let mut m=Music::new(h);m.prefer_native=true;m.lib.volume=20;m.fade_seconds=0;m.lib.add([root.join("aurora-tone-2.mp3")]);m.rebuild();m.start_mode((0,0),0,false);
  until(&mut m,|m|m.ready&&m.duration>80_000_000);m.action(Action::Seek(30_000_000));until(&mut m,|m|m.position==30_000_000);m.seek(5);until(&mut m,|m|m.position==80_000_000);m.seek(-5);until(&mut m,|m|m.position==30_000_000);m.stop();println!("REAL NATIVE RELATIVE SEEK PASS");
 }}
 #[test]fn real_native_device_reopen(){unsafe{
  let hr=CoInitializeEx(null_mut(),2);assert!(hr>=0);let _a=Apartment;
  let h=CreateWindowExW(0,wide("STATIC").as_ptr(),wide("Aurora device recovery QA").as_ptr(),0x80000000,0,0,1,1,0,0,GetModuleHandleW(std::ptr::null()),null_mut());assert_ne!(h,0);let _w=Window(h);
  let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");let default=devices::Settings::default().resolve().unwrap();let mut m=Music::new(h);m.prefer_native=true;m.lib.volume=20;m.lib.muted=true;m.fade_seconds=0;m.lib.add([root.join("aurora-tone-2.mp3")]);m.rebuild();m.start_mode((0,0),30_000_000,false);
  until(&mut m,|m|m.ready&&m.position==30_000_000);assert_eq!(m.device_active.as_ref().unwrap().id,default.id);
  m.device_settings.id=Some("Aurora-invalid-endpoint-QA".into());m.device_settings.fallback=false;m.device_resume(true);assert!(m.native.is_none());assert_eq!(m.device_pending,Some(((0,0),30_000_000,false)));assert_eq!(m.position,30_000_000);
  m.device_settings.fallback=true;m.device_resume(true);until(&mut m,|m|m.ready&&m.position==30_000_000);assert!(m.device_pending.is_none());assert_eq!(m.device_active.as_ref().unwrap().id,default.id);assert!(!m.want_play);
  m.device_settings.id=Some(default.id.clone());m.device_settings.fallback=false;m.device_resume(true);until(&mut m,|m|m.ready&&m.position==30_000_000);assert_eq!(m.device_active.as_ref().unwrap().id,default.id);
  m.resume_play();until(&mut m,|m|m.position>31_000_000);m.stop();assert!(!m.active());assert!(m.device_watch.is_none());println!("REAL NATIVE DEVICE REOPEN PASS");
 }}
 #[test]fn real_native_player_integration(){unsafe{
  let hr=CoInitializeEx(null_mut(),2);assert!(hr>=0);let _a=Apartment;
  let h=CreateWindowExW(0,wide("STATIC").as_ptr(),wide("Aurora native GUI QA").as_ptr(),0x80000000,0,0,1,1,0,0,GetModuleHandleW(std::ptr::null()),null_mut());assert_ne!(h,0);let _w=Window(h);
  let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");let mut m=Music::new(h);m.prefer_native=true;m.lib.volume=20;m.fade_seconds=0;m.lib.add([root.join("native-a.wav"),root.join("native-b.wav")]);m.rebuild();m.start((0,0),0);
  until(&mut m,|m|m.ready&&m.position>1_000_000&&m.duration>0);assert!(m.engine.is_none());assert_eq!(m.playing_id,Some((0,0)));
  m.pause();until(&mut m,|m|m.native.as_ref().and_then(|g|g.snapshot().ok().flatten()).is_some_and(|s|s.paused));m.action(Action::Seek(3_000_000));until(&mut m,|m|m.position==3_000_000);m.resume_play();until(&mut m,|m|m.playing_id==Some((0,1))&&m.position>0);assert!(m.duration>0);assert_eq!(m.lib.last,Some((0,1)));assert!(m.engine.is_none());m.stop();assert!(!m.active());println!("REAL NATIVE PLAYER PASS");
 }}
}

#[cfg(test)]mod video_handoff_tests{use super::*;
 #[test]fn pending_exclusive_handoff_preserves_resume(){
  let mut m=Music::new(0);m.prefer_native=true;m.prefer_exclusive=true;
  let id=(0,0);assert_eq!(m.lib.add([Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("aurora-tone-2.mp3")]),1);m.playing_id=Some(id);m.lib.last=Some(id);
  m.position=20_000_000;m.duration=100_000_000;m.lib.position=m.position;
  m.device_pending=Some((id,25_000_000,true));m.want_play=true;m.ready=true;m.bars=[0.5;32];
  m.suspend_for_video();assert!(!m.active());assert!(!m.want_play&&!m.ready);assert!(m.prefer_native&&m.prefer_exclusive);
  assert_eq!(m.lib.last,Some(id));assert_eq!(m.playing_id,Some(id));assert_eq!(m.lib.position,25_000_000);
  assert_eq!(m.position,25_000_000);assert_eq!(m.duration,100_000_000);assert_eq!(m.bars,[0.;32]);
  assert!(m.device_pending.is_none()&&m.device_watch.is_none()&&m.smtc.is_none());
  m.suspend_for_video();assert_eq!(m.lib.position,25_000_000);assert_eq!(m.lib.last,Some(id));
  println!("VIDEO AUDIO HANDOFF STATE PASS");
 }
}

#[cfg(test)]mod playlist_selection_tests{use super::*;#[test]fn playlist_range_and_toggle(){let mut m=Music::new(0);m.filtered=(0..8).collect();m.select_row(2,false,false);m.select_row(5,false,true);assert_eq!(m.selection.as_ref().unwrap().iter().copied().collect::<Vec<_>>(),vec![2,3,4,5]);m.select_row(3,true,false);assert!(!m.row_selected(3));m.select_all_rows();assert!((0..8).all(|n|m.row_selected(n)));m.select_step(false,false,Rect::new(0,0,800,700),96);assert!(m.selection.is_none());assert_eq!(m.cursor,2);println!("PLAYLIST MULTI SELECTION PASS");}}

#[cfg(test)]mod radio_tests{use super::*;
 #[test]fn radio_station_policy(){
  let defaults:Vec<_>=RADIO_DEFAULTS.lines().filter_map(Station::parse).collect();assert_eq!(defaults.len(),12);
  for bad in ["A|file:///C:/music.mp3","A|http://example.com/a.mp3","A|https://","A|https://user@example.com/a.mp3","A|https://www.youtube.com/watch?v=1","A|https://youtu.be/1","|https://example.com/a.mp3","A|https://example.com/a b"]{assert!(Station::parse(bad).is_none(),"{bad}");}
  let a=Station::parse("Test | https://example.com/live.mp3?x=1").unwrap();assert_eq!(a.title,"Test");assert_eq!(a.url,"https://example.com/live.mp3?x=1");
  assert_eq!((1..=5).map(|i|radio_delay(i).as_secs()).collect::<Vec<_>>(),[5,10,20,30,30]);
  println!("RADIO STATION POLICY PASS");
 }
 #[test]fn radio_station_rows(){
  let all:Vec<_>=RADIO_DEFAULTS.lines().filter_map(Station::parse).collect();
  assert_eq!(radio_index(&all,&all[1].url),Some(1));assert_eq!(radio_index(&all,"missing"),None);
  for dpi in [96,120,144,192]{for height in [420,800,1200]{
   let g=Geo::new(Rect::new(0,0,480,height),dpi,false);let n=32;
   if g.rows.h()<g.row{assert_eq!(radio_row_at(g,n,0,Point{x:g.rows.left,y:g.rows.top}),None);continue;}
   for scroll in [0,1,12,31,99]{let start=radio_first(g,n,scroll);for row in 0..g.visible().min(n-start){
    let p=Point{x:g.rows.left+1,y:g.rows.top+row as i32*g.row+g.row/2};assert_eq!(radio_row_at(g,n,scroll,p),Some(start+row));
   }}
   assert_eq!(radio_row_at(g,n,0,Point{x:g.tools.left,y:g.tools.top}),None);
  }}println!("RADIO STATION ROWS PASS");
 }
 #[test]fn radio_list_isolation(){
  let mut m=Music::new(0);let all:Vec<_>=RADIO_DEFAULTS.lines().filter_map(Station::parse).collect();
  m.cursor=7;m.scroll=5;m.query="local filter".into();m.filtered=(0..12).collect();m.selection=Some([2,7].into_iter().collect());m.selection_anchor=Some(2);
  m.radio=Some(Radio{station:all[1].clone(),stations:all,scroll:0,retry_at:None,last_signal:Instant::now(),failures:0});
  let rect=Rect::new(0,0,480,800);let g=Geo::new(rect,96,false);let point=Point{x:g.rows.left+1,y:g.rows.top+g.row+g.row/2};
  assert!(matches!(m.hit(rect,96,point,false),Some(Action::StationRow(1))));
  assert!(matches!(m.hit(rect,96,Point{x:g.tools.right-1,y:g.tools.top+1},false),Some(Action::LocalMusic)));
  m.select_all_rows();m.select_row(3,false,false);m.select_step(true,false,rect,96);m.remove_selected();m.action(Action::ShowLibrary);
  assert_eq!(m.cursor,7);assert_eq!(m.scroll,5);assert_eq!(m.query,"local filter");assert!(!m.library);assert_eq!(m.selection.as_ref().unwrap().iter().copied().collect::<Vec<_>>(),[2,7]);assert_eq!(m.selection_anchor,Some(2));
  m.radio=None;assert!(matches!(m.hit(rect,96,point,false),Some(Action::Track(_))));println!("RADIO LOCAL ISOLATION PASS");
 }
 #[test]fn radio_button_geometry(){for scale in [96,120,144,192,240]{for width in [140,240,360,530,960,1920]{let g=Geo::new(Rect::new(0,0,width,800),scale,false);if let Some(r)=radio_rect(g,scale){assert!(r.left>=g.head.left&&r.right<=g.head.right-((120*scale+48)/96));}}}println!("RADIO BUTTON GEOMETRY PASS");}
}

#[cfg(test)]mod background_radio_tests{use super::*;
 #[test]fn independent_player_state_and_timers(){
  let mut local=Music::new(0);let mut radio=Music::new_radio(0);
  local.lib.volume=80;radio.lib.volume=25;radio.lib.muted=true;
  assert_eq!(local.lib.volume,80);assert!(!local.lib.muted);
  assert_ne!(local.timer_id(),radio.timer_id());assert_ne!(local.visual_timer_id(),radio.visual_timer_id());
  radio.want_play=true;radio.suspend_for_video();assert!(radio.want_play);
  local.prefer_exclusive=true;local.lib.volume=100;local.eq.enabled=false;local.eq.replaygain=false;local.fade_seconds=0;
  assert!(local.exact_allowed());local.set_shared_only(true);assert!(!local.exact_allowed());assert!(local.prefer_exclusive);
  local.set_shared_only(false);assert!(local.exact_allowed());
 }
}
