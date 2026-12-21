//! Read-only archive namespace; selected members may be staged to private temporary files.
use crate::{Entry,valid_name};
use std::{collections::BTreeMap, fs, io::{self,Read,Write}, path::{Path,PathBuf}, process::{Command,Stdio}, sync::{Arc,Mutex,OnceLock,mpsc}, time::{Duration,Instant,SystemTime}};
const MAX_OUTPUT:u64=8*1024*1024;
const MAX_MEMBERS:usize=50_000;
const MAX_DEPTH:usize=64;
pub const UNKNOWN_SIZE:u64=u64::MAX;
fn err(s:impl Into<String>)->io::Error{io::Error::new(io::ErrorKind::InvalidData,s.into())}
pub fn supported(p:&Path)->bool{p.extension().and_then(|v|v.to_str()).is_some_and(|e|e.eq_ignore_ascii_case("zip")||e.eq_ignore_ascii_case("7z"))}
/// Locate the real file anchoring a virtual path. Real directories always win.
pub fn location(p:&Path)->Option<(PathBuf,Vec<String>)>{
 if p.is_dir(){return None;}
 for a in p.ancestors().take(MAX_DEPTH+2){if supported(a)&&a.is_file(){let tail=p.strip_prefix(a).ok()?;let parts=tail.components().map(|c|match c{std::path::Component::Normal(n)=>n.to_str().filter(|s|valid_name(s)).map(str::to_owned),_=>None}).collect::<Option<Vec<_>>>()?;return Some((a.to_path_buf(),parts));}}
 None
}
#[derive(Debug)]struct Member{parts:Vec<String>,dir:bool,raw:String}
#[cfg(test)]fn parse(s:&str)->io::Result<Vec<Member>>{parse_policy(s,false)}
fn parse_policy(s:&str,strict:bool)->io::Result<Vec<Member>>{
 let mut out=Vec::new();
 for raw in s.lines(){let line=raw.trim_end_matches('\r');if line.is_empty()||line=="."||line=="./"{continue;}
  let name=line.strip_prefix("./").unwrap_or(line);let dir=name.ends_with('/');let name=name.trim_end_matches('/');
  // tar uses forward slashes. Reject unsafe or ambiguous names rather than
  // interpreting them as local Windows paths. Nothing is ever extracted.
  if name.is_empty()||name.len()>4096||name.contains('\\'){if strict{return Err(err("Unsafe archive entry name"));}continue;}
  let parts=name.split('/').collect::<Vec<_>>();if parts.len()>MAX_DEPTH||parts.iter().any(|p|!valid_name(p)){if strict{return Err(err("Unsafe archive entry path"));}continue;}
  if out.len()>=MAX_MEMBERS{return Err(err("Archive has more than 50000 readable entries"));}
  out.push(Member{parts:parts.into_iter().map(str::to_owned).collect(),dir,raw:line.to_owned()});
 }Ok(out)
}
fn children(index:&[Member],root:&Path,prefix:&[String])->io::Result<Vec<Entry>>{
 if !prefix.is_empty()&&!index.iter().any(|m|m.parts.starts_with(prefix)&&(m.parts.len()>prefix.len()||m.dir&&m.parts.len()==prefix.len())){return Err(err("Archive directory not found (or selected item is a file)"));}
 let mut unique:BTreeMap<String,(String,bool)>=BTreeMap::new();
 for m in index{if !m.parts.starts_with(prefix)||m.parts.len()<=prefix.len(){continue;}
  let name=&m.parts[prefix.len()];let dir=m.parts.len()>prefix.len()+1||m.dir;
  unique.entry(name.to_owned()).and_modify(|v|v.1|=dir).or_insert_with(||(name.clone(),dir));
 }
 let mut base=root.to_path_buf();for p in prefix{base.push(p);}
 Ok(unique.into_values().map(|(name,dir)|{let path=base.join(&name);let kind=if dir{"Folder".into()}else{path.extension().map(|x|x.to_string_lossy().to_lowercase()).filter(|x|!x.is_empty()).unwrap_or_else(||"File".into())};Entry{path,name,dir,kind,bytes:if dir{0}else{UNKNOWN_SIZE},modified:None,hidden:false}}).collect())
}
fn tar_command()->io::Result<Command>{
 #[cfg(windows)]{let root=std::env::var_os("SystemRoot").ok_or_else(||err("SystemRoot is missing"))?;let exe=PathBuf::from(root).join("System32").join("tar.exe");if !exe.is_file(){return Err(err("Windows tar.exe is unavailable; archive browsing requires it"));}let mut cmd=Command::new(exe);use std::os::windows::process::CommandExt;cmd.creation_flags(0x08000000);Ok(cmd)}
 #[cfg(not(windows))]{Err(err("Archive backend requires Windows tar.exe"))}
}
fn read_index(path:&Path)->io::Result<Vec<Member>>{read_index_policy(path,false)}
fn read_index_policy(path:&Path,strict:bool)->io::Result<Vec<Member>>{
 let listing=read_listing(path,"-tf")?;parse_policy(&listing,strict)
}
fn read_listing(path:&Path,mode:&str)->io::Result<String>{
 let mut cmd=tar_command()?;let mut child=cmd.arg(mode).arg(path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
 let stdout=child.stdout.take().ok_or_else(||err("Archive listing pipe unavailable"))?;
 let (tx,rx)=mpsc::sync_channel(1);
 // Only a transient pipe reader, with a strict output cap and time limit.
 std::thread::spawn(move||{let mut bytes=Vec::new();let result=stdout.take(MAX_OUTPUT+1).read_to_end(&mut bytes).map(|_|bytes);let _=tx.send(result);});
 let start=Instant::now();let mut data=None;let mut status=None;
 loop{if data.is_none(){match rx.try_recv(){Ok(Ok(b))=>{if b.len() as u64>MAX_OUTPUT{let _=child.kill();let _=child.wait();return Err(err("Archive listing exceeds 8 MiB"));}data=Some(b);},Ok(Err(e))=>{let _=child.kill();let _=child.wait();return Err(e);},Err(mpsc::TryRecvError::Disconnected)=>{let _=child.kill();let _=child.wait();return Err(err("Archive listing reader stopped"));},Err(mpsc::TryRecvError::Empty)=>{}}}
  if status.is_none(){match child.try_wait(){Ok(s)=>status=s,Err(e)=>{let _=child.kill();let _=child.wait();return Err(e);}}}
  if data.is_some()&&status.is_some(){break;}
  if start.elapsed()>=Duration::from_secs(8){let _=child.kill();let _=child.wait();return Err(err("Archive listing timed out (8 seconds)"));}std::thread::sleep(Duration::from_millis(10));
 }
 if !status.unwrap().success(){return Err(err("Cannot list archive (unsupported, damaged, encrypted, or unavailable)"));}
 String::from_utf8(data.unwrap()).map_err(|_|err("Archive names are not UTF-8"))
}
struct Cached{path:PathBuf,len:u64,modified:Option<SystemTime>,members:Arc<Vec<Member>>}
static CACHE:OnceLock<Mutex<Option<Cached>>>=OnceLock::new();
fn cache()->&'static Mutex<Option<Cached>>{CACHE.get_or_init(||Mutex::new(None))}
pub fn invalidate(){*cache().lock().unwrap()=None;}
fn index(root:&Path)->io::Result<Arc<Vec<Member>>>{let meta=fs::metadata(root)?;let len=meta.len();let modified=meta.modified().ok();
 let mut c=cache().lock().unwrap();if let Some(c)=c.as_ref(){if c.path==root&&c.len==len&&c.modified==modified{return Ok(c.members.clone());}}
 let members=Arc::new(read_index(root)?);*c=Some(Cached{path:root.to_path_buf(),len,modified,members:members.clone()});Ok(members)
}
pub fn list(p:&Path)->io::Result<Vec<Entry>>{let(root,prefix)=location(p).ok_or_else(||err("Archive path unavailable"))?;let index=index(&root)?;children(&index,&root,&prefix)}

// Never extract paths onto disk through tar: stdout only, into our own new file.
// Retain staged files for CF_HDROP consumers even after the Explorer exits.
const MEMBER_LIMIT:u64=512*1024*1024;
const STAGE_LIMIT:u64=2*1024*1024*1024;
struct Staged{key:(PathBuf,u64,Option<SystemTime>,Vec<String>),path:PathBuf}
#[derive(Default)]struct Stage{root:Option<PathBuf>,files:Vec<Staged>,bytes:u64}
static STAGE:OnceLock<Mutex<Stage>>=OnceLock::new();
fn exact_member<'a>(members:&'a [Member],prefix:&[String])->io::Result<&'a Member>{
 if prefix.is_empty()||prefix.iter().any(|p|p.contains('[')||p.contains(']')){return Err(err("Unsupported archive member name"));}
 let mut matches=members.iter().filter(|m|m.parts.as_slice()==prefix);
 let m=matches.next().ok_or_else(||err("Archive member not found"))?;
 if m.dir||matches.next().is_some()||members.iter().any(|n|n.parts.len()>prefix.len()&&n.parts.starts_with(prefix)){return Err(err("Select a unique file, not a directory"));}Ok(m)
}
pub fn materialize(path:&Path)->io::Result<PathBuf>{
 let(root,prefix)=location(path).ok_or_else(||err("Archive member unavailable"))?;
 let meta=fs::metadata(&root)?;let key=(root.clone(),meta.len(),meta.modified().ok(),prefix.clone());
 let members=index(&root)?;let m=exact_member(&members,&prefix)?;
 let mut state=STAGE.get_or_init(||Mutex::new(Stage::default())).lock().unwrap();
 if let Some(hit)=state.files.iter().find(|v|v.key==key&&v.path.is_file()){return Ok(hit.path.clone());}
 if state.files.len()>=1024||state.bytes>=STAGE_LIMIT{return Err(err("Archive staging session limit reached"));}
 if state.root.is_none(){let stamp=SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();let dir=std::env::temp_dir().join(format!("AuroraArchive-{}-{stamp}",std::process::id()));fs::create_dir(&dir)?;state.root=Some(dir);}
 let dir=state.root.as_ref().unwrap().join(format!("member-{}",state.files.len()));fs::create_dir(&dir)?;
 let dest=dir.join(prefix.last().unwrap());let cap=MEMBER_LIMIT.min(STAGE_LIMIT-state.bytes);
 let result=extract_to(&root,&m.raw,&dest,cap);
 match result{Ok(n)=>{state.bytes+=n;state.files.push(Staged{key,path:dest.clone()});Ok(dest)},Err(e)=>{let _=fs::remove_file(&dest);let _=fs::remove_dir(&dir);Err(e)}}
}
// Each extraction streams a single exact member into a file we create ourselves.
// Never give tar an output directory or allow archive links to be created.
fn extract_to(root:&Path,raw:&str,dest:&Path,cap:u64)->io::Result<u64>{
  let file=fs::OpenOptions::new().create_new(true).write(true).open(dest)?;
  let mut cmd=tar_command()?;let mut child=cmd.arg("-xOf").arg(root).arg("--").arg(raw).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
  let stdout=child.stdout.take().ok_or_else(||err("Archive extraction pipe unavailable"))?;
  let(tx,rx)=mpsc::sync_channel(1);let worker=std::thread::spawn(move||{let mut out=file;let result=io::copy(&mut stdout.take(cap+1),&mut out).and_then(|n|{out.flush()?;if n>cap{Err(err("Archive member exceeds staging limit"))}else{Ok(n)}});let _=tx.send(result);});
  let start=Instant::now();let mut size=None;let mut status=None;
  let result=loop{if size.is_none(){match rx.try_recv(){Ok(Ok(n))=>size=Some(n),Ok(Err(e))=>break Err(e),Err(mpsc::TryRecvError::Disconnected)=>break Err(err("Extraction reader stopped")),Err(mpsc::TryRecvError::Empty)=>{}}}if status.is_none(){match child.try_wait(){Ok(v)=>status=v,Err(e)=>break Err(e)}}if let(Some(n),Some(st))=(size,status.as_ref()){break if st.success(){Ok(n)}else{Err(err("Cannot extract archive member"))};}if start.elapsed()>=Duration::from_secs(30){break Err(err("Archive extraction timed out (30 seconds)"));}std::thread::sleep(Duration::from_millis(10));};
  if result.is_err(){let _=child.kill();}let _=child.wait();let _=worker.join();result
}

// Clipboard staging is independent of preview staging, so a long copy does not
// hold the preview mutex. A batch is published only when every item succeeds.
static COPY_BYTES:OnceLock<Mutex<u64>>=OnceLock::new();
#[derive(Debug)]enum CopyNode<'a>{Dir,File(&'a Member)}
fn plan_tree<'a>(members:&'a [Member],prefix:&[String])->io::Result<BTreeMap<Vec<String>,CopyNode<'a>>>{
 if prefix.is_empty(){return Err(err("Select an archive item"));}
 let mut plan=BTreeMap::new();
 let mut folded:BTreeMap<Vec<String>,Vec<String>>=BTreeMap::new();
 for m in members.iter().filter(|m|m.parts.starts_with(prefix)){
  let rel=&m.parts[prefix.len()-1..];
  for depth in 1..=rel.len(){
   let key=rel[..depth].to_vec();
   let normalized=key.iter().map(|s|s.to_uppercase()).collect::<Vec<_>>();
   if let Some(old)=folded.get(&normalized){if old!=&key{return Err(err("Case-insensitive archive path collision"));}}else{folded.insert(normalized,key.clone());}
   let dir=depth<rel.len()||m.dir;
   if dir{match plan.get(&key){Some(CopyNode::File(_))=>return Err(err("Archive file/directory collision")),Some(CopyNode::Dir)=>{},None=>{plan.insert(key,CopyNode::Dir);}}}
   else{if m.parts.iter().any(|p|p.contains('[')||p.contains(']')){return Err(err("Unsupported archive member name"));}if plan.insert(key,CopyNode::File(m)).is_some(){return Err(err("Duplicate or conflicting archive member"));}}
   if plan.len()>MAX_MEMBERS{return Err(err("Archive copy exceeds entry limit"));}
  }
 }
 if plan.is_empty(){return Err(err("Archive item not found"));}Ok(plan)
}
pub fn materialize_many(paths:&[PathBuf])->io::Result<Vec<PathBuf>>{
 if paths.is_empty(){return Ok(Vec::new());}
 let (root,_)=location(&paths[0]).ok_or_else(||err("Archive member unavailable"))?;
 // Fresh strict listing: unsafe names must fail, not silently disappear from a copied tree.
 let before=fs::metadata(&root)?;
 let members=read_index_policy(&root,true)?;
 // Reject symbolic/hard links and special entries instead of silently copying
 // an empty file for them. bsdtar verbose records start with the type character.
 let verbose=read_listing(&root,"-tvf")?;
 if verbose.lines().any(|line|!line.is_empty()&&!matches!(line.as_bytes().first().copied(),Some(b'-'|b'd'))){return Err(err("Archive contains links or unsupported entry types"));}
 let mut plans=Vec::new();let mut count=0usize;
 for p in paths{let(r,prefix)=location(p).ok_or_else(||err("Archive member unavailable"))?;if r!=root{return Err(err("Copy selection must be in one archive"));}let plan=plan_tree(&members,&prefix)?;count+=plan.len();if count>MAX_MEMBERS{return Err(err("Archive copy exceeds entry limit"));}plans.push((prefix.last().unwrap().clone(),plan));}
 let mut total=COPY_BYTES.get_or_init(||Mutex::new(0)).lock().unwrap();
 if *total>=STAGE_LIMIT{return Err(err("Archive copy staging session limit reached (2 GiB)"));}
 let stamp=SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
 let batch=std::env::temp_dir().join(format!("AuroraArchive-{}-{stamp}-copy",std::process::id()));
 fs::create_dir(&batch)?;
 let result=(||->io::Result<(Vec<PathBuf>,u64)>{
  let mut bytes=0;let mut outputs=Vec::new();
  for (i,(name,plan)) in plans.iter().enumerate(){
   let base=batch.join(i.to_string());fs::create_dir(&base)?;
   // Lexicographic Vec order puts parents before descendants. create_dir and
   // create_new refuse filesystem aliases/collisions, including Windows ones.
   for (parts,node) in plan{let mut dest=base.clone();for part in parts{dest.push(part);}
    match node{CopyNode::Dir=>fs::create_dir(&dest)?,CopyNode::File(m)=>{let cap=STAGE_LIMIT-*total-bytes;bytes+=extract_to(&root,&m.raw,&dest,cap)?;}}
   }
   outputs.push(base.join(name));
  }
  let after=fs::metadata(&root)?;if before.len()!=after.len()||before.modified().ok()!=after.modified().ok(){return Err(err("Archive changed during copy"));}
  Ok((outputs,bytes))
 })();
 match result{Ok((outputs,bytes))=>{*total+=bytes;Ok(outputs)},Err(e)=>{let _=fs::remove_dir_all(&batch);Err(e)}}
}

#[cfg(test)]mod tests{use super::*;
 #[test]fn virtual_tree(){let members=parse("a/\na/one.txt\na/sub/two.txt\nempty/\nroot.txt\n../evil\nC:/bad\n/abs\na/../../bad\n\\bad\n").unwrap();let root=Path::new("example.zip");let entries=children(&members,root,&[]).unwrap();assert_eq!(entries.len(),3);assert!(entries.iter().any(|e|e.name=="empty"&&e.dir));let a=children(&members,root,&["a".into()]).unwrap();assert_eq!(a.len(),2);assert!(a.iter().any(|e|e.name=="sub"&&e.dir));assert!(children(&members,root,&["a".into(),"one.txt".into()]).is_err());assert!(children(&members,root,&["empty".into()]).unwrap().is_empty());println!("ARCHIVE VIRTUAL TREE PASS");}
 #[test]fn copy_tree_plan(){
  let a=parse("root/sub/a.txt\nroot/empty/\nroot/b.txt\nother.txt\n").unwrap();
  let p=plan_tree(&a,&["root".into()]).unwrap();assert_eq!(p.len(),5);
  assert!(matches!(p.get(&vec!["root".into(),"empty".into()]),Some(CopyNode::Dir)));
  assert!(matches!(p.get(&vec!["root".into(),"sub".into(),"a.txt".into()]),Some(CopyNode::File(_))));
  for bad in ["root/a.txt\nroot/A.txt\n","root/a\nroot/a/b\n","root/a.txt\n./root/a.txt\n","root/a[1].txt\n"]{assert!(plan_tree(&parse(bad).unwrap(),&["root".into()]).is_err(),"{bad}");}
  assert!(parse_policy("root/../evil\n",true).is_err());println!("ARCHIVE DIRECTORY COPY PLAN PASS");
 }
 #[cfg(windows)]#[test]fn real_archive_tree_copy(){
  let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
  for name in ["browse.zip","browse.7z"]{let a=root.join(name);let p=materialize_many(&[a.join("folder"),a.join("hello.txt"),a.join("empty")]).unwrap();assert_eq!(p.len(),3);assert_eq!(p[0].file_name().unwrap(),"folder");assert_eq!(fs::read(p[0].join("nested.txt")).unwrap().as_slice(),b"hello");assert_eq!(fs::read(&p[1]).unwrap().as_slice(),b"hello");assert!(p[2].is_dir());assert_eq!(fs::read_dir(&p[2]).unwrap().count(),0);let batch=p[0].parent().unwrap().parent().unwrap();fs::remove_dir_all(batch).unwrap();}
  println!("REAL ZIP AND 7Z DIRECTORY COPY PASS");
 }
 #[test]fn exact_member_policy(){let a=parse("./a.txt\na[1].txt\ndir/\ndup.txt\n./dup.txt\n").unwrap();assert_eq!(exact_member(&a,&["a.txt".into()]).unwrap().raw,"./a.txt");for n in ["a[1].txt","dir","dup.txt","missing"]{assert!(exact_member(&a,&[n.into()]).is_err());}println!("ARCHIVE EXACT MEMBER POLICY PASS");}
 #[cfg(windows)]#[test]fn real_archive_extract(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");for name in ["browse.zip","browse.7z"]{let p=root.join(name).join("hello.txt");let f=materialize(&p).unwrap();assert_eq!(f.file_name().unwrap(),"hello.txt");assert_eq!(fs::read(&f).unwrap().as_slice(),b"hello");assert_eq!(materialize(&p).unwrap(),f);assert!(materialize(&root.join(name).join("folder")).is_err());}let zip=root.join("browse-media.zip");for name in ["sample.mp4","sample.png","long-preview.ps1"]{let f=materialize(&zip.join("media").join(name)).unwrap();assert_eq!(fs::read(&f).unwrap(),fs::read(root.join(name)).unwrap());if name.ends_with("ps1"){assert!(!crate::read_text_page(&f,0).unwrap().text.is_empty());}}println!("REAL ZIP AND 7Z MEMBER EXTRACTION PASS");}
 #[cfg(windows)]#[test]fn real_archive_listing(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");for n in ["browse.zip","browse.7z"]{let p=root.join(n);invalidate();let mut pane=crate::Pane::new(p.clone());assert!(pane.error.is_empty(),"{n}: {}",pane.error);assert!(pane.entries.iter().any(|e|e.name=="folder"&&e.dir));assert!(pane.entries.iter().any(|e|e.name=="hello.txt"&&!e.dir));pane.navigate(p.join("folder")).unwrap();assert!(pane.entries.iter().any(|e|e.name=="nested.txt"));pane.history(true).unwrap();assert_eq!(pane.path,p);pane.history(false).unwrap();assert_eq!(pane.path,p.join("folder"));}println!("REAL ZIP AND 7Z NAVIGATION PASS");}
}

// ZIP creation reuses the bundled Windows archive backend. A completed archive
// is published with an atomic, no-replace move; partial files stay in a private
// staging directory next to the inputs, on the same volume.
#[cfg(windows)]
fn zip_source_kind(path:&Path)->io::Result<bool>{
 use std::os::windows::fs::MetadataExt;
 let meta=fs::symlink_metadata(path)?;
 if meta.file_attributes()&0x400!=0||(!meta.is_file()&&!meta.is_dir()){
  return Err(err(format!("Cannot compress links, junctions or special items: {}",path.display())));
 }
 Ok(meta.is_dir())
}
#[cfg(windows)]
fn zip_check_tree(path:&Path,canceled:&dyn Fn()->bool)->io::Result<bool>{
 if canceled(){return Err(io::Error::new(io::ErrorKind::Interrupted,"ZIP canceled"));}
 let dir=zip_source_kind(path)?;
 if dir{
  let mut todo=vec![fs::read_dir(path)?];
  while let Some(iter)=todo.last_mut(){
   if canceled(){return Err(io::Error::new(io::ErrorKind::Interrupted,"ZIP canceled"));}
   match iter.next(){
    Some(item)=>{let item=item?;let p=item.path();if zip_source_kind(&p)?{todo.push(fs::read_dir(p)?);}},
    None=>{todo.pop();}
   }
  }
 }
 Ok(dir)
}
#[cfg(windows)]
fn zip_publish(temp:&Path,dest:&Path)->io::Result<()>{
 use std::os::windows::ffi::OsStrExt;
 #[link(name="kernel32")]extern "system"{fn MoveFileExW(source:*const u16,target:*const u16,flags:u32)->i32;}
 let a:Vec<u16>=temp.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
 let b:Vec<u16>=dest.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
 if unsafe{MoveFileExW(a.as_ptr(),b.as_ptr(),0)}!=0{Ok(())}else{Err(io::Error::last_os_error())}
}
#[cfg(windows)]
struct ZipStage(PathBuf);
#[cfg(windows)]
impl Drop for ZipStage{fn drop(&mut self){let _=fs::remove_file(self.0.join("payload.zip"));let _=fs::remove_dir(&self.0);}}
#[cfg(windows)]
pub fn create_zip(paths:&[PathBuf])->io::Result<PathBuf>{create_zip_controlled(paths,&||false)}
#[cfg(windows)]
pub fn create_zip_controlled(paths:&[PathBuf],canceled:&dyn Fn()->bool)->io::Result<PathBuf>{
 use std::ffi::OsString;
 let first=paths.first().ok_or_else(||err("Select files or folders first"))?;
 let parent=first.parent().filter(|p|p.is_absolute()&&p.is_dir()).ok_or_else(||err("Archive destination is unavailable"))?;
 let mut args=Vec::new();let mut base=OsString::from("Archive");
 for path in paths{
  if path.parent()!=Some(parent){return Err(err("ZIP selection must be in one directory"));}
  let name=path.file_name().ok_or_else(||err("Cannot compress a root directory"))?;
  let dir=zip_check_tree(path,canceled)?;
  if paths.len()==1{base=if dir{name.to_os_string()}else{path.file_stem().unwrap_or(name).to_os_string()};}
  // Prefix each operand, including names beginning with '-' or '@'. No shell
  // expansion or response-file interpretation; tar stores relative names.
  let mut arg=OsString::from("./");arg.push(name);args.push(arg);
 }
 let stamp=SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
 let stage=parent.join(format!(".aurora-zip-{}-{stamp}",std::process::id()));
 fs::create_dir(&stage)?;let stage=ZipStage(stage);let temp=stage.0.join("payload.zip");
 if canceled(){return Err(io::Error::new(io::ErrorKind::Interrupted,"ZIP canceled"));}
 let mut child=tar_command()?.current_dir(parent).arg("--format=zip").arg("-cf").arg(&temp).arg("--").args(&args)
  .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
 let status=loop{
  if canceled(){let _=child.kill();let _=child.wait();return Err(io::Error::new(io::ErrorKind::Interrupted,"ZIP canceled"));}
  match child.try_wait(){Ok(Some(status))=>break status,Ok(None)=>std::thread::sleep(Duration::from_millis(50)),Err(e)=>{let _=child.kill();let _=child.wait();return Err(e);}}
 };
 if !status.success(){return Err(err(format!("ZIP compression failed ({status}). Check free space and file access.")));}
 for n in 0..10000{
  if canceled(){return Err(io::Error::new(io::ErrorKind::Interrupted,"ZIP canceled"));}
  let mut name=base.clone();if n!=0{name.push(format!(" ({n})"));}name.push(".zip");
  let dest=parent.join(name);
  // Check existing directories as well as files, then use a no-replace move
  // to close the race if another process creates the name meanwhile.
  match fs::symlink_metadata(&dest){Ok(_)=>continue,Err(e) if e.kind()==io::ErrorKind::NotFound=>{},Err(e)=>return Err(e)}
  match zip_publish(&temp,&dest){Ok(())=>return Ok(dest),Err(e) if matches!(e.raw_os_error(),Some(80|183))=>continue,Err(e)=>return Err(e)}
 }
 Err(err("No free ZIP archive name"))
}

#[cfg(all(test,windows))]
mod zip_creation_tests{
 use super::*;
 struct TestDir(PathBuf);impl Drop for TestDir{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
 #[test]fn zip_file_folder_and_unique_output(){
  let stamp=SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
  let root=std::env::temp_dir().join(format!("AuroraZipTest-{}-{stamp}",std::process::id()));fs::create_dir(&root).unwrap();let root=TestDir(root);
  let file=root.0.join("-sample.txt");fs::write(&file,b"hello ZIP").unwrap();fs::write(root.0.join("-sample.zip"),b"existing").unwrap();
  let zip=create_zip(std::slice::from_ref(&file)).unwrap();assert_eq!(zip.file_name().unwrap(),"-sample (1).zip");
  assert_eq!(fs::read(root.0.join("-sample.zip")).unwrap(),b"existing");assert_eq!(fs::read(&file).unwrap(),b"hello ZIP");
  let data=materialize(&zip.join("-sample.txt")).unwrap();assert_eq!(fs::read(data).unwrap(),b"hello ZIP");
  let folder=root.0.join("Folder");fs::create_dir_all(folder.join("nested/empty")).unwrap();fs::write(folder.join("nested/item.txt"),b"nested").unwrap();
  let zip=create_zip(std::slice::from_ref(&folder)).unwrap();assert_eq!(zip.file_name().unwrap(),"Folder.zip");
  let data=materialize(&zip.join("Folder/nested/item.txt")).unwrap();assert_eq!(fs::read(data).unwrap(),b"nested");
  assert!(list(&zip.join("Folder/nested/empty")).unwrap().is_empty());
  let zip=create_zip(&[file,folder]).unwrap();assert_eq!(zip.file_name().unwrap(),"Archive.zip");assert_eq!(list(&zip).unwrap().len(),2);
  assert!(!root.0.read_dir().unwrap().any(|e|e.unwrap().file_name().to_string_lossy().starts_with(".aurora-zip-")));
 }
}
