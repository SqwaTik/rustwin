#![windows_subsystem = "windows"]
//! «Фотографии»: просмотр, редактор и галерея папки.
mod ed;
mod load;
mod sys;
mod tone;
use ed::Ed;
use load::{Done, Job, Meta, Pool};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::anim::{self, Spring};
use wingfx::edit::{clip_set, ctrl, shift};
use wingfx::img::{self, Img};
use wingfx::menu::{mi, sep, sub, Mi};
use wingfx::win::{self, App, Ctx, Ev, Hit, Modal, Opts};
use wingfx::*;

const TOP: f32 = 48.0;
const BOT: f32 = 32.0;
const CAP: f32 = 48.0;
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act { None, Block, Edit, Rotate, Del, Print, Share, More, With, Strip, Show, Info, Text, Fit, Zoom, Out, In, Slider, Full, Prev, Next, Thumb(usize), Tile(usize), Open, Back, Yes, No, CopyAll, Line(usize), Reveal, Tab(u8), Reset, Save, Cancel, QLeft, QRight, FlipH, FlipV, Ratio, Ang, Adj(u8), Filter(u8), Tool(u8), Color(u8), Width, Undo, Redo }
/// Кнопки собираются при рисовании: что нарисовано, то и нажимается.
#[derive(Default)] pub struct Ui { pub hits: Vec<(R, Act)>, m: (f32, f32), down: Option<Act>, tips: Vec<(R, &'static str)> }
impl Ui {
    pub fn over(&self, a: R) -> bool { a.has(self.m.0, self.m.1) }
    fn at(&self, x: f32, y: f32) -> Act { self.hits.iter().rev().find(|h| h.0.has(x, y)).map_or(Act::None, |h| h.1) }
    pub fn btn(&mut self, g: &mut Gfx, t: &Theme, a: R, gl: u32, s: &str, act: Act, solid: bool, tip: &'static str) {
        let hot = self.over(a); let dn = hot && self.down == Some(act);
        if hot || solid { g.round(a, 4.0, if dn { t.ctl_press } else if hot { t.ctl_hover } else { t.ctl }); }
        let c = if dn { t.text2 } else { t.text };
        if s.is_empty() { if gl != 0 { g.glyph(gl, a, 16.0, c); } } else {
            let w = g.tw(s, var(14.0)); let x = a.x + (a.w - w - if gl != 0 { 26.0 } else { 0.0 }) / 2.0;
            if gl != 0 { g.glyph(gl, r(x, a.y, 16.0, a.h), 16.0, c); }
            g.text(s, r(x + if gl != 0 { 26.0 } else { 0.0 }, a.y, w + 4.0, a.h), var(14.0), Al::L, c);
        }
        self.hits.push((a, act)); if !tip.is_empty() { self.tips.push((a, tip)); }
    }
}
/// Картинка на всю плитку, лишнее по краям не видно.
pub fn cover_photo(g: &Gfx, b: &ID2D1Bitmap, a: R) {
    let s = unsafe { b.GetSize() }; let k = (a.w / s.width).max(a.h / s.height); let (w, h) = (a.w / k, a.h / k);
    g.photo(b, a, Some(r((s.width - w) / 2.0, (s.height - h) / 2.0, w, h)), false);
}
#[derive(Default)] struct Ent { raw: Option<Img>, bmp: Option<(u32, ID2D1Bitmap)>, meta: Meta, side: u32, ask: Option<u32>, id: u32, err: String, have: bool, q: i32, pend: i32, gif: Vec<(Img, u32)>, gifb: Vec<ID2D1Bitmap> }
struct Out { save: Option<(PathBuf, bool)>, open: Option<PathBuf> }
#[derive(Clone, Copy, PartialEq)] enum What { None, More, Zoom, Ratio, Save, With }

struct Photos {
    t: Theme, pool: Pool, ui: Ui, root: PathBuf, home: PathBuf, hwnd: HWND,
    list: Vec<PathBuf>, i: usize, ents: HashMap<PathBuf, Ent>, th: HashMap<PathBuf, (Instant, Option<(u32, ID2D1Bitmap)>)>, th_ask: std::collections::HashSet<PathBuf>, raw_th: Vec<(PathBuf, Img)>, shown: PathBuf, seq: u32,
    gal: bool, from_gal: bool, groups: Vec<(String, usize, usize)>, all: Vec<PathBuf>, gal_ready: bool, scr: Spring, gh: f32,
    z: Spring, ox: Spring, oy: Spring, rot: Spring, fit: bool, first: bool, view: R, size: (f32, f32), scale: f32, drag: Option<(f32, f32, f32, f32)>, slide: bool, thumb_drag: bool,
    strip: bool, strip_h: Spring, strip_x: Spring, info: bool, info_w: Spring, lines: Option<Result<Vec<sys::Line>, String>>, text: bool, ask_del: Spring,
    full: Rc<RefCell<Option<(WINDOWPLACEMENT, isize)>>>, bars: Spring, seen: Instant, show: Option<Instant>, fade: Option<(PathBuf, Spring)>,
    turned: Option<Instant>, toast: Option<(String, Instant)>, ed: Option<Ed>, ed_wait: bool,
    clk: anim::Clock, m: Option<Modal>, what: What, out: Rc<RefCell<Out>>, gif_i: (usize, Instant), tip: Option<(R, &'static str, Instant)>,
}
fn data() -> PathBuf { std::env::var_os("RUSTWIN_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("RustWin").join("photos")) }
fn sp(x: f32) -> Spring { Spring::new(x, 320.0, 1.0) }
/// Во весь размер окна, но не больше настоящего; `s` — точек экрана на единицу разметки.
fn fit_z(w: f32, h: f32, a: &R, s: f32) -> f32 { if w <= 0.0 || h <= 0.0 { return 1.0; } (a.w * s / w).min(a.h * s / h).min(1.0) }
fn slider(z: f32, lo: f32) -> f32 { let lo = lo.min(1.0); ((z / lo).ln() / (8.0 / lo).ln()).clamp(0.0, 1.0) }
fn unslide(k: f32, lo: f32) -> f32 { let lo = lo.min(1.0); lo * (8.0 / lo).powf(k.clamp(0.0, 1.0)) }
/// Свободное имя рядом: «a (2).png».
fn free(p: &Path) -> PathBuf { let (s, e) = (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default()); (2..).map(|n| p.with_file_name(format!("{s} ({n}){e}"))).find(|p| !p.exists()).unwrap() }
/// Пишем рядом и подменяем: при сбое прежний файл остаётся целым.
fn store(i: &Img, p: &Path) -> Result<PathBuf, String> {
    let f = sys::fmt_of(p).ok_or("В этот формат сохранить нельзя")?;
    let t = p.with_file_name(format!("~{}.tmp", p.file_name().unwrap_or_default().to_string_lossy()));
    i.save(&t, f).map_err(|e| e.message()).and_then(|_| std::fs::rename(&t, p).map_err(|e| e.to_string())).inspect_err(|_| { let _ = std::fs::remove_file(&t); })?;
    Ok(p.to_path_buf())
}

impl Photos {
    fn new(h: HWND, pool: Pool, start: Option<PathBuf>, folder: PathBuf, dir: bool, set: &Set) -> Photos {
        let s = std::fs::metadata(&folder).is_ok();
        let mut p = Photos { t: Theme::new(system_dark()), pool, ui: Ui::default(), root: data(), home: folder.clone(), hwnd: h, list: vec![], i: 0, ents: HashMap::new(), th: HashMap::new(), th_ask: Default::default(), raw_th: vec![], shown: PathBuf::new(), seq: 1,
            gal: start.is_none(), from_gal: false, groups: vec![], all: vec![], gal_ready: false, scr: sp(0.0), gh: 0.0,
            z: sp(1.0), ox: sp(0.0), oy: sp(0.0), rot: sp(0.0), fit: true, first: true, view: r(0.0, 0.0, 1.0, 1.0), size: (0.0, 0.0), scale: win::scale(h), drag: None, slide: false, thumb_drag: false,
            strip: set.strip, strip_h: sp(if set.strip { 1.0 } else { 0.0 }), strip_x: sp(0.0), info: false, info_w: sp(0.0), lines: None, text: false, ask_del: sp(0.0),
            full: Default::default(), bars: sp(1.0), seen: Instant::now(), show: None, fade: None, turned: None, toast: None, ed: None, ed_wait: false,
            clk: Default::default(), m: None, what: What::None, out: Rc::new(RefCell::new(Out { save: None, open: None })), gif_i: (0, Instant::now()), tip: None };
        p.pool.window(h);
        unsafe { windows::Win32::UI::Shell::DragAcceptFiles(h, true); }
        if let Some(f) = start {
            // Первую картинку уже читает фоновый поток: он запущен раньше окна.
            p.ents.insert(f.clone(), Ent { ask: Some(first_side()), id: 0, ..Default::default() });
            p.list = vec![f.clone()]; let d = f.parent().map(Path::to_path_buf).unwrap_or_default();
            p.pool.run(move || Some(Done::Dir(f, load::dir(&d))));
        } else if s && dir { p.gallery(); } else if !dir { p.gallery(); }
        p.title();
        p
    }
    fn gallery(&mut self) { self.gal = true; self.gal_ready = false; let d = self.home.clone(); self.pool.run(move || Some(Done::Gallery(load::gallery(&d)))); self.title(); }
    fn cur(&self) -> Option<&PathBuf> { if self.gal { None } else { self.list.get(self.i) } }
    fn path(&self) -> PathBuf { self.cur().cloned().unwrap_or_default() }
    fn title(&self) { let s = self.cur().map_or("Фотографии".to_string(), |p| format!("{} – Фотографии", p.file_name().unwrap_or_default().to_string_lossy())); unsafe { let _ = SetWindowTextW(self.hwnd, PCWSTR(w(&s).as_ptr())); } }
    fn say(&mut self, s: &str) { self.toast = Some((s.into(), Instant::now())); }
    /// Просит картинку такого размера, если её ещё нет.
    fn need(&mut self, p: &Path, side: u32, first: bool) {
        self.seq += 1; let seq = self.seq;
        let e = self.ents.entry(p.to_path_buf()).or_insert_with(|| Ent { id: seq, ..Default::default() });
        if !e.err.is_empty() { return; }
        let full = |s: u32, w: u32, h: u32| s == 0 || (w > 0 && load::bound(w, h, s).is_none());
        let good = |have: u32| full(have, e.meta.w, e.meta.h) || (side != 0 && have >= side);
        if (e.have && good(e.side)) || e.ask.is_some_and(good) { return; }
        e.ask = Some(side);
        self.pool.add(Job::Pic(p.to_path_buf(), side, e.id, !e.have && e.gif.is_empty()), first);
    }
    fn go(&mut self, i: usize) {
        if i >= self.list.len() || self.gal { return; }
        self.settle(); self.i = i; self.fit = true; self.first = true; self.lines = None; self.text = false; self.gif_i = (0, Instant::now()); self.rot.jump(0.0);
        self.title(); self.around();
    }
    fn around(&mut self) {
        let side = self.side(); let n = self.list.len(); if n == 0 { return; }
        let i = self.i; let v: Vec<PathBuf> = [Some(i), (i + 1 < n).then_some(i + 1), i.checked_sub(1)].into_iter().flatten().map(|k| self.list[k].clone()).collect();
        // Запас видеопамяти держим только на соседей и на то, что сейчас на экране.
        let (shown, fade) = (self.shown.clone(), self.fade.as_ref().map(|f| f.0.clone()));
        self.ents.retain(|p, e| v.contains(p) || *p == shown || Some(p) == fade.as_ref() || e.pend != 0);
        for (k, p) in v.iter().enumerate().rev() { self.need(p, side, k == 0); }
    }
    fn side(&self) -> u32 { ((self.view.w.max(self.view.h) * self.scale) as u32).max(first_side()).next_multiple_of(256) }
    /// Дописывает поворот в файл.
    fn settle(&mut self) {
        self.turned = None;
        let v: Vec<PathBuf> = self.ents.iter().filter(|e| e.1.pend != 0).map(|e| e.0.clone()).collect();
        for p in v { self.seq += 1; let e = self.ents.get_mut(&p).unwrap(); let q = std::mem::take(&mut e.pend); if q & 3 == 0 { continue; } e.id = self.seq; e.ask = Some(0);
            self.pool.run(move || { let r = img::turn_file(&p, q & 3).map_err(|e| if e.code() == E_NOTIMPL { "Этот формат нельзя сохранить повёрнутым. Откройте «Изменить» и сохраните копию".into() } else { format!("Поворот не сохранён: {}", e.message()) }); Some(Done::Turned(p, r)) }); }
    }
    fn dims(&self) -> (f32, f32) { let Some(e) = self.cur().and_then(|p| self.ents.get(p)) else { return (0.0, 0.0) }; let (w, h) = (e.meta.w as f32, e.meta.h as f32); if e.q & 1 != 0 { (h, w) } else { (w, h) } }
    fn low(&self) -> f32 { let (w, h) = self.dims(); fit_z(w, h, &self.view, self.scale) }
    fn clamp(&self, z: f32, x: f32, y: f32) -> (f32, f32) { let (w, h) = self.dims(); let k = z / self.scale; let f = |v: f32, s: f32, a: f32| { let m = ((s * k - a) / 2.0).max(0.0); v.clamp(-m, m) }; (f(x, w, self.view.w), f(y, h, self.view.h)) }
    /// Новый масштаб; точка картинки под (x, y) остаётся на месте.
    fn zoom(&mut self, z: f32, x: f32, y: f32) {
        let lo = self.low().min(1.0); let z = z.clamp(lo.min(0.05), 8.0).max(lo); let k = z / self.z.to;
        let (cx, cy) = (self.view.x + self.view.w / 2.0, self.view.y + self.view.h / 2.0);
        let o = self.clamp(z, (self.ox.to + cx - x) * k + x - cx, (self.oy.to + cy - y) * k + y - cy);
        self.z.to = z; self.ox.to = o.0; self.oy.to = o.1; self.fit = z <= lo * 1.0001;
        if z > self.side() as f32 / self.dims().0.max(self.dims().1).max(1.0) { let p = self.path(); self.need(&p, 0, true); }
    }
    fn zoom_mid(&mut self, z: f32) { let v = self.view; self.zoom(z, v.x + v.w / 2.0, v.y + v.h / 2.0); }
    fn rotate(&mut self, d: i32) { let p = self.path(); if let Some(e) = self.ents.get_mut(&p) { if !e.have || e.meta.frames > 1 { return; } e.q = (e.q + d) & 3; e.pend += d; self.rot.jump(self.rot.x - 90.0 * d as f32); self.rot.to = 0.0; self.turned = Some(Instant::now()); self.lines = None; self.text = false; self.fit = true; } }
    fn fullscreen(&mut self, on: bool) {
        if self.full.borrow().is_some() == on { return; }
        self.seen = Instant::now(); let f = self.full.clone();
        self.m = Some(Box::new(move |h| unsafe {
            let old = f.borrow_mut().take();
            if let Some((p, st)) = old { SetWindowLongPtrW(h, GWL_STYLE, st); let _ = SetWindowPlacement(h, &p); let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED); }
            else {
                let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() }; let _ = GetWindowPlacement(h, &mut p);
                let st = GetWindowLongPtrW(h, GWL_STYLE); *f.borrow_mut() = Some((p, st));
                let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }; let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m); let q = m.rcMonitor;
                SetWindowLongPtrW(h, GWL_STYLE, st & !((WS_OVERLAPPEDWINDOW | WS_MAXIMIZE).0 as isize));
                let _ = SetWindowPos(h, Some(HWND_TOP), q.left, q.top, q.right - q.left, q.bottom - q.top, SWP_FRAMECHANGED);
            }
            0
        }));
    }
    fn is_full(&self) -> bool { self.full.borrow().is_some() }
    fn stop_show(&mut self) { if self.show.take().is_some() { self.fullscreen(false); unsafe { windows::Win32::System::Power::SetThreadExecutionState(windows::Win32::System::Power::ES_CONTINUOUS); } } }
    fn menu(&mut self, what: What, v: Vec<Mi>, x: f32, y: f32, right: bool) { self.what = what; self.m = Some(fmenu::popup(v, x, y, right)); }
    fn more(&mut self, x: f32, y: f32) {
        let gif = self.ents.get(&self.path()).is_some_and(|e| e.meta.frames > 1);
        let v = vec![mi(1, "Копировать\tCtrl+C"), mi(2, "Копировать как путь\tCtrl+Shift+C"), mi(3, "Сохранить как…\tCtrl+S"), sub("Изменить размер", vec![mi(20, "75 %"), mi(21, "50 %"), mi(22, "25 %"), sep(), mi(23, "2560 по длинной стороне"), mi(24, "1920 по длинной стороне"), mi(25, "1280 по длинной стороне")]).on(!gif), sep(), mi(4, "Открыть в Проводнике"), mi(5, "Сделать фоном рабочего стола"), mi(6, "Слайд-шоу\tF5"), sep(), mi(7, "Открыть файл…\tCtrl+O"), mi(8, "Галерея"), mi(9, "Свойства")];
        self.menu(What::More, v, x, y, false);
    }
    fn dialog(&mut self, f: impl FnOnce(HWND, &mut Out) + 'static) { let o = self.out.clone(); self.what = What::None; self.m = Some(Box::new(move |h| { let mut t = Out { save: None, open: None }; f(h, &mut t); *o.borrow_mut() = t; 0 })); }
    fn save_as(&mut self) { let p = self.path(); self.settle(); self.dialog(move |h, o| o.save = sys::ask_save(h, &p, &p.file_stem().unwrap_or_default().to_string_lossy()).map(|x| (x, false))); }
    /// Полный размер читается заново, все правки впечатываются в фоне.
    fn write(&mut self, to: PathBuf) {
        let from = self.path(); let e = self.ed.as_mut().map(|x| { x.busy = true; x.e.clone() });
        self.pool.run(move || Some(Done::Saved(img::load(&from, None).map_err(|e| e.message()).and_then(|i| store(&match &e { Some(e) => tone::bake(i, e), None => i }, &to)))));
    }
    fn resize(&mut self, k: f32, side: u32) {
        let p = self.path(); self.settle();
        let to = free(&if sys::fmt_of(&p).is_some() { p.clone() } else { p.with_extension("png") });
        self.pool.run(move || Some(Done::Saved(img::load(&p, None).map_err(|e| e.message()).and_then(|i| { let k = if side > 0 { side as f32 / i.w.max(i.h) as f32 } else { k }; if k >= 1.0 && side > 0 { return Err("Картинка уже не больше этого размера".into()); } store(&tone::sized(&i, (i.w as f32 * k).round() as u32, (i.h as f32 * k).round() as u32), &to) }))));
    }
    fn act(&mut self, a: Act, cx: &Ctx) {
        let p = self.path(); let q = self.ui.hits.iter().find(|h| h.1 == a).map_or(r(0.0, 0.0, 0.0, 0.0), |h| h.0);
        if self.ed.is_some() {
            match a {
                Act::Cancel => { self.ed = None; self.first = true; }
                Act::Ratio => { let i = self.ed.as_ref().unwrap().ratio; self.menu(What::Ratio, ed::RATIOS.iter().enumerate().map(|(k, x)| mi(k as u32 + 1, x.0).check(k == i)).collect(), q.x, q.y - 340.0, false); }
                Act::Save => { let ok = sys::fmt_of(&p).is_some() && self.ents.get(&p).is_some_and(|e| e.meta.frames < 2); self.menu(What::Save, vec![mi(1, "Сохранить").on(ok), mi(2, "Сохранить как копию…\tCtrl+S"), sep(), mi(3, "Копировать в буфер обмена")], q.right(), q.bottom() + 4.0, true); }
                a => self.ed.as_mut().unwrap().act(a),
            }
            return cx.redraw();
        }
        match a {
            Act::Edit => if !self.ed_wait && self.ents.get(&p).is_some_and(|e| e.have) { self.settle(); self.ed_wait = true; self.pool.run(move || { let i = load::read(&p, 1800).ok().map(|x| x.0); Some(Done::Base(p, i)) }); },
            Act::Rotate => self.rotate(1),
            Act::Del => if !p.as_os_str().is_empty() { self.ask_del.to = 1.0; },
            Act::No => self.ask_del.to = 0.0,
            Act::Yes => {
                self.ask_del.to = 0.0; self.ents.remove(&p);
                if sys::trash(&p) { self.all.retain(|x| *x != p); self.regroup(&p); self.list.retain(|x| *x != p); if self.list.is_empty() { self.home = p.parent().unwrap_or(Path::new("")).into(); self.gallery(); } else { let i = self.i.min(self.list.len() - 1); self.go(i); } self.say("Файл перемещён в корзину"); }
                else { self.around(); self.say("Не удалось удалить файл"); }
            }
            Act::Print => { self.settle(); self.dialog(move |h, _| sys::print(h, &p)); }
            Act::Share => { self.settle(); self.m = Some(Box::new(move |h| { let _ = sys::share(h, &p); 0 })); self.what = What::None; }
            Act::More => self.more(q.x, q.bottom() + 4.0),
            Act::With => { let mut v: Vec<Mi> = sys::handlers(&p, None).iter().take(12).enumerate().map(|(i, n)| mi(i as u32 + 1, n)).collect(); if !v.is_empty() { v.push(sep()); } v.push(mi(99, "Выбрать другое приложение")); self.menu(What::With, v, q.right(), q.bottom() + 4.0, true); }
            Act::Strip => { self.strip = !self.strip; self.strip_h.to = self.strip as u8 as f32; }
            Act::Show => { if self.show.is_some() { self.stop_show(); } else { self.info = false; self.show = Some(Instant::now()); self.fullscreen(true); self.seen = Instant::now() - Duration::from_secs(9); unsafe { windows::Win32::System::Power::SetThreadExecutionState(windows::Win32::System::Power::ES_CONTINUOUS | windows::Win32::System::Power::ES_DISPLAY_REQUIRED); } } }
            Act::Info => { self.info = !self.info; self.info_w.to = self.info as u8 as f32; }
            Act::Text => { self.text = !self.text; if self.text && self.lines.is_none() { self.settle(); self.pool.run(move || sys::text(p)); } }
            Act::CopyAll => if let Some(Ok(v)) = &self.lines { clip_set(&v.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\r\n")); self.say("Текст скопирован"); },
            Act::Line(i) => if let Some(Ok(v)) = &self.lines { if let Some(l) = v.get(i) { clip_set(&l.text); self.say("Строка скопирована"); } },
            Act::Fit => { let z = if self.fit { 1.0 } else { self.low() }; self.zoom_mid(z); }
            Act::Zoom => { let v = [(1, "По размеру окна"), (0, ""), (50, "50 %"), (100, "100 %"), (150, "150 %"), (200, "200 %"), (400, "400 %"), (800, "800 %")]; self.menu(What::Zoom, v.into_iter().map(|(i, s)| if i == 0 { sep() } else { mi(i, s) }).collect(), q.x, q.y - 270.0, false); }
            Act::Out => self.zoom_mid(self.z.to / 1.25), Act::In => self.zoom_mid(self.z.to * 1.25),
            Act::Full => { let f = self.is_full(); if self.show.is_some() { self.stop_show(); } else { self.fullscreen(!f); } }
            Act::Prev => if self.i > 0 { self.go(self.i - 1); }, Act::Next => self.go(self.i + 1),
            Act::Thumb(i) => self.go(i),
            Act::Tile(i) => { self.list = self.all.clone(); self.gal = false; self.from_gal = true; self.go(i); self.strip_x.jump(i as f32); }
            Act::Open => self.dialog(|h, o| o.open = sys::ask_open(h)),
            Act::Back => { self.settle(); self.gal = true; self.title(); }
            Act::Reveal => sys::reveal(&p),
            _ => {}
        }
        cx.redraw();
    }
    fn regroup(&mut self, gone: &Path) { let _ = gone; if self.from_gal { let d = self.home.clone(); self.pool.run(move || Some(Done::Gallery(load::gallery(&d)))); } }
    fn open(&mut self, p: PathBuf) {
        self.settle(); self.ed = None;
        if p.is_dir() { self.home = p; self.gallery(); return; }
        self.gal = false; self.from_gal = false; self.list = vec![p.clone()]; self.i = 0; self.ents.remove(&p); self.go(0);
        let d = p.parent().map(Path::to_path_buf).unwrap_or_default(); self.pool.run(move || Some(Done::Dir(p, load::dir(&d))));
    }
    fn picked(&mut self, v: u32, cx: &Ctx) {
        let p = self.path();
        let o = std::mem::replace(&mut *self.out.borrow_mut(), Out { save: None, open: None });
        if let Some((f, _)) = o.save { self.write(f); } if let Some(f) = o.open { self.open(f); }
        match (std::mem::replace(&mut self.what, What::None), v) {
            (_, 0) => {}
            (What::Zoom, 1) => { let z = self.low(); self.zoom_mid(z); }
            (What::Zoom, v) => self.zoom_mid(v as f32 / 100.0),
            (What::Ratio, v) => if let Some(e) = &mut self.ed { e.set_ratio(v as usize - 1); },
            (What::With, 99) => { self.settle(); self.m = Some(Box::new(move |h| { sys::open_with(h, &p); 0 })); }
            (What::With, v) => { self.settle(); self.m = Some(Box::new(move |_| { sys::handlers(&p, Some(v as usize - 1)); 0 })); }
            (What::Save, 1) => self.write(p),
            (What::Save, 2) => self.save_as(),
            (What::Save, 3) => if let Some(e) = &mut self.ed { e.busy = true; let (e, h) = (e.e.clone(), self.hwnd.0 as isize); self.pool.run(move || { let r = img::load(&p, None).map_err(|e| e.message()).and_then(|i| if tone::bake(i, &e).to_clipboard(Some(HWND(h as _))) { Ok(PathBuf::new()) } else { Err("Буфер обмена занят".into()) }); Some(Done::Saved(r)) }); },
            (What::More, v) => match v {
                1 => { self.settle(); sys::copy_file(self.hwnd, &p); self.say("Скопировано"); }
                2 => { clip_set(&format!("\"{}\"", p.display())); self.say("Путь скопирован"); }
                3 => self.save_as(), 4 => sys::reveal(&p), 5 => { self.settle(); let s = if sys::wallpaper(&p) { "Фон рабочего стола изменён" } else { "Не удалось сменить фон" }; self.say(s); }
                6 => self.act(Act::Show, cx), 7 => self.act(Act::Open, cx),
                8 => if self.from_gal { self.act(Act::Back, cx); } else { self.settle(); self.home = p.parent().unwrap_or(Path::new("")).into(); self.gallery(); },
                9 => sys::props(self.hwnd, &p), 20..=22 => self.resize([0.75, 0.5, 0.25][v as usize - 20], 0), 23..=25 => self.resize(0.0, [2560, 1920, 1280][v as usize - 23]), _ => {}
            },
            _ => {}
        }
        cx.redraw();
    }
    fn done(&mut self, d: Done) {
        match d {
            Done::Pic(p, side, id, res) => {
                let Some(e) = self.ents.get_mut(&p) else { return };
                if e.id != id { return; }
                if e.ask == Some(side) { e.ask = None; }
                match res {
                    Ok((i, m)) => {
                        if e.have && e.side == 0 && side != 0 && e.q == e.pend & 3 { return; }
                        // Файл прочитан уже повёрнутым: на экране остаются только несохранённые четверти.
                        let q = e.pend & 3; e.q = q; e.meta = m; e.raw = Some(i); e.bmp = None; e.have = true; e.side = side; e.err.clear();
                    }
                    Err(s) => { e.err = s; e.have = false; }
                }
                if self.cur() == Some(&p) && self.ents[&p].err.is_empty() && self.z.to * self.dims().0.max(self.dims().1) > self.side() as f32 { self.need(&p, 0, true); }
            }
            Done::Gif(p, v) => if let Some(e) = self.ents.get_mut(&p) { e.gif = v; e.gifb.clear(); self.gif_i = (0, Instant::now()); },
            Done::Thumb(p, i) => { self.th_ask.remove(&p); if let Some(i) = i { self.raw_th.push((p, i)); } else { self.th.insert(p, (Instant::now(), None)); } }
            Done::Dir(f, v) => if !self.gal && !self.from_gal { if let Some(i) = v.iter().position(|x| *x == f) { if self.cur() == Some(&f) { self.list = v; self.i = i; self.strip_x.jump(i as f32); self.around(); } } },
            Done::Gallery(v) => { self.all.clear(); self.groups.clear(); for (n, g) in v { self.groups.push((n, self.all.len(), g.len())); self.all.extend(g); } self.gal_ready = true; }
            Done::Turned(p, res) => {
                let bad = res.is_err(); if let Err(s) = res { self.say(&s); }
                self.th.remove(&p);
                if let Some(e) = self.ents.get_mut(&p) { e.ask = None; if bad { e.q = 0; } let had = e.side; e.have = false; let s = if had == 0 { 0 } else { self.side() }; self.need(&p, s, true); if let Some(e) = self.ents.get_mut(&p) { e.have = true; } }
            }
            Done::Saved(Ok(p)) => {
                if self.ed.take().is_some() { self.first = true; }
                if p.as_os_str().is_empty() { self.say("Скопировано"); return; }
                self.th.remove(&p); let cur = self.path(); let same = cur == p;
                if same { self.ents.remove(&p); self.fit = true; self.around(); }
                self.say(&format!("Сохранено: {}", p.file_name().unwrap_or_default().to_string_lossy()));
                if !self.from_gal { let d = cur.parent().map(Path::to_path_buf).unwrap_or_default(); self.pool.run(move || Some(Done::Dir(cur, load::dir(&d)))); }
            }
            Done::Saved(Err(s)) => { if let Some(e) = &mut self.ed { e.busy = false; } self.say(&format!("Не сохранено: {s}")); }
            Done::Base(p, i) => { self.ed_wait = false; if self.cur() == Some(&p) { if let Some(i) = i { self.info = false; self.info_w.jump(0.0); self.text = false; self.ed = Some(Ed::new(p, i)); } } }
            Done::Text(p, v) => if self.cur() == Some(&p) { self.lines = Some(v); },
        }
    }
    fn bmp(&mut self, g: &Gfx, p: &Path) -> Option<ID2D1Bitmap> {
        let e = self.ents.get_mut(p)?;
        if e.bmp.as_ref().is_some_and(|b| b.0 == g.id) { return e.bmp.as_ref().map(|b| b.1.clone()); }
        if let Some(i) = e.raw.take() { e.bmp = g.bitmap(i.w, i.h, &i.px).map(|b| (g.id, b)); return e.bmp.as_ref().map(|b| b.1.clone()); }
        // Видеокарта сменилась: читаем заново.
        if e.bmp.take().is_some() { e.have = false; e.gifb.clear(); let s = e.side; self.need(p, s, true); }
        None
    }
    fn thumb(&mut self, g: &Gfx, p: &Path) -> Option<ID2D1Bitmap> {
        for (p, i) in std::mem::take(&mut self.raw_th) { let b = g.bitmap(i.w, i.h, &i.px).map(|b| (g.id, b)); self.th.insert(p, (Instant::now(), b)); }
        if self.th.len() > 900 { let mut v: Vec<Instant> = self.th.values().map(|x| x.0).collect(); v.sort(); let cut = v[300]; self.th.retain(|_, x| x.0 > cut); }
        match self.th.get_mut(p) { Some((t, Some((id, b)))) if *id == g.id => { *t = Instant::now(); return Some(b.clone()); } Some((_, None)) => return None, _ => {} }
        if self.th_ask.insert(p.to_path_buf()) { for l in self.pool.add(Job::Thumb(p.to_path_buf()), false) { self.th_ask.remove(&l); } }
        None
    }
    fn draw_pic(&mut self, g: &Gfx, p: &Path, op: f32, live: bool) -> bool {
        let Some(e) = self.ents.get(p) else { return false }; let (iw, ih, q, sm) = (e.meta.w as f32, e.meta.h as f32, e.q, e.meta.frames);
        let _ = sm;
        let Some(mut b) = self.bmp(g, p) else { return false };
        if live { if let Some(e) = self.ents.get_mut(p) { if !e.gif.is_empty() { if e.gifb.len() != e.gif.len() { e.gifb = e.gif.iter().filter_map(|f| g.bitmap(f.0.w, f.0.h, &f.0.px)).collect(); } let n = e.gif.len(); let k = self.gif_i.0 % n; if self.gif_i.1.elapsed().as_millis() as u32 >= e.gif[k].1 { self.gif_i = ((k + 1) % n, Instant::now()); } if let Some(x) = e.gifb.get(self.gif_i.0 % n) { b = x.clone(); } } } }
        let (w, h) = if q & 1 != 0 { (ih, iw) } else { (iw, ih) };
        let (z, ox, oy, rot) = if live { (self.z.x, self.ox.x, self.oy.x, self.rot.x) } else { (fit_z(w, h, &self.view, self.scale), 0.0, 0.0, 0.0) };
        let k = z / g.scale; let v = self.view; let (mut cx, mut cy) = (v.x + v.w / 2.0 + ox, v.y + v.h / 2.0 + oy);
        let deg = rot + 90.0 * q as f32;
        // Без поворота кладём ровно по точкам экрана, иначе картинка 1:1 размылась бы.
        if !self.z.moving() && deg == 0.0 { cx = g.snap(cx - iw * k / 2.0) + iw * k / 2.0; cy = g.snap(cy - ih * k / 2.0) + ih * k / 2.0; }
        let a = r(cx - iw * k / 2.0, cy - ih * k / 2.0, iw * k, ih * k);
        if op < 1.0 { g.layer(r(0.0, 0.0, g.w, g.h), 0.0, op); }
        if deg != 0.0 { g.rotate(deg, cx, cy); }
        g.photo(&b, a, None, z >= 3.0 && !self.z.moving());
        if deg != 0.0 { g.unrotate(); } if op < 1.0 { g.end_layer(); }
        true
    }
    fn viewer(&mut self, g: &mut Gfx, cx: &Ctx, dt: f32) {
        let t = self.t; let full = self.is_full(); let p = self.path();
        self.strip_h.step(dt); self.info_w.step(dt); self.bars.step(dt);
        let sh = if full { 0.0 } else { self.strip_h.x * 84.0 }; let iw = self.info_w.x * 320.0;
        self.view = if full { r(0.0, 0.0, g.w - iw, g.h) } else { r(0.0, TOP, g.w - iw, g.h - TOP - BOT - sh) };
        self.scale = g.scale;
        let have = self.ents.get(&p).is_some_and(|e| e.have);
        let d = self.dims(); if d != self.size { self.size = d; }
        if have {
            if self.fit { let z = self.low(); if self.first || (!self.slide && !self.z.moving() && !self.rot.moving() && self.z.to != z && !self.strip_h.moving() && !self.info_w.moving() && self.z.to == self.z.x && self.resized()) { self.z.jump(z); self.ox.jump(0.0); self.oy.jump(0.0); } else { self.z.to = z; self.ox.to = 0.0; self.oy.to = 0.0; } }
            else { let o = self.clamp(self.z.to, self.ox.to, self.oy.to); if self.drag.is_some() { self.ox.jump(o.0); self.oy.jump(o.1); } else { self.ox.to = o.0; self.oy.to = o.1; } }
            self.first = false;
        }
        self.z.step(dt); self.ox.step(dt); self.oy.step(dt); self.rot.step(dt);
        g.fill(r(0.0, 0.0, g.w, g.h), if full { 0xFF000000 } else { t.solid });
        g.clip(self.view);
        if let Some((f, mut s)) = self.fade.take() { s.step(dt); if s.moving() { self.draw_pic(g, &f, 1.0, false); if have { self.draw_pic(g, &p, s.x.clamp(0.0, 1.0), true); self.shown = p.clone(); } self.fade = Some((f, s)); } }
        if self.fade.is_none() {
            if have && self.draw_pic(g, &p, 1.0, true) { self.shown = p.clone(); }
            else if let Some(s) = self.ents.get(&p).map(|e| e.err.clone()).filter(|s| !s.is_empty()) { let v = self.view; g.glyph(0xE783, r(v.x, v.y + v.h / 2.0 - 60.0, v.w, 40.0), 32.0, t.text2); g.text("Не удалось открыть этот файл", r(v.x, v.y + v.h / 2.0 - 8.0, v.w, 26.0), var(16.0).w(600), Al::C, t.text); g.text(&s, r(v.x + 20.0, v.y + v.h / 2.0 + 20.0, v.w - 40.0, 22.0), var(13.0), Al::C, t.text2); }
            else if self.shown != p { let s = self.shown.clone(); if !self.draw_pic(g, &s, 1.0, false) { if let Some(b) = self.thumb(g, &p) { let z = unsafe { b.GetSize() }; let k = fit_z(z.width, z.height, &r(0.0, 0.0, self.view.w, self.view.h), 1.0); let v = self.view; g.photo(&b, r(v.x + (v.w - z.width * k) / 2.0, v.y + (v.h - z.height * k) / 2.0, z.width * k, z.height * k), None, false); } } }
        }
        if self.text { self.text_ui(g); }
        g.unclip();
        let bars = !full || self.bars.x > 0.01;
        let v = self.view;
        if self.show.is_none() && bars && self.drag.is_none() && self.ask_del.to == 0.0 && self.ui.over(v) {
            for (on, x, gl, a) in [(self.i > 0, v.x + 12.0, 0xE76B, Act::Prev), (self.i + 1 < self.list.len(), v.right() - 52.0, 0xE76C, Act::Next)] { if on { let b = r(x, v.y + v.h / 2.0 - 24.0, 40.0, 48.0); g.round(b, 6.0, if t.dark { 0xD02C2C2C } else { 0xE0FFFFFF }); let hot = self.ui.over(b); if hot { g.round(b, 6.0, t.ctl_hover); } g.glyph(gl, b, 14.0, t.text); self.ui.hits.push((b, a)); } }
        }
        if iw > 0.5 { self.info_ui(g, r(g.w - iw, if full { 0.0 } else { TOP }, 320.0, g.h - if full { 0.0 } else { TOP + BOT })); }
        if !full && sh > 0.5 { self.strip_ui(g, r(0.0, g.h - BOT - sh, g.w, 84.0), dt); }
        if bars { let op = if full { self.bars.x.clamp(0.0, 1.0) } else { 1.0 }; if op < 1.0 { g.layer(r(0.0, 0.0, g.w, g.h), 0.0, op); } self.top_ui(g, cx, full); self.bottom_ui(g); if op < 1.0 { g.end_layer(); } }
    }
    fn resized(&mut self) -> bool { true }
    fn top_ui(&mut self, g: &mut Gfx, cx: &Ctx, full: bool) {
        let t = self.t; let mut ui = std::mem::take(&mut self.ui);
        if full { g.fill(r(0.0, 0.0, g.w, TOP), alpha(t.solid, 0.92)); }
        let mut x = 6.4;
        if self.from_gal { ui.btn(g, &t, r(x, 6.4, 36.0, 36.0), 0xE72B, "", Act::Back, false, "Назад к галерее"); x += 42.0; }
        let have = self.ents.get(&self.path()).is_some_and(|e| e.have);
        let b = r(x, 6.4, 110.4, 36.0); ui.btn(g, &t, b, 0, "", Act::Edit, true, "Изменить изображение (Ctrl+E)");
        edit_icon(g, b.x + 12.0, b.y + 10.0, t.text); g.text("Изменить", r(b.x + 36.0, b.y, 74.0, 36.0), var(14.0), Al::L, t.text);
        for (i, (gl, a, tip)) in [(0xE7AD, Act::Rotate, "Повернуть (Ctrl+R)"), (0xE74D, Act::Del, "Удалить (Delete)"), (0xE749, Act::Print, "Печать (Ctrl+P)"), (0xE72D, Act::Share, "Поделиться"), (0xE712, Act::More, "Подробнее")].into_iter().enumerate() { ui.btn(g, &t, r(b.right() + 32.8 + i as f32 * 44.0 - 20.0, 6.4, 40.0, 36.0), gl, "", a, false, tip); }
        let l = b.right() + 240.0; let rr = g.w - 144.0 - 184.0;
        let wide = g.w > 720.0;
        if wide { ui.btn(g, &t, r(rr - 1.0, 8.0, 176.6, 32.0), 0, "Открыть с помощью     ", Act::With, true, ""); g.glyph(0xE70D, r(rr + 148.0, 8.0, 20.0, 32.0), 10.0, t.text2); }
        let n = self.path().file_name().unwrap_or_default().to_string_lossy().into_owned(); let e = if wide { rr - 12.0 } else { g.w - 150.0 }; let w = g.tw(&n, var(12.0)).min(e - l);
        if w > 30.0 { g.text(&n, r((g.w / 2.0 - w / 2.0).max(l).min(e - w), 6.0, w + 2.0, 36.0), var(12.0), Al::L, if cx.active { t.text } else { t.text2 }); }
        let _ = have; self.ui = ui; self.caps(g, cx);
    }
    fn caps(&self, g: &mut Gfx, c: &Ctx) {
        let t = self.t;
        for (i, (k, gl)) in [(Hit::Close, 0xE8BB), (Hit::Max, if c.max { 0xE923 } else { 0xE922 }), (Hit::Min, 0xE921)].into_iter().enumerate() {
            let b = r(g.w - CAP * (i as f32 + 1.0), 0.0, CAP, TOP); let (hot, dn) = (c.cap == Some(k), c.cap_down == Some(k)); let mut col = if c.active { t.text } else { t.text_dis };
            if hot { if k == Hit::Close { g.fill(b, if dn { 0xE5C42B1C } else { 0xFFC42B1C }); col = 0xFFFFFFFF; } else { g.fill(b, if dn { t.press } else { t.hover }); } }
            g.glyph(gl, r(b.x, b.y - 1.0, b.w, b.h), 10.0, col);
        }
    }
    fn bottom_ui(&mut self, g: &mut Gfx) {
        let t = self.t; let y = g.h - BOT; g.fill(r(0.0, y, g.w, BOT), ed::bar(&t));
        let mut ui = std::mem::take(&mut self.ui); let b = |x: f32| r(x - 18.0, y + 2.0, 36.0, 28.0);
        ui.btn(g, &t, b(28.0), 0, "", Act::Strip, self.strip, "Лента файлов"); let q = r(20.5, y + 10.0, 15.0, 12.5); g.stroke(q, 3.0, t.text, 1.2); for i in 0..3 { g.circle(q.x + 4.0 + i as f32 * 3.5, q.bottom() - 3.4, 1.1, t.text); }
        ui.btn(g, &t, b(68.0), 0, "", Act::Show, false, "Слайд-шоу (F5)"); let q = r(60.5, y + 9.5, 15.0, 13.0); g.stroke(q, 3.0, t.text, 1.2); g.poly(&[(66.2, y + 13.2), (71.0, y + 16.0), (66.2, y + 18.8), (66.2, y + 13.2)], t.text, 1.1, None, false);
        let p = self.path(); let (m, q) = self.ents.get(&p).map(|e| (e.meta.clone(), e.q)).unwrap_or_default();
        let mid = g.w / 2.0; let mut x = 100.0;
        if m.w > 0 && mid > 300.0 {
            let (w, h) = if q & 1 != 0 { (m.h, m.w) } else { (m.w, m.h) };
            for (i, (s, gl)) in [(p.extension().unwrap_or_default().to_string_lossy().to_uppercase(), 0), (format!("{w} x {h}"), 1), (sys::size(m.size), 0xE74E)].into_iter().enumerate() {
                let tw = g.tw(&s, var(12.0)); if x + tw + 40.0 > mid - 46.0 { break; }
                if i > 0 { g.vline(x + 8.0, y + 10.0, 12.0, t.ctl_stroke); x += 16.0; if gl == 1 { g.stroke(r(x + 0.5, y + 11.0, 9.0, 9.5), 1.5, t.text2, 1.0); g.round(r(x + 4.5, y + 14.0, 7.5, 7.0), 1.5, ed::bar(&t)); g.stroke(r(x + 5.0, y + 14.5, 6.5, 6.0), 1.2, t.text2, 1.0); } else { g.glyph(gl, r(x, y, 13.0, BOT), 12.0, t.text2); } x += 20.0; }
                g.text(&s, r(x, y, tw + 4.0, BOT), var(12.0), Al::L, t.text2); x += tw;
            }
        }
        ui.btn(g, &t, b(mid - 9.0), 0xE946, "", Act::Info, self.info, "Сведения о файле (Alt+Enter)");
        ui.btn(g, &t, b(mid + 31.0), 0, "", Act::Text, self.text, "Текст на изображении"); { let (cx, cy) = (mid + 31.0, y + 16.0); for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] { g.poly(&[(cx + sx * 7.0, cy + sy * 3.5), (cx + sx * 7.0, cy + sy * 6.5), (cx + sx * 3.5, cy + sy * 6.5)], t.text, 1.2, None, false); } for (k, w) in [(-2.6, 4.0), (0.0, 2.6), (2.6, 4.0)] { g.line(cx - 4.0, cy + k, cx - 4.0 + w * 2.0, cy + k, t.text, 1.1); } }
        let w = g.w; ui.btn(g, &t, b(w - 401.0), 0xE9A6, "", Act::Fit, self.fit, "По размеру окна");
        let c = r(w - 373.0, y + 4.5, 83.0, 23.0); ui.btn(g, &t, c, 0, "", Act::Zoom, true, "Масштаб"); g.text(&format!("{} %", (self.z.to * 100.0).round() as i32), r(c.x + 12.0, c.y, 50.0, c.h), var(12.0), Al::L, t.text); g.glyph(0xE70D, r(c.right() - 28.0, c.y, 16.0, c.h), 9.0, t.text2);
        ui.btn(g, &t, b(w - 262.0), 0xE71F, "", Act::Out, false, "Уменьшить (Ctrl+−)"); ui.btn(g, &t, b(w - 84.0), 0xE8A3, "", Act::In, false, "Увеличить (Ctrl++)");
        let s = self.slider_r(g.w, g.h); let k = slider(self.z.x, self.low()); g.round(r(s.x, y + 14.4, s.w, 3.2), 1.6, t.ctl_strong); g.round(r(s.x, y + 14.4, s.w * k, 3.2), 1.6, t.accent); ed::knob(g, &t, s.x + s.w * k, y + 16.0, ui.over(s) || self.slide); ui.hits.push((s.inset(-6.0, 0.0), Act::Slider));
        g.vline(w - 53.0, y + 4.0, 24.0, t.ctl_stroke); ui.btn(g, &t, b(w - 28.0), if self.is_full() { 0xE73F } else { 0xE740 }, "", Act::Full, false, "Во весь экран (F11)");
        self.ui = ui;
    }
    fn slider_r(&self, w: f32, h: f32) -> R { r(w - 218.0, h - BOT, 96.0, BOT) }
    fn strip_ui(&mut self, g: &mut Gfx, a: R, dt: f32) {
        let t = self.t; g.clip(a); g.fill(a, ed::bar(&t));
        let i = self.i as f32; if (self.strip_x.x - i).abs() > 40.0 { self.strip_x.jump(i); } self.strip_x.to = i; self.strip_x.step(dt);
        let n = (a.w / 64.0 / 2.0) as i32 + 2; let c = self.strip_x.x.round() as i32;
        for k in (c - n).max(0)..=(c + n).min(self.list.len() as i32 - 1) {
            let q = r(a.x + a.w / 2.0 - 30.0 + (k as f32 - self.strip_x.x) * 64.0, a.y + 12.0, 60.0, 60.0); let p = self.list[k as usize].clone();
            g.round(q, 4.0, t.ctl); if let Some(b) = self.thumb(g, &p) { g.layer(q, 4.0, if k as usize == self.i || self.ui.over(q) { 1.0 } else { 0.72 }); cover_photo(g, &b, q); g.end_layer(); }
            if k as usize == self.i { g.stroke(q.inset(-2.0, -2.0), 6.0, t.accent, 2.4); } self.ui.hits.push((q, Act::Thumb(k as usize)));
        }
        g.unclip();
    }
    fn info_ui(&mut self, g: &mut Gfx, a: R) {
        let t = self.t; g.fill(a, ed::bar(&t)); g.vline(a.x, a.y, a.h, t.divider); self.ui.hits.push((a, Act::Block));
        let p = self.path(); let m = self.ents.get(&p).map(|e| e.meta.clone()).unwrap_or_default();
        g.text("Сведения о файле", r(a.x + 20.0, a.y + 12.0, 240.0, 32.0), var(18.0).w(600), Al::L, t.text);
        let mut ui = std::mem::take(&mut self.ui); ui.btn(g, &t, r(a.x + 276.0, a.y + 12.0, 32.0, 32.0), 0xE711, "", Act::Info, false, "Закрыть"); self.ui = ui;
        let mut y = a.y + 60.0;
        let mp = m.w as f64 * m.h as f64 / 1e6;
        for (gl, k, v) in [(0xE8A5, "Имя", p.file_name().unwrap_or_default().to_string_lossy().into_owned()), (0xE787, if m.taken.is_empty() { "Изменён" } else { "Снято" }, if m.taken.is_empty() { m.time.clone() } else { sys::exif_date(&m.taken) }), (0xE91B, "Размер изображения", if m.w > 0 { format!("{} x {}  ·  {:.1} Мп", m.w, m.h, mp).replace('.', ",") } else { String::new() }), (0xE74E, "Размер файла", sys::size(m.size)), (0xE722, "Камера", m.camera.clone()), (0xE8B7, "Папка", p.parent().unwrap_or(Path::new("")).display().to_string())] {
            if v.is_empty() { continue; }
            g.glyph(gl, r(a.x + 20.0, y, 20.0, 22.0), 16.0, t.text2); g.text(k, r(a.x + 52.0, y - 3.0, 240.0, 18.0), var(12.0), Al::L, t.text2);
            y += 14.0; y += g.para(&v, a.x + 52.0, y, 250.0, var(14.0), t.text) + 16.0;
        }
        let mut ui = std::mem::take(&mut self.ui); ui.btn(g, &t, r(a.x + 52.0, y, 190.0, 32.0), 0, "Открыть в Проводнике", Act::Reveal, true, ""); self.ui = ui;
    }
    fn text_ui(&mut self, g: &mut Gfx) {
        let t = self.t; let (w, h) = self.dims(); let k = self.z.x / self.scale; let v = self.view; let (x0, y0) = (v.x + v.w / 2.0 + self.ox.x - w * k / 2.0, v.y + v.h / 2.0 + self.oy.x - h * k / 2.0);
        let s = match &self.lines { None => "Ищем текст…".to_string(), Some(Err(_)) => "Распознавание текста в этой системе недоступно".into(), Some(Ok(l)) if l.is_empty() => "Текста на изображении не найдено".into(), Some(Ok(l)) => { for (i, l) in l.iter().enumerate() { let q = r(x0 + l.x * w * k - 3.0, y0 + l.y * h * k - 2.0, l.w * w * k + 6.0, l.h * h * k + 4.0); g.round(q, 3.0, alpha(t.accent, if self.ui.over(q) { 0.5 } else { 0.26 })); self.ui.hits.push((q, Act::Line(i))); } "Нажмите на строку, чтобы скопировать её".into() } };
        let many = matches!(&self.lines, Some(Ok(l)) if !l.is_empty()); let tw = g.tw(&s, var(13.0)); let bw = tw + 32.0 + if many { 140.0 } else { 0.0 };
        let b = r(v.x + v.w / 2.0 - bw / 2.0, v.y + 14.0, bw, 40.0); g.shadow(b, 8.0, 10.0, 3.0, 0.3); g.round(b, 8.0, t.flyout); g.text(&s, r(b.x + 16.0, b.y, tw + 4.0, 40.0), var(13.0), Al::L, t.text);
        if many { let mut ui = std::mem::take(&mut self.ui); ui.btn(g, &t, r(b.right() - 142.0, b.y + 5.0, 136.0, 30.0), 0, "Копировать всё", Act::CopyAll, true, ""); self.ui = ui; }
    }
    fn gallery_ui(&mut self, g: &mut Gfx, cx: &Ctx, dt: f32) {
        let t = self.t; g.fill(r(0.0, 0.0, g.w, g.h), t.solid);
        self.scr.to = self.scr.to.clamp(0.0, (self.gh - (g.h - TOP)).max(0.0)); self.scr.step(dt);
        let a = r(0.0, TOP, g.w, g.h - TOP); g.clip(a);
        let n = ((a.w - 40.0) / 170.0).floor().max(2.0); let s = (a.w - 40.0 - (n - 1.0) * 4.0) / n; let step = s + 4.0;
        let mut y = a.y + 8.0 - self.scr.x; let groups = std::mem::take(&mut self.groups);
        for (name, at, len) in &groups {
            let rows = len.div_ceil(n as usize); let h = 48.0 + rows as f32 * step + 12.0;
            if y + h > a.y && y < a.bottom() {
                g.text(name, r(20.0, y + 8.0, 400.0, 32.0), var(18.0).w(600), Al::L, t.text);
                for k in 0..*len { let q = r(20.0 + (k % n as usize) as f32 * step, y + 48.0 + (k / n as usize) as f32 * step, s, s); if q.bottom() < a.y || q.y > a.bottom() { continue; }
                    let p = self.all[at + k].clone(); g.round(q, 6.0, t.ctl); let hot = self.ui.over(q) && self.ui.over(a);
                    if let Some(b) = self.thumb(g, &p) { g.layer(q, 6.0, 1.0); cover_photo(g, &b, if hot { q.inset(-4.0, -4.0) } else { q }); if hot { g.fill(r(q.x, q.bottom() - 30.0, q.w, 30.0), 0x90000000); g.text(&p.file_name().unwrap_or_default().to_string_lossy(), r(q.x + 8.0, q.bottom() - 30.0, q.w - 16.0, 30.0), var(12.0), Al::L, 0xFFFFFFFF); } g.end_layer(); }
                    self.ui.hits.push((q.intersect(&a), Act::Tile(at + k))); }
            }
            y += h;
        }
        self.gh = y + self.scr.x - a.y + 8.0; let empty = groups.is_empty(); self.groups = groups;
        if empty { g.text(if self.gal_ready { "В этой папке нет изображений" } else { "Смотрим папку…" }, a, var(16.0), Al::C, t.text2); }
        g.unclip();
        if self.gh > a.h { let h = (a.h * a.h / self.gh).max(40.0); let y = a.y + (a.h - h) * self.scr.x / (self.gh - a.h); g.round(r(g.w - 8.0, y, 4.0, h), 2.0, t.ctl_strong); }
        g.text("Фотографии", r(20.0, 0.0, 200.0, TOP), var(16.0).w(600), Al::L, t.text);
        g.text(&format!("{}  ·  {}", self.home.file_name().unwrap_or_default().to_string_lossy(), self.all.len()), r(128.0, 1.0, 300.0, TOP), var(12.0), Al::L, t.text2);
        let mut ui = std::mem::take(&mut self.ui); ui.btn(g, &t, r(g.w - 144.0 - 140.0, 8.0, 132.0, 32.0), 0xE8E5, "Открыть", Act::Open, true, "Открыть файл (Ctrl+O)"); self.ui = ui; self.caps(g, cx);
    }
    fn editor_ui(&mut self, g: &mut Gfx, cx: &Ctx, dt: f32) {
        let t = self.t; g.fill(r(0.0, 0.0, g.w, g.h), t.solid); let mut e = self.ed.take().unwrap(); let mut ui = std::mem::take(&mut self.ui);
        e.paint(g, &t, &mut ui, r(0.0, TOP, g.w, g.h - TOP), dt);
        ui.btn(g, &t, r(6.4, 6.4, 92.0, 36.0), 0, "Отмена", Act::Cancel, true, "Закрыть без сохранения (Esc)"); ui.btn(g, &t, r(104.0, 6.4, 92.0, 36.0), 0, "Сбросить", Act::Reset, false, "Убрать все изменения");
        let names = [(0xE7A8, "Обрезать"), (0xE706, "Корректировка"), (0xE91B, "Фильтр"), (0xEE56, "Разметка")]; let small = g.w < 1000.0; let ws = if small { [44.0; 4] } else { [116.0, 154.0, 104.0, 118.0] }; let sum: f32 = ws.iter().sum(); let mut x = (g.w / 2.0 - sum / 2.0).max(204.0);
        for (i, (gl, n)) in names.into_iter().enumerate() { let b = r(x, 6.4, ws[i], 36.0); ui.btn(g, &t, b, gl, if small { "" } else { n }, Act::Tab(i as u8), false, if small { n } else { "" }); if e.tab == i as u8 { g.round(r(b.x + b.w / 2.0 - 10.0, b.bottom() + 1.0, 20.0, 3.0), 1.5, t.accent); } x += ws[i]; }
        let b = r(g.w - 144.0 - 148.0, 8.0, 140.0, 32.0); let on = e.changed() && !e.busy; g.round(b, 4.0, if !on { t.ctl } else if ui.over(b) { alpha(t.accent, 0.9) } else { t.accent }); let c = if on { t.on_accent } else { t.text_dis };
        g.text("Сохранить", r(b.x + 18.0, b.y, 90.0, 32.0), var(14.0), Al::L, c); g.glyph(0xE70D, r(b.right() - 28.0, b.y, 18.0, 32.0), 9.0, c); if on { ui.hits.push((b, Act::Save)); }
        if e.moving() { cx.redraw(); }
        self.ed = Some(e); self.ui = ui; self.caps(g, cx);
    }
    fn overlays(&mut self, g: &mut Gfx, cx: &Ctx, dt: f32) {
        let t = self.t; self.ask_del.step(dt); let k = self.ask_del.x.clamp(0.0, 1.0);
        if k > 0.01 {
            self.ui.hits.push((r(0.0, 0.0, g.w, g.h), Act::Block)); g.fill(r(0.0, 0.0, g.w, g.h), alpha(0, 0.4 * k)); let a = r(g.w / 2.0 - 200.0, g.h / 2.0 - 92.0, 400.0, 184.0);
            g.layer(r(0.0, 0.0, g.w, g.h), 0.0, k); g.zoom(0.94 + 0.06 * k, g.w / 2.0, g.h / 2.0); g.shadow(a, 8.0, 24.0, 8.0, 0.4); g.round(a, 8.0, t.flyout); g.round(r(a.x, a.bottom() - 72.0, a.w, 72.0), 8.0, t.solid);
            g.text("Удалить этот файл?", r(a.x + 24.0, a.y + 18.0, 350.0, 30.0), var(20.0).w(600), Al::L, t.text); let n = self.path().file_name().unwrap_or_default().to_string_lossy().into_owned(); g.para(&format!("«{n}» будет перемещён в корзину."), a.x + 24.0, a.y + 56.0, 352.0, var(14.0), t.text2);
            let mut ui = std::mem::take(&mut self.ui); let b = r(a.x + 24.0, a.bottom() - 52.0, 172.0, 32.0); ui.btn(g, &t, r(b.x + 180.0, b.y, 172.0, 32.0), 0, "Отмена", Act::No, true, ""); g.round(b, 4.0, if ui.over(b) { alpha(t.accent, 0.9) } else { t.accent }); g.text("Удалить", b, var(14.0), Al::C, t.on_accent); ui.hits.push((b, Act::Yes)); self.ui = ui; g.unrotate(); g.end_layer();
        }
        if let Some((s, at)) = &self.toast { let e = at.elapsed().as_secs_f32(); if e < 3.0 { let k = (e / 0.18).min(1.0).min((3.0 - e) / 0.3); let w = g.tw(s, var(14.0)).min(g.w - 80.0) + 40.0; let a = r(g.w / 2.0 - w / 2.0, g.h - 96.0 + (1.0 - k) * 12.0, w, 40.0); g.layer(r(0.0, 0.0, g.w, g.h), 0.0, k); g.shadow(a, 8.0, 12.0, 4.0, 0.35); g.round(a, 8.0, t.flyout); g.stroke(a, 8.0, t.ctl_stroke, 1.0); g.text(s, a.inset(20.0, 0.0), var(14.0), Al::C, t.text); g.end_layer(); if k < 1.0 { cx.redraw(); } } else { self.toast = None; } }
        // Подсказка появляется, когда указатель постоял на кнопке.
        let now = self.ui.tips.iter().rev().find(|x| self.ui.over(x.0)).copied().filter(|_| self.ui.down.is_none() && k < 0.01);
        match (now, &self.tip) { (Some((a, s)), Some(p)) if p.1 == s && p.0.x == a.x => {} (Some((a, s)), _) => self.tip = Some((a, s, Instant::now())), _ => self.tip = None }
        if let Some((a, s, at)) = self.tip { if at.elapsed().as_millis() > 550 { let w = g.tw(s, var(12.0)) + 18.0; let y = if a.y > g.h / 2.0 { a.y - 38.0 } else { a.bottom() + 8.0 }; let q = r((a.x + a.w / 2.0 - w / 2.0).clamp(4.0, (g.w - w - 4.0).max(4.0)), y, w, 30.0); g.shadow(q, 4.0, 8.0, 2.0, 0.3); g.round(q, 4.0, t.flyout); g.stroke(q, 4.0, t.ctl_stroke, 1.0); g.text(s, q, var(12.0), Al::C, t.text); } }
    }
    fn set(&self, h: HWND) -> Set {
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        if let Some(f) = self.full.borrow().as_ref() { p = f.0; } else { unsafe { let _ = GetWindowPlacement(h, &mut p); } }
        let q = p.rcNormalPosition; Set { pos: Some((q.left, q.top, q.right - q.left, q.bottom - q.top, p.showCmd == SW_SHOWMAXIMIZED.0 as u32)), strip: self.strip }
    }
}
/// Рамка с карандашом, как на кнопке «Изменить».
fn edit_icon(g: &mut Gfx, x: f32, y: f32, c: u32) {
    g.poly(&[(x + 6.5, y + 14.0), (x + 2.6, y + 14.0), (x + 1.0, y + 12.4), (x + 1.0, y + 2.6), (x + 2.6, y + 1.0), (x + 12.4, y + 1.0), (x + 14.0, y + 2.6), (x + 14.0, y + 6.0)], c, 1.2, None, false);
    g.poly(&[(x + 2.0, y + 13.0), (x + 7.4, y + 7.6), (x + 9.0, y + 8.6)], c, 1.2, None, false); g.circle(x + 10.2, y + 4.8, 1.2, c);
    g.poly(&[(x + 8.6, y + 15.4), (x + 9.2, y + 12.8), (x + 14.0, y + 8.0), (x + 15.8, y + 9.8), (x + 11.0, y + 14.6), (x + 8.6, y + 15.4)], c, 1.1, None, false);
}
impl App for Photos {
    fn theme(&self) -> Theme { self.t }
    fn min_size(&self) -> (f32, f32) { (640.0, 420.0) }
    fn hit(&self, x: f32, y: f32, w: f32) -> Hit {
        if y >= TOP || self.ask_del.to > 0.0 { return Hit::Client; }
        match ((w - x) / CAP) as i32 { 0 => return Hit::Close, 1 => return Hit::Max, 2 => return Hit::Min, _ => {} }
        if self.is_full() || self.ui.at(x, y) != Act::None { Hit::Client } else { Hit::Caption }
    }
    fn modal(&mut self) -> Option<Modal> { self.m.take() }
    fn cursor(&self) -> Option<PCWSTR> {
        let (x, y) = self.ui.m;
        if let Some(e) = &self.ed { if self.ui.at(x, y) != Act::None { return None; } if e.tab == 3 && y > TOP { return Some(IDC_CROSS); } return match e.grip(x, y)? { 0 => Some(IDC_SIZEALL), 1 | 4 => Some(IDC_SIZEWE), 2 | 8 => Some(IDC_SIZENS), 3 | 12 => Some(IDC_SIZENWSE), _ => Some(IDC_SIZENESW) }; }
        if self.is_full() && self.bars.to == 0.0 { return Some(PCWSTR::null()); }
        if self.drag.is_some() { return Some(IDC_SIZEALL); }
        matches!(self.ui.at(x, y), Act::Line(_)).then_some(IDC_HAND)
    }
    fn close(&mut self, _: &Ctx) -> bool {
        if self.ed.as_ref().is_some_and(|e| e.busy) { return false; }
        let v: Vec<(PathBuf, i32)> = self.ents.iter().filter(|e| e.1.pend & 3 != 0).map(|e| (e.0.clone(), e.1.pend & 3)).collect(); for (p, q) in v { let _ = img::turn_file(&p, q); }
        self.set(self.hwnd).save(&self.root); true
    }
    fn paint(&mut self, g: &mut Gfx, cx: &Ctx) {
        let dt = if anim::enabled() { self.clk.tick() } else { 10.0 };
        self.ui.hits.clear(); self.ui.tips.clear();
        if self.ed.is_some() { self.editor_ui(g, cx, dt); } else if self.gal { self.gallery_ui(g, cx, dt); } else { self.viewer(g, cx, dt); }
        self.overlays(g, cx, dt);
        if [&self.z, &self.ox, &self.oy, &self.rot, &self.strip_h, &self.strip_x, &self.info_w, &self.bars, &self.scr, &self.ask_del].iter().any(|s| s.moving()) || self.fade.is_some() { cx.redraw(); }
    }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        match e {
            Ev::User(1, ..) => { for d in self.pool.take() { self.done(d); } cx.redraw(); }
            Ev::Move(x, y) => {
                if self.ui.m == (x, y) { return; }
                self.ui.m = (x, y); self.seen = Instant::now(); if self.bars.to != 1.0 { self.bars.to = 1.0; }
                if let Some(e) = &mut self.ed { if e.dragging() { e.mv(x, y); } }
                if let Some((mx, my, ox, oy)) = self.drag { let o = self.clamp(self.z.to, ox + x - mx, oy + y - my); self.ox.jump(o.0); self.oy.jump(o.1); }
                if self.slide { self.slid(x); }
                if self.thumb_drag { let k = (y - TOP) / (self.view_h() - TOP); self.scr.jump(k.clamp(0.0, 1.0) * (self.gh - (self.view_h() - TOP)).max(0.0)); }
                cx.redraw();
            }
            Ev::Leave => { self.ui.m = (-1.0, -1.0); cx.redraw(); }
            Ev::Down(x, y, dbl) => {
                self.ui.m = (x, y); let a = self.ui.at(x, y); self.ui.down = Some(a); cx.capture(true);
                if let Some(e) = &mut self.ed { if !e.busy { e.down(a, x, y, dbl); } }
                else if self.gal { if x > self.width() - 14.0 && y > TOP { self.thumb_drag = true; } }
                else if a == Act::Slider { self.slide = true; self.slid(x); }
                else if a == Act::None && self.view.has(x, y) { if dbl { let z = if self.fit { 1f32.max(self.low() * 2.0) } else { self.low() }; self.zoom(z, x, y); } else { self.drag = Some((x, y, self.ox.x, self.oy.x)); } }
                cx.redraw();
            }
            Ev::Up(x, y) => {
                cx.capture(false); let d = self.ui.down.take(); self.drag = None; self.slide = false; self.thumb_drag = false;
                if let Some(e) = &mut self.ed { if e.dragging() { e.up(); return cx.redraw(); } if e.busy { return; } }
                let a = self.ui.at(x, y); if d == Some(a) && a != Act::None { self.act(a, cx); } else if self.show.is_some() && d == Some(Act::None) { self.stop_show(); }
                cx.redraw();
            }
            Ev::RUp(x, y) => if self.ed.is_none() && !self.gal && self.view.has(x, y) && self.show.is_none() { self.more(x, y); },
            Ev::Wheel(d) => {
                if self.ed.is_some() { return; }
                if self.gal { self.scr.to -= d * 160.0; } else if self.ui.m.1 > self.view.bottom() && self.strip && !self.is_full() { let i = self.i as i32 - d.signum() as i32; if i >= 0 { self.go(i as usize); } }
                else { let (x, y) = self.ui.m; let k = 1.25f32.powf(d); self.zoom(self.z.to * k, x, y); }
                cx.redraw();
            }
            Ev::Side(f) => { if self.ed.is_none() { self.act(if f { Act::Next } else { Act::Prev }, cx); } }
            Ev::Key(k) => self.key(k, cx),
            Ev::Files(v) => if let Some(p) = v.first() { self.open(p.into()); cx.redraw(); },
            Ev::Theme => { self.t = Theme::new(system_dark()); cx.redraw(); }
            Ev::Size(min) => { if !min && !self.gal { if let Some(p) = self.cur().cloned() { let s = self.side(); if self.ents.get(&p).is_some_and(|e| e.have) { self.need(&p, s, true); } } } }
            Ev::Timer(_) => {
                if self.turned.is_some_and(|t| t.elapsed().as_millis() > 1500) { self.settle(); }
                if self.is_full() && self.bars.to != 0.0 && self.seen.elapsed().as_secs_f32() > 2.5 && self.ask_del.to == 0.0 { self.bars.to = 0.0; cx.redraw(); }
                if !self.is_full() && self.bars.to != 1.0 { self.bars.jump(1.0); cx.redraw(); }
                if self.show.is_some_and(|t| t.elapsed().as_secs() >= 5) { self.show = Some(Instant::now()); let n = if self.i + 1 < self.list.len() { self.i + 1 } else { 0 }; if n != self.i { let was = self.path(); self.go(n); let mut s = Spring::new(0.0, 40.0, 1.0); s.to = 1.0; self.fade = Some((was, s)); } cx.redraw(); }
                if self.toast.is_some() || self.tip.is_some_and(|t| (500..800).contains(&t.2.elapsed().as_millis())) || (!self.gal && self.cur().and_then(|p| self.ents.get(p)).is_some_and(|e| !e.gif.is_empty())) { cx.redraw(); }
            }
            Ev::Modal(v) => self.picked(v, cx),
            _ => {}
        }
    }
}
impl Photos {
    fn width(&self) -> f32 { let mut q = RECT::default(); unsafe { let _ = GetClientRect(self.hwnd, &mut q); } q.right as f32 / self.scale }
    fn view_h(&self) -> f32 { let mut q = RECT::default(); unsafe { let _ = GetClientRect(self.hwnd, &mut q); } q.bottom as f32 / self.scale }
    fn slid(&mut self, x: f32) { let s = self.slider_r(self.width(), 0.0); let z = unslide((x - s.x) / s.w, self.low()); self.zoom_mid(z); }
    fn key(&mut self, k: u32, cx: &Ctx) {
        let (c, s) = (ctrl(), shift()); let ch = char::from_u32(k).unwrap_or(' ');
        if self.ask_del.to > 0.0 { match k { 13 => self.act(Act::Yes, cx), 27 => self.act(Act::No, cx), _ => {} } return; }
        if let Some(e) = &mut self.ed { if e.busy { return; } match (c, ch) { (true, 'Z') => e.undo(!s), (true, 'Y') => e.undo(false), (true, 'S') => self.save_as(), _ => if k == 27 { self.act(Act::Cancel, cx); } } return cx.redraw(); }
        if self.gal { let h = self.view_h() - TOP; match k { 0x22 | 0x20 => self.scr.to += h * 0.9, 0x21 => self.scr.to -= h * 0.9, 0x24 => self.scr.to = 0.0, 0x23 => self.scr.to = self.gh, 0x28 => self.scr.to += 120.0, 0x26 => self.scr.to -= 120.0, 0x4F if c => return self.act(Act::Open, cx), _ => {} } return cx.redraw(); }
        let alt = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(18) } < 0;
        match (k, c) {
            (0x25, _) => self.act(Act::Prev, cx), (0x27, _) => self.act(Act::Next, cx), (0x24, _) => self.go(0), (0x23, _) => self.go(self.list.len().wrapping_sub(1)),
            (0x2E, _) => self.act(Act::Del, cx), (0x74, _) => self.act(Act::Show, cx), (0x7A, _) => self.act(Act::Full, cx), (13, _) if alt => self.act(Act::Info, cx),
            (27, _) => if self.show.is_some() { self.stop_show(); } else if self.is_full() { self.fullscreen(false); } else if self.text { self.text = false; } else if self.from_gal { self.act(Act::Back, cx); },
            (0xBB | 0x6B, true) => self.act(Act::In, cx), (0xBD | 0x6D, true) => self.act(Act::Out, cx), (0x30 | 0x60, true) => { let z = self.low(); self.zoom_mid(z); } (0x31 | 0x61, true) => self.zoom_mid(1.0),
            (0x43, true) => { self.what = What::More; self.picked(if s { 2 } else { 1 }, cx); } (0x53, true) => self.save_as(), (0x50, true) => self.act(Act::Print, cx), (0x52, true) => self.act(Act::Rotate, cx), (0x45, true) => self.act(Act::Edit, cx), (0x4F, true) => self.act(Act::Open, cx),
            _ => {}
        }
        cx.redraw();
    }
}
#[derive(Default, Clone, PartialEq, Debug)] struct Set { pos: Option<(i32, i32, i32, i32, bool)>, strip: bool }
impl Set {
    fn load(d: &Path) -> Set { let s = std::fs::read_to_string(d.join("photos.txt")).unwrap_or_default(); let v: Vec<i32> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect(); if v.len() == 6 && v[2] > 100 && v[3] > 100 { Set { pos: Some((v[0], v[1], v[2], v[3], v[4] == 1)), strip: v[5] == 1 } } else { Set::default() } }
    fn save(&self, d: &Path) { let _ = std::fs::create_dir_all(d); if let Some(p) = self.pos { let _ = std::fs::write(d.join("photos.txt"), format!("{} {} {} {} {} {}", p.0, p.1, p.2, p.3, p.4 as i32, self.strip as i32)); } }
}
fn first_side() -> u32 { unsafe { (GetSystemMetrics(SM_CXSCREEN).max(GetSystemMetrics(SM_CYSCREEN)) as u32).clamp(1024, 3840).next_multiple_of(256) } }
fn main() {
    unsafe { let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); let _ = windows::Win32::System::Ole::OleInitialize(None); }
    let arg = std::env::args_os().nth(1).map(|a| std::path::absolute(&a).unwrap_or(a.into()));
    let pool = Pool::new(); let set = Set::load(&data());
    let dir = arg.as_ref().is_some_and(|p| p.is_dir()); let file = arg.clone().filter(|_| !dir);
    if let Some(f) = &file { pool.add(Job::Pic(f.clone(), first_side(), 0, true), true); }
    let home = if dir { arg.clone().unwrap() } else { unsafe { windows::Win32::UI::Shell::SHGetKnownFolderPath(&windows::Win32::UI::Shell::FOLDERID_Pictures, Default::default(), None) }.ok().and_then(|p| unsafe { let s = p.to_string().ok(); windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _)); s }).map(PathBuf::from).unwrap_or_default() };
    let class = if std::env::var_os("RUSTWIN_HOME").is_some() { "RustWinPhotosTest" } else { "RustWinPhotos" };
    let pos = set.pos;
    win::run(Opts { class, title: "Фотографии", size: (1138.0, 584.0), pos, icon: 1, resizable: true, caption_h: TOP, kind: win::Frame::Normal }, |h| { unsafe { SetTimer(Some(h), 1, 50, None); } Box::new(Photos::new(h, pool, file, home, dir, &set)) });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn zoom_numbers() {
        assert_eq!(fit_z(2400.0, 1600.0, &r(0.0, 0.0, 1137.6, 504.0), 1.25), 0.39375); assert_eq!(fit_z(100.0, 50.0, &r(0.0, 0.0, 800.0, 600.0), 1.25), 1.0);
        for z in [0.4, 1.0, 5.0, 8.0] { assert!((unslide(slider(z, 0.4), 0.4) - z).abs() < 1e-3); }
    }
    #[test] fn settings_and_saving() {
        let d = std::env::temp_dir().join("rustwin-photos-set"); let _ = std::fs::remove_dir_all(&d); let s = Set { pos: Some((-5, 10, 900, 600, true)), strip: true }; s.save(&d); assert_eq!(Set::load(&d), s);
        let p = d.join("a.png"); let i = Img { w: 4, h: 3, px: vec![255; 48] }; store(&i, &p).unwrap(); assert_eq!(free(&p), d.join("a (2).png")); assert!(img::load(&p, None).unwrap() == i); assert!(store(&i, &d.join("a.webp")).is_err()); assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2); let _ = std::fs::remove_dir_all(&d);
    }
}
