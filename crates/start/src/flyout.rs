//! Всплывающие меню «Пуска»: списки команд и карточка пользователя. Фокус не забирают.
use crate::icons::Icons;
use std::cell::RefCell;
use std::rc::Rc;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::win::{popup_hide, App, Ctx, Ev, Hit};
use wingfx::*;

#[derive(Clone, Debug)]
pub struct Item { pub glyph: u32, pub text: String, pub check: bool }
#[derive(Clone, Debug, Default)]
pub enum Body { #[default] None, List(Vec<Item>), User(String, Option<String>) }
#[derive(Default)]
pub struct Shared { pub body: Body, pub hot: Option<usize> }
pub type Sh = Rc<RefCell<Shared>>;
pub const PICK: u32 = 3;
const PAD: f32 = 2.8;
pub fn size(g: &mut Gfx, b: &Body) -> (f32, f32) {
    match b {
        Body::None => (0.0, 0.0),
        Body::List(v) => (v.iter().map(|i| g.tw(&i.text, ui(14.0))).fold(0.0, f32::max).ceil() + 60.0, v.len() as f32 * 32.0 + 2.0 * PAD),
        Body::User(..) => (362.4, 128.0),
    }
}
pub fn count(b: &Body) -> usize { match b { Body::None => 0, Body::List(v) => v.len(), Body::User(..) => 2 } }

pub struct Fly { sh: Sh, icons: Icons, owner: HWND, t: Theme, zones: Vec<R>, down: Option<usize> }
impl Fly {
    pub fn new(h: HWND, owner: HWND, sh: Sh, t: Theme) -> Fly { Fly { sh, icons: Icons::new(h, WM_APP + 2, 1), owner, t, zones: vec![], down: None } }
    fn at(&self, x: f32, y: f32) -> Option<usize> { self.zones.iter().position(|z| z.has(x, y)) }
}
impl App for Fly {
    fn theme(&self) -> Theme { self.t }
    fn hit(&self, _: f32, _: f32, _: f32) -> Hit { Hit::Client }
    fn paint(&mut self, g: &mut Gfx, _: &Ctx) {
        self.icons.take();
        let sh = self.sh.clone();
        let s = sh.borrow();
        let t = self.t;
        self.zones.clear();
        g.fill(r(0.0, 0.0, g.w, g.h), if t.dark { 0x08FFFFFF } else { 0x60FFFFFF });
        match &s.body {
            Body::None => {}
            Body::List(v) => for (i, it) in v.iter().enumerate() {
                let a = r(0.0, PAD + i as f32 * 32.0, g.w, 32.0);
                self.zones.push(a);
                if s.hot == Some(i) { g.round(a.inset(4.0, 2.0), 4.0, if self.down == Some(i) { t.press } else { t.hover }); }
                let gl = if it.check { 0xE73E } else { it.glyph };
                if gl != 0 { g.glyph(gl, r(11.2, a.y, 24.0, 32.0), if it.check { 12.0 } else { 16.0 }, t.text); }
                g.text(&it.text, r(43.2, a.y, g.w - 45.0, 32.0), ui(14.0), Al::L, t.text);
            },
            Body::User(name, pic) => {
                for (i, c) in [0xFFF25022u32, 0xFF7FBA00, 0xFF00A4EF, 0xFFFFB900].into_iter().enumerate() { g.fill(r(16.8 + (i % 2) as f32 * 9.6, 16.4 + (i / 2) as f32 * 9.6, 8.8, 8.8), c); }
                g.text("Microsoft", r(40.8, 14.0, 120.0, 24.0), ui(15.0).w(600), Al::L, t.text2);
                let out = r(284.0, 11.0, 68.0, 30.0);
                let man = r(84.0, 95.0, 180.0, 18.0);
                if s.hot == Some(0) { g.round(out, 4.0, t.hover); }
                g.text("Выйти", r(out.x, out.y, 55.2, 30.0), ui(14.0), Al::R, t.text);
                g.circle(45.0, 83.0, 29.6, t.ctl_hover);
                if let Some(p) = pic { self.icons.draw(g, &format!("face:{p}"), 45.0, 83.0, 59.2); }
                g.text(name, r(86.4, 57.0, 260.0, 22.0), ui(16.0).w(600), Al::L, t.text);
                g.text("Локальная учетная запись", r(86.4, 78.0, 260.0, 18.0), ui(12.0), Al::L, t.text2);
                g.text("Управление учетной записью", r(86.4, 95.0, 260.0, 18.0), ui(12.0), Al::L, if s.hot == Some(1) { t.text2 } else { crate::link(&t) });
                self.zones = vec![out, man];
            }
        }
    }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        match e {
            Ev::Move(x, y) => { let n = self.at(x, y); let mut s = self.sh.borrow_mut(); if s.hot != n { s.hot = n; cx.redraw(); } }
            Ev::Leave => { self.sh.borrow_mut().hot = None; cx.redraw(); }
            Ev::Down(x, y, _) => { self.down = self.at(x, y); cx.redraw(); }
            Ev::Up(x, y) => {
                let n = self.at(x, y);
                if let (Some(d), true) = (self.down.take(), n.is_some()) { if Some(d) == n {
                    popup_hide(cx.hwnd);
                    unsafe { let _ = PostMessageW(Some(self.owner), WM_APP + PICK, WPARAM(d), LPARAM(0)); }
                } }
            }
            Ev::User(2, ..) => cx.redraw(),
            Ev::Theme => self.t = crate::theme(),
            _ => {}
        }
    }
}
