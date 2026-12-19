//! On-demand thumbnail gallery with bounded recent cache and adjacent-row prefetch.
use crate::win::*;
use aurora_explorer::{Pane,is_image,is_video};
use std::{collections::{HashMap,VecDeque},path::{Path,PathBuf},sync::{Arc,Condvar,Mutex,mpsc},thread,ptr::null_mut};
pub const WM_GALLERY:u32=0x8010;
const THUMB_CACHE_LIMIT:usize=128;
pub struct Grid{pub area:Rect,pub cols:usize,pub rows:usize,cell_w:i32,cell_h:i32,gap:i32}
impl Grid{
    pub fn new(r:Rect,dpi:i32)->Self{
        let u=|n:i32|(n*dpi+48)/96;
        let area=Rect::new(r.left+u(5),r.top+u(36),r.w()-u(14),r.h()-u(41));
        let cols=(area.w()/u(150).max(1)).clamp(1,8) as usize;
        let rows=(area.h()/u(172).max(1)).clamp(1,8) as usize;
        let cell_w=area.w()/cols as i32;let cell_h=area.h()/rows as i32;
        Self{area,cols,rows,cell_w,cell_h,gap:u(5)}
    }
    pub fn tile(&self,slot:usize)->Rect{let col=slot%self.cols;let row=slot/self.cols;Rect::new(self.area.left+col as i32*self.cell_w,self.area.top+row as i32*self.cell_h,self.cell_w-self.gap,self.cell_h-self.gap)}
    pub fn hit(&self,p:Point,scroll:usize)->Option<usize>{if !self.area.has(p.x,p.y)||self.cell_w<=0||self.cell_h<=0{return None;}let c=((p.x-self.area.left)/self.cell_w) as usize;let r=((p.y-self.area.top)/self.cell_h) as usize;if c>=self.cols||r>=self.rows||!self.tile(r*self.cols+c).has(p.x,p.y){return None;}Some((scroll+r)*self.cols+c)}
    pub fn max_scroll(&self,n:usize)->usize{n.saturating_add(self.cols-1).checked_div(self.cols).unwrap_or(0).saturating_sub(self.rows)}
}
struct Thumb{generation:u64,path:PathBuf,bmp:H}
impl Drop for Thumb{fn drop(&mut self){if self.bmp!=0{unsafe{DeleteObject(self.bmp);}}}}
#[derive(Default)]struct Jobs{stop:bool,generation:u64,paths:VecDeque<PathBuf>}
pub struct Gallery{
    pub indices:Vec<usize>,pub scroll:usize,
    key:Option<(usize,usize,PathBuf)>,last_selected:Option<PathBuf>,
    requested:Vec<PathBuf>,generation:u64,cache:HashMap<PathBuf,Thumb>,recent:VecDeque<PathBuf>,
    job:Arc<(Mutex<Jobs>,Condvar)>,rx:mpsc::Receiver<Thumb>,
}
impl Gallery{
    pub fn new(hwnd:H)->Self{
        let job=Arc::new((Mutex::new(Jobs::default()),Condvar::new()));let j=job.clone();let(tx,rx)=mpsc::sync_channel::<Thumb>(64);
        thread::spawn(move||unsafe{
            let hr=CoInitializeEx(null_mut(),2);
            loop{let (generation,path)={let mut g=j.0.lock().unwrap();while !g.stop&&g.paths.is_empty(){g=j.1.wait(g).unwrap();}if g.stop{break;}(g.generation,g.paths.pop_front().unwrap())};
                let bmp=if hr>=0{thumbnail_sized(&path,256)}else{0};
                if tx.send(Thumb{generation,path,bmp}).is_err(){break;}PostMessageW(hwnd,WM_GALLERY,0,0);
            }
            if hr>=0{CoUninitialize();}
        });
        Self{indices:vec![],scroll:0,key:None,last_selected:None,requested:vec![],generation:0,cache:HashMap::new(),recent:VecDeque::new(),job,rx}
    }
    pub fn invalidate(&mut self){self.requested.clear();self.cache.clear();self.recent.clear();self.generation=self.generation.wrapping_add(1);let mut g=self.job.0.lock().unwrap();g.paths.clear();}
    pub fn sync(&mut self,tab:usize,pane:usize,p:&Pane,grid:&Grid){
        let key=(tab,pane,p.path.clone());if self.key.as_ref()!=Some(&key){self.invalidate();self.key=Some(key);self.scroll=0;self.last_selected=None;}
        self.indices.clear();self.indices.extend(p.entries.iter().enumerate().filter(|(_,e)|!e.dir&&(is_image(&e.path)||is_video(&e.path))).map(|(i,_)|i));
        let selected=p.current().map(|e|e.path.clone());
        if selected!=self.last_selected{self.last_selected=selected;if let Some(pos)=p.cursor.and_then(|i|self.indices.iter().position(|&n|n==i)){let row=pos/grid.cols;if row<self.scroll{self.scroll=row;}else if row>=self.scroll+grid.rows{self.scroll=row+1-grid.rows;}}}
        self.scroll=self.scroll.min(grid.max_scroll(self.indices.len()));
        self.collect();
        let start=self.scroll*grid.cols;
        let end=(start+grid.cols*grid.rows).min(self.indices.len());
        let start=start.min(end);
        // Visible tiles first, then one adjacent row in each direction.
        let requested=thumbnail_requests(&self.indices,p,start,end,grid.cols);
        if requested==self.requested{return;}
        self.generation=self.generation.wrapping_add(1);self.requested=requested;
        for path in &self.requested {
            if self.cache.contains_key(path){touch(&mut self.recent,path);}
        }
        let mut g=self.job.0.lock().unwrap();g.generation=self.generation;g.paths=self.requested.iter().filter(|path|!self.cache.contains_key(*path)).cloned().collect();self.job.1.notify_one();
    }
    pub fn collect(&mut self){
        while let Ok(t)=self.rx.try_recv(){
            if t.generation==self.generation&&self.requested.contains(&t.path){
                touch(&mut self.recent,&t.path);
                self.cache.insert(t.path.clone(),t);
                while self.cache.len()>THUMB_CACHE_LIMIT {
                    // Preserve every currently visible or prefetched tile.
                    let Some(i)=self.recent.iter().position(|p|!self.requested.contains(p))else{break;};
                    if let Some(old)=self.recent.remove(i){self.cache.remove(&old);}
                }
            }
        }
    }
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
impl Drop for Gallery{fn drop(&mut self){let mut g=self.job.0.lock().unwrap();g.stop=true;g.paths.clear();self.job.1.notify_one();}}
#[cfg(test)]mod tests{use super::*;
#[test]fn bounded_viewport_and_hit(){let g=Grid::new(Rect::new(0,0,900,700),96);assert!(g.cols*g.rows<=64);let t=g.tile(0);assert_eq!(g.hit(Point{x:t.left+1,y:t.top+1},2),Some(2*g.cols));assert_eq!(g.hit(Point{x:0,y:0},0),None);assert_eq!(g.max_scroll(0),0);assert!(g.max_scroll(100)>0);let g=Grid::new(Rect::new(0,0,10,10),96);assert_eq!(g.hit(Point{x:1,y:1},0),None);}
}

#[cfg(test)]mod cache_tests{use super::*;
#[test]fn recent_paths_are_unique(){let mut q=VecDeque::new();let a=Path::new("a");let b=Path::new("b");touch(&mut q,a);touch(&mut q,b);touch(&mut q,a);assert_eq!(q.into_iter().collect::<Vec<_>>(),vec![b.to_path_buf(),a.to_path_buf()]);}
#[test]fn viewport_requests_fit_cache(){let p=Pane::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures"));let indices=(0..p.entries.len()).collect::<Vec<_>>();let end=indices.len().min(8);let paths=thumbnail_requests(&indices,&p,0,end,8);assert!(paths.len()<=80);let expected=p.entries[..end].iter().map(|e|e.path.clone()).collect::<Vec<_>>();assert_eq!(&paths[..end],expected.as_slice());assert!(THUMB_CACHE_LIMIT>=80);}
}
