//! Small antialiased transport icons, rasterized only when size/state changes.
//! No font, dependency, GDI object, timer or worker is required.
use crate::win::{H,Rect};
use std::{cell::RefCell,ffi::c_void};
const BG:u32=0x0e0e0e;
const CYAN:u32=0x67e8f9;
const HOVER:u32=0xa5f3fc;
const DARK:u32=0x1c3c44;
const WHITE:u32=0xe6e6e6;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Icon{Shuffle,Prev,Play,Pause,Next,Repeat,RepeatOne}
impl Icon{fn center(self)->bool{matches!(self,Self::Play|Self::Pause)}}
// All coordinates are normalized to a 24 x 24 view box.
fn stroke(x:f32,y:f32,points:&[(f32,f32)],width:f32)->bool{
 points.windows(2).any(|p|{let (ax,ay)=p[0];let(bx,by)=p[1];let dx=bx-ax;let dy=by-ay;let t=(((x-ax)*dx+(y-ay)*dy)/(dx*dx+dy*dy).max(0.0001)).clamp(0.,1.);let a=x-ax-t*dx;let b=y-ay-t*dy;a*a+b*b<=width*width*0.25})
}
fn triangle(x:f32,y:f32)->bool{x>=9.0&&x<=16.4&&(y-12.).abs()<= (16.4-x)*0.66}
fn sample(icon:Icon,x:f32,y:f32,accent:bool)->u32{
 let s=|p:&[(f32,f32)]|stroke(x,y,p,1.65);
 let fore=if accent{CYAN}else{WHITE};
 if icon.center(){
  if (x-12.).powi(2)+(y-12.).powi(2)>11.0*11.0{return BG;}
  let glyph=match icon{Icon::Play=>triangle(x,y),Icon::Pause=>stroke(x,y,&[(9.2,7.8),(9.2,16.2)],1.8)||stroke(x,y,&[(14.8,7.8),(14.8,16.2)],1.8),_=>false};
  return if glyph{DARK}else if accent{HOVER}else{CYAN};
 }
 let on=match icon{
  Icon::Shuffle=>s(&[(3.,6.),(6.,6.),(8.,7.),(16.,17.),(18.,18.),(21.,18.)])||s(&[(17.,14.),(21.,18.),(17.,22.)])||s(&[(3.,18.),(6.,18.),(8.,17.),(10.,14.)])||s(&[(14.,10.),(16.,7.),(18.,6.),(21.,6.)])||s(&[(17.,2.),(21.,6.),(17.,10.)]),
  Icon::Prev=>s(&[(5.,5.),(5.,19.)])||s(&[(18.,5.),(8.,12.),(18.,19.),(18.,5.)]),
  Icon::Next=>s(&[(19.,5.),(19.,19.)])||s(&[(6.,5.),(16.,12.),(6.,19.),(6.,5.)]),
  Icon::Repeat|Icon::RepeatOne=>s(&[(3.,11.),(3.,9.),(4.,7.),(6.,6.),(21.,6.)])||s(&[(17.,2.),(21.,6.),(17.,10.)])||s(&[(21.,13.),(21.,15.),(20.,17.),(18.,18.),(3.,18.)])||s(&[(7.,14.),(3.,18.),(7.,22.)])||(icon==Icon::RepeatOne&&stroke(x,y,&[(10.5,10.),(12.5,8.5),(12.5,15.)],1.45)),
  _=>false
 };
 if on{fore}else{BG}
}
fn raster(icon:Icon,n:usize,accent:bool)->Vec<u32>{
 let mut p=vec![BG;n*n];let scale=24.0/n as f32;
 // 4x4 subpixel coverage, only on cache misses, in the UI thread.
 for y in 0..n{for x in 0..n{let(mut r,mut g,mut b)=(0u32,0u32,0u32);for sy in 0..4{for sx in 0..4{
  let c=sample(icon,(x as f32+(sx as f32+0.5)*0.25)*scale,(y as f32+(sy as f32+0.5)*0.25)*scale,accent);
  r+=(c>>16)&255;g+=(c>>8)&255;b+=c&255;
 }}p[y*n+x]=(((r+8)/16)<<16)|(((g+8)/16)<<8)|((b+8)/16);}}
 p
}
#[derive(Default)]struct Slot{size:usize,pixels:Vec<u32>}
thread_local!{static CACHE:RefCell<[Slot;14]>=RefCell::new(std::array::from_fn(|_|Slot::default()));}
#[repr(C)]struct Info{size:u32,width:i32,height:i32,planes:u16,bits:u16,compression:u32,image_size:u32,xppm:i32,yppm:i32,used:u32,important:u32}
#[link(name="gdi32")]extern "system"{fn SetDIBitsToDevice(dc:H,x:i32,y:i32,w:u32,h:u32,sx:i32,sy:i32,start:u32,lines:u32,p:*const c_void,info:*const Info,usage:u32)->i32;}
fn icon_size(icon:Icon,r:Rect,dpi:i32)->i32{let logical=if icon.center(){30}else{19};((logical*dpi+48)/96).min(r.w()-2).min(r.h()-2).clamp(0,80)}
pub unsafe fn draw(dc:H,r:Rect,dpi:i32,icon:Icon,accent:bool){
 let n=icon_size(icon,r,dpi);if n<8{return;}
 let x=r.left+(r.w()-n)/2;let y=r.top+(r.h()-n)/2;
 CACHE.with(|cache|{let mut cache=cache.borrow_mut();let slot=&mut cache[icon as usize*2+accent as usize];if slot.size!=n as usize{slot.pixels=raster(icon,n as usize,accent);slot.size=n as usize;}
 let info=Info{size:40,width:n,height:-n,planes:1,bits:32,compression:0,image_size:(n*n*4)as u32,xppm:0,yppm:0,used:0,important:0};
 SetDIBitsToDevice(dc,x,y,n as u32,n as u32,0,0,0,n as u32,slot.pixels.as_ptr().cast(),&info,0);
 });
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn topbar_raster(){assert_eq!(std::mem::size_of::<Info>(),40);for n in [12,19,28,30,45,60]{for icon in [Icon::Shuffle,Icon::Prev,Icon::Play,Icon::Pause,Icon::Next,Icon::Repeat,Icon::RepeatOne]{for active in [false,true]{let p=raster(icon,n,active);assert_eq!(p.len(),n*n);assert_eq!(p[0],BG);assert!(p.iter().any(|&c|c!=BG));assert!(p.iter().any(|&c|c!=BG&&c!=WHITE&&c!=CYAN&&c!=HOVER&&c!=DARK));}}}
 let p=raster(Icon::Pause,30,false);assert!(p.contains(&CYAN));assert!(p.contains(&DARK));assert_ne!(p,raster(Icon::Play,30,false));assert_ne!(p,raster(Icon::Pause,30,true));assert_eq!(sample(Icon::Next,19.,12.,false),WHITE);assert_eq!(sample(Icon::Next,19.,12.,true),CYAN);assert_ne!(raster(Icon::Next,24,false),raster(Icon::Next,24,true));
 println!("PLAYER TOPBAR ICON RASTER PASS");}
}
