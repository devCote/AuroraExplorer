//! Bounded, rational-phase, Kaiser-windowed sinc conversion. Float PCM only.
//! Equal-rate streams bypass the FIR, equal-channel streams bypass channel mapping.
const PHASES:usize=256;
const CHUNK:usize=2048;
fn i0(x:f64)->f64{let mut sum=1.;let mut term=1.;for k in 1..=32{term*=x*x/(4.*(k*k) as f64);sum+=term;if term<sum*1e-15{break;}}sum}
fn sinc(x:f64)->f64{if x.abs()<1e-12{1.}else{let p=std::f64::consts::PI*x;p.sin()/p}}
fn count(n:u64,src:u32,dst:u32)->u64{((n as u128*dst as u128+src as u128/2)/src as u128) as u64}
struct Fir{radius:usize,table:Vec<f32>}
impl Fir{
 fn new(src:u32,dst:u32)->Self{
  let ratio=(dst as f64/src as f64).min(1.);let cutoff=0.94*ratio;
  let radius=(64./ratio).ceil() as usize;let width=radius*2;let mut table=Vec::with_capacity((PHASES+1)*width);
  let beta=10.;let norm=i0(beta);
  for phase in 0..=PHASES{
   let frac=phase as f64/PHASES as f64;let mut row=Vec::with_capacity(width);let mut sum=0.;
   for j in 0..width{let x=j as f64-radius as f64+1.-frac;let z=x/radius as f64;let w=if z.abs()>=1.{0.}else{i0(beta*(1.-z*z).sqrt())/norm};let c=cutoff*sinc(cutoff*x)*w;row.push(c);sum+=c;}
   table.extend(row.into_iter().map(|x|(x/sum)as f32));
  }Self{radius,table}
 }
}
pub(super) struct Converter{src:u32,dst:u32,in_ch:usize,out_ch:usize,fir:Option<Fir>,buf:Vec<f32>,base:u64,received:u64,emitted:u64,finished:bool,first:[f32;2],last:[f32;2]}
impl Converter{
 pub(super) fn new(src:u32,in_ch:usize,dst:u32,out_ch:usize)->Result<Self,String>{
  if !(8000..=192000).contains(&src)||!(8000..=192000).contains(&dst)||!(1..=2).contains(&in_ch)||!(1..=2).contains(&out_ch){return Err("Unsupported conversion format".into());}
  let fir=if src==dst{None}else{Some(Fir::new(src,dst))};
  Ok(Self{src,dst,in_ch,out_ch,fir,buf:Vec::new(),base:0,received:0,emitted:0,finished:false,first:[0.;2],last:[0.;2]})
 }
 pub(super) fn push(&mut self,pcm:&[f32])->Result<(),String>{
  if self.finished||pcm.len()%self.in_ch!=0||pcm.len()/self.in_ch>CHUNK{return Err("Invalid converter input block".into());}
  // A consumer must drain ready frames before feeding again; fixed memory bound.
  let radius=self.fir.as_ref().map_or(0,|f|f.radius);if self.buf.len()/self.out_ch>2*radius+CHUNK*2{return Err("Converter input backlog".into());}
  for frame in pcm.chunks_exact(self.in_ch){let pair=match(self.in_ch,self.out_ch){(1,2)=>[frame[0],frame[0]],(2,1)=>[(frame[0]+frame[1])*0.5,0.],(1,1)=>[frame[0],0.],_=>[frame[0],frame[1]]};if self.received==0{self.first=pair;}self.last=pair;self.buf.extend_from_slice(&pair[..self.out_ch]);self.received+=1;}
  Ok(())
 }
 pub(super) fn finish(&mut self){self.finished=true;}
 pub(super) fn done(&self)->bool{self.finished&&self.emitted>=count(self.received,self.src,self.dst)}
 fn sample(&self,n:i64,ch:usize)->f64{if n<0{return self.first[ch] as f64;}let n=n as u64;if n>=self.received{return self.last[ch] as f64;}debug_assert!(n>=self.base);self.buf[(n-self.base)as usize*self.out_ch+ch] as f64}
 pub(super) fn pull(&mut self,frames:usize,out:&mut Vec<f32>)->usize{
  let before=out.len();
  while (out.len()-before)/self.out_ch<frames&&!self.done(){
   if self.received==0{break;}
   let pos=self.emitted as u128*self.src as u128;let center=(pos/self.dst as u128) as u64;let rem=(pos%self.dst as u128)as u64;
   if let Some(fir)=&self.fir{
    if !self.finished&&center+fir.radius as u64>=self.received{break;}
    let phase=rem*PHASES as u64;let p=(phase/self.dst as u64)as usize;let mix=(phase%self.dst as u64)as f64/self.dst as f64;let width=fir.radius*2;
    for ch in 0..self.out_ch{let mut y=0.;for j in 0..width{let a=fir.table[p*width+j]as f64;let b=fir.table[(p+1)*width+j]as f64;let x=self.sample(center as i64-fir.radius as i64+1+j as i64,ch);y+=x*(a+(b-a)*mix);}out.push(y as f32);}
   }else{if center>=self.received{break;}let i=(center-self.base)as usize*self.out_ch;out.extend_from_slice(&self.buf[i..i+self.out_ch]);}
   self.emitted+=1;
  }
  let center=(self.emitted as u128*self.src as u128/self.dst as u128)as u64;let keep=center.saturating_sub(self.fir.as_ref().map_or(0,|f|f.radius as u64)).min(self.received);
  let drop=(keep-self.base)as usize*self.out_ch;if drop>0{self.buf.drain(..drop);self.base=keep;}
  (out.len()-before)/self.out_ch
 }
}
#[cfg(test)]mod tests{
 use super::*;
 fn convert(x:&[f32],src:u32,ic:usize,dst:u32,oc:usize,chunk:usize,pull:usize)->Vec<f32>{let mut c=Converter::new(src,ic,dst,oc).unwrap();let mut y=Vec::new();for p in x.chunks(chunk*ic){c.push(p).unwrap();while c.pull(pull,&mut y)==pull{}}c.finish();while !c.done(){assert!(c.pull(pull,&mut y)>0);}assert_eq!(y.len(),count((x.len()/ic)as u64,src,dst)as usize*oc);y}
 fn tone(rate:u32,hz:f64,n:usize)->Vec<f32>{(0..n).map(|i|(std::f64::consts::TAU*hz*i as f64/rate as f64).sin()as f32*0.5).collect()}
 fn rms(x:&[f32])->f64{(x.iter().map(|v|(*v as f64).powi(2)).sum::<f64>()/x.len()as f64).sqrt()}
 #[test]fn resample_bypass_and_channels(){let x=vec![-0.,0.25,-0.5,1.,-1.,0.125];let y=convert(&x,48000,2,48000,2,1,2);assert!(x.iter().zip(y).all(|(a,b)|a.to_bits()==b.to_bits()));let z=convert(&x,48000,2,48000,1,2,1);assert_eq!(z,vec![0.125,0.25,-0.4375]);let y=convert(&z,48000,1,48000,2,2,3);assert_eq!(y,vec![0.125,0.125,0.25,0.25,-0.4375,-0.4375]);println!("RESAMPLE BYPASS PASS");}
 #[test]fn resample_partition_and_length(){for(src,dst)in [(44100,48000),(48000,44100),(96000,48000),(8000,192000),(192000,8000)]{let x=tone(src,997.,3001);let a=convert(&x,src,1,dst,1,2048,997);let b=convert(&x,src,1,dst,1,127,31);assert_eq!(a,b);assert!(a.iter().all(|x|x.is_finite()));}for n in [1,2,3,63,64,65,127]{let x=vec![0.25;n];let y=convert(&x,44100,1,48000,1,13,11);assert!(y.iter().all(|x|(*x-0.25).abs()<1e-6));}println!("RESAMPLE STREAM PASS");}
 #[test]fn resample_frequency_response(){let x=tone(44100,1000.,8192);let y=convert(&x,44100,1,48000,1,2048,2048);let mid=&y[256..y.len()-256];let err=mid.iter().enumerate().map(|(i,v)|(*v as f64-0.5*(std::f64::consts::TAU*1000.*(i+256)as f64/48000.).sin()).powi(2)).sum::<f64>()/mid.len()as f64;assert!(err.sqrt()<0.0001,"passband RMS error {}",err.sqrt());let x=tone(96000,30000.,16384);let y=convert(&x,96000,1,48000,1,2048,997);let alias=rms(&y[256..y.len()-256]);assert!(alias<0.0001,"alias RMS {alias}");println!("RESAMPLE QUALITY PASS: error_rms={} alias_rms={alias}",err.sqrt());}
}
