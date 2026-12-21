use crate::music::{Music,Action as MusicAction,WM_MUSIC_DATA};
use aurora_explorer::{is_audio,archive,Entry};
use crate::{gallery::{Gallery,Grid,MediaFilter,TileSize,WM_GALLERY,GALLERY_TIMER},win::*,text_view::TextView,video::{Video,Surface,WM_VIDEO_ERROR,WM_VIDEO_TOGGLE,WM_VIDEO_EVENT,WM_VIDEO_SEEK_ERROR,WM_VIDEO_UI_TICK,WM_VIDEO_UI_SEEK}};
use aurora_explorer::{Pane,Column,human_size,valid_name,TextPage,read_text_page,is_image,is_text,is_video,adjacent_image};
use std::{cell::RefCell,fs,path::{Path,PathBuf},ptr::{null,null_mut},sync::{Arc,Condvar,Mutex,mpsc},thread};
const BG:u32=0x0e0e0e;const PANEL:u32=0x0e0e0e;const LINE:u32=0x242424;const TXT:u32=0xe6e6e6;const DIM:u32=0x9a9a9a;const CYAN:u32=0x67e8f9;const SEL:u32=0x1c3c44;const SEL_TXT:u32=TXT;const ROW:i32=30;const HEADER:i32=36;const TAB_H:i32=34;
const LIST_FONT_DEFAULT:i32=17;
const LIST_FONT_MIN:i32=13;
const LIST_FONT_MAX:i32=25;
fn list_font_step(size:i32,delta:i32)->i32{size.saturating_add(delta).clamp(LIST_FONT_MIN,LIST_FONT_MAX)}
// Win32 VK_OEM_PLUS/MINUS and VK_ADD/SUBTRACT (numeric keypad).
fn list_font_shortcut(k:u32,ctrl:bool,shift:bool,alt:bool,file_pane:bool)->Option<i32>{
    if !ctrl||alt||!file_pane{return None;}
    match k{0xbb|0x6b=>Some(1),0xbd|0x6d if !shift=>Some(-1),_=>None}
}
fn list_font_pref_path()->Option<PathBuf>{std::env::var_os("LOCALAPPDATA").map(|p|PathBuf::from(p).join("AuroraExplorer").join("explorer-font-size.txt"))}
fn parse_list_font(s:&str)->Option<i32>{let n=s.trim().parse::<i32>().ok()?;(LIST_FONT_MIN..=LIST_FONT_MAX).contains(&n).then_some(n)}
fn load_list_font()->i32{list_font_pref_path().and_then(|p|fs::read_to_string(p).ok()).and_then(|s|parse_list_font(&s)).unwrap_or(LIST_FONT_DEFAULT)}
fn write_list_font(path:&Path,size:i32)->std::io::Result<()>{
    use std::io::Write;
    let parent=path.parent().ok_or_else(||std::io::Error::new(std::io::ErrorKind::InvalidInput,"Missing font settings directory"))?;
    fs::create_dir_all(parent)?;
    let tmp=path.with_extension(format!("{}.tmp",std::process::id()));
    let result=(||{let mut out=fs::File::create(&tmp)?;writeln!(out,"{}",size)?;out.sync_all()?;drop(out);fs::rename(&tmp,path)})();
    if result.is_err(){let _=fs::remove_file(&tmp);}result
}
// Only local fixed C/D root bookmarks are annotated. Never query network drives.
#[link(name="kernel32")]
extern "system" {
    fn GetDriveTypeW(root:*const u16)->u32;
    fn GetDiskFreeSpaceExW(root:*const u16,available:*mut u64,total:*mut u64,free:*mut u64)->i32;
}
fn disk_slot(path:&Path)->Option<usize>{
    let path=path.to_str()?;
    if path.eq_ignore_ascii_case("C:\\"){Some(0)}else if path.eq_ignore_ascii_case("D:\\"){Some(1)}else{None}
}
struct DiskUsage{total:u64,free:u64,label:String}
impl DiskUsage{
    fn new(total:u64,free:u64)->Option<Self>{
        if total==0{return None;}
        let free=free.min(total);
        let gib=1u64<<30;
        let rounded=|bytes:u64|bytes/gib+if bytes%gib>=gib/2{1}else{0};
        Some(Self{total,free,label:format!("{}/{} GiB",rounded(free),rounded(total))})
    }
    fn used_width(&self,width:i32)->i32{
        ((u128::from(self.total-self.free)*width.max(0) as u128+u128::from(self.total)/2)/u128::from(self.total)) as i32
    }
}
fn read_disk(slot:usize)->Option<DiskUsage>{
    let root=wide(if slot==0{"C:\\"}else{"D:\\"});
    let(mut total,mut available)=(0u64,0u64);
    unsafe{
        if GetDriveTypeW(root.as_ptr())!=3{return None;}
        if GetDiskFreeSpaceExW(root.as_ptr(),&mut available,&mut total,null_mut())==0{return None;}
    }
    DiskUsage::new(total,available)
}
// Root drives use pinned rows; the ordinary list scrolls independently above them.
struct BookmarkRows{top:i32,row:i32,normal_count:usize,normal_rows:usize,disk_top:i32,disk_rows:usize}
fn normal_bookmarks(items:&[(String,PathBuf)])->impl Iterator<Item=usize>+'_ {
    items.iter().enumerate().filter(|(_,(_,p))|disk_slot(p).is_none()).map(|(i,_)|i)
}
fn disk_bookmarks(items:&[(String,PathBuf)])->impl Iterator<Item=usize>+'_ {
    items.iter().enumerate().filter(|(_,(_,p))|disk_slot(p).is_some()).map(|(i,_)|i)
}
impl BookmarkRows{
    fn new(l:&Layout,items:&[(String,PathBuf)])->Self{
        let top=l.side.top+l.u(HEADER);let row=l.u(ROW).max(1);
        let bottom=(l.side.bottom-l.u(5)).max(top);
        let disk_rows=disk_bookmarks(items).count().min(((bottom-top)/row)as usize);
        let disk_top=bottom-disk_rows as i32*row;
        let normal_bottom=if disk_rows>0{(disk_top-l.u(7)).max(top)}else{bottom};
        Self{top,row,normal_count:normal_bookmarks(items).count(),normal_rows:((normal_bottom-top)/row)as usize,disk_top,disk_rows}
    }
    fn max_scroll(&self)->usize{self.normal_count.saturating_sub(self.normal_rows)}
    fn visible<'a>(&'a self,items:&'a [(String,PathBuf)],scroll:usize)->impl Iterator<Item=(usize,i32,bool)>+'a{
        normal_bookmarks(items).skip(scroll.min(self.max_scroll())).take(self.normal_rows).enumerate().map(move |(n,i)|(i,self.top+n as i32*self.row,false))
            .chain(disk_bookmarks(items).take(self.disk_rows).enumerate().map(move |(n,i)|(i,self.disk_top+n as i32*self.row,true)))
    }
    fn hit(&self,l:&Layout,items:&[(String,PathBuf)],scroll:usize,p:Point)->Option<usize>{
        if !l.side.has(p.x,p.y){return None;}
        self.visible(items,scroll).find(|&(_,y,_)|p.y>=y&&p.y<y+self.row).map(|(i,_,_)|i)
    }
}
fn disk_meter_rects(l:&Layout,y:i32)->(Rect,Rect,Rect){
    let x=l.side.left+l.u(42);let right=l.side.right-l.u(7);
    (Rect::new(l.side.left+l.u(9),y,x-l.side.left-l.u(9),l.u(ROW)),
     Rect::new(x,y+l.u(2),right-x,l.u(19)),
     Rect::new(x,y+l.u(23),right-x,l.u(4).max(1)))
}
#[cfg(test)]mod disk_bookmark_tests{
    use super::*;
    #[test]fn root_and_capacity(){
        assert_eq!(disk_slot(Path::new("C:\\")),Some(0));
        assert_eq!(disk_slot(Path::new("d:\\")),Some(1));
        for p in ["C:\\Windows","D:\\Music","E:\\","C:","\\\\server\\share\\"]{assert_eq!(disk_slot(Path::new(p)),None);}
        assert!(DiskUsage::new(0,0).is_none());
        let g=1u64<<30;let v=DiskUsage::new(1000*g,250*g).unwrap();
        assert_eq!(v.label,"250/1000 GiB");assert_eq!(v.used_width(100),75);
        assert_eq!(DiskUsage::new(g,0).unwrap().used_width(99),99);
        assert_eq!(DiskUsage::new(g,2*g).unwrap().used_width(99),0);
        assert_eq!(DiskUsage::new(u64::MAX,0).unwrap().used_width(100),100);
        println!("BOOKMARK DISK CAPACITY PASS");
    }
    #[test]fn meter_geometry(){
        for dpi in [96,120,144,168,192,240,288]{
            let u=|n:i32|(n*dpi+48)/96;
            let l=Layout{side:Rect::new(5,40,u(125),u(600)),left:Rect::default(),right:Rect::default(),tabs:Rect::default(),scale:dpi,hscroll:[false;2],list_font_size:LIST_FONT_DEFAULT};
            let y=l.side.top+u(HEADER);let(name,label,bar)=disk_meter_rects(&l,y);
            assert!(name.right<=label.left&&label.bottom<=bar.top&&bar.bottom<=y+u(ROW));
            assert!(label.right<=l.side.right&&bar.right<=l.side.right&&bar.w()>0);
        }
        println!("BOOKMARK DISK METER GEOMETRY PASS");
    }
    #[test]fn pinned_disk_rows(){
        let items:Vec<(String,PathBuf)>=["Home","C:\\","Downloads","D:\\","Music","Projects"].iter().map(|n|((*n).to_owned(),PathBuf::from(*n))).collect();
        for dpi in [96,120,144,192,288]{
            let u=|n:i32|(n*dpi+48)/96;
            for height in 0..=700{
                let l=Layout{side:Rect::new(5,40,u(156),u(height)),left:Rect::default(),right:Rect::default(),tabs:Rect::default(),scale:dpi,hscroll:[false;2],list_font_size:LIST_FONT_DEFAULT};
                let rows=BookmarkRows::new(&l,&items);
                for scroll in 0..=6{
                    let visible:Vec<_>=rows.visible(&items,scroll).collect();
                    for &(index,y,disk) in &visible{
                        assert!(y>=rows.top&&y+rows.row<=l.side.bottom);
                        assert_eq!(rows.hit(&l,&items,scroll,Point{x:l.side.left+1,y}),Some(index));
                        assert_eq!(disk,matches!(index,1|3));
                        if disk{assert_eq!(y,rows.disk_top+if index==1{0}else{rows.row});}
                    }
                    for pair in visible.windows(2){assert!(pair[0].1+rows.row<=pair[1].1);}
                    if rows.disk_rows>0&&rows.disk_top>rows.top{assert_eq!(rows.hit(&l,&items,scroll,Point{x:l.side.left+1,y:rows.disk_top-1}),None);}
                }
            }
        }
        assert_eq!(normal_bookmarks(&items).chain(disk_bookmarks(&items)).collect::<Vec<_>>(),vec![0,2,4,5,1,3]);
        println!("PINNED BOOKMARK DISK ROWS PASS");
    }
    #[test]fn windows_capacity_query(){
        // Query only when the root is a local fixed volume, and do not require D: to exist.
        for (slot,name) in [(0,"C:\\"),(1,"D:\\")]{
            if unsafe{GetDriveTypeW(wide(name).as_ptr())}==3{
                let d=read_disk(slot).expect("Fixed volume capacity query failed");
                assert!(d.total>0&&d.free<=d.total);
            }
        }
        println!("BOOKMARK WINDOWS DISK QUERY PASS");
    }
}
// Directory snapshots and change notifications are independent of the media threads.
const LIVE_TIMER:usize=0xA639;
#[link(name="user32")]
extern "system"{fn SetTimer(hwnd:H,id:usize,ms:u32,callback:usize)->usize;fn KillTimer(hwnd:H,id:usize)->i32;}
#[link(name="kernel32")]
extern "system"{
    fn FindFirstChangeNotificationW(path:*const u16,subtree:i32,filter:u32)->*mut std::ffi::c_void;
    fn FindNextChangeNotification(handle:*mut std::ffi::c_void)->i32;
    fn FindCloseChangeNotification(handle:*mut std::ffi::c_void)->i32;
    fn WaitForSingleObject(h:*mut std::ffi::c_void,ms:u32)->u32;
}
fn next_tab_id()->u64{static NEXT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed)}
type PaneKey=(u64,usize);
#[derive(Clone,Copy,PartialEq,Eq)]enum LoadKind{Refresh,Navigate,History(bool)}
struct LoadJob{key:PaneKey,serial:u64,kind:LoadKind,path:PathBuf,column:Column,descending:bool,folders:bool,filter:String}
struct LoadResult{key:PaneKey,serial:u64,kind:LoadKind,result:std::io::Result<Pane>}
#[derive(Default)]struct LoadQueue{stop:bool,jobs:std::collections::VecDeque<LoadJob>}
struct DirectoryWorker{queue:Arc<(Mutex<LoadQueue>,Condvar)>,rx:mpsc::Receiver<LoadResult>}
impl DirectoryWorker{
    fn new()->Self{
        let queue=Arc::new((Mutex::new(LoadQueue::default()),Condvar::new()));let work=queue.clone();let(tx,rx)=mpsc::channel();
        thread::spawn(move||loop{
            let j={let mut q=work.0.lock().unwrap();while !q.stop&&q.jobs.is_empty(){q=work.1.wait(q).unwrap();}if q.stop{break;}q.jobs.pop_front().unwrap()};
            let result=Pane::load_snapshot(j.path,j.column,j.descending,j.folders,j.filter);
            if tx.send(LoadResult{key:j.key,serial:j.serial,kind:j.kind,result}).is_err(){break;}
        });Self{queue,rx}
    }
    fn request(&self,j:LoadJob){let mut q=self.queue.0.lock().unwrap();q.jobs.retain(|old|old.key!=j.key);if j.kind==LoadKind::Refresh{q.jobs.push_back(j);}else{q.jobs.push_front(j);}self.queue.1.notify_one();}
    fn forget(&self,id:u64){self.queue.0.lock().unwrap().jobs.retain(|j|j.key.0!=id);}
}
impl Drop for DirectoryWorker{fn drop(&mut self){let mut q=self.queue.0.lock().unwrap();q.stop=true;q.jobs.clear();self.queue.1.notify_one();}}
#[derive(Clone,PartialEq,Eq)]struct WatchPath{key:PaneKey,path:PathBuf}
type WatchEvents=Arc<Mutex<[Option<WatchPath>;2]>>;
struct FolderWatch{desired:Option<WatchPath>,tx:mpsc::Sender<Option<WatchPath>>}
impl FolderWatch{
    fn new(events:WatchEvents,slot:usize)->Self{
        let(tx,rx)=mpsc::channel::<Option<WatchPath>>();thread::spawn(move||{
            use std::{os::windows::ffi::OsStrExt,time::{Duration,Instant}};
            let mut handle:*mut std::ffi::c_void=std::ptr::null_mut();let mut current:Option<WatchPath>=None;
            let mut changed:Option<(Instant,Instant)>=None;
            let close=|h:*mut std::ffi::c_void|{if !h.is_null(){unsafe{FindCloseChangeNotification(h);}}};
            loop{
                let command=if handle.is_null(){match rx.recv(){Ok(c)=>Some(c),Err(_)=>break}}else{match rx.try_recv(){Ok(c)=>Some(c),Err(mpsc::TryRecvError::Empty)=>None,Err(mpsc::TryRecvError::Disconnected)=>break}};
                if let Some(mut c)=command{
                    // Collapse rapid tab changes; do not start watches for obsolete paths.
                    while let Ok(new)=rx.try_recv(){c=new;}
                    close(handle);handle=std::ptr::null_mut();changed=None;current=c;
                    if let Some(w)=current.as_ref(){
                        let name:Vec<u16>=w.path.as_os_str().encode_wide().chain(Some(0)).collect();
                        // FILE_NAME, DIR_NAME, ATTRIBUTES, SIZE, LAST_WRITE, CREATION.
                        let h=unsafe{FindFirstChangeNotificationW(name.as_ptr(),0,0x5f)};
                        if !h.is_null()&&h as isize != -1{handle=h;}
                        // Cover changes between the enumeration and registration, even if the watch failed.
                        events.lock().unwrap()[slot]=Some(w.clone());
                    }
                    continue;
                }
                let state=unsafe{WaitForSingleObject(handle,100)};
                if state==0{
                    let now=Instant::now();changed=Some((changed.map_or(now,|x|x.0),now));
                    if unsafe{FindNextChangeNotification(handle)}==0{close(handle);handle=std::ptr::null_mut();if let Some(w)=current.as_ref(){events.lock().unwrap()[slot]=Some(w.clone());}changed=None;}
                }else if state!=258{close(handle);handle=std::ptr::null_mut();changed=None;if let Some(w)=current.as_ref(){events.lock().unwrap()[slot]=Some(w.clone());}}
                if let Some((first,last))=changed{let now=Instant::now();if now.duration_since(last)>=Duration::from_millis(180)||now.duration_since(first)>=Duration::from_secs(1){changed=None;if let Some(w)=current.as_ref(){events.lock().unwrap()[slot]=Some(w.clone());}}}
            }
            close(handle);
        });Self{desired:None,tx}
    }
    fn set(&mut self,path:Option<WatchPath>){if self.desired!=path{self.desired=path.clone();let _=self.tx.send(path);}}
}
struct LiveFiles{hwnd:H,worker:DirectoryWorker,watches:[FolderWatch;2],events:WatchEvents,pending:std::collections::HashMap<PaneKey,(u64,LoadKind)>,dirty:std::collections::HashSet<PaneKey>,serial:u64}
impl LiveFiles{
    fn new(hwnd:H)->Self{let events=Arc::new(Mutex::new([None,None]));let watches=[FolderWatch::new(events.clone(),0),FolderWatch::new(events.clone(),1)];unsafe{SetTimer(hwnd,LIVE_TIMER,180,0);}Self{hwnd,worker:DirectoryWorker::new(),watches,events,pending:Default::default(),dirty:Default::default(),serial:0}}
    fn forget(&mut self,id:u64){self.worker.forget(id);self.pending.retain(|k,_|k.0!=id);self.dirty.retain(|k|k.0!=id);}
}
impl Drop for LiveFiles{fn drop(&mut self){unsafe{KillTimer(self.hwnd,LIVE_TIMER);}}}
#[cfg(test)]mod live_file_tests{
    use super::*;
    #[test]fn directory_worker_snapshot(){
        let worker=DirectoryWorker::new();let path=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures");
        worker.request(LoadJob{key:(9,0),serial:12,kind:LoadKind::Navigate,path:path.clone(),column:Column::Name,descending:false,folders:true,filter:String::new()});
        let done=worker.rx.recv_timeout(std::time::Duration::from_secs(10)).expect("directory worker result");
        assert_eq!(done.key,(9,0));assert_eq!(done.serial,12);let pane=done.result.unwrap();assert_eq!(pane.path,path);assert!(!pane.entries.is_empty());
    }
}

const WM_PREVIEW:u32=0x8001;
const WM_ARCHIVE_COPY:u32=0x80af;

thread_local!{static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
struct Listing{entries:Vec<Entry>,truncated:bool}
struct Preview{generation:u64,path:PathBuf,materialized:Option<PathBuf>,bmp:H,page:Option<TextPage>,listing:Option<Listing>,error:Option<String>}
fn list_preview(path:&Path)->std::io::Result<Listing>{
 let mut entries:Vec<Entry>=if path.is_dir(){fs::read_dir(path)?.filter_map(Result::ok).filter_map(|e|Entry::read(e.path()).ok()).take(513).collect()}else{archive::list(path)?};
 entries.sort_by(|a,b|b.dir.cmp(&a.dir).then_with(||a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(||a.name.cmp(&b.name)));
 let truncated=entries.len()>512;entries.truncate(512);Ok(Listing{entries,truncated})
}
impl Drop for Preview{fn drop(&mut self){if self.bmp!=0{unsafe{DeleteObject(self.bmp);}}}}
#[derive(Default)]struct PreviewJobs{stop:bool,pending:Option<(u64,PathBuf,u64,bool)>}
struct Worker{job:Arc<(Mutex<PreviewJobs>,Condvar)>,rx:mpsc::Receiver<Preview>}
impl Worker{
fn new(hwnd:H)->Self{let job=Arc::new((Mutex::new(PreviewJobs::default()),Condvar::new()));let j=job.clone();let(tx,rx)=mpsc::channel();thread::spawn(move||unsafe{let hr=CoInitializeEx(null_mut(),2);loop{let (gen,path,offset,full)={let mut g=j.0.lock().unwrap();while !g.stop&&g.pending.is_none(){g=j.1.wait(g).unwrap();}if g.stop{break;}g.pending.take().unwrap()};let mut bmp=0;let mut page=None;let mut listing=None;let mut error=None;let mut materialized=None;let virtual_path=archive::location(&path).is_some();let is_listing=path.is_dir()||(virtual_path&&archive::list(&path).is_ok());if is_listing{match list_preview(&path){Ok(v)=>listing=Some(v),Err(e)=>error=Some(e.to_string())}}else{let source=if virtual_path&&!is_image(&path)&&!is_text(&path)&&!is_video(&path){error=Some("No preview for this archive member type".into());None}else if virtual_path{match archive::materialize(&path){Ok(p)=>{materialized=Some(p.clone());Some(p)},Err(e)=>{error=Some(e.to_string());None}}}else{Some(path.clone())};if let Some(source)=source{let ext=source.extension().map(|x|x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();if is_video(&source)&&virtual_path{}else if is_image(&source)||["mp4","mkv","mov","avi","webm","wmv","pdf","mp3","flac"].contains(&ext.as_str()){if full&&is_image(&source){bmp=decode_image(&source,4096);}if bmp==0&&hr>=0{bmp=thumbnail_sized(&source,if full{4096}else{768});}}else if is_text(&source){match read_text_page(&source,offset){Ok(p)=>page=Some(p),Err(e)=>error=Some(e.to_string())}}}}if tx.send(Preview{generation:gen,path,materialized,bmp,page,listing,error}).is_err(){break;}PostMessageW(hwnd,WM_PREVIEW,0,0);}if hr>=0{CoUninitialize();}});Self{job,rx}}
fn request(&self,gen:u64,p:PathBuf,offset:u64,full:bool){self.job.0.lock().unwrap().pending=Some((gen,p,offset,full));self.job.1.notify_one();}}
impl Drop for Worker{fn drop(&mut self){let mut g=self.job.0.lock().unwrap();g.stop=true;g.pending=None;self.job.1.notify_one();}}
// Explicit mutually exclusive side panel modes; hidden/split remain layout state.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum PreviewMode { Files, Player }
fn next_preview(current:Option<PreviewMode>,requested:PreviewMode)->Option<PreviewMode>{if current==Some(requested){None}else{Some(requested)}}
fn browser_mouse_button(w:usize)->Option<bool>{match (w>>16)&0xffff{1=>Some(true),2=>Some(false),_=>None}}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum PlayerShortcut { Inline, Full, Add }
fn player_shortcut(k:u32,ctrl:bool,shift:bool,alt:bool,viewer:bool,full:bool)->Option<PlayerShortcut>{
    if k!=0x4d||!ctrl||viewer{return None;}
    match (shift,alt){(false,false)=>Some(PlayerShortcut::Inline),(false,true)=>Some(PlayerShortcut::Full),(true,false) if !full=>Some(PlayerShortcut::Add),(true,false)=>Some(PlayerShortcut::Full),_=>None}
}
fn panel_accent(foreground:bool,has_area:bool)->bool{foreground&&has_area}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]enum PlayerArrow{Seek(i64),Track(bool),Select(bool)}
fn player_arrow(k:u32,shift:bool)->Option<PlayerArrow>{match k{0x25|0x27 if shift=>Some(PlayerArrow::Track(k==0x27)),0x25|0x27=>Some(PlayerArrow::Seek(if k==0x25{-5}else{5})),0x26|0x28|0x21|0x22=>Some(PlayerArrow::Select(matches!(k,0x28|0x22))),_=>None}}
#[cfg(test)]mod player_arrow_tests{use super::*;#[test]fn transport_and_selection_keys(){assert_eq!(player_arrow(0x25,false),Some(PlayerArrow::Seek(-5)));assert_eq!(player_arrow(0x27,false),Some(PlayerArrow::Seek(5)));assert_eq!(player_arrow(0x25,true),Some(PlayerArrow::Track(false)));assert_eq!(player_arrow(0x27,true),Some(PlayerArrow::Track(true)));for shift in [false,true]{assert_eq!(player_arrow(0x26,shift),Some(PlayerArrow::Select(false)));assert_eq!(player_arrow(0x28,shift),Some(PlayerArrow::Select(true)));}println!("PLAYER ARROW ROUTING PASS");}}
fn retain_gallery_selection(pane:&mut Pane){let entries=&pane.entries;pane.selection.retain(|&n|entries.get(n).is_some_and(|e|!e.dir&&(is_image(&e.path)||is_video(&e.path))));}
fn full_gallery_rect(r:Rect,dpi:i32)->Rect{let m=(5*dpi.max(1)+48)/96;Rect::new(r.left+m.min(r.w()/2),r.top+m.min(r.h()/2),r.w()-2*m,r.h()-2*m)}
#[cfg(test)]mod full_gallery_tests{use super::*;#[test]fn full_window_grid(){for dpi in [96,120,144,192]{let r=Rect::new(0,0,1200,760);let g=full_gallery_rect(r,dpi);assert!(g.w()>r.w()*95/100&&g.h()>r.h()*95/100);let grid=Grid::new(g,dpi);assert!(grid.area.w()>r.w()*90/100);assert!(grid.cols*grid.rows<=64);}println!("FULL WINDOW GALLERY PASS");}}
struct Tab{id:u64,left:Pane,right:Option<Pane>,split:bool,hidden:bool,split_restore_hidden:bool,active:usize,previous_active:usize,preview_mode:PreviewMode}
impl Tab{
    fn toggle_split(&mut self){
        if self.split{
            self.split=false;
            self.hidden=self.split_restore_hidden;
            self.active=if self.right.is_some(){self.previous_active}else{0};
            self.split_restore_hidden=false;
        }else{
            self.split_restore_hidden=self.hidden;
            self.previous_active=self.active;
            if self.right.is_none(){self.right=Some(Pane::new(self.left.path.clone()));}
            self.hidden=false;
            self.split=true;
        }
    }
    fn close_gallery(&mut self){self.active=0;self.previous_active=0;self.split=false;self.hidden=true;self.split_restore_hidden=false;self.preview_mode=PreviewMode::Files;}fn new(p:PathBuf)->Self{Self{id:next_tab_id(),left:Pane::new(p),right:None,split:false,hidden:false,split_restore_hidden:false,active:0,previous_active:0,preview_mode:PreviewMode::Files}}fn pane(&self,i:usize)->&Pane{if i==1&&self.right.is_some(){self.right.as_ref().unwrap()}else{&self.left}}fn pane_mut(&mut self,i:usize)->&mut Pane{if i==1&&self.right.is_some(){self.right.as_mut().unwrap()}else{&mut self.left}}}
#[derive(Clone,Copy)] enum EditKind{Path(usize),Rename(usize),NewFolder(usize),Filter(usize),MusicFilter}
struct Edit{hwnd:H,kind:EditKind}
enum DropDestination{Folder(PathBuf),Music}
struct Layout{side:Rect,left:Rect,right:Rect,tabs:Rect,scale:i32,hscroll:[bool;2],list_font_size:i32}
impl Layout{fn tab_width(&self,count:usize)->i32{aurora_explorer::tab_width(self.tabs.w(),count,self.u(150),self.u(48))}fn u(&self,n:i32)->i32{(n*self.scale+48)/96}fn pane(&self,i:usize)->Rect{if i==0{self.left}else{self.right}}fn nav(&self,i:usize,j:i32)->Rect{let p=self.pane(i);let x=(p.left+self.u(j*26)).min(p.right);let end=(p.left+self.u((j+1)*26)).min(p.right);Rect::new(x,p.top,end-x,self.u(HEADER).min(p.h()))}fn nav_count(&self,i:usize)->i32{if i==0{6}else{4}}fn row(&self,_i:usize)->i32{self.u(ROW+self.list_font_size-LIST_FONT_DEFAULT).max(1)}fn path(&self,i:usize)->Rect{let p=self.pane(i);let x=self.nav(i,self.nav_count(i)-1).right;Rect::new(x,p.top+self.u(4),p.right-x-self.u(6),self.u(26))}fn data(&self,i:usize)->Rect{let p=self.pane(i);Rect::new(p.left+1,p.top+self.u(HEADER)+self.row(i),p.w()-2,p.h()-self.u(HEADER)-self.row(i)-if self.hscroll[i]{self.u(12)}else{0})}fn rows(&self,i:usize)->usize{(self.data(i).h()/self.row(i)).max(1) as usize}fn hit(&self,i:usize,x:i32,y:i32,p:&Pane)->Option<usize>{let d=self.data(i);if !d.has(x,y){return None;}let n=p.scroll+((y-d.top)/self.row(i)) as usize;(n<p.entries.len()).then_some(n)}}
struct ColumnDrag{pane:usize,boundary:usize,start:i32,widths:[i32;4],dpi:i32,original:Option<[i32;4]>}
#[derive(Clone,Copy,PartialEq,Eq)]enum ScrollTarget{Files(usize),Bookmarks,Gallery,Music,Text,Listing,Volume,Seek}
// File queue lives in the UI; the worker receives immutable path snapshots and
// never touches App or a HWND-owned dialog. Conflict decisions return by channel.
enum FileTaskKind{Transfer{dest:PathBuf,moving:bool,clip:Option<u32>},Zip}
struct FileTask{paths:Vec<PathBuf>,kind:FileTaskKind,identities:Vec<(PathBuf,(u32,u32,u32))>}
impl FileTask{
 fn label(&self)->String{let action=match &self.kind{FileTaskKind::Transfer{moving:true,..}=>"Move",FileTaskKind::Transfer{moving:false,..}=>"Copy",FileTaskKind::Zip=>"ZIP"};let name=self.paths.first().and_then(|p|p.file_name()).map(|n|n.to_string_lossy()).unwrap_or_default();format!("{action}: {name} ({} item(s))",self.paths.len())}
 fn clip(&self)->Option<u32>{match &self.kind{FileTaskKind::Transfer{clip,..}=>*clip,FileTaskKind::Zip=>None}}
}
enum FileEvent{Conflict(crate::dialog::ConflictKind,String,mpsc::SyncSender<crate::dialog::ConflictDecision>),Finished(Result<String,String>,bool)}
struct ActiveFileTask{label:String,zip:bool,clip:Option<u32>,control:Arc<TransferControl>,rx:mpsc::Receiver<FileEvent>}
#[derive(Default)]struct FileQueue{pending:std::collections::VecDeque<FileTask>,active:Option<ActiveFileTask>,last:String,hidden:bool}
impl FileQueue{
 fn busy(&self)->bool{self.active.is_some()||!self.pending.is_empty()}
 fn start(&mut self){
  if self.active.is_some(){return;}
  let Some(task)=self.pending.pop_front()else{return;};
  let label=task.label();let zip=matches!(&task.kind,FileTaskKind::Zip);let clip=task.clip();let control=Arc::new(TransferControl::new());let worker=control.clone();let(tx,rx)=mpsc::channel();
  let spawn=thread::Builder::new().name("aurora-file-queue".into()).spawn(move||{
   let changed=task.identities.iter().any(|(p,id)|queue_identity(p)!=Some(*id));
   let result=if changed{Err("Queued source or destination changed; operation canceled before starting.".into())}else{match task.kind{
    FileTaskKind::Transfer{dest,moving,..}=>{
     let c=worker.clone();let mut resolver=|kind,message:&str|{
      let cancel=crate::dialog::ConflictDecision{choice:crate::dialog::ConflictChoice::Cancel,apply_all:false};
      let (reply,answer)=mpsc::sync_channel(1);
      if c.canceled()||tx.send(FileEvent::Conflict(kind,message.to_owned(),reply)).is_err(){return cancel;}
      loop{match answer.recv_timeout(std::time::Duration::from_millis(100)){Ok(d)=>return d,Err(mpsc::RecvTimeoutError::Timeout) if !c.canceled()=>{},_=>return cancel}}
     };
     queued_transfer(&task.paths,&dest,moving,worker.clone(),&mut resolver).map(|complete|((if complete{"Transfer completed"}else{"Transfer incomplete: skipped or canceled"}).to_owned(),complete))
    },
    FileTaskKind::Zip=>archive::create_zip_controlled(&task.paths,&||worker.canceled()).map(|p|(format!("Created ZIP: {}",p.display()),true)).map_err(|e|e.to_string()),
   }};
   let (message,complete)=match result{Ok((message,complete))=>(Ok(message),complete),Err(e)=>(Err(e),false)};let _=tx.send(FileEvent::Finished(message,complete));
  });
  match spawn{Ok(_)=>self.active=Some(ActiveFileTask{label,zip,clip,control,rx}),Err(e)=>self.last=format!("Cannot start operation: {e}")}
 }
 fn duplicate_cut(&self,seq:u32)->bool{self.active.as_ref().is_some_and(|a|a.clip==Some(seq))||self.pending.iter().any(|t|t.clip()==Some(seq))}
 fn cancel_all(&mut self){self.pending.clear();if let Some(a)=&self.active{a.control.cancel();}}
}
struct App{hwnd:H,inst:H,external_tabs:Vec<PathBuf>,live:LiveFiles,file_queue:FileQueue,vertical_drag:Option<(ScrollTarget,i32)>,gg_pending:Option<(std::time::Instant,usize,ScrollTarget)>,column_weights:[Option<[i32;4]>;2],column_offset:[i32;2],column_scroll_drag:Option<(usize,i32,i32)>,column_drag:Option<ColumnDrag>,archive_copy:Option<(u32,mpsc::Receiver<Result<Vec<PathBuf>,String>>)>,drop_registration:Option<crate::drag_drop::Registration>,tab:Vec<Tab>,current:usize,sidebar:bool,bookmarks:Vec<(String,PathBuf)>,disk_cache:[Option<(std::time::Instant,Option<DiskUsage>)>;2],disk_font:H,disk_font_dpi:i32,font:H,font_dpi:i32,list_font_size:i32,list_font:H,list_font_key:(i32,i32),edit:Option<Edit>,worker:Worker,image_surface:Option<Surface>,preview:Option<Preview>,wanted:Option<PathBuf>,generation:u64,tab_preview:Option<usize>,drag:Option<(usize,Point,Vec<PathBuf>)>,range_drag:Option<(usize,usize)>,status:String,viewer:bool,preview_offset:u64,prev_pages:Vec<u64>,listing_scroll:usize,focus:usize,bookmark_cursor:usize,bookmark_scroll:usize,text_view:TextView,text_generation:Option<u64>,video:Option<Video>,video_path:Option<(PathBuf,bool)>,video_error:Option<String>,volume:f32,muted:bool,gallery:Option<Gallery>,title:String,search_char:Option<char>,music:Music,other_music:Music}
impl Drop for App{fn drop(&mut self){if self.font!=0{unsafe{DeleteObject(self.font);}}if self.list_font!=0{unsafe{DeleteObject(self.list_font);}}if self.disk_font!=0{unsafe{DeleteObject(self.disk_font);}}}}
fn default_path()->PathBuf{std::env::var_os("USERPROFILE").map(PathBuf::from).filter(|p|p.is_dir()).unwrap_or_else(||PathBuf::from("C:\\"))}
fn default_bookmarks()->Vec<(String,PathBuf)>{let home=default_path();let mut v=vec![("Home".into(),home.clone()),("Downloads".into(),home.join("Downloads")),("Desktop".into(),home.join("Desktop"))];for (n,p) in [("ComfyUI",r"C:\ComfyUI"),("models",r"C:\ComfyUI\models"),("output",r"C:\ComfyUI\output"),("input",r"C:\ComfyUI\input"),("prompts",r"C:\ComfyUI\output\prompts"),("video",r"C:\ComfyUI\output\video"),("Projects",r"D:\progs")]{let p=PathBuf::from(p);if p.is_dir(){v.push((n.into(),p));}}unsafe{let drives=GetLogicalDrives();for i in 0..26{if drives&(1<<i)!=0{let n=format!("{}:\\",(b'A'+i as u8) as char);v.push((n.clone(),PathBuf::from(n)));}}}v}
fn bookmarks_file()->Option<PathBuf>{std::env::var_os("LOCALAPPDATA").map(|p|PathBuf::from(p).join("AuroraExplorer").join("bookmarks-v1.txt"))}
fn bookmarks()->Vec<(String,PathBuf)>{let Some(f)=bookmarks_file()else{return default_bookmarks();};match fs::read_to_string(f){Ok(s) if s.lines().next()==Some("AURORA_BOOKMARKS_1")=>s.lines().skip(1).filter_map(|line|{let(n,p)=line.split_once('\t')?;let path=PathBuf::from(p);if n.is_empty()||!path.is_absolute(){None}else{Some((n.to_owned(),path))}}).collect(),_=>default_bookmarks()}}
fn save_bookmarks(items:&[(String,PathBuf)])->std::io::Result<()>{let f=bookmarks_file().ok_or_else(||std::io::Error::new(std::io::ErrorKind::NotFound,"LOCALAPPDATA not set"))?;fs::create_dir_all(f.parent().unwrap())?;let tmp=f.with_extension(format!("{}.tmp",std::process::id()));let mut data=String::from("AURORA_BOOKMARKS_1\n");for(n,p)in items{data.push_str(n);data.push('\t');data.push_str(&p.to_string_lossy());data.push('\n');}fs::write(&tmp,data)?;fs::rename(&tmp,&f).map_err(|e|{let _=fs::remove_file(&tmp);e})}
fn listing_rows(r:Rect,scale:i32)->usize{let u=|n:i32|(n*scale+48)/96;((r.h()-u(HEADER+56+30))/u(26).max(1)).max(0)as usize}
unsafe fn draw_listing(dc:H,r:Rect,scale:i32,list:&Listing,scroll:usize){let u=|n:i32|(n*scale+48)/96;let x=r.left+u(10);let w=(r.w()-u(20)).max(0);let y=r.top+u(HEADER+4);let rows=listing_rows(r,scale);let label=if list.truncated{format!("First {} items (preview limit)",list.entries.len())}else{format!("{} items",list.entries.len())};text(dc,&label,Rect::new(x,y,w,u(24)),DIM,0x8024);let start=scroll.min(list.entries.len().saturating_sub(rows));for (j,e) in list.entries.iter().skip(start).take(rows).enumerate(){let rr=Rect::new(x,y+u(26)+j as i32*u(26),w,u(26));if j%2==1{fill(dc,rr,0x121212);}let c=if e.dir{0xe2b65f}else{DIM};if e.dir{fill(dc,Rect::new(rr.left+u(2),rr.top+u(6),u(8),u(4)),c);fill(dc,Rect::new(rr.left+u(2),rr.top+u(9),u(14),u(10)),c);}else{fill(dc,Rect::new(rr.left+u(4),rr.top+u(6),u(10),u(14)),c);}text(dc,&e.name,Rect::new(rr.left+u(22),rr.top,rr.w()-u(22),rr.h()),TXT,0x8024);}}
// Keep the original full-window fallback for empty/invalid paint rectangles.
fn paint_region(r:Rect,p:Rect)->Rect{let q=Rect{left:r.left.max(p.left),top:r.top.max(p.top),right:r.right.min(p.right),bottom:r.bottom.min(p.bottom)};if q.w()>0&&q.h()>0{q}else{r}}
impl App{
fn new(hwnd:H,inst:H,path:PathBuf)->Self{Self{hwnd,inst,external_tabs:Vec::new(),live:LiveFiles::new(hwnd),file_queue:FileQueue::default(),vertical_drag:None,gg_pending:None,column_weights:[None;2],column_offset:[0;2],column_scroll_drag:None,column_drag:None,archive_copy:None,drop_registration:None,tab:vec![Tab::new(path)],current:0,sidebar:true,bookmarks:bookmarks(),disk_cache:[None,None],disk_font:0,disk_font_dpi:0,font:0,font_dpi:0,list_font_size:load_list_font(),list_font:0,list_font_key:(0,0),edit:None,worker:Worker::new(hwnd),image_surface:None,preview:None,wanted:None,generation:0,tab_preview:None,drag:None,range_drag:None,status:String::new(),viewer:false,preview_offset:0,prev_pages:vec![],listing_scroll:0,focus:0,bookmark_cursor:0,bookmark_scroll:0,text_view:TextView::default(),text_generation:None,video:None,video_path:None,video_error:None,volume:1.0,muted:false,gallery:None,title:"Aurora Explorer".into(),search_char:None,music:Music::new(hwnd),other_music:Music::new_radio(hwnd)}}
fn t(&self)->&Tab{&self.tab[self.current]}fn tm(&mut self)->&mut Tab{&mut self.tab[self.current]}fn active(&self)->usize{self.t().active}
fn preview_slot(&self)->Option<usize>{aurora_explorer::preview_slot(self.t().split,self.t().hidden,self.active())}
fn file_slot(&self,i:usize)->bool{aurora_explorer::file_slot(self.t().split,self.t().hidden,self.active(),i)}
fn layout(&self)->Layout{unsafe{let mut r=Rect::default();GetClientRect(self.hwnd,&mut r);let scale=GetDpiForWindow(self.hwnd).max(96) as i32;let u=|n:i32|(n*scale+48)/96;let margin=u(5);let tab_h=u(TAB_H);let y=margin+tab_h;let height=(r.h()-y-margin).max(0);let sw=if self.sidebar&&r.w()>u(500){u(156).min(r.w()/4)}else{0};let x=margin+sw+if sw>0{margin}else{0};let avail=(r.w()-x-margin).max(0);let gap=margin;let lw=if self.t().hidden{if self.active()==0{avail}else{0}}else if self.t().split||self.gallery.is_some(){(avail-gap).max(0)/2}else if self.active()==1{(avail-gap).max(0)*40/100}else{(avail-gap).max(0)*60/100};let mut layout=Layout{side:Rect::new(margin,y,sw,height),left:Rect::new(x,y,lw,height),right:if self.t().hidden{Rect::new(x,y,if self.active()==1{avail}else{0},height)}else{Rect::new(x+lw+gap,y,(avail-lw-gap).max(0),height)},tabs:Rect::new(margin,margin,r.w()-2*margin,tab_h),scale,hscroll:[false;2],list_font_size:self.list_font_size};for i in 0..2{let w=(layout.pane(i).w()-layout.u(10)).max(0);layout.hscroll[i]=w>0&&aurora_explorer::independent_columns(w,scale,self.column_weights[i]).iter().sum::<i32>()>w;}layout}}
fn column_widths(&self,l:&Layout,i:usize)->[i32;4]{aurora_explorer::independent_columns((l.pane(i).w()-l.u(10)).max(0),l.scale,self.column_weights[i])}
fn column_max_scroll(&self,l:&Layout,i:usize)->i32{(self.column_widths(l,i).iter().sum::<i32>()-(l.pane(i).w()-l.u(10)).max(0)).max(0)}
fn cols(&self,l:&Layout,i:usize)->[i32;5]{let p=l.pane(i);let a=self.column_widths(l,i);let x=p.left+l.u(5)-self.column_offset[i].clamp(0,self.column_max_scroll(l,i));[x,x+a[0],x+a[0]+a[1],x+a[0]+a[1]+a[2],x+a.iter().sum::<i32>()]}
fn column_bar(&self,l:&Layout,i:usize)->Option<(Rect,Rect)>{let max=self.column_max_scroll(l,i);if max==0||!self.file_slot(i)||!l.hscroll[i]{return None;}let p=l.pane(i);let track=Rect::new(p.left+l.u(4),p.bottom-l.u(11),p.w()-l.u(8),l.u(8));if track.w()<=0{return None;}let thumb_w=((i64::from(track.w())*i64::from(track.w())/i64::from(track.w()+max))as i32).max(l.u(18)).min(track.w());let x=track.left+((i64::from(track.w()-thumb_w)*i64::from(self.column_offset[i].clamp(0,max)))/i64::from(max))as i32;Some((track,Rect::new(x,track.top,thumb_w,track.h())))}
fn horizontal_scroll(&mut self,l:&Layout,i:usize,delta:i32){self.column_offset[i]=self.column_offset[i].clamp(0,self.column_max_scroll(l,i)).saturating_add(delta).clamp(0,self.column_max_scroll(l,i));unsafe{InvalidateRect(self.hwnd,null(),0);}}
fn begin_column_scroll(&mut self,l:&Layout,i:usize,p:Point)->bool{let Some((track,thumb))=self.column_bar(l,i)else{return false;};if !track.has(p.x,p.y){return false;}let max=self.column_max_scroll(l,i);if !thumb.has(p.x,p.y){let span=(track.w()-thumb.w()).max(1);self.column_offset[i]=((i64::from(p.x-track.left-thumb.w()/2)*i64::from(max))/i64::from(span)).clamp(0,i64::from(max))as i32;}self.column_scroll_drag=Some((i,p.x,self.column_offset[i].clamp(0,max)));unsafe{SetCapture(self.hwnd);InvalidateRect(self.hwnd,null(),0);}true}
fn move_column_scroll(&mut self,p:Point){let Some((i,x,start))=self.column_scroll_drag else{return;};let l=self.layout();let Some((track,thumb))=self.column_bar(&l,i)else{return;};let span=(track.w()-thumb.w()).max(1);let max=self.column_max_scroll(&l,i);self.column_offset[i]=(i64::from(start)+i64::from(p.x-x)*i64::from(max)/i64::from(span)).clamp(0,i64::from(max))as i32;unsafe{InvalidateRect(self.hwnd,null(),0);}}
fn column_hit(&self,p:Point)->Option<(usize,usize)>{
 if self.viewer||self.music.visible||self.gallery.is_some()||self.tab_preview.is_some(){return None;}
 let l=self.layout();for i in 0..2{let r=l.pane(i);if !self.file_slot(i)||!r.has(p.x,p.y)||p.y<r.top+l.u(HEADER)||p.y>=r.top+l.u(HEADER)+l.row(i){continue;}let c=self.cols(&l,i);if c[4]-c[0]<l.u(144){continue;}if let Some(b)=(1..=4).min_by_key(|&b|(p.x-c[b]).abs()).filter(|&b|(p.x-c[b]).abs()<=l.u(5)){return Some((i,b));}}None
}
fn begin_column_drag(&mut self,p:Point,dbl:bool)->bool{let Some((i,b))=self.column_hit(p)else{return false;};self.focus=i;self.tm().active=i;if dbl{self.column_weights[i]=None;self.column_offset[i]=0;self.redraw();return true;}let l=self.layout();let c=self.cols(&l,i);self.column_drag=Some(ColumnDrag{pane:i,boundary:b,start:p.x,widths:std::array::from_fn(|j|c[j+1]-c[j]),dpi:l.scale,original:self.column_weights[i]});unsafe{SetCapture(self.hwnd);SetCursor(LoadCursorW(0,32644usize as *const u16));}true}
fn move_column_drag(&mut self,p:Point){let Some(d)=self.column_drag.as_ref()else{return;};let l=self.layout();if d.dpi!=l.scale{return;}let delta=p.x-d.start;if delta==0{self.column_weights[d.pane]=d.original;unsafe{InvalidateRect(self.hwnd,null(),0);}return;}if let Some(a)=aurora_explorer::independent_resize(d.widths,d.boundary,delta,d.dpi){self.column_weights[d.pane]=Some(a);unsafe{InvalidateRect(self.hwnd,null(),0);}}}
fn gallery_rect(&self)->Rect{let mut r=Rect::default();unsafe{GetClientRect(self.hwnd,&mut r);}full_gallery_rect(r,self.layout().scale)}
fn sync_preview(&mut self){let p=if self.viewer{self.t().pane(self.active()).current().map(|e|e.path.clone())}else if self.preview_slot().is_none()||self.gallery.is_some()||self.music_inline(){None}else{self.t().pane(self.active()).current().map(|e|e.path.clone())};if p!=self.wanted{self.generation=self.generation.wrapping_add(1);self.wanted=p.clone();self.image_surface.take();self.preview=None;self.preview_offset=0;self.prev_pages.clear();self.listing_scroll=0;if let Some(p)=p{if !is_video(&p)||p.is_dir()||self.t().pane(self.active()).archived{self.worker.request(self.generation,p,0,self.viewer);}}}}
// The displayed player is independent of the hidden player. Swap only the view,
// not the transport lifetime. Both keep their own playback and timer state.
fn select_player(&mut self,radio:bool){
 if self.music.is_radio_player()==radio{return;}
 if self.edit.is_some(){self.finish_edit(true);}
 self.music.finish_eq_drag();self.music.selection_drag=None;self.music.transport_hover(None);
 let visible=self.music.visible;self.music.visible=false;self.music.set_timer(false);
 std::mem::swap(&mut self.music,&mut self.other_music);self.music.visible=visible;self.music.init();
}
fn local_player(&mut self)->&mut Music{if self.music.is_radio_player(){&mut self.other_music}else{&mut self.music}}
fn sync_audio_policy(&mut self){let radio_play=if self.music.is_radio_player(){self.music.wants_play()}else{self.other_music.wants_play()};self.local_player().set_shared_only(radio_play);}
fn sync_player_smtc(&mut self){
 // SMTC belongs to the HWND, so publish only one session at a time.
 if self.other_music.wants_play()&&!self.music.wants_play(){self.music.release_smtc();self.other_music.sync_smtc();}
 else{self.other_music.release_smtc();self.music.sync_smtc();}
}
fn redraw(&mut self){self.sync_live_watches();self.sync_audio_policy();self.other_music.set_timer(false);if self.music.visible{self.sync_media();self.sync_title();self.music.set_timer(true);unsafe{InvalidateRect(self.hwnd,null(),0);}return;}if self.focus==2&&self.layout().side.w()==0{self.focus=self.active();}self.sync_gallery();self.sync_preview();self.sync_media();self.sync_title();let shown=self.music_inline();if shown{self.music.init();}self.music.set_timer(shown);unsafe{self.sync_text();InvalidateRect(self.hwnd,null(),0);}}
fn sync_title(&mut self){
    let title=if self.music.visible{self.music.title().map(str::to_owned).unwrap_or_else(||"Aurora Player".into())}else{self.t().pane(self.active()).current().filter(|e|!e.dir).map(|e|e.name.clone()).unwrap_or_else(||"Aurora Explorer".into())};
    if self.title!=title{self.title=title;unsafe{SetWindowTextW(self.hwnd,wide(&self.title).as_ptr());}}
}
fn type_select(&mut self,c:char)->bool{
    if c.eq_ignore_ascii_case(&'g')&&self.scroll_focus().is_some()&&!unsafe{key(0x11)||key(0x12)||key(0x10)}{return true;}
    if self.gallery.is_some(){return true;}
    if self.music.visible||self.viewer||self.edit.is_some()||self.tab_preview.is_some()||unsafe{key(0x11)||key(0x12)}||!c.is_alphanumeric(){return false;}
    let i=self.active();
    if !self.file_slot(self.focus)&&!(self.gallery.is_some()&&self.preview_slot()==Some(self.focus)){return false;}
    let l=self.layout();let same=self.search_char.is_some_and(|old|old.to_lowercase().to_string()==c.to_lowercase().to_string());
    self.search_char=Some(c);
    let found={let p=self.t().pane(i);if let Some(g)=self.gallery.as_ref().filter(|_|self.preview_slot()==Some(self.focus)){
        let len=g.indices.len();let start=if same{p.cursor.and_then(|n|g.indices.iter().position(|&j|j==n)).map(|j|j+1).unwrap_or(0)}else{0};
        let prefix=c.to_lowercase().to_string();(0..len).map(|j|g.indices[(start+j)%len]).find(|&n|p.entries[n].name.to_lowercase().starts_with(&prefix))
    }else{aurora_explorer::prefix_match(&p.entries,c,p.cursor,same)}};
    if let Some(n)=found{let p=self.tm().pane_mut(i);p.select(n,false,false);p.keep_visible(l.rows(i));self.redraw();}true
}
fn toggle_gallery(&mut self){
    self.drag=None;self.range_drag=None;self.music.selection_drag=None;unsafe{if GetCapture()==self.hwnd{ReleaseCapture();}}
    if self.gallery.is_some(){self.gallery=None;self.tm().close_gallery();self.focus=0;self.redraw();return;}
    if self.t().pane(self.active()).archived{self.fail("Gallery is unavailable inside archives");return;}
    if self.edit.is_some(){self.finish_edit(true);}
    self.music.visible=false;
    self.focus=self.active();self.gallery=Some(Gallery::new(self.hwnd));self.redraw();
}
fn gallery_grid(&self,dpi:i32)->Grid{let r=self.gallery_rect();match self.gallery.as_ref(){Some(g)=>Grid::with_size(r,dpi,g.size),None=>Grid::new(r,dpi)}}
fn gallery_header(&self,l:&Layout)->Option<[Rect;8]>{let r=self.gallery_rect();let u=|n|l.u(n);if r.w()<u(610){return None;}let x=r.right-u(430);let y=r.top+u(3);let h=u(29);Some([Rect::new(x,y,u(43),h),Rect::new(x+u(45),y,u(61),h),Rect::new(x+u(108),y,u(61),h),Rect::new(x+u(177),y,u(33),h),Rect::new(x+u(212),y,u(33),h),Rect::new(x+u(247),y,u(33),h),Rect::new(x+u(285),y,u(82),h),Rect::new(x+u(370),y,u(56),h)])}
fn gallery_change_filter(&mut self,filter:MediaFilter){
    if let Some(g)=self.gallery.as_mut(){if g.filter==filter{return;}g.change_filter(filter);}else{return;}
    let i=self.active();let pane=self.tm().pane_mut(i);pane.selection.clear();pane.cursor=None;pane.anchor=None;self.redraw();
}
fn gallery_change_size(&mut self,size:TileSize){if let Some(g)=self.gallery.as_mut(){g.change_size(size);}self.redraw();}
fn sync_gallery(&mut self){
    if self.viewer{return;}
    if self.t().pane(self.active()).archived{self.gallery=None;return;}
    if self.gallery.is_none(){return;}
    let l=self.layout();let grid=self.gallery_grid(l.scale);let i=self.active();
    let mut g=self.gallery.take().unwrap();
    let p=self.t().pane(i);g.sync(self.current,i,p,&grid);
    self.gallery=Some(g);
}
fn gallery_choose(&mut self,n:usize,open:bool){
    let i=self.active();let l=self.layout();let p=self.tm().pane_mut(i);p.select(n,false,false);p.keep_visible(l.rows(i));
    if open{self.viewer_toggle();}else{self.redraw();}
}
fn gallery_key(&mut self,k:u32)->bool{
    if k==0x1b{self.toggle_gallery();return true;}
    if matches!(k,0x4d|0x49){if let Some(g)=self.gallery.as_mut(){if k==0x4d{g.toggle_wall();}else{g.toggle_captions();}}self.redraw();return true;}
    if matches!(k,0xbd|0x6d|0xbb|0x6b){if let Some(g)=self.gallery.as_ref(){let size=g.size.step(matches!(k,0xbb|0x6b));self.gallery_change_size(size);}return true;}
    let l=self.layout();let grid=self.gallery_grid(l.scale);
    let Some(g)=self.gallery.as_ref()else{return false;};let cur=self.t().pane(self.active()).cursor;
    let pos=cur.and_then(|n|g.indices.iter().position(|&j|j==n));
    if matches!(k,0x20|0x0d){if let Some(pos)=pos.or_else(||(!g.indices.is_empty()).then_some(g.first_visible(&grid))){if let Some(&n)=g.indices.get(pos){self.gallery_choose(n,true);}}return true;}
    let n=g.indices.len();if n==0{return matches!(k,0x25..=0x28|0x21|0x22|0x23|0x24);}
    let delta=match k{0x25=>-1,0x27=>1,0x26=>-(grid.cols as isize),0x28=>grid.cols as isize,0x21=>-((grid.cols*grid.rows) as isize),0x22=>(grid.cols*grid.rows) as isize,0x24=>-(n as isize),0x23=>n as isize,_=>return false};
    let j=pos.map(|p|(p as isize+delta).clamp(0,n as isize-1) as usize).unwrap_or((g.first_visible(&grid)).min(n-1));let entry=g.indices[j];self.gallery_choose(entry,false);true
}
fn gallery_click(&mut self,l:&Layout,p:Point,dbl:bool){
    self.focus=self.active();
    if let Some(rects)=self.gallery_header(l){if let Some(n)=rects.iter().position(|r|r.has(p.x,p.y)){if !dbl{match n{0=>self.gallery_change_filter(MediaFilter::All),1=>self.gallery_change_filter(MediaFilter::Photos),2=>self.gallery_change_filter(MediaFilter::Videos),3=>self.gallery_change_size(TileSize::Small),4=>self.gallery_change_size(TileSize::Medium),5=>self.gallery_change_size(TileSize::Large),6|7=>{if let Some(g)=self.gallery.as_mut(){if n==6{g.toggle_wall();}else{g.toggle_captions();}}self.redraw();},_=>{}}}return;}}
    let grid=self.gallery_grid(l.scale);
    let hit=self.gallery.as_ref().and_then(|g|g.hit(&grid,p).and_then(|pos|g.indices.get(pos).copied()));
    if let Some(entry)=hit{if dbl{self.drag=None;self.gallery_choose(entry,true);return;}
        let i=self.active();let ctrl=unsafe{key(0x11)};let shift=unsafe{key(0x10)};
        let filter=self.gallery.as_ref().map_or(MediaFilter::All,|g|g.filter);let pane=self.tm().pane_mut(i);if !ctrl&&!shift&&pane.selection.contains(&entry){pane.cursor=Some(entry);}else{pane.select(entry,ctrl,shift);}
        // The file pane includes non-media rows; never export them from Gallery.
        retain_gallery_selection(pane);let entries=&pane.entries;pane.selection.retain(|&n|entries.get(n).is_some_and(|e|filter.accepts(&e.path)));
        let paths=pane.selected();if !ctrl&&!shift&&!paths.is_empty(){self.drag=Some((i,p,paths));unsafe{SetCapture(self.hwnd);}}
    }else{let i=self.active();let pane=self.tm().pane_mut(i);pane.selection.clear();pane.cursor=None;pane.anchor=None;}
    if let Some(g)=self.gallery.as_mut(){g.clear_scrub();}
    self.redraw();
}
fn gallery_picture(&self,l:&Layout,g:&Gallery,tile:Rect)->Rect{
    let info=!g.masonry||g.captions;let pad=if g.masonry{2}else{l.u(4)};
    Rect::new(tile.left+pad,tile.top+pad,tile.w()-2*pad,tile.h()-2*pad-if info{l.u(40)}else{0})
}
fn gallery_tick(&mut self){
    let Some(g)=self.gallery.as_mut()else{return;};g.opaque();let mut changed=g.scrub_collect();
    let cursor=if self.viewer||self.music.visible||self.edit.is_some()||self.drag.is_some()||unsafe{key(1)||key(2)}{None}else{g.cursor()};
    let l=self.layout();let grid=self.gallery_grid(l.scale);
    let target=cursor.and_then(|pt|{let g=self.gallery.as_ref()?;let pos=g.hit(&grid,pt)?;let tile=g.tile(&grid,pos)?;let pic=self.gallery_picture(&l,g,tile);if !pic.has(pt.x,pt.y){return None;}let n=*g.indices.get(pos)?;let e=self.t().pane(self.active()).entries.get(n)?;if e.dir||!is_video(&e.path){return None;}Some((e.path.clone(),pt.x,pic))});
    if let Some(g)=self.gallery.as_mut(){changed|=match target{Some((path,x,pic))=>g.scrub_at(&path,x,pic),None=>g.clear_scrub()};}
    if changed&&!self.viewer&&!self.music.visible{unsafe{InvalidateRect(self.hwnd,null(),0);}}
}
fn gallery_prepare_selection(&mut self){
    let i=self.active();let filter=self.gallery.as_ref().map_or(MediaFilter::All,|g|g.filter);
    let p=self.tm().pane_mut(i);retain_gallery_selection(p);let entries=&p.entries;p.selection.retain(|&n|entries.get(n).is_some_and(|e|filter.accepts(&e.path)));
    if !p.cursor.is_some_and(|n|p.selection.contains(&n)){p.cursor=p.selection.iter().next().copied();}
    if let Some(g)=self.gallery.as_mut(){g.clear_scrub();}
}
fn gallery_context(&mut self,pt:Point){
    let l=self.layout();let grid=self.gallery_grid(l.scale);if !grid.area.has(pt.x,pt.y){return;}
    let hit=self.gallery.as_ref().and_then(|g|g.hit(&grid,pt).and_then(|pos|g.indices.get(pos).copied()));let i=self.active();self.focus=i;
    let p=self.tm().pane_mut(i);if let Some(n)=hit{if !p.selection.contains(&n){p.select(n,false,false);}else{p.cursor=Some(n);}}else{p.selection.clear();p.cursor=None;p.anchor=None;}
    self.gallery_prepare_selection();self.redraw();let mut screen=pt;
    let cmd=unsafe{ClientToScreen(self.hwnd,&mut screen);let m=CreatePopupMenu();if m==0{return;}
        let selected=!self.t().pane(i).selection.is_empty();let one=self.t().pane(i).selection.len()==1;
        for (id,label,enabled) in [(1,"Open\tEnter",one),(23,"Open with...",self.can_open_with(i)),(21,"Properties\tCtrl+Enter",selected),(22,"Compress to ZIP file",selected),(2,"Copy\tCtrl+C",selected),(3,"Cut\tCtrl+X",selected),(4,"Paste\tCtrl+V",true),(6,"Delete\tDel",selected),(16,"Delete permanently\tShift+Del",selected),(8,"Refresh\tCtrl+R",true)]{AppendMenuW(m,if enabled{0}else{1},id,wide(label).as_ptr());}
        let cmd=TrackPopupMenu(m,0x100|2,screen.x,screen.y,0,self.hwnd,null());DestroyMenu(m);cmd};
    match cmd{1=>self.viewer_toggle(),23=>self.open_with(i),21=>self.properties(i),22=>self.compress_zip(i),2=>self.copy(false),3=>self.copy(true),4=>self.paste(),6=>self.delete(false),16=>self.delete(true),8=>self.refresh(),_=>{}}
}

fn gallery_scroll(&mut self,delta:i32){let l=self.layout();let grid=self.gallery_grid(l.scale);if let Some(g)=self.gallery.as_mut(){g.wheel(&grid,delta);}self.redraw();}
unsafe fn draw_gallery(&self,dc:H,l:&Layout){
    let r=self.gallery_rect();let grid=self.gallery_grid(l.scale);let u=|n|l.u(n);fill(dc,r,LINE);fill(dc,Rect::new(r.left+1,r.top+1,r.w()-2,r.h()-2),PANEL);
    text(dc,"Gallery",Rect::new(r.left+u(8),r.top,u(105),u(HEADER)),TXT,0x8024);
    let Some(g)=self.gallery.as_ref()else{return;};
    if let Some(rects)=self.gallery_header(l){
        text(dc,&format!("{} items",g.indices.len()),Rect::new(r.left+u(110),r.top,r.w()-u(545),u(HEADER)),DIM,0x8024);
        for (j,label) in ["All","Photos","Videos","S","M","L","Masonry","Info"].iter().enumerate(){let active=match j{0=>g.filter==MediaFilter::All,1=>g.filter==MediaFilter::Photos,2=>g.filter==MediaFilter::Videos,3=>g.size==TileSize::Small,4=>g.size==TileSize::Medium,5=>g.size==TileSize::Large,6=>g.masonry,_=>g.captions};fill(dc,rects[j],if active{SEL}else{0x161616});text(dc,label,rects[j],if active{CYAN}else{DIM},0x25);}
    }else{text(dc,&format!("{} · +/- size · M layout · I info",g.indices.len()),Rect::new(r.left+u(110),r.top,r.w()-u(118),u(HEADER)),CYAN,0x8026);}
    let p=self.t().pane(self.active());
    if g.indices.is_empty(){text(dc,"No images or videos",grid.area,DIM,0x25);return;}
    let saved=SaveDC(dc);if saved==0{return;}IntersectClipRect(dc,grid.area.left,grid.area.top,grid.area.right,grid.area.bottom);
    for pos in g.visible(&grid){
        let Some(&index)=g.indices.get(pos)else{continue;};let Some(e)=p.entries.get(index)else{continue;};let Some(tile)=g.tile(&grid,pos)else{continue;};if tile.w()<2||tile.h()<2{continue;}
        let selected=p.selection.contains(&index);fill(dc,tile,if selected{CYAN}else{LINE});
        fill(dc,Rect::new(tile.left+1,tile.top+1,tile.w()-2,tile.h()-2),0x121212);
        let info=!g.masonry||g.captions;let pic=self.gallery_picture(l,g,tile);
        let scrub=g.scrub_frame(&e.path);let bitmap=scrub.filter(|&(b,_,_)|b!=0).map(|(b,_,_)|b).or_else(||g.bitmap(&e.path));
        match bitmap{Some(b) if b!=0=>draw_bitmap(dc,b,pic,true),Some(_)=>text(dc,if is_video(&e.path){"VIDEO"}else{"IMAGE"},pic,DIM,0x25),None=>text(dc,"…",pic,DIM,0x25)}
        if let Some((b,t,d))=scrub{if pic.w()>=u(75)&&pic.h()>=u(35){let label=if b==0{"Preview unavailable".to_string()}else{let clock=|s:f64|{let n=s.max(0.0) as u64;format!("{:02}:{:02}",n/60,n%60)};format!("{} / {}",clock(t),clock(d))};let h=u(22);let q=Rect::new(pic.left,pic.bottom-h,pic.w(),h);fill(dc,q,0x0e0e0e);text(dc,&label,q,TXT,0x25);if b!=0&&d>0.0{let w=(pic.w() as f64*(t/d).clamp(0.0,1.0)) as i32;fill(dc,Rect::new(pic.left,pic.bottom-u(3),w,u(3)),CYAN);}}}
        if info{let footer=Rect::new(tile.left+1,tile.bottom-u(43),tile.w()-2,u(42));fill(dc,footer,if selected{SEL}else{0x161616});
        text(dc,&e.name,Rect::new(tile.left+u(6),tile.bottom-u(42),tile.w()-u(12),u(21)),if selected{SEL_TXT}else{TXT},0x8024);
        let ext=e.path.extension().map(|x|x.to_string_lossy().to_ascii_uppercase()).unwrap_or_default();
        text(dc,&format!("{} · {}",ext,human_size(e.bytes)),Rect::new(tile.left+u(6),tile.bottom-u(21),tile.w()-u(12),u(19)),DIM,0x8024);}
        if is_video(&e.path)&&pic.w()>=u(60)&&pic.h()>=u(28){let badge=Rect::new(pic.right-u(55),pic.top+u(4),u(51),u(21));fill(dc,badge,0x161616);text(dc,"VIDEO",badge,CYAN,0x25);}
    }
    RestoreDC(dc,saved);if let Some(bar)=self.vertical_bar(l,ScrollTarget::Gallery){bar.draw(dc);}
}
fn viewer_toggle(&mut self){if !self.viewer{if let Some(path)=self.music_selected(){self.select_player(false);self.music.start_path(path);self.show_music(true);return;}}if self.text_view.dragging{self.text_view.dragging=false;unsafe{ReleaseCapture();}}if self.viewer{self.video.take();self.video_path=None;self.video_error=None;self.viewer=false;}else{let Some(path)=self.t().pane(self.active()).current().filter(|e|!e.dir).map(|e|e.path.clone())else{return;};if !is_image(&path)&&!is_text(&path)&&!is_video(&path){return;}self.viewer=true;self.tab_preview=None;self.video_error=None;}self.wanted=None;self.image_surface.take();self.preview=None;unsafe{SetFocus(self.hwnd);}self.redraw();}
fn open_video(&mut self,path:&Path,r:Rect){self.video.take();let silent=!self.viewer;self.video_path=Some((path.to_path_buf(),silent));if !silent{self.local_player().suspend_for_video();}self.video_error=None;match unsafe{Video::open_mode(self.hwnd,self.inst,path,r,silent)}{Ok(v)=>{if !silent{unsafe{v.audio(self.volume,self.muted);}}self.video=Some(v);},Err(e)=>self.video_error=Some(e)}}
fn sync_media(&mut self){
 let allowed=!self.music.visible&&(self.viewer||(self.preview_slot().is_some()&&!self.music_inline()&&self.gallery.is_none()));
 let path=if allowed{self.t().pane(self.active()).current().filter(|e|!e.dir).map(|e|e.path.clone())}else{None};
 let wanted=path.as_ref().filter(|p|is_video(p)).and_then(|p|{if archive::location(p).is_some(){self.preview.as_ref().filter(|v|v.path.as_path()==p.as_path()).and_then(|v|v.materialized.clone())}else{Some(p.clone())}}).map(|p|(p,!self.viewer));
 if wanted!=self.video_path{self.video.take();self.video_path=None;self.video_error=None;if let Some((p,_))=wanted{let r=self.video_rect();self.open_video(&p,r);}}
 let covered=self.tab_preview.is_some();
 if let Some(v)=&self.video{unsafe{if covered{v.hide_surface();}else{v.resize(self.video_rect());}}}
 let bmp=path.as_ref().filter(|p|is_image(p)).and_then(|path|self.preview.as_ref().filter(|p|&p.path==path)).map(|p|p.bmp).unwrap_or(0);
 if bmp==0{self.image_surface.take();}else{
  if self.image_surface.as_ref().map_or(true,|s|s.bitmap()!=bmp){self.image_surface.take();self.image_surface=unsafe{Surface::new(self.hwnd,self.inst,bmp,false)}.ok();}
  if let Some(s)=&self.image_surface{unsafe{if covered{s.hide();}else{s.place(self.image_rect());}}}
 }
}
fn preview_media_rect(&self)->Rect{let l=self.layout();let Some(i)=self.preview_slot()else{return Rect::default();};let r=l.pane(i);let x=r.left+l.u(7);let y=r.top+l.u(HEADER+4);Rect::new(x,y,r.w()-l.u(14),(r.bottom-l.u(56)-y).max(0))}
fn image_rect(&self)->Rect{if !self.viewer{return self.preview_media_rect();}let l=self.layout();let mut r=Rect::default();unsafe{GetClientRect(self.hwnd,&mut r);}Rect::new(r.left+l.u(4),r.top+l.u(4),r.w()-l.u(8),r.h()-l.u(32))}
fn video_step(&mut self,forward:bool){let i=self.active();let l=self.layout();let next={let p=self.t().pane(i);p.cursor.and_then(|pos|aurora_explorer::adjacent_video(&p.entries,pos,forward))};if let Some(n)=next{let p=self.tm().pane_mut(i);p.select(n,false,false);p.keep_visible(l.rows(i));self.wanted=None;self.redraw();}}
fn video_key(&mut self,k:u32)->bool{match k{0x26|0x28=>self.video_step(k==0x28),0x25|0x27=>{if let Some(v)=&self.video{if unsafe{v.seek_relative(if k==0x25{-5}else{5})}{self.video_error=None;}else{self.video_error=Some("Seek unavailable for this stream".into());}}},0x20|0x0d=>{if let Some(v)=&self.video{unsafe{v.toggle();}}},0xbd|0x6d|0xbb|0x6b|0x30|0x60=>{if matches!(k,0x30|0x60){self.muted=!self.muted;}else{self.volume=(self.volume+if matches!(k,0xbd|0x6d){-0.05}else{0.05}).clamp(0.0,1.0);self.muted=false;}if let Some(v)=&self.video{unsafe{v.audio(self.volume,self.muted);}}},_=>return false}unsafe{InvalidateRect(self.hwnd,null(),0);}true}
fn video_rect(&self)->Rect{if !self.viewer{return self.preview_media_rect();}let l=self.layout();let mut r=Rect::default();unsafe{GetClientRect(self.hwnd,&mut r);}Rect::new(r.left+l.u(4),r.top+l.u(4),r.w()-l.u(8),r.h()-l.u(58))}
fn text_visible(&self)->bool{!self.music.visible&&(self.viewer||(self.gallery.is_none()&&self.preview_slot().is_some()&&!self.music_inline()))&&self.tab_preview.is_none()&&self.preview.as_ref().is_some_and(|p|p.page.is_some())}
fn set_panel(&mut self,i:usize){self.search_char=None;if i<2&&self.t().hidden&&i!=self.active()||i==2&&self.layout().side.w()==0{return;}self.focus=i;if i<2&&self.file_slot(i){self.tm().active=i;}self.redraw();}
fn move_panel(&mut self,right:bool){let side=self.layout().side.w()>0;let next=aurora_explorer::focus_neighbor(self.focus,right,side);self.set_panel(next);}
fn bookmark_visible(&mut self){
    let l=self.layout();let rows=BookmarkRows::new(&l,&self.bookmarks);
    if rows.normal_rows>0{if let Some(rank)=normal_bookmarks(&self.bookmarks).position(|i|i==self.bookmark_cursor){
        if rank<self.bookmark_scroll{self.bookmark_scroll=rank;}else if rank>=self.bookmark_scroll.saturating_add(rows.normal_rows){self.bookmark_scroll=rank+1-rows.normal_rows;}
    }}
    self.bookmark_scroll=self.bookmark_scroll.min(rows.max_scroll());
}
fn bookmark_step(&mut self,forward:bool){
    let order=||normal_bookmarks(&self.bookmarks).chain(disk_bookmarks(&self.bookmarks));
    let rank=order().position(|i|i==self.bookmark_cursor).unwrap_or(0);
    let next=if forward{(rank+1).min(self.bookmarks.len().saturating_sub(1))}else{rank.saturating_sub(1)};
    let index=order().nth(next);if let Some(i)=index{self.bookmark_cursor=i;}
    self.bookmark_visible();self.redraw();
}
fn bookmark_hit(&self,l:&Layout,p:Point)->Option<usize>{BookmarkRows::new(l,&self.bookmarks).hit(l,&self.bookmarks,self.bookmark_scroll,p)}
fn select_bookmark(&mut self){if let Some((_,path))=self.bookmarks.get(self.bookmark_cursor){self.navigate(self.active(),path.clone());}}
fn text_click(&mut self,p:Point)->bool{if self.text_visible()&&self.text_rect(&self.layout()).has(p.x,p.y){if !self.viewer{self.focus=self.preview_slot().unwrap_or(self.active());}self.text_view.down(p,unsafe{key(0x10)});unsafe{SetCapture(self.hwnd);InvalidateRect(self.hwnd,null(),0);}return true;}false}
fn text_key(&mut self,k:u32,ctrl:bool)->bool{if !self.text_visible(){return false;}match(k,ctrl){(0x43,true)=>{let s=self.text_view.selected();unsafe{copy_text(self.hwnd,&s);}},(0x41,true)=>self.text_view.all(),(0x21,true)=>self.page_step(false),(0x22,true)=>self.page_step(true),(0x26,false)=>self.text_view.scroll_by(-1),(0x28,false)=>self.text_view.scroll_by(1),(0x21,false)=>self.text_view.page(-1),(0x22,false)=>self.text_view.page(1),(0x24,false)=>self.text_view.end(false),(0x23,false)=>self.text_view.end(true),_=>return false};unsafe{InvalidateRect(self.hwnd,null(),0);}true}
fn viewer_step(&mut self,delta:i32){let i=self.active();let l=self.layout();let p=self.tm().pane_mut(i);let Some(pos)=p.cursor else{return;};let found=adjacent_image(&p.entries,pos,delta>0);if let Some(n)=found{p.select(n,false,false);p.keep_visible(l.rows(i));self.redraw();}}
fn page_step(&mut self,next:bool){let Some(page)=self.preview.as_ref().and_then(|p|p.page.as_ref())else{return;};let offset=if next{if page.next>=page.total{return;}let n=page.next;self.prev_pages.push(self.preview_offset);n}else{let Some(n)=self.prev_pages.pop()else{return;};n};let Some(path)=self.wanted.clone()else{return;};self.preview_offset=offset;self.generation=self.generation.wrapping_add(1);self.image_surface.take();self.preview=None;self.worker.request(self.generation,path,offset,self.viewer);self.redraw();}
fn text_rect(&self,l:&Layout)->Rect{if self.viewer{let mut r=Rect::default();unsafe{GetClientRect(self.hwnd,&mut r);}return Rect::new(r.left+l.u(8),r.top+l.u(5),r.w()-l.u(16),r.h()-l.u(34));}let r=l.pane(self.preview_slot().unwrap_or(1));let u=|n|l.u(n);Rect::new(r.left+u(7),r.top+u(HEADER+4),r.w()-u(14),r.h()-u(HEADER+64))}
unsafe fn sync_text(&mut self){if !self.text_visible(){return;}let l=self.layout();self.ensure_font(l.scale);if self.text_generation!=Some(self.generation){let p=self.preview.as_ref().unwrap();self.text_view.load(&p.path,&p.page.as_ref().unwrap().text);self.text_generation=Some(self.generation);}let (cell,line)=cell_size(self.hwnd,self.font);let r=self.text_rect(&l);self.text_view.configure(r,cell,line,l.scale);}
fn fail(&mut self,s:impl ToString){self.status=s.to_string();unsafe{alert(self.hwnd,&self.status);}self.redraw();}
fn sync_live_watches(&mut self){
    let desired:[Option<WatchPath>;2]=std::array::from_fn(|i|{let t=self.t();if i==1&&t.right.is_none(){return None;}let p=t.pane(i);if p.archived{None}else{Some(WatchPath{key:(t.id,i),path:p.path.clone()})}});
    for (w,p) in self.live.watches.iter_mut().zip(desired){w.set(p);}
}
fn queue_load(&mut self,tab:usize,i:usize,path:PathBuf,kind:LoadKind){
    let t=&self.tab[tab];let p=t.pane(i);let key=(t.id,i);
    if kind==LoadKind::Refresh&&self.live.pending.contains_key(&key){self.live.dirty.insert(key);return;}
    let (column,descending,filter)=if kind==LoadKind::Refresh{(p.column,p.descending,p.filter.clone())}else{(Column::Modified,true,String::new())};
    let folders=p.folders_first;self.live.serial=self.live.serial.wrapping_add(1);let serial=self.live.serial;
    self.live.pending.insert(key,(serial,kind));self.live.dirty.remove(&key);
    self.live.worker.request(LoadJob{key,serial,kind,path,column,descending,folders,filter});
}
fn queue_refresh(&mut self,tab:usize,i:usize){let path=self.tab[tab].pane(i).path.clone();self.queue_load(tab,i,path,LoadKind::Refresh);}
fn live_tick(&mut self){
    // Reuse the existing UI timer. A WM_COPYDATA sender never waits for disk I/O.
    if !self.external_tabs.is_empty()&&self.edit.is_none()&&self.drag.is_none()&&self.range_drag.is_none()&&self.vertical_drag.is_none()&&self.column_drag.is_none()&&self.column_scroll_drag.is_none()&&unsafe{GetCapture()==0&&tab_ipc::enabled(self.hwnd)}{
        let paths=std::mem::take(&mut self.external_tabs);
        if self.viewer{self.viewer_toggle();}
        if self.music.visible{self.show_music(false);}
        for path in paths{self.add_tab_path(path);}
    }
    if let Some(path)=instant_search::take_action(){
        if self.edit.is_some(){self.finish_edit(false);}
        if self.viewer{self.viewer_toggle();}
        if self.music.visible{self.show_music(false);}
        if self.gallery.is_some(){self.toggle_gallery();}
        self.tab_preview=None;self.focus=self.active();self.navigate(self.active(),path);
    }
    // Avoid reindexing a list while an edit, drag or fullscreen viewer owns its indices.
    if self.edit.is_some()||self.viewer||self.drag.is_some()||self.range_drag.is_some()||self.vertical_drag.is_some()||self.column_drag.is_some()||self.column_scroll_drag.is_some()||self.tab_preview.is_some(){return;}
    let mut changed=false;
    let events={let mut e=self.live.events.lock().unwrap();std::mem::take(&mut *e)};
    for event in events.into_iter().flatten(){
        if self.t().id==event.key.0&&(event.key.1==0||self.t().right.is_some())&&self.t().pane(event.key.1).path==event.path{
            self.queue_refresh(self.current,event.key.1);
        }
    }
    while let Ok(done)=self.live.worker.rx.try_recv(){
        if self.live.pending.get(&done.key).map(|x|x.0)!=Some(done.serial){continue;}
        self.live.pending.remove(&done.key);
        let Some(j)=self.tab.iter().position(|t|t.id==done.key.0)else{continue;};let i=done.key.1;
        if i==1&&self.tab[j].right.is_none(){continue;}
        let visible=j==self.current;let gallery=visible&&i==self.active()&&self.gallery.is_some();
        match done.result{
            Ok(loaded)=>{
                let refresh=done.kind==LoadKind::Refresh;
                let old_path=self.tab[j].pane(i).current().map(|e|e.path.clone());
                let old_entry=if visible{self.tab[j].pane(i).current().cloned()}else{None};
                let grid=if gallery{Some(self.gallery_grid(self.layout().scale))}else{None};
                let anchor=if refresh{grid.as_ref().and_then(|g|self.gallery.as_ref().and_then(|v|v.listing_anchor(self.tab[j].pane(i),g)))}else{None};
                let old_gallery=if gallery&&refresh{Some(self.tab[j].pane(i).entries.iter().map(|e|(e.path.clone(),(e.bytes,e.modified,e.dir))).collect::<std::collections::HashMap<_,_>>())}else{None};
                let history=if let LoadKind::History(b)=done.kind{Some(b)}else{None};
                let applied=self.tab[j].pane_mut(i).apply_snapshot(loaded,refresh,history);
                if applied&&visible{
                    if !refresh{self.status.clear();}
                    if i==self.active(){
                        let selected=self.tab[j].pane(i).current();
                        // Preserve an unchanged playing file and preview. Re-request a modified image/text.
                        if old_entry.as_ref()!=selected&&old_path.as_ref()==selected.map(|e|&e.path){self.wanted=None;}
                    }
                    if let (Some(old),Some(grid))=(old_gallery,grid){
                        let now=self.tab[j].pane(i).entries.iter().map(|e|(e.path.clone(),(e.bytes,e.modified,e.dir))).collect::<std::collections::HashMap<_,_>>();
                        let invalid=old.into_iter().filter(|(p,meta)|now.get(p)!=Some(meta)).map(|(p,_)|p).collect();
                        let mut g=self.gallery.take().unwrap();g.listing_changed(&invalid);g.sync(self.current,i,self.tab[j].pane(i),&grid);g.restore_listing_anchor(self.tab[j].pane(i),&grid,anchor);g.sync(self.current,i,self.tab[j].pane(i),&grid);self.gallery=Some(g);
                    }
                }
            }
            Err(e)=>{if done.kind==LoadKind::Refresh{self.tab[j].pane_mut(i).error=e.to_string();}else if visible{self.status=format!("Cannot open folder: {e}");}}
        }
        if visible{changed=true;}
        if self.live.dirty.remove(&done.key){self.queue_refresh(j,i);}
    }
    if changed{self.redraw();}
}
fn navigate(&mut self,i:usize,p:PathBuf){self.search_char=None;let p=if p.is_absolute(){p}else{self.t().pane(i).path.join(p)};self.queue_load(self.current,i,p,LoadKind::Navigate);self.redraw();}
fn go_up(&mut self,i:usize){if let Some(p)=self.t().pane(i).path.parent().map(Path::to_path_buf){self.navigate(i,p);}else if self.tm().pane_mut(i).clear_filter(){self.redraw();}}
fn history(&mut self,i:usize,back:bool){let pane=self.t().pane(i);if let Some(p)=(if back{pane.back.last()}else{pane.forward.last()}).cloned(){self.queue_load(self.current,i,p,LoadKind::History(back));self.redraw();}}
fn refresh(&mut self){self.disk_cache=[None,None];archive::invalidate();if let Some(g)=self.gallery.as_mut(){g.invalidate();}self.wanted=None;self.image_surface.take();self.preview=None;self.queue_refresh(self.current,0);if self.t().right.is_some(){self.queue_refresh(self.current,1);}self.redraw();}
fn open(&mut self,i:usize){if let Some(e)=self.t().pane(i).current().cloned(){if e.dir{self.navigate(i,e.path);}else if self.t().pane(i).archived{match archive::materialize(&e.path){Ok(path)=>unsafe{shell_open(self.hwnd,&path);},Err(e)=>self.fail(e)}}else if archive::supported(&e.path){self.navigate(i,e.path);}else if is_audio(&e.path){self.select_player(false);self.music.start_path(e.path);self.show_music(true);}else{unsafe{shell_open(self.hwnd,&e.path);}}}}
fn switch_split(&mut self){self.gallery=None;let create=!self.t().split&&self.t().right.is_none();if create{let path=self.t().left.path.clone();self.tm().right=Some(Pane::empty(path));}self.tm().toggle_split();self.focus=self.active();if create{self.queue_refresh(self.current,1);}self.redraw();}
fn toggle_extra(&mut self){self.gallery=None;let t=self.tm();t.hidden=!t.hidden;if !t.split{t.previous_active=t.active;}self.focus=self.active();self.redraw();}
fn toggle_preview(&mut self){self.toggle_side(PreviewMode::Files);}
fn toggle_folders(&mut self,i:usize){let rows=self.layout().rows(i);let pane=self.tm().pane_mut(i);pane.toggle_folders_first();pane.keep_visible(rows);self.redraw();}
fn browser_history(&mut self,back:bool)->bool{if self.viewer||self.music.visible||self.gallery.is_some()||self.edit.is_some()||self.tab_preview.is_some()||self.drag.is_some(){return false;}self.history(self.active(),back);true}
fn add_bookmark(&mut self){if self.t().pane(self.active()).archived{self.fail("Bookmarks inside archives are not supported");return;}let pane=self.t().pane(self.active());let path=pane.current().filter(|e|e.dir&&pane.cursor.is_some_and(|n|pane.selection.contains(&n))).map(|e|e.path.clone()).unwrap_or_else(||pane.path.clone());if let Some(j)=self.bookmarks.iter().position(|(_,p)|p==&path){self.bookmark_cursor=j;}else{let name=path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();let pos=self.bookmarks.iter().position(|(_,p)|p.parent().is_none()).unwrap_or(self.bookmarks.len());let mut next=self.bookmarks.clone();next.insert(pos,(name,path));if let Err(e)=save_bookmarks(&next){self.fail(e);return;}self.bookmarks=next;self.bookmark_cursor=pos;}self.sidebar=true;self.bookmark_visible();self.redraw();}
fn remove_bookmark(&mut self){if self.bookmark_cursor>=self.bookmarks.len(){return;}let mut next=self.bookmarks.clone();next.remove(self.bookmark_cursor);if let Err(e)=save_bookmarks(&next){self.fail(e);return;}self.bookmarks=next;self.bookmark_cursor=self.bookmark_cursor.min(self.bookmarks.len().saturating_sub(1));self.bookmark_visible();self.redraw();}
fn add_tab(&mut self){if self.tab.len()+self.external_tabs.len()>=64{return;}let t=self.t();let p=t.pane(t.active).path.clone();self.add_tab_path(p);}
fn add_tab_path(&mut self,p:PathBuf){if self.tab.len()>=64{return;}self.gallery=None;self.tab_preview=None;self.search_char=None;self.tab.push(Tab{id:next_tab_id(),left:Pane::empty(p),right:None,split:false,hidden:false,split_restore_hidden:false,active:0,previous_active:0,preview_mode:PreviewMode::Files});self.current=self.tab.len()-1;self.focus=0;self.queue_refresh(self.current,0);self.redraw();}
fn close_tab(&mut self){self.gallery=None;if self.tab.len()>1{let id=self.t().id;self.live.forget(id);self.tab.remove(self.current);self.current=self.current.min(self.tab.len()-1);self.focus=self.t().active;self.redraw();}else{unsafe{PostMessageW(self.hwnd,0x10,0,0);}}}
fn select_tab(&mut self,i:usize){self.search_char=None;if i<self.tab.len(){if i!=self.current{self.gallery=None;}self.current=i;self.focus=self.t().active;self.tab_preview=None;self.redraw();}}
fn tab_cycle(&mut self,back:bool){let n=self.tab.len();if n>1{let p=self.tab_preview.unwrap_or(self.current);self.tab_preview=Some(if back{(p+n-1)%n}else{(p+1)%n});self.sync_media();unsafe{self.sync_text();InvalidateRect(self.hwnd,null(),0);}}}
fn ensure_font(&mut self,dpi:i32){if self.font_dpi!=dpi||self.font==0{unsafe{let new=choose_font(dpi);if new!=0{if let Some(e)=&self.edit{SendMessageW(e.hwnd,0x30,new as usize,1);}if self.font!=0{DeleteObject(self.font);}self.font=new;}self.font_dpi=dpi;}}}
fn update_disk_meters(&mut self,l:&Layout){
    let rows=BookmarkRows::new(l,&self.bookmarks);
    let mut needed=[false;2];
    for j in disk_bookmarks(&self.bookmarks).take(rows.disk_rows){if let Some(i)=disk_slot(&self.bookmarks[j].1){needed[i]=true;}}
    if !needed.iter().any(|&v|v){return;}
    if self.disk_font_dpi!=l.scale{
        unsafe{let new=choose_font((l.scale*12+LIST_FONT_DEFAULT/2)/LIST_FONT_DEFAULT);if self.disk_font!=0{DeleteObject(self.disk_font);}self.disk_font=new;}
        self.disk_font_dpi=l.scale;
    }
    for (i,&visible) in needed.iter().enumerate(){
        if visible&&self.disk_cache[i].as_ref().map_or(true,|(t,_)|t.elapsed()>=std::time::Duration::from_secs(10)){
            self.disk_cache[i]=Some((std::time::Instant::now(),read_disk(i)));
        }
    }
}
fn ensure_list_font(&mut self,dpi:i32){
    let key=(dpi,self.list_font_size);
    if self.list_font_key==key{return;}
    unsafe{
        let new=if self.list_font_size==LIST_FONT_DEFAULT{0}else{choose_font((dpi*self.list_font_size+LIST_FONT_DEFAULT/2)/LIST_FONT_DEFAULT)};
        if self.list_font!=0{DeleteObject(self.list_font);}
        self.list_font=new;
    }
    self.list_font_key=key;
}
fn change_list_font(&mut self,delta:i32){
    let next=list_font_step(self.list_font_size,delta);
    if next==self.list_font_size{return;}
    let Some(path)=list_font_pref_path()else{self.fail("Font settings directory unavailable");return;};
    if let Err(e)=write_list_font(&path,next){self.fail(format!("Could not save Explorer font size: {e}"));return;}
    self.list_font_size=next;
    let l=self.layout();let rows=[l.rows(0),l.rows(1)];
    for t in &mut self.tab{
        t.left.scroll=t.left.scroll.min(t.left.entries.len().saturating_sub(rows[0]));
        if let Some(p)=t.right.as_mut(){p.scroll=p.scroll.min(p.entries.len().saturating_sub(rows[1]));}
    }
    self.redraw();
}
fn begin_edit(&mut self,k:EditKind){if self.edit.is_some(){return;}if matches!(k,EditKind::Rename(i)|EditKind::NewFolder(i) if self.t().pane(i).archived){self.fail("Archive is read-only");return;}let l=self.layout();let (i,value)=match k{EditKind::Path(i)=>(i,self.t().pane(i).path.to_string_lossy().into_owned()),EditKind::Rename(i)=>{let p=self.t().pane(i);if p.selection.len()!=1{return;}let Some(e)=p.current()else{return;};if !p.selected().contains(&e.path){return;}(i,e.name.clone())},EditKind::NewFolder(i)=>(i,"New folder".into()),EditKind::Filter(i)=>(i,self.t().pane(i).filter.clone()),EditKind::MusicFilter=>(self.active(),self.music.query.clone())};let r=if matches!(k,EditKind::MusicFilter){Music::search_rect(self.music_rect(),l.scale)}else{l.path(i)};self.ensure_font(l.scale);unsafe{let h=CreateWindowExW(0,wide("EDIT").as_ptr(),wide(&value).as_ptr(),0x40000080,r.left,r.top,r.w(),r.h(),self.hwnd,101,self.inst,null_mut());if h==0{return;}if !crate::edit_theme::attach(h){DestroyWindow(h);self.status="Cannot initialize themed input".into();self.redraw();return;}SendMessageW(h,0x30,self.font as usize,1);SendMessageW(h,0x00b1,0,-1);self.edit=Some(Edit{hwnd:h,kind:k});ShowWindow(h,5);SetFocus(h);InvalidateRect(h,null(),0);UpdateWindow(h);}}
fn edit_value(h:H)->String{unsafe{let len=GetWindowTextLengthW(h).clamp(0,32767);let mut b=vec![0u16;len as usize+1];let n=GetWindowTextW(h,b.as_mut_ptr(),len+1).max(0);b.truncate(n as usize);String::from_utf16_lossy(&b)}}
fn sync_filter_edit(&mut self){
    let Some(e)=self.edit.as_ref()else{return;};if matches!(e.kind,EditKind::MusicFilter){let value=Self::edit_value(e.hwnd);self.music.set_query(value);self.redraw();return;}let EditKind::Filter(i)=e.kind else{return;};
    let value=Self::edit_value(e.hwnd);
    if self.tm().pane_mut(i).set_filter(&value){self.search_char=None;self.redraw();}
}
fn start_filter(&mut self){
    let i=self.active();self.focus=i;self.search_char=None;self.redraw();self.begin_edit(EditKind::Filter(i));
}
fn filter_to_list(&mut self,k:u32){
    let Some(e)=self.edit.as_ref()else{return;};let EditKind::Filter(i)=e.kind else{return;};
    self.finish_edit(true);self.focus=i;let rows=self.layout().rows(i);let p=self.tm().pane_mut(i);
    if p.cursor.is_none(){if !p.entries.is_empty(){let n=if k==0x26{p.entries.len()-1}else{0};p.select(n,false,false);}}
    else if k==0x26||k==0x28{p.step(if k==0x26{-1}else{1},false);}
    p.keep_visible(rows);self.redraw();
}
fn finish_edit(&mut self,apply:bool){let Some(e)=self.edit.take()else{return;};let value=Self::edit_value(e.hwnd);unsafe{DestroyWindow(e.hwnd);SetFocus(self.hwnd);}if matches!(e.kind,EditKind::MusicFilter){self.music.set_query(if apply{value}else{String::new()});self.redraw();return;}if let EditKind::Filter(i)=e.kind{if apply{self.tm().pane_mut(i).set_filter(&value);}else{self.tm().pane_mut(i).clear_filter();}self.search_char=None;self.redraw();return;}if !apply{self.redraw();return;}match e.kind{EditKind::Path(i)=>{if !value.is_empty(){self.navigate(i,PathBuf::from(value));}},EditKind::Rename(i)=>{if self.file_queue.busy(){self.fail("Finish queued operations before renaming files");return;}if !valid_name(&value){self.fail("Invalid Windows file name");return;}let Some(old)=self.t().pane(i).current().map(|e|e.path.clone())else{return;};let target=self.t().pane(i).path.join(&value);if old==target{return;}if target.exists(){self.fail("A file with this name already exists.");return;}let rc=unsafe{shell_op(self.hwnd,4,&[old],Some(&target))};self.refresh();if let Err(e)=rc{self.fail(e);}},EditKind::NewFolder(i)=>{if !valid_name(&value){self.fail("Invalid Windows folder name");return;}let dest=self.t().pane(i).path.join(value);if let Err(e)=fs::create_dir(dest){self.fail(e);}self.refresh();},EditKind::Filter(_)|EditKind::MusicFilter=>unreachable!()}}
fn copy(&mut self,cut:bool){self.archive_copy=None;let archived=self.t().pane(self.active()).archived;if archived&&cut{self.fail("Archive is read-only; use Copy");return;}let paths=self.t().pane(self.active()).selected();if paths.is_empty(){return;}if archived{let (tx,rx)=mpsc::sync_channel(1);let hwnd=self.hwnd;self.archive_copy=Some((unsafe{GetClipboardSequenceNumber()},rx));self.status=format!("Preparing {} archive item(s) for Copy…",paths.len());thread::spawn(move||{let result=archive::materialize_many(&paths).map_err(|e|e.to_string());if tx.send(result).is_ok(){unsafe{PostMessageW(hwnd,WM_ARCHIVE_COPY,0,0);}}});self.redraw();return;}self.copy_paths(paths,cut);}
fn copy_paths(&mut self,paths:Vec<PathBuf>,cut:bool){match unsafe{clip_write(self.hwnd,&paths,cut)}{Ok(())=>{self.status=format!("{} item(s) {}",paths.len(),if cut{"cut"}else{"copied"});self.redraw();},Err(e)=>self.fail(e)}}
fn finish_archive_copy(&mut self){let Some((seq,rx))=self.archive_copy.take()else{return;};match rx.try_recv(){Ok(Ok(paths))=>{if unsafe{GetClipboardSequenceNumber()}==seq{self.copy_paths(paths,false);}else{self.status="Archive copy cancelled: clipboard changed".into();self.redraw();}},Ok(Err(e))=>self.fail(e),Err(mpsc::TryRecvError::Empty)=>self.archive_copy=Some((seq,rx)),Err(mpsc::TryRecvError::Disconnected)=>self.fail("Archive copy worker stopped")}}

fn enqueue_file(&mut self,mut task:FileTask)->bool{
 if task.paths.is_empty(){return false;}
 if self.file_queue.pending.len()>=64{self.fail("File operation queue is full");return false;}
 if task.clip().is_some_and(|seq|self.file_queue.duplicate_cut(seq)){self.status="This Cut operation is already queued".into();self.redraw();return false;}
 // Snapshot top-level identities so a queued move cannot silently target a replacement item.
 if let FileTaskKind::Transfer{dest,moving:true,..}=&task.kind{
  for path in task.paths.iter().chain(std::iter::once(dest)){let Some(id)=queue_identity(path)else{self.fail("Cannot identify queued move source or destination");return false;};task.identities.push((path.clone(),id));}
 }
 self.file_queue.pending.push_back(task);self.file_queue.hidden=false;self.file_queue.start();self.status="File operation queued · Ctrl+Shift+J".into();self.redraw();true
}
fn operation(&mut self,paths:Vec<PathBuf>,dest:PathBuf,moving:bool)->bool{self.enqueue_file(FileTask{paths,kind:FileTaskKind::Transfer{dest,moving,clip:None},identities:vec![]})}
fn paste(&mut self){if self.archive_copy.is_some(){self.status="Archive copy still preparing; paste when copied".into();self.redraw();return;}if self.t().pane(self.active()).archived{self.fail("Archive is read-only");return;}let (paths,cut,seq)=unsafe{clip_read(self.hwnd)};if paths.is_empty(){self.status="No files in clipboard".into();self.redraw();return;}let dest=self.t().pane(self.active()).path.clone();self.enqueue_file(FileTask{paths,kind:FileTaskKind::Transfer{dest,moving:cut,clip:cut.then_some(seq)},identities:vec![]});}
fn file_queue_tick(&mut self){
 // Let the current mouse/keyboard edit finish before raising a conflict.
 if self.edit.is_some()||self.drag.is_some()||self.range_drag.is_some()||self.vertical_drag.is_some()||self.column_drag.is_some()||self.column_scroll_drag.is_some()||self.tab_preview.is_some(){return;}
 self.file_queue.start();
 let event=match self.file_queue.active.as_ref(){Some(a)=>match a.rx.try_recv(){Ok(e)=>Some(e),Err(mpsc::TryRecvError::Empty)=>None,Err(mpsc::TryRecvError::Disconnected)=>Some(FileEvent::Finished(Err("File worker stopped".into()),false))},None=>None};
 match event{
  Some(FileEvent::Conflict(kind,message,reply))=>{
   let cancel=self.file_queue.active.as_ref().is_none_or(|a|a.control.canceled());
   let decision=if cancel{crate::dialog::ConflictDecision{choice:crate::dialog::ConflictChoice::Cancel,apply_all:false}}else{unsafe{crate::dialog::resolve_conflict(self.hwnd,kind,&message)}};
   let _=reply.send(decision);
  },
  Some(FileEvent::Finished(result,complete))=>{
   if let Some(a)=self.file_queue.active.take(){if complete{if let Some(seq)=a.clip{unsafe{clip_clear_if(self.hwnd,seq);}}}}
   let (message,error)=match result{Ok(s)=>(s,false),Err(s)=>(s,true)};self.file_queue.last=message.clone();self.status=message.clone();
   // Refresh only real panes currently visible; other tabs reload when selected.
   archive::invalidate();self.queue_refresh(self.current,0);if self.t().right.is_some(){self.queue_refresh(self.current,1);}self.redraw();
   if error&&!message.starts_with("Operation canceled")&&message!="ZIP canceled"{unsafe{alert(self.hwnd,&message);}}
   self.file_queue.start();
  },None=>{}
 }
 if self.file_queue.busy()&&!self.file_queue.hidden{let r=self.file_queue_rect();unsafe{InvalidateRect(self.hwnd,&r,0);}}
}
fn file_queue_rect(&self)->Rect{let mut r=Rect::default();unsafe{GetClientRect(self.hwnd,&mut r);}let l=self.layout();let w=l.u(390).min((r.w()-l.u(20)).max(1));Rect::new(r.right-w-l.u(10),(r.bottom-l.u(102)).max(0),w,l.u(58))}
unsafe fn draw_file_queue(&self,dc:H){
 if self.file_queue.hidden{return;}let Some(a)=&self.file_queue.active else{return;};let r=self.file_queue_rect();let l=self.layout();let u=|n|l.u(n);let p=a.control.snapshot();
 fill(dc,r,LINE);fill(dc,Rect::new(r.left+1,r.top+1,r.w()-2,r.h()-2),BG);
 let phase=if a.control.canceled(){"Canceling"}else if a.control.paused(){"Paused"}else if a.zip{"Compressing"}else{"Running"};
 text(dc,&format!("{phase} · {} queued · Ctrl+Shift+J",self.file_queue.pending.len()),Rect::new(r.left+u(8),r.top,r.w()-u(16),u(24)),CYAN,0x8024);
 let detail=if p.total>0{let percent=(p.done.min(p.total) as f64/p.total as f64*100.0) as u32;let eta=if p.speed>0.0{format!(" · ~{}s",((p.total.saturating_sub(p.done) as f64/p.speed).ceil() as u64).min(999999))}else{String::new()};format!("{percent}% · {}/s{eta} · {}",human_size(p.speed as u64),p.name)}else if p.items>0{format!("{}/{} · {}",p.item,p.items,p.name)}else{a.label.clone()};
 text(dc,&detail,Rect::new(r.left+u(8),r.top+u(24),r.w()-u(16),u(25)),TXT,0x8024);
 let bar=Rect::new(r.left+u(8),r.bottom-u(7),r.w()-u(16),u(3));fill(dc,bar,LINE);if p.total>0{fill(dc,Rect::new(bar.left,bar.top,(bar.w() as f64*(p.done.min(p.total) as f64/p.total as f64))as i32,bar.h()),CYAN);}
}
fn file_queue_menu(&mut self){
 let mut entries=Vec::new();use crate::dialog::MenuEntry;
 let mut add=|id,label:String,enabled|entries.push(MenuEntry{id,label,enabled,checked:false});
 if let Some(a)=&self.file_queue.active{add(0,a.label.clone(),false);add(1,if a.control.paused(){"Resume".into()}else{"Pause".into()},!a.zip&&!a.control.canceled());add(2,"Cancel current operation".into(),!a.control.canceled());}
 add(3,"Cancel all operations".into(),self.file_queue.busy());
 add(4,if self.file_queue.hidden{"Show progress".into()}else{"Hide progress".into()},self.file_queue.busy());
 for (i,t) in self.file_queue.pending.iter().enumerate(){add(100+i as i32,format!("Remove queued: {}",t.label()),true);}
 if !self.file_queue.last.is_empty(){add(0,self.file_queue.last.clone(),false);}
 if !self.file_queue.busy()&&self.file_queue.last.is_empty(){add(0,"No file operations".into(),false);}
 let r=self.file_queue_rect();let mut point=Point{x:r.left,y:r.top};let id=unsafe{ClientToScreen(self.hwnd,&mut point);crate::dialog::show_menu(self.hwnd,entries,point)};
 match id{1=>{if let Some(a)=&self.file_queue.active{if !a.zip{a.control.toggle_pause();}}},2=>{if let Some(a)=&self.file_queue.active{a.control.cancel();}},3=>self.file_queue.cancel_all(),4=>self.file_queue.hidden=!self.file_queue.hidden,n if n>=100=>{let _=self.file_queue.pending.remove((n-100)as usize);},_=>{}}
 self.redraw();
}
fn delete(&mut self,permanent:bool){if self.file_queue.busy(){self.fail("Finish queued operations before deleting files");return;}if self.t().pane(self.active()).archived{self.fail("Archive is read-only");return;}let paths=self.t().pane(self.active()).selected();if paths.is_empty(){return;}let mut names=paths.iter().take(3).map(|p|p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n");if paths.len()>3{names.push_str(&format!("\n... and {} more",paths.len()-3));}let question=if permanent{format!("Permanently delete {} selected item(s)?\n\n{}\n\nThese items will NOT go to the Recycle Bin. This operation cannot be undone through the Recycle Bin.",paths.len(),names)}else{format!("Delete {} selected item(s)?\n\n{}\n\nWindows will use the Recycle Bin when available. Some locations may require permanent deletion.",paths.len(),names)};if !unsafe{crate::dialog::confirm_delete(self.hwnd,&question,permanent)}{return;}let r=unsafe{shell_delete(self.hwnd,&paths,permanent)};self.refresh();if let Err(e)=r{if e.starts_with("Operation canceled;"){self.status=e;self.redraw();}else{self.fail(e);}}}
fn keydown(&mut self,k:u32)->bool{let ctrl=unsafe{key(0x11)};let shift=unsafe{key(0x10)};let alt=unsafe{key(0x12)};
    if k==0x46&&ctrl&&shift&&!alt&&!self.viewer&&!self.music.visible&&self.edit.is_none(){
        let p=self.t().pane(self.active());if p.archived{self.fail("Recursive search is unavailable inside archives");return true;}
        let root=p.path.clone();if let Err(e)=unsafe{instant_search::show(self.hwnd,root)}{self.fail(e);}return true;
    }if k==0x4a&&ctrl&&shift&&!alt{self.file_queue_menu();return true;}if k==0x47&&!ctrl&&!alt&&!shift&&self.gg_key(){return true;}self.gg_pending=None;let i=self.active();if k==0x0d&&ctrl&&!alt&&!shift&&!self.viewer&&!self.music.visible&&self.edit.is_none()&&self.gallery.is_none()&&self.focus<2&&self.file_slot(self.focus){self.properties(self.focus);return true;}if !self.viewer&&!shift&&k==0x47&&((alt&&!ctrl)||(ctrl&&!alt)){self.toggle_gallery();return true;}if !self.viewer&&!self.music.visible&&self.gallery.is_some(){
    if ctrl&&!alt&&k==0x41{let indices=self.gallery.as_ref().unwrap().indices.clone();let pane=self.tm().pane_mut(i);pane.selection=indices.iter().copied().collect();if !pane.cursor.is_some_and(|n|pane.selection.contains(&n)){pane.cursor=indices.first().copied();}self.redraw();}
    else if ctrl&&!alt&&!shift&&matches!(k,0x43|0x58|0x56|0x52){self.gallery_prepare_selection();match k{0x43=>self.copy(false),0x58=>self.copy(true),0x56=>self.paste(),_=>self.refresh()}}
    else if !ctrl&&!alt&&k==0x2e{self.gallery_prepare_selection();self.delete(shift);}
    else if ctrl&&!alt&&!shift&&k==0x0d{self.gallery_prepare_selection();self.properties(i);}
    else if !ctrl&&!alt{self.gallery_key(k);}return true;}if let Some(action)=player_shortcut(k,ctrl,shift,alt,self.viewer,self.music.visible){match action{PlayerShortcut::Inline=>self.toggle_inline_music(),PlayerShortcut::Full=>self.show_music(!self.music.visible),PlayerShortcut::Add=>{if self.t().pane(i).archived{self.fail("Extract audio before adding it to Player");return true;}let paths=self.t().pane(i).selected();self.select_player(false);self.music.add(paths);self.show_music(true);}}return true;}if self.music.visible{return self.music_key(k,ctrl,shift,alt);}if self.viewer{if k==0x1b{self.viewer_toggle();return true;}if self.text_key(k,ctrl){return true;}if self.t().pane(i).current().is_some_and(|e|is_video(&e.path)){self.video_key(k);return true;}if k==0x20{self.viewer_toggle();return true;}if self.preview.as_ref().is_some_and(|p|is_image(&p.path))||self.t().pane(i).current().is_some_and(|e|is_image(&e.path)){match k{0x25|0x26=>self.viewer_step(-1),0x27|0x28=>self.viewer_step(1),_=>{}}}return true;}if let Some(delta)=list_font_shortcut(k,ctrl,shift,alt,self.focus<2&&self.file_slot(self.focus)&&self.edit.is_none()){self.change_list_font(delta);return true;}if alt&&!ctrl&&!shift&&k==0x57{self.switch_split();return true;}if ctrl&&!alt&&!shift&&k==0x52{self.refresh();return true;}if ctrl&&!alt&&!shift&&k==0x50{self.toggle_preview();return true;}if ctrl&&!alt&&!shift&&k==0x53{self.toggle_folders(i);return true;}if !ctrl&&!alt&&matches!(k,0xa6|0xa7){return self.browser_history(k==0xa6);}if ctrl&&!alt&&k==0x46{self.start_filter();return true;}if !ctrl&&!alt&&k==0x1b&&self.tm().pane_mut(i).clear_filter(){self.search_char=None;self.redraw();return true;}if ctrl&&alt&&!shift&&k==0x45{self.sidebar=true;self.set_panel(2);return true;}if ctrl&&alt&&k==0x57{self.toggle_extra();return true;}if ctrl&&!alt&&matches!(k,0x25|0x27){self.move_panel(k==0x27);return true;}if self.preview_slot()==Some(self.focus){if !ctrl&&!alt&&self.preview.as_ref().is_some_and(|q|q.listing.is_some())&&matches!(k,0x26|0x28|0x21|0x22|0x23|0x24){let n=self.preview.as_ref().and_then(|q|q.listing.as_ref()).map_or(0,|v|v.entries.len());let rows=listing_rows(self.layout().pane(self.focus),self.layout().scale);let max=n.saturating_sub(rows) as i64;let d=match k{0x26=>-1,0x28=>1,0x21=>-(rows as i64),0x22=>rows as i64,0x24=>-max,0x23=>max,_=>0};self.listing_scroll=(self.listing_scroll as i64+d).clamp(0,max)as usize;unsafe{InvalidateRect(self.hwnd,null(),0);}return true;}if self.music_inline()&&((!ctrl&&!alt&&matches!(k,0x20|0x0d|0x25..=0x28|0x21|0x22|0x2e|0xbd|0xbb|0x30|0x6d|0x6b|0x60))||(ctrl&&!alt&&matches!(k,0x41|0x48|0x49))){return self.music_key(k,ctrl,shift,alt);}if self.gallery.is_some()&&!ctrl&&!alt&&self.gallery_key(k){return true;}if self.text_key(k,ctrl){return true;}if !ctrl&&!alt&&matches!(k,0x26|0x28|0x21|0x22|0x24|0x23){return true;}}if self.focus==2&&!ctrl&&!alt{match k{0x26=>{self.bookmark_step(false);return true;},0x28=>{self.bookmark_step(true);return true;},0x0d=>{self.select_bookmark();return true;},0x2e=>{if !shift{self.remove_bookmark();}return true;},0x71|0x20|0x21|0x22|0x24|0x23=>return true,_=>{}}}if !self.file_slot(self.focus)&&((ctrl&&matches!(k,0x43|0x58|0x56|0x41|0x4e|0x4c))||(!ctrl&&!alt&&matches!(k,0x2e|0x71|0x08|0x0d))){return true;}if ctrl&&!alt{match k{0x21=>self.page_step(false),0x22=>self.page_step(true),0x45=>{self.sidebar=!self.sidebar;if !self.sidebar&&self.focus==2{self.focus=self.active();}self.redraw();},0x42=>self.add_bookmark(),0x57=>self.switch_split(),0x44=>self.set_panel(1),0x53 if shift=>self.set_panel(0),0x43=>self.copy(false),0x58=>self.copy(true),0x56=>self.paste(),0x54=>self.add_tab(),0x09=>self.tab_cycle(shift),0x31..=0x39=>self.select_tab((k-0x31) as usize),0x4c=>self.begin_edit(EditKind::Path(i)),0x4e if shift=>self.begin_edit(EditKind::NewFolder(i)),0x51=>self.close_tab(),0x41=>{let p=self.tm().pane_mut(i);p.selection=(0..p.entries.len()).collect();if p.cursor.is_none()&&!p.entries.is_empty(){p.cursor=Some(0);}self.redraw();},_=>return false}return true;}if alt{match k{0x25=>self.history(i,true),0x27=>self.history(i,false),0x26=>self.go_up(i),_=>return false}return true;}if !self.file_slot(self.focus)&&k!=0x20{return false;}let l=self.layout();match k{0x20=>self.viewer_toggle(),0x0d=>self.open(i),0x08=>self.go_up(i),0x2e=>self.delete(shift),0x71=>self.begin_edit(EditKind::Rename(i)),0x26|0x28|0x21|0x22|0x24|0x23=>{let p=self.tm().pane_mut(i);let delta=match k{0x26=>-1,0x28=>1,0x21=>-(l.rows(i) as isize),0x22=>l.rows(i) as isize,0x24=>-(p.entries.len() as isize),_=>p.entries.len() as isize};p.step(delta,shift);p.keep_visible(l.rows(i));self.redraw();},0x1b=>{self.tab_preview=None;self.drag=None;self.range_drag=None;self.tm().pane_mut(i).selection.clear();self.redraw();},_=>return false}true}
fn scroll_focus(&self)->Option<ScrollTarget>{
 if self.edit.is_some()||self.tab_preview.is_some(){return None;}
 if self.music.visible{return (!self.music.eq_page).then_some(ScrollTarget::Music);}
 if self.viewer{return self.text_visible().then_some(ScrollTarget::Text);}
 if self.gallery.is_some(){return Some(ScrollTarget::Gallery);}
 if self.focus==2{return Some(ScrollTarget::Bookmarks);}
 if self.preview_slot()==Some(self.focus){if self.music_inline(){return Some(ScrollTarget::Music);}if self.text_visible(){return Some(ScrollTarget::Text);}if self.preview.as_ref().is_some_and(|p|p.listing.is_some()){return Some(ScrollTarget::Listing);}return None;}
 self.file_slot(self.focus).then_some(ScrollTarget::Files(self.focus))
}
fn set_vertical_scroll(&mut self,target:ScrollTarget,pos:usize){match target{
 ScrollTarget::Files(i)=>self.tm().pane_mut(i).scroll=pos,ScrollTarget::Bookmarks=>self.bookmark_scroll=pos,
 ScrollTarget::Gallery=>{if let Some(g)=self.gallery.as_mut(){g.scroll=pos;g.clear_scrub();}},
 ScrollTarget::Music=>self.music.set_list_scroll(pos),ScrollTarget::Text=>self.text_view.scroll=pos,ScrollTarget::Listing=>self.listing_scroll=pos,_=>return}
 if target==ScrollTarget::Gallery{self.sync_gallery();}unsafe{InvalidateRect(self.hwnd,null(),0);}
}
fn gg_key(&mut self)->bool{let Some(target)=self.scroll_focus()else{self.gg_pending=None;return false;};let now=std::time::Instant::now();if self.gg_pending.take().is_some_and(|(t,tab,old)|tab==self.current&&old==target&&now.duration_since(t)<=std::time::Duration::from_millis(500)){self.set_vertical_scroll(target,0);}else{self.gg_pending=Some((now,self.current,target));}true}
fn vertical_bar(&self,l:&Layout,target:ScrollTarget)->Option<VScroll>{match target{
 ScrollTarget::Files(i)=>{let p=self.t().pane(i);let rows=l.rows(i);VScroll::new(l.data(i),l.scale,rows,p.entries.len().saturating_sub(rows),p.scroll)},
 ScrollTarget::Bookmarks=>{if l.side.w()==0{return None;}let rows=BookmarkRows::new(l,&self.bookmarks);VScroll::new(Rect::new(l.side.left,rows.top,l.side.w()-1,rows.row*rows.normal_rows as i32),l.scale,rows.normal_rows,rows.max_scroll(),self.bookmark_scroll)},
 ScrollTarget::Gallery=>{let g=self.gallery.as_ref()?;let grid=self.gallery_grid(l.scale);let visible=if g.masonry{grid.area.h().max(1) as usize}else{grid.rows};let area=Rect{right:self.gallery_rect().right-1,..grid.area};VScroll::new(area,l.scale,visible,g.max_scroll(&grid),g.scroll)},
 ScrollTarget::Music=>self.music.scrollbar(self.music_rect(),l.scale),ScrollTarget::Text=>self.text_view.scrollbar(l.scale),
 ScrollTarget::Listing=>{let i=self.preview_slot()?;let r=l.pane(i);let rows=listing_rows(r,l.scale);let n=self.preview.as_ref()?.listing.as_ref()?.entries.len();VScroll::new(Rect::new(r.left,r.top+l.u(HEADER+30),r.w()-1,rows as i32*l.u(26)),l.scale,rows,n.saturating_sub(rows),self.listing_scroll)},_=>None}}
fn begin_vertical_scroll(&mut self,p:Point)->bool{
 if self.tab_preview.is_some(){return false;}let l=self.layout();let targets=if self.music.visible{vec![ScrollTarget::Music]}else if self.viewer{if self.text_visible(){vec![ScrollTarget::Text]}else{vec![]}}else if self.gallery.is_some(){vec![ScrollTarget::Gallery]}else{let mut v=vec![ScrollTarget::Bookmarks];for i in 0..2{if self.file_slot(i){v.push(ScrollTarget::Files(i));}}if self.music_inline(){v.push(ScrollTarget::Music);}else if self.text_visible(){v.push(ScrollTarget::Text);}else if self.preview_slot().is_some(){v.push(ScrollTarget::Listing);}v};
 for t in targets{let Some(bar)=self.vertical_bar(&l,t)else{continue;};let Some(offset)=bar.grab(p)else{continue;};match t{ScrollTarget::Files(i)=>{self.focus=i;self.tm().active=i;},ScrollTarget::Bookmarks=>self.focus=2,ScrollTarget::Music|ScrollTarget::Text|ScrollTarget::Listing=>{if !self.viewer&&!self.music.visible{if let Some(i)=self.preview_slot(){self.focus=i;}}},_=>{}}self.vertical_drag=Some((t,offset));unsafe{SetCapture(self.hwnd);}if !bar.thumb.has(p.x,p.y){self.set_vertical_scroll(t,bar.position(p.y,offset));}return true;}false
}
fn move_vertical_scroll(&mut self,p:Point,finished:bool){let Some((t,offset))=self.vertical_drag else{return;};let l=self.layout();match t{ScrollTarget::Volume=>{let a=self.music.slider_drag(self.music_rect(),l.scale,p,false);if let MusicAction::Volume(v)=a{if v!=self.music.lib.volume||self.music.lib.muted{self.music_action(a);}}},ScrollTarget::Seek=>{let a=self.music.slider_drag(self.music_rect(),l.scale,p,true);if finished{self.music.seek_preview=None;self.music_action(a);}else if let MusicAction::Seek(t)=a{self.music.seek_preview=Some(t);unsafe{InvalidateRect(self.hwnd,null(),0);}}},_=>{if let Some(bar)=self.vertical_bar(&l,t){self.set_vertical_scroll(t,bar.position(p.y,offset));}}}}
fn click(&mut self,p:Point,dbl:bool){self.gg_pending=None;if self.file_queue.busy()&&!self.file_queue.hidden&&self.file_queue_rect().has(p.x,p.y){self.file_queue_menu();return;}if self.begin_vertical_scroll(p){return;}if self.music.visible{self.music_click(p,dbl);return;}if (self.viewer||self.gallery.is_none())&&self.text_click(p){return;}if self.viewer{if let Some(v)=&self.video{unsafe{v.toggle();}}return;}let l=self.layout();if self.gallery.is_some(){self.gallery_click(&l,p,dbl);return;}if self.begin_column_drag(p,dbl){return;}if let Some(i)=self.tab_preview{self.select_tab(i);return;}if l.tabs.has(p.x,p.y){let w=l.tab_width(self.tab.len());let i=((p.x-l.tabs.left)/w.max(1)) as usize;if i<self.tab.len(){self.select_tab(i);}return;}if l.side.has(p.x,p.y){self.focus=2;if let Some(j)=self.bookmark_hit(&l,p){self.bookmark_cursor=j;let path=self.bookmarks[j].1.clone();self.navigate(self.active(),path);}self.redraw();return;}let i=if l.left.has(p.x,p.y){0}else if l.right.has(p.x,p.y){1}else{return;};if self.preview_slot()==Some(i){if self.music_inline(){self.focus=i;if p.y<l.pane(i).top+l.u(HEADER)&&p.x>l.pane(i).right-l.u(100){self.switch_split();return;}self.music_click(p,dbl);return;}if self.gallery.is_some(){self.gallery_click(&l,p,dbl);return;}self.focus=i;self.redraw();let r=l.pane(i);if p.y<r.top+l.u(HEADER){if p.x>r.right-l.u(120){self.switch_split();}else if p.x>=r.left+l.u(90)&&p.x<r.left+l.u(198)&&r.w()>=l.u(320){self.page_step(p.x>=r.left+l.u(144));}}else if dbl{self.viewer_toggle();}return;}if !self.file_slot(i){return;}self.focus=i;self.tm().active=i;let r=l.pane(i);if self.begin_column_scroll(&l,i,p){return;}if p.y<r.top+l.u(HEADER){if l.nav(i,0).has(p.x,p.y){self.history(i,true);}else if l.nav(i,1).has(p.x,p.y){self.history(i,false);}else if l.nav(i,2).has(p.x,p.y){self.go_up(i);}else if l.nav(i,3).has(p.x,p.y){if !dbl{self.toggle_folders(i);}}else if i==0&&l.nav(i,4).has(p.x,p.y){if !dbl{self.change_list_font(-1);}}else if i==0&&l.nav(i,5).has(p.x,p.y){if !dbl{self.change_list_font(1);}}else if l.path(i).has(p.x,p.y){let k=if self.t().pane(i).filter.is_empty(){EditKind::Path(i)}else{EditKind::Filter(i)};self.begin_edit(k);}return;}if p.y<r.top+l.u(HEADER)+l.row(i){let c=self.cols(&l,i);if p.x<c[0]||p.x>=c[4]{return;}let col=if p.x<c[1]{Column::Name}else if p.x<c[2]{Column::Kind}else if p.x<c[3]{Column::Size}else{Column::Modified};self.tm().pane_mut(i).sort(col);self.redraw();return;}let ctrl=unsafe{key(0x11)};let shift=unsafe{key(0x10)};if let Some(n)=l.hit(i,p.x,p.y,self.t().pane(i)){if dbl{self.tm().pane_mut(i).select(n,false,false);self.open(i);}else{let pane=self.tm().pane_mut(i);let was_selected=pane.selection.contains(&n);if !ctrl&&!shift&&was_selected{pane.cursor=Some(n);}else{pane.select(n,ctrl,shift);}let selected=pane.selected();if !ctrl&&!shift{if was_selected&&!pane.archived&&!selected.is_empty(){self.drag=Some((i,p,selected));}else{self.range_drag=Some((i,n));}unsafe{SetCapture(self.hwnd);}}self.redraw();}}else{let pane=self.tm().pane_mut(i);pane.selection.clear();pane.cursor=None;if !ctrl&&!shift&&!pane.entries.is_empty(){self.range_drag=Some((i,pane.entries.len()-1));unsafe{SetCapture(self.hwnd);}}self.redraw();}}
fn drop_destination(&self,p:Point)->Option<DropDestination>{
    if self.viewer||self.edit.is_some()||self.tab_preview.is_some(){return None;}
    if self.gallery.is_some(){let pane=self.t().pane(self.active());return (!pane.archived&&self.gallery_rect().has(p.x,p.y)).then(||DropDestination::Folder(pane.path.clone()));}
    if self.music.visible||(self.music_inline()&&self.music_rect().has(p.x,p.y)){return (!self.music.radio_active()).then_some(DropDestination::Music);}
    let l=self.layout();
    if l.tabs.has(p.x,p.y){let i=((p.x-l.tabs.left)/l.tab_width(self.tab.len()).max(1))as usize;let t=self.tab.get(i)?;let pane=t.pane(t.active);return (!pane.archived).then(||DropDestination::Folder(pane.path.clone()));}
    if l.side.has(p.x,p.y){return self.bookmark_hit(&l,p).map(|j|DropDestination::Folder(self.bookmarks[j].1.clone()));}
    if let Some(i)=self.preview_slot(){if l.pane(i).has(p.x,p.y)&&!self.music_inline()&&self.gallery.is_none(){let pane=self.t().pane(self.active());if pane.archived{return None;}return pane.current().filter(|e|e.dir).map(|e|DropDestination::Folder(e.path.clone()));}}
    let i=if l.left.has(p.x,p.y)&&self.file_slot(0){0}else if l.right.has(p.x,p.y)&&self.file_slot(1){1}else{return None;};let pane=self.t().pane(i);if pane.archived{return None;}
    let dir=l.hit(i,p.x,p.y,pane).and_then(|j|pane.entries.get(j)).filter(|e|e.dir).map(|e|e.path.clone()).unwrap_or_else(||pane.path.clone());Some(DropDestination::Folder(dir))
}
fn receive_drop(&mut self,p:Point,paths:Vec<PathBuf>,moving:bool,background:bool)->bool{
    if paths.is_empty()||paths.iter().any(|p|!p.is_absolute()||!p.exists()){return false;}
    match self.drop_destination(p){Some(DropDestination::Music)=>{let tracks:Vec<_>=paths.into_iter().filter(|p|p.is_file()&&is_audio(p)).collect();if tracks.is_empty(){return false;}self.music.add(tracks);self.redraw();true},Some(DropDestination::Folder(dest))=>{
        if moving&&!unsafe{crate::dialog::confirm_move(self.hwnd,&format!("Move {} item(s) to {}?",paths.len(),dest.display()))}{return false;}
        if background{self.operation(paths,dest,moving)}else{
            if self.file_queue.busy(){self.fail("Finish queued operations before external drag and drop");return false;}
            let result=unsafe{shell_transfer(self.hwnd,&paths,&dest,moving)};self.refresh();match result{Ok(complete)=>complete,Err(e)=>{self.fail(e);false}}
        }
    },None=>false}
}
fn range_move(&mut self,p:Point){let Some((i,anchor))=self.range_drag else{return;};let l=self.layout();let d=l.data(i);let rows=l.rows(i);if d.w()<=0||d.h()<=0{return;}let pane=self.tm().pane_mut(i);if pane.entries.is_empty()||anchor>=pane.entries.len(){return;}if p.y<d.top{pane.scroll=pane.scroll.saturating_sub(1);}else if p.y>=d.bottom{pane.scroll=(pane.scroll+1).min(pane.entries.len().saturating_sub(rows));}let n=(pane.scroll+((p.y.clamp(d.top,d.bottom-1)-d.top)/l.row(i))as usize).min(pane.entries.len()-1);pane.anchor=Some(anchor);pane.select(n,false,true);unsafe{InvalidateRect(self.hwnd,null(),0);}}
fn drop_internal(&mut self,p:Point){let Some((from,start,paths))=self.drag.take()else{return;};unsafe{ReleaseCapture();}if (p.x-start.x).abs().max((p.y-start.y).abs())<7{let l=self.layout();if self.gallery.is_some(){let grid=self.gallery_grid(l.scale);let n=self.gallery.as_ref().and_then(|g|g.hit(&grid,start).and_then(|j|g.indices.get(j).copied()));if let Some(n)=n{self.tm().pane_mut(from).select(n,false,false);self.redraw();}return;}if let Some(n)=l.hit(from,start.x,start.y,self.t().pane(from)){self.tm().pane_mut(from).select(n,false,false);self.redraw();}return;}let moving=unsafe{key(0x10)&&!key(0x11)};self.receive_drop(p,paths,moving,true);}

fn compress_zip(&mut self,i:usize){let pane=self.t().pane(i);if pane.archived{return;}let paths=pane.selected();self.enqueue_file(FileTask{paths,kind:FileTaskKind::Zip,identities:vec![]});}
fn can_open_with(&self,i:usize)->bool{
    let pane=self.t().pane(i);
    !pane.archived&&pane.selection.len()==1&&pane.selection.iter().next().and_then(|&n|pane.entries.get(n)).is_some_and(|e|!e.dir)
}
fn open_with(&mut self,i:usize){
    if !self.can_open_with(i){return;}
    let Some(path)=self.t().pane(i).selected().into_iter().next()else{return;};
    if let Err(e)=unsafe{crate::win::choose_open_with(self.hwnd,&path)}{self.fail(e);}
}
fn properties(&mut self,i:usize){
    let pane=self.t().pane(i);if pane.archived{return;}
    let paths=pane.selected();if paths.is_empty(){return;}
    unsafe{crate::dialog::show_properties(self.hwnd,paths);}
}
fn context(&mut self,p:Point){if self.gallery.is_none()&&(self.music.visible||self.music_inline()){if self.music.spectrum_rect(self.music_rect(),self.layout().scale).is_some_and(|q|q.has(p.x,p.y)){self.music_action(MusicAction::Visualizer);return;}}if self.viewer||self.music.visible{return;}if self.gallery.is_some(){self.gallery_context(p);return;}let l=self.layout();if l.side.has(p.x,p.y){if let Some(j)=self.bookmark_hit(&l,p){self.focus=2;self.bookmark_cursor=j;self.redraw();let mut screen=p;unsafe{ClientToScreen(self.hwnd,&mut screen);let menu=CreatePopupMenu();AppendMenuW(menu,0,1,wide("Remove bookmark\tDel").as_ptr());let cmd=TrackPopupMenu(menu,0x100|2,screen.x,screen.y,0,self.hwnd,null());DestroyMenu(menu);if cmd==1{self.remove_bookmark();}}}return;}if self.preview_slot().is_some_and(|i|l.pane(i).has(p.x,p.y)){return;}let i=if l.left.has(p.x,p.y)&&self.file_slot(0){0}else if l.right.has(p.x,p.y)&&self.file_slot(1){1}else{return;};self.focus=i;self.tm().active=i;if let Some(n)=l.hit(i,p.x,p.y,self.t().pane(i)){if !self.t().pane(i).selection.contains(&n){self.tm().pane_mut(i).select(n,false,false);}}else{self.tm().pane_mut(i).selection.clear();self.tm().pane_mut(i).cursor=None;}self.redraw();let mut p=p;unsafe{ClientToScreen(self.hwnd,&mut p);let m=CreatePopupMenu();for (id,label) in [(1,"Open"),(23,"Open with..."),(21,"Properties\tCtrl+Enter"),(22,"Compress to ZIP file"),(2,"Copy\tCtrl+C"),(3,"Cut\tCtrl+X"),(4,"Paste\tCtrl+V"),(5,"Rename\tF2"),(6,"Delete\tDel"),(16,"Delete permanently\tShift+Del"),(7,"New folder\tCtrl+Shift+N"),(8,"Refresh\tCtrl+R"),(9,"New tab\tCtrl+T"),(10,"Close tab\tCtrl+Q"),(11,"Toggle bookmarks\tCtrl+E"),(12,"Preview / split\tCtrl+W"),(13,"Add bookmark\tCtrl+B"),(14,"Toggle extra pane\tCtrl+Alt+W"),(15,"Gallery\tCtrl+G"),(17,"Filter\tCtrl+F"),(18,"Show / hide Preview\tCtrl+P"),(19,"Player in Preview\tCtrl+M"),(20,"Full Player\tCtrl+Alt+M")]{let flags=if (id==23&&!self.can_open_with(i))||(matches!(id,21|22)&&(self.t().pane(i).archived||self.t().pane(i).selection.is_empty()))||(self.t().pane(i).archived&&matches!(id,3|4|5|6|7|13|15|16)){1}else{0};AppendMenuW(m,flags,id,wide(label).as_ptr());}let cmd=TrackPopupMenu(m,0x100|2,p.x,p.y,0,self.hwnd,null());DestroyMenu(m);match cmd{23=>self.open_with(i),21=>self.properties(i),22=>self.compress_zip(i),1=>self.open(i),2=>self.copy(false),3=>self.copy(true),4=>self.paste(),5=>self.begin_edit(EditKind::Rename(i)),6=>self.delete(false),16=>self.delete(true),7=>self.begin_edit(EditKind::NewFolder(i)),8=>self.refresh(),9=>self.add_tab(),10=>self.close_tab(),11=>{self.sidebar=!self.sidebar;self.redraw();},12=>self.switch_split(),13=>self.add_bookmark(),14=>self.toggle_extra(),15=>self.toggle_gallery(),17=>self.start_filter(),18=>self.toggle_preview(),19=>self.toggle_inline_music(),20=>self.show_music(true),_=>{}}}}
fn scroll(&mut self,p:Point,delta:i32){if !self.viewer&&!self.music.visible&&self.gallery.is_some(){self.gallery_scroll(delta);return;}let l=self.layout();if let Some(slot)=self.preview_slot(){if l.pane(slot).has(p.x,p.y)&&self.preview.as_ref().is_some_and(|q|q.listing.is_some())&&!self.music.visible&&!self.viewer&&self.gallery.is_none(){let n=self.preview.as_ref().and_then(|q|q.listing.as_ref()).map_or(0,|v|v.entries.len());let rows=listing_rows(l.pane(slot),l.scale);self.listing_scroll=(self.listing_scroll as i64-(delta/120*3)as i64).clamp(0,n.saturating_sub(rows)as i64)as usize;unsafe{InvalidateRect(self.hwnd,null(),0);}return;}}if self.music.visible||(self.music_inline()&&self.music_rect().has(p.x,p.y)){let r=self.music_rect();self.music.scroll(r,l.scale,delta);self.redraw();return;}if self.text_visible()&&self.text_rect(&l).has(p.x,p.y){self.text_view.scroll_by(-(delta/120*3));unsafe{InvalidateRect(self.hwnd,null(),0);}return;}if self.viewer{return;}if l.side.has(p.x,p.y){let max=BookmarkRows::new(&l,&self.bookmarks).max_scroll();self.bookmark_scroll=(self.bookmark_scroll as i64-(delta/120*3) as i64).clamp(0,max as i64) as usize;unsafe{InvalidateRect(self.hwnd,null(),0);}return;}let i=if l.left.has(p.x,p.y)&&self.file_slot(0){0}else if l.right.has(p.x,p.y)&&self.file_slot(1){1}else{return;};let max=self.t().pane(i).entries.len().saturating_sub(l.rows(i));let pane=self.tm().pane_mut(i);pane.scroll=(pane.scroll as i64-(delta/120*3) as i64).clamp(0,max as i64) as usize;self.redraw();}
unsafe fn draw_pane(&self,dc:H,l:&Layout,i:usize){let r=l.pane(i);let p=self.t().pane(i);let u=|n|l.u(n);fill(dc,r,LINE);fill(dc,Rect::new(r.left+1,r.top+1,r.w()-2,r.h()-2),PANEL);let top=Rect::new(r.left+1,r.top+1,r.w()-2,u(HEADER)-1);fill(dc,top,0x121212);for(j,s)in ["‹","›","↑","S","−","+"].iter().take(l.nav_count(i) as usize).enumerate(){let color=if j==3&&p.folders_first{CYAN}else if (j==4&&self.list_font_size>LIST_FONT_MIN)||(j==5&&self.list_font_size<LIST_FONT_MAX){TXT}else{DIM};text(dc,s,l.nav(i,j as i32),color,0x25);}let path=l.path(i);fill(dc,path,BG);if p.filter.is_empty(){let label=if self.live.pending.contains_key(&(self.t().id,i)){format!("[Loading] {}",p.path.display())}else{p.path.to_string_lossy().into_owned()};text(dc,&label,Rect::new(path.left+u(5),path.top,path.w()-u(10),path.h()),TXT,0x4024);}else{let label=format!("Filter: {}  [{}]",p.filter,p.entries.len());text(dc,&label,Rect::new(path.left+u(5),path.top,path.w()-u(10),path.h()),TXT,0x8024);fill(dc,Rect::new(path.left,path.bottom-1,path.w(),1),CYAN);}if self.list_font!=0{SelectObject(dc,self.list_font);}let row_h=l.row(i);let c=self.cols(&l,i);let hy=r.top+u(HEADER);fill(dc,Rect::new(r.left+1,hy,r.w()-2,row_h),0x161616);for (j,(label,col)) in [("Name",Column::Name),("Type",Column::Kind),("Size",Column::Size),("Modified",Column::Modified)].iter().enumerate(){let mut s=label.to_string();if p.column==*col{s.push_str(if p.descending{" ↓"}else{" ↑"});}text(dc,&s,Rect::new(c[j]+u(3),hy,c[j+1]-c[j]-u(6),row_h),DIM,0x8024);if j<4{fill(dc,Rect::new(c[j+1]-1,hy+u(5),1,(row_h-u(10)).max(0)),0x363636);}}let d=l.data(i);if !p.error.is_empty(){text(dc,&p.error,Rect::new(d.left+u(8),d.top+u(8),d.w()-u(16),u(60)),0xeab7a2,0x10);return;}for (n,e) in p.entries.iter().enumerate().skip(p.scroll).take(l.rows(i)){let y=d.top+(n-p.scroll) as i32*row_h;let row=Rect::new(d.left,y,d.w(),row_h.min(d.bottom-y));if row.h()<row_h{break;}if p.selection.contains(&n){fill(dc,row,SEL);}else if n%2==1{fill(dc,row,0x121212);}let ico=if e.dir{0xe2b65f}else{match e.kind.as_str(){"png"|"jpg"|"webp"=>0x9ad49c,"mp4"|"mkv"|"wav"|"mp3"=>0xd0a3eb,"zip"|"7z"|"rar"=>0xd6b36f,"safetensors"|"gguf"=>0x9ab9e8,"rs"|"py"|"json"|"yaml"=>0x7fcfdf,_=>0x9aabb9}};let x=c[0]+u(5);let iy=y+u(7)+(row_h-u(ROW))/2;if e.dir{fill(dc,Rect::new(x,iy,u(8),u(4)),ico);fill(dc,Rect::new(x,iy+u(3),u(15),u(10)),ico);}else{fill(dc,Rect::new(x+u(2),iy,u(11),u(14)),ico);fill(dc,Rect::new(x+u(4),iy+u(5),u(7),1),PANEL);fill(dc,Rect::new(x+u(4),iy+u(8),u(7),1),PANEL);}text(dc,&e.name,Rect::new(c[0]+u(24),y,c[1]-c[0]-u(28),row_h),if p.selection.contains(&n){SEL_TXT}else if e.dir{0xe3e8e9}else{TXT},0x8024);text(dc,&e.kind,Rect::new(c[1]+u(3),y,c[2]-c[1]-u(6),row_h),if p.selection.contains(&n){SEL_TXT}else{DIM},0x8024);let sz=if e.dir||e.bytes==archive::UNKNOWN_SIZE{"—".into()}else{aurora_explorer::column_size(e.bytes,(c[3]-c[2])*96/l.scale)};text(dc,&sz,Rect::new(c[2]+u(3),y,c[3]-c[2]-u(6),row_h),if p.selection.contains(&n){SEL_TXT}else{DIM},0x8026);let dt=date(e.modified);let dt=aurora_explorer::compact_date(&dt,(c[4]-c[3])*96/l.scale);text(dc,&dt,Rect::new(c[3]+u(3),y,c[4]-c[3]-u(6),row_h),if p.selection.contains(&n){SEL_TXT}else{DIM},0x8024);}if p.entries.is_empty(){text(dc,if p.filter.is_empty(){"Empty folder"}else{"No matching files"},Rect::new(d.left+u(8),d.top+u(8),d.w()-u(16),u(24)),DIM,0x24);}if let Some(bar)=self.vertical_bar(l,ScrollTarget::Files(i)){bar.draw(dc);}}
unsafe fn draw_preview(&self,dc:H,l:&Layout){let i=self.preview_slot().unwrap_or(1);let r=l.pane(i);if self.music_inline(){self.music.draw(dc,r,l.scale,false,None);return;}let u=|n|l.u(n);fill(dc,r,LINE);fill(dc,Rect::new(r.left+1,r.top+1,r.w()-2,r.h()-2),PANEL);text(dc,"Preview",Rect::new(r.left+u(10),r.top,u(85),u(HEADER)),TXT,0x8024);text(dc,"Split Ctrl+W",Rect::new(r.right-u(120),r.top,u(112),u(HEADER)),CYAN,0x8026);fill(dc,Rect::new(r.left+1,r.top+u(HEADER),r.w()-2,1),LINE);let Some(e)=self.t().pane(self.active()).current()else{text(dc,"Select a file or folder",Rect::new(r.left+u(10),r.top+u(45),r.w()-u(20),u(26)),DIM,0x25);return;};let x=r.left+u(7);let w=r.w()-u(14);let y=r.top+u(HEADER+4);let footer=(r.bottom-u(56)).max(y);if is_video(&e.path)&&!e.dir{if self.video.is_none(){text(dc,self.video_error.as_deref().or_else(||self.preview.as_ref().and_then(|p|p.error.as_deref())).unwrap_or("Loading silent video…"),Rect::new(x,y,w,(footer-y).max(0)),DIM,0x25);}}else if let Some(p)=self.preview.as_ref().filter(|p|p.path==e.path){if let Some(list)=&p.listing{draw_listing(dc,r,l.scale,list,self.listing_scroll);if let Some(bar)=self.vertical_bar(l,ScrollTarget::Listing){bar.draw(dc);}}else if let Some(page)=&p.page{if (page.total>page.next||self.preview_offset>0)&&r.w()>=u(320){text(dc,"< Prev",Rect::new(r.left+u(90),r.top,u(54),u(HEADER)),if self.preview_offset>0{CYAN}else{DIM},0x8024);text(dc,"Next >",Rect::new(r.left+u(144),r.top,u(54),u(HEADER)),if page.next<page.total{CYAN}else{DIM},0x8024);}self.text_view.draw(dc,l.scale);text(dc,&format!("{} / {} · Ctrl+PgUp/PgDn",human_size(page.next),human_size(page.total)),Rect::new(x,footer+u(29),w,u(22)),DIM,0x8024);}else if p.bmp!=0{if self.image_surface.is_none(){draw_bitmap(dc,p.bmp,Rect::new(x,y,w,footer-y),true);}}else{text(dc,p.error.as_deref().unwrap_or("No preview available"),Rect::new(x,y,w,u(28)),DIM,0x25);}}else{text(dc,"Loading preview…",Rect::new(x,y,w,u(28)),DIM,0x25);}fill(dc,Rect::new(x,footer,w,1),LINE);text(dc,&e.name,Rect::new(x,footer+1,w,u(24)),TXT,0x8024);if !self.preview.as_ref().is_some_and(|p|p.page.is_some()){text(dc,&format!("{} · {} · {}",e.kind,if e.dir||e.bytes==archive::UNKNOWN_SIZE{"—".into()}else{human_size(e.bytes)},date(e.modified)),Rect::new(x,footer+u(25),w,u(25)),DIM,0x8024);}}
unsafe fn draw_viewer(&self,dc:H,r:Rect,l:&Layout){let u=|n|l.u(n);fill(dc,r,BG);let e=self.t().pane(self.active()).current();if self.video.is_some(){}else if let Some(error)=&self.video_error{text(dc,error,r,DIM,0x25);}else if let Some(p)=self.preview.as_ref(){if p.page.is_some(){self.text_view.draw(dc,l.scale);}else if p.bmp!=0{if self.image_surface.is_none(){draw_bitmap(dc,p.bmp,Rect::new(r.left+u(4),r.top+u(4),r.w()-u(8),r.h()-u(32)),true);}}else{text(dc,p.error.as_deref().unwrap_or("Preview format unavailable"),r,DIM,0x25);}}else{text(dc,"Loading preview…",r,DIM,0x25);}if let Some(e)=e{if is_video(&e.path){let clock=|t:i64|{let sec=t.max(0)/10_000_000;format!("{:02}:{:02}",sec/60,sec%60)};let timing=self.video.as_ref().and_then(|v|v.times()).map(|(p,d)|format!("{} / {}",clock(p),clock(d))).unwrap_or_default();let volume=if self.muted{"MUTE".into()}else{format!("{}%",(self.volume*100.0).round() as u32)};let header=format!("{}  {}  LOOP  {}",self.video_error.as_deref().unwrap_or(&e.name),timing,volume);text(dc,&header,Rect::new(r.left+u(8),r.bottom-u(52),r.w()-u(16),u(25)),TXT,0x8024);text(dc,"←/→ 5s   ↑/↓ video   -/= vol   0 mute   Esc",Rect::new(r.left+u(8),r.bottom-u(26),r.w()-u(16),u(24)),DIM,0x8024);return;}let help=if is_text(&e.path){if let Some(p)=self.preview.as_ref().and_then(|p|p.page.as_ref()){format!("{} / {}    Ctrl+PgUp/PgDn    Esc",human_size(p.next),human_size(p.total))}else{"Esc".into()}}else{"← / →    Esc".into()};text(dc,&format!("{}    {}",self.video_error.as_deref().unwrap_or(&e.name),help),Rect::new(r.left+u(10),r.bottom-u(27),r.w()-u(20),u(24)),DIM,0x8024);}}
unsafe fn paint(&mut self){let mut ps:Paint=std::mem::zeroed();let screen=BeginPaint(self.hwnd,&mut ps);if screen==0{return;}let mut r=Rect::default();GetClientRect(self.hwnd,&mut r);if r.w()<=0||r.h()<=0{EndPaint(self.hwnd,&ps);return;}let l=self.layout();if self.music.spectrum_fast_paint()&&(self.music.visible||self.music_inline()){if let Some(q)=self.music.spectrum_rect(self.music_rect(),l.scale){let p=ps.rect;if p.left>=q.left&&p.top>=q.top&&p.right<=q.right&&p.bottom<=q.bottom{self.music.draw_spectrum(screen,q);EndPaint(self.hwnd,&ps);return;}}}self.ensure_font(l.scale);if (self.file_slot(0)||self.file_slot(1))&&!self.music.visible&&!self.viewer&&self.gallery.is_none(){self.ensure_list_font(l.scale);}self.sync_text();let dirty=if self.music.visible||self.viewer||self.gallery.is_some()||self.preview_slot().is_some(){r}else{paint_region(r,ps.rect)};let dc=CreateCompatibleDC(screen);let bmp=CreateCompatibleBitmap(screen,dirty.w(),dirty.h());let oldbmp=if dc!=0&&bmp!=0{SelectObject(dc,bmp)}else{0};let buffered=oldbmp!=0&&oldbmp!=-1&&(dirty.left==0&&dirty.top==0||SetViewportOrgEx(dc,-dirty.left,-dirty.top,null_mut())!=0);let dst=if buffered{dc}else{screen};let oldfont=if self.font!=0{SelectObject(dst,self.font)}else{0};SetBkMode(dst,1);fill(dst,r,BG);let u=|n|l.u(n);let shown=self.music.visible||self.music_inline();self.music.set_timer(shown);if self.music.visible{self.music.draw(dst,r,l.scale,true,None);}else if self.viewer{self.draw_viewer(dst,r,&l);}else if self.gallery.is_some(){self.draw_gallery(dst,&l);}else{if l.tabs.h()>0{let w=l.tab_width(self.tab.len());for(i,t)in self.tab.iter().enumerate(){let rr=Rect::new(l.tabs.left+i as i32*w,l.tabs.top,w-2,l.tabs.h()-2);fill(dst,rr,if i==self.current{SEL}else{PANEL});let s=t.left.path.file_name().unwrap_or(t.left.path.as_os_str()).to_string_lossy();text(dst,&format!("{}  {}",i+1,s),Rect::new(rr.left+u(6),rr.top,rr.w()-u(12),rr.h()),if i==self.current{SEL_TXT}else{DIM},0x8024);}}
if l.side.w()>0{self.update_disk_meters(&l);fill(dst,l.side,LINE);fill(dst,Rect::new(l.side.left+1,l.side.top+1,l.side.w()-2,l.side.h()-2),PANEL);text(dst,"Bookmarks",Rect::new(l.side.left+u(8),l.side.top,l.side.w()-u(16),u(HEADER)),DIM,0x8024);let rows=BookmarkRows::new(&l,&self.bookmarks);if rows.disk_rows>0&&rows.disk_top>rows.top{fill(dst,Rect::new(l.side.left+u(8),rows.disk_top-u(4).min(rows.disk_top-rows.top),l.side.w()-u(16),1),LINE);}for(j,y,is_disk)in rows.visible(&self.bookmarks,self.bookmark_scroll){let(name,path)=&self.bookmarks[j];let active=if self.focus==2{self.bookmark_cursor==j}else{&self.t().pane(self.active()).path==path};if active{fill(dst,Rect::new(l.side.left+2,y,l.side.w()-4,u(ROW)),SEL);}if !is_disk{fill(dst,Rect::new(l.side.left+u(9),y+u(9),u(11),u(9)),if active{SEL_TXT}else{0x9aabb9});}if is_disk{
    let usage=disk_slot(path).and_then(|i|self.disk_cache[i].as_ref()).and_then(|(_,d)|d.as_ref());
    let (nr,lr,bar)=disk_meter_rects(&l,y);
    text(dst,if disk_slot(path)==Some(0){"C:\\"}else{"D:\\"},nr,if active{SEL_TXT}else{TXT},0x8024);
    let previous=if self.disk_font!=0{SelectObject(dst,self.disk_font)}else{0};
    text(dst,usage.map_or("—",|d|d.label.as_str()),lr,TXT,0x8026);
    if previous!=0{SelectObject(dst,previous);}
    fill(dst,bar,0x1c3c44);
    if let Some(d)=usage{fill(dst,Rect::new(bar.left,bar.top,d.used_width(bar.w()),bar.h()),CYAN);}
}else{text(dst,name,Rect::new(l.side.left+u(27),y,l.side.w()-u(34),u(ROW)),if active{SEL_TXT}else{TXT},0x8024);}}if let Some(bar)=self.vertical_bar(&l,ScrollTarget::Bookmarks){bar.draw(dst);}}
for i in 0..2{if self.file_slot(i){let r=l.pane(i);let saved=SaveDC(dst);if saved!=0{IntersectClipRect(dst,r.left,r.top,r.right,r.bottom);self.draw_pane(dst,&l,i);if let Some((track,thumb))=self.column_bar(&l,i){fill(dst,track,LINE);fill(dst,thumb,0x505050);}RestoreDC(dst,saved);}}else if self.preview_slot()==Some(i){self.draw_preview(dst,&l);}}let focus=if self.focus==2{l.side}else{l.pane(self.focus)};if panel_accent(GetForegroundWindow()==self.hwnd,focus.w()>0&&focus.h()>0){fill(dst,Rect::new(focus.left,focus.top,focus.w(),u(2).min(focus.h())),CYAN);}if let Some(i)=self.tab_preview{let count=self.tab.len().min(12);let w=(r.w()-u(40)).min(u(560)).max(1);let h=u(36+count as i32*32).min(r.h());let x=(r.w()-w)/2;let y=(r.h()-h)/2;fill(dst,Rect::new(x,y,w,h),CYAN);fill(dst,Rect::new(x+1,y+1,w-2,h-2),BG);text(dst,"Switch tab · release Ctrl to select",Rect::new(x+u(8),y,w-u(16),u(34)),CYAN,0x8024);let start=i.saturating_sub(count-1);for(j,t)in self.tab.iter().enumerate().skip(start).take(count){let rr=Rect::new(x+u(6),y+u(36+(j-start) as i32*32),w-u(12),u(30));if j==i{fill(dst,rr,SEL);}text(dst,&format!("{}  {}",j+1,t.left.path.display()),Rect::new(rr.left+u(5),rr.top,rr.w()-u(10),rr.h()),if j==i{SEL_TXT}else{TXT},0x8024);}}
if !self.status.is_empty(){let w=u(340).min(r.w()/2);let rr=Rect::new(r.right-w-u(10),r.bottom-u(38),w,u(30));fill(dst,rr,0x161616);text(dst,&self.status,Rect::new(rr.left+u(6),rr.top,rr.w()-u(12),rr.h()),TXT,0x8024);}}self.draw_file_queue(dst);draw_focus_frame(self.hwnd,dst,r);if oldfont!=0{SelectObject(dst,oldfont);}if buffered{BitBlt(screen,dirty.left,dirty.top,dirty.w(),dirty.h(),dc,dirty.left,dirty.top,0x00cc0020);}if oldbmp!=0&&oldbmp!=-1{SelectObject(dc,oldbmp);}if bmp!=0{DeleteObject(bmp);}if dc!=0{DeleteDC(dc);}EndPaint(self.hwnd,&ps);}
}
impl App{
fn music_selected(&self)->Option<PathBuf>{if self.t().pane(self.active()).archived{return None;}self.t().pane(self.active()).current().filter(|e|!e.dir&&is_audio(&e.path)).map(|e|e.path.clone())}
fn music_inline(&self)->bool{!self.viewer&&!self.music.visible&&self.gallery.is_none()&&self.preview_slot().is_some()&&self.t().preview_mode==PreviewMode::Player}
fn toggle_inline_music(&mut self){self.toggle_side(PreviewMode::Player);}
fn toggle_side(&mut self,requested:PreviewMode){
    let current=if self.music.visible||self.preview_slot().is_none()||self.gallery.is_some(){None}else{Some(self.t().preview_mode)};
    let next=next_preview(current,requested);
    if self.edit.is_some(){self.finish_edit(true);}
    self.music.transport_hover(None);self.music.finish_eq_drag();self.music.visible=false;
    self.gallery=None;self.tab_preview=None;self.drag=None;self.range_drag=None;self.text_view.dragging=false;
    unsafe{if GetCapture()==self.hwnd{ReleaseCapture();}SetFocus(self.hwnd);}
    let t=self.tm();t.split=false;t.split_restore_hidden=false;t.hidden=next.is_none();t.previous_active=t.active;t.preview_mode=next.unwrap_or(PreviewMode::Files);
    if next==Some(PreviewMode::Player){self.music.init();self.focus=self.preview_slot().unwrap_or(self.active());}else{self.focus=self.active();}
    self.redraw();
}
fn music_rect(&self)->Rect{if self.music.visible{let mut r=Rect::default();unsafe{GetClientRect(self.hwnd,&mut r);}r}else{self.layout().pane(self.preview_slot().unwrap_or(1))}}
fn show_music(&mut self,show:bool){self.music.selection_drag=None;self.music.transport_hover(None);if self.edit.is_some(){self.finish_edit(true);}self.music.init();if self.music.eq_drag.is_some(){self.music.finish_eq_drag();unsafe{ReleaseCapture();}}self.music.visible=show;if show{self.tab_preview=None;self.drag=None;self.range_drag=None;self.text_view.dragging=false;unsafe{ReleaseCapture();SetFocus(self.hwnd);}}else{self.focus=self.active();self.wanted=None;self.image_surface.take();self.preview=None;}self.redraw();}
fn music_action(&mut self,a:MusicAction){if self.music.radio_active()&&matches!(a,MusicAction::Search|MusicAction::Add|MusicAction::Folder){return;}match a{MusicAction::Radio=>{
 if self.music.is_radio_player(){self.select_player(false);}else{
  self.select_player(true);if !self.music.radio_active(){self.local_player().set_shared_only(true);self.music.action(MusicAction::Radio);}else{self.music.refresh_radio_stations();}
 }
},MusicAction::LocalMusic=>self.select_player(false),MusicAction::Back=>self.show_music(false),MusicAction::Search=>{if !self.music.visible{self.show_music(true);}self.begin_edit(EditKind::MusicFilter);},MusicAction::Add=>{let folder=self.t().pane(self.active()).path.clone();let paths=unsafe{crate::music::choose_files(self.hwnd,&folder)};if !paths.is_empty(){self.music.add(paths);}},MusicAction::Folder=>{let folder=self.t().pane(self.active()).current().filter(|e|e.dir).map(|e|e.path.clone()).unwrap_or_else(||self.t().pane(self.active()).path.clone());self.music.add_folder(&folder);},_=>self.music.action(a)}self.redraw();}
fn music_click(&mut self,p:Point,dbl:bool){self.music.init();let r=self.music_rect();let scale=self.layout().scale;if let Some(a)=self.music.hit(r,scale,p,self.music.visible){if let MusicAction::Track(i)=a{let ctrl=unsafe{key(0x11)};let shift=unsafe{key(0x10)};self.music.select_row(i,ctrl,shift);if dbl{self.music.play_selected();}else if !ctrl&&!shift{self.music.selection_drag=Some(i);unsafe{SetCapture(self.hwnd);}}}else if !dbl{if matches!(a,MusicAction::Volume(_)|MusicAction::Seek(_)){let t=if matches!(a,MusicAction::Volume(_)){ScrollTarget::Volume}else{ScrollTarget::Seek};self.vertical_drag=Some((t,0));unsafe{SetCapture(self.hwnd);}if t==ScrollTarget::Seek{self.move_vertical_scroll(p,false);return;}}if self.music.visible&&self.music.eq_page{use crate::music_eq_ui::Command as E;match a{MusicAction::Eq(E::Gain(i,_))=>{self.music.eq_drag=Some(i);unsafe{SetCapture(self.hwnd);}},MusicAction::Eq(E::Preamp(_))=>{self.music.eq_drag=Some(10);unsafe{SetCapture(self.hwnd);}},_=>{}}}self.music_action(a);}self.redraw();}}
fn music_key(&mut self,k:u32,ctrl:bool,shift:bool,alt:bool)->bool{if alt{return false;}self.music.init();if ctrl{if self.music.radio_active()&&matches!(k,0x41|0x46|0x54|0x45|0x4f|0x31..=0x39|0x09){return true;}match k{0x49=>self.music_action(MusicAction::Radio),0x41=>self.music.select_all_rows(),0x56=>self.music_action(MusicAction::Visualizer),0x55=>self.music_action(if shift{MusicAction::Devices}else{MusicAction::Engine}),0x4b=>self.music_action(MusicAction::Fade(if shift{-1}else{1})),0x4a=>{if !self.music.visible{self.show_music(true);self.music.eq_page=false;}self.music_action(MusicAction::Eq(crate::music_eq_ui::Command::Page));},0x46=>self.music_action(MusicAction::Search),0x54=>self.music_action(MusicAction::New),0x45=>self.music_action(MusicAction::Library),0x4f=>self.music_action(if shift{MusicAction::Folder}else{MusicAction::Add}),0x53=>self.music.save(),0x52=>self.music_action(MusicAction::Repeat),0x48=>self.music_action(MusicAction::Shuffle),0x31..=0x39=>self.music.switch((k-0x31)as usize),0x09=>{let n=self.music.lib.lists.len();let i=self.music.lib.current;self.music.switch(if shift{(i+n-1)%n}else{(i+1)%n});},_=>return true,}self.redraw();return true;}
if self.music.visible&&self.music.eq_page{use crate::music_eq_ui::Command as E;let action=match k{0x1b=>Some(E::Page),0x25=>Some(E::Select(-1)),0x27=>Some(E::Select(1)),0x26=>Some(E::Adjust(1)),0x28=>Some(E::Adjust(-1)),_=>None};if let Some(a)=action{self.music_action(MusicAction::Eq(a));return true;}if k==0x0d||k==0x2e{return true;}}
if let Some(action)=player_arrow(k,shift){match action{PlayerArrow::Seek(delta)=>self.music.seek(delta),PlayerArrow::Track(forward)=>self.music.step(forward),PlayerArrow::Select(forward)=>{let r=self.music_rect();let scale=self.layout().scale;self.music.select_step(forward,shift,r,scale);}}self.redraw();return true;}
match k{0x1b=>{if !self.music.radio_active()&&!self.music.query.is_empty(){self.music.set_query(String::new());}else if self.music.visible{self.show_music(false);}else{self.focus=self.active();}},0x20=>self.music_action(MusicAction::Play),0x0d=>self.music.play_selected(),0xbd|0x6d=>{let v=self.music.lib.volume.saturating_sub(5);self.music.volume(v);},0xbb|0x6b=>{let v=self.music.lib.volume.saturating_add(5);self.music.volume(v);},0x30|0x60=>self.music_action(MusicAction::Mute),0x2e=>self.music.remove_selected(),_=>return false,}self.redraw();true}
}
// The custom client frame may hide the DWM border. Mirror the WM's actual
// requested border color when available; otherwise use the Aurora accent.
// No DWM border attribute is written by Explorer, and inactive windows get
// no colored frame. One physical pixel, independent of DPI.
unsafe fn draw_focus_frame(hwnd:H,dc:H,r:Rect){
    if GetForegroundWindow()!=hwnd||r.w()<2||r.h()<2{return;}
    let mut bgr=0xffffffffu32;
    let hr=DwmGetWindowAttribute(hwnd,34,(&mut bgr as *mut u32).cast(),4);
    let c=if hr>=0&&bgr<=0xffffff{color(bgr)}else{CYAN};
    fill(dc,Rect::new(r.left,r.top,r.w(),1),c);
    fill(dc,Rect::new(r.left,r.bottom-1,r.w(),1),c);
    fill(dc,Rect::new(r.left,r.top,1,r.h()),c);
    fill(dc,Rect::new(r.right-1,r.top,1,r.h()),c);
}
// Local, same-session path handoff. Only directory navigation is accepted.
mod tab_ipc {
    use super::{H,L,wide,pathw,ShowWindow};
    use std::{ffi::{c_void,OsString},os::windows::ffi::OsStringExt,path::{Path,PathBuf},ptr::null};
    pub(super) const MESSAGE:u32=0x004a; // WM_COPYDATA
    const MAGIC:usize=0x41555442; // AUTB
    const MAX_BYTES:usize=65534;
    #[repr(C)]
    struct CopyData { tag:usize, bytes:u32, data:*const c_void }
    #[link(name="user32")]
    extern "system" {
        fn FindWindowW(class:*const u16,title:*const u16)->H;
        fn SendMessageTimeoutW(hwnd:H,msg:u32,w:usize,l:L,flags:u32,timeout:u32,result:*mut usize)->L;
        fn IsIconic(hwnd:H)->i32;
        fn IsWindowEnabled(hwnd:H)->i32;
        fn SetForegroundWindow(hwnd:H)->i32;
    }
    pub(super) unsafe fn enabled(hwnd:H)->bool{IsWindowEnabled(hwnd)!=0}
    pub(super) unsafe fn forward(path:&Path)->Result<bool,&'static str>{
        let hwnd=FindWindowW(wide("AuroraExplorerWindow").as_ptr(),null());
        if hwnd==0{return Ok(false);}
        let mut units=pathw(path);units.pop();
        let bytes=units.len()*2;
        if bytes==0||bytes>MAX_BYTES{return Err("Directory path is too long.");}
        let data=CopyData{tag:MAGIC,bytes:bytes as u32,data:units.as_ptr().cast()};
        let mut result=0usize;
        let sent=SendMessageTimeoutW(hwnd,MESSAGE,0,(&data as *const CopyData) as L,0x23,3000,&mut result);
        if sent==0{return Err("Existing Explorer did not acknowledge the request. Check its window before retrying.");}
        if result!=1{return Err("Existing Explorer cannot accept a new tab. Close a dialog or a tab and try again.");}
        if IsIconic(hwnd)!=0{ShowWindow(hwnd,9);}
        let _=SetForegroundWindow(hwnd);
        Ok(true)
    }
    pub(super) unsafe fn decode(l:L)->Option<PathBuf>{
        if l==0{return None;}
        let data=&*(l as *const CopyData);
        let n=data.bytes as usize;
        if data.tag!=MAGIC||data.data.is_null()||n==0||n>MAX_BYTES||n%2!=0{return None;}
        let bytes=std::slice::from_raw_parts(data.data.cast::<u8>(),n);
        let units:Vec<u16>=bytes.chunks_exact(2).map(|b|u16::from_le_bytes([b[0],b[1]])).collect();
        if units.contains(&0){return None;}
        let path=PathBuf::from(OsString::from_wide(&units));
        path.is_absolute().then_some(path)
    }
}
unsafe extern "system" fn wnd(hwnd:H,msg:u32,w:W,l:L)->L{
if msg==tab_ipc::MESSAGE{
    let Some(path)=tab_ipc::decode(l)else{return 0;};
    return APP.with(|cell|{
        let Ok(mut app)=cell.try_borrow_mut()else{return 0;};
        let Some(a)=app.as_mut()else{return 0;};
        if a.tab.len()+a.external_tabs.len()>=64{return 0;}
        a.external_tabs.push(path);1
    });
}
// Full client area, native activation and resize/move semantics. Do not ask
// DefWindowProc to repaint a legacy white non-client strip on activation.
if msg==0x83 && IsZoomed(hwnd)==0 {return 0;}
if msg==0x85 && IsZoomed(hwnd)==0 {return 0;} // WM_NCPAINT
if msg==0x86 {let result=DefWindowProcW(hwnd,msg,w,-1);InvalidateRect(hwnd,null(),0);return result;}
if msg==0x133 {return crate::edit_theme::color_edit(w as H);} // WM_CTLCOLOREDIT, also during reentrant EDIT creation
if msg==0x7||msg==0x8||msg==0x1c {let result=DefWindowProcW(hwnd,msg,w,l);InvalidateRect(hwnd,null(),0);return result;}
if msg==0x84 {
    let native=DefWindowProcW(hwnd,msg,w,l);
    let mut p=point(l);if ScreenToClient(hwnd,&mut p)==0{return native;}
    let mut r=Rect::default();if GetClientRect(hwnd,&mut r)==0||!r.has(p.x,p.y){return native;}
    if GetCapture()!=0{return 1;}
    if IsZoomed(hwnd)==0 {
        let edge=((4*GetDpiForWindow(hwnd).max(96) as i32+48)/96).max(1);
        let left=p.x<r.left+edge;let right=p.x>=r.right-edge;
        let top=p.y<r.top+edge;let bottom=p.y>=r.bottom-edge;
        let resize=match(left,right,top,bottom){(true,_,true,_)=>13,(_,true,true,_)=>14,(true,_,_,true)=>16,(_,true,_,true)=>17,(true,_,_,_)=>10,(_,true,_,_)=>11,(_,_,true,_)=>12,(_,_,_,true)=>15,_=>1};
        if resize!=1{return resize;}
    }
    let drag=APP.with(|cell|{
        let Ok(b)=cell.try_borrow()else{return false;};
        let Some(a)=b.as_ref()else{return false;};
        let layout=a.layout();let t=layout.tabs;
        if a.music.visible&&a.edit.is_none(){let r=a.music_rect();return p.y>=r.top+layout.u(5)&&p.y<r.top+layout.u(30)&&p.x<r.right-layout.u(135);}
        aurora_explorer::window_drag_hit(p.x,p.y,t.left,t.top,t.w(),t.h(),layout.tab_width(a.tab.len()),a.tab.len(),a.viewer||a.music.visible||a.gallery.is_some()||a.edit.is_some()||a.drag.is_some()||a.text_view.dragging||a.tab_preview.is_some())
    });
    return if drag{2}else{1}; // HTCAPTION, native move loop; file and tab clicks remain client input.
}
// Preserve normal activation/focus behavior; only clean up transient UI state.
if msg==0x6 {
    if w&0xffff==0 {
        APP.with(|cell|{if let Ok(mut b)=cell.try_borrow_mut(){if let Some(a)=b.as_mut(){a.vertical_drag=None;a.music.seek_preview=None;a.gg_pending=None;a.tab_preview=None;a.drag=None;a.range_drag=None;a.column_drag=None;a.column_scroll_drag=None;a.music.selection_drag=None;a.text_view.dragging=false;a.music.transport_hover(None);a.sync_media();}}});
        if GetCapture()==hwnd{ReleaseCapture();}
    }
    let result=DefWindowProcW(hwnd,msg,w,l);
    InvalidateRect(hwnd,null(),0);
    return result;
}
if matches!(msg,0x20b|0x20c|0x20d){if let Some(back)=browser_mouse_button(w){if msg==0x20c{APP.with(|cell|{if let Ok(mut b)=cell.try_borrow_mut(){if let Some(a)=b.as_mut(){a.browser_history(back);}}});}return 1;}}
// Begin the Shell drag only when a captured file drag leaves our client area.
// No RefCell borrow is held while the OLE modal message loop runs.
if msg==0x200&&w&1!=0{
 let p=point(l);let paths=APP.with(|cell|{let mut b=cell.try_borrow_mut().ok()?;let a=b.as_mut()?;let (_,start,_)=a.drag.as_ref()?;let mut r=Rect::default();GetClientRect(hwnd,&mut r);if r.has(p.x,p.y)||(p.x-start.x).abs().max((p.y-start.y).abs())<7{return None;}a.drag.take().map(|(_,_,paths)|paths)});
 if let Some(paths)=paths{if GetCapture()==hwnd{ReleaseCapture();}let result=crate::drag_drop::start(hwnd,&paths);APP.with(|cell|{if let Ok(mut b)=cell.try_borrow_mut(){if let Some(a)=b.as_mut(){if let Err(e)=result{a.status=e;}a.redraw();}}});return 0;}
}
if msg==0x20 && (l&0xffff)==1{let mut p=Point::default();if GetCursorPos(&mut p)!=0&&ScreenToClient(hwnd,&mut p)!=0{let hit=APP.with(|cell|cell.try_borrow().ok().and_then(|b|b.as_ref().map(|a|a.column_drag.is_some()||a.column_hit(p).is_some())).unwrap_or(false));if hit{SetCursor(LoadCursorW(0,32644usize as *const u16));return 1;}}}
if msg==0x11{APP.with(|cell|{if let Ok(mut b)=cell.try_borrow_mut(){if let Some(a)=b.as_mut(){let _=session_state::save(a);a.music.save();a.other_music.save();}}});return 1;}
if msg==0x14{return 1;}if msg==2{PostQuitMessage(0);return 0;}
let handled=APP.with(|cell|{let Ok(mut b)=cell.try_borrow_mut()else{return false;};let Some(a)=b.as_mut()else{return false;};match msg{0xf=>a.paint(),0x3=>a.sync_media(),0x5|0x2e0=>{a.music.transport_hover(None);if let Some(e)=&a.edit{let r=match e.kind{EditKind::MusicFilter=>Music::search_rect(a.music_rect(),a.layout().scale),EditKind::Path(i)|EditKind::Rename(i)|EditKind::NewFolder(i)|EditKind::Filter(i)=>a.layout().path(i)};SetWindowPos(e.hwnd,0,r.left,r.top,r.w(),r.h(),0x14);}a.redraw();},0x100=>{if w==0x46&&key(0x11)&&key(0x10)&&l&(1isize<<30)!=0{return true;}if (w==0x47||w==0x2e||matches!(w,0x4d|0x50|0x53|0x47|0x57)&&key(0x11))&&l&(1isize<<30)!=0{return true;}return a.keydown(w as u32);},0x102=>{if let Some(c)=char::from_u32(w as u32){return a.type_select(c);}return false;},WM_GALLERY=>{if a.viewer{if let Some(g)=a.gallery.as_mut(){g.collect();}}else{a.sync_gallery();}InvalidateRect(hwnd,null(),0);},0x104 if (matches!(w,0x57|0x4d|0x45)&&key(0x11)&&key(0x12))||(matches!(w,0x47|0x57)&&key(0x12)&&!key(0x11))=>{if matches!(w,0x4d|0x47|0x57)&&l&(1isize<<30)!=0{return true;}return a.keydown(w as u32);},0x101=>{if w==0x11||w==0xa2||w==0xa3{if let Some(i)=a.tab_preview{a.select_tab(i);}}},0x201=>{SetFocus(hwnd);if let Some(e)=a.edit.as_ref(){let keep=matches!(e.kind,EditKind::Filter(_)|EditKind::MusicFilter);a.finish_edit(keep);}a.click(point(l),false);},0x203=>a.click(point(l),true),0x200=>{if a.vertical_drag.is_some(){if w&1!=0{a.move_vertical_scroll(point(l),false);}}else if a.column_scroll_drag.is_some()&&w&1!=0{a.move_column_scroll(point(l));}else if a.column_drag.is_some()&&w&1!=0{a.move_column_drag(point(l));}else if a.range_drag.is_some()&&w&1!=0{a.range_move(point(l));}else if a.music.selection_drag.is_some()&&w&1!=0{let r=a.music_rect();let scale=a.layout().scale;a.music.selection_move(r,scale,point(l));InvalidateRect(hwnd,null(),0);}else if a.music.eq_drag.is_some(){let r=a.music_rect();let scale=a.layout().scale;a.music.eq_drag_move(r,scale,point(l));InvalidateRect(hwnd,null(),0);}else if a.text_view.dragging{a.text_view.drag(point(l));InvalidateRect(hwnd,null(),0);}else{let area=if (a.music.visible||a.music_inline())&&a.tab_preview.is_none()&&a.edit.is_none()&&a.drag.is_none(){Some((a.music_rect(),a.layout().scale,point(l)))}else{None};if a.music.transport_hover(area){InvalidateRect(hwnd,null(),0);}}},0x2a3=>{if a.music.transport_hover(None){InvalidateRect(hwnd,null(),0);}},0x202=>{if a.vertical_drag.is_some(){a.move_vertical_scroll(point(l),true);a.vertical_drag=None;ReleaseCapture();}else if a.column_scroll_drag.is_some(){a.move_column_scroll(point(l));a.column_scroll_drag=None;ReleaseCapture();a.redraw();}else if a.column_drag.is_some(){a.move_column_drag(point(l));a.column_drag=None;ReleaseCapture();a.redraw();}else if a.range_drag.take().is_some(){ReleaseCapture();a.redraw();}else if a.music.selection_drag.is_some(){let r=a.music_rect();let scale=a.layout().scale;a.music.selection_move(r,scale,point(l));a.music.selection_drag=None;ReleaseCapture();a.redraw();}else if a.music.eq_drag.is_some(){let r=a.music_rect();let scale=a.layout().scale;a.music.eq_drag_move(r,scale,point(l));a.music.finish_eq_drag();ReleaseCapture();InvalidateRect(hwnd,null(),0);}else if a.text_view.dragging{a.text_view.drag(point(l));a.text_view.dragging=false;ReleaseCapture();InvalidateRect(hwnd,null(),0);}else{a.drop_internal(point(l));}},0x215|0x1f=>{a.vertical_drag=None;a.music.seek_preview=None;a.gg_pending=None;a.column_drag=None;a.column_scroll_drag=None;a.drag=None;a.range_drag=None;a.music.selection_drag=None;a.text_view.dragging=false;a.music.finish_eq_drag();},0x205=>{a.gg_pending=None;if let Some(e)=a.edit.as_ref(){let keep=matches!(e.kind,EditKind::Filter(_)|EditKind::MusicFilter);a.finish_edit(keep);}a.context(point(l));},0x20a|0x20e=>{let mut p=point(l);ScreenToClient(hwnd,&mut p);let delta=((w>>16) as u16 as i16) as i32;let layout=a.layout();let horizontal=msg==0x20e||key(0x10);if horizontal&&!a.viewer&&!a.music.visible&&a.gallery.is_none(){if let Some(i)=(0..2).find(|&i|a.file_slot(i)&&layout.pane(i).has(p.x,p.y)){a.horizontal_scroll(&layout,i,if msg==0x20e{delta}else{-delta});}else if msg==0x20a{a.scroll(p,delta);}}else if msg==0x20a{a.scroll(p,delta);}},0x233=>{let mut p=Point::default();let client=DragQueryPoint(w as H,&mut p)!=0;let paths=read_drop(w as H);DragFinish(w as H);if client{a.receive_drop(p,paths,false,false);}},crate::music_smtc::WM_SMTC_BUTTON=>{if a.music.smtc_button(w,l)||a.other_music.smtc_button(w,l){a.redraw();}},crate::music_smtc::WM_SMTC_SEEK=>{if a.music.smtc_seek(w,l as i64)||a.other_music.smtc_seek(w,l as i64){a.redraw();}},crate::native_audio::devices::WM_AUDIO_DEVICE=>{a.music.device_changed();a.other_music.device_changed();a.redraw();},WM_MUSIC_DATA=>{a.music.collect();a.other_music.collect();if a.music.visible||a.music_inline(){a.redraw();}},0x113 if w==LIVE_TIMER=>{a.file_queue_tick();a.live_tick();},0x113 if w==GALLERY_TIMER=>a.gallery_tick(),0x113 if w==a.music.visual_timer_id()=>{let shown=a.music.visible||a.music_inline();let q=if shown{a.music.spectrum_rect(a.music_rect(),a.layout().scale)}else{None};if a.music.visual_tick(q.is_some()){if let Some(q)=q{InvalidateRect(hwnd,&q,0);}}},0x113 if w==a.other_music.timer_id()=>{a.other_music.tick(false);a.other_music.set_timer(false);a.sync_audio_policy();},0x113 if w==a.music.timer_id()=>{let shown=a.music.visible||a.music_inline();let visual=shown&&a.music.renderable();a.music.tick(visual);a.music.set_timer(shown);if visual{a.redraw();}else{a.sync_title();}},0x319=>{let cmd=((l as u32>>16)&0xfff) as u32;if matches!(cmd,1|2){return a.browser_history(cmd==1);}if (a.music.active()||a.other_music.active())&&a.video.as_ref().map_or(true,|v|v.silent)&&matches!(cmd,11|12|13|14|46|47){let player=if a.other_music.wants_play()&&!a.music.wants_play()||!a.music.active(){&mut a.other_music}else{&mut a.music};match cmd{11=>player.step(true),12=>player.step(false),13=>player.stop(),14=>player.toggle(),46=>player.resume_play(),47=>player.pause(),_=>{}}a.redraw();return true;}return false;},WM_VIDEO_ERROR=>{if a.other_music.owns(w){a.other_music.error(w,l as i32,false);a.other_music.set_timer(false);a.sync_audio_policy();return true;}if a.music.owns(w){a.music.error(w,l as i32,false);a.redraw();return true;}if a.video.as_ref().is_some_and(|v|v.token==w){a.video.take();a.video_error=Some(if l as u32==0xc00d4e85{"Audio device is in use (0xc00d4e85). Close other exclusive audio apps, then reopen video.".into()}else{format!("Video playback failed: {:#x}. Esc to return, Enter in list to open externally.",l as i32)});InvalidateRect(hwnd,null(),0);}},WM_VIDEO_UI_TICK=>{if let Some(v)=a.video.as_ref().filter(|v|v.token==w&&!v.silent){v.update_timeline();}},WM_VIDEO_UI_SEEK=>{if let Some(v)=a.video.as_ref().filter(|v|v.token==w&&!v.silent){if !v.seek_absolute(l as i64){a.video_error=Some("Seek unavailable for this stream".into());InvalidateRect(hwnd,null(),0);}}},WM_VIDEO_TOGGLE=>{if let Some(v)=&a.video{if !v.silent{v.toggle();}}},WM_VIDEO_SEEK_ERROR=>{if a.other_music.owns(w){a.other_music.error(w,l as i32,true);a.other_music.set_timer(false);a.sync_audio_policy();return true;}if a.music.owns(w){a.music.error(w,l as i32,true);a.redraw();return true;}if a.video.as_ref().is_some_and(|v|v.token==w){if a.video.as_ref().is_some_and(|v|v.cancel_restart()){if let Some((path,_))=a.video_path.clone(){let r=a.video_rect();a.open_video(&path,r);}}else{a.video_error=Some(format!("Seek failed: {:#x}",l as i32));}InvalidateRect(hwnd,null(),0);}},WM_VIDEO_EVENT=>{if a.other_music.owns(w){a.other_music.event(w,l as i64);a.other_music.set_timer(false);a.sync_audio_policy();return true;}if a.music.owns(w){a.music.event(w,l as i64);a.redraw();return true;}if a.video.as_ref().is_some_and(|v|v.token==w){if l==6{if let Some(v)=&a.video{if v.silent{if !v.play(){a.video_error=Some("Silent video Play failed".into());a.video.take();}}else{v.audio(a.volume,a.muted);}}}else if l==11||l==3{let ok=if l==11{a.video.as_ref().is_some_and(|v|v.restart())}else{a.video.as_ref().is_some_and(|v|v.position_set())};if !ok{if let Some((path,_))=a.video_path.clone(){let r=a.video_rect();a.open_video(&path,r);}}}InvalidateRect(hwnd,null(),0);}},WM_ARCHIVE_COPY=>a.finish_archive_copy(),WM_PREVIEW=>{while let Ok(p)=a.worker.rx.try_recv(){if p.generation==a.generation{a.image_surface.take();a.preview=Some(p);}}a.sync_media();a.sync_text();InvalidateRect(hwnd,null(),0);},0x10=>{if a.file_queue.busy(){a.fail("File operations are still running. Cancel them or wait before closing Explorer (Ctrl+Shift+J).");return true;}if let Err(e)=session_state::save(a){alert(hwnd,&format!("Cannot save Explorer session: {e}"));}a.drop_registration.take();a.image_surface.take();a.video.take();a.music.shutdown();a.other_music.shutdown();DestroyWindow(hwnd);},_=>return false}true});if handled{0}else{DefWindowProcW(hwnd,msg,w,l)}}
pub(crate) fn ole_can_drop(p:Point)->bool{APP.with(|cell|cell.try_borrow().ok().and_then(|b|b.as_ref().map(|a|a.drop_destination(p).is_some())).unwrap_or(false))}
pub(crate) fn ole_receive(p:Point,paths:Vec<PathBuf>)->bool{APP.with(|cell|{let Ok(mut b)=cell.try_borrow_mut()else{return false;};let Some(a)=b.as_mut()else{return false;};a.receive_drop(p,paths,false,false)})}
pub unsafe fn run(){
let mut args=std::env::args_os().skip(1);
let first=args.next();
let new_window=first.as_deref()==Some(std::ffi::OsStr::new("--new-window"));
let requested=if new_window{args.next()}else{first};
let explicit=match requested{
    Some(value)=>match std::path::absolute(PathBuf::from(value)){
        Ok(path) if path.is_dir()=>Some(path),
        _=>{alert(0,"Directory does not exist or cannot be accessed.");std::process::exit(1);}
    },
    None=>None,
};
if !new_window{if let Some(path)=explicit.as_ref(){match tab_ipc::forward(path){
    Ok(true)=>return,
    Ok(false)=>{},
    Err(message)=>{alert(0,message);std::process::exit(1);}
}}}
SetProcessDpiAwarenessContext(-4);let ole=crate::drag_drop::Apartment::new();let inst=GetModuleHandleW(null());let class=wide("AuroraExplorerWindow");let wc=WndClass{style:8,proc:Some(wnd),cls_extra:0,wnd_extra:0,instance:inst,icon:0,cursor:LoadCursorW(0,32512usize as *const u16),background:0,menu:null(),name:class.as_ptr()};if RegisterClassW(&wc)==0{alert(0,"Cannot register Aurora Explorer window");return;}let hwnd=CreateWindowExW(0x40000,class.as_ptr(),wide("Aurora Explorer").as_ptr(),0x028f0000,100,100,1200,760,0,0,inst,null_mut());if hwnd==0{alert(0,"Cannot create Aurora Explorer window");return;}let restore=explicit.is_none();let path=explicit.unwrap_or_else(default_path);APP.with(|a|*a.borrow_mut()=Some(App::new(hwnd,inst,path)));let registration=if ole.ready(){crate::drag_drop::Registration::new(hwnd)}else{None};APP.with(|a|{if let Some(a)=a.borrow_mut().as_mut(){a.drop_registration=registration;}});DragAcceptFiles(hwnd,1);let dark:i32=1;if DwmSetWindowAttribute(hwnd,20,(&dark as *const i32).cast(),4)<0{let _=DwmSetWindowAttribute(hwnd,19,(&dark as *const i32).cast(),4);}let caption=color(BG);let _=DwmSetWindowAttribute(hwnd,35,(&caption as *const u32).cast(),4);SetWindowPos(hwnd,0,0,0,0,0,0x237);ShowWindow(hwnd,5);APP.with(|cell|{if let Some(a)=cell.borrow_mut().as_mut(){if restore{session_state::restore(a);}a.redraw();}});UpdateWindow(hwnd);let mut m:Msg=std::mem::zeroed();while GetMessageW(&mut m,0,0,0)>0{let intercepted=if instant_search::intercept(&m){true}else if m.message==0x100{APP.with(|a|{let Ok(mut a)=a.try_borrow_mut()else{return false;};let Some(a)=a.as_mut()else{return false;};let Some(e)=a.edit.as_ref().filter(|e|e.hwnd==m.hwnd)else{return false;};let music_filter=matches!(e.kind,EditKind::MusicFilter);if music_filter&&matches!(m.wparam,13|27|0x28){a.finish_edit(m.wparam!=27);return true;}let filtering=matches!(e.kind,EditKind::Filter(_));if filtering&&matches!(m.wparam,13|0x26|0x28){a.filter_to_list(m.wparam as u32);return true;}if matches!(m.wparam,13|27){a.finish_edit(m.wparam==13);return true;}false})}else{false};if !intercepted{TranslateMessage(&m);DispatchMessageW(&m);APP.with(|a|{if let Ok(mut a)=a.try_borrow_mut(){if let Some(a)=a.as_mut(){if a.edit.as_ref().is_some_and(|e|e.hwnd==m.hwnd&&matches!(e.kind,EditKind::Filter(_)|EditKind::MusicFilter)){a.sync_filter_edit();}a.sync_audio_policy();a.sync_player_smtc();}}});}}APP.with(|a|{a.borrow_mut().take();});crate::edit_theme::cleanup();}

#[cfg(test)]mod archive_preview_tests{use super::*;#[test]fn folder_and_archive_preview(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");let p=list_preview(&root).unwrap();assert!(p.entries.iter().any(|e|e.name=="browse.zip"));for name in ["browse.zip","browse.7z"]{let p=list_preview(&root.join(name)).unwrap();assert!(!p.truncated);assert!(p.entries.iter().any(|e|e.name=="folder"&&e.dir));assert!(p.entries.iter().any(|e|e.name=="hello.txt"&&!e.dir));}println!("FOLDER AND ARCHIVE PREVIEW PASS");}}

#[cfg(test)]mod sort_button_tests{use super::*;#[test]fn nav_and_path_do_not_overlap(){for scale in [96,120,144,168,192,240]{for w in [0,30,75,100,105,130,360,640,1000]{let l=Layout{side:Rect::default(),left:Rect::new(11,7,w,400),right:Rect::new(2000,7,w,400),tabs:Rect::default(),scale,hscroll:[false;2],list_font_size:LIST_FONT_DEFAULT};for i in [0,1]{let r=l.pane(i);let mut x=r.left;for j in 0..l.nav_count(i){let b=l.nav(i,j);assert_eq!(b.left,x);assert!(b.right<=r.right);if b.w()>0{assert!(b.has(b.left,b.top));assert!(!b.has(b.right,b.top));}x=b.right;}let path=l.path(i);assert_eq!(path.left,x);assert!(path.right<=r.right);}}}println!("FOLDER GROUP BUTTON GEOMETRY PASS");}}

#[cfg(test)]mod inline_player_focus_tests{use super::*;
 #[test]fn preview_player_policy(){
   use PreviewMode::{Files,Player};
   for mode in [Files,Player]{assert_eq!(next_preview(Some(mode),mode),None);assert_eq!(next_preview(None,mode),Some(mode));}
   assert_eq!(next_preview(Some(Files),Player),Some(Player));assert_eq!(next_preview(Some(Player),Files),Some(Files));
   for requested in [Files,Player]{assert_eq!(next_preview(next_preview(Some(requested),requested),requested),Some(requested));}
   assert_eq!(browser_mouse_button(1<<16),Some(true));assert_eq!(browser_mouse_button(2<<16),Some(false));assert_eq!(browser_mouse_button(3<<16),None);
   println!("EXCLUSIVE SIDE PANEL AND MOUSE HISTORY PASS");
   assert_eq!(player_shortcut(0x4d,true,false,false,false,false),Some(PlayerShortcut::Inline));
   assert_eq!(player_shortcut(0x4d,true,false,true,false,false),Some(PlayerShortcut::Full));
   assert_eq!(player_shortcut(0x4d,true,false,false,false,true),Some(PlayerShortcut::Inline));
   assert_eq!(player_shortcut(0x4d,true,false,true,false,true),Some(PlayerShortcut::Full));
   assert_eq!(player_shortcut(0x4d,true,true,false,false,false),Some(PlayerShortcut::Add));
   assert_eq!(player_shortcut(0x4d,true,true,false,false,true),Some(PlayerShortcut::Full));
   assert_eq!(player_shortcut(0x4d,false,false,false,false,false),None);
   assert_eq!(player_shortcut(0x4d,true,false,true,true,false),None);
   assert_eq!(player_shortcut(0x52,true,false,false,false,false),None);
   println!("INLINE PLAYER PREVIEW POLICY PASS");
 }
 #[test]fn foreground_panel_policy(){for foreground in [false,true]{for area in [false,true]{assert_eq!(panel_accent(foreground,area),foreground&&area);}}println!("FOREGROUND PANEL ACCENT PASS");}
}

#[cfg(test)]mod selection_gallery_tests{use super::*;#[test]fn range_and_gallery_policy(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");let mut t=Tab::new(root.clone());assert!(t.left.entries.len()>=3);t.left.select(0,false,false);t.left.select(2,false,true);assert_eq!(t.left.selection.iter().copied().collect::<Vec<_>>(),vec![0,1,2]);t.left.select(1,false,true);assert_eq!(t.left.selection.iter().copied().collect::<Vec<_>>(),vec![0,1]);t.right=Some(Pane::new(root));t.active=1;t.previous_active=1;t.hidden=false;t.split=false;t.preview_mode=PreviewMode::Player;t.close_gallery();assert_eq!(t.active,0);assert!(t.hidden&&!t.split);assert_eq!(t.preview_mode,PreviewMode::Files);assert!(t.right.is_some());println!("RANGE SELECTION AND GALLERY EXIT PASS");}}

// Versioned, bounded session storage. No additional worker or periodic timer.
// Paths and selection are stored by value (not row indexes) and restored against fresh listings.
mod session_state {
    use super::*;
    use std::io::{self, Read, Write};
    const MAGIC: &[u8] = b"AURORA_SESSION_1\0";
    const LIMIT: usize = 8*1024*1024;
    const HISTORY: usize = 128;
    const SELECTION: usize = 2048;
    fn invalid()->io::Error{io::Error::new(io::ErrorKind::InvalidData,"Invalid Aurora session")}
    fn path()->Option<PathBuf>{std::env::var_os("LOCALAPPDATA").map(|p|PathBuf::from(p).join("AuroraExplorer").join("session-v1.bin"))}
    struct Writer(Vec<u8>);
    impl Writer {
        fn n(&mut self,n:usize){self.0.extend_from_slice(&(n.min(u32::MAX as usize) as u32).to_le_bytes());}
        fn flag(&mut self,b:bool){self.n(b as usize);}
        fn string(&mut self,s:&str){self.n(s.len());self.0.extend_from_slice(s.as_bytes());}
        fn path(&mut self,p:&Path){self.string(&p.to_string_lossy());}
        fn paths(&mut self,paths:&[PathBuf],max:usize){let start=paths.len().saturating_sub(max);self.n(paths.len()-start);for p in &paths[start..]{self.path(p);}}
        fn optional_path(&mut self,p:Option<&Path>){self.flag(p.is_some());if let Some(p)=p{self.path(p);}}
        fn pane(&mut self,p:&Pane){
            self.path(&p.path);self.n(match p.column{Column::Name=>0,Column::Kind=>1,Column::Size=>2,Column::Modified=>3});self.flag(p.descending);self.flag(p.folders_first);self.string(&p.filter);self.n(p.scroll);
            self.paths(&p.back,HISTORY);self.paths(&p.forward,HISTORY);self.paths(&p.selected(),SELECTION);self.optional_path(p.current().map(|e|e.path.as_path()));self.optional_path(p.anchor.and_then(|i|p.entries.get(i)).map(|e|e.path.as_path()));
        }
    }
    struct Reader<'a>(&'a [u8]);
    impl<'a> Reader<'a>{
        fn bytes(&mut self,n:usize)->Option<&'a [u8]>{if n>self.0.len(){return None;}let (a,b)=self.0.split_at(n);self.0=b;Some(a)}
        fn n(&mut self)->Option<usize>{Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?)as usize)}
        fn bounded(&mut self,max:usize)->Option<usize>{self.n().filter(|&n|n<=max)}
        fn flag(&mut self)->Option<bool>{Some(self.bounded(1)?!=0)}
        fn string(&mut self)->Option<String>{let n=self.bounded(131072)?;let s=std::str::from_utf8(self.bytes(n)?).ok()?;if s.contains('\0'){return None;}Some(s.to_owned())}
        fn path(&mut self)->Option<PathBuf>{let p=PathBuf::from(self.string()?);p.is_absolute().then_some(p)}
        fn paths(&mut self,max:usize)->Option<Vec<PathBuf>>{let n=self.bounded(max)?;(0..n).map(|_|self.path()).collect()}
        fn optional_path(&mut self)->Option<Option<PathBuf>>{if self.flag()?{Some(Some(self.path()?))}else{Some(None)}}
        fn pane(&mut self)->Option<PaneState>{Some(PaneState{path:self.path()?,column:match self.bounded(3)?{0=>Column::Name,1=>Column::Kind,2=>Column::Size,_=>Column::Modified},descending:self.flag()?,folders:self.flag()?,filter:self.string()?,scroll:self.n()?,back:self.paths(HISTORY)?,forward:self.paths(HISTORY)?,selected:self.paths(SELECTION)?,cursor:self.optional_path()?,anchor:self.optional_path()?})}
    }
    struct PaneState{path:PathBuf,column:Column,descending:bool,folders:bool,filter:String,scroll:usize,back:Vec<PathBuf>,forward:Vec<PathBuf>,selected:Vec<PathBuf>,cursor:Option<PathBuf>,anchor:Option<PathBuf>}
    impl PaneState{
        fn restore(self)->Pane{
            // A removed or inaccessible folder remains visible with its existing
            // error message; it can be refreshed, or navigated away from.
            let mut p=Pane::new(self.path);p.back=self.back;p.forward=self.forward;p.folders_first=self.folders;
            if !self.filter.is_empty(){p.set_filter(&self.filter);}p.column=self.column;p.descending=!self.descending;p.sort(self.column);
            let selected:std::collections::BTreeSet<_>=self.selected.into_iter().collect();p.selection=p.entries.iter().enumerate().filter(|(_,e)|selected.contains(&e.path)).map(|(i,_)|i).collect();
            p.cursor=self.cursor.and_then(|q|p.entries.iter().position(|e|e.path==q));p.anchor=self.anchor.and_then(|q|p.entries.iter().position(|e|e.path==q)).or(p.cursor);p.scroll=self.scroll.min(p.entries.len().saturating_sub(1));p
        }
    }
    struct TabState{left:PaneState,right:Option<PaneState>,split:bool,hidden:bool,split_restore_hidden:bool,active:usize,previous:usize,mode:PreviewMode}
    impl TabState{fn restore(self)->Tab{let right=self.right.map(PaneState::restore);let has=right.is_some();Tab{id:next_tab_id(),left:self.left.restore(),right,split:self.split&&has,hidden:self.hidden,split_restore_hidden:self.split&&has&&self.split_restore_hidden,active:if has{self.active}else{0},previous_active:if has{self.previous}else{0},preview_mode:self.mode}}}
    struct State{tabs:Vec<TabState>,current:usize,sidebar:bool,focus:usize,bookmark_cursor:usize,bookmark_scroll:usize,weights:[Option<[i32;4]>;2],volume:f32,muted:bool,full_music:bool,gallery:bool,gallery_scroll:usize}
    fn encode(a:&App)->Vec<u8>{
        let mut w=Writer(MAGIC.to_vec());w.n(a.tab.len());w.n(a.current);w.flag(a.sidebar);w.n(a.focus);w.n(a.bookmark_cursor);w.n(a.bookmark_scroll);
        for weight in a.column_weights{w.flag(weight.is_some());if let Some(weight)=weight{for v in weight{w.n(v as usize);}}}
        w.n(a.volume.to_bits()as usize);w.flag(a.muted);w.flag(a.music.visible);w.flag(a.gallery.is_some());w.n(a.gallery.as_ref().map_or(0,|g|g.scroll));
        for t in &a.tab{w.flag(t.split);w.flag(t.hidden);w.n(t.active);w.n(t.previous_active);w.flag(t.preview_mode==PreviewMode::Player);w.pane(&t.left);w.flag(t.right.is_some());if let Some(p)=&t.right{w.pane(p);}}
        // Optional tagged tail: legacy sessions without a tail remain readable.
        let flags:Vec<bool>=a.tab.iter().map(|t|t.split&&t.split_restore_hidden).collect();
        write_split_tail(&mut w,&flags);
        w.0
    }
    fn write_split_tail(w:&mut Writer,flags:&[bool]){
        if flags.iter().any(|&v|v){w.0.extend_from_slice(b"SPL1");for &v in flags{w.flag(v);}}
    }
    fn read_split_tail(r:&mut Reader<'_>,tabs:&mut [TabState])->Option<()>{
        if r.0.is_empty(){return Some(());}
        if r.bytes(4)?!=b"SPL1"{return None;}
        for t in tabs{let hidden=r.flag()?;if hidden&&!t.split{return None;}t.split_restore_hidden=hidden;}
        r.0.is_empty().then_some(())
    }
    fn decode(data:&[u8])->Option<State>{
        if data.len()>LIMIT||!data.starts_with(MAGIC){return None;}let mut r=Reader(&data[MAGIC.len()..]);let count=r.bounded(64)?;if count==0{return None;}let current=r.bounded(count-1)?;let sidebar=r.flag()?;let focus=r.bounded(2)?;let bookmark_cursor=r.n()?;let bookmark_scroll=r.n()?;
        let mut weights=[None;2];for w in &mut weights{if r.flag()?{let mut a=[0;4];for v in &mut a{*v=r.bounded(20000)? as i32;if *v==0{return None;}}if !(a.iter().all(|&n|n<=10000)||a.iter().all(|&n|n>10000)){return None;}*w=Some(a);}}
        let volume=f32::from_bits(r.n()? as u32);if !volume.is_finite()||!(0.0..=1.0).contains(&volume){return None;}let muted=r.flag()?;let full_music=r.flag()?;let gallery=r.flag()?;let gallery_scroll=r.n()?;let mut tabs=Vec::with_capacity(count);
        for _ in 0..count{let split=r.flag()?;let hidden=r.flag()?;let active=r.bounded(1)?;let previous=r.bounded(1)?;let mode=if r.flag()?{PreviewMode::Player}else{PreviewMode::Files};let left=r.pane()?;let right=if r.flag()?{Some(r.pane()?)}else{None};tabs.push(TabState{left,right,split,hidden,split_restore_hidden:false,active,previous,mode});}
        read_split_tail(&mut r,&mut tabs)?;Some(State{tabs,current,sidebar,focus,bookmark_cursor,bookmark_scroll,weights,volume,muted,full_music,gallery,gallery_scroll})
    }
    pub(super) fn save(a:&App)->io::Result<()>{let f=path().ok_or_else(invalid)?;let data=encode(a);if data.len()>LIMIT{return Err(invalid());}fs::create_dir_all(f.parent().ok_or_else(invalid)?)?;let tmp=f.with_extension(format!("{}.tmp",std::process::id()));let result:io::Result<()>=(||{let mut out=fs::File::create(&tmp)?;out.write_all(&data)?;out.sync_all()?;drop(out);fs::rename(&tmp,&f)})();if result.is_err(){let _=fs::remove_file(&tmp);}result}
    pub(super) fn restore(a:&mut App){
        let Some(f)=path()else{return;};let Ok(file)=fs::File::open(f)else{return;};let mut data=Vec::new();if file.take((LIMIT+1)as u64).read_to_end(&mut data).is_err(){return;}let Some(s)=decode(&data)else{a.status="Session unreadable; using default folder".into();return;};
        a.tab=s.tabs.into_iter().map(TabState::restore).collect();a.current=s.current;a.sidebar=s.sidebar;a.focus=if s.focus==2&&s.sidebar{2}else if s.focus<2&&(a.file_slot(s.focus)||a.preview_slot()==Some(s.focus)){s.focus}else{a.active()};a.bookmark_cursor=s.bookmark_cursor.min(a.bookmarks.len().saturating_sub(1));a.bookmark_scroll=s.bookmark_scroll.min(a.bookmarks.len().saturating_sub(1));a.column_weights=s.weights;a.volume=s.volume;a.muted=s.muted;
        // Keep media audio opt-in: existing music library resumes on Play.
        a.music.visible=s.full_music;if a.music.visible{a.music.init();}else if s.gallery&&!a.t().pane(a.active()).archived{a.gallery=Some(Gallery::new(a.hwnd));a.sync_gallery();if let Some(g)=a.gallery.as_mut(){g.scroll=s.gallery_scroll;}a.sync_gallery();}
        let l=a.layout();let t=a.tm();t.left.scroll=t.left.scroll.min(t.left.entries.len().saturating_sub(l.rows(0)));if let Some(p)=t.right.as_mut(){p.scroll=p.scroll.min(p.entries.len().saturating_sub(l.rows(1)));}
    }
    #[cfg(test)]mod tests{use super::*;
        #[test]fn session_pane_roundtrip(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");let mut p=Pane::new(root.clone());p.folders_first=false;p.sort(Column::Name);p.set_filter(".zip");p.select(0,false,false);p.back.push(root.clone());p.forward.push(root.clone());let mut w=Writer(vec![]);w.pane(&p);let state=Reader(&w.0).pane().unwrap();let q=state.restore();assert_eq!(q.path,p.path);assert_eq!(q.column,p.column);assert_eq!(q.descending,p.descending);assert_eq!(q.filter,p.filter);assert_eq!(q.selected(),p.selected());assert_eq!(q.back,p.back);assert_eq!(q.forward,p.forward);assert!(!q.folders_first);for n in 0..w.0.len(){assert!(Reader(&w.0[..n]).pane().is_none());}println!("SESSION PANE ROUNDTRIP PASS");}
        #[test]fn session_multi_tab_codec(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");let p=Pane::new(root.clone());let mut w=Writer(MAGIC.to_vec());w.n(2);w.n(1);w.flag(true);w.n(2);w.n(1);w.n(0);w.flag(true);for n in [1000,2000,3000,4000]{w.n(n);}w.flag(true);for n in [10300,10100,10120,10180]{w.n(n);}w.n(0.75f32.to_bits()as usize);w.flag(true);w.flag(false);w.flag(true);w.n(3);for i in 0..2{w.flag(i==1);w.flag(false);w.n(i);w.n(i);w.flag(false);w.pane(&p);w.flag(i==1);if i==1{w.pane(&p);}}let st=decode(&w.0).unwrap();assert_eq!(st.current,1);assert_eq!(st.tabs.len(),2);assert_eq!(st.weights[0],Some([1000,2000,3000,4000]));assert_eq!(st.weights[1],Some([10300,10100,10120,10180]));assert!(st.gallery);assert!(st.tabs[1].split);assert_eq!(st.tabs[1].active,1);assert_eq!(st.tabs[1].right.as_ref().unwrap().path,root);for n in 0..w.0.len(){assert!(decode(&w.0[..n]).is_none());}assert!(!st.tabs[1].split_restore_hidden);let base=w.0.len();write_split_tail(&mut w,&[false,true]);let restored=decode(&w.0).unwrap().tabs.pop().unwrap().restore();assert!(restored.split&&restored.split_restore_hidden);let mut restored=restored;restored.toggle_split();assert!(restored.hidden&&!restored.split);for n in base+1..w.0.len(){assert!(decode(&w.0[..n]).is_none());}println!("SESSION SPLIT VISIBILITY PASS");println!("SESSION MULTI TAB CODEC PASS");}
    }
}

#[cfg(test)]mod gallery_drag_tests{use super::*;#[test]fn gallery_selection_excludes_non_media(){let root=std::env::temp_dir().join(format!("aurora-gallery-drag-{}",std::process::id()));fs::create_dir_all(&root).unwrap();for name in ["a.png","b.mp4","c.txt"]{fs::write(root.join(name),b"test").unwrap();}let mut p=Pane::new(root.clone());p.selection=(0..p.entries.len()).collect();retain_gallery_selection(&mut p);let paths=p.selected();assert_eq!(paths.len(),2);assert!(paths.iter().all(|p|is_image(p)||is_video(p)));fs::remove_dir_all(root).unwrap();println!("GALLERY DRAG MEDIA SELECTION PASS");}}

#[cfg(test)]
mod split_visibility_tests {
    use super::*;
    #[test]
    fn restores_prior_panel_and_focus() {
        let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
        for hidden in [false,true] {
            for mode in [PreviewMode::Files,PreviewMode::Player] {
                for active in [0,1] {
                    let mut t=Tab::new(root.clone());
                    t.right=Some(Pane::new(root.clone()));
                    t.active=active;t.hidden=hidden;t.preview_mode=mode;
                    for _ in 0..2 {
                        t.toggle_split();assert!(t.split&&!t.hidden);
                        assert!(aurora_explorer::preview_slot(t.split,t.hidden,t.active).is_none());
                        t.active=1-active;
                        t.toggle_split();assert!(!t.split);assert_eq!(t.hidden,hidden);assert_eq!(t.active,active);assert!(t.preview_mode==mode);
                        assert_eq!(aurora_explorer::preview_slot(t.split,t.hidden,t.active),if hidden{None}else{Some(1-active)});
                        assert!(t.right.is_some());
                    }
                }
            }
        }
        println!("SPLIT PREVIEW VISIBILITY PASS");
    }
}

#[cfg(test)]mod explorer_font_tests{
    use super::*;
    #[test]fn bounds_and_storage(){
        assert_eq!(list_font_step(LIST_FONT_MIN,-1),LIST_FONT_MIN);assert_eq!(list_font_step(LIST_FONT_MAX,1),LIST_FONT_MAX);
        assert_eq!(list_font_step(LIST_FONT_DEFAULT,1),18);assert_eq!(list_font_step(LIST_FONT_DEFAULT,-1),16);
        for invalid in ["", "12", "26", "-1", "17.5", "bad"]{assert_eq!(parse_list_font(invalid),None);}
        let root=std::env::temp_dir().join(format!("aurora-font-pref-{}",std::process::id()));let p=root.join("size.txt");
        for size in LIST_FONT_MIN..=LIST_FONT_MAX{write_list_font(&p,size).unwrap();assert_eq!(parse_list_font(&fs::read_to_string(&p).unwrap()),Some(size));}
        fs::remove_dir_all(root).unwrap();println!("EXPLORER FONT PERSISTENCE PASS");
    }
    #[test]fn keyboard_font_shortcuts(){
        for k in [0xbb,0x6b,0xbd,0x6d,0x41,0x25,0x27]{
            for ctrl in [false,true]{for shift in [false,true]{for alt in [false,true]{for central in [false,true]{
                let expected=if ctrl&&!alt&&central{match k{0xbb|0x6b=>Some(1),0xbd|0x6d if !shift=>Some(-1),_=>None}}else{None};
                assert_eq!(list_font_shortcut(k,ctrl,shift,alt,central),expected);
            }}}}
        }
        assert_eq!(list_font_step(17,list_font_shortcut(0xbb,true,false,false,true).unwrap()),18);
        assert_eq!(list_font_step(17,list_font_shortcut(0xbd,true,false,false,true).unwrap()),16);
        println!("EXPLORER FONT SHORTCUTS PASS");
    }
    #[test]fn shared_row_geometry(){
        let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");let pane=Pane::new(root);
        assert!(!pane.entries.is_empty());
        for scale in [96,120,144,168,192,240]{for size in LIST_FONT_MIN..=LIST_FONT_MAX{
            let l=Layout{side:Rect::default(),left:Rect::new(10,10,900,600),right:Rect::new(920,10,900,600),tabs:Rect::default(),scale,hscroll:[false;2],list_font_size:size};
            assert_eq!(l.row(0),l.u(ROW+size-LIST_FONT_DEFAULT));assert_eq!(l.row(1),l.row(0));assert_eq!(l.rows(0),l.rows(1));
            for i in 0..2{let d=l.data(i);assert_eq!(d.top,l.pane(i).top+l.u(HEADER)+l.row(i));assert_eq!(l.hit(i,d.left,d.top,&pane),Some(0));assert_eq!(l.hit(i,d.left,d.top-1,&pane),None);for n in 0..l.rows(i).min(pane.entries.len()){let y=d.top+n as i32*l.row(i);assert_eq!(l.hit(i,d.left,y,&pane),Some(n));assert_eq!(l.hit(i,d.left,y+l.row(i)-1,&pane),Some(n));}assert_eq!(l.path(i).left,l.nav(i,l.nav_count(i)-1).right);}
        }}println!("EXPLORER FONT GEOMETRY PASS");println!("SHARED EXPLORER FONT GEOMETRY PASS");
    }
}

#[cfg(test)] mod optimization_paint_tests {use super::*;#[test]fn dirty_bounds(){let r=Rect::new(0,0,1200,800);for p in [Rect::new(10,20,100,80),Rect::new(-10,-10,100,100),Rect::new(1190,790,100,100),Rect::default()]{let q=paint_region(r,p);assert!(q.w()>0&&q.h()>0&&q.left>=0&&q.top>=0&&q.right<=r.right&&q.bottom<=r.bottom);}let q=paint_region(r,Rect::new(10,20,100,80));assert_eq!((q.left,q.top,q.w(),q.h()),(10,20,100,80));println!("OPT DIRTY REGION PASS");}}

#[cfg(test)]mod file_queue_tests{use super::*;#[test]fn queued_cut_is_not_repeated(){let mut q=FileQueue::default();q.pending.push_back(FileTask{paths:vec![PathBuf::from("test")],kind:FileTaskKind::Transfer{dest:PathBuf::from("dest"),moving:true,clip:Some(42)},identities:vec![]});assert!(q.duplicate_cut(42));assert!(!q.duplicate_cut(43));assert!(q.busy());q.cancel_all();assert!(!q.busy());}}

// On-demand recursive search. No persistent index, no filesystem writes.
mod instant_search {
    use super::*;
    use std::sync::atomic::{AtomicU64,Ordering};
    use std::time::{Duration,Instant};
    use std::os::windows::fs::MetadataExt;
    const LIMIT:usize=5000;
    const TIMER:usize=0xA63A;
    const DEBOUNCE:Duration=Duration::from_millis(250);
    #[derive(Debug,Default)]
    struct Query{words:Vec<String>,ext:Vec<String>,kind:Option<bool>,min:Option<u64>,max:Option<u64>}
    fn size(s:&str)->Option<u64>{
        let at=s.find(|c:char|!c.is_ascii_digit()).unwrap_or(s.len());
        let n=s[..at].parse::<u64>().ok()?;
        let unit=match &s[at..]{""|"b"=>1,"kb"|"kib"=>1024,"mb"|"mib"=>1024*1024,"gb"|"gib"=>1024*1024*1024,_=>return None};
        n.checked_mul(unit)
    }
    fn tokens(s:&str)->Result<Vec<String>,String>{
        let mut out=vec![];let mut part=String::new();let mut quoted=false;
        for c in s.chars(){match c{'"'=>quoted=!quoted,c if c.is_whitespace()&&!quoted=>{if !part.is_empty(){out.push(std::mem::take(&mut part));}},_=>part.push(c)}}
        if quoted{return Err("Close the quotation mark".into());}if !part.is_empty(){out.push(part);}Ok(out)
    }
    impl Query{
        fn parse(s:&str)->Result<Self,String>{
            let mut q=Self::default();
            for t in tokens(&s.to_lowercase())?{
                if let Some(v)=t.strip_prefix("ext:"){
                    for e in v.split(','){let e=e.trim_start_matches('.');if e.is_empty(){return Err("Use ext:png or ext:png,jpg".into());}q.ext.push(e.into());}
                }else if let Some(v)=t.strip_prefix("type:"){
                    let k=match v{"file"=>false,"folder"|"dir"=>true,_=>return Err("Use type:file or type:folder".into())};
                    if q.kind.is_some_and(|old|old!=k){return Err("Conflicting type filters".into());}q.kind=Some(k);
                }else if let Some(v)=t.strip_prefix("min:"){q.min=Some(size(v).ok_or("Use min:10mb (integer size)")?);}
                else if let Some(v)=t.strip_prefix("max:"){q.max=Some(size(v).ok_or("Use max:1gb (integer size)")?);}
                else{q.words.push(t);}
            }
            if q.min.zip(q.max).is_some_and(|(a,b)|a>b){return Err("Minimum size exceeds maximum".into());}
            if q.kind==Some(true)&&(!q.ext.is_empty()||q.min.is_some()||q.max.is_some()){return Err("Folder size / extension filters are not supported".into());}Ok(q)
        }
        fn matches(&self,name:&str,path:&Path,dir:bool,bytes:u64)->bool{
            let n=name.to_lowercase();
            if self.kind.is_some_and(|v|v!=dir)||!self.words.iter().all(|s|n.contains(s)){return false;}
            if dir&&(!self.ext.is_empty()||self.min.is_some()||self.max.is_some()){return false;}
            if !self.ext.is_empty()&&!path.extension().is_some_and(|e|{let ext=e.to_string_lossy().to_lowercase();self.ext.iter().any(|x|x==&ext)}){return false;}
            !self.min.is_some_and(|v|bytes<v)&&!self.max.is_some_and(|v|bytes>v)
        }
    }
    #[derive(Debug)]struct Hit{path:PathBuf,name:String,dir:bool,bytes:u64}
    #[derive(Default,Debug)]struct Stats{visited:u64,skipped:u64,limited:bool}
    enum Event{Batch(Vec<Hit>),Done(Stats)}
    struct Job{root:PathBuf,q:Query,serial:u64,tx:mpsc::Sender<Event>}
    // A stack of directory iterators bounds memory even for wide directories.
    // Never follow junctions, symlinks or other reparse-point entries.
    fn scan(job:Job,epoch:&AtomicU64){
        let mut stats=Stats::default();let mut batch=Vec::with_capacity(32);let mut count=0usize;
        let mut stack=match fs::read_dir(&job.root){Ok(r)=>vec![r],Err(_)=>{stats.skipped+=1;let _=job.tx.send(Event::Done(stats));return;}};
        let mut last=Instant::now();
        while !stack.is_empty()&&epoch.load(Ordering::Relaxed)==job.serial{
            let item=stack.last_mut().and_then(|r|r.next());
            let Some(item)=item else{stack.pop();continue;};
            let Ok(e)=item else{stats.skipped+=1;continue;};stats.visited+=1;
            let Ok(m)=e.metadata() else{stats.skipped+=1;continue;};
            if m.file_attributes()&0x400!=0{stats.skipped+=1;continue;}
            let path=e.path();let dir=m.is_dir();let name=e.file_name().to_string_lossy().into_owned();
            if job.q.matches(&name,&path,dir,m.len()){
                batch.push(Hit{path:path.clone(),name,dir,bytes:m.len()});count+=1;
                if count>=LIMIT{stats.limited=true;break;}
            }
            if !batch.is_empty()&&(batch.len()>=32||last.elapsed()>=Duration::from_millis(45)){
                if job.tx.send(Event::Batch(std::mem::take(&mut batch))).is_err(){return;}last=Instant::now();
            }
            if dir{if stack.len()>=128{stats.skipped+=1;}else{match fs::read_dir(&path){Ok(r)=>stack.push(r),Err(_)=>{stats.skipped+=1;}}}}
        }
        if epoch.load(Ordering::Relaxed)!=job.serial{return;}
        if !batch.is_empty(){let _=job.tx.send(Event::Batch(batch));}let _=job.tx.send(Event::Done(stats));
    }
    struct Search{hwnd:H,edit:H,font:H,dpi:i32,root:PathBuf,raw:String,epoch:Arc<AtomicU64>,jobs:mpsc::Sender<Job>,rx:Option<mpsc::Receiver<Event>>,pending:Option<(Instant,Query)>,hits:Vec<Hit>,sel:Option<usize>,scroll:usize,drag:Option<i32>,gg:Option<Instant>,notice:String}
    impl Drop for Search{fn drop(&mut self){self.epoch.fetch_add(1,Ordering::Relaxed);if self.font!=0{unsafe{DeleteObject(self.font);}}}}
    thread_local!{static STATE:RefCell<Option<Search>>=const{RefCell::new(None)};static ACTION:RefCell<Option<PathBuf>>=const{RefCell::new(None)};}
    pub(super) fn take_action()->Option<PathBuf>{ACTION.with(|a|a.borrow_mut().take())}
    impl Search{
        fn u(&self,n:i32)->i32{(n*self.dpi+48)/96}
        fn bounds(&self)->Rect{let mut r=Rect::default();unsafe{GetClientRect(self.hwnd,&mut r);}r}
        fn area(&self)->Rect{let r=self.bounds();Rect::new(self.u(12),self.u(128),r.w()-self.u(24),(r.h()-self.u(164)).max(0))}
        fn row(&self)->i32{self.u(48).max(1)}
        fn rows(&self)->usize{(self.area().h()/self.row()).max(1) as usize}
        fn bar(&self)->Option<VScroll>{VScroll::new(self.area(),self.dpi,self.rows(),self.hits.len().saturating_sub(self.rows()),self.scroll)}
        fn clamp(&mut self){self.scroll=self.scroll.min(self.hits.len().saturating_sub(self.rows()));}
        fn keep(&mut self){if let Some(i)=self.sel{if i<self.scroll{self.scroll=i;}else if i>=self.scroll+self.rows(){self.scroll=i+1-self.rows();}}self.clamp();}
        fn repaint(&self){unsafe{InvalidateRect(self.hwnd,null(),0);}}
        fn read_input(&mut self){
            if self.edit==0{return;}let raw=App::edit_value(self.edit);if raw==self.raw{return;}
            self.raw=raw;self.epoch.fetch_add(1,Ordering::Relaxed);self.rx=None;self.pending=None;self.hits.clear();self.sel=None;self.scroll=0;self.drag=None;
            if unsafe{GetCapture()}==self.hwnd{unsafe{ReleaseCapture();}}
            self.notice=if self.raw.trim().is_empty(){"Enter a name or filter to search".into()}else{match Query::parse(&self.raw){Ok(q)=>{self.pending=Some((Instant::now(),q));"Searching...".into()},Err(e)=>e}};self.repaint();
        }
        fn tick(&mut self){
            self.read_input();
            if self.pending.as_ref().is_some_and(|(t,_)|t.elapsed()>=DEBOUNCE){
                let (_,q)=self.pending.take().unwrap();let(tx,rx)=mpsc::channel();let serial=self.epoch.load(Ordering::Relaxed);
                if self.jobs.send(Job{root:self.root.clone(),q,serial,tx}).is_ok(){self.rx=Some(rx);}else{self.notice="Search worker stopped".into();self.repaint();}
            }
            let mut changed=false;let mut done=false;
            if let Some(rx)=&self.rx{for _ in 0..64{match rx.try_recv(){
                Ok(Event::Batch(mut hits))=>{self.hits.append(&mut hits);changed=true;},
                Ok(Event::Done(s))=>{self.notice=format!("{} results{} | {} checked | {} skipped",self.hits.len(),if s.limited{" (limit reached)"}else{""},s.visited,s.skipped);done=true;changed=true;break;},
                Err(mpsc::TryRecvError::Empty)=>break,Err(mpsc::TryRecvError::Disconnected)=>{self.notice="Search stopped".into();done=true;changed=true;break;}
            }}}
            if done{self.rx=None;}else if changed{self.notice=format!("{} results | Searching...",self.hits.len());}
            if changed{self.clamp();self.repaint();}
        }
        unsafe fn resize(&mut self){let r=self.bounds();if self.edit!=0{SetWindowPos(self.edit,0,self.u(12),self.u(34),(r.w()-self.u(24)).max(1),self.u(30),0x14);}self.clamp();self.repaint();}
        unsafe fn paint(&self){
            let mut ps:Paint=std::mem::zeroed();let screen=BeginPaint(self.hwnd,&mut ps);if screen==0{return;}
            let r=self.bounds();let mem=CreateCompatibleDC(screen);let bmp=if mem!=0&&r.w()>0&&r.h()>0{CreateCompatibleBitmap(screen,r.w(),r.h())}else{0};
            let dc=if bmp!=0{mem}else{screen};let old_bmp=if bmp!=0{SelectObject(dc,bmp)}else{0};let old_font=if self.font!=0{SelectObject(dc,self.font)}else{0};SetBkMode(dc,1);
            fill(dc,r,BG);let u=|n|self.u(n);let line=|y,h|Rect::new(u(12),u(y),r.w()-u(24),u(h));
            text(dc,&format!("Search in: {}",self.root.display()),line(4,26),CYAN,0x8024);
            fill(dc,line(32,34),LINE);
            text(dc,"Name or phrase  |  ext:png,jpg  |  type:folder  |  min:10mb  max:2gb",line(67,25),DIM,0x8024);
            text(dc,&self.notice,line(96,27),TXT,0x8024);
            let a=self.area();fill(dc,a,0x121212);let width=a.w()-u(16);
            for (j,h) in self.hits.iter().skip(self.scroll).take(self.rows()).enumerate(){let y=a.top+j as i32*self.row();if y+self.row()>a.bottom{break;}
                let rr=Rect::new(a.left,y,width,self.row()-1);if self.sel==Some(self.scroll+j){fill(dc,rr,SEL);}else if j%2==0{fill(dc,rr,BG);}
                let size=if h.dir{"Folder".into()}else{human_size(h.bytes)};
                text(dc,&h.name,Rect::new(rr.left+u(6),y,rr.w()-u(115),u(25)),TXT,0x8024);
                text(dc,&size,Rect::new(rr.right-u(105),y,u(99),u(25)),DIM,0x8026);
                let rel=h.path.strip_prefix(&self.root).unwrap_or(&h.path);
                text(dc,&rel.to_string_lossy(),Rect::new(rr.left+u(6),y+u(25),rr.w()-u(12),u(20)),DIM,0x8024);
            }
            if let Some(b)=self.bar(){b.draw(dc);}
            text(dc,"Enter: open   Shift+Enter: parent   Ctrl+C: copy file   Ctrl+Shift+C: path   Esc: close",Rect::new(u(12),r.bottom-u(33),r.w()-u(24),u(29)),DIM,0x8024);
            if old_font!=0{SelectObject(dc,old_font);}if bmp!=0{BitBlt(screen,0,0,r.w(),r.h(),dc,0,0,0xcc0020);SelectObject(mem,old_bmp);DeleteObject(bmp);}if mem!=0{DeleteDC(mem);}EndPaint(self.hwnd,&ps);
        }
        unsafe fn activate(&mut self,parent:bool){
            self.read_input();let Some(h)=self.sel.and_then(|i|self.hits.get(i))else{return;};
            if parent||h.dir{let path=if parent{h.path.parent().map(Path::to_path_buf)}else{Some(h.path.clone())};if let Some(path)=path{ACTION.with(|a|*a.borrow_mut()=Some(path));PostMessageW(self.hwnd,0x10,0,0);}}
            else{let rc=ShellExecuteW(self.hwnd,null(),pathw(&h.path).as_ptr(),null(),null(),1);if rc<=32{self.notice=format!("Cannot open result (Shell error {rc})");self.repaint();}}
        }
        unsafe fn keys(&mut self,k:u32,repeat:bool)->bool{
            let ctrl=key(0x11);let shift=key(0x10);let alt=key(0x12);if k!=0x47{self.gg=None;}if alt{return false;}
            if k==0x1b{PostMessageW(self.hwnd,0x10,0,0);return true;}
            if ctrl&&k==0x46{SetFocus(self.edit);SendMessageW(self.edit,0xb1,0,-1);return true;}
            self.read_input();
            if !ctrl&&matches!(k,0x26|0x28|0x21|0x22|0x24|0x23){if !self.hits.is_empty(){let n=self.hits.len();let i=self.sel.unwrap_or(if k==0x26{n-1}else{0});let next=if self.sel.is_none()&&matches!(k,0x26|0x28){i}else{match k{0x26=>i.saturating_sub(1),0x28=>(i+1).min(n-1),0x21=>i.saturating_sub(self.rows()),0x22=>(i+self.rows()).min(n-1),0x24=>0,_=>n-1}};self.sel=Some(next);self.keep();SetFocus(self.hwnd);self.repaint();}return true;}
            if k==0x0d&&!ctrl{if self.sel.is_none()&&!self.hits.is_empty(){self.sel=Some(0);}if !repeat{self.activate(shift);}return true;}
            if ctrl&&k==0x43{if let Some(h)=self.sel.and_then(|i|self.hits.get(i)){let ok=if shift{copy_text(self.hwnd,&h.path.to_string_lossy())}else{clip_write(self.hwnd,std::slice::from_ref(&h.path),false).is_ok()};self.notice=if ok{"Copied".into()}else{"Clipboard unavailable".into()};self.repaint();}return true;}
            if k==0x47&&!ctrl&&!shift&&!repeat{let now=Instant::now();if self.gg.take().is_some_and(|t|now.duration_since(t)<Duration::from_millis(450)){self.scroll=0;self.repaint();}else{self.gg=Some(now);}return true;}self.gg=None;false
        }
    }
    // The native EDIT retains text editing, selection, clipboard and IME.
    pub(super) unsafe fn intercept(m:&Msg)->bool{
        if m.message!=0x100{return false;}
        STATE.with(|cell|{let Ok(mut state)=cell.try_borrow_mut()else{return false;};let Some(s)=state.as_mut().filter(|s|m.hwnd==s.edit)else{return false;};
            let k=m.wparam as u32;if matches!(k,0x1b|0x0d|0x26|0x28|0x21|0x22){s.keys(k,m.lparam&(1isize<<30)!=0)}else{false}
        })
    }
    unsafe extern "system" fn proc(h:H,m:u32,w:W,l:L)->L{
        if m==0x14{return 1;}if m==0x133{return crate::edit_theme::color_edit(w as H);}
        if m==0x10{DestroyWindow(h);return 0;}
        if m==2{KillTimer(h,TIMER);STATE.with(|c|{if let Ok(mut s)=c.try_borrow_mut(){if s.as_ref().is_some_and(|s|s.hwnd==h){s.take();}}});return 0;}
        let handled=STATE.with(|cell|{let Ok(mut state)=cell.try_borrow_mut()else{return false;};let Some(s)=state.as_mut().filter(|s|s.hwnd==h)else{return false;};match m{
            0xf=>s.paint(),0x5=>s.resize(),0x113 if w==TIMER=>s.tick(),0x100=>{return s.keys(w as u32,l&(1isize<<30)!=0);},
            0x201|0x203=>{s.read_input();let p=point(l);SetFocus(h);if let Some((b,off))=s.bar().and_then(|b|b.grab(p).map(|o|(b,o))){s.scroll=b.position(p.y,off);s.drag=Some(off);SetCapture(h);}else if s.area().has(p.x,p.y){let row=((p.y-s.area().top)/s.row()) as usize;let i=s.scroll+row;if row<s.rows()&&i<s.hits.len(){s.sel=Some(i);if m==0x203{s.activate(false);}}}s.repaint();},
            0x200=>{if let Some(off)=s.drag{if let Some(b)=s.bar(){s.scroll=b.position(point(l).y,off);s.repaint();}}},
            0x202=>{if s.drag.take().is_some()&&GetCapture()==h{ReleaseCapture();}},0x215=>{s.drag=None;},
            0x20a=>{let delta=((w>>16) as u16 as i16) as i32;let step=if delta>0{-3}else if delta<0{3}else{0};s.scroll=s.scroll.saturating_add_signed(step);s.clamp();s.repaint();},
            _=>return false
        }true});if handled{0}else{DefWindowProcW(h,m,w,l)}
    }
    pub(super) unsafe fn show(owner:H,root:PathBuf)->Result<(),String>{
        let existing=STATE.with(|c|c.borrow().as_ref().map(|s|s.hwnd));if let Some(h)=existing{DestroyWindow(h);}
        let inst=GetModuleHandleW(null());let class=wide("AuroraInstantSearch");let wc=WndClass{style:8,proc:Some(proc),cls_extra:0,wnd_extra:0,instance:inst,icon:0,cursor:LoadCursorW(0,32512usize as *const u16),background:0,menu:null(),name:class.as_ptr()};RegisterClassW(&wc);
        let mut bounds=Rect::default();GetWindowRect(owner,&mut bounds);let dpi=GetDpiForWindow(owner).max(96) as i32;let u=|n:i32|(n*dpi+48)/96;let width=bounds.w().min(u(1000)).max(u(440));let height=bounds.h().min(u(720)).max(u(300));
        let h=CreateWindowExW(0x80,class.as_ptr(),wide("Aurora Explorer / Instant Search").as_ptr(),0x00cf0000,bounds.left+(bounds.w()-width)/2,bounds.top+(bounds.h()-height)/2,width,height,owner,0,inst,null_mut());if h==0{return Err("Cannot create search window".into());}
        let dark=1i32;let caption=color(BG);let _=DwmSetWindowAttribute(h,20,(&dark as *const i32).cast(),4);let _=DwmSetWindowAttribute(h,35,(&caption as *const u32).cast(),4);
        let font=choose_font(dpi);let edit=CreateWindowExW(0,wide("EDIT").as_ptr(),wide("").as_ptr(),0x50000080,u(12),u(34),width-u(24),u(30),h,101,inst,null_mut());
        if edit==0||!crate::edit_theme::attach(edit){DestroyWindow(h);if font!=0{DeleteObject(font);}return Err("Cannot initialize search input".into());}
        SendMessageW(edit,0x30,font as usize,1);SendMessageW(edit,0xc5,2048,0);
        let epoch=Arc::new(AtomicU64::new(0));let worker=epoch.clone();let (jobs,rx)=mpsc::channel::<Job>();
        if let Err(e)=thread::Builder::new().name("aurora-instant-search".into()).spawn(move||{while let Ok(mut job)=rx.recv(){while let Ok(newer)=rx.try_recv(){job=newer;}if worker.load(Ordering::Relaxed)==job.serial{scan(job,&worker);}}}){DestroyWindow(h);if font!=0{DeleteObject(font);}return Err(format!("Cannot start search worker: {e}"));}
        STATE.with(|c|*c.borrow_mut()=Some(Search{hwnd:h,edit,font,dpi,root,raw:String::new(),epoch,jobs,rx:None,pending:None,hits:vec![],sel:None,scroll:0,drag:None,gg:None,notice:"Enter a name or filter to search".into()}));
        if SetTimer(h,TIMER,80,0)==0{DestroyWindow(h);return Err("Cannot start search timer".into());}
        STATE.with(|c|{if let Some(s)=c.borrow_mut().as_mut(){s.resize();}});ShowWindow(h,5);SetFocus(edit);UpdateWindow(h);Ok(())
    }
    #[cfg(test)]mod tests{use super::*;
        #[test]fn filters(){let q=Query::parse("\"reze pool\" ext:mp4,mkv min:2mb max:1gb").unwrap();assert!(q.matches("Reze Pool.MP4",Path::new("Reze Pool.MP4"),false,3*1024*1024));assert!(!q.matches("Reze Pool.MP4",Path::new("Reze Pool.MP4"),false,10));assert!(!q.matches("Reze Pool.MP4",Path::new("Reze Pool.MP4"),true,3*1024*1024));assert!(Query::parse("min:2gb max:1mb").is_err());assert!(Query::parse("type:folder ext:png").is_err());assert!(Query::parse("\"open").is_err());}
        #[test]fn size_overflow(){assert_eq!(size("2gb"),Some(2147483648));assert_eq!(size("18446744073709551615gb"),None);assert_eq!(size("1.5mb"),None);}
        #[test]fn recursive_and_cancel(){let root=std::env::temp_dir().join(format!("aurora-search-test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));fs::create_dir(&root).unwrap();fs::create_dir(root.join("nested")).unwrap();fs::write(root.join("nested").join("Test.PNG"),b"abc").unwrap();fs::write(root.join("other.txt"),b"abc").unwrap();let epoch=AtomicU64::new(1);let(tx,rx)=mpsc::channel();scan(Job{root:root.clone(),q:Query::parse("ext:png").unwrap(),serial:1,tx},&epoch);let hits:Vec<_>=rx.into_iter().filter_map(|e|if let Event::Batch(h)=e{Some(h)}else{None}).flatten().collect();assert_eq!(hits.len(),1);assert_eq!(hits[0].name,"Test.PNG");let(tx,rx)=mpsc::channel();scan(Job{root:root.clone(),q:Query::parse("ext:png").unwrap(),serial:0,tx},&epoch);assert!(rx.into_iter().next().is_none());fs::remove_dir_all(root).unwrap();}
    }
}
