//! Редактор: обрезка, поправки, фильтры и рисунок. Всё живёт в `Edit` и впечатывается только при сохранении.
use crate::tone::{self, Edit};
use crate::{Act, Ui};
use std::path::PathBuf;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use wingfx::anim::Spring;
use wingfx::img::Img;
use wingfx::crop::{drag, fit_ratio, Rc4};
use wingfx::ink::Stroke;
use wingfx::*;

pub use wingfx::crop::COLORS;
pub const RATIOS: [(&str, f32); 10] = [("Свободно", 0.0), ("Исходное", -1.0), ("Квадрат", 1.0), ("16:9", 16.0 / 9.0), ("4:3", 4.0 / 3.0), ("3:2", 1.5), ("7:5", 1.4), ("9:16", 9.0 / 16.0), ("3:4", 0.75), ("2:3", 2.0 / 3.0)];
/// Поворот на четверть по часовой стрелке вместе с рамкой и рисунком. `asp` — ширина к высоте до поворота.
pub fn quarter(e: &mut Edit, asp: f32) {
    e.q = (e.q + 1) & 3; std::mem::swap(&mut e.fx, &mut e.fy);
    let c = e.crop; e.crop = (1.0 - c.3, c.0, 1.0 - c.1, c.2);
    for s in &mut e.ink { for p in &mut s.p { *p = (1.0 - p.1 * asp, p.0 * asp); } s.w *= asp; }
}
pub fn mirror(e: &mut Edit, horiz: bool, asp: f32) {
    e.ang = -e.ang;
    let c = e.crop;
    if horiz { e.fx = !e.fx; e.crop = (1.0 - c.2, c.1, 1.0 - c.0, c.3); } else { e.fy = !e.fy; e.crop = (c.0, 1.0 - c.3, c.2, 1.0 - c.1); }
    for s in &mut e.ink { for p in &mut s.p { if horiz { p.0 = 1.0 - p.0; } else { p.1 = 1.0 / asp - p.1; } } }
}

#[derive(Clone, Copy, PartialEq)] enum Drag { Crop(u8, Rc4, f32, f32), Ang, Adj(u8), Ink, Erase, Width }
pub struct Ed {
    pub path: PathBuf, pub e: Edit, pub tab: u8, pub busy: bool, undo: Vec<Edit>, redo: Vec<Edit>, base: Img, bmp: Option<(u32, ID2D1Bitmap, f32, f32)>, key: Option<(i32, bool, bool, tone::Adj, usize)>,
    small: Vec<Option<ID2D1Bitmap>>, small_id: u32, pub ratio: usize, pub tool: u8, color: [usize; 2], width: [f32; 2], drag: Option<Drag>, before: Option<Edit>, v: [Spring; 4], dim: Spring, first: bool, area: R, pan: R,
}
impl Ed {
    pub fn new(path: PathBuf, base: Img) -> Ed {
        let s = |x| Spring::new(x, 260.0, 1.0);
        Ed { path, e: Edit::default(), tab: 0, busy: false, undo: vec![], redo: vec![], base, bmp: None, key: None, small: vec![], small_id: 0, ratio: 0, tool: 0, color: [2, 4], width: [0.008, 0.03], drag: None, before: None, v: [s(0.0), s(0.0), s(1.0), s(1.0)], dim: Spring::new(0.6, 200.0, 1.0), first: true, area: r(0.0, 0.0, 1.0, 1.0), pan: r(0.0, 0.0, 1.0, 1.0) }
    }
    pub fn changed(&self) -> bool { self.e != Edit::default() }
    fn dims(&self) -> (f32, f32) { let (w, h) = (self.base.w as f32, self.base.h as f32); if self.e.q & 1 == 1 { (h, w) } else { (w, h) } }
    fn k(&self) -> f32 { let (w, h) = self.dims(); match RATIOS[self.ratio].1 { 0.0 => 0.0, x if x < 0.0 => 1.0, x => x * h / w } }
    fn push(&mut self, was: Edit) { if was != self.e { self.undo.push(was); if self.undo.len() > 100 { self.undo.remove(0); } self.redo.clear(); } }
    fn with(&mut self, f: impl FnOnce(&mut Edit)) { let w = self.e.clone(); f(&mut self.e); self.push(w); }
    pub fn undo(&mut self, back: bool) { let (a, b) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) }; if let Some(x) = a.pop() { b.push(std::mem::replace(&mut self.e, x)); } }
    pub fn moving(&self) -> bool { self.v.iter().any(|s| s.moving()) || self.dim.moving() }
    pub fn set_ratio(&mut self, i: usize) { self.ratio = i; let k = self.k(); self.with(|e| { if k > 0.0 { let f = if e.crop.2 - e.crop.0 < 0.999 && e.crop.3 - e.crop.1 < 0.999 { e.crop } else { (0.0, 0.0, 1.0, 1.0) }; e.crop = fit_ratio(f, k); } }); }
    pub fn act(&mut self, a: Act) {
        let asp = { let (w, h) = self.dims(); w / h };
        match a {
            Act::Tab(i) => self.tab = i,
            Act::QRight => self.with(|e| quarter(e, asp)),
            Act::QLeft => self.with(|e| { let mut a = asp; for _ in 0..3 { quarter(e, a); a = 1.0 / a; } }),
            Act::FlipH => self.with(|e| mirror(e, true, asp)), Act::FlipV => self.with(|e| mirror(e, false, asp)),
            Act::Reset => { self.ratio = 0; self.with(|e| *e = Edit::default()); }
            Act::Filter(i) => self.with(|e| e.filter = i as usize),
            Act::Tool(i) => self.tool = i,
            Act::Color(i) => if self.tool < 2 { self.color[self.tool as usize] = i as usize; },
            Act::Undo => self.undo(true), Act::Redo => self.undo(false),
            _ => {}
        }
    }
    /// Экран → точка картинки (в долях ширины, до наклона).
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let (w, h) = self.dims(); let q = self.place();
        let (px, py) = ((x - q.x) / q.w * w, (y - q.y) / q.h * h);
        let p = tone::lean(px, py, w, h, self.e.ang, true); (p.0 / w, p.1 / w)
    }
    /// Где на экране вся картинка.
    fn place(&self) -> R {
        let (w, h) = self.dims(); let [x, y, vw, vh] = [self.v[0].x, self.v[1].x, self.v[2].x.max(0.01), self.v[3].x.max(0.01)];
        let a = self.area; let s = (a.w / (vw * w)).min(a.h / (vh * h)).min(3.0);
        r(a.x + a.w / 2.0 - (x + vw / 2.0) * w * s, a.y + a.h / 2.0 - (y + vh / 2.0) * h * s, w * s, h * s)
    }
    fn frame(&self) -> R { let (q, c) = (self.place(), self.e.crop); r(q.x + c.0 * q.w, q.y + c.1 * q.h, (c.2 - c.0) * q.w, (c.3 - c.1) * q.h) }
    pub fn grip(&self, x: f32, y: f32) -> Option<u8> {
        if self.tab != 0 { return None; }
        let f = self.frame(); let d = 12.0;
        if !f.inset(-d, -d).has(x, y) { return None; }
        let near = |a: f32, b: f32| (a - b).abs() < d;
        let (mut hx, mut hy) = (if near(x, f.x) { 1 } else if near(x, f.right()) { 4 } else { 0 }, if near(y, f.y) { 2 } else if near(y, f.bottom()) { 8 } else { 0 });
        if f.w < 2.5 * d && hx != 0 && hy != 0 { hx = 0; } if f.h < 2.5 * d && hx != 0 { hy = 0; }
        Some(hx | hy)
    }
    pub fn down(&mut self, a: Act, x: f32, y: f32, dbl: bool) -> bool {
        self.before = Some(self.e.clone());
        self.drag = match a {
            Act::Ang => { if dbl { self.with(|e| e.ang = 0.0); None } else { Some(Drag::Ang) } }
            Act::Adj(i) => if dbl { self.with(|e| e.adj[i as usize] = 0.0); None } else { Some(Drag::Adj(i)) },
            Act::Width => Some(Drag::Width),
            Act::None if self.tab == 0 => self.grip(x, y).map(|h| Drag::Crop(h, self.e.crop, x, y)),
            Act::None if self.tab == 3 && self.frame().has(x, y) => {
                if self.tool == 2 { Some(Drag::Erase) } else { let t = self.tool as usize; let p = self.at(x, y); self.e.ink.push(Stroke { p: vec![p], w: self.width[t] * (self.e.crop.2 - self.e.crop.0), c: COLORS[self.color[t]], hi: t == 1 }); Some(Drag::Ink) }
            }
            _ => None,
        };
        if !matches!(self.drag, None | Some(Drag::Crop(..) | Drag::Ink)) { self.mv(x, y); }
        self.drag.is_some()
    }
    pub fn dragging(&self) -> bool { self.drag.is_some() }
    pub fn mv(&mut self, x: f32, y: f32) {
        let (q, k) = (self.place(), self.k());
        match self.drag {
            Some(Drag::Crop(h, c, x0, y0)) => self.e.crop = drag(c, h, (x - x0) / q.w, (y - y0) / q.h, k),
            Some(Drag::Ang) => { let a = ang_r(self.area); let v = ((x - a.x) / a.w * 90.0 - 45.0).clamp(-45.0, 45.0); self.e.ang = if v.abs() < 1.0 { 0.0 } else { (v * 2.0).round() / 2.0 }; }
            Some(Drag::Adj(i)) => { let a = adj_r(self.pan, i as usize); let v = ((x - a.x) / a.w * 2.0 - 1.0).clamp(-1.0, 1.0); self.e.adj[i as usize] = if v.abs() < 0.03 { 0.0 } else { (v * 100.0).round() / 100.0 }; }
            Some(Drag::Width) => { let a = width_r(self.area); let t = self.tool.min(1) as usize; self.width[t] = [0.002, 0.01][t] + ((x - a.x) / a.w).clamp(0.0, 1.0) * [0.03, 0.08][t]; }
            Some(Drag::Ink) => { let p = self.at(x, y); if let Some(s) = self.e.ink.last_mut() { let l = *s.p.last().unwrap(); if (l.0 - p.0).hypot(l.1 - p.1) > 0.0012 { s.p.push(p); } } }
            Some(Drag::Erase) => { let p = self.at(x, y); let d = 5.0 / q.w; self.e.ink.retain(|s| !s.near(p.0, p.1, d)); }
            None => {}
        }
    }
    pub fn up(&mut self) { self.drag = None; if let Some(b) = self.before.take() { self.push(b); } }
    pub fn paint(&mut self, g: &mut Gfx, t: &Theme, ui: &mut Ui, area: R, dt: f32) {
        let side = if self.tab == 1 || self.tab == 2 { 320.0 } else { 0.0 };
        let foot = if self.tab == 0 { 116.0 } else if self.tab == 3 { 72.0 } else { 0.0 };
        self.pan = r(area.right() - 320.0, area.y, 320.0, area.h);
        self.area = r(area.x + 32.0, area.y + 20.0, area.w - 64.0 - side, area.h - 40.0 - foot);
        // Цвет и повороты пересчитываем, только когда они изменились.
        let key = (self.e.q, self.e.fx, self.e.fy, self.e.adj, self.e.filter);
        if self.key != Some(key) || self.bmp.as_ref().is_none_or(|b| b.0 != g.id) {
            let mut i = tone::frame(self.base.clone(), &self.e); tone::tone(&mut i, &self.e.adj, self.e.filter);
            self.bmp = g.bitmap(i.w, i.h, &i.px).map(|b| (g.id, b, i.w as f32, i.h as f32)); self.key = Some(key);
        }
        let c = self.e.crop;
        let want = if self.tab == 0 { [0.0, 0.0, 1.0, 1.0] } else { [c.0, c.1, c.2 - c.0, c.3 - c.1] };
        for (s, x) in self.v.iter_mut().zip(want) { if self.first { s.jump(x); } else { s.to = x; s.step(dt); } }
        self.dim.to = if self.tab == 0 { if matches!(self.drag, Some(Drag::Crop(..))) { 0.42 } else { 0.68 } } else { 1.0 }; self.dim.step(dt); self.first = false;
        let (q, f) = (self.place(), self.frame());
        g.clip(area.intersect(&q));
        if let Some((_, b, ..)) = &self.bmp {
            let k = tone::cover(q.w, q.h, self.e.ang); let (cx, cy) = (q.x + q.w / 2.0, q.y + q.h / 2.0);
            g.rotate(self.e.ang, cx, cy); g.photo(b, r(cx - q.w * k / 2.0, cy - q.h * k / 2.0, q.w * k, q.h * k), None, false); g.unrotate();
        }
        let (w, h) = self.dims(); let kk = tone::cover(w, h, self.e.ang);
        for s in &self.e.ink { s.show(g, |x, y| { let p = tone::lean(x * w, y * w, w, h, self.e.ang, false); (q.x + p.0 / w * q.w, q.y + p.1 / h * q.h) }, q.w * kk); }
        let d = alpha(t.solid, self.dim.x);
        for a in [r(q.x, q.y, q.w, f.y - q.y), r(q.x, f.bottom(), q.w, q.bottom() - f.bottom()), r(q.x, f.y, f.x - q.x, f.h), r(f.right(), f.y, q.right() - f.right(), f.h)] { if a.w > 0.0 && a.h > 0.0 { g.fill(a, d); } }
        g.unclip();
        match self.tab { 0 => self.crop_ui(g, t, ui, f, area), 1 => self.adj_ui(g, t, ui), 2 => self.filter_ui(g, t, ui), _ => self.ink_ui(g, t, ui, area) }
        if self.busy { g.fill(area, alpha(t.solid, 0.6)); g.text("Сохранение…", area, var(16.0), Al::C, t.text); }
    }
    fn crop_ui(&mut self, g: &mut Gfx, t: &Theme, ui: &mut Ui, f: R, area: R) {
        let lit = matches!(self.drag, Some(Drag::Crop(..) | Drag::Ang));
        if lit { for i in 1..3 { let k = i as f32 / 3.0; g.vline(f.x + f.w * k, f.y, f.h, 0x90FFFFFF); g.hline(f.x, f.y + f.h * k, f.w, 0x90FFFFFF); } }
        g.stroke(f, 0.0, 0xFFFFFFFF, 1.5);
        let l = 18f32.min(f.w / 3.0).min(f.h / 3.0);
        for (x, y, sx, sy) in [(f.x, f.y, 1.0, 1.0), (f.right(), f.y, -1.0, 1.0), (f.x, f.bottom(), 1.0, -1.0), (f.right(), f.bottom(), -1.0, -1.0)] { g.poly(&[(x + sx * l, y), (x, y), (x, y + sy * l)], 0xFFFFFFFF, 4.5, None, false); }
        for (x, y, dx, dy) in [(f.x + f.w / 2.0, f.y, 1.0, 0.0), (f.x + f.w / 2.0, f.bottom(), 1.0, 0.0), (f.x, f.y + f.h / 2.0, 0.0, 1.0), (f.right(), f.y + f.h / 2.0, 0.0, 1.0)] { g.line(x - dx * l * 0.6, y - dy * l * 0.6, x + dx * l * 0.6, y + dy * l * 0.6, 0xFFFFFFFF, 4.5); }
        let a = ang_r(self.area); let cx = a.x + a.w / 2.0;
        for i in 0..=60 { let x = a.x + a.w * i as f32 / 60.0; let big = i % 10 == 0; g.vline(x, a.y + if big { 8.0 } else { 12.0 }, if big { 16.0 } else { 8.0 }, if big { t.text2 } else { t.text3 }); }
        let x = cx + self.e.ang / 90.0 * a.w; g.line(cx, a.y + 16.0, x, a.y + 16.0, t.accent, 2.0); g.circle(x, a.y + 16.0, 9.0, if t.dark { 0xFF454545 } else { 0xFFFFFFFF }); g.circle(x, a.y + 16.0, 5.5, t.accent);
        g.text(&format!("{}°", format!("{:.1}", self.e.ang).trim_end_matches(".0").replace('-', "−").replace('.', ",")), r(cx - 60.0, a.y - 16.0, 120.0, 20.0), var(12.0), Al::C, t.text2);
        ui.hits.push((a, Act::Ang));
        let y = area.bottom() - 52.0; let mut x = area.x + area.w / 2.0 - 200.0;
        for (gl, act, tip) in [(0xE7A7, Act::QLeft, "Повернуть влево"), (0xE7AD, Act::QRight, "Повернуть вправо")] { ui.btn(g, t, r(x, y, 44.0, 36.0), gl, "", act, false, tip); x += 48.0; }
        let w = 200.0; ui.btn(g, t, r(x + 8.0, y, w, 36.0), 0xF407, RATIOS[self.ratio].0, Act::Ratio, true, "Пропорции"); g.glyph(0xE70D, r(x + w - 18.0, y, 16.0, 36.0), 9.0, t.text2); x += w + 16.0;
        for (act, h) in [(Act::FlipH, true), (Act::FlipV, false)] {
            let b = r(x, y, 44.0, 36.0); ui.btn(g, t, b, 0, "", act, false, if h { "Отразить слева направо" } else { "Отразить сверху вниз" });
            let (cx, cy) = (b.x + 22.0, b.y + 18.0); let m = |u: f32, v: f32| if h { (cx + u, cy + v) } else { (cx + v, cy + u) };
            g.poly(&[m(-2.5, -7.0), m(-2.5, 7.0), m(-9.0, 7.0), m(-2.5, -7.0)], t.text, 1.2, None, false); let p = [m(2.5, -7.0), m(2.5, 7.0), m(9.0, 7.0), m(2.5, -7.0)]; g.poly(&p, t.text, 1.2, None, false);
            for i in 0..4 { let (a, b) = (m(0.0, -8.0 + i as f32 * 4.6), m(0.0, -6.0 + i as f32 * 4.6)); g.line(a.0, a.1, b.0, b.1, t.text2, 1.0); }
            x += 48.0;
        }
    }
    fn adj_ui(&mut self, g: &mut Gfx, t: &Theme, ui: &mut Ui) {
        let p = self.pan; g.fill(p, bar(t)); g.vline(p.x, p.y, p.h, t.divider);
        for (i, n) in tone::NAMES.iter().enumerate() {
            let a = adj_r(p, i); if a.bottom() > p.bottom() { break; }
            if i == 0 || i == 6 { g.text(if i == 0 { "Свет" } else { "Цвет" }, r(a.x, a.y - 52.0, a.w, 24.0), var(14.0).w(600), Al::L, t.text); }
            let v = self.e.adj[i]; g.text(n, r(a.x, a.y - 20.0, a.w, 20.0), var(12.0), Al::L, t.text2); g.text(&format!("{}", (v * 100.0).round() as i32).replace('-', "−"), r(a.x, a.y - 20.0, a.w, 20.0), var(12.0), Al::R, if v == 0.0 { t.text3 } else { t.text });
            let (cy, mid, x) = (a.y + 12.0, a.x + a.w / 2.0, a.x + a.w * (v + 1.0) / 2.0);
            g.round(r(a.x, cy - 2.0, a.w, 4.0), 2.0, t.ctl_strong); g.fill(r(mid.min(x), cy - 2.0, (x - mid).abs(), 4.0), t.accent); g.fill(r(mid - 0.75, cy - 5.0, 1.5, 10.0), t.ctl_strong); knob(g, t, x, cy, ui.over(a) || self.drag == Some(Drag::Adj(i as u8)));
            ui.hits.push((a, Act::Adj(i as u8)));
        }
    }
    fn filter_ui(&mut self, g: &mut Gfx, t: &Theme, ui: &mut Ui) {
        let p = self.pan; g.fill(p, bar(t)); g.vline(p.x, p.y, p.h, t.divider);
        if self.small_id != g.id || self.small.is_empty() {
            let k = 240.0 / self.base.w.min(self.base.h) as f32; let s = tone::sized(&self.base, (self.base.w as f32 * k) as u32, (self.base.h as f32 * k) as u32);
            self.small = (0..tone::FILTERS.len()).map(|f| { let mut i = s.clone(); tone::tone(&mut i, &[0.0; 9], f); g.bitmap(i.w, i.h, &i.px) }).collect(); self.small_id = g.id;
        }
        let ch = ((p.h - 20.0) / 5.0).min(122.0);
        for (i, f) in tone::FILTERS.iter().enumerate() {
            let c = r(p.x + 16.0 + (i % 2) as f32 * 146.0, p.y + 14.0 + (i / 2) as f32 * ch, 138.0, ch - 30.0);
            if let Some(b) = &self.small[i] { g.layer(c, 6.0, 1.0); crate::cover_photo(g, b, c); g.end_layer(); }
            let on = self.e.filter == i; if on { g.stroke(c.inset(-2.0, -2.0), 8.0, t.accent, 2.5); } else if ui.over(c) { g.stroke(c, 6.0, t.ctl_strong, 1.5); }
            g.text(f.0, r(c.x, c.bottom() + 3.0, c.w, 20.0), var(12.0), Al::C, if on { t.text } else { t.text2 }); ui.hits.push((c, Act::Filter(i as u8)));
        }
    }
    fn ink_ui(&mut self, g: &mut Gfx, t: &Theme, ui: &mut Ui, area: R) {
        let b = foot_r(self.area, area.bottom()); g.round(b, 8.0, if t.dark { 0xFF2C2C2C } else { 0xFFFBFBFB }); g.stroke(b, 8.0, t.ctl_stroke, 1.0);
        let y = b.y + 6.0; let mut x = b.x + 8.0;
        for (i, (gl, tip)) in [(0xEE56, "Ручка"), (0xE7E6, "Маркер"), (0xE75C, "Ластик")].into_iter().enumerate() { let q = r(x, y, 40.0, 36.0); if self.tool == i as u8 { g.round(q, 4.0, t.ctl_hover); g.round(r(q.x + 12.0, q.bottom() - 3.0, 16.0, 3.0), 1.5, t.accent); } ui.btn(g, t, q, gl, "", Act::Tool(i as u8), false, tip); x += 44.0; }
        g.vline(x + 2.0, y + 4.0, 28.0, t.divider); x += 14.0;
        let tl = self.tool.min(1) as usize;
        for (i, c) in COLORS.iter().enumerate() { let q = r(x, y + 6.0, 24.0, 24.0); g.circle(x + 12.0, y + 18.0, 9.0, *c); if self.tool < 2 && self.color[tl] == i { g.poly(&circle(x + 12.0, y + 18.0, 11.5), t.text, 1.6, None, false); } else if *c == t.solid || i < 2 { g.poly(&circle(x + 12.0, y + 18.0, 9.0), t.ctl_strong, 1.0, None, false); } ui.hits.push((q, Act::Color(i as u8))); x += 26.0; }
        g.vline(x + 4.0, y + 4.0, 28.0, t.divider);
        let a = width_r(self.area); let k = (self.width[tl] - [0.002, 0.01][tl]) / [0.03, 0.08][tl]; let cy = a.y + 16.0;
        g.round(r(a.x, cy - 2.0, a.w, 4.0), 2.0, t.ctl_strong); g.round(r(a.x, cy - 2.0, a.w * k, 4.0), 2.0, t.accent); knob(g, t, a.x + a.w * k, cy, ui.over(a)); ui.hits.push((a, Act::Width));
        let x = a.right() + 14.0; for (i, (gl, act, on, tip)) in [(0xE7A7, Act::Undo, !self.undo.is_empty(), "Отменить (Ctrl+Z)"), (0xE7A6, Act::Redo, !self.redo.is_empty(), "Повторить (Ctrl+Y)")].into_iter().enumerate() { let q = r(x + i as f32 * 42.0, y, 40.0, 36.0); if on { ui.btn(g, t, q, gl, "", act, false, tip); } else { g.glyph(gl, q, 16.0, t.text_dis); } }
    }
}
fn circle(x: f32, y: f32, rad: f32) -> Vec<(f32, f32)> { (0..=40).map(|i| { let (s, c) = (i as f32 / 40.0 * std::f32::consts::TAU).sin_cos(); (x + c * rad, y + s * rad) }).collect() }
fn foot_r(a: R, bottom: f32) -> R { let w = 740f32; r(a.x + a.w / 2.0 - w / 2.0, bottom - 62.0, w, 48.0) }
fn width_r(a: R) -> R { r(a.x + a.w / 2.0 - 370.0 + 480.0, a.bottom() + 34.0, 150.0, 32.0) }
fn ang_r(a: R) -> R { let w = 420f32.min(a.w); r(a.x + a.w / 2.0 - w / 2.0, a.bottom() + 28.0, w, 32.0) }
fn adj_r(p: R, i: usize) -> R { let s = ((p.h - 110.0) / 9.0).min(54.0); r(p.x + 24.0, p.y + 56.0 + i as f32 * s + if i > 5 { 38.0 } else { 0.0 }, p.w - 48.0, 24.0) }
pub fn knob(g: &Gfx, t: &Theme, x: f32, y: f32, hot: bool) { g.circle(x, y, 10.0, if t.dark { 0xFF454545 } else { 0xFFFFFFFF }); g.circle(x, y, if hot { 7.0 } else { 5.5 }, t.accent); }
pub fn bar(t: &Theme) -> u32 { if t.dark { 0xFF272727 } else { 0xFFEEEEEE } }
#[cfg(test)]
mod tests {
    use super::*;
    fn near(a: Rc4, b: Rc4) { assert!([(a.0, b.0), (a.1, b.1), (a.2, b.2), (a.3, b.3)].iter().all(|x| (x.0 - x.1).abs() < 1e-3), "{a:?} {b:?}"); }
    #[test] fn crop_frame() {
        let f = (0.2, 0.2, 0.8, 0.8);
        near(drag(f, 0, 0.5, -0.5, 0.0), (0.4, 0.0, 1.0, 0.6)); near(drag(f, 1, -0.9, 0.3, 0.0), (0.0, 0.2, 0.8, 0.8)); near(drag(f, 12, 0.1, -0.9, 0.0), (0.2, 0.2, 0.9, 0.23));
        for h in [1, 2, 4, 8, 3, 6, 9, 12] { for d in [(-0.7, -0.7), (0.1, 0.05), (0.7, 0.7), (-0.2, 0.3)] { let c = drag(f, h, d.0, d.1, 1.5); assert!(c.0 >= 0.0 && c.1 >= 0.0 && c.2 <= 1.0001 && c.3 <= 1.0001 && c.2 > c.0 && c.3 > c.1, "{h} {c:?}"); assert!(((c.2 - c.0) / (c.3 - c.1) - 1.5).abs() < 0.02, "{h} {d:?} {c:?}"); } }
        near(fit_ratio((0.0, 0.0, 1.0, 1.0), 0.5), (0.25, 0.0, 0.75, 1.0));
    }
    #[test] fn four_quarters_and_two_flips_return() {
        let s = Stroke { p: vec![(0.3, 0.2)], w: 0.1, c: 0, hi: false }; let a = Edit { crop: (0.1, 0.2, 0.6, 0.9), ang: 5.0, ink: vec![s], ..Default::default() };
        let mut e = a.clone(); let mut k = 1.5; for _ in 0..4 { quarter(&mut e, k); k = 1.0 / k; } near(e.crop, a.crop); assert!((e.ink[0].p[0].0 - 0.3).abs() < 1e-3 && (e.ink[0].p[0].1 - 0.2).abs() < 1e-3 && e.q == 0);
        mirror(&mut e, true, 1.5); mirror(&mut e, true, 1.5); near(e.crop, a.crop); assert_eq!(e.ang, 5.0);
    }
    /// Поворот и отражение рамки совпадают с тем, что происходит с самой картинкой.
    #[test] fn turns_follow_the_picture() {
        let i = Img { w: 80, h: 40, px: (0..3200u32).flat_map(|n| if n % 80 < 20 && n / 80 < 10 { [0, 0, 255, 255] } else { [255; 4] }).collect() };
        let mut e = Edit { crop: (0.0, 0.0, 0.25, 0.25), ..Default::default() }; mirror(&mut e, true, 2.0); quarter(&mut e, 2.0); mirror(&mut e, false, 0.5); quarter(&mut e, 0.5); quarter(&mut e, 2.0);
        let b = tone::bake(i, &e); assert_eq!((b.w, b.h), (10, 20)); assert!(b.px.chunks(4).all(|p| p == [0, 0, 255, 255]));
    }
}
