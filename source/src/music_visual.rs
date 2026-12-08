//! Display-only spectrum. No audio mutation, no worker or GPU resources.
use crate::win::{H,Rect,fill,SetStretchBltMode};
use std::ffi::c_void;
use std::time::Duration;

pub const BANDS:usize=32;
const W:usize=128;
const HGT:usize=48;
const STEPS:u8=12;
// 32-bit BI_RGB DIB pixels are 0x00RRGGBB, not COLORREF.
// Match the player surface exactly; no visible spectrum panel or grid.
const SPECTRUM_BG:u32=0x000e0e0e;
const SPECTRUM_ACTIVE:u32=0x0067e8f9;
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum Mode { Off, Light, #[default] Classic }
impl Mode {
    pub fn parse(s:&str)->Self { match s.trim(){"off"=>Self::Off,"light"=>Self::Light,_=>Self::Classic} }
    pub fn key(self)->&'static str {match self{Self::Off=>"off",Self::Light=>"light",Self::Classic=>"classic"}}
    pub fn count(self)->usize {match self{Self::Off=>0,Self::Light=>24,Self::Classic=>32}}
    // WM_TIMER is best-effort; 34 ms caps nominal Classic cadence below 30 Hz.
    pub fn frame_ms(self)->u32 {match self{Self::Off=>0,Self::Light=>50,Self::Classic=>34}}
    pub fn analysis_ms(self)->u32 {match self{Self::Off=>0,Self::Light=>100,Self::Classic=>60}}
}
#[derive(Default)]
pub struct Frame {level:[f32;BANDS],peak:[f32;BANDS],hold:[f32;BANDS]}
impl Frame {
    pub fn clear(&mut self){*self=Self::default();}
    fn pixels(&self,n:usize)->([u8;BANDS],[u8;BANDS]) {
        let(mut levels,mut peaks)=([0;BANDS],[0;BANDS]);
        for i in 0..n {levels[i]=(self.level[i]*STEPS as f32).round() as u8;peaks[i]=(self.peak[i]*STEPS as f32).round() as u8;}
        (levels,peaks)
    }
    pub fn advance(&mut self,mode:Mode,bars:&[f32;BANDS],elapsed:Duration)->bool {
        let n=mode.count();if n==0{return false;}
        let before=self.pixels(n);
        let dt=elapsed.as_secs_f32().clamp(0.,0.15);
        for i in 0..n {
            // Light groups adjacent real frequency bands, not synthetic animation.
            let start=i*BANDS/n;let end=((i+1)*BANDS/n).max(start+1);
            let target=bars[start..end].iter().copied().filter(|x|x.is_finite()).fold(0.,f32::max).clamp(0.,1.);
            let x=&mut self.level[i];
            if target>*x{*x+=((target-*x)*0.85).min(target-*x);}else{*x=(*x-dt*2.4).max(target);}
            if *x<0.015{*x=0.;}
            if *x>self.peak[i]{self.peak[i]=*x;self.hold[i]=0.14;}
            else if self.hold[i]>0.{self.hold[i]=(self.hold[i]-dt).max(0.);}
            else{self.peak[i]=(self.peak[i]-dt*1.65).max(*x);}
        }
        let after=self.pixels(n);before.0!=after.0||(mode==Mode::Classic&&before.1!=after.1)
    }
    fn raster(&self,mode:Mode,p:&mut [u32;W*HGT]){
        p.fill(SPECTRUM_BG);let n=mode.count();if n==0{return;}
        let (levels,peaks)=self.pixels(n);
        for i in 0..n {
            let x0=i*W/n;let x1=(i+1)*W/n-1;
            for j in 0..(levels[i] as usize).min(STEPS as usize) {
                let y=HGT-1-j*4;
                for yy in y-2..=y {p[yy*W+x0..yy*W+x1].fill(SPECTRUM_ACTIVE);}
            }
            if mode==Mode::Classic && peaks[i]>0 {
                let y=HGT-(peaks[i] as usize).min(STEPS as usize)*4;
                p[y*W+x0..y*W+x1].fill(SPECTRUM_ACTIVE);
            }
        }
    }
}
#[repr(C)]struct BitmapInfo {size:u32,width:i32,height:i32,planes:u16,bits:u16,compression:u32,image_size:u32,xppm:i32,yppm:i32,used:u32,important:u32}
#[link(name="gdi32")]extern "system"{
    fn StretchDIBits(dc:H,x:i32,y:i32,w:i32,h:i32,sx:i32,sy:i32,sw:i32,sh:i32,p:*const c_void,info:*const BitmapInfo,usage:u32,rop:u32)->i32;
}
pub unsafe fn draw(dc:H,r:Rect,mode:Mode,frame:&Frame){
    if r.w()<=0||r.h()<=0{return;}
    if mode==Mode::Off{fill(dc,r,SPECTRUM_BG);return;}
    let mut pixels=[0u32;W*HGT];frame.raster(mode,&mut pixels);
    let info=BitmapInfo{size:40,width:W as i32,height:-(HGT as i32),planes:1,bits:32,compression:0,image_size:(W*HGT*4)as u32,xppm:0,yppm:0,used:0,important:0};
    let old=SetStretchBltMode(dc,3); // COLORONCOLOR, crisp pixel segments
    let result=StretchDIBits(dc,r.left,r.top,r.w(),r.h(),0,0,W as i32,HGT as i32,pixels.as_ptr().cast(),&info,0,0x00cc0020);
    if old!=0{SetStretchBltMode(dc,old);}
    if result==0||result==-1{fill(dc,r,SPECTRUM_BG);}
}
#[cfg(test)]mod tests {
    use super::*;
    #[test]fn cyan_palette(){
        let mut f=Frame::default();let mut p=[0;W*HGT];
        f.level[0]=0.5;f.peak[0]=0.75;
        for mode in [Mode::Classic,Mode::Light]{
            f.raster(mode,&mut p);
            assert_eq!(p[47*W],0x0067e8f9); // first active segment
            assert_eq!(p[47*W+W-2],0x000e0e0e); // no inactive segment
            assert_eq!(p[0],0x000e0e0e); // same as player surface
            assert!(p.iter().all(|&c|matches!(c,0x0067e8f9|0x000e0e0e)));
        }
        f.raster(Mode::Classic,&mut p);assert_eq!(p[12*W],0x0067e8f9); // peak cap
        f.raster(Mode::Off,&mut p);assert!(p.iter().all(|&c|c==SPECTRUM_BG));
        f.clear();for mode in [Mode::Classic,Mode::Light]{f.raster(mode,&mut p);assert!(p.iter().all(|&c|c==SPECTRUM_BG));}
        // A smaller frame must erase prior bars rather than leave trails.
        f.level[0]=1.;f.raster(Mode::Classic,&mut p);assert_eq!(p[1*W],SPECTRUM_ACTIVE);
        f.level[0]=0.25;f.raster(Mode::Classic,&mut p);assert_eq!(p[1*W],SPECTRUM_BG);assert_eq!(p[47*W],SPECTRUM_ACTIVE);
        println!("VISUALIZER CYAN PALETTE PASS");
        println!("VISUALIZER NO GRID AND CLEAR PASS");
    }
    #[test]fn modes(){assert_eq!(Mode::parse("off").frame_ms(),0);assert_eq!(Mode::Light.count(),24);assert_eq!(Mode::Light.frame_ms(),50);assert_eq!(Mode::Classic.count(),32);assert_eq!(Mode::parse("invalid"),Mode::Classic);assert_eq!(std::mem::size_of::<BitmapInfo>(),40);}
    #[test]fn real_signal_and_decay(){let mut f=Frame::default();let mut b=[0.;BANDS];b[17]=1.;assert!(f.advance(Mode::Classic,&b,Duration::from_millis(34)));assert_eq!(f.level[0],0.);assert!(f.level[17]>0.8);for _ in 0..80{f.advance(Mode::Classic,&[0.;BANDS],Duration::from_millis(34));}assert_eq!(f.pixels(32),([0;32],[0;32]));f.clear();assert!(!f.advance(Mode::Off,&b,Duration::from_millis(34)));}
    #[test]fn raster_bounds_and_light_grouping(){let mut f=Frame::default();let mut p=[0;W*HGT];let mut b=[0.;BANDS];b[31]=1.;f.advance(Mode::Light,&b,Duration::from_millis(50));assert!(f.level[23]>0.);assert_eq!(f.level[22],0.);for mode in [Mode::Classic,Mode::Light,Mode::Off]{f.raster(mode,&mut p);}println!("VISUALIZER MODES AND RASTER PASS");}
}
