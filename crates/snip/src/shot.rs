//! Выбор участка экрана: замерший снимок всего рабочего стола, затемнение и панель сверху.
use std::cell::RefCell;
use std::rc::Rc;
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::anim::{self, Clock, Spring};
use wingfx::img::{self, Img};
use wingfx::ui::Ui;
use wingfx::win::{self, App, Ctx, Ev, Frame, Hit, Opts};
use wingfx::*;

#[derive(Clone, Copy, PartialEq, Debug)] pub enum Mode { Rect, Win, Full, Free }
pub const MODES: [(Mode, u32, &str); 4] = [(Mode::Rect, 0xF407, "Прямоугольник"), (Mode::Win, 0xF7ED, "Окно"), (Mode::Full, 0xE9A6, "Весь экран"), (Mode::Free, 0xF408, "Произвольная форма")];
#[derive(Clone, Copy, PartialEq)] enum Act { Mode(usize), Close, Bar }
pub type Slot = Rc<RefCell<Option<Img>>>;

/// Видимые окна сверху вниз с настоящими границами, без невидимой рамки для мыши.
fn windows_list() -> Vec<RECT> {
    extern "system" fn each(h: HWND, p: LPARAM) -> BOOL {
        unsafe {
            let v = &mut *(p.0 as *mut Vec<RECT>);
            let mut cloak = 0u32; let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloak as *mut _ as _, 4);
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || cloak != 0 || GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0 { return true.into(); }
            let mut q = RECT::default();
            if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut q as *mut _ as _, 16).is_err() { let _ = GetWindowRect(h, &mut q); }
            if q.right - q.left > 8 && q.bottom - q.top > 8 { v.push(q); }
        }
        true.into()
    }
    let mut v: Vec<RECT> = vec![]; unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize)); } v
}
fn monitors() -> Vec<RECT> {
    extern "system" fn each(_: HMONITOR, _: HDC, q: *mut RECT, p: LPARAM) -> BOOL { unsafe { (*(p.0 as *mut Vec<RECT>)).push(*q); } true.into() }
    let mut v: Vec<RECT> = vec![]; unsafe { let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize)); } v
}
/// Вырезает фигуру: снаружи прозрачно, края мягкие. Точки — в пикселях снимка.
pub fn lasso(i: &Img, p: &[(f32, f32)]) -> Option<Img> {
    if p.len() < 3 { return None; }
    let b = |f: fn(f32, f32) -> f32, k: fn(&(f32, f32)) -> f32, s| p.iter().map(k).fold(s, f);
    let (x0, y0) = (b(f32::min, |p| p.0, f32::MAX).max(0.0) as u32, b(f32::min, |p| p.1, f32::MAX).max(0.0) as u32);
    let (x1, y1) = ((b(f32::max, |p| p.0, 0.0).ceil() as u32).min(i.w), (b(f32::max, |p| p.1, 0.0).ceil() as u32).min(i.h));
    if x1 < x0 + 2 || y1 < y0 + 2 { return None; }
    let mut o = i.crop(x0, y0, x1 - x0, y1 - y0);
    let n = o.w as usize; let mut cov = vec![0f32; n]; let mut xs = vec![];
    for (y, row) in o.px.chunks_exact_mut(n * 4).enumerate() {
        cov.fill(0.0);
        for s in 0..4 {
            let sy = y0 as f32 + y as f32 + (s as f32 + 0.5) / 4.0; xs.clear();
            for k in 0..p.len() { let (a, b) = (p[k], p[(k + 1) % p.len()]); if (a.1 <= sy) != (b.1 <= sy) { xs.push((a.0 + (sy - a.1) / (b.1 - a.1) * (b.0 - a.0) - x0 as f32, if b.1 > a.1 { 1 } else { -1 })); } }
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Петля поверх петли остаётся закрашенной.
            let mut wind = 0;
            for k in 0..xs.len().saturating_sub(1) {
                wind += xs[k].1; if wind == 0 { continue; }
                let (a, b) = (xs[k].0.clamp(0.0, n as f32), xs[k + 1].0.clamp(0.0, n as f32));
                for x in a as usize..(b.ceil() as usize).min(n) { cov[x] += (b.min(x as f32 + 1.0) - a.max(x as f32)).max(0.0) / 4.0; }
            }
        }
        for (q, c) in row.chunks_exact_mut(4).zip(&cov) { let c = c.min(1.0); for v in q { *v = (*v as f32 * c).round() as u8; } }
    }
    Some(o)
}
/// Прямоугольник по двум точкам, обрезанный по снимку: x, y, ширина, высота.
pub fn area(a: (f32, f32), b: (f32, f32), w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let (x0, x1) = (a.0.min(b.0).max(0.0).floor() as u32, (a.0.max(b.0).ceil() as u32).min(w)); let (y0, y1) = (a.1.min(b.1).max(0.0).floor() as u32, (a.1.max(b.1).ceil() as u32).min(h));
    (x1 > x0 + 1 && y1 > y0 + 1).then(|| (x0, y0, x1 - x0, y1 - y0))
}
struct Shot { t: Theme, img: Img, org: (i32, i32), s: f32, wins: Vec<RECT>, mons: Vec<RECT>, mon: RECT, mode: usize, from: Option<(f32, f32)>, path: Vec<(f32, f32)>, bmp: Option<(u32, ID2D1Bitmap)>, dim: Spring, bar: Spring, clk: Clock, ui: Ui<Act>, out: Slot, to: HWND, msg: u32, done: bool }
impl Shot {
    fn px(&self, p: (f32, f32)) -> (f32, f32) { (p.0 * self.s, p.1 * self.s) }
    fn dip(&self, q: &RECT) -> R { r((q.left - self.org.0) as f32 / self.s, (q.top - self.org.1) as f32 / self.s, (q.right - q.left) as f32 / self.s, (q.bottom - q.top) as f32 / self.s) }
    fn under(&self) -> Option<R> { let m = self.ui.m; let v = if MODES[self.mode].0 == Mode::Win { &self.wins } else { &self.mons }; v.iter().map(|q| self.dip(q)).find(|q| q.has(m.0, m.1)) }
    fn finish(&mut self, i: Option<Img>, cx: &Ctx) {
        if self.done { return; }
        self.done = true; *self.out.borrow_mut() = i;
        unsafe { let _ = ShowWindow(cx.hwnd, SW_HIDE); let _ = PostMessageW(Some(self.to), WM_APP + self.msg, WPARAM(0), LPARAM(0)); let _ = PostMessageW(Some(cx.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
    }
    fn take(&mut self, a: (f32, f32), b: (f32, f32), cx: &Ctx) -> bool {
        let Some((x, y, w, h)) = area(self.px(a), self.px(b), self.img.w, self.img.h) else { return false };
        let i = self.img.crop(x, y, w, h); self.img = Img::default(); self.finish(Some(i), cx); true
    }
}
impl App for Shot {
    fn theme(&self) -> Theme { self.t }
    fn hit(&self, _: f32, _: f32, _: f32) -> Hit { Hit::Client }
    fn cursor(&self) -> Option<PCWSTR> { (self.from.is_some() || self.ui.at(self.ui.m.0, self.ui.m.1).is_none()).then_some(IDC_CROSS) }
    fn paint(&mut self, g: &mut Gfx, cx: &Ctx) {
        if self.done { return; }
        let dt = if anim::enabled() { self.clk.tick() } else { 10.0 }; self.dim.step(dt); self.bar.step(dt);
        self.s = g.scale;
        if self.bmp.as_ref().is_none_or(|b| b.0 != g.id) { self.bmp = g.bitmap(self.img.w, self.img.h, &self.img.px).map(|b| (g.id, b)); }
        let all = r(0.0, 0.0, g.w, g.h);
        if let Some(b) = &self.bmp { g.photo(&b.1, all, None, true); }
        let dark = alpha(0xFF000000, 0.5 * self.dim.x);
        let (m, mode) = (self.ui.m, MODES[self.mode].0);
        let hole = match (mode, self.from) {
            (Mode::Rect, Some(a)) => { let (x, y) = (a.0.min(m.0), a.1.min(m.1)); Some(r(x, y, (a.0 - m.0).abs(), (a.1 - m.1).abs())) }
            (Mode::Win, _) if self.ui.at(m.0, m.1).is_none() => self.under(), _ => None,
        }.map(|h| h.intersect(&all));
        if let Some(h) = hole {
            g.fill(r(0.0, 0.0, g.w, h.y), dark); g.fill(r(0.0, h.bottom(), g.w, g.h - h.bottom()), dark); g.fill(r(0.0, h.y, h.x, h.h), dark); g.fill(r(h.right(), h.y, g.w - h.right(), h.h), dark);
            g.stroke(h, 0.0, 0xFFFFFFFF, 1.0);
        } else { g.fill(all, dark); }
        if self.path.len() > 1 { g.poly(&self.path, 0xFFFFFFFF, 1.6, None, false); }
        self.ui.clear();
        if self.from.is_none() {
            let t = self.t; let q = self.dip(&self.mon); let w = 4.0 * 44.0 + 66.0;
            let b = r(q.x + q.w / 2.0 - w / 2.0, q.y + 12.0 - (1.0 - self.bar.x) * 70.0, w, 48.0);
            g.shadow(b, 8.0, 16.0, 6.0, 0.4); g.round(b, 8.0, if t.dark { 0xFF2C2C2C } else { 0xFFF9F9F9 }); g.stroke(b, 8.0, t.ctl_stroke, 1.0);
            let mut ui = std::mem::take(&mut self.ui); ui.hit(b, Act::Bar);
            for (i, (_, gl, tip)) in MODES.iter().enumerate() {
                let a = r(b.x + 6.0 + i as f32 * 44.0, b.y + 4.0, 40.0, 40.0);
                if i == self.mode { g.round(a, 4.0, t.ctl_hover); g.round(r(a.x + 12.0, a.bottom() - 3.0, 16.0, 3.0), 1.5, t.accent); }
                ui.btn(g, &t, a, *gl, "", Act::Mode(i), false, tip);
            }
            g.vline(b.right() - 53.0, b.y + 10.0, 28.0, t.divider);
            ui.btn(g, &t, r(b.right() - 46.0, b.y + 4.0, 40.0, 40.0), 0xE711, "", Act::Close, false, "Закрыть (Esc)");
            if ui.tips(g, &t) { cx.redraw(); }
            self.ui = ui;
        }
        if self.dim.moving() || self.bar.moving() { cx.redraw(); }
    }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        if self.done { return; }
        match e {
            Ev::Move(x, y) => { self.ui.m = (x, y); if self.from.is_some() && MODES[self.mode].0 == Mode::Free { let l = self.path.last().copied().unwrap_or((-9.0, -9.0)); if (l.0 - x).hypot(l.1 - y) > 1.5 { self.path.push((x, y)); } } cx.redraw(); }
            Ev::Down(x, y, _) => {
                self.ui.m = (x, y);
                match self.ui.at(x, y) { Some(a) => self.ui.down = Some(a), None => { self.from = Some((x, y)); self.path = if MODES[self.mode].0 == Mode::Free { vec![(x, y)] } else { vec![] }; } }
                cx.capture(true); cx.redraw();
            }
            Ev::Up(x, y) => {
                cx.capture(false); self.ui.m = (x, y);
                if let Some(d) = self.ui.down.take() {
                    if self.ui.at(x, y) == Some(d) { match d {
                        Act::Close => self.finish(None, cx),
                        // «Весь экран» снимает сразу, без второго щелчка.
                        Act::Mode(i) => { self.mode = i; MODE.with(|m| m.set(i)); if MODES[i].0 == Mode::Full { let q = self.dip(&self.mon); MODE.with(|m| m.set(0)); self.take((q.x, q.y), (q.right(), q.bottom()), cx); } }
                        Act::Bar => {}
                    } }
                } else if let Some(a) = self.from.take() { match MODES[self.mode].0 {
                    Mode::Rect => { self.take(a, (x, y), cx); }
                    Mode::Free => { let p: Vec<_> = std::mem::take(&mut self.path).into_iter().map(|p| self.px(p)).collect(); if let Some(i) = lasso(&self.img, &p) { self.finish(Some(i), cx); } }
                    _ => if let Some(q) = self.under() { self.take((q.x, q.y), (q.right(), q.bottom()), cx); }
                } }
                cx.redraw();
            }
            Ev::RUp(..) | Ev::Key(27) => if self.from.take().is_some() { self.path.clear(); cx.capture(false); cx.redraw(); } else { self.finish(None, cx); },
            Ev::Focus(false) => self.finish(None, cx),
            _ => {}
        }
    }
}
thread_local!(static MODE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
pub fn set_mode(m: usize) { MODE.with(|x| x.set(m)); }
/// Снимок монитора, на котором стоит указатель, без выбора участка.
pub fn full() -> Img { let m = here(&monitors()); img::screen(m.left, m.top, m.right - m.left, m.bottom - m.top) }
fn here(m: &[RECT]) -> RECT { let mut p = POINT::default(); unsafe { let _ = GetCursorPos(&mut p); } m.iter().find(|q| p.x >= q.left && p.x < q.right && p.y >= q.top && p.y < q.bottom).or(m.first()).copied().unwrap_or_default() }
/// Открывает выбор участка. Результат ложится в `Slot`, а окну `to` приходит `Ev::User(msg)`.
pub fn begin(class: &str, to: HWND, msg: u32, out: Slot) -> HWND {
    unsafe {
        let (x, y, w, h) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        let (img, wins, mons) = (img::screen(x, y, w, h), windows_list(), monitors());
        let mut p = POINT::default(); let _ = GetCursorPos(&mut p);
        let (h, _) = win::create(Opts { class, title: "Наложение ножниц", size: (100.0, 100.0), pos: Some((x, y, w, h, false)), icon: 1, resizable: false, caption_h: 0.0, kind: Frame::Cover }, |h| {
            let s = win::scale(h); let mut ui = Ui::default(); ui.m = ((p.x - x) as f32 / s, (p.y - y) as f32 / s);
            let mut dim = Spring::new(0.0, 420.0, 1.0); dim.to = 1.0; let mut bar = Spring::new(0.0, 260.0, 0.85); bar.to = 1.0;
            Box::new(Shot { t: Theme::new(system_dark()), img, org: (x, y), s, wins, mon: here(&mons), mons, mode: MODE.with(|m| m.get()), from: None, path: vec![], bmp: None, dim, bar, clk: Clock::default(), ui, out, to, msg, done: false })
        });
        win::popup_show(h, x, y, w, self::vh(), 0, None);
        let _ = SetForegroundWindow(h);
        h
    }
}
fn vh() -> i32 { unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) } }
#[cfg(test)]
mod tests {
    use super::*;
    fn pic() -> Img { Img { w: 20, h: 10, px: vec![255; 800] } }
    #[test] fn rectangles() {
        assert_eq!(area((10.2, 8.0), (3.9, -5.0), 20, 10), Some((3, 0, 8, 8))); assert_eq!(area((5.0, 5.0), (5.0, 5.0), 20, 10), None); assert_eq!(area((5.0, 5.0), (99.0, 99.0), 20, 10), Some((5, 5, 15, 5)));
    }
    #[test] fn freeform_is_transparent_outside() {
        let i = lasso(&pic(), &[(2.0, 1.0), (12.0, 1.0), (12.0, 9.0)]).unwrap(); assert_eq!((i.w, i.h), (10, 8));
        let a = |x: u32, y: u32| i.px[((y * i.w + x) * 4 + 3) as usize]; assert_eq!((a(9, 0), a(0, 7), a(9, 6)), (255, 0, 255)); assert!(lasso(&pic(), &[(1.0, 1.0), (2.0, 2.0)]).is_none());
    }
    #[test] fn sees_monitors() { assert!(!monitors().is_empty()); assert!(here(&monitors()).right > 0); }
}
