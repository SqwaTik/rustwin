//! Всплывающие окна над панелью: подсказка, миниатюры окон, скрытые значки.
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use windows::core::BOOL;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::icons::{Px, Raster};
use wingfx::ui::Ui;
use wingfx::win::{self, App, Ctx, Ev, Frame, Hit, Opts};
use wingfx::*;
use crate::tray::{Click, Ico};

/// Картинки, которые приходят готовыми; ключ — сама картинка.
#[derive(Default)]
pub struct Rasters(HashMap<usize, Raster>);
impl Rasters {
    pub fn draw(&mut self, g: &Gfx, p: &Arc<Px>, x: f32, y: f32, sz: f32) { self.0.entry(Arc::as_ptr(p) as usize).or_insert_with(|| Raster::new(p.clone())).draw(g, x, y, sz); }
    /// Забывает то, чего больше нет ни у одного окна.
    pub fn tidy(&mut self) { self.0.retain(|_, r| Arc::strong_count(&r.px) > 1); }
}

pub struct Card { pub h: isize, pub title: String, pub icon: Option<Arc<Px>>, pub active: bool, /// Размер окна; `None` — свёрнуто, картинки нет.
    pub src: Option<(f32, f32)> }
#[derive(Default)]
pub enum View { #[default] None, Tip(String), Thumbs(Vec<Card>, Vec<(R, R)>), Tray(Vec<Ico>) }
pub type Shared = Rc<RefCell<View>>;

/// Действия, о которых всплывающее окно сообщает панели.
pub const PICK: usize = 1;
pub const CLOSE: usize = 2;
pub const MENU: usize = 3;
/// Щелчки по значкам: 16 + вид щелчка.
pub const ICON: usize = 16;

const PAD: f32 = 4.0;
const IN: f32 = 8.0;
const HEAD: f32 = 36.0;
/// Карточка и место картинки для каждого окна; если ряд не помещается — столбик заголовков.
pub fn layout(src: &[(f32, f32)], room: f32) -> (f32, f32, Vec<(R, R)>) {
    let fit = |s: &(f32, f32)| { let k = (232.0 / s.0.max(1.0)).min(130.0 / s.1.max(1.0)); ((s.0 * k).max(24.0), (s.1 * k).max(24.0)) };
    let (mut x, mut v) = (PAD, vec![]);
    for s in src {
        let (tw, th) = fit(s);
        let cw = tw.max(144.0) + IN * 2.0;
        v.push((r(x, PAD, cw, HEAD + 130.0 + IN), r(x + (cw - tw) / 2.0, PAD + HEAD + (130.0 - th) / 2.0, tw, th)));
        x += cw;
    }
    if x + PAD <= room { return (x + PAD, HEAD + 130.0 + IN + PAD * 2.0, v); }
    let v: Vec<_> = (0..src.len()).map(|i| (r(PAD, PAD + i as f32 * HEAD, 280.0, HEAD), R::default())).collect();
    (288.0, PAD * 2.0 + v.len() as f32 * HEAD, v)
}
pub const CELL: f32 = 40.0;
/// Сетка скрытых значков: столбцы и размер окна.
pub fn grid(n: usize) -> (usize, f32, f32) { let c = n.clamp(1, 5); (c, c as f32 * CELL + 8.0, n.div_ceil(c).max(1) as f32 * CELL + 8.0) }
pub fn cell(i: usize, n: usize) -> R { let c = grid(n).0; r(4.0 + (i % c) as f32 * CELL, 4.0 + (i / c) as f32 * CELL, CELL, CELL) }
pub fn source(h: isize, on: HWND) -> Option<(f32, f32)> {
    unsafe {
        let t = DwmRegisterThumbnail(on, HWND(h as _)).ok()?;
        let s = DwmQueryThumbnailSourceSize(t).ok();
        let _ = DwmUnregisterThumbnail(t);
        s.filter(|s| s.cx > 0 && s.cy > 0).map(|s| (s.cx as f32, s.cy as f32))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Act { Card(usize), Close(usize), Icon(usize) }
struct Fly { v: Shared, bar: HWND, t: Theme, ui: Ui<Act>, px: Rasters, live: Vec<(isize, isize, R)>, over: Option<usize> }
impl Fly {
    fn say(&self, a: usize, l: isize) { unsafe { let _ = PostMessageW(Some(self.bar), WM_APP + crate::FLY, WPARAM(a), LPARAM(l)); } }
    fn drop_live(&mut self) { for (t, ..) in self.live.drain(..) { unsafe { let _ = DwmUnregisterThumbnail(t); } } }
    /// Живые картинки окон рисует сама Windows поверх нашего окна.
    fn sync(&mut self, me: HWND, want: Vec<(isize, R)>, k: f32) {
        if self.live.len() == want.len() && self.live.iter().zip(&want).all(|(a, b)| a.1 == b.0 && a.2 == b.1) { return; }
        self.drop_live();
        for (h, a) in want {
            unsafe {
                let Ok(t) = DwmRegisterThumbnail(me, HWND(h as _)) else { continue };
                let p = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY, opacity: 255, fVisible: BOOL(1), rcDestination: RECT { left: (a.x * k).round() as i32, top: (a.y * k).round() as i32, right: (a.right() * k).round() as i32, bottom: (a.bottom() * k).round() as i32 }, ..Default::default() };
                let _ = DwmUpdateThumbnailProperties(t, &p);
                self.live.push((t, h, a));
            }
        }
    }
}
impl App for Fly {
    fn theme(&self) -> Theme { self.t }
    fn hit(&self, _: f32, _: f32, _: f32) -> Hit { Hit::Client }
    fn paint(&mut self, g: &mut Gfx, cx: &Ctx) {
        let t = self.t;
        self.ui.clear();
        g.fill(r(0.0, 0.0, g.w, g.h), if t.dark { 0x08FFFFFF } else { 0x60FFFFFF });
        let v = self.v.clone();
        let v = v.borrow();
        let mut want = vec![];
        match &*v {
            View::None => {}
            View::Tip(s) => for (i, l) in s.lines().enumerate() { g.text(l, r(9.0, 6.0 + i as f32 * 16.0, g.w - 10.0, 18.0), var(12.0), Al::L, t.text); },
            View::Thumbs(c, at) => for (i, (c, (a, th))) in c.iter().zip(at).enumerate() {
                let hot = self.ui.over(*a);
                if hot || c.active { g.round(a.inset(1.0, 1.0), 4.0, if hot { t.hover } else { t.press }); }
                let y = a.y + if th.w > 0.0 { 2.0 } else { 0.0 };
                if let Some(p) = &c.icon { self.px.draw(g, p, a.x + 20.0, y + 18.0, 16.0); }
                g.text(&c.title, r(a.x + 36.0, y, a.w - 44.0 - if hot { 28.0 } else { 0.0 }, 36.0), var(12.0), Al::L, t.text);
                self.ui.hit(*a, Act::Card(i));
                if hot { let q = r(a.right() - 34.0, y + 3.0, 30.0, 30.0); let on = self.ui.over(q); if on { g.round(q, 4.0, 0xFFC42B1C); } g.glyph(0xE8BB, q, 10.0, if on { 0xFFFFFFFF } else { t.text }); self.ui.hit(q, Act::Close(i)); }
                if th.w > 0.0 { if c.src.is_some() { want.push((c.h, *th)); } else { g.round(*th, 4.0, t.card); if let Some(p) = &c.icon { self.px.draw(g, p, th.x + th.w / 2.0, th.y + th.h / 2.0, 32.0); } } }
            },
            View::Tray(v) => for (i, k) in v.iter().enumerate() {
                let a = cell(i, v.len());
                if self.ui.hot(a, Act::Icon(i)) { g.round(a.inset(2.0, 2.0), 4.0, if self.ui.down.is_some() { t.press } else { t.hover }); }
                if let Some(p) = &k.px { self.px.draw(g, p, a.x + CELL / 2.0, a.y + CELL / 2.0, 16.0); }
                self.ui.hit(a, Act::Icon(i));
            },
        }
        drop(v);
        self.sync(cx.hwnd, want, g.scale);
        self.px.tidy();
    }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        let wid = |i: usize| if let View::Thumbs(c, _) = &*self.v.borrow() { c.get(i).map(|c| c.h) } else { None };
        let icon = |s: &Self, i: usize, k: Click| s.say(ICON + k as usize, i as isize);
        match e {
            Ev::Move(x, y) => {
                self.ui.m = (x, y);
                let now = if let Some(Act::Icon(i)) = self.ui.at(x, y) { Some(i) } else { None };
                if now != self.over { if let Some(i) = self.over { icon(self, i, Click::Leave); } if let Some(i) = now { icon(self, i, Click::Enter); } self.over = now; }
                if let Some(i) = now { icon(self, i, Click::Over); }
                cx.redraw();
            }
            Ev::Leave => { self.ui.m = (-1.0, -1.0); if let Some(i) = self.over.take() { icon(self, i, Click::Leave); } cx.redraw(); }
            Ev::Down(x, y, d) => { self.ui.down = self.ui.at(x, y); if let Some(Act::Icon(i)) = self.ui.down { icon(self, i, if d { Click::Dbl } else { Click::Down }); } cx.redraw(); }
            Ev::Up(x, y) => {
                let (d, n) = (self.ui.down.take(), self.ui.at(x, y));
                if d == n { match n { Some(Act::Card(i)) => if let Some(h) = wid(i) { self.say(PICK, h); }, Some(Act::Close(i)) => if let Some(h) = wid(i) { self.say(CLOSE, h); }, Some(Act::Icon(i)) => icon(self, i, Click::Up), None => {} } }
                cx.redraw();
            }
            Ev::Middle(x, y) => match self.ui.at(x, y) { Some(Act::Card(i) | Act::Close(i)) => if let Some(h) = wid(i) { self.say(CLOSE, h); }, Some(Act::Icon(i)) => icon(self, i, Click::Mid), None => {} },
            Ev::RDown(x, y) => if let Some(Act::Icon(i)) = self.ui.at(x, y) { icon(self, i, Click::RDown); },
            Ev::RUp(x, y) => match self.ui.at(x, y) { Some(Act::Icon(i)) => icon(self, i, Click::RUp), Some(Act::Card(i)) => if let Some(h) = wid(i) { self.say(MENU, h); }, _ => {} },
            // Панель спрятала окно: живые картинки больше не нужны.
            Ev::User(0, ..) => { self.drop_live(); self.ui.m = (-1.0, -1.0); self.ui.down = None; self.over = None; self.px = Rasters::default(); }
            Ev::User(1, d, _) => self.t = Theme::new(d != 0),
            _ => {}
        }
    }
}
/// Одно всплывающее окно и то, что в нём показано.
pub struct Pop { pub h: HWND, pub v: Shared, pub open: bool }
impl Pop {
    pub fn new(bar: HWND, t: Theme, small: bool) -> Pop {
        let v = Shared::default();
        let h = win::create(Opts { class: "RustWinBarFly", title: "", size: (100.0, 40.0), pos: None, icon: 1, resizable: false, caption_h: 0.0, kind: Frame::Flyout }, |_| Box::new(Fly { v: v.clone(), bar, t, ui: Ui::default(), px: Rasters::default(), live: vec![], over: None })).0;
        if small { unsafe { let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUNDSMALL as *const _ as _, 4); } }
        Pop { h, v, open: false }
    }
    /// `cx` — середина в пикселях экрана, `bottom` — нижний край; окно не вылезает за [`left`, `right`].
    pub fn show(&mut self, v: View, size: (f32, f32), cx: i32, bottom: i32, span: (i32, i32), k: f32, slide: bool) {
        *self.v.borrow_mut() = v;
        let (w, h) = ((size.0 * k).round() as i32, (size.1 * k).round() as i32);
        let m = (4.0 * k) as i32;
        let x = (cx - w / 2).min(span.1 - w - m).max(span.0 + m);
        win::popup_show(self.h, x, bottom - h, w, h, if slide && !self.open { (14.0 * k) as i32 } else { 0 }, None);
        self.open = true;
    }
    pub fn hide(&mut self) { if !self.open { return; } self.open = false; *self.v.borrow_mut() = View::None; win::popup_hide(self.h); unsafe { SendMessageW(self.h, WM_APP, None, None); } }
    pub fn theme(&self, dark: bool) { unsafe { SendMessageW(self.h, WM_APP + 1, Some(WPARAM(dark as usize)), None); SendMessageW(self.h, WM_SETTINGCHANGE, None, None); } }
    pub fn rect(&self) -> RECT { let mut a = RECT::default(); unsafe { let _ = GetWindowRect(self.h, &mut a); } a }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn cards_fit_or_turn_into_a_list() {
        let (w, h, v) = layout(&[(1920.0, 1080.0), (400.0, 800.0)], 1500.0);
        assert_eq!(h, 182.0);
        assert!(v[0].1.w <= 232.0 && v[0].1.h <= 130.5 && v[1].1.h <= 130.0 && v[1].0.x >= v[0].0.right() && v[1].0.right() <= w);
        let (w, h, v) = layout(&vec![(1920.0, 1080.0); 12], 1500.0);
        assert!(w == 288.0 && h == 8.0 + 12.0 * HEAD && v[11].1.w == 0.0);
    }
    #[test] fn hidden_icons_grid() { assert_eq!(grid(3).0, 3); assert_eq!(grid(7), (5, 208.0, 88.0)); assert_eq!(cell(6, 7).x, 44.0); assert_eq!(cell(6, 7).y, 44.0); }
}
