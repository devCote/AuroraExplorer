//! Peak-bounded crossfade control. Separate MFPlay transports; not sample-gapless.
use std::{fs,path::PathBuf};
pub const MAX_SECONDS:u8=15;
pub fn adjust(seconds:u8,delta:i8)->u8{(i16::from(seconds)+i16::from(delta)).rem_euclid(i16::from(MAX_SECONDS)+1) as u8}
pub fn gains(progress:f64)->(f32,f32){
 let t=if progress.is_finite(){progress.clamp(0.,1.)}else{0.};
 let (b,a)=(t*std::f64::consts::FRAC_PI_2).sin_cos();
 // Equal-power-shaped curve with conservative sum headroom. Correlated full-scale
 // streams cannot exceed the master amplitude; not a true constant-power mixer.
 let norm=(a+b).max(1.);((a/norm)as f32,(b/norm)as f32)
}
pub fn progress(position:i64,start:i64,end:i64)->f64{if end<=start{1.}else{(position.saturating_sub(start)as f64/end.saturating_sub(start)as f64).clamp(0.,1.)}}
fn path()->Option<PathBuf>{std::env::var_os("LOCALAPPDATA").map(|p|PathBuf::from(p).join("AuroraExplorer").join("crossfade-v1.txt"))}
pub fn load()->u8{path().and_then(|p|fs::read_to_string(p).ok()).and_then(|s|s.trim().parse::<u8>().ok()).filter(|v|*v<=MAX_SECONDS).unwrap_or(0)}
pub fn save(seconds:u8)->std::io::Result<()>{if let Some(p)=path(){if let Some(parent)=p.parent(){fs::create_dir_all(parent)?;}let tmp=p.with_extension(format!("{}.tmp",std::process::id()));fs::write(&tmp,seconds.min(MAX_SECONDS).to_string())?;if let Err(e)=fs::rename(&tmp,&p){let _=fs::remove_file(tmp);return Err(e);}}Ok(())}
#[cfg(test)]mod tests{use super::*;
 #[test]fn peak_safe_fade_curve(){assert_eq!(gains(0.),(1.,0.));let(a,b)=gains(1.);assert!(a<1e-6&&(b-1.).abs()<1e-6);let(mut old,mut new)=(1.,0.);for i in 0..=1000{let(a,b)=gains(i as f64/1000.);assert!(a<=old+1e-6&&b>=new-1e-6);assert!(a>=0.&&b>=0.&&a+b<=1.000001);old=a;new=b;}assert_eq!(gains(0.5),(0.5,0.5));}
 #[test]fn bounded_fade_clock_and_settings(){assert_eq!(progress(15,10,20),0.5);assert_eq!(progress(0,10,20),0.);assert_eq!(progress(21,10,20),1.);assert_eq!(adjust(15,1),0);assert_eq!(adjust(0,-1),15);}
}
