//! Native single-line EDIT keeps its keyboard, mouse, clipboard, undo and IME
//! behavior. Only its painting is replaced; no system colors are changed.
use crate::win::*;
use std::ptr::null;
const BG:u32=0x0e0e0e;
const FG:u32=0xe6e6e6;
const SELECT:u32=0x1c3c44;
const ACCENT:u32=0x67e8f9;
type Subclass=unsafe extern "system" fn(H,u32,W,L,usize,usize)->L;
#[link(name="comctl32")]
extern "system" {
    fn SetWindowSubclass(h:H,proc:Option<Subclass>,id:usize,data:usize)->i32;
    fn RemoveWindowSubclass(h:H,proc:Option<Subclass>,id:usize)->i32;
    fn DefSubclassProc(h:H,msg:u32,w:W,l:L)->L;
}
#[link(name="gdi32")]
extern "system" {
    fn GetTextExtentPoint32W(dc:H,s:*const u16,n:i32,size:*mut Size)->i32;
    fn TextOutW(dc:H,x:i32,y:i32,s:*const u16,n:i32)->i32;
    fn SaveDC(dc:H)->i32;
    fn RestoreDC(dc:H,n:i32)->i32;
    fn IntersectClipRect(dc:H,l:i32,t:i32,r:i32,b:i32)->i32;
    fn SetBkColor(dc:H,c:u32)->u32;
}
thread_local! { static BRUSH: std::cell::Cell<H> = const {std::cell::Cell::new(0)}; }
pub unsafe fn brush()->H { BRUSH.with(|b| { if b.get()==0 {b.set(CreateSolidBrush(color(BG)));} b.get() }) }
pub unsafe fn cleanup(){BRUSH.with(|b|{let h=b.replace(0);if h!=0{DeleteObject(h);}});}
pub unsafe fn color_edit(dc:H)->H{SetTextColor(dc,color(FG));SetBkColor(dc,color(BG));brush()}
pub unsafe fn attach(h:H)->bool{if SetWindowSubclass(h,Some(proc),1,0)==0{return false;}
    // Native hit testing and scrolling use the same margins as custom drawing.
    SendMessageW(h,0x00d3,3,4|(4<<16)); // EM_SETMARGINS
    SendMessageW(h,0x00c5,32767,0); // EM_SETLIMITTEXT (UTF-16 units)
    true
}
unsafe fn extent(dc:H,s:&[u16])->i32{if s.is_empty(){return 0;}let mut v=Size{cx:0,cy:0};GetTextExtentPoint32W(dc,s.as_ptr(),s.len() as i32,&mut v);v.cx}
fn selection(a:usize,b:usize,len:usize)->(usize,usize){(a.min(b).min(len),a.max(b).min(len))}
unsafe fn draw(h:H,dc:H){
    let mut r=Rect::default();GetClientRect(h,&mut r);if r.w()<=0||r.h()<=0{return;}
    fill(dc,r,BG);
    let font=SendMessageW(h,0x31,0,0); // WM_GETFONT
    let old=if font!=0{SelectObject(dc,font)}else{0};
    SetBkMode(dc,1);
    let len=GetWindowTextLengthW(h).clamp(0,32767) as usize;
    let mut s=vec![0u16;len+1];let n=GetWindowTextW(h,s.as_mut_ptr(),s.len() as i32).max(0) as usize;s.truncate(n);
    let mut a=0u32;let mut b=0u32;SendMessageW(h,0x00b0,(&mut a as *mut u32) as usize,(&mut b as *mut u32) as isize);
    let (a,b)=selection(a as usize,b as usize,s.len());
    // EM_CHARFROMPOS returns the UTF-16 offset at the left margin. EM_POSFROMCHAR
    // gives the real position, including the native control's horizontal scroll.
    let at=SendMessageW(h,0x00d7,0,((r.h()/2)<<16|4) as L) as u16 as usize;
    let idx=at.min(s.len().saturating_sub(1));
    let pos=if s.is_empty(){-1}else{SendMessageW(h,0x00d6,idx,0)};
    let origin=if pos==-1{4}else{point(pos).x-extent(dc,&s[..idx])};
    let mut metrics=Size{cx:0,cy:0};GetTextExtentPoint32W(dc,wide("M").as_ptr(),1,&mut metrics);
    let y=if pos==-1{((r.h()-metrics.cy)/2).max(0)}else{point(pos).y.max(0)};
    let saved=SaveDC(dc);
    if saved!=0{
        IntersectClipRect(dc,4,0,(r.right-4).max(4),r.bottom);
        // Paint the full line once (preserves glyph shaping across selection),
        // with an Aurora-colored selection background and subtle underline.
        if a<b{let x=origin+extent(dc,&s[..a]);let end=origin+extent(dc,&s[..b]);
            fill(dc,Rect::new(x,y,end-x,metrics.cy.max(1)),SELECT);
            fill(dc,Rect::new(x,y+metrics.cy.max(1)-1,end-x,1),ACCENT);
        }
        SetTextColor(dc,color(FG));if !s.is_empty(){TextOutW(dc,origin,y,s.as_ptr(),s.len() as i32);}
        RestoreDC(dc,saved);
    }
    if GetFocus()==h {fill(dc,Rect::new(0,r.bottom-1,r.w(),1),ACCENT);}
    if old!=0{SelectObject(dc,old);}
}
unsafe extern "system" fn proc(h:H,m:u32,w:W,l:L,id:usize,_:usize)->L{
    match m{
        0x000f=>{let mut p:Paint=std::mem::zeroed();let dc=BeginPaint(h,&mut p);if dc!=0{draw(h,dc);EndPaint(h,&p);}return 0;},
        0x0318=>{draw(h,w as H);return 0;}, // WM_PRINTCLIENT
        0x0014=>return 1,
        0x0082=>{RemoveWindowSubclass(h,Some(proc),id);return DefSubclassProc(h,m,w,l);},
        _=>{}
    }
    let result=DefSubclassProc(h,m,w,l);
    // Default edit processing retains native caret, selection, undo, IME and
    // word navigation. Repaint on mutations instead of running a timer.
    if matches!(m,0x0005|0x0007|0x0008|0x000c|0x0030|0x00b1|0x00c2|0x00d3|0x0100..=0x0109|0x010d..=0x010f|0x0200..=0x0205|0x0215|0x0300..=0x0304|0x0281..=0x0288){InvalidateRect(h,null(),0);UpdateWindow(h);}
    result
}
#[cfg(test)]mod tests{use super::*;#[test]fn selection_clamps(){assert_eq!(selection(6,2,4),(2,4));assert_eq!(selection(0,0,5),(0,0));assert_eq!(selection(100,200,5),(5,5));}}
