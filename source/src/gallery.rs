//! On-demand thumbnail gallery with bounded recent cache and adjacent-row prefetch.
use crate::win::*;
use aurora_explorer::{Pane,is_image,is_video};
use std::{collections::{HashMap,VecDeque},path::{Path,PathBuf},sync::{Arc,Condvar,Mutex,mpsc},thread,ptr::null_mut};
pub const WM_GALLERY:u32=0x8010;
// One silent, on-demand scrub worker. No player/audio session is started.
// FFmpeg is optional: normal thumbnails remain usable when it is unavailable.
use std::{fs,io,process::{Command,Stdio,Child},os::windows::process::CommandExt,time::{Duration,Instant},sync::atomic::{AtomicU64,Ordering}};
// Versioned, best-effort disk cache. Only background gallery workers use it.
// Raw top-down 32-bit DIB pixels avoid a second lossy encode or decoder dependency.
const DISK_THUMB_BYTES:u64=256*1024*1024;
const DISK_SCRUB_BYTES:u64=128*1024*1024;
const DISK_MAGIC:&[u8;8]=b"AURGC001";
const MAX_KEY_BYTES:usize=128*1024;
use std::{ffi::c_void,io::{Read,Write},os::windows::{ffi::OsStrExt,fs::MetadataExt},time::SystemTime};
#[repr(C)]
struct CacheBitmapInfo{size:u32,width:i32,height:i32,planes:u16,bpp:u16,compression:u32,image_size:u32,xppm:i32,yppm:i32,used:u32,important:u32}
#[link(name="gdi32")]
extern "system"{
    // Keep the ABI identical to the existing music_smtc declaration.
    fn GetDIBits(dc:H,bmp:H,start:u32,lines:u32,bits:*mut c_void,info:*mut c_void,usage:u32)->i32;
    fn CreateDIBSection(dc:H,info:*const c_void,usage:u32,bits:*mut *mut c_void,section:H,offset:u32)->H;
}
fn pixel_len(w:u32,h:u32)->Option<usize>{if w==0||h==0||w>512||h>512{return None;}Some(w as usize*h as usize*4)}
fn dib_info(w:u32,h:u32)->CacheBitmapInfo{CacheBitmapInfo{size:40,width:w as i32,height:-(h as i32),planes:1,bpp:32,compression:0,image_size:w*h*4,xppm:0,yppm:0,used:0,important:0}}
fn bitmap_pixels(bmp:H)->Option<(u32,u32,Vec<u8>)>{
    if bmp==0{return None;}
    unsafe{
        let mut b:Bitmap=std::mem::zeroed();
        if GetObjectW(bmp,std::mem::size_of::<Bitmap>() as i32,(&mut b as *mut Bitmap).cast())==0||b.width<=0||b.height<=0{return None;}
        let(w,h)=(b.width as u32,b.height as u32);let mut data=vec![0;pixel_len(w,h)?];let mut info=dib_info(w,h);
        let dc=CreateCompatibleDC(0);if dc==0{return None;}
        let lines=GetDIBits(dc,bmp,0,h,data.as_mut_ptr().cast(),(&mut info as *mut CacheBitmapInfo).cast(),0);DeleteDC(dc);
        if lines!=h as i32{return None;}Some((w,h,data))
    }
}
fn bitmap_from_pixels(w:u32,h:u32,data:&[u8])->H{
    if pixel_len(w,h)!=Some(data.len()){return 0;}
    unsafe{let info=dib_info(w,h);let mut bits:*mut c_void=null_mut();let bmp=CreateDIBSection(0,(&info as *const CacheBitmapInfo).cast(),0,&mut bits,0,0);
        if bmp==0||bits.is_null(){if bmp!=0{DeleteObject(bmp);}return 0;}
        std::ptr::copy_nonoverlapping(data.as_ptr(),bits.cast::<u8>(),data.len());bmp}
}
fn source_key(path:&Path,size:i32,kind:u8,bucket:u8)->Option<Vec<u8>>{
    let m=fs::metadata(path).ok()?;if !m.is_file(){return None;}
    let mut key=Vec::new();key.push(kind);key.push(bucket);key.extend_from_slice(&size.to_le_bytes());
    key.extend_from_slice(&m.file_size().to_le_bytes());key.extend_from_slice(&m.last_write_time().to_le_bytes());key.extend_from_slice(&m.creation_time().to_le_bytes());
    for c in path.as_os_str().encode_wide(){key.extend_from_slice(&c.to_le_bytes());if key.len()>MAX_KEY_BYTES{return None;}}
    Some(key)
}
fn cache_name(key:&[u8])->String{
    // Stable FNV-1a index; full key is checked on reads, so a collision is a miss.
    let hash=key.iter().fold(0xcbf29ce484222325u64,|h,&b|(h^u64::from(b)).wrapping_mul(0x100000001b3));format!("{hash:016x}.bin")
}
fn cache_entry_name(name:&str)->bool{name.len()==20&&name.ends_with(".bin")&&name.as_bytes()[..16].iter().all(u8::is_ascii_hexdigit)}
struct DiskCache{root:PathBuf,budget:u64,used:u64}
impl DiskCache{
    fn new(kind:&str,budget:u64)->Option<Self>{let root=PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("AuroraExplorer").join("gallery-cache-v1").join(kind);Self::open(root,budget)}
    fn open(root:PathBuf,budget:u64)->Option<Self>{fs::create_dir_all(&root).ok()?;let mut c=Self{root,budget,used:0};c.prune();Some(c)}
    fn prune(&mut self){
        let Ok(entries)=fs::read_dir(&self.root)else{return;};let mut files=Vec::new();let mut used=0u64;
        for entry in entries.flatten(){let name=entry.file_name();let Some(name)=name.to_str()else{continue;};let Ok(m)=entry.metadata()else{continue;};if !m.is_file()||m.file_attributes()&0x400!=0{continue;}
            if cache_entry_name(name){used=used.saturating_add(m.len());files.push((m.modified().unwrap_or(SystemTime::UNIX_EPOCH),m.len(),entry.path()));}
            else if name.starts_with("write-")&&name.ends_with(".tmp")&&m.modified().ok().and_then(|t|t.elapsed().ok()).is_some_and(|d|d>Duration::from_secs(86400)){let _=fs::remove_file(entry.path());}
        }
        if used>self.budget{files.sort_unstable_by_key(|f|f.0);for(_,bytes,path)in files{if used<=self.budget{break;}if fs::remove_file(path).is_ok(){used=used.saturating_sub(bytes);}}}self.used=used;
    }
    fn load(&self,key:&[u8])->Option<(H,f64)>{
        let path=self.root.join(cache_name(key));let meta=fs::symlink_metadata(&path).ok()?;if !meta.is_file()||meta.file_attributes()&0x400!=0{return None;}
        let mut file=fs::OpenOptions::new().read(true).write(true).open(&path).or_else(|_|fs::File::open(&path)).ok()?;
        let mut header=[0u8;28];file.read_exact(&mut header).ok()?;if &header[..8]!=DISK_MAGIC{return None;}
        let n=u32::from_le_bytes(header[8..12].try_into().ok()?) as usize;let w=u32::from_le_bytes(header[12..16].try_into().ok()?);let h=u32::from_le_bytes(header[16..20].try_into().ok()?);
        let duration=f64::from_le_bytes(header[20..28].try_into().ok()?);let len=pixel_len(w,h)?;
        if n!=key.len()||n>MAX_KEY_BYTES||!duration.is_finite()||duration<0.0||meta.len()!=28u64+n as u64+len as u64{return None;}
        let mut stored=vec![0;n];file.read_exact(&mut stored).ok()?;if stored!=key{return None;}
        let mut pixels=vec![0;len];file.read_exact(&mut pixels).ok()?;let bmp=bitmap_from_pixels(w,h,&pixels);if bmp==0{return None;}
        let _=file.set_modified(SystemTime::now());Some((bmp,duration))
    }
    fn save(&mut self,key:&[u8],bmp:H,duration:f64){
        if key.len()>MAX_KEY_BYTES||!duration.is_finite()||duration<0.0{return;}
        let Some((w,h,pixels))=bitmap_pixels(bmp)else{return;};let bytes=28+key.len() as u64+pixels.len() as u64;if bytes>self.budget{return;}
        let path=self.root.join(cache_name(key));
        let id=SCRUB_TEMP_ID.fetch_add(1,Ordering::Relaxed);let tmp=self.root.join(format!("write-{}-{id}.tmp",std::process::id()));
        let Ok(mut file)=fs::OpenOptions::new().write(true).create_new(true).open(&tmp)else{return;};
        let result=(||->io::Result<()>{file.write_all(DISK_MAGIC)?;file.write_all(&(key.len() as u32).to_le_bytes())?;file.write_all(&w.to_le_bytes())?;file.write_all(&h.to_le_bytes())?;file.write_all(&duration.to_le_bytes())?;file.write_all(key)?;file.write_all(&pixels)?;file.flush()})();drop(file);
        if result.is_ok()&&fs::rename(&tmp,&path).is_ok(){self.used=self.used.saturating_add(bytes);if self.used>self.budget{self.prune();}}else{let _=fs::remove_file(tmp);}
    }
}

const SCRUB_STEPS:u8=16;
pub const GALLERY_TIMER:usize=0xA627;
#[link(name="user32")]extern "system"{
    fn SetTimer(h:H,id:usize,ms:u32,cb:usize)->usize;fn KillTimer(h:H,id:usize)->i32;
    fn GetLayeredWindowAttributes(h:H,key:*mut u32,alpha:*mut u8,flags:*mut u32)->i32;
    fn SetLayeredWindowAttributes(h:H,key:u32,alpha:u8,flags:u32)->i32;
    fn GetForegroundWindow()->H;fn WindowFromPoint(p:Point)->H;
}
#[derive(Clone,PartialEq,Eq)]struct ScrubKey{generation:u64,path:PathBuf,bucket:u8}
struct ScrubFrame{key:ScrubKey,bmp:H,seconds:f64,duration:f64}
impl Drop for ScrubFrame{fn drop(&mut self){if self.bmp!=0{unsafe{DeleteObject(self.bmp);}}}}
#[derive(Default)]struct ScrubJobs{stop:bool,pending:Option<ScrubKey>,desired:Option<ScrubKey>}
struct Scrub{job:Arc<(Mutex<ScrubJobs>,Condvar)>,rx:mpsc::Receiver<ScrubFrame>,wanted:Option<ScrubKey>,frames:VecDeque<ScrubFrame>}
fn scrub_bucket(x:i32,left:i32,width:i32)->u8{
    if width<=1{return 0;}
    (((x as i64-left as i64).clamp(0,width as i64-1)*SCRUB_STEPS as i64)/width as i64).min(SCRUB_STEPS as i64-1) as u8
}
fn scrub_seconds(duration:f64,bucket:u8)->f64{(duration*bucket.min(SCRUB_STEPS-1) as f64/(SCRUB_STEPS-1) as f64).min((duration-0.1).max(0.0))}
fn find_exe(env_name:&str,name:&str)->Option<PathBuf>{
    if let Some(p)=std::env::var_os(env_name).map(PathBuf::from).filter(|p|p.is_absolute()&&p.is_file()){return Some(p);}
    std::env::var_os("PATH").into_iter().flat_map(|v|std::env::split_paths(&v).collect::<Vec<_>>()).filter(|p|p.is_absolute()).map(|p|p.join(name)).find(|p|p.is_file())
}
fn hidden_command(exe:&Path)->Command{let mut c=Command::new(exe);c.creation_flags(0x08000000).stdin(Stdio::null()).stderr(Stdio::null());c}
fn same_source(a:&ScrubKey,b:&ScrubKey)->bool{a.generation==b.generation&&a.path==b.path}
fn job_active(job:&Arc<(Mutex<ScrubJobs>,Condvar)>,key:&ScrubKey)->bool{let g=job.0.lock().unwrap();!g.stop&&g.desired.as_ref().is_some_and(|k|same_source(k,key))}
fn wait_child(mut child:Child,job:&Arc<(Mutex<ScrubJobs>,Condvar)>,key:&ScrubKey,limit:Duration)->bool{
    let start=Instant::now();loop{
        match child.try_wait(){Ok(Some(s))=>return s.success(),Ok(None)=>{},Err(_)=>{let _=child.kill();let _=child.wait();return false;}}
        if start.elapsed()>=limit||!job_active(job,key){let _=child.kill();let _=child.wait();return false;}
        thread::sleep(Duration::from_millis(20));
    }
}
static SCRUB_TEMP_ID:AtomicU64=AtomicU64::new(0);
struct ScrubTemp(PathBuf);
impl ScrubTemp{fn new()->io::Result<Self>{for _ in 0..64{let id=SCRUB_TEMP_ID.fetch_add(1,Ordering::Relaxed);let p=std::env::temp_dir().join(format!("aurora-scrub-{}-{id}",std::process::id()));match fs::create_dir(&p){Ok(())=>return Ok(Self(p)),Err(e) if e.kind()==io::ErrorKind::AlreadyExists=>continue,Err(e)=>return Err(e)}}Err(io::Error::new(io::ErrorKind::AlreadyExists,"Cannot create scrub workspace"))}}
impl Drop for ScrubTemp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
fn probe_duration(exe:&Path,key:&ScrubKey,tmp:&ScrubTemp,job:&Arc<(Mutex<ScrubJobs>,Condvar)>)->Option<f64>{
    if !job_active(job,key){return None;}
    let out=tmp.0.join("duration.txt");let file=fs::File::create(&out).ok()?;
    let child=hidden_command(exe).args(["-v","error","-protocol_whitelist","file,pipe","-show_entries","format=duration","-of","default=noprint_wrappers=1:nokey=1"]).arg(&key.path).stdout(Stdio::from(file)).spawn().ok()?;
    if !wait_child(child,job,key,Duration::from_secs(5)){return None;}
    let d=fs::read_to_string(out).ok()?.trim().parse::<f64>().ok()?;(d.is_finite()&&d>0.0).then_some(d)
}
fn decode_scrub(exe:&Path,key:&ScrubKey,t:f64,tmp:&ScrubTemp,job:&Arc<(Mutex<ScrubJobs>,Condvar)>)->H{
    if !job_active(job,key){return 0;}
    let out=tmp.0.join("frame.bmp");let _=fs::remove_file(&out);
    let Ok(child)=hidden_command(exe).args(["-nostdin","-loglevel","error","-n","-threads","2","-protocol_whitelist","file,pipe","-ss"]).arg(format!("{t:.3}")).arg("-i").arg(&key.path).args(["-map","0:v:0","-frames:v","1","-an","-sn","-dn","-filter_threads","1","-vf","scale=384:384:force_original_aspect_ratio=decrease","-pix_fmt","bgr24","-f","image2","-update","1"]).arg(&out).stdout(Stdio::null()).spawn()else{return 0;};
    if !wait_child(child,job,key,Duration::from_secs(8)){return 0;}unsafe{decode_image(&out,384)}
}
impl Scrub{
    fn new()->Self{
        let job=Arc::new((Mutex::new(ScrubJobs::default()),Condvar::new()));let j=job.clone();let(tx,rx)=mpsc::channel();
        thread::spawn(move||{
            let ff=find_exe("AURORA_FFMPEG","ffmpeg.exe");let probe=find_exe("AURORA_FFPROBE","ffprobe.exe").or_else(||ff.as_ref().and_then(|p|p.parent()).map(|p|p.join("ffprobe.exe")).filter(|p|p.is_file()));
            let tmp=ScrubTemp::new().ok();let mut disk=DiskCache::new("scrub",DISK_SCRUB_BYTES);let mut last:Option<(u64,PathBuf,Option<Vec<u8>>,Option<f64>)>=None;
            loop{let key={let mut g=j.0.lock().unwrap();while !g.stop&&g.pending.is_none(){g=j.1.wait(g).unwrap();}if g.stop{break;}g.pending.take().unwrap()};
                let mut seconds=0.0;let mut duration=0.0;let mut bmp=0;
                let disk_key=source_key(&key.path,384,1,key.bucket);
                let stamp=disk_key.clone().map(|mut k|{k[1]=0;k});
                if let Some((cached,d))=disk_key.as_ref().and_then(|k|disk.as_ref()?.load(k)){
                    if d>0.0&&source_key(&key.path,384,1,key.bucket)==disk_key{bmp=cached;duration=d;seconds=scrub_seconds(d,key.bucket);last=Some((key.generation,key.path.clone(),stamp.clone(),Some(d)));}
                    else{unsafe{DeleteObject(cached);}}
                }
                if bmp==0{if let (Some(ff),Some(probe),Some(tmp))=(&ff,&probe,&tmp){
                    if !last.as_ref().is_some_and(|(generation,path,old,_)|*generation==key.generation&&path==&key.path&&old==&stamp){let d=probe_duration(probe,&key,tmp,&j);if !job_active(&j,&key){last=None;continue;}last=Some((key.generation,key.path.clone(),stamp,d));}
                    if let Some(d)=last.as_ref().and_then(|(_,_,_,d)|*d){duration=d;seconds=scrub_seconds(d,key.bucket);bmp=decode_scrub(ff,&key,seconds,tmp,&j);
                        if bmp!=0&&job_active(&j,&key){if let (Some(k),Some(cache))=(&disk_key,&mut disk){if source_key(&key.path,384,1,key.bucket).as_ref()==Some(k){cache.save(k,bmp,d);}}}
                    }
                }}
                let frame=ScrubFrame{key,bmp,seconds,duration};if !job_active(&j,&frame.key){continue;}if tx.send(frame).is_err(){break;}
            }
        });Self{job,rx,wanted:None,frames:VecDeque::new()}
    }
    fn clear(&mut self)->bool{let changed=self.wanted.take().is_some();let mut g=self.job.0.lock().unwrap();g.pending=None;g.desired=None;changed}
    fn invalidate(&mut self){self.clear();self.frames.clear();}
    fn request(&mut self,key:ScrubKey)->bool{
        if self.wanted.as_ref()==Some(&key){return false;}
        let cached=self.frames.iter().any(|f|f.key==key);self.wanted=Some(key.clone());let mut g=self.job.0.lock().unwrap();g.desired=Some(key.clone());g.pending=if cached{None}else{Some(key)};self.job.1.notify_one();true
    }
    fn collect(&mut self,generation:u64)->bool{
        let mut changed=false;while let Ok(f)=self.rx.try_recv(){if f.key.generation!=generation{continue;}changed|=self.wanted.as_ref().is_some_and(|k|same_source(k,&f.key));if let Some(i)=self.frames.iter().position(|old|old.key==f.key){self.frames.remove(i);}self.frames.push_back(f);while self.frames.len()>16{self.frames.pop_front();}}changed
    }
    fn frame(&self,path:&Path)->Option<&ScrubFrame>{let k=self.wanted.as_ref().filter(|k|k.path==path)?;self.frames.iter().find(|f|&f.key==k).or_else(||self.frames.iter().filter(|f|f.bmp!=0&&same_source(k,&f.key)).min_by_key(|f|f.key.bucket.abs_diff(k.bucket)))}
}
impl Drop for Scrub{fn drop(&mut self){let mut g=self.job.0.lock().unwrap();g.stop=true;g.pending=None;g.desired=None;self.job.1.notify_one();}}

const THUMB_CACHE_LIMIT:usize=128;
const THUMB_CACHE_BYTES:usize=64*1024*1024;
#[derive(Clone,Copy,PartialEq,Eq)]
pub enum MediaFilter{All,Photos,Videos}
impl MediaFilter{
    pub fn accepts(self,path:&Path)->bool{match self{Self::All=>is_image(path)||is_video(path),Self::Photos=>is_image(path),Self::Videos=>is_video(path)}}
}
#[derive(Clone,Copy,PartialEq,Eq)]
pub enum TileSize{Small,Medium,Large}
impl TileSize{
    fn logical(self)->(i32,i32){match self{Self::Small=>(132,134),Self::Medium=>(205,178),Self::Large=>(310,255)}}
    pub fn step(self,larger:bool)->Self{match (self,larger){(Self::Small,true)|(Self::Large,false)=>Self::Medium,(_,true)=>Self::Large,(_,false)=>Self::Small}}
}
fn thumbnail_bucket(pixels:i32)->i32{if pixels<=256{256}else if pixels<=384{384}else{512}}
fn cache_limit(size:i32)->usize{(THUMB_CACHE_BYTES/(size.max(1) as usize*size.max(1) as usize*4)).clamp(1,THUMB_CACHE_LIMIT)}
pub struct Grid{pub area:Rect,pub cols:usize,pub rows:usize,cell_w:i32,cell_h:i32,gap:i32}
impl Grid{
    pub fn new(r:Rect,dpi:i32)->Self{Self::with_size(r,dpi,TileSize::Medium)}
    pub fn with_size(r:Rect,dpi:i32,size:TileSize)->Self{
        let u=|n:i32|(n*dpi+48)/96;
        let (target_w,target_h)=size.logical();
        let area=Rect::new(r.left+u(5),r.top+u(36),r.w()-u(14),r.h()-u(41));
        let cols=(area.w()/u(target_w).max(1)).clamp(1,8) as usize;
        let rows=(area.h()/u(target_h).max(1)).clamp(1,8) as usize;
        let cell_w=area.w()/cols as i32;let cell_h=area.h()/rows as i32;
        Self{area,cols,rows,cell_w,cell_h,gap:u(5)}
    }
    pub fn thumbnail_size(&self)->i32{thumbnail_bucket(self.cell_w.max(self.cell_h))}
    pub fn tile(&self,slot:usize)->Rect{let col=slot%self.cols;let row=slot/self.cols;Rect::new(self.area.left+col as i32*self.cell_w,self.area.top+row as i32*self.cell_h,self.cell_w-self.gap,self.cell_h-self.gap)}
    pub fn hit(&self,p:Point,scroll:usize)->Option<usize>{if !self.area.has(p.x,p.y)||self.cell_w<=0||self.cell_h<=0{return None;}let c=((p.x-self.area.left)/self.cell_w) as usize;let r=((p.y-self.area.top)/self.cell_h) as usize;if c>=self.cols||r>=self.rows||!self.tile(r*self.cols+c).has(p.x,p.y){return None;}Some((scroll+r)*self.cols+c)}
    pub fn max_scroll(&self,n:usize)->usize{n.saturating_add(self.cols-1).checked_div(self.cols).unwrap_or(0).saturating_sub(self.rows)}
}
/// A media wall whose columns have equal width and whose tiles keep their aspect ratios.
#[derive(Default)]struct Masonry{tiles:Vec<Rect>,columns:Vec<Vec<usize>>,height:i32}
impl Masonry{
    fn build(grid:&Grid,ratios:impl Iterator<Item=f64>,footer:i32)->Self{
        let cols=grid.cols.max(1);let mut out=Self{tiles:vec![],columns:vec![vec![];cols],height:0};
        let mut heights=vec![0i32;cols];let width=(grid.cell_w-grid.gap).max(1);
        for ratio in ratios{
            let col=(0..cols).min_by_key(|&c|heights[c]).unwrap_or(0);
            let h=((width as f64*ratio.clamp(0.35,3.0)).round() as i32).max(1).saturating_add(footer);
            let pos=out.tiles.len();out.tiles.push(Rect::new(col as i32*grid.cell_w,heights[col],width,h));out.columns[col].push(pos);
            heights[col]=heights[col].saturating_add(h).saturating_add(grid.gap);
        }
        out.height=heights.into_iter().max().unwrap_or(0).saturating_sub(grid.gap).max(0);out
    }
    fn visible(&self,top:i32,bottom:i32)->Vec<usize>{
        let mut out=vec![];for col in &self.columns{let start=col.partition_point(|&i|self.tiles[i].bottom<=top);for &i in &col[start..]{if self.tiles[i].top>=bottom{break;}out.push(i);}}
        out.sort_unstable();out
    }
}
fn bitmap_ratio(bmp:H)->Option<f64>{if bmp==0{return None;}unsafe{let mut b:Bitmap=std::mem::zeroed();if GetObjectW(bmp,std::mem::size_of::<Bitmap>() as i32,(&mut b as *mut Bitmap).cast())==0||b.width<=0||b.height<=0{return None;}Some(b.height as f64/b.width as f64)}}
struct Thumb{generation:u64,path:PathBuf,bmp:H}
impl Drop for Thumb{fn drop(&mut self){if self.bmp!=0{unsafe{DeleteObject(self.bmp);}}}}
#[derive(Default)]struct Jobs{stop:bool,generation:u64,size:i32,paths:VecDeque<PathBuf>}
pub struct Gallery{
    hwnd:H,opacity:Option<u8>,scrub:Scrub,
    pub indices:Vec<usize>,pub scroll:usize,pub size:TileSize,pub filter:MediaFilter,
    thumb_size:i32,last_cols:usize,
    pub masonry:bool,pub captions:bool,wall:Masonry,ratios:HashMap<PathBuf,f64>,wall_dirty:bool,wall_key:Option<(i32,i32,i32,bool)>,
    key:Option<(usize,usize,PathBuf)>,last_selected:Option<PathBuf>,index_key:Option<(u64,MediaFilter)>,
    requested:Vec<PathBuf>,generation:u64,cache:HashMap<PathBuf,Thumb>,recent:VecDeque<PathBuf>,
    job:Arc<(Mutex<Jobs>,Condvar)>,rx:mpsc::Receiver<Thumb>,
}
impl Gallery{
    pub fn new(hwnd:H)->Self{
        let job=Arc::new((Mutex::new(Jobs::default()),Condvar::new()));let j=job.clone();let(tx,rx)=mpsc::sync_channel::<Thumb>(16);
        thread::spawn(move||unsafe{
            let hr=CoInitializeEx(null_mut(),2);
            let mut disk=DiskCache::new("thumbs",DISK_THUMB_BYTES);
            loop{let (generation,size,path)={let mut g=j.0.lock().unwrap();while !g.stop&&g.paths.is_empty(){g=j.1.wait(g).unwrap();}if g.stop{break;}(g.generation,g.size,g.paths.pop_front().unwrap())};
                let key=source_key(&path,size,0,0);
                let mut bmp=0;
                if let Some((cached,_))=key.as_ref().and_then(|k|disk.as_ref()?.load(k)){
                    if source_key(&path,size,0,0)==key{bmp=cached;}else{DeleteObject(cached);}
                }
                if bmp==0&&hr>=0{bmp=thumbnail_sized(&path,size);if bmp!=0{if let (Some(k),Some(cache))=(&key,&mut disk){if source_key(&path,size,0,0).as_ref()==Some(k){cache.save(k,bmp,0.0);}}}}
                if tx.send(Thumb{generation,path,bmp}).is_err(){break;}PostMessageW(hwnd,WM_GALLERY,0,0);
            }
            if hr>=0{CoUninitialize();}
        });
        let mut out=Self{hwnd,opacity:None,scrub:Scrub::new(),indices:vec![],scroll:0,size:TileSize::Small,filter:MediaFilter::All,thumb_size:0,last_cols:0,masonry:true,captions:false,wall:Masonry::default(),ratios:HashMap::new(),wall_dirty:true,wall_key:None,key:None,last_selected:None,index_key:None,requested:vec![],generation:0,cache:HashMap::new(),recent:VecDeque::new(),job,rx};
        unsafe{SetTimer(hwnd,GALLERY_TIMER,90,0);}
        out.opaque();out
    }
    pub fn invalidate(&mut self){self.index_key=None;self.scrub.invalidate();self.wall_dirty=true;self.ratios.clear();self.requested.clear();self.cache.clear();self.recent.clear();self.generation=self.generation.wrapping_add(1);let mut g=self.job.0.lock().unwrap();g.paths.clear();}
    pub fn change_size(&mut self,size:TileSize){self.scrub.clear();if self.size!=size{self.size=size;self.last_selected=None;self.wall_dirty=true;}}
    pub fn change_filter(&mut self,filter:MediaFilter){self.scrub.clear();if self.filter!=filter{self.filter=filter;self.scroll=0;self.wall=Masonry::default();self.last_selected=None;self.wall_dirty=true;}}
    pub fn toggle_wall(&mut self){self.scrub.clear();self.masonry=!self.masonry;self.scroll=0;self.wall=Masonry::default();self.last_selected=None;self.wall_dirty=true;}
    pub fn toggle_captions(&mut self){self.scrub.clear();self.captions=!self.captions;self.wall_dirty=true;}
    pub fn visible(&self,grid:&Grid)->Vec<usize>{if self.masonry{let top=self.scroll.min(i32::MAX as usize) as i32;self.wall.visible(top,top.saturating_add(grid.area.h()))}else{let start=(self.scroll*grid.cols).min(self.indices.len());(start..(start+grid.cols*grid.rows).min(self.indices.len())).collect()}}
    pub fn tile(&self,grid:&Grid,pos:usize)->Option<Rect>{if self.masonry{let t=*self.wall.tiles.get(pos)?;Some(Rect::new(grid.area.left+t.left,grid.area.top.saturating_add(t.top).saturating_sub(self.scroll as i32),t.w(),t.h()))}else{Some(grid.tile(pos.checked_sub(self.scroll*grid.cols)?))}}
    pub fn hit(&self,grid:&Grid,p:Point)->Option<usize>{if !self.masonry{return grid.hit(p,self.scroll);}if !grid.area.has(p.x,p.y){return None;}self.visible(grid).into_iter().find(|&i|self.tile(grid,i).is_some_and(|t|t.has(p.x,p.y)))}
    pub fn max_scroll(&self,grid:&Grid)->usize{if self.masonry{self.wall.height.saturating_sub(grid.area.h()).max(0) as usize}else{grid.max_scroll(self.indices.len())}}
    pub fn wheel(&mut self,grid:&Grid,delta:i32){self.scrub.clear();let step=if self.masonry{(grid.cell_w/2).max(24)}else{1};self.scroll=(self.scroll as i64-(delta as i64*step as i64/120)).clamp(0,self.max_scroll(grid) as i64) as usize;}
    pub fn first_visible(&self,grid:&Grid)->usize{self.visible(grid).into_iter().next().unwrap_or(0)}
    pub fn listing_anchor(&self,p:&Pane,grid:&Grid)->Option<(PathBuf,i32)>{
        if self.scroll==0{return None;}
        let pos=self.visible(grid).into_iter().filter(|&i|self.tile(grid,i).is_some()).min_by_key(|&i|(self.tile(grid,i).unwrap().top-grid.area.top).abs())?;
        let e=p.entries.get(*self.indices.get(pos)?)?;
        Some((e.path.clone(),self.tile(grid,pos)?.top-grid.area.top))
    }
    pub fn restore_listing_anchor(&mut self,p:&Pane,grid:&Grid,anchor:Option<(PathBuf,i32)>){
        if let Some((path,offset))=anchor{
            if let Some(pos)=self.indices.iter().position(|&i|p.entries.get(i).is_some_and(|e|e.path==path)){
                self.scroll=if self.masonry{self.wall.tiles.get(pos).map_or(self.scroll,|t|t.top.saturating_sub(offset).max(0)as usize)}else{pos/grid.cols};
            }
        }
        self.scroll=self.scroll.min(self.max_scroll(grid));
    }
    pub fn listing_changed(&mut self,changed:&std::collections::HashSet<PathBuf>){
        self.scrub.invalidate();self.wall_dirty=true;self.requested.clear();
        self.cache.retain(|p,_|!changed.contains(p));self.ratios.retain(|p,_|!changed.contains(p));self.recent.retain(|p|!changed.contains(p));
        self.generation=self.generation.wrapping_add(1);self.job.0.lock().unwrap().paths.clear();
    }
    pub fn sync(&mut self,tab:usize,pane:usize,p:&Pane,grid:&Grid){
        let key=(tab,pane,p.path.clone());if self.key.as_ref()!=Some(&key){self.invalidate();self.key=Some(key);self.scroll=0;self.wall=Masonry::default();self.last_selected=None;}
        let size=grid.thumbnail_size();if self.thumb_size!=size{self.invalidate();self.thumb_size=size;}
        if self.last_cols!=grid.cols{if !self.masonry&&self.last_cols!=0{self.scroll=self.scroll.saturating_mul(self.last_cols)/grid.cols;}self.last_cols=grid.cols;self.last_selected=None;}
        let index_key=(p.listing_revision(),self.filter);
        if self.index_key!=Some(index_key){
            self.indices=p.entries.iter().enumerate().filter(|(_,e)|!e.dir&&self.filter.accepts(&e.path)).map(|(i,_)|i).collect();
            self.index_key=Some(index_key);self.wall_dirty=true;
        }
        self.collect();
        let wall_key=(grid.cell_w,grid.gap,grid.cols as i32,self.captions);
        if self.masonry&&(self.wall_dirty||self.wall_key!=Some(wall_key)){
            let anchor=self.wall.visible(self.scroll as i32,(self.scroll as i32).saturating_add(grid.area.h())).into_iter().min_by_key(|&i|(self.wall.tiles[i].top-self.scroll as i32).abs());
            let offset=anchor.map(|i|self.wall.tiles[i].top-self.scroll as i32);
            let footer=if self.captions{grid.gap*8}else{0};
            self.wall=Masonry::build(grid,self.indices.iter().map(|&i|{let e=&p.entries[i];self.ratios.get(&e.path).copied().unwrap_or(if is_video(&e.path){9.0/16.0}else{0.75})}),footer);
            if let (Some(i),Some(offset))=(anchor,offset){if let Some(t)=self.wall.tiles.get(i){self.scroll=t.top.saturating_sub(offset).max(0) as usize;}}
            self.wall_dirty=false;self.wall_key=Some(wall_key);
        }
        let selected=p.current().map(|e|e.path.clone());
        if selected!=self.last_selected{self.last_selected=selected;if let Some(pos)=p.cursor.and_then(|i|self.indices.iter().position(|&n|n==i)){
            if self.masonry{if let Some(t)=self.wall.tiles.get(pos){let top=self.scroll as i32;if t.top<top{self.scroll=t.top.max(0) as usize;}else if t.bottom>top.saturating_add(grid.area.h()){self.scroll=t.bottom.saturating_sub(grid.area.h()).min(t.top).max(0) as usize;}}}
            else{let row=pos/grid.cols;if row<self.scroll{self.scroll=row;}else if row>=self.scroll+grid.rows{self.scroll=row+1-grid.rows;}}
        }}
        self.scroll=self.scroll.min(self.max_scroll(grid));
        let requested=if self.masonry{
            let visible=self.visible(grid);let top=self.scroll as i32;let bottom=top.saturating_add(grid.area.h());let near=self.wall.visible(top.saturating_sub(grid.cell_w),bottom.saturating_add(grid.cell_w));
            visible.iter().copied().chain(near.into_iter().filter(|i|!visible.contains(i))).filter_map(|i|self.indices.get(i).and_then(|&j|p.entries.get(j)).map(|e|e.path.clone())).collect::<Vec<_>>()
        }else{let start=self.scroll*grid.cols;let end=(start+grid.cols*grid.rows).min(self.indices.len());thumbnail_requests(&self.indices,p,start.min(end),end,grid.cols)};
        if requested==self.requested{return;}
        self.requested=requested;
        for path in &self.requested{if self.cache.contains_key(path){touch(&mut self.recent,path);}}
        let mut g=self.job.0.lock().unwrap();g.generation=self.generation;g.size=self.thumb_size;g.paths=self.requested.iter().filter(|path|!self.cache.contains_key(*path)).cloned().collect();self.job.1.notify_one();
    }
    pub fn collect(&mut self){
        while let Ok(t)=self.rx.try_recv(){
            if t.generation==self.generation&&self.requested.contains(&t.path){
                if let Some(ratio)=bitmap_ratio(t.bmp){if self.ratios.get(&t.path).is_none_or(|r|(*r-ratio).abs()>0.01){self.ratios.insert(t.path.clone(),ratio);self.wall_dirty=true;}}
                touch(&mut self.recent,&t.path);
                self.cache.insert(t.path.clone(),t);
                while self.cache.len()>cache_limit(self.thumb_size) {
                    // Preserve every currently visible or prefetched tile.
                    let Some(i)=self.recent.iter().position(|p|!self.requested.contains(p))else{break;};
                    if let Some(old)=self.recent.remove(i){self.cache.remove(&old);}
                }
            }
        }
    }
    // The gallery occupies the whole Explorer client area. Temporarily make its
    // layered parent fully opaque; restore the last observed user alpha on exit.
    pub fn opaque(&mut self){unsafe{let(mut alpha,mut flags)=(255u8,0u32);if GetLayeredWindowAttributes(self.hwnd,null_mut(),&mut alpha,&mut flags)!=0&&flags==2&&alpha!=255&&SetLayeredWindowAttributes(self.hwnd,0,255,2)!=0{self.opacity=Some(alpha);}}}
    pub fn cursor(&self)->Option<Point>{unsafe{let mut p=Point::default();if GetForegroundWindow()!=self.hwnd||GetCursorPos(&mut p)==0||WindowFromPoint(p)!=self.hwnd{return None;}if ScreenToClient(self.hwnd,&mut p)==0{return None;}Some(p)}}
    pub fn clear_scrub(&mut self)->bool{self.scrub.clear()}
    pub fn scrub_collect(&mut self)->bool{self.scrub.collect(self.generation)}
    pub fn scrub_at(&mut self,path:&Path,x:i32,pic:Rect)->bool{self.scrub.request(ScrubKey{generation:self.generation,path:path.to_path_buf(),bucket:scrub_bucket(x,pic.left,pic.w())})}
    pub fn scrub_frame(&self,path:&Path)->Option<(H,f64,f64)>{self.scrub.frame(path).map(|f|(f.bmp,f.seconds,f.duration))}
    pub fn bitmap(&self,path:&Path)->Option<H>{self.cache.get(path).map(|t|t.bmp)}
}
fn touch(recent:&mut VecDeque<PathBuf>,path:&Path){
    if let Some(i)=recent.iter().position(|p|p.as_path()==path){recent.remove(i);}
    recent.push_back(path.to_path_buf());
}
fn thumbnail_requests(indices:&[usize],p:&Pane,start:usize,end:usize,cols:usize)->Vec<PathBuf>{
    (start..end).chain(end..(end+cols).min(indices.len())).chain(start.saturating_sub(cols)..start)
        .filter_map(|i|indices.get(i).and_then(|&j|p.entries.get(j)).map(|e|e.path.clone())).collect()
}
impl Drop for Gallery{fn drop(&mut self){unsafe{KillTimer(self.hwnd,GALLERY_TIMER);if let Some(old)=self.opacity{let(mut alpha,mut flags)=(0u8,0u32);if GetLayeredWindowAttributes(self.hwnd,null_mut(),&mut alpha,&mut flags)!=0&&flags==2&&alpha==255{SetLayeredWindowAttributes(self.hwnd,0,old,2);}}}let mut g=self.job.0.lock().unwrap();g.stop=true;g.paths.clear();self.job.1.notify_one();}}
#[cfg(test)]mod tests{use super::*;
#[test]fn bounded_viewport_and_hit(){let g=Grid::new(Rect::new(0,0,900,700),96);assert!(g.cols*g.rows<=64);let t=g.tile(0);assert_eq!(g.hit(Point{x:t.left+1,y:t.top+1},2),Some(2*g.cols));assert_eq!(g.hit(Point{x:0,y:0},0),None);assert_eq!(g.max_scroll(0),0);assert!(g.max_scroll(100)>0);let g=Grid::new(Rect::new(0,0,10,10),96);assert_eq!(g.hit(Point{x:1,y:1},0),None);}
}

#[cfg(test)]mod cache_tests{use super::*;
#[test]fn recent_paths_are_unique(){let mut q=VecDeque::new();let a=Path::new("a");let b=Path::new("b");touch(&mut q,a);touch(&mut q,b);touch(&mut q,a);assert_eq!(q.into_iter().collect::<Vec<_>>(),vec![b.to_path_buf(),a.to_path_buf()]);}
#[test]fn viewport_requests_fit_cache(){let p=Pane::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures"));let indices=(0..p.entries.len()).collect::<Vec<_>>();let end=indices.len().min(8);let paths=thumbnail_requests(&indices,&p,0,end,8);assert!(paths.len()<=80);let expected=p.entries[..end].iter().map(|e|e.path.clone()).collect::<Vec<_>>();assert_eq!(&paths[..end],expected.as_slice());assert!(THUMB_CACHE_LIMIT>=80);}
}

#[cfg(test)]mod presentation_tests{use super::*;
#[test]fn tile_sizes_and_thumbnail_buckets(){let r=Rect::new(0,0,1400,900);let s=Grid::with_size(r,96,TileSize::Small);let m=Grid::new(r,96);let l=Grid::with_size(r,96,TileSize::Large);assert!(s.cols>=m.cols&&m.cols>l.cols);assert!(s.tile(0).w()<l.tile(0).w());assert_eq!(thumbnail_bucket(257),384);assert_eq!(thumbnail_bucket(385),512);assert_eq!(cache_limit(512),64);assert_eq!(TileSize::Small.step(true) as u8,TileSize::Medium as u8);}
#[test]fn media_filters(){assert!(MediaFilter::All.accepts(Path::new("x.mp4")));assert!(MediaFilter::Photos.accepts(Path::new("x.png")));assert!(!MediaFilter::Photos.accepts(Path::new("x.mp4")));assert!(MediaFilter::Videos.accepts(Path::new("x.mp4")));assert!(!MediaFilter::Videos.accepts(Path::new("x.png")));}}

#[cfg(test)]mod masonry_tests{use super::*;
#[test]fn variable_height_and_viewport(){let g=Grid::with_size(Rect::new(0,0,900,700),96,TileSize::Medium);let m=Masonry::build(&g,[0.5,1.5,0.75,1.0,0.8,2.0].into_iter(),0);assert_eq!(m.tiles.len(),6);assert!(m.tiles[1].h()>m.tiles[0].h());for col in &m.columns{for pair in col.windows(2){assert!(m.tiles[pair[0]].bottom<=m.tiles[pair[1]].top);}}assert!(!m.visible(0,200).is_empty());assert!(m.visible(m.height+1,m.height+100).is_empty());}
}

#[cfg(test)]mod scrub_tests{use super::*;#[test]fn cursor_fraction_is_bounded(){assert_eq!(scrub_bucket(-3,0,160),0);assert_eq!(scrub_bucket(80,0,160),8);assert_eq!(scrub_bucket(160,0,160),15);assert_eq!(scrub_seconds(10.0,15),9.9);assert_eq!(scrub_seconds(0.05,15),0.0);}}

#[cfg(test)]mod disk_cache_tests{use super::*;
    #[test]fn source_stamp_and_size_are_part_of_key(){
        let temp=ScrubTemp::new().unwrap();let p=temp.0.join("sample.png");fs::write(&p,b"first").unwrap();let a=source_key(&p,256,0,0).unwrap();
        assert_ne!(a,source_key(&p,384,0,0).unwrap());assert_ne!(source_key(&p,384,1,0),source_key(&p,384,1,1));
        fs::write(&p,b"different length").unwrap();assert_ne!(a,source_key(&p,256,0,0).unwrap());assert!(cache_entry_name(&cache_name(&a)));assert!(!cache_entry_name("original.png"));
    }
    #[test]fn persisted_bitmap_roundtrip_and_corrupt_entry(){
        let temp=ScrubTemp::new().unwrap();let root=temp.0.join("cache");let key=b"test identity";
        let pixels=[0u8,0,255,0,0,255,0,0,255,0,0,0,20,30,40,0];
        let bmp=bitmap_from_pixels(2,2,&pixels);assert_ne!(bmp,0);let mut disk=DiskCache::open(root.clone(),1024*1024).unwrap();disk.save(key,bmp,12.5);unsafe{DeleteObject(bmp);}drop(disk);
        let disk=DiskCache::open(root.clone(),1024*1024).unwrap();let (loaded,d)=disk.load(key).expect("persisted bitmap");assert_eq!(d,12.5);
        let(w,h,data)=bitmap_pixels(loaded).unwrap();unsafe{DeleteObject(loaded);}assert_eq!((w,h),(2,2));for(a,b)in data.chunks_exact(4).zip(pixels.chunks_exact(4)){assert_eq!(&a[..3],&b[..3]);}
        fs::write(root.join(cache_name(key)),b"bad data").unwrap();assert!(disk.load(key).is_none());
    }
    #[test]fn budget_evicts_only_cache_files(){
        let temp=ScrubTemp::new().unwrap();let root=temp.0.join("cache");fs::create_dir(&root).unwrap();fs::write(root.join("keep.txt"),b"keep").unwrap();
        for i in 0..4u8{fs::write(root.join(cache_name(&[i])),[0u8;100]).unwrap();}
        let disk=DiskCache::open(root.clone(),210).unwrap();assert!(disk.used<=210);assert_eq!(fs::read(root.join("keep.txt")).unwrap(),b"keep");
    }
}
