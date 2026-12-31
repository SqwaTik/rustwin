//! Окно «Ножниц»: новый снимок, рисование поверх, обрезка, распознавание текста, сохранение.
use crate::shot;
use crate::{copy, folder, free, home, stamp};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::anim::{self, Clock, Spring};
use wingfx::crop::{drag, Rc4, COLORS};
use wingfx::edit::{clip_set, ctrl, shift};
use wingfx::img::{self, Img};
use wingfx::ink::Stroke;
use wingfx::menu::{mi, sep};
use wingfx::ui::Ui;
use wingfx::win::{self, App, Ctx, Ev, Hit, Modal, Opts};
use wingfx::*;

const TOP: f32 = 48.0;
const HEAD: f32 = 96.0;
const DELAY: [(&str, u32); 4] = [("Без задержки", 0), ("3 секунды", 3), ("5 секунд", 5), ("10 секунд", 10)];
#[derive(Clone, Copy, PartialEq, Debug)] enum Act { New, Mode, Delay, More, Tool(u8), Crop, Yes, No, Ocr, Undo, Redo, Copy, Save, Share, Color(u8), Width, Kind(u8), Block, Line(usize), CopyAll }
#[derive(Clone, PartialEq)] struct Snap { img: Arc<Img>, ink: Vec<Stroke> }
#[derive(Clone, Copy, PartialEq)] enum Drag { Ink, Shape(f32, f32), Erase, Width, Crop(u8, Rc4, f32, f32), Pan(f32, f32, f32, f32) }
#[derive(Clone, Copy, PartialEq)] enum Menu { None, Mode, Delay, More }

struct Ed {
    t: Theme, ui: Ui<Act>, hwnd: HWND, now: Option<Snap>, path: Option<PathBuf>, undo: Vec<Snap>, redo: Vec<Snap>, saved: Option<Snap>, before: Option<Snap>, bmp: Option<(u32, Arc<Img>, ID2D1Bitmap)>,
    tool: u8, color: [usize; 3], width: [f32; 3], kind: u8, pal: bool, pal_k: Spring, crop: Option<Rc4>, crop_k: Spring, drag: Option<Drag>, z: Spring, ox: f32, oy: f32, area: R, w: f32,
    mode: usize, delay: usize, wait: Option<Instant>, slot: shot::Slot, menu: Menu, next: Option<Modal>, toast: Option<(String, Instant)>, lines: Option<Result<Vec<sysui::Line>, String>>, ocr: Arc<Mutex<Option<Result<Vec<sysui::Line>, String>>>>, reading: bool, clk: Clock, pending: Option<(Rc<RefCell<Option<Result<PathBuf, String>>>>, Snap)>, slot2: Rc<RefCell<Option<PathBuf>>>, wr: R,
}
/// Фигура из двух точек одной ломаной: прямоугольник, овал, стрелка, линия.
fn figure(k: u8, a: (f32, f32), b: (f32, f32), w: f32, even: bool) -> Vec<(f32, f32)> {
    let mut b = b;
    if even { if k < 2 { let s = (b.0 - a.0).abs().max((b.1 - a.1).abs()); b = (a.0 + s.copysign(b.0 - a.0), a.1 + s.copysign(b.1 - a.1)); } else { let l = (b.0 - a.0).hypot(b.1 - a.1); let q = std::f32::consts::FRAC_PI_4; let g = ((b.1 - a.1).atan2(b.0 - a.0) / q).round() * q; b = (a.0 + l * g.cos(), a.1 + l * g.sin()); } }
    match k {
        0 => vec![a, (b.0, a.1), b, (a.0, b.1), a],
        1 => { let (c, d, x, y) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, (b.0 - a.0) / 2.0, (b.1 - a.1) / 2.0); (0..=72).map(|i| { let (s, k) = (i as f32 / 72.0 * std::f32::consts::TAU).sin_cos(); (c + k * x, d + s * y) }).collect() }
        2 => { let l = (b.0 - a.0).hypot(b.1 - a.1); let g = (b.1 - a.1).atan2(b.0 - a.0); let h = (w * 4.5).max(14.0).min(l * 0.6); let p = |d: f32| (b.0 - h * (g + d).cos(), b.1 - h * (g + d).sin()); vec![a, b, p(0.5), b, p(-0.5)] }
        _ => vec![a, b],
    }
}
/// Обрезает картинку вместе с рисунком.
fn cut(s: &Snap, c: Rc4) -> Snap {
    let (w, h) = (s.img.w as f32, s.img.h as f32); let (x, y) = ((c.0 * w).round(), (c.1 * h).round()); let (x1, y1) = ((c.2 * w).round().min(w), (c.3 * h).round().min(h));
    let i = (*s.img).clone(); let i = i.crop(x as u32, y as u32, ((x1 - x) as u32).max(1), ((y1 - y) as u32).max(1));
    Snap { img: Arc::new(i), ink: s.ink.iter().cloned().map(|mut k| { for p in &mut k.p { p.0 -= x; p.1 -= y; } k }).collect() }
}
impl Snap { fn flat(&self) -> Img { let mut i = (*self.img).clone(); for s in &self.ink { s.draw(&mut i); } i } }
impl Ed {
    fn new(h: HWND, path: Option<PathBuf>) -> Ed {
        let s = |x| Spring::new(x, 320.0, 1.0);
        let mut e = Ed { t: Theme::new(system_dark()), ui: Ui::default(), hwnd: h, now: None, path: None, undo: vec![], redo: vec![], saved: None, before: None, bmp: None, tool: 0, color: [2, 4, 2], width: [4.0, 22.0, 5.0], kind: 0, pal: false, pal_k: s(0.0), crop: None, crop_k: s(0.0), drag: None, z: s(1.0), ox: 0.0, oy: 0.0, area: r(0.0, 0.0, 1.0, 1.0), w: 0.0, mode: 0, delay: 0, wait: None, slot: Rc::new(RefCell::new(None)), menu: Menu::None, next: None, toast: None, lines: None, ocr: Default::default(), reading: false, clk: Clock::default(), pending: None, slot2: Default::default(), wr: r(0.0, 0.0, 1.0, 1.0) };
        if let Some(p) = path { e.load(p); }
        e
    }
    fn load(&mut self, p: PathBuf) { match img::load(&p, None) { Ok(i) => self.set(i, Some(p)), Err(e) => self.say(format!("Не удалось открыть: {}", e.message())) } }
    fn set(&mut self, i: Img, p: Option<PathBuf>) { let s = Snap { img: Arc::new(i), ink: vec![] }; self.now = Some(s.clone()); self.saved = Some(s); self.path = p; self.undo.clear(); self.redo.clear(); self.crop = None; self.lines = None; self.reset_view(); }
    fn reset_view(&mut self) { self.z.jump(1.0); self.ox = 0.0; self.oy = 0.0; }
    fn say(&mut self, s: String) { self.toast = Some((s, Instant::now())); }
    fn push(&mut self, was: Snap) { if self.now.as_ref() != Some(&was) { self.undo.push(was); if self.undo.len() > 60 { self.undo.remove(0); } self.redo.clear(); } }
    fn step(&mut self, back: bool) { let (a, b) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) }; if let (Some(x), Some(n)) = (a.pop(), self.now.take()) { b.push(n); if x.img.w != b.last().unwrap().img.w || x.img.h != b.last().unwrap().img.h { self.z.jump(1.0); self.ox = 0.0; self.oy = 0.0; } self.now = Some(x); self.lines = None; } }
    /// Где на экране картинка: целиком в окне, но не крупнее настоящего размера, если её не приближали.
    fn place(&self) -> R {
        let Some(n) = &self.now else { return r(0.0, 0.0, 1.0, 1.0) };
        let s = win::scale(self.hwnd); let (w, h) = (n.img.w as f32 / s, n.img.h as f32 / s); let a = self.area; let k = (a.w / w).min(a.h / h).min(1.0) * self.z.x; let (w, h) = (w * k, h * k);
        r(a.x + (a.w - w) / 2.0 + self.ox, a.y + (a.h - h) / 2.0 + self.oy, w, h)
    }
    fn hold(&mut self) { let q = self.place(); let (mx, my) = (((q.w - self.area.w) / 2.0).max(0.0), ((q.h - self.area.h) / 2.0).max(0.0)); self.ox = self.ox.clamp(-mx, mx); self.oy = self.oy.clamp(-my, my); }
    fn at(&self, x: f32, y: f32) -> (f32, f32) { let q = self.place(); let n = self.now.as_ref().map_or(1.0, |n| n.img.w as f32); let k = n / q.w; ((x - q.x) * k, (y - q.y) * k) }
    fn t3(&self) -> usize { match self.tool { 0 => 0, 1 => 1, _ => 2 } }
    fn begin(&mut self, h: HWND) {
        unsafe { let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(h, windows::Win32::Graphics::Dwm::DWMWA_TRANSITIONS_FORCEDISABLED, &windows::core::BOOL(1) as *const _ as _, 4); }
        let d = DELAY[self.delay].1; self.pal = false;
        if d > 0 { self.wait = Some(Instant::now() + std::time::Duration::from_secs(d as u64)); self.next = Some(Box::new(|h| { unsafe { let _ = ShowWindow(h, SW_HIDE); } 0 })); } else { self.go(); }
    }
    fn go(&mut self) {
        let (slot, m) = (self.slot.clone(), self.mode); self.wait = None;
        self.next = Some(Box::new(move |h| unsafe {
            let _ = ShowWindow(h, SW_HIDE); for _ in 0..2 { let _ = windows::Win32::Graphics::Dwm::DwmFlush(); }
            if shot::MODES[m].0 == shot::Mode::Full { let i = shot::full(); *slot.borrow_mut() = Some(i); let _ = PostMessageW(Some(h), WM_APP + 1, WPARAM(0), LPARAM(0)); }
            else { shot::set_mode(m); shot::begin("RustWinSnipOver", h, 1, slot); }
            0
        }));
    }
    fn act(&mut self, a: Act, cx: &Ctx) {
        let pal = self.pal; if !matches!(a, Act::Color(_) | Act::Width | Act::Kind(_) | Act::Block) { self.pal = false; }
        match a {
            Act::New => self.begin(cx.hwnd),
            Act::Mode => { self.menu = Menu::Mode; let v = shot::MODES.iter().enumerate().map(|(i, m)| mi(i as u32 + 1, m.2).radio(i == self.mode)).collect(); self.next = Some(fmenu::popup(v, 118.0, 42.0, false)); }
            Act::Delay => { self.menu = Menu::Delay; let v = DELAY.iter().enumerate().map(|(i, m)| mi(i as u32 + 1, m.0).radio(i == self.delay)).collect(); self.next = Some(fmenu::popup(v, 166.0, 42.0, false)); }
            Act::More => {
                self.menu = Menu::More; let on = self.now.is_some();
                self.next = Some(fmenu::popup(vec![mi(1, "Открыть файл\tCtrl+O"), mi(2, "Сохранить как\tCtrl+S").on(on), mi(3, "Копировать\tCtrl+C").on(on), sep(), mi(4, "Открыть папку со снимками"), mi(5, "Изменить в Paint").on(on)], self.w - 146.0, 42.0, true));
            }
            Act::Tool(i) => { self.pal = i != 2 && !(pal && self.tool == i) && (self.tool == i); self.tool = i; self.crop = None; self.lines = None; }
            Act::Crop => { self.crop = if self.crop.is_some() { None } else { Some((0.0, 0.0, 1.0, 1.0)) }; self.lines = None; self.z.to = 1.0; self.ox = 0.0; self.oy = 0.0; }
            Act::Yes => if let (Some(c), Some(n)) = (self.crop.take(), self.now.clone()) { if c != (0.0, 0.0, 1.0, 1.0) { self.now = Some(cut(&n, c)); self.push(n); self.reset_view(); } },
            Act::No => self.crop = None,
            Act::Ocr => if self.lines.take().is_none() && !self.reading { if let Some(n) = &self.now {
                self.reading = true; self.crop = None; let (i, o, h) = (n.img.clone(), self.ocr.clone(), cx.hwnd.0 as isize);
                std::thread::spawn(move || unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); *o.lock().unwrap() = Some(sysui::ocr(&i).map_err(|e| e.message())); let _ = PostMessageW(Some(HWND(h as _)), WM_APP + 2, WPARAM(0), LPARAM(0)); });
            } },
            Act::Undo => self.step(true), Act::Redo => self.step(false),
            Act::Copy => if let Some(n) = &self.now { let ok = copy(&n.flat(), cx.hwnd); self.say(if ok { "Скопировано в буфер обмена" } else { "Буфер обмена занят другой программой" }.into()); },
            Act::Save => self.save(),
            Act::Share => if let Some(n) = &self.now {
                let p = if self.saved.as_ref() == Some(n) && self.path.is_some() { self.path.clone().unwrap() } else { let p = std::env::temp_dir().join(format!("{}.png", stamp())); let _ = n.flat().save(&p, img::Fmt::Png); p };
                self.next = Some(Box::new(move |h| { let _ = sysui::share(h, &p); 0 }));
            },
            Act::Color(i) => { let t = self.t3(); self.color[t] = i as usize; }
            Act::Kind(i) => self.kind = i,
            Act::Line(i) => if let Some(Ok(l)) = &self.lines { if let Some(s) = l.get(i) { if home().is_none() { clip_set(&s.text); } self.say("Строка скопирована".into()); } },
            Act::CopyAll => if let Some(Ok(l)) = &self.lines { let s = l.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\r\n"); if home().is_none() { clip_set(&s); } self.say("Текст скопирован".into()); },
            Act::Width | Act::Block => {}
        }
        cx.redraw();
    }
    fn save(&mut self) {
        let Some(n) = &self.now else { return }; let i = n.flat(); let s = n.clone();
        let near = self.path.clone().unwrap_or_else(|| { let d = folder(); let _ = std::fs::create_dir_all(&d); free(&d, &stamp()) });
        let ok = Rc::new(RefCell::new(None)); let o = ok.clone(); self.menu = Menu::None; self.pending = Some((ok, s));
        self.next = Some(Box::new(move |h| { let name = near.file_stem().unwrap_or_default().to_string_lossy().into_owned(); let Some(p) = sysui::ask_save(h, &near, &name) else { return 0 }; let f = sysui::fmt_of(&p).unwrap_or(img::Fmt::Png); *o.borrow_mut() = Some(i.save(&p, f).map(|_| p).map_err(|e| e.message())); 100 }));
    }
    fn picked(&mut self, v: u32, cx: &Ctx) {
        if v == 100 { if let Some((o, s)) = self.pending.take() { if let Some(x) = o.borrow_mut().take() { match x { Ok(p) => { self.path = Some(p); self.saved = Some(s); self.say("Снимок сохранён".into()); } Err(e) => self.say(format!("Не удалось сохранить: {e}")) } } } return cx.redraw(); }
        if v == 101 { let p = self.slot2.borrow_mut().take(); if let Some(p) = p { self.load(p); } return cx.redraw(); }
        let m = std::mem::replace(&mut self.menu, Menu::None); if v == 0 { return; }
        match (m, v) {
            (Menu::Mode, i) => self.mode = i as usize - 1, (Menu::Delay, i) => self.delay = i as usize - 1,
            (Menu::More, 1) => { let o = self.slot2.clone(); self.next = Some(Box::new(move |h| { *o.borrow_mut() = ask_open(h); 101 })); }
            (Menu::More, 2) => self.save(), (Menu::More, 3) => self.act(Act::Copy, cx),
            (Menu::More, 4) => { let d = folder(); let _ = std::fs::create_dir_all(&d); let _ = std::process::Command::new("explorer.exe").arg(d).spawn(); }
            (Menu::More, 5) => if let Some(n) = &self.now { let p = std::env::temp_dir().join(format!("{}.png", stamp())); if n.flat().save(&p, img::Fmt::Png).is_ok() { let _ = std::process::Command::new("mspaint.exe").arg(p).spawn().map_err(|_| self.say("Paint не установлен".into())); } },
            _ => {}
        }
        cx.redraw();
    }
    fn tools(&mut self, g: &mut Gfx, ui: &mut Ui<Act>) {
        let t = self.t; g.hline(0.0, HEAD - 1.0, g.w, t.divider);
        if self.now.is_none() { return; }
        let w = 4.0 * 44.0 + 14.0 + 2.0 * 44.0 + 14.0 + 2.0 * 44.0; let mut x = (g.w / 2.0 - w / 2.0).min(g.w - 150.0 - w).max(8.0); let y = TOP + 4.0;
        for (i, (gl, tip)) in [(0xEE56, "Ручка"), (0xE7E6, "Маркер"), (0xE75C, "Ластик"), (0xE932, "Фигуры")].into_iter().enumerate() {
            let q = r(x, y, 40.0, 40.0); let on = self.tool == i as u8 && self.crop.is_none() && self.lines.is_none();
            if on { g.round(q, 4.0, t.ctl_hover); let c = if i == 2 { t.accent } else { COLORS[self.color[[0, 1, 0, 2][i]]] }; g.round(r(q.x + 10.0, q.bottom() - 6.0, 20.0, 3.0), 1.5, c); }
            ui.btn(g, &t, r(q.x, q.y - if on { 0.0 } else { 0.0 }, 40.0, if on { 36.0 } else { 40.0 }), gl, "", Act::Tool(i as u8), false, tip); x += 44.0;
        }
        g.vline(x + 4.0, y + 8.0, 24.0, t.divider); x += 14.0;
        for (gl, a, on, tip) in [(0xE7A8, Act::Crop, self.crop.is_some(), "Обрезать"), (0xE8D2, Act::Ocr, self.lines.is_some() || self.reading, "Текст на снимке")] { let q = r(x, y, 40.0, 40.0); if on { g.round(q, 4.0, t.ctl_hover); g.round(r(q.x + 12.0, q.bottom() - 3.0, 16.0, 3.0), 1.5, t.accent); } ui.btn(g, &t, q, gl, "", a, false, tip); x += 44.0; }
        g.vline(x + 4.0, y + 8.0, 24.0, t.divider); x += 14.0;
        for (gl, a, on, tip) in [(0xE7A7, Act::Undo, !self.undo.is_empty(), "Отменить (Ctrl+Z)"), (0xE7A6, Act::Redo, !self.redo.is_empty(), "Повторить (Ctrl+Y)")] { let q = r(x, y, 40.0, 40.0); if on { ui.btn(g, &t, q, gl, "", a, false, tip); } else { g.glyph(gl, q, 16.0, t.text_dis); } x += 44.0; }
        for (i, (gl, a, tip)) in [(0xE8C8, Act::Copy, "Копировать (Ctrl+C)"), (0xE74E, Act::Save, "Сохранить как (Ctrl+S)"), (0xE72D, Act::Share, "Поделиться")].into_iter().enumerate() { ui.btn(g, &t, r(g.w - 140.0 + i as f32 * 44.0, y, 40.0, 40.0), gl, "", a, false, tip); }
    }
    fn palette(&mut self, g: &mut Gfx, ui: &mut Ui<Act>) {
        let k = self.pal_k.x; if k < 0.01 { return; }
        let t = self.t; let i = self.tool as usize; let Some(b) = ui.hits.iter().find(|h| h.1 == Act::Tool(self.tool)).map(|h| h.0) else { return };
        let h = if i == 3 { 196.0 } else { 146.0 }; let a = r((b.x + 20.0 - 126.0).max(8.0), HEAD + 2.0 - (1.0 - k) * 10.0, 252.0, h);
        g.layer(r(0.0, 0.0, g.w, g.h), 0.0, k); g.shadow(a, 8.0, 16.0, 6.0, 0.35); g.round(a, 8.0, t.flyout); g.stroke(a, 8.0, t.ctl_stroke, 1.0); if self.pal { ui.hit(a, Act::Block); }
        let mut y = a.y + 12.0;
        if i == 3 { for (j, (gl, tip)) in [(0xE739, "Прямоугольник"), (0xEA3A, "Овал"), (0xE8AD, "Стрелка"), (0xE738, "Линия")].into_iter().enumerate() { let q = r(a.x + 12.0 + j as f32 * 58.0, y, 54.0, 36.0); if self.kind == j as u8 { g.round(q, 4.0, t.ctl_hover); g.round(r(q.x + 19.0, q.bottom() - 3.0, 16.0, 3.0), 1.5, t.accent); } if j == 2 { let c = t.text; g.line(q.x + 20.0, q.y + 25.0, q.x + 34.0, q.y + 11.0, c, 1.4); g.line(q.x + 25.0, q.y + 11.0, q.x + 34.0, q.y + 11.0, c, 1.4); g.line(q.x + 34.0, q.y + 20.0, q.x + 34.0, q.y + 11.0, c, 1.4); } if j == 3 { g.line(q.x + 20.0, q.y + 25.0, q.x + 34.0, q.y + 11.0, t.text, 1.4); } ui.btn(g, &t, q, if j < 2 { gl } else { 0 }, "", Act::Kind(j as u8), false, tip); } y += 50.0; }
        let tl = self.t3();
        for (j, c) in COLORS.iter().enumerate() { let q = r(a.x + 12.0 + (j % 6) as f32 * 38.0, y + (j / 6) as f32 * 38.0, 34.0, 34.0); let (cx, cy) = (q.x + 17.0, q.y + 17.0); g.circle(cx, cy, 12.0, *c); if self.color[tl] == j { let p: Vec<_> = (0..=40).map(|i| { let (s, c) = (i as f32 / 40.0 * std::f32::consts::TAU).sin_cos(); (cx + c * 15.0, cy + s * 15.0) }).collect(); g.poly(&p, t.text, 1.6, None, false); } else if ui.over(q) { g.circle(cx, cy, 12.0, 0x30FFFFFF); } if self.pal { ui.hit(q, Act::Color(j as u8)); } }
        let q = r(a.x + 20.0, a.bottom() - 48.0, a.w - 40.0, 40.0); self.wr = q; let kk = self.width[tl] / WMAX[tl]; let cy = q.y + 20.0;
        g.round(r(q.x, cy - 2.0, q.w, 4.0), 2.0, t.ctl_strong); g.round(r(q.x, cy - 2.0, q.w * kk, 4.0), 2.0, t.accent); g.circle(q.x + q.w * kk, cy, 10.0, if t.dark { 0xFF454545 } else { 0xFFFFFFFF }); g.circle(q.x + q.w * kk, cy, if ui.over(q) { 7.0 } else { 5.5 }, t.accent); if self.pal { ui.hit(q, Act::Width); }
        g.end_layer();
    }
    fn grip(&self, x: f32, y: f32) -> Option<u8> {
        let c = self.crop?; let q = self.place(); let f = r(q.x + c.0 * q.w, q.y + c.1 * q.h, (c.2 - c.0) * q.w, (c.3 - c.1) * q.h); let d = 12.0; if !f.inset(-d, -d).has(x, y) { return None; }
        let near = |a: f32, b: f32| (a - b).abs() < d; Some(if near(x, f.x) { 1 } else if near(x, f.right()) { 4 } else { 0 } | if near(y, f.y) { 2 } else if near(y, f.bottom()) { 8 } else { 0 })
    }
    fn mv(&mut self, x: f32, y: f32) {
        let (p, q) = (self.at(x, y), self.place());
        match self.drag {
            Some(Drag::Ink) => if let Some(s) = self.now.as_mut().and_then(|n| n.ink.last_mut()) { let l = *s.p.last().unwrap(); if (l.0 - p.0).hypot(l.1 - p.1) > 1.2 { s.p.push(p); } },
            Some(Drag::Shape(ax, ay)) => { let k = self.kind; if let Some(s) = self.now.as_mut().and_then(|n| n.ink.last_mut()) { s.p = figure(k, (ax, ay), p, s.w, shift()); } }
            Some(Drag::Erase) => { let d = 5.0 * self.now.as_ref().map_or(1.0, |n| n.img.w as f32 / q.w); if let Some(n) = &mut self.now { n.ink.retain(|s| !s.near(p.0, p.1, d)); } }
            Some(Drag::Width) => { let t = self.t3(); self.width[t] = (((x - self.wr.x) / self.wr.w).clamp(0.0, 1.0) * WMAX[t]).max(1.0).round(); }
            Some(Drag::Crop(h, c, x0, y0)) => self.crop = Some(drag(c, h, (x - x0) / q.w, (y - y0) / q.h, 0.0)),
            Some(Drag::Pan(mx, my, ox, oy)) => { self.ox = ox + x - mx; self.oy = oy + y - my; self.hold(); }
            None => {}
        }
    }
    fn zoom(&mut self, k: f32, x: f32, y: f32) {
        // Точка под указателем остаётся на месте.
        let q = self.place(); let was = self.z.x; let z = (was * k).clamp(1.0, 16.0); let f = z / was; let a = self.area; let (cx, cy) = (q.x + q.w / 2.0, q.y + q.h / 2.0);
        self.z.jump(z); self.ox = x + (cx - x) * f - (a.x + a.w / 2.0); self.oy = y + (cy - y) * f - (a.y + a.h / 2.0); self.hold();
    }
}
const WMAX: [f32; 3] = [40.0, 80.0, 40.0];
fn ask_open(h: HWND) -> Option<PathBuf> {
    use windows::Win32::System::Com::*; use windows::Win32::UI::Shell::*;
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?; let v = (w("Изображения"), w("*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.tif;*.webp"));
        d.SetFileTypes(&[Common::COMDLG_FILTERSPEC { pszName: PCWSTR(v.0.as_ptr()), pszSpec: PCWSTR(v.1.as_ptr()) }]).ok()?; d.Show(Some(h)).ok()?;
        let s = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?; let p = PathBuf::from(s.to_string().ok()?); CoTaskMemFree(Some(s.0 as _)); Some(p)
    }
}
impl App for Ed {
    fn theme(&self) -> Theme { self.t }
    fn min_size(&self) -> (f32, f32) { (620.0, 360.0) }
    fn modal(&mut self) -> Option<Modal> { self.next.take() }
    fn hit(&self, x: f32, y: f32, w: f32) -> Hit { match win::caption_hit(x, y, w, TOP, true) { Hit::Caption if self.ui.at(x, y).is_some() => Hit::Client, Hit::Client if y < TOP && self.ui.at(x, y).is_none() => Hit::Caption, h => h } }
    fn cursor(&self) -> Option<PCWSTR> {
        let (x, y) = self.ui.m; if self.ui.at(x, y).is_some() || y < HEAD || self.now.is_none() { return None; }
        if self.crop.is_some() { let h = if let Some(Drag::Crop(h, ..)) = self.drag { h } else { self.grip(x, y)? }; return Some(match h { 0 => IDC_SIZEALL, 1 | 4 => IDC_SIZEWE, 2 | 8 => IDC_SIZENS, 3 | 12 => IDC_SIZENWSE, _ => IDC_SIZENESW }); }
        if self.lines.is_some() { return None; }
        self.place().has(x, y).then_some(IDC_CROSS)
    }
    fn paint(&mut self, g: &mut Gfx, cx: &Ctx) {
        let dt = if anim::enabled() { self.clk.tick() } else { 10.0 }; let t = self.t; self.w = g.w;
        self.pal_k.to = if self.pal { 1.0 } else { 0.0 }; self.crop_k.to = if self.crop.is_some() { 1.0 } else { 0.0 }; for s in [&mut self.pal_k, &mut self.crop_k, &mut self.z] { s.step(dt); }
        let mut ui = std::mem::take(&mut self.ui); ui.clear();
        g.fill(r(0.0, 0.0, g.w, HEAD), t.layer); win::caption_buttons(g, &t, cx, TOP, true);
        let q = r(8.0, 8.0, 100.0, 32.0); ui.btn(g, &t, q, 0xE710, "Создать", Act::New, true, "Новый снимок (Ctrl+N)");
        let m = r(114.0, 8.0, 44.0, 32.0); ui.btn(g, &t, m, 0, "", Act::Mode, false, "Режим вырезания"); g.glyph(shot::MODES[self.mode].1, r(m.x + 4.0, m.y, 20.0, 32.0), 16.0, t.text); g.glyph(0xE70D, r(m.x + 25.0, m.y, 14.0, 32.0), 8.0, t.text2);
        let d = r(162.0, 8.0, if self.delay > 0 { 104.0 } else { 44.0 }, 32.0); ui.btn(g, &t, d, 0, "", Act::Delay, false, "Задержка снимка"); g.glyph(0xE916, r(d.x + 4.0, d.y, 20.0, 32.0), 16.0, t.text); if self.delay > 0 { g.text(DELAY[self.delay].0, r(d.x + 28.0, d.y, 62.0, 32.0), var(12.0), Al::L, t.text); } g.glyph(0xE70D, r(d.right() - 19.0, d.y, 14.0, 32.0), 8.0, t.text2);
        ui.btn(g, &t, r(g.w - 186.0, 8.0, 36.0, 32.0), 0xE712, "", Act::More, false, "Ещё");
        self.tools(g, &mut ui);
        self.area = r(24.0, HEAD + 20.0, g.w - 48.0, g.h - HEAD - 40.0);
        if let Some(n) = self.now.clone() {
            if self.bmp.as_ref().is_none_or(|b| b.0 != g.id || !Arc::ptr_eq(&b.1, &n.img)) { self.bmp = g.bitmap(n.img.w, n.img.h, &n.img.px).map(|b| (g.id, n.img.clone(), b)); }
            let mut a = self.place(); a = r(g.snap(a.x), g.snap(a.y), a.w, a.h); let k = a.w / n.img.w as f32;
            g.clip(r(0.0, HEAD, g.w, g.h - HEAD));
            if let Some(b) = &self.bmp { g.shadow(a, 0.0, 12.0, 3.0, 0.25); g.photo(&b.2, a, None, (k * g.scale - 1.0).abs() < 0.001 || k * g.scale > 3.0); }
            g.clip(a.intersect(&r(0.0, HEAD, g.w, g.h - HEAD))); for s in &n.ink { s.show(g, |x, y| (a.x + x * k, a.y + y * k), k); } g.unclip();
            if let Some(c) = self.crop {
                let f = r(a.x + c.0 * a.w, a.y + c.1 * a.h, (c.2 - c.0) * a.w, (c.3 - c.1) * a.h); let d = alpha(if t.dark { 0xFF202020 } else { 0xFFF3F3F3 }, 0.7 * self.crop_k.x);
                g.fill(r(a.x, a.y, a.w, f.y - a.y), d); g.fill(r(a.x, f.bottom(), a.w, a.bottom() - f.bottom()), d); g.fill(r(a.x, f.y, f.x - a.x, f.h), d); g.fill(r(f.right(), f.y, a.right() - f.right(), f.h), d);
                g.stroke(f, 0.0, 0xFFFFFFFF, 1.0); if self.drag.is_some() { for i in 1..3 { let (x, y) = (f.x + f.w * i as f32 / 3.0, f.y + f.h * i as f32 / 3.0); g.vline(x, f.y, f.h, 0x90FFFFFF); g.hline(f.x, y, f.w, 0x90FFFFFF); } }
                for (x, y) in [(f.x, f.y), (f.right(), f.y), (f.x, f.bottom()), (f.right(), f.bottom())] { g.circle(x, y, 8.0, 0x60000000); g.circle(x, y, 7.0, 0xFFFFFFFF); }
                for (x, y, w, h) in [(f.x + f.w / 2.0, f.y, 22.0, 4.0), (f.x + f.w / 2.0, f.bottom(), 22.0, 4.0), (f.x, f.y + f.h / 2.0, 4.0, 22.0), (f.right(), f.y + f.h / 2.0, 4.0, 22.0)] { g.round(r(x - w / 2.0, y - h / 2.0, w, h), 2.0, 0xFFFFFFFF); }
            }
            if let Some(Ok(l)) = &self.lines { g.fill(a, 0x60000000); for (i, l) in l.iter().enumerate() { let q = r(a.x + l.x * a.w - 2.0, a.y + l.y * a.h - 2.0, l.w * a.w + 4.0, l.h * a.h + 4.0); g.round(q, 3.0, alpha(t.accent, if ui.over(q) { 0.45 } else { 0.25 })); ui.hit(q, Act::Line(i)); } }
            g.unclip();
            if self.crop.is_some() { let b = r(g.w / 2.0 - 113.0, g.h - 58.0, 226.0, 46.0); g.shadow(b, 8.0, 14.0, 5.0, 0.35); g.round(b, 8.0, t.flyout); g.stroke(b, 8.0, t.ctl_stroke, 1.0); ui.hit(b, Act::Block); ui.accent(g, &t, r(b.x + 7.0, b.y + 7.0, 103.0, 32.0), "Применить", Act::Yes); ui.btn(g, &t, r(b.x + 116.0, b.y + 7.0, 103.0, 32.0), 0, "Отмена", Act::No, true, ""); }
            if self.reading || self.lines.is_some() {
                let s = match &self.lines { None => "Ищу текст…".into(), Some(Err(e)) => format!("Не удалось: {e}"), Some(Ok(l)) if l.is_empty() => "Текст не найден".into(), Some(Ok(_)) => String::new() };
                let b = r(g.w / 2.0 - 130.0, g.h - 58.0, 260.0, 46.0); g.shadow(b, 8.0, 14.0, 5.0, 0.35); g.round(b, 8.0, t.flyout); g.stroke(b, 8.0, t.ctl_stroke, 1.0); ui.hit(b, Act::Block);
                if s.is_empty() { ui.accent(g, &t, b.inset(7.0, 7.0), "Скопировать весь текст", Act::CopyAll); } else { g.text(&s, b.inset(10.0, 0.0), var(14.0), Al::C, t.text); }
            }
        } else {
            let y = g.h / 2.0 - 40.0 + HEAD / 2.0; g.glyph(0xF406, r(g.w / 2.0 - 24.0, y - 46.0, 48.0, 48.0), 36.0, t.text3);
            g.text("Нажмите Windows + Shift + S, чтобы сделать снимок,", r(0.0, y + 14.0, g.w, 22.0), var(14.0), Al::C, t.text2); g.text("или кнопку «Создать»", r(0.0, y + 36.0, g.w, 22.0), var(14.0), Al::C, t.text2);
        }
        self.palette(g, &mut ui);
        if let Some((s, at)) = &self.toast { let e = at.elapsed().as_secs_f32(); if e < 2.6 { let k = (e / 0.16).min(1.0).min((2.6 - e) / 0.25); let w = g.tw(s, var(14.0)).min(g.w - 80.0) + 40.0; let a = r(g.w / 2.0 - w / 2.0, g.h - 74.0 + (1.0 - k) * 12.0, w, 40.0); g.layer(r(0.0, 0.0, g.w, g.h), 0.0, k); g.shadow(a, 8.0, 12.0, 4.0, 0.35); g.round(a, 8.0, t.flyout); g.stroke(a, 8.0, t.ctl_stroke, 1.0); g.text(s, a.inset(20.0, 0.0), var(14.0), Al::C, t.text); g.end_layer(); if k < 1.0 { cx.redraw(); } } else { self.toast = None; } }
        ui.tips(g, &t); self.ui = ui;
        if [&self.pal_k, &self.crop_k, &self.z].iter().any(|s| s.moving()) { cx.redraw(); }
    }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        match e {
            Ev::User(1, ..) => {
                let i = self.slot.borrow_mut().take(); let got = i.is_some();
                if let Some(i) = i { copy(&i, cx.hwnd); let d = folder(); let _ = std::fs::create_dir_all(&d); let p = free(&d, &stamp()); let ok = i.save(&p, img::Fmt::Png).is_ok(); self.set(i, ok.then_some(p)); }
                self.next = Some(Box::new(move |h| { unsafe { let _ = ShowWindow(h, SW_SHOW); if got || IsWindowVisible(h).as_bool() { let _ = SetForegroundWindow(h); } } 0 }));
            }
            Ev::User(3, ..) => self.save(),
            Ev::User(2, ..) => { self.reading = false; self.lines = self.ocr.lock().unwrap().take(); cx.redraw(); }
            Ev::Move(x, y) => { if self.ui.m == (x, y) { return; } self.ui.m = (x, y); if self.drag.is_some() { self.mv(x, y); } cx.redraw(); }
            Ev::Leave => { self.ui.m = (-1.0, -1.0); cx.redraw(); }
            Ev::Down(x, y, _) => {
                self.ui.m = (x, y); let a = self.ui.at(x, y); self.ui.down = a; cx.capture(true); self.before = self.now.clone();
                if a == Some(Act::Width) { self.drag = Some(Drag::Width); self.mv(x, y); }
                else if a.is_none() && y > HEAD && self.now.is_some() {
                    if self.pal { self.pal = false; }
                    if let Some(c) = self.crop { self.drag = self.grip(x, y).map(|h| Drag::Crop(h, c, x, y)); }
                    else if self.lines.is_some() || !self.place().has(x, y) { if self.z.x > 1.0 { self.drag = Some(Drag::Pan(x, y, self.ox, self.oy)); } }
                    else if self.tool == 2 { self.drag = Some(Drag::Erase); self.mv(x, y); }
                    else {
                        let (p, t) = (self.at(x, y), self.t3()); let s = Stroke { p: vec![p], w: self.width[t], c: COLORS[self.color[t]], hi: t == 1 };
                        if let Some(n) = &mut self.now { n.ink.push(s); } self.drag = Some(if self.tool == 3 { Drag::Shape(p.0, p.1) } else { Drag::Ink });
                    }
                }
                cx.redraw();
            }
            Ev::Up(x, y) => {
                cx.capture(false); let d = self.ui.down.take();
                if let Some(k) = self.drag.take() { if matches!(k, Drag::Shape(..)) { if let Some(n) = &mut self.now { if n.ink.last().is_some_and(|s| s.p.len() < 2) { n.ink.pop(); } } } if let Some(b) = self.before.take() { self.push(b); } return cx.redraw(); }
                if let Some(d) = d { if self.ui.at(x, y) == Some(d) { self.act(d, cx); } }
                cx.redraw();
            }
            Ev::Wheel(d) => if self.now.is_some() && self.crop.is_none() { if ctrl() { let (x, y) = self.ui.m; self.zoom(1.2f32.powf(d), x, y); } else if shift() { self.ox += d * 80.0; self.hold(); } else { self.oy += d * 80.0; self.hold(); } cx.redraw(); },
            Ev::Key(k) => {
                let c = ctrl(); match (c, char::from_u32(k).unwrap_or(' ')) {
                    (true, 'N') => self.act(Act::New, cx), (true, 'S') => self.save(), (true, 'C') => self.act(Act::Copy, cx), (true, 'Z') => self.step(!shift()), (true, 'Y') => self.step(false), (true, 'O') => { self.menu = Menu::More; self.picked(1, cx); } (true, '0') => self.reset_view(),
                    _ => match k { 13 if self.crop.is_some() => self.act(Act::Yes, cx), 27 => { if self.pal { self.pal = false; } else if self.crop.is_some() { self.crop = None; } else if self.lines.is_some() { self.lines = None; } } _ => {} }
                }
                cx.redraw();
            }
            Ev::Files(v) => if let Some(p) = v.first() { self.load(p.into()); cx.redraw(); },
            Ev::Timer(_) => { if self.wait.is_some_and(|w| Instant::now() >= w) { self.go(); } cx_tick(self, cx); }
            Ev::Size(_) => self.hold(),
            Ev::Theme => { self.t = Theme::new(system_dark()); cx.redraw(); }
            Ev::Modal(v) => self.picked(v, cx),
            _ => {}
        }
    }
    fn close(&mut self, cx: &Ctx) -> bool {
        if self.now == self.saved { return true; }
        let r = unsafe { MessageBoxW(Some(cx.hwnd), PCWSTR(w("Сохранить изменения в снимке?").as_ptr()), PCWSTR(w("Ножницы").as_ptr()), MB_YESNOCANCEL | MB_ICONQUESTION) };
        if r == IDNO { return true; }
        // Сохранение откроется после выхода из обработчика закрытия.
        if r == IDYES { unsafe { let _ = PostMessageW(Some(cx.hwnd), WM_APP + 3, WPARAM(0), LPARAM(0)); } } false
    }
}
fn cx_tick(e: &Ed, cx: &Ctx) { if e.toast.is_some() || e.ui.m.0 > 0.0 && e.ui.m.1 < HEAD { cx.redraw(); } }
pub fn open(p: Option<PathBuf>) {
    let class = if home().is_some() { "RustWinSnipEdTest" } else { "RustWinSnipEd" };
    win::run(Opts { class, title: "Ножницы", size: (920.0, 640.0), pos: None, icon: 1, resizable: true, caption_h: TOP, kind: win::Frame::Normal }, |h| { unsafe { SetTimer(Some(h), 1, 100, None); windows::Win32::UI::Shell::DragAcceptFiles(h, true); } Box::new(Ed::new(h, p)) });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn shapes() {
        assert_eq!(figure(0, (1.0, 1.0), (5.0, 3.0), 2.0, true)[2], (5.0, 5.0)); let l = figure(3, (0.0, 0.0), (10.0, 1.0), 2.0, true); assert!(l[1].1.abs() < 0.01); assert_eq!(figure(2, (0.0, 0.0), (50.0, 0.0), 3.0, false)[1], (50.0, 0.0)); assert_eq!(figure(1, (0.0, 0.0), (8.0, 4.0), 2.0, false)[0], (8.0, 2.0));
    }
    #[test] fn crop_moves_ink() {
        let s = Snap { img: Arc::new(Img { w: 10, h: 10, px: vec![9; 400] }), ink: vec![Stroke { p: vec![(5.0, 5.0)], w: 2.0, c: 0xFFFF0000, hi: false }] };
        let c = cut(&s, (0.2, 0.3, 0.9, 1.0)); assert_eq!((c.img.w, c.img.h, c.ink[0].p[0]), (7, 7, (3.0, 2.0))); assert_ne!(c.flat().px, c.img.px);
    }
}
