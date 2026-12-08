//! Bounded, read-only text view with independent scrolling and custom selection.
use crate::win::*;
use std::path::Path;
use aurora_explorer::{text_cells,wrapped_rows};
#[derive(Default)]
pub struct TextView{chars:Vec<char>, colors:Vec<u32>, rows:Vec<(usize,usize)>, cols:usize, pub scroll:usize, anchor:usize, caret:usize, pub dragging:bool, cell:i32, line:i32, rect:Rect}
impl TextView{
 pub fn load(&mut self,path:&Path,s:&str){*self=Self::default();self.chars=s.chars().collect();self.colors=vec![0xe6e6e6;self.chars.len()];let spans=aurora_explorer::syntax_spans(path,s);let mut off=0;let mut j=0;for(i,ch)in self.chars.iter().enumerate(){while j<spans.len()&&spans[j].1<=off{j+=1;}if j<spans.len()&&spans[j].0<=off{self.colors[i]=spans[j].2;}off+=ch.len_utf16();}}
 pub fn configure(&mut self,r:Rect,cell:i32,line:i32){self.rect=r;self.cell=cell.max(1);self.line=line.max(1);let cols=((r.w()-8)/self.cell).max(1) as usize;if self.cols!=cols{let first=self.rows.get(self.scroll).map(|r|r.0).unwrap_or(0);self.cols=cols;self.rows=wrapped_rows(&self.chars,cols);self.scroll=self.rows.iter().rposition(|r|r.0<=first).unwrap_or(0);}self.scroll=self.scroll.min(self.max_scroll());}
 fn visible(&self)->usize{(self.rect.h()/self.line.max(1)).max(1) as usize}
 fn max_scroll(&self)->usize{self.rows.len().saturating_sub(self.visible())}
 pub fn scroll_by(&mut self,n:i32){self.scroll=(self.scroll as i64+n as i64).clamp(0,self.max_scroll() as i64) as usize;}
 pub fn page(&mut self,n:i32){self.scroll_by(n*self.visible() as i32);}
 pub fn end(&mut self,last:bool){self.scroll=if last{self.max_scroll()}else{0};}
 fn hit(&self,p:Point)->usize{let j=(self.scroll as i64+((p.y-self.rect.top)/self.line.max(1)) as i64).clamp(0,self.rows.len().saturating_sub(1) as i64) as usize;let(a,b)=self.rows.get(j).copied().unwrap_or((0,0));let col=((p.x-self.rect.left+self.cell/2)/self.cell.max(1)).max(0) as usize;let mut x=0;for i in a..b{let n=text_cells(self.chars[i]);if col<x+(n+1)/2{return i;}x+=n;}b}
 pub fn down(&mut self,p:Point,shift:bool){let n=self.hit(p);if !shift{self.anchor=n;}self.caret=n;self.dragging=true;}
 pub fn drag(&mut self,p:Point){if self.dragging{if p.y<self.rect.top{self.scroll_by(-1);}else if p.y>=self.rect.bottom{self.scroll_by(1);}self.caret=self.hit(p);}}
 pub fn all(&mut self){self.anchor=0;self.caret=self.chars.len();}
 pub fn selected(&self)->String{self.chars[self.anchor.min(self.caret)..self.anchor.max(self.caret)].iter().collect::<String>().replace('\r',"\r\n")}
 pub unsafe fn draw(&self,dc:H){let r=self.rect;fill(dc,r,0x0e0e0e);let a=self.anchor.min(self.caret);let b=self.anchor.max(self.caret);for(j,&(start,end))in self.rows.iter().skip(self.scroll).take(self.visible()).enumerate(){let y=r.top+j as i32*self.line;if y>=r.bottom{break;}let mut i=start;let mut col=0usize;while i<end{let selected=i>=a&&i<b;let c=if selected{0xe6e6e6}else{self.colors[i]};let mut k=i+1;while k<end&&(k>=a&&k<b)==selected&&(selected||self.colors[k]==c){k+=1;}let cells=self.chars[i..k].iter().map(|&c|text_cells(c)).sum::<usize>();let x=r.left+col as i32*self.cell;let rr=Rect::new(x,y,(cells as i32*self.cell).min(r.right-x),self.line.min(r.bottom-y));if selected{fill(dc,rr,0x1c3c44);}let s:String=self.chars[i..k].iter().collect::<String>().replace('\t',"    ");text(dc,&s,rr,c,0x24);col+=cells;i=k;}}
 if self.max_scroll()>0{let h=((r.h() as i64*self.visible() as i64/self.rows.len() as i64)as i32).max(12).min(r.h());let y=r.top+((r.h()-h)as i64*self.scroll as i64/self.max_scroll() as i64)as i32;fill(dc,Rect::new(r.right-4,y,3,h),0x515151);}}
}
#[cfg(test)]mod tests{use super::*;#[test]fn selection_roundtrip_and_scroll(){let mut v=TextView::default();v.load(Path::new("x.txt"),"abc\rdef\rghi");v.configure(Rect::new(0,0,38,20),10,10);assert_eq!(v.rows.len(),3);v.down(Point{x:0,y:0},false);v.drag(Point{x:20,y:0});assert_eq!(v.selected(),"ab");v.all();assert_eq!(v.selected(),"abc\r\ndef\r\nghi");v.scroll_by(99);assert_eq!(v.scroll,1);v.end(false);assert_eq!(v.scroll,0);}}
