//! Всплывающие меню Проводника: до двух уровней, сверху может быть ряд кнопок. Фокус не забирают.
use crate::art::{self, Art};
use crate::icons::{Cw, Ic, Icons};
use std::cell::RefCell;
use std::rc::Rc;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::win::{App, Ctx, Ev, Hit};
use wingfx::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Pic { No, Glyph(u32), Art(Art), File(Ic, String) }
#[derive(Clone, Debug)]
pub struct It { pub id: u32, pub pic: Pic, pub text: String, pub key: &'static str, pub on: bool, pub mark: u32, pub sub: Vec<It> }
pub fn it(id: u32, pic: Pic, text: &str) -> It { It { id, pic, text: text.into(), key: "", on: true, mark: 0, sub: vec![] } }
pub fn gl(id: u32, g: u32, text: &str) -> It { it(id, Pic::Glyph(g), text) }
pub fn sep() -> It { it(0, Pic::No, "") }
impl It {
    pub fn key(mut self, k: &'static str) -> It { self.key = k; self }
    pub fn on(mut self, v: bool) -> It { self.on = v; self }
    /// Отметка: точка у выбранного из нескольких, галочка у включённого.
    pub fn dot(mut self, v: bool) -> It { self.mark = if v { 0x2022 } else { 0 }; self }
    pub fn check(mut self, v: bool) -> It { self.mark = if v { 0xE73E } else { 0 }; self }
    pub fn sub(mut self, v: Vec<It>) -> It { self.sub = v; self }
    pub fn is_sep(&self) -> bool { self.text.is_empty() }
}
#[derive(Default, Clone)]
pub struct Body { pub top: Vec<It>, pub items: Vec<It>, marks: bool }
impl Body {
    pub fn new(top: Vec<It>, mut items: Vec<It>) -> Body {
        items.dedup_by(|a, b| a.is_sep() && b.is_sep());
        let marks = items.iter().any(|i| i.mark != 0);
        Body { top, items, marks }
    }
    pub fn size(&self, cw: &mut Cw) -> (f32, f32) {
        let mut key = 0f32;
        let mut txt = 0f32;
        for i in &self.items { txt = txt.max(cw.w(&i.text, 14.0)); key = key.max(if i.key.is_empty() { 0.0 } else { cw.w(i.key, 12.0) + 24.0 }).max(if i.sub.is_empty() { 0.0 } else { 24.0 }); }
        let w = (if self.marks { 24.0 } else { 0.0 } + 44.0 + txt + key + 20.0).ceil().clamp(120.0, 460.0).max(self.top.len() as f32 * 40.0 + 12.0);
        (w, 6.0 + if self.top.is_empty() { 0.0 } else { 45.0 } + self.items.iter().map(rh).sum::<f32>())
    }
    pub fn y(&self, i: usize) -> f32 { 3.0 + if self.top.is_empty() { 0.0 } else { 45.0 } + self.items[..i].iter().map(rh).sum::<f32>() }
    /// Следующий доступный пункт (ряд кнопок идёт первым).
    pub fn next(&self, from: Option<usize>, d: i32) -> Option<usize> {
        let n = (self.top.len() + self.items.len()) as i32;
        let mut i = from.map_or(if d > 0 { self.top.len() as i32 - 1 } else { n }, |x| x as i32);
        for _ in 0..n { i = (i + d).rem_euclid(n); let t = self.get(i as usize)?; if t.on && !t.is_sep() { return Some(i as usize); } }
        None
    }
    pub fn get(&self, i: usize) -> Option<&It> { self.top.get(i).or_else(|| self.items.get(i.checked_sub(self.top.len())?)) }
}
fn rh(i: &It) -> f32 { if i.is_sep() { 5.0 } else { 32.0 } }
#[derive(Default)]
pub struct Shared { pub body: Body, pub hot: Option<usize> }
pub type Sh = Rc<RefCell<Shared>>;
/// Сообщения хозяину: выбран пункт, указатель на пункте (wparam — уровень, lparam — номер или −1).
pub const PICK: u32 = 3;
pub const HOT: u32 = 4;

pub struct Fly { sh: Sh, icons: Icons, owner: HWND, level: usize, t: Theme, zones: Vec<R>, down: Option<usize>, last: (f32, f32) }
impl Fly {
    pub fn new(h: HWND, owner: HWND, level: usize, sh: Sh, t: Theme) -> Fly { Fly { sh, icons: Icons::new(h, WM_APP + 2), owner, level, t, zones: vec![], down: None, last: (-1.0, -1.0) } }
    fn at(&self, x: f32, y: f32) -> Option<usize> { let s = self.sh.borrow(); self.zones.iter().position(|z| z.has(x, y)).filter(|i| s.body.get(*i).is_some_and(|t| !t.is_sep())) }
    fn tell(&self, m: u32, i: Option<usize>) { unsafe { let _ = PostMessageW(Some(self.owner), WM_APP + m, WPARAM(self.level), LPARAM(i.map_or(-1, |i| i as isize))); } }
}
impl App for Fly {
    fn theme(&self) -> Theme { self.t }
    fn hit(&self, _: f32, _: f32, _: f32) -> Hit { Hit::Client }
    fn paint(&mut self, g: &mut Gfx, _: &Ctx) {
        self.icons.take();
        self.icons.frame();
        let sh = self.sh.clone();
        let s = sh.borrow();
        let t = self.t;
        self.zones.clear();
        g.fill(r(0.0, 0.0, g.w, g.h), if t.dark { 0x08FFFFFF } else { 0x60FFFFFF });
        let bg = t.flyout;
        for (i, k) in s.body.top.iter().enumerate() {
            let a = r(6.0 + i as f32 * 40.0, 4.0, 38.0, 38.0);
            self.zones.push(a);
            if s.hot == Some(i) && k.on { g.round(a, 4.0, if self.down == Some(i) { t.press } else { t.hover }); }
            if let Pic::Art(p) = k.pic { art::draw(g, p, a.x + 19.0, 23.0, if k.on { t.text } else { t.text_dis }, if k.on { t.accent } else { t.text_dis }, bg); }
        }
        let n = s.body.top.len();
        if n > 0 { g.hline(0.0, 45.0, g.w, t.divider); }
        let m = if s.body.marks { 24.0 } else { 0.0 };
        for (j, k) in s.body.items.iter().enumerate() {
            let a = r(0.0, s.body.y(j), g.w, rh(k));
            self.zones.push(a);
            if k.is_sep() { g.hline(0.0, a.y + 2.0, g.w, t.divider); continue; }
            let c = if k.on { t.text } else { t.text_dis };
            if s.hot == Some(n + j) && k.on { g.round(a.inset(4.0, 1.0), 4.0, if self.down == Some(n + j) { t.press } else { t.hover }); }
            if k.mark == 0x2022 { g.circle(20.0, a.y + 16.0, 2.6, c); } else if k.mark != 0 { g.glyph(k.mark, r(8.0, a.y, 24.0, 32.0), 12.0, c); }
            match &k.pic {
                Pic::No => {}
                Pic::Glyph(x) => g.glyph(*x, r(m + 10.0, a.y, 24.0, 32.0), 16.0, c),
                Pic::Art(p) => art::draw(g, *p, m + 22.0, a.y + 16.0, c, if k.on { t.accent } else { c }, bg),
                Pic::File(ic, p) => { self.icons.draw(g, ic, p, r(m + 14.0, a.y + 8.0, 16.0, 16.0), false, 1.0); }
            }
            g.text(&k.text, r(m + 44.0, a.y, g.w - m - 60.0, 32.0), ui(14.0), Al::L, c);
            if !k.key.is_empty() { g.text(k.key, r(0.0, a.y, g.w - 14.0, 32.0), ui(12.0), Al::R, if k.on { t.text2 } else { c }); }
            if !k.sub.is_empty() { g.glyph(0xE76C, r(g.w - 30.0, a.y, 20.0, 32.0), 10.0, c); }
        }
    }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        match e {
            Ev::Move(x, y) => {
                // Окно, выехавшее под неподвижный указатель, не должно сбивать выбор с клавиатуры.
                if self.last == (x, y) { return; }
                self.last = (x, y);
                let n = self.at(x, y);
                if self.sh.borrow().hot != n { self.sh.borrow_mut().hot = n; self.tell(HOT, n); cx.redraw(); }
            }
            Ev::Leave => { if self.level == 1 { self.sh.borrow_mut().hot = None; } else { self.tell(HOT, None); } cx.redraw(); }
            Ev::Down(x, y, _) => { self.down = self.at(x, y); cx.redraw(); }
            Ev::Up(x, y) => { let n = self.at(x, y); if n.is_some() && self.down.take() == n && self.sh.borrow().body.get(n.unwrap()).is_some_and(|i| i.on) { self.tell(PICK, n); } cx.redraw(); }
            Ev::User(2, ..) => cx.redraw(),
            Ev::Theme => self.t = Theme::new(system_dark()),
            _ => {}
        }
    }
}
