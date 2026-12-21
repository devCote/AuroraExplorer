//! Platform-independent file list and selection model.
pub mod archive;
use std::{collections::{BTreeSet,HashSet}, fs, io, path::{Path, PathBuf}, time::SystemTime};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry { pub path: PathBuf, pub name: String, pub dir: bool, pub kind: String, pub bytes: u64, pub modified: Option<SystemTime>, pub hidden: bool }
impl Entry {
    pub fn read(path: PathBuf) -> io::Result<Self> {
        let meta = fs::metadata(&path)?;
        Ok(Self::from_metadata(path, meta))
    }
    fn from_dir_entry(entry: fs::DirEntry) -> io::Result<Self> {
        let path = entry.path();
        // On Windows DirEntry::metadata uses the directory enumeration data.
        // Preserve the old follow-link behavior for reparse points.
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            let meta = entry.metadata()?;
            if meta.file_attributes() & 0x400 != 0 { return Self::read(path); }
            Ok(Self::from_metadata(path, meta))
        }
        #[cfg(not(windows))]
        Self::read(path)
    }
    fn from_metadata(path: PathBuf, meta: fs::Metadata) -> Self {
        let dir = meta.is_dir();
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        let kind = if dir { "Folder".into() } else { path.extension().map(|x|x.to_string_lossy().to_lowercase()).filter(|x|!x.is_empty()).unwrap_or_else(||"File".into()) };
        #[cfg(windows)]
        let hidden = { use std::os::windows::fs::MetadataExt; meta.file_attributes() & 0x2 != 0 };
        #[cfg(not(windows))]
        let hidden = false;
        Self {path,name,dir,kind,bytes:meta.len(),modified:meta.modified().ok(),hidden}
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Column { Name, Kind, Size, Modified }
fn next_listing_revision()->u64{static NEXT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed)}
#[derive(Clone)]
pub struct Pane { pub path: PathBuf, pub archived: bool, pub entries: Vec<Entry>, pub selection: BTreeSet<usize>, pub cursor: Option<usize>, pub anchor: Option<usize>, pub scroll: usize, pub column: Column, pub descending: bool, pub folders_first: bool, pub back: Vec<PathBuf>, pub forward: Vec<PathBuf>, pub error: String, pub filter: String, unfiltered: Option<Vec<Entry>>, listing_revision:u64 }
impl Pane {
    pub fn empty(path:PathBuf)->Self{Self{path,archived:false,entries:vec![],selection:BTreeSet::new(),cursor:None,anchor:None,scroll:0,column:Column::Modified,descending:true,folders_first:true,back:vec![],forward:vec![],error:String::new(),filter:String::new(),unfiltered:None,listing_revision:next_listing_revision()}}
    /// Changes whenever the model replaces or reorders the visible listing.
    pub fn listing_revision(&self)->u64{self.listing_revision}
    pub fn new(path:PathBuf)->Self{let mut p=Self::empty(path);if let Err(e)=p.refresh(){p.error=e.to_string();}p}
    /// Enumerate, filter and sort on the caller's worker thread.
    pub fn load_snapshot(path:PathBuf,column:Column,descending:bool,folders:bool,filter:String)->io::Result<Self>{
        let entries=Self::load(&path)?;let archived=!path.is_dir();let mut p=Self::empty(path);
        p.archived=archived;p.column=column;p.descending=descending;p.folders_first=folders;p.filter=filter;
        p.replace_entries(entries);p.sort_inner();Ok(p)
    }
    /// Commit a worker snapshot on the UI thread. Selection and the top row are
    /// recovered by path, never by an index from a previous listing.
    pub fn apply_snapshot(&mut self,mut loaded:Self,refresh:bool,history:Option<bool>)->bool{
        if refresh&&self.path!=loaded.path{return false;}
        let (column,descending,filter)=if refresh{(self.column,self.descending,self.filter.clone())}else{(Column::Modified,true,String::new())};
        if loaded.column!=column||loaded.descending!=descending||loaded.folders_first!=self.folders_first||loaded.filter!=filter{
            let raw=loaded.unfiltered.take().unwrap_or_else(||std::mem::take(&mut loaded.entries));
            loaded.column=column;loaded.descending=descending;loaded.folders_first=self.folders_first;loaded.filter=filter;
            loaded.replace_entries(raw);loaded.sort_inner();
        }
        if refresh{
            if self.entries==loaded.entries&&self.unfiltered==loaded.unfiltered&&self.archived==loaded.archived&&self.error.is_empty(){return false;}
            let selected=self.selected();let cursor=self.current().map(|e|e.path.clone());
            let anchor=self.anchor.and_then(|i|self.entries.get(i)).map(|e|e.path.clone());
            let top=if self.scroll>0{self.entries.get(self.scroll).map(|e|e.path.clone())}else{None};
            self.entries=loaded.entries;self.unfiltered=loaded.unfiltered;self.archived=loaded.archived;
            self.selection=restore_selection(&self.entries,&selected);
            self.cursor=cursor.and_then(|p|self.entries.iter().position(|e|e.path==p));
            self.anchor=anchor.and_then(|p|self.entries.iter().position(|e|e.path==p)).or(self.cursor);
            self.scroll=top.and_then(|p|self.entries.iter().position(|e|e.path==p)).unwrap_or(self.scroll).min(self.entries.len().saturating_sub(1));
        }else{
            if let Some(back)=history{
                let stack=if back{&self.back}else{&self.forward};if stack.last()!=Some(&loaded.path){return false;}
                if back{self.back.pop();self.forward.push(self.path.clone());}else{self.forward.pop();self.back.push(self.path.clone());}
            }else if self.path!=loaded.path{self.back.push(self.path.clone());self.forward.clear();}
            self.path=loaded.path;self.archived=loaded.archived;self.column=loaded.column;self.descending=loaded.descending;self.filter=loaded.filter;
            self.entries=loaded.entries;self.unfiltered=loaded.unfiltered;self.reset_selection();
        }
        self.listing_revision=next_listing_revision();self.error.clear();true
    }
    fn load(path:&Path)->io::Result<Vec<Entry>> { if archive::location(path).is_some(){return archive::list(path);} Ok(fs::read_dir(path)?.filter_map(Result::ok).filter_map(|x|Entry::from_dir_entry(x).ok()).collect()) }
    fn sort_inner(&mut self){ self.listing_revision=next_listing_revision();let c=self.column; let d=self.descending; let folders_first=self.folders_first;
        if c==Column::Name {
            // Sort indices with one folded key per entry, then reorder in-place.
            // sort_by_cached_key preserves stable ordering for identical keys.
            use std::cmp::Reverse;
            if d {self.entries.sort_by_cached_key(|e|(!folders_first||!e.dir,Reverse(e.name.to_lowercase()),e.name.clone()));}
            else {self.entries.sort_by_cached_key(|e|(!folders_first||!e.dir,e.name.to_lowercase(),e.name.clone()));}
            return;
        }
        self.entries.sort_by(|a,b| { if folders_first { let group=b.dir.cmp(&a.dir); if group!=std::cmp::Ordering::Equal{return group;} } let v=match c {Column::Name=>unreachable!("name sort handled above"),Column::Kind=>a.kind.cmp(&b.kind),Column::Size=>a.bytes.cmp(&b.bytes),Column::Modified=>a.modified.cmp(&b.modified)}; (if d {v.reverse()} else {v}).then_with(||a.name.cmp(&b.name)) }); }
    // The source list is retained only while filtering; every index used by
    // selection, clipboard, gallery and file operations refers to visible entries.
    fn replace_entries(&mut self, entries:Vec<Entry>) {
        if self.filter.is_empty() { self.unfiltered=None; self.entries=entries; }
        else {
            let q=self.filter.to_lowercase();
            self.entries=entries.iter().filter(|e|matches_filter(e,&q)).cloned().collect();
            self.unfiltered=Some(entries);
        }
    }
    fn reset_filter_sort(&mut self) {
        self.filter.clear(); self.unfiltered=None;
        self.column=Column::Modified; self.descending=true;
    }
    pub fn set_filter(&mut self, query:&str) -> bool {
        if self.filter==query { return false; }
        let entries=self.unfiltered.take().unwrap_or_else(||std::mem::take(&mut self.entries));
        self.filter=query.to_owned();
        if query.is_empty(){self.column=Column::Modified;self.descending=true;}
        self.replace_entries(entries); self.sort_inner(); self.reset_selection(); true
    }
    pub fn clear_filter(&mut self) -> bool {
        if self.filter.is_empty() { return false; }
        self.column=Column::Modified; self.descending=true;
        self.set_filter("")
    }
    fn reset_selection(&mut self){self.selection.clear(); self.cursor=None; self.anchor=None;self.scroll=0;}
    pub fn refresh(&mut self)->io::Result<()> {let selected=self.selected(); let focus=self.current().map(|e|e.path.clone()); let entries=Self::load(&self.path)?;self.archived=!self.path.is_dir();self.replace_entries(entries);self.sort_inner(); self.selection=restore_selection(&self.entries,&selected);self.cursor=focus.and_then(|p|self.entries.iter().position(|e|e.path==p));self.anchor=self.cursor;self.scroll=self.scroll.min(self.entries.len().saturating_sub(1));self.error.clear();Ok(())}
    pub fn navigate(&mut self,path:PathBuf)->io::Result<()> {let entries=Self::load(&path)?; if self.path!=path {self.back.push(self.path.clone());self.forward.clear();}self.archived=!path.is_dir();self.path=path;self.reset_filter_sort();self.entries=entries;self.sort_inner();self.reset_selection();self.error.clear();Ok(())}
    pub fn history(&mut self,back:bool)->io::Result<()> {let target=if back {self.back.last()}else{self.forward.last()}.cloned(); if let Some(p)=target {let entries=Self::load(&p)?;if back{self.back.pop();self.forward.push(self.path.clone());}else{self.forward.pop();self.back.push(self.path.clone());}self.archived=!p.is_dir();self.path=p;self.reset_filter_sort();self.entries=entries;self.sort_inner();self.reset_selection();self.error.clear();}Ok(())}
    fn resort_preserving_selection(&mut self){let selected=self.selected();let focus=self.current().map(|e|e.path.clone());let anchor=self.anchor.and_then(|i|self.entries.get(i)).map(|e|e.path.clone());self.sort_inner();self.selection=restore_selection(&self.entries,&selected);self.cursor=focus.and_then(|p|self.entries.iter().position(|e|e.path==p));self.anchor=anchor.and_then(|p|self.entries.iter().position(|e|e.path==p)).or(self.cursor);self.scroll=0;}
    pub fn sort(&mut self,c:Column){if self.column==c {self.descending=!self.descending;}else{self.column=c;self.descending=c==Column::Modified;}self.resort_preserving_selection();}
    /// Switch grouping, returning to newest-first modification-date ordering.
    /// The grouping flag is independent of filters, navigation and refresh.
    pub fn toggle_folders_first(&mut self){self.folders_first=!self.folders_first;self.column=Column::Modified;self.descending=true;self.resort_preserving_selection();}
    pub fn select(&mut self,i:usize,ctrl:bool,shift:bool){if i>=self.entries.len(){return;} if shift{let a=self.anchor.or(self.cursor).unwrap_or(i);if !ctrl {self.selection.clear();} self.selection.extend(a.min(i)..=a.max(i));}else if ctrl{if !self.selection.remove(&i){self.selection.insert(i);}self.anchor=Some(i);}else{self.selection.clear();self.selection.insert(i);self.anchor=Some(i);}self.cursor=Some(i);}
    pub fn current(&self)->Option<&Entry>{self.cursor.and_then(|i|self.entries.get(i))}
    pub fn selected(&self)->Vec<PathBuf>{self.selection.iter().filter_map(|i|self.entries.get(*i)).map(|e|e.path.clone()).collect()}
    pub fn step(&mut self,delta:isize,shift:bool){if self.entries.is_empty(){return;}let i=match self.cursor{Some(i)=>(i as isize+delta).clamp(0,self.entries.len() as isize-1) as usize,None=>if delta<0 {self.entries.len()-1}else{0}}; self.select(i,false,shift);}
    pub fn keep_visible(&mut self,rows:usize){let rows=rows.max(1);if let Some(i)=self.cursor{if i<self.scroll{self.scroll=i;}else if i>=self.scroll+rows{self.scroll=i+1-rows;}}self.scroll=self.scroll.min(self.entries.len().saturating_sub(rows));}
}
// For large selections, exact Path equality with a transient hash index.
fn restore_selection(entries:&[Entry],selected:&[PathBuf])->BTreeSet<usize>{
    if selected.len()<32{return entries.iter().enumerate().filter(|(_,e)|selected.contains(&e.path)).map(|(i,_)|i).collect();}
    let lookup:HashSet<&Path>=selected.iter().map(PathBuf::as_path).collect();
    entries.iter().enumerate().filter(|(_,e)|lookup.contains(e.path.as_path())).map(|(i,_)|i).collect()
}
/// Filter syntax: #pic / #vid (known media extensions), .ext (exact
/// extension), . (hidden attribute or dot-name), otherwise name substring.
/// Matching uses Unicode lowercase, not file content or recursive scanning.
fn matches_filter(e:&Entry,q:&str)->bool {
    if q.is_empty() { return true; }
    let name=e.name.to_lowercase();
    match q {
        "#aud"=>!e.dir && is_audio(&e.path),
        "#pic"=>!e.dir && matches!(ext(&e.path).as_str(),
            "png"|"jpg"|"jpeg"|"jpe"|"jfif"|"webp"|"bmp"|"dib"|"gif"|"tif"|"tiff"|"avif"|"heic"|"heif"|"ico"|"cur"|"svg"|"svgz"|"jxl"|"apng"|"psd"|"tga"|"dds"|"exr"|"hdr"|"raw"|"dng"|"cr2"|"cr3"|"nef"|"arw"|"orf"|"raf"|"rw2"|"srw"|"pef"|"jp2"|"j2k"|"ppm"|"pgm"|"pbm"),
        "#vid"=>!e.dir && matches!(ext(&e.path).as_str(),
            "mp4"|"m4v"|"mov"|"mkv"|"avi"|"webm"|"wmv"|"mpeg"|"mpg"|"mpe"|"mpv"|"m2v"|"ts"|"m2ts"|"mts"|"vob"|"flv"|"f4v"|"asf"|"3gp"|"3g2"|"ogv"|"rm"|"rmvb"|"divx"|"mxf"|"m1v"|"mod"|"tod"),
        "."=>e.hidden||name.starts_with('.'),
        _ if q.starts_with('.')=>!e.dir&&name.ends_with(q),
        _=>name.contains(q),
    }
}
pub fn valid_name(s:&str)->bool {if s.is_empty()||s=="."||s==".."||s.ends_with(' ')||s.ends_with('.')||s.chars().any(|c|c<' '||"<>:\"/\\|?*".contains(c)){return false;}let base=s.split('.').next().unwrap_or("").to_ascii_uppercase();!matches!(base.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"COM1"|"COM2"|"COM3"|"COM4"|"COM5"|"COM6"|"COM7"|"COM8"|"COM9"|"LPT1"|"LPT2"|"LPT3"|"LPT4"|"LPT5"|"LPT6"|"LPT7"|"LPT8"|"LPT9"|"COM¹"|"COM²"|"COM³"|"LPT¹"|"LPT²"|"LPT³")}
pub fn human_size(n:u64)->String{if n<1024{return format!("{n} B");}let mut v=n as f64;let mut u="B";for unit in ["KiB","MiB","GiB","TiB"]{v/=1024.;u=unit;if v<1024.{break;}}format!("{v:.1} {u}")}
#[cfg(test)] mod tests { use super::*; #[test] fn names(){for n in ["..","CON.txt","a/b","a.","NUL","a:b","a*","COM1"]{assert!(!valid_name(n),"{n}");}assert!(valid_name("новая папка"));assert!(valid_name("test.safetensors"));} #[test] fn sizes(){assert_eq!(human_size(1024),"1.0 KiB");} #[test] fn selection_sort(){let dir=std::env::temp_dir().join(format!("aurora-model-{}",std::process::id()));fs::create_dir(&dir).unwrap();fs::write(dir.join("b.txt"),b"1").unwrap();fs::write(dir.join("a.txt"),b"12").unwrap();fs::create_dir(dir.join("folder")).unwrap();let mut p=Pane::new(dir.clone());assert_eq!(p.entries[0].name,"folder");p.select(1,false,false);let before=p.selected();p.sort(Column::Size);assert_eq!(p.selected(),before);assert!(p.navigate(dir.join("missing")).is_err());assert_eq!(p.path,dir);p.select(2,false,true);assert!(!p.selected().is_empty());fs::remove_dir_all(dir).unwrap();} }

/// A bounded, independently scrollable preview page. Offsets are byte positions.
pub const TEXT_PAGE_BYTES: usize = 128 * 1024;
#[derive(Debug)]
pub struct TextPage { pub text: String, pub next: u64, pub total: u64 }
fn ext(path:&Path)->String { path.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default() }
fn extension_is(path:&Path,choices:&[&str])->bool{path.extension().is_some_and(|x|{let x=x.to_string_lossy();choices.iter().any(|e|x.eq_ignore_ascii_case(e))})}
pub fn is_image(path:&Path)->bool{extension_is(path,&["png","jpg","jpeg","webp","bmp","gif","tif","tiff","avif","heic","ico"])}
pub fn is_video(path:&Path)->bool{extension_is(path,&["mp4","m4v","mov","mkv","avi","webm","wmv","mpeg","mpg"])}
pub fn is_text(path:&Path)->bool{extension_is(path,&["txt","rs","py","json","yaml","yml","toml","md","log","csv","ini","ps1","psm1","psd1","xml","js","ts","html","css","bat","cmd","srt","sh","c","cpp","h","hpp","sql","conf","cfg","env","nfo"])}
pub fn read_text_page(path:&Path,offset:u64)->io::Result<TextPage>{
    use std::io::{Read,Seek,SeekFrom};
    let mut f=fs::File::open(path)?;
    let total=f.metadata()?.len();
    let mut bom=[0u8;3]; let n=f.read(&mut bom)?;
    let utf16=if n>=2&&bom[..2]==[0xff,0xfe]{Some(true)}else if n>=2&&bom[..2]==[0xfe,0xff]{Some(false)}else{None};
    let skip=if utf16.is_some(){2}else if n==3&&bom==[0xef,0xbb,0xbf]{3}else{0};
    let mut start=offset.max(skip).min(total);
    if utf16.is_some()&&start<total&&(start-skip)%2!=0{start-=1;}
    f.seek(SeekFrom::Start(start))?;
    let mut b=Vec::with_capacity(TEXT_PAGE_BYTES);
    (&mut f).take(TEXT_PAGE_BYTES as u64).read_to_end(&mut b)?;
    if start+(b.len() as u64)<total {
        if let Some(le)=utf16 {
            if b.len()%2!=0 { b.pop(); }
            if b.len()>=2 { let q=[b[b.len()-2],b[b.len()-1]]; let v=if le{u16::from_le_bytes(q)}else{u16::from_be_bytes(q)}; if (0xd800..=0xdbff).contains(&v)||v==13{b.truncate(b.len()-2);} }
        } else {
            // Do not split a valid UTF-8 codepoint at a page boundary.
            let len=b.len(); let tail=len.saturating_sub(4);
            for i in (tail..len).rev(){let c=b[i]; if c&0xc0!=0x80{let expected=if c&0xe0==0xc0{2}else if c&0xf0==0xe0{3}else if c&0xf8==0xf0{4}else{1};if len-i<expected{b.truncate(i);}break;}}
            if b.last()==Some(&13){b.pop();}
        }
    }
    let next=start+b.len() as u64;
    let text=if let Some(le)=utf16 { let words:Vec<u16>=b.chunks_exact(2).map(|c|if le{u16::from_le_bytes([c[0],c[1]])}else{u16::from_be_bytes([c[0],c[1]])}).collect();String::from_utf16_lossy(&words) } else {String::from_utf8_lossy(&b).into_owned()};
    // Rich Edit represents paragraph boundaries as a single CR.
    let text=text.replace("\r\n","\n").replace('\r',"\n").replace('\0',"�").replace('\n',"\r");
    Ok(TextPage{text,next,total})
}
/// Lightweight lexical colors, not a parser. UTF-16 positions match Rich Edit.
pub fn syntax_spans(path:&Path,s:&str)->Vec<(usize,usize,u32)>{
    let e=ext(path); if !matches!(e.as_str(),"rs"|"py"|"ps1"|"psm1"|"psd1"|"json"|"yaml"|"yml"|"toml"|"js"|"ts"|"c"|"cpp"|"h"|"hpp"|"sh"|"sql"|"xml"|"html"|"css"){return vec![];}
    let hash=matches!(e.as_str(),"py"|"ps1"|"psm1"|"psd1"|"yaml"|"yml"|"toml"|"sh");
    let slash=matches!(e.as_str(),"rs"|"js"|"ts"|"c"|"cpp"|"h"|"hpp"|"css");
    let v:Vec<u16>=s.encode_utf16().take(65536).collect(); let mut i=0; let mut out=Vec::new();
    let word=|c:u16|c==95||(48..=57).contains(&c)||(65..=90).contains(&c)||(97..=122).contains(&c);
    while i<v.len()&&out.len()<2048 {let start=i;let c=v[i];let mut col=None;
        if (hash&&c==35)||(slash&&c==47&&v.get(i+1)==Some(&47)){while i<v.len()&&v[i]!=13{i+=1;}col=Some(0x829584);}
        else if c==34||c==39{ i+=1;while i<v.len()&&v[i]!=13{let ch=v[i];i+=1;if ch==92&&i<v.len()&&v[i]!=13{i+=1;}else if ch==c{break;}}col=Some(0xd7ba7d);}
        else if (48..=57).contains(&c){i+=1;while i<v.len()&&((48..=57).contains(&v[i])||v[i]==46){i+=1;}col=Some(0xb5cea8);}
        else if word(c)||c==36 {i+=1;while i<v.len()&&word(v[i]){i+=1;}let token=String::from_utf16_lossy(&v[start..i]);if c==36{col=Some(0x9cdcfe);}else if matches!(token.to_ascii_lowercase().as_str(),"fn"|"let"|"mut"|"pub"|"struct"|"enum"|"impl"|"use"|"mod"|"if"|"else"|"match"|"return"|"for"|"while"|"loop"|"const"|"static"|"unsafe"|"def"|"class"|"import"|"from"|"as"|"try"|"except"|"finally"|"catch"|"throw"|"function"|"param"|"true"|"false"|"null"|"none"|"break"|"continue"|"async"|"await"){col=Some(0x67e8f9);}}
        else{i+=1;}
        if let Some(c)=col {out.push((start,i,c));}
    }out
}
#[cfg(test)] mod preview_tests {use super::*;
#[test] fn image_types(){assert!(is_image(Path::new("A.PNG")));assert!(!is_image(Path::new("A.mp4")));assert!(is_text(Path::new("a.ps1")));}
#[test] fn paging_utf8(){let p=std::env::temp_dir().join(format!("aurora-preview-{}-utf8.txt",std::process::id()));let s=format!("{}😀\nend","x".repeat(TEXT_PAGE_BYTES-2));fs::write(&p,&s).unwrap();let a=read_text_page(&p,0).unwrap();let b=read_text_page(&p,a.next).unwrap();assert_eq!(a.next,(TEXT_PAGE_BYTES-2) as u64);assert_eq!(b.next,b.total);assert_eq!(format!("{}{}",a.text,b.text),s.replace('\n',"\r"));fs::remove_file(p).unwrap();}
#[test] fn paging_utf16(){let p=std::env::temp_dir().join(format!("aurora-preview-{}-utf16.txt",std::process::id()));let mut b=vec![255,254];let s="Привет😀\r\n";for c in s.encode_utf16(){b.extend(c.to_le_bytes());}fs::write(&p,b).unwrap();let a=read_text_page(&p,0).unwrap();assert_eq!(a.text,"Привет😀\r");assert_eq!(a.next,a.total);fs::remove_file(p).unwrap();}
#[test] fn syntax_utf16(){let v=syntax_spans(Path::new("a.rs"),"😀 let n = 42; // note\r");assert!(v.iter().any(|x|x.0==3&&x.1==6));assert!(v.iter().any(|x|x.2==0xb5cea8));}
}

pub fn adjacent_image(entries:&[Entry], pos:usize, forward:bool)->Option<usize>{
    if pos>=entries.len(){return None;}
    let image=|n:usize|!entries[n].dir&&is_image(&entries[n].path);
    if forward{(pos+1..entries.len()).find(|&n|image(n))}else{(0..pos).rev().find(|&n|image(n))}
}
#[cfg(test)] mod viewer_tests {use super::*;
#[test] fn skips_non_images(){let entries=["a.png","b.txt","c.JPG"].iter().map(|n|Entry{path:PathBuf::from(*n),name:n.to_string(),dir:false,kind:String::new(),bytes:0,modified:None,hidden:false}).collect::<Vec<_>>();assert_eq!(adjacent_image(&entries,0,true),Some(2));assert_eq!(adjacent_image(&entries,2,false),Some(0));assert_eq!(adjacent_image(&entries,2,true),None);assert_eq!(adjacent_image(&entries,0,false),None);}}

/// Focus order follows the visible horizontal columns: bookmarks, files, preview/second files.
pub fn focus_neighbor(focus:usize,right:bool,sidebar_visible:bool)->usize{match(focus,right){(2,true)=>0,(0,true)=>1,(1,false)=>0,(0,false) if sidebar_visible=>2,(2,false) if !sidebar_visible=>0,_=>focus}}
/// Fixed-cell wrapping for the terminal-style preview. Tabs consume four cells.
pub fn text_cells(c:char)->usize{if c=='\t'{4}else if matches!(c as u32,0x1100..=0x115f|0x2e80..=0xa4cf|0xac00..=0xd7a3|0xf900..=0xfaff|0xfe10..=0xfe6f|0xff01..=0xff60|0xffe0..=0xffe6|0x1f300..=0x1faff|0x20000..=0x3ffff){2}else{1}}
pub fn wrapped_rows(chars:&[char],cols:usize)->Vec<(usize,usize)>{let cols=cols.max(1);let mut rows=Vec::new();let mut start=0;let mut cells=0;for(i,&c)in chars.iter().enumerate(){if c=='\r'||c=='\n'{rows.push((start,i));start=i+1;cells=0;continue;}let n=text_cells(c);if i>start&&cells+n>cols{rows.push((start,i));start=i;cells=0;}cells+=n;}rows.push((start,chars.len()));rows}
#[cfg(test)]mod preview03_tests{use super::*;
#[test]fn focus_crosses_all_visible_panels(){assert_eq!(focus_neighbor(0,false,true),2);assert_eq!(focus_neighbor(2,true,true),0);assert_eq!(focus_neighbor(0,true,true),1);assert_eq!(focus_neighbor(1,false,true),0);assert_eq!(focus_neighbor(0,false,false),0);assert_eq!(focus_neighbor(1,true,true),1);}
#[test]fn wraps_text_without_dropping_characters(){let c:Vec<char>="abcd\ref\r\rghi".chars().collect();assert_eq!(wrapped_rows(&c,3),vec![(0,3),(3,4),(5,7),(8,8),(9,12)]);let c:Vec<char>="\taб".chars().collect();assert_eq!(wrapped_rows(&c,4),vec![(0,1),(1,3)]);}
#[test]fn media_extensions_are_distinct(){assert!(is_video(Path::new("TEST.MP4")));assert!(!is_image(Path::new("TEST.MP4")));assert!(is_text(Path::new("script.ps1")));assert!(!is_video(Path::new("script.ps1")));}}

/// Neighbor video in the current sorted file list, skipping directories and other formats.
pub fn adjacent_video(entries:&[Entry],pos:usize,forward:bool)->Option<usize>{if forward{entries.iter().enumerate().skip(pos.saturating_add(1)).find(|(_,e)|!e.dir&&is_video(&e.path)).map(|(i,_)|i)}else{entries.iter().enumerate().take(pos).rev().find(|(_,e)|!e.dir&&is_video(&e.path)).map(|(i,_)|i)}}
/// MFPlay positions use 100 ns units. Stay below the exact stream end.
pub fn seek_target(pos:i64,duration:i64,seconds:i64)->i64{pos.saturating_add(seconds.saturating_mul(10_000_000)).clamp(0,duration.saturating_sub(1).max(0))}
#[cfg(test)] mod v04_tests{use super::*;#[test]fn seeks_are_bounded(){assert_eq!(seek_target(20_000_000,100_000_000,-5),0);assert_eq!(seek_target(20_000_000,100_000_000,5),70_000_000);assert_eq!(seek_target(90_000_000,100_000_000,5),99_999_999);assert_eq!(seek_target(0,0,5),0);}#[test]fn video_neighbors(){let entries=["a.mp4","b.png","c.mkv"].iter().map(|n|Entry{path:PathBuf::from(*n),name:n.to_string(),dir:false,kind:String::new(),bytes:0,modified:None,hidden:false}).collect::<Vec<_>>();assert_eq!(adjacent_video(&entries,0,true),Some(2));assert_eq!(adjacent_video(&entries,2,false),Some(0));assert_eq!(adjacent_video(&entries,2,true),None);}}

/// Pane roles are separate from keyboard focus: preview follows the last active file list.
pub fn preview_slot(split:bool,hidden:bool,active:usize)->Option<usize>{if hidden||split{None}else{Some(1-active.min(1))}}
pub fn file_slot(split:bool,hidden:bool,active:usize,slot:usize)->bool{slot<2&&if hidden{slot==active}else{split||slot==active}}
#[cfg(test)] mod pane04_tests{use super::*;#[test]fn roles_follow_active_file_list(){assert_eq!(preview_slot(false,false,0),Some(1));assert_eq!(preview_slot(false,false,1),Some(0));assert!(file_slot(false,false,1,1));assert!(!file_slot(false,false,1,0));assert!(!file_slot(true,false,0,2));assert!(file_slot(true,false,0,1));assert_eq!(preview_slot(true,false,1),None);assert_eq!(preview_slot(false,true,1),None);assert!(!file_slot(true,true,1,0));assert!(file_slot(true,true,1,1));}}

/// Width of each visible tab, with a permanent empty area for dragging.
pub fn tab_width(available:i32, count:usize, preferred:i32, reserve:i32)->i32 {
    let count=count.max(1).min(i32::MAX as usize) as i32;
    let usable=available.max(0).saturating_sub(reserve.max(0).min(available.max(0)/3));
    preferred.max(1).min(usable/count).max(1)
}
/// Only the unused portion of the existing tab row initiates a native window move.
pub fn window_drag_hit(x:i32,y:i32,left:i32,top:i32,width:i32,height:i32,tab_width:i32,count:usize,blocked:bool)->bool {
    if blocked || width<=0 || height<=0 || x<left || y<top || y>=top.saturating_add(height) || x>=left.saturating_add(width) { return false; }
    let used=tab_width.max(1).saturating_mul(count.min(i32::MAX as usize) as i32);
    x>=left.saturating_add(used)
}
#[cfg(test)] mod frame042_tests {use super::*;
    #[test] fn only_blank_tab_strip_drags(){
        let w=tab_width(800,2,150,48);assert_eq!(w,150);
        let hit=|x,y,blocked|window_drag_hit(x,y,5,5,800,30,w,2,blocked);
        assert!(!hit(20,10,false));assert!(!hit(304,10,false));assert!(hit(305,10,false));
        assert!(!hit(400,4,false));assert!(!hit(400,35,false));assert!(!hit(805,10,false));assert!(!hit(400,10,true));
    }
    #[test] fn narrow_windows_reserve_drag_space(){
        let w=tab_width(180,3,150,48);assert_eq!(w,44);assert!(window_drag_hit(150,15,0,5,180,30,w,3,false));
        let w=tab_width(400,1,150,48);assert!(window_drag_hit(200,15,0,5,400,30,w,1,false));
    }
}

/// Reserve useful metadata widths before distributing the remaining width to Name.
/// All values are device pixels, DPI scales the nominal character budget.
pub fn column_widths(width:i32,dpi:i32)->[i32;4]{
    let w=width.max(0);let scale=dpi.max(1);let u=|n:i32|(n*scale+48)/96;
    let (kind,size,date)=if w>=u(520){(u(96),u(112),u(174))}
        else if w>=u(390){(u(68),u(100),u(104))}
        else if w>=u(290){(u(54),u(83),u(81))}
        else{(w*18/100,w*25/100,w*26/100)};
    [w-kind-size-date,kind,size,date]
}
/// User widths are proportional to available space; enforce a minimum
/// when the window becomes narrow and retain an exact total pixel budget.
pub fn fitted_columns(width:i32,dpi:i32,weights:Option<[i32;4]>)->[i32;4]{
    let w=width.max(0);let Some(a)=weights else{return column_widths(w,dpi);};
    if a.iter().any(|&n|n<=0||n>10000){return column_widths(w,dpi);}
    let min=((36*dpi.max(1)+48)/96).min(w/4);
    let rest=w-4*min;let sum:i64=a.iter().map(|&n|i64::from(n)).sum();
    let mut out=[min;4];let mut used=0;let mut cumulative=0i64;
    for i in 0..4{cumulative+=i64::from(a[i]);let end=(i64::from(rest)*cumulative/sum)as i32;out[i]+=end-used;used=end;}
    out
}
pub fn resize_column_weights(mut widths:[i32;4],boundary:usize,delta:i32,dpi:i32)->Option<[i32;4]>{
    if !(1..=3).contains(&boundary){return None;}let w=widths.iter().sum::<i32>();
    let min=((36*dpi.max(1)+48)/96).min(w/4);let left=boundary-1;let right=boundary;
    if widths[left]<min||widths[right]<min||w<=4*min{return None;}
    let change=delta.clamp(min-widths[left],widths[right]-min);widths[left]+=change;widths[right]-=change;
    let extra=w-4*min;Some(widths.map(|n|(((n-min).max(0)as i64*10000)/i64::from(extra)).clamp(1,10000)as i32))
}
#[cfg(test)]mod adjustable_column_tests{use super::*;#[test]fn resize_and_fit(){
 for dpi in [96,120,144,192,240]{for w in [0,50,150,300,600,1200,2400]{let a=fitted_columns(w,dpi,Some([5000,1000,1000,3000]));assert_eq!(a.iter().sum::<i32>(),w);assert!(a.iter().all(|n|*n>=0));for b in 1..4{for d in [-1000,-45,0,45,1000]{if let Some(weights)=resize_column_weights(a,b,d,dpi){let z=fitted_columns(w,dpi,Some(weights));assert_eq!(z.iter().sum::<i32>(),w);assert!(z.iter().all(|n|*n>=0));if d>0{assert!(z[b-1]>=a[b-1]-2);}if d<0{assert!(z[b-1]<=a[b-1]+2);}}}}}}
 println!("ADJUSTABLE COLUMN GEOMETRY PASS");}}
/// Date display preserves a complete shorter date when the full timestamp cannot fit.
pub fn compact_date(date:&str,width:i32)->String{
    if width>=174||date.len()!=16||!date.is_ascii(){return date.to_owned();}
    if width>=103{return date[..10].to_owned();}
    if width>=79{return format!("{}{}",&date[..6],&date[8..10]);}
    date[..5].to_owned()
}
/// Shortened size unit for narrow panes, never silently drops the numeric size.
pub fn column_size(n:u64,width:i32)->String{
    if width>=100{return human_size(n);}
    if n<1024{return format!("{n} B");}
    let mut v=n as f64;let mut unit="K";
    for u in ["K","M","G","T","P"]{v/=1024.0;unit=u;if v<1024.0{break;}}
    if width>=78{format!("{v:.1} {unit}")}else{format!("{v:.0}{unit}")}
}
/// Quick jump using the actual typed Unicode letter, case-insensitive.
/// The first match wins; repeating the same key cycles and wraps, not bulk-selects.
pub fn prefix_match(entries:&[Entry],c:char,current:Option<usize>,repeat:bool)->Option<usize>{
    let n=entries.len();if n==0{return None;}
    let prefix=c.to_lowercase().to_string();let start=if repeat{current.map(|i|(i+1)%n).unwrap_or(0)}else{0};
    (0..n).map(|k|(start+k)%n).find(|&i|entries[i].name.to_lowercase().starts_with(&prefix))
}
#[cfg(test)]mod v05_tests{use super::*;
#[test]fn columns_reserve_metadata_and_fit(){for dpi in [96,120,144,192]{for w in [150,260,300,400,540,750,1400]{let a=column_widths(w,dpi);assert_eq!(a.iter().sum::<i32>(),w);assert!(a.iter().all(|x|*x>=0));}}assert_eq!(column_widths(540,96),[158,96,112,174]);assert_eq!(compact_date("04.12.2026 13:45",104),"04.12.2026");assert_eq!(compact_date("04.12.2026 13:45",81),"04.12.26");assert_eq!(column_size(380*1024,83),"380.0 K");}
#[test]fn typed_letter_cycles_without_multiselect(){let e=["Alpha.txt","Beta.txt","bison.png","Grove.mp4","Бета.txt"].iter().map(|n|Entry{path:PathBuf::from(*n),name:n.to_string(),dir:false,kind:String::new(),bytes:0,modified:None,hidden:false}).collect::<Vec<_>>();assert_eq!(prefix_match(&e,'b',None,false),Some(1));assert_eq!(prefix_match(&e,'B',Some(1),true),Some(2));assert_eq!(prefix_match(&e,'b',Some(2),true),Some(1));assert_eq!(prefix_match(&e,'g',Some(1),false),Some(3));assert_eq!(prefix_match(&e,'б',None,false),Some(4));assert_eq!(prefix_match(&e,'z',None,false),None);assert_eq!(prefix_match(&[],'b',None,true),None);}
}

#[cfg(test)]
mod filter_tests {
    use super::*;
    fn entry(name:&str,dir:bool,hidden:bool,seconds:u64)->Entry {
        Entry{path:PathBuf::from(name),name:name.into(),dir,kind:if dir{"Folder".into()}else{ext(Path::new(name))},bytes:0,modified:Some(std::time::UNIX_EPOCH+std::time::Duration::from_secs(seconds)),hidden}
    }
    #[test]fn queries_match_only_intended_entries(){
        let e=[entry("Anima",true,false,1),entry("glima.txt",false,false,2),entry("ANIMA.JPG",false,false,3),entry("image.ZIP",false,false,4),entry("old.zip.bak",false,false,5),entry("movie.MP4",false,false,6),entry("folder.png",true,false,7),entry(".git",true,false,8),entry("hidden.bin",false,true,9),entry("photo.CR3",false,false,10),entry("clip.M2TS",false,false,11)];
        let names=|q:&str|e.iter().filter(|v|matches_filter(v,&q.to_lowercase())).map(|v|v.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names("IMA"),vec!["Anima","glima.txt","ANIMA.JPG","image.ZIP"]);
        assert_eq!(names("#PIC"),vec!["ANIMA.JPG","photo.CR3"]);
        assert_eq!(names("#vid"),vec!["movie.MP4","clip.M2TS"]);
        assert_eq!(names(".ZIP"),vec!["image.ZIP"]);
        assert_eq!(names("."),vec![".git","hidden.bin"]);
        assert!(names("#unknown").is_empty());
    }
    #[test]fn filter_navigation_and_selection(){
        let dir=std::env::temp_dir().join(format!("aurora-filter-{}",std::process::id()));
        fs::create_dir_all(dir.join("Anima")).unwrap();
        fs::write(dir.join("glima.txt"),b"x").unwrap();fs::write(dir.join("other.zip"),b"x").unwrap();
        let mut p=Pane::new(dir.clone());assert_eq!(p.column,Column::Modified);assert!(p.descending);
        p.select(0,false,false);assert!(p.set_filter("IMA"));assert_eq!(p.entries.len(),2);assert!(p.selected().is_empty());assert!(p.cursor.is_none());
        p.step(1,false);assert_eq!(p.cursor,Some(0));p.step(1,false);assert_eq!(p.cursor,Some(1));assert_eq!(p.entries.len(),2);assert_eq!(p.filter,"IMA");
        p.refresh().unwrap();assert_eq!(p.entries.len(),2);assert_eq!(p.current().unwrap().name,"glima.txt");
        p.set_filter(".zip");assert_eq!(p.entries.len(),1);assert!(p.selected().is_empty());assert!(p.clear_filter());assert_eq!(p.entries.len(),3);
        p.set_filter("ima");p.navigate(dir.join("Anima")).unwrap();assert!(p.filter.is_empty());assert_eq!(p.column,Column::Modified);assert!(p.descending);
        p.history(true).unwrap();assert_eq!(p.entries.len(),3);assert!(p.filter.is_empty());fs::remove_dir_all(dir).unwrap();
    }
    #[test]fn modified_descending_keeps_folders_first(){
        let mut p=Pane::new(PathBuf::from("nonexistent-aurora-filter-test"));
        p.entries=vec![entry("older",false,false,1),entry("folder",true,false,0),entry("newer",false,false,2)];p.sort_inner();
        assert_eq!(p.entries.iter().map(|e|e.name.as_str()).collect::<Vec<_>>(),vec!["folder","newer","older"]);
    }
}

pub mod music_model;
pub fn is_audio(path:&Path)->bool{extension_is(path,&["mp3","flac","wav","wave","aac","m4a","alac","ogg","oga","opus","wma","aiff","aif","ape","mka","ac3"])}

#[cfg(test)] mod audio_filter_tests{use super::*;#[test]fn audio_only(){let mk=|name:&str,dir:bool|Entry{path:PathBuf::from(name),name:name.into(),dir,kind:String::new(),bytes:0,modified:None,hidden:false};assert!(matches_filter(&mk("Song.FLAC",false),"#aud"));assert!(matches_filter(&mk("test.mp3",false),"#aud"));assert!(!matches_filter(&mk("fake.mp3",true),"#aud"));assert!(!matches_filter(&mk("movie.mp4",false),"#aud"));assert!(is_audio(Path::new("Voice.OPUS")));}}

#[cfg(test)]mod sort_group_tests {
 use super::*;
 use std::time::{UNIX_EPOCH,Duration};
 fn entry(name:&str,dir:bool,secs:Option<u64>)->Entry{Entry{path:PathBuf::from(name),name:name.into(),dir,kind:if dir{"Folder".into()}else{"txt".into()},bytes:1,modified:secs.map(|n|UNIX_EPOCH+Duration::from_secs(n)),hidden:false}}
 fn names(p:&Pane)->Vec<&str>{p.entries.iter().map(|e|e.name.as_str()).collect()}
 #[test]fn grouping_order_selection_and_filter(){
  let root=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures");let mut p=Pane::new(root);assert!(p.folders_first);
  p.replace_entries(vec![entry("new.txt",false,Some(40)),entry("old-folder",true,Some(10)),entry("middle-folder",true,Some(30)),entry("middle.txt",false,Some(20)),entry("unknown.txt",false,None)]);p.sort_inner();
  assert_eq!(names(&p),["middle-folder","old-folder","new.txt","middle.txt","unknown.txt"]);
  p.select(1,false,false);p.select(2,true,false);let before=p.selected();let focus=p.current().unwrap().path.clone();
  p.toggle_folders_first();assert!(!p.folders_first);assert_eq!(p.column,Column::Modified);assert!(p.descending);
  assert_eq!(names(&p),["new.txt","middle-folder","middle.txt","old-folder","unknown.txt"]);assert_eq!(p.current().unwrap().path,focus);assert_eq!(p.selected().into_iter().collect::<BTreeSet<_>>(),before.into_iter().collect::<BTreeSet<_>>());
  p.keep_visible(1);assert_eq!(p.scroll,p.cursor.unwrap());
  p.set_filter("middle");assert_eq!(names(&p),["middle-folder","middle.txt"]);p.clear_filter();assert_eq!(names(&p),["new.txt","middle-folder","middle.txt","old-folder","unknown.txt"]);assert!(!p.folders_first);
  p.sort(Column::Name);assert_eq!(names(&p),["middle-folder","middle.txt","new.txt","old-folder","unknown.txt"]);
  p.toggle_folders_first();assert!(p.folders_first);assert_eq!(p.column,Column::Modified);assert!(p.descending);assert_eq!(names(&p),["middle-folder","old-folder","new.txt","middle.txt","unknown.txt"]);
  p.replace_entries(vec![entry("z-folder",true,None),entry("a.txt",false,None)]);p.toggle_folders_first();assert_eq!(names(&p),["a.txt","z-folder"]);
  println!("FOLDER GROUP TOGGLE ORDER PASS");
 }
 #[test]fn grouping_survives_navigation_refresh(){let root=PathBuf::from(env!("CARGO_MANIFEST_DIR"));let mut p=Pane::new(root.clone());p.toggle_folders_first();p.navigate(root.join("fixtures")).unwrap();assert!(!p.folders_first);p.refresh().unwrap();assert!(!p.folders_first);p.history(true).unwrap();assert!(!p.folders_first);p.history(false).unwrap();assert!(!p.folders_first);assert!(Pane::new(root).folders_first);println!("FOLDER GROUP TOGGLE NAVIGATION PASS");}
}

/// Fixed logical-pixel widths tagged for backwards-compatible session decoding.
pub fn independent_columns(width:i32,dpi:i32,saved:Option<[i32;4]>)->[i32;4]{if let Some(a)=saved.filter(|a|a.iter().all(|n|(10001..=20000).contains(n))){return a.map(|n|(((n-10000) as i64*i64::from(dpi.max(1))+48)/96).max(1)as i32);}fitted_columns(width,dpi,saved)}
pub fn independent_resize(mut widths:[i32;4],boundary:usize,delta:i32,dpi:i32)->Option<[i32;4]>{if !(1..=4).contains(&boundary){return None;}let dpi=i64::from(dpi.max(1));let i=boundary-1;widths[i]=widths[i].saturating_add(delta).max(((36*dpi+48)/96)as i32);Some(widths.map(|n|10000+((i64::from(n)*96+dpi/2)/dpi).clamp(1,10000)as i32))}
#[cfg(test)]mod independent_column_tests{use super::*;#[test]fn following_columns_shift(){for dpi in [96,120,144,192]{let a=independent_columns(900,dpi,Some([10300,10100,10120,10180]));for b in 1..=4{let z=independent_columns(900,dpi,independent_resize(a,b,40,dpi));for i in 0..4{if i==b-1{assert!((z[i]-a[i]-40).abs()<=2);}else{assert!((z[i]-a[i]).abs()<=2);}}}}println!("INDEPENDENT COLUMN WIDTHS PASS");}}

#[cfg(test)] mod optimization_model_tests {use super::*;
 #[test] fn exact_sort_and_selection(){let mut entries=Vec::new();for i in 0..257{let n=format!("{}-{}",["A","a","Я","я","İ","i","ß","SS"][i%8],i%31);entries.push(Entry{path:PathBuf::from(format!("path/{i}")),name:n,dir:i%3==0,kind:String::new(),bytes:i as u64,modified:None,hidden:false});}
 for folders in [false,true]{for desc in [false,true]{let mut expected=entries.clone();expected.sort_by(|a,b|{if folders{let v=b.dir.cmp(&a.dir);if v!=std::cmp::Ordering::Equal{return v;}}let v=a.name.to_lowercase().cmp(&b.name.to_lowercase());(if desc{v.reverse()}else{v}).then_with(||a.name.cmp(&b.name))});let mut p=Pane::new(std::env::temp_dir());p.entries=entries.clone();p.folders_first=folders;p.column=Column::Name;p.descending=desc;p.sort_inner();assert!(p.entries.iter().map(|e|&e.path).eq(expected.iter().map(|e|&e.path)));}}
 for count in [0,1,31,32,100,257]{let selected=entries.iter().take(count).map(|e|e.path.clone()).collect::<Vec<_>>();let expected=entries.iter().enumerate().filter(|(_,e)|selected.contains(&e.path)).map(|(i,_)|i).collect::<BTreeSet<_>>();assert_eq!(restore_selection(&entries,&selected),expected);}println!("OPT SORT SELECTION EXACT PASS");}
 #[test] fn extension_equivalence(){for name in ["x.PNG","x.Mp4","x.FLAC","x.Ps1",".jpg","x.😀","x.İCO","x","x."]{let p=Path::new(name);let e=ext(p);assert_eq!(extension_is(p,&["png","mp4","flac","ps1","ico"]),matches!(e.as_str(),"png"|"mp4"|"flac"|"ps1"|"ico"));}println!("OPT EXTENSION EXACT PASS");}
}

#[cfg(test)] mod directory_enumeration_tests {
    use super::*;
    #[test] fn directory_entry_matches_direct_read() {
        let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
        for item in fs::read_dir(root).unwrap() {
            let item=item.unwrap();
            let direct=Entry::read(item.path()).unwrap();
            let fast=Entry::from_dir_entry(item).unwrap();
            assert_eq!((fast.path,fast.name,fast.dir,fast.kind,fast.bytes,fast.modified,fast.hidden),
                (direct.path,direct.name,direct.dir,direct.kind,direct.bytes,direct.modified,direct.hidden));
        }
    }
}

#[cfg(test)]mod async_listing_tests{
use super::*;
fn entry(n:&str)->Entry{Entry{path:PathBuf::from(n),name:n.into(),dir:false,kind:"File".into(),bytes:1,modified:None,hidden:false}}
fn listing(names:&[&str])->Pane{let mut p=Pane::empty(PathBuf::from("root"));p.column=Column::Name;p.descending=false;p.entries=names.iter().map(|n|entry(n)).collect();p}
#[test]fn refresh_restores_paths_and_top(){let mut p=listing(&["b","c","d"]);p.select(1,false,false);p.scroll=1;assert!(p.apply_snapshot(listing(&["a","b","c","d"]),true,None));assert_eq!(p.current().unwrap().name,"c");assert_eq!(p.scroll,2);assert_eq!(p.selected(),vec![PathBuf::from("c")]);assert!(!p.apply_snapshot(listing(&["a","b","c","d"]),true,None));}
#[test]fn refresh_at_top_stays_at_top(){let mut p=listing(&["b"]);assert!(p.apply_snapshot(listing(&["a","b"]),true,None));assert_eq!(p.scroll,0);}
#[test]fn changed_filter_during_load(){let mut p=listing(&["a","b"]);p.set_filter("b");assert!(p.apply_snapshot(listing(&["a","b","bb"]),true,None));assert_eq!(p.entries.iter().map(|e|e.name.as_str()).collect::<Vec<_>>(),vec!["b","bb"]);p.clear_filter();assert_eq!(p.entries.len(),3);}
#[test]fn stale_history_is_not_committed(){let mut p=listing(&["a"]);let mut q=listing(&["b"]);q.path=PathBuf::from("other");assert!(!p.apply_snapshot(q,false,Some(true)));assert_eq!(p.path,PathBuf::from("root"));}
}

#[cfg(test)]mod release_audit_tests{use super::*;#[test]fn listing_revision_tracks_model_changes(){let path=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures");let mut p=Pane::new(path.clone());let first=p.listing_revision();p.select(0,false,false);p.keep_visible(3);assert_eq!(p.listing_revision(),first);p.sort(Column::Name);let sorted=p.listing_revision();assert_ne!(first,sorted);p.set_filter(".png");let filtered=p.listing_revision();assert_ne!(sorted,filtered);p.clear_filter();assert_ne!(filtered,p.listing_revision());let before=p.listing_revision();let loaded=Pane::load_snapshot(path,p.column,p.descending,p.folders_first,p.filter.clone()).unwrap();assert!(!p.apply_snapshot(loaded,true,None));assert_eq!(p.listing_revision(),before);p.refresh().unwrap();assert_ne!(p.listing_revision(),before);}}
