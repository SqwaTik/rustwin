//! Системное контекстное меню, описанное данными.
use crate::*;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Mi { pub id: u32, pub text: String, pub on: bool, pub check: bool, pub radio: bool, pub def: bool, /// Значок слева (только в `fmenu`).
    pub gl: u32, pub sub: Vec<Mi> }
pub fn mi(id: u32, t: &str) -> Mi { Mi { id, text: t.into(), on: true, check: false, radio: false, def: false, gl: 0, sub: vec![] } }
pub fn sep() -> Mi { mi(0, "") }
pub fn sub(t: &str, v: Vec<Mi>) -> Mi { Mi { sub: v, ..mi(0, t) } }
impl Mi {
    pub fn on(mut self, v: bool) -> Mi { self.on = v; self }
    pub fn check(mut self, v: bool) -> Mi { self.check = v; self }
    pub fn radio(mut self, v: bool) -> Mi { self.check = v; self.radio = true; self }
    pub fn gl(mut self, v: u32) -> Mi { self.gl = v; self }
    pub fn bold(mut self) -> Mi { self.def = true; self }
}
unsafe fn build(v: &[Mi]) -> HMENU {
    let m = CreatePopupMenu().unwrap_or_default();
    for i in v {
        if i.text.is_empty() { let _ = AppendMenuW(m, MF_SEPARATOR, 0, None); continue; }
        let t = w(&i.text.replace('&', "&&"));
        let mut f = MF_STRING;
        if !i.on { f |= MF_GRAYED; }
        if i.check { f |= MF_CHECKED; }
        let id = if i.sub.is_empty() { i.id as usize } else { f |= MF_POPUP; build(&i.sub).0 as usize };
        let _ = AppendMenuW(m, f, id, PCWSTR(t.as_ptr()));
        if i.radio && i.check { let _ = CheckMenuRadioItem(m, i.id, i.id, i.id, 0); }
        if i.def { let _ = SetMenuDefaultItem(m, i.id, 0); }
    }
    m
}
/// Модальный показ меню; координаты в DIP окна, результат — id пункта или 0.
pub fn popup(v: Vec<Mi>, x: f32, y: f32, right: bool) -> win::Modal {
    Box::new(move |h| unsafe {
        let s = win::scale(h);
        let mut p = POINT { x: (x * s) as i32, y: (y * s) as i32 };
        let _ = ClientToScreen(h, &mut p);
        let m = build(&v);
        let a = if right { TPM_RIGHTALIGN } else { TPM_LEFTALIGN };
        let _ = SetForegroundWindow(h);
        let c = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | a, p.x, p.y, None, h, None);
        let _ = DestroyMenu(m);
        c.0 as u32
    })
}
