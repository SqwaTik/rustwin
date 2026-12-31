#![windows_subsystem = "windows"]
//! «Ржавчина»: включает версии на Rust вместо программ Windows, возвращает оригиналы и обновляет себя и их.
mod stats;
mod swap;
mod update;
use std::collections::HashMap;
use std::time::Instant;
use swap::*;
use update::{Phase, Step};
use windows::core::{w as wl, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::anim::*;
use wingfx::win::*;
use wingfx::*;

const TITLE: f32 = 44.0;
const SIZE: (f32, f32) = (960.0, 668.0);
/// Левая колонка с кольцом и список справа.
const SIDE: f32 = 304.0;
const ROW: f32 = 60.0; const GAP: f32 = 6.0; const MORE: f32 = 126.0;
const BG: u32 = 0xFF17120F; const PLATE: u32 = 0xFF231C17; const LIFT: u32 = 0xFF2C231D; const GROOVE: u32 = 0xFF110D0B; const TXT: u32 = 0xFFF7EEE6; const DIM: u32 = 0xFFAE9E91; const FAINT: u32 = 0xFF75675C;
const RUST: u32 = 0xFFDB5A24; const RUST2: u32 = 0xFFFF9253; const STEEL: u32 = 0xFF46657F; const STEEL2: u32 = 0xFF7FA3C0; const EDGE: u32 = 0x16FFE8D8; const RED: u32 = 0xFFFF9C86;
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] enum Act { Side(usize, bool), All(bool), Try(usize), Row(usize), Choose(usize), Sheet, Check, Close, Pick(usize), Install, Block }
struct App {
    hwnd: HWND, st: Vec<State>, def: Vec<bool>, pos: Vec<Spring>, open: Vec<Spring>, sel: Option<usize>, count: Spring,
    hits: Vec<(R, Act)>, hot: Option<Act>, down: Option<Act>, hov: HashMap<Act, (Spring, Spring)>, focus: Option<usize>, busy: bool, note: (String, bool),
    upd: update::Shared, bell: Spring, sheet: Spring, bars: Vec<Spring>, ticks: Vec<Spring>, marks: Vec<Spring>, clk: Clock, born: Instant, still: bool,
}
const NOTE: &str = "Системные файлы не изменяются, вернуть Windows можно в любой момент.";
fn soft(x: f32) -> Spring { Spring::new(x, 210.0, 0.92) }
fn quick(x: f32) -> Spring { Spring::new(x, 520.0, 1.0) }
/// Плавное начало и конец для появления окна.
fn ease(t: f32) -> f32 { 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(4) }
impl App {
    fn new(hwnd: HWND) -> App {
        let n = MODS.len();
        let mut a = App { hwnd, st: vec![], def: vec![], pos: vec![soft(0.0); n], open: vec![Spring::new(0.0, 260.0, 1.0); n], sel: None, count: soft(0.0), hits: vec![], hot: None, down: None, hov: HashMap::new(), focus: None, busy: false, note: (NOTE.into(), false),
            upd: update::shared(), bell: Spring::new(0.0, 170.0, 0.72), sheet: Spring::new(0.0, 240.0, 0.9), bars: vec![], ticks: vec![], marks: vec![], clk: Clock::default(), born: Instant::now(), still: !enabled() };
        a.refresh();
        update::check(a.upd.clone(), hwnd);
        unsafe { SetTimer(Some(hwnd), 2, 3 * 3600 * 1000, None); }
        a
    }
    fn refresh(&mut self) {
        let p = Place::system();
        self.st = MODS.iter().map(|m| p.state(m)).collect();
        self.def = MODS.iter().map(|m| p.is_default(m)).collect();
        for (p, s) in self.pos.iter_mut().zip(&self.st) { p.to = target(s); }
        self.count.to = self.on() as f32;
    }
    fn on(&self) -> usize { self.st.iter().filter(|s| **s == State::Rust).count() }
    fn act(&mut self, a: Act) {
        match a {
            Act::Row(i) => { self.sel = if self.sel == Some(i) { None } else { Some(i) }; for (j, o) in self.open.iter_mut().enumerate() { o.to = if self.sel == Some(j) { 1.0 } else { 0.0 }; } return; }
            Act::Try(i) => { if let Err(e) = preview(&MODS[i], self.st[i] == State::Rust) { self.note = (format!("Не удалось открыть: {}", why(e)), true); } return; }
            Act::Choose(i) => { let u = w(&Place::system().choose(&MODS[i])); unsafe { ShellExecuteW(None, wl!("open"), PCWSTR(u.as_ptr()), None, None, SW_SHOWNORMAL); } return; }
            Act::Sheet => { self.sheet.to = 1.0; self.sel = None; for o in &mut self.open { o.to = 0.0; } return; }
            Act::Check => return update::check(self.upd.clone(), self.hwnd),
            Act::Close => { self.sheet.to = 0.0; let mut u = self.upd.lock().unwrap(); if matches!(u.phase, Phase::Done) { u.phase = Phase::Fresh; u.items.clear(); } return; }
            Act::Pick(i) => { if let Some(x) = self.upd.lock().unwrap().items.get_mut(i) { if x.step != Step::Done { x.on = !x.on; } } return; }
            Act::Install => return self.install(),
            Act::Block => return,
            Act::Side(..) | Act::All(_) => {}
        }
        if self.busy || self.upd.lock().unwrap().phase == Phase::Work { return; }
        // Что переключаем: только то, чему это нужно, чтобы не спрашивать разрешение зря.
        let need = |i: usize, on: bool| if on { self.st[i] != State::Rust } else { matches!(self.st[i], State::Rust | State::Broken) };
        let (on, v): (bool, Vec<usize>) = match a { Act::Side(i, on) => (on, vec![i]), Act::All(on) => (on, (0..MODS.len()).collect()), _ => return };
        let v: Vec<usize> = v.into_iter().filter(|i| need(*i, on)).collect();
        if v.is_empty() { return; }
        self.busy = true;
        // Пластина едет сразу, а если не получится — вернётся.
        for i in &v { self.pos[*i].to = if on { 1.0 } else { 0.0 }; }
        self.note = (if v.iter().any(|i| MODS[*i].kind == Kind::Ifeo) { "Ждём подтверждения Windows…" } else { "Переключаем…" }.into(), false);
        let h = self.hwnd.0 as usize;
        std::thread::spawn(move || {
            let p = Place::system();
            let admin: Vec<usize> = v.iter().copied().filter(|i| MODS[*i].kind == Kind::Ifeo).collect();
            let run = |i: usize| if on { p.apply(&MODS[i]) } else { p.revert(&MODS[i]) }.err().unwrap_or(0);
            // Сначала то, что требует разрешения, одним запросом: отказ отменяет всё целиком.
            let mut c = if admin.is_empty() { 0 } else if p.live { elevate(h, &format!("{} {}", if on { "/apply" } else { "/revert" }, admin.iter().map(|i| MODS[*i].target).collect::<Vec<_>>().join(","))) } else { admin.iter().map(|i| run(*i)).max().unwrap_or(0) };
            for i in &admin { if c == 0 { if on { c = p.assoc(&MODS[*i]).err().unwrap_or(0); } else { p.unassoc(&MODS[*i]); } } }
            for i in v.iter().filter(|i| MODS[**i].kind != Kind::Ifeo) { if c == 0 { c = run(*i); } }
            unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_APP + 1, WPARAM(c as usize), LPARAM(on as isize)); }
        });
    }
    fn install(&mut self) {
        if self.busy { return; }
        let u = self.upd.lock().unwrap();
        // «Ржавчина» обновила себя: новая версия запускается, эта закрывается.
        if u.phase == Phase::Done { let me = u.items.iter().any(|i| i.idx.is_none() && i.step == Step::Done); drop(u); if me { if let Ok(f) = std::env::current_exe() { let _ = std::process::Command::new(f).spawn(); } unsafe { let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); } } else { self.act(Act::Close); } return; }
        if !u.items.iter().any(|i| i.on && i.step != Step::Done) { return; }
        drop(u);
        let h = self.hwnd.0 as usize;
        update::install(self.upd.clone(), self.hwnd, move |a| elevate(h, a));
    }
    /// Насколько элемент подсвечен и нажат.
    fn feel(&mut self, a: Act) -> (f32, f32) { let (hot, down) = (self.hot == Some(a), self.down == Some(a)); let s = self.hov.entry(a).or_insert((quick(0.0), quick(0.0))); s.0.to = if hot { 1.0 } else { 0.0 }; s.1.to = if hot && down { 1.0 } else { 0.0 }; (s.0.x.clamp(0.0, 1.0), s.1.x.clamp(0.0, 1.0)) }
    /// Кнопка: главная — раскалённый металл, остальные — тёмные пластины.
    fn button(&mut self, g: &mut Gfx, q: R, label: &str, a: Act, main: bool, on: bool) {
        let (h, d) = if on { self.feel(a) } else { (0.0, 0.0) };
        g.zoom(1.0 - 0.025 * d, q.x + q.w / 2.0, q.y + q.h / 2.0);
        if main && on {
            g.glow(q.x + q.w / 2.0, q.y + q.h * 0.75, q.w * 0.62, q.h * 1.1, alpha(RUST, 0.20 + 0.22 * h));
            g.grad(q, 10.0, (q.x, q.y), (q.right(), q.bottom()), &[(0.0, mix(0xFFEC7A3C, 0xFFFF9A5E, h)), (1.0, mix(0xFFC94A17, 0xFFE0622B, h))]);
            g.hline(q.x + 10.0, q.y, q.w - 20.0, 0x50FFFFFF);
        } else { g.round(q, 10.0, mix(PLATE, 0xFF3A2E26, h)); g.stroke(q, 10.0, EDGE, g.px1()); }
        g.text(label, q, ui(14.0).w(600), Al::C, if !on { FAINT } else if main { 0xFFFFFFFF } else { TXT });
        g.unrotate();
        if on { self.hits.push((q, a)); }
    }
    fn side(&mut self, g: &mut Gfx, k: f32) {
        let n = MODS.len(); let share = self.count.x / n as f32;
        let (cx, cy, rad) = (SIDE / 2.0 + 8.0, 196.0, 84.0);
        g.glow(cx, cy, 250.0, 230.0, alpha(mix(STEEL, RUST, share.clamp(0.0, 1.0)), (0.16 + 0.12 * share) * k));
        // Кольцо: по звену на программу. Звено показывает, чья версия работает.
        let (step, gap) = (360.0 / n as f32, 9.0);
        for i in 0..n {
            let v = self.pos[i].x.clamp(0.0, 1.0); let (h, _) = self.feel(Act::Row(i)); let h = h.max(self.open[i].x);
            let a0 = -90.0 + step * i as f32 + gap / 2.0; let len = (step - gap) * ease(k * 1.6 - i as f32 * 0.09);
            if len < 0.5 { continue; }
            g.arc(cx, cy, rad, a0, a0 + len, 0xFF2E2620, 13.0);
            g.arc(cx, cy, rad, a0, a0 + len, mix(STEEL, RUST, v), 7.0 + 3.0 * h + 3.0 * v);
            g.arc(cx, cy, rad + 1.5 + v, a0 + 1.0, a0 + len - 1.0, alpha(mix(STEEL2, RUST2, v), 0.75), 2.0);
        }
        // Число перекатывается, как счётчик.
        let c = self.count.x.clamp(0.0, n as f32); let (lo, f) = (c.floor(), c.fract());
        let q = r(cx - 60.0, cy - 50.0, 120.0, 64.0);
        g.clip(q);
        g.text(&format!("{lo:.0}"), r(q.x, q.y - 64.0 * f, q.w, q.h), var(56.0).w(600), Al::C, TXT);
        if f > 0.0 { g.text(&format!("{:.0}", lo + 1.0), r(q.x, q.y + 64.0 * (1.0 - f), q.w, q.h), var(56.0).w(600), Al::C, TXT); }
        g.unclip();
        g.text(&format!("из {n} на Rust"), r(cx - 70.0, cy + 14.0, 140.0, 22.0), ui(13.0), Al::C, DIM);
        let (x, bw) = (28.0, SIDE - 40.0);
        let work = self.busy || self.upd.lock().unwrap().phase == Phase::Work;
        self.button(g, r(x, 322.0, bw, 42.0), "Включить всё на Rust", Act::All(true), true, !work && self.on() < n);
        self.button(g, r(x, 372.0, bw, 42.0), "Вернуть Windows", Act::All(false), false, !work && self.st.iter().any(|s| matches!(s, State::Rust | State::Broken)));
        self.news(g, r(x, 438.0, bw, 68.0));
        let col = if self.note.1 { RED } else { DIM }; let s = self.note.0.clone();
        let nh = g.para_h(&s, bw, ui(12.0));
        g.para(&s, x, SIZE.1 - 24.0 - nh, bw, ui(12.0), col);
    }
    /// Уведомление об обновлениях; пока их нет — строка с версией.
    fn news(&mut self, g: &mut Gfx, q: R) {
        let (ph, cnt, size, err) = { let u = self.upd.lock().unwrap(); (u.phase, u.items.iter().filter(|i| i.step != Step::Done).count(), u.items.iter().filter(|i| i.src != update::Src::Built && i.step != Step::Done).map(|i| i.size).sum::<u64>(), u.err.clone()) };
        self.bell.to = if cnt > 0 && matches!(ph, Phase::Found | Phase::Work | Phase::Failed | Phase::Check) { 1.0 } else { 0.0 };
        let k = self.bell.x;
        if k < 0.99 {
            let a = (1.0 - k * 2.0).clamp(0.0, 1.0);
            let (s, link) = match ph { Phase::Check => ("Ищем обновления…".to_string(), ""), Phase::Fresh | Phase::Done => (format!("Версия {}, самая новая", update::show(update::mine())), "Проверить ещё раз"), Phase::Failed if cnt == 0 => (if err.is_empty() { "Не удалось обновить".into() } else { err }, "Повторить"), _ => (format!("Версия {}", update::show(update::mine())), "Проверить обновления") };
            g.text(&s, r(q.x, q.y + 4.0, q.w, 20.0), ui(12.0), Al::C, alpha(DIM, a));
            if !link.is_empty() && a > 0.5 { let (h, _) = self.feel(Act::Check); let w2 = g.tw(link, ui(12.0)) + 20.0; let l = r(q.x + (q.w - w2) / 2.0, q.y + 26.0, w2, 26.0); g.round(l, 13.0, alpha(RUST2, 0.12 * h)); g.text(link, l, ui(12.0), Al::C, alpha(RUST2, a)); self.hits.push((l, Act::Check)); }
        }
        if k < 0.01 { return; }
        let (h, d) = self.feel(Act::Sheet);
        g.zoom((0.86 + 0.14 * k) * (1.0 - 0.02 * d), q.x + q.w / 2.0, q.y + q.h / 2.0);
        let o = k.clamp(0.0, 1.0);
        g.glow(q.x + 34.0, q.y + 34.0, 120.0, 70.0, alpha(RUST, 0.22 * o));
        g.round(q, 14.0, alpha(mix(0xFF3A2419, 0xFF4A2C1D, h), o)); g.stroke(q, 14.0, alpha(RUST2, (0.35 + 0.3 * h) * o), g.px1());
        let b = r(q.x + 14.0, q.y + 14.0, 40.0, 40.0);
        g.grad(b, 12.0, (b.x, b.y), (b.right(), b.bottom()), &[(0.0, alpha(RUST2, o)), (1.0, alpha(RUST, o))]);
        g.glyph(0xE896, b, 18.0, alpha(0xFFFFFFFF, o));
        g.text(if ph == Phase::Work { "Устанавливаем…" } else { "Есть обновления" }, r(q.x + 66.0, q.y + 13.0, q.w - 96.0, 22.0), ui(14.0).w(600), Al::L, alpha(TXT, o));
        let s = format!("{cnt} {}{}", plural(cnt), if size > 0 { format!(", {}", mb(size)) } else { String::new() });
        g.text(&s, r(q.x + 66.0, q.y + 34.0, q.w - 96.0, 20.0), ui(12.0), Al::L, alpha(DIM, o));
        g.glyph(0xE76C, r(q.right() - 32.0 + 3.0 * h, q.y, 24.0, q.h), 12.0, alpha(RUST2, o));
        g.unrotate();
        if k > 0.5 { self.hits.push((q, Act::Sheet)); }
    }
    fn list(&mut self, g: &mut Gfx, t: f32) {
        let x = SIDE + 16.0; let w0 = g.w - x - 24.0; let mut y = 56.0;
        let all = ROW * MODS.len() as f32 + GAP * (MODS.len() - 1) as f32 + MORE * self.open.iter().map(|o| o.x).sum::<f32>();
        y += ((g.h - 24.0 - y - all) / 2.0).clamp(0.0, 60.0);
        for (i, m) in MODS.iter().enumerate() {
            let o = self.open[i].x.clamp(0.0, 1.0); let e = ease((t - 0.05 - i as f32 * 0.045) / 0.55);
            let c = r(x, y + 26.0 * (1.0 - e), w0, ROW + MORE * o);
            y += c.h + GAP;
            if e <= 0.0 { continue; }
            if e < 1.0 { g.layer(r(c.x - 4.0, c.y - 4.0, c.w + 8.0, c.h + 8.0), 0.0, e); }
            self.hits.push((c, Act::Row(i)));
            let (h, _) = self.feel(Act::Row(i)); let k = self.pos[i].x.clamp(0.0, 1.0);
            if o > 0.01 { g.shadow(c, 14.0, 14.0 * o, 5.0, 0.35 * o); }
            g.round(c, 14.0, mix(PLATE, LIFT, h.max(o)));
            g.stroke(c, 14.0, mix(EDGE, 0x30FFB48A, o), g.px1());
            // Значок теплеет вместе с пластиной.
            let b = r(c.x + 12.0, c.y + 11.0, 38.0, 38.0);
            g.grad(b, 11.0, (b.x, b.y), (b.right(), b.bottom()), &[(0.0, mix(0xFF56799A, 0xFFF58245, k)), (1.0, mix(0xFF34506A, 0xFFB9410F, k))]);
            g.glyph(m.glyph, b, 18.0, 0xFFFFFFFF);
            let s = r(c.right() - 200.0, c.y + 11.0, 188.0, 38.0); let tw = s.x - c.x - 62.0 - 34.0;
            g.text(m.name, r(c.x + 62.0, c.y + 9.0, tw, 22.0), ui(15.0).w(600), Al::L, TXT);
            let wait = self.st[i] == State::Rust && !self.def[i];
            let (hint, hc) = match &self.st[i] { State::Other(s) => (format!("Уже заменён: {s}"), DIM), State::Broken => ("Не работает, включите заново".into(), RED), _ if wait && m.kind == Kind::Files => ("Осталось выбрать программой по умолчанию".into(), RUST2), _ => (m.hint.into(), DIM) };
            g.text(&hint, r(c.x + 62.0, c.y + 30.0, tw, 20.0), ui(12.0), Al::L, hc);
            let v = r(s.x - 32.0, c.y + 18.0, 24.0, 24.0);
            g.rotate(180.0 * self.open[i].x, v.x + 12.0, v.y + 12.0); g.glyph(0xE70D, v, 11.0, mix(FAINT, TXT, h.max(o))); g.unrotate();
            self.slider(g, i, s);
            if o > 0.02 {
                g.layer(r(c.x, c.y + ROW - 2.0, c.w, c.h - ROW), 0.0, ((o - 0.25) / 0.75).clamp(0.0, 1.0));
                self.more(g, i, r(c.x, c.y + ROW, c.w, MORE), o, wait || (!m.ext.is_empty() && self.st[i] == State::Rust));
                g.end_layer();
            }
            if self.focus == Some(i) { g.stroke(r(c.x - 3.0, c.y - 3.0, c.w + 6.0, c.h + 6.0), 16.0, TXT, 2.0); }
            if e < 1.0 { g.end_layer(); }
        }
    }
    /// Паз с пластиной: пластина лежит на той версии, которая работает.
    fn slider(&mut self, g: &mut Gfx, i: usize, s: R) {
        let x = self.pos[i].x; let k = x.clamp(0.0, 1.0); let hw = (s.w - 8.0) / 2.0;
        g.round(s, 11.0, GROOVE); g.stroke(s, 11.0, EDGE, g.px1());
        // На ходу пластина чуть вытягивается.
        let st = (1.0 - (2.0 * k - 1.0).powi(2)) * 8.0 * if self.pos[i].moving() { 1.0 } else { 0.0 };
        let p = r((s.x + 4.0 + hw * x - st / 2.0).max(s.x + 3.0), s.y + 4.0, hw + st, s.h - 8.0); let p = r(p.x, p.y, p.w.min(s.right() - 3.0 - p.x), p.h);
        g.glow(p.x + p.w / 2.0, p.y + p.h / 2.0, p.w * 0.8, p.h * 1.3, alpha(RUST, 0.32 * k));
        g.grad(p, 8.0, (p.x, p.y), (p.right(), p.bottom()), &[(0.0, mix(0xFF587A96, 0xFFF07E42, k)), (1.0, mix(0xFF3D5A73, 0xFFCB4C19, k))]);
        g.hline(p.x + 8.0, p.y, p.w - 16.0, 0x48FFFFFF);
        for (on, l) in [(false, "Windows"), (true, "Rust")] {
            let q = r(s.x + 4.0 + if on { hw } else { 0.0 }, s.y + 4.0, hw, s.h - 8.0); let v = if on { k } else { 1.0 - k }; let a = Act::Side(i, on);
            let (h, _) = self.feel(a);
            g.round(q, 8.0, alpha(0xFFFFE8D8, 0.08 * h * (1.0 - v)));
            g.text(l, q, ui(13.0).w(600), Al::C, mix(mix(DIM, TXT, h), 0xFFFFFFFF, v));
            if !self.busy { self.hits.push((q, a)); }
        }
    }
    /// Раскрытая карточка: сравнение с Windows и действия.
    fn more(&mut self, g: &mut Gfx, i: usize, a: R, o: f32, choose: bool) {
        g.hline(a.x + 14.0, a.y, a.w - 28.0, 0x12FFE8D8);
        let (x0, bw) = (a.x + 62.0, 142.0); let cw = (a.right() - 24.0 - bw - x0 - 12.0) / 3.0;
        for (j, v) in stats::STATS[i].iter().enumerate() {
            let x = x0 + j as f32 * cw; let w1 = cw - 22.0;
            g.text(stats::NAMES[j], r(x, a.y + 10.0, w1, 18.0), ui(12.0).w(600), Al::L, TXT);
            let (win, rs) = match v { Ok(v) => (&v.0, &v.1), Err(t) => { g.para(t, x, a.y + 32.0, w1 + 8.0, ui(12.0), DIM); continue } };
            let max = win.max(*rs);
            for (l, val, y, c0, c1) in [("Windows", *win, 32.0, STEEL, STEEL2), ("Rust", *rs, 68.0, RUST, RUST2)] {
                g.text(l, r(x, a.y + y, w1, 16.0), ui(11.0), Al::L, DIM); g.text(&stats::show(j, val), r(x, a.y + y, w1, 16.0), ui(12.0).w(600), Al::R, TXT);
                g.round(r(x, a.y + y + 20.0, w1, 5.0), 2.5, GROOVE);
                let bl = (w1 * val / max * ease(o)).max(5.0); g.grad(r(x, a.y + y + 20.0, bl, 5.0), 2.5, (x, 0.0), (x + bl, 0.0), &[(0.0, c0), (1.0, c1)]);
            }
        }
        let b = r(a.right() - 12.0 - bw, a.y + 14.0, bw, 34.0);
        self.button(g, b, "Посмотреть", Act::Try(i), false, !self.busy);
        if choose { self.button(g, r(b.x, b.y + 42.0, bw, 34.0), if self.def[i] { "По умолчанию" } else { "Сделать основной" }, Act::Choose(i), !self.def[i], true); }
    }
    /// Список обновлений поверх окна.
    fn sheet(&mut self, g: &mut Gfx) {
        let k = self.sheet.x; if k < 0.004 { return; }
        let o = k.clamp(0.0, 1.0);
        let (ph, items) = { let u = self.upd.lock().unwrap(); (u.phase, u.items.clone()) };
        g.fill(r(0.0, 0.0, g.w, g.h), alpha(0xFF0A0705, 0.62 * o));
        if self.sheet.to > 0.0 { self.hits.clear(); self.hits.push((r(0.0, 0.0, g.w, g.h), Act::Close)); }
        let rh = 54.0; let h = 70.0 + rh * items.len().max(1) as f32 + 78.0; let q = r((g.w - 460.0) / 2.0, (g.h - h) / 2.0 + 10.0 + 34.0 * (1.0 - k), 460.0, h);
        g.layer(r(0.0, 0.0, g.w, g.h), 0.0, o);
        g.shadow(q, 20.0, 30.0, 12.0, 0.5); g.round(q, 20.0, 0xFF211A15); g.glow(q.x + 90.0, q.y + 20.0, 190.0, 90.0, alpha(RUST, 0.13)); g.stroke(q, 20.0, 0x24FFE8D8, g.px1());
        self.hits.push((q, Act::Block));
        g.text("Обновления", r(q.x + 24.0, q.y + 20.0, 260.0, 32.0), var(22.0).w(600), Al::L, TXT);
        let c = r(q.right() - 52.0, q.y + 20.0, 32.0, 32.0); let (hh, _) = self.feel(Act::Close); g.round(c, 16.0, alpha(0xFFFFE8D8, 0.1 * if c.has(self.mouse().0, self.mouse().1) { hh } else { 0.0 })); g.glyph(0xE711, c, 12.0, DIM); self.hits.push((c, Act::Close));
        let mut y = q.y + 66.0;
        for v in [&mut self.bars, &mut self.ticks, &mut self.marks] { v.resize(items.len(), quick(0.0)); }
        for (n, it) in items.iter().enumerate() {
            let a = r(q.x + 14.0, y, q.w - 28.0, rh); y += rh;
            let free = !matches!(ph, Phase::Work | Phase::Done) && it.step != Step::Done;
            if free { let (h, _) = self.feel(Act::Pick(n)); g.round(a.inset(0.0, 2.0), 10.0, alpha(0xFFFFE8D8, 0.05 * h)); self.hits.push((a, Act::Pick(n))); }
            // Галочка выбора превращается в отметку «готово».
            self.ticks[n].to = if it.on { 1.0 } else { 0.0 }; self.marks[n].to = if it.step == Step::Done { 1.0 } else { 0.0 };
            let (tk, mk) = (self.ticks[n].x.clamp(0.0, 1.0), self.marks[n].x.clamp(0.0, 1.0));
            let b = r(a.x + 10.0, a.y + 17.0, 20.0, 20.0); let rad = 6.0 + 4.0 * mk;
            g.round(b, rad, GROOVE); g.stroke(b, rad, 0x40FFE8D8, g.px1());
            if tk > 0.01 { let d = 10.0 * (1.0 - tk); g.round(b.inset(d, d), rad * tk, mix(RUST, 0xFF5E9C4F, mk)); g.glyph(0xE73E, b, 11.0 * tk.max(0.3), alpha(0xFFFFFFFF, tk)); }
            let (name, glyph) = it.idx.map_or(("Ржавчина", 0xE8B1), |i| (MODS[i].name, MODS[i].glyph));
            let ic = r(a.x + 42.0, a.y + 10.0, 34.0, 34.0); g.grad(ic, 10.0, (ic.x, ic.y), (ic.right(), ic.bottom()), &[(0.0, 0xFFF58245), (1.0, 0xFFB9410F)]); g.glyph(glyph, ic, 16.0, 0xFFFFFFFF);
            let tx = a.x + 88.0; let tw = a.right() - tx - 84.0;
            g.text(name, r(tx, a.y + 7.0, tw, 20.0), ui(14.0).w(600), Al::L, TXT);
            let (sub, col) = match &it.step { Step::Load(_) => ("Скачиваем…".into(), DIM), Step::Put => ("Устанавливаем…".into(), DIM), Step::Done => (format!("Готово, версия {}", update::show(it.to)), 0xFF9CCB8C), Step::Fail(e) => (e.clone(), RED), Step::Wait => (if it.news.is_empty() { format!("{} → {}", update::show(it.from), update::show(it.to)) } else { format!("{}: {}", update::show(it.to), it.news) }, DIM) };
            g.text(&sub, r(tx, a.y + 27.0, tw + if matches!(it.step, Step::Fail(_)) { 70.0 } else { 0.0 }, 18.0), ui(12.0), Al::L, col);
            g.text(&mb(it.size), r(a.right() - 82.0, a.y, 72.0, rh), ui(12.0), Al::R, DIM);
            let v = match it.step { Step::Load(k) => k * 0.9, Step::Put => 0.95, Step::Done => 1.0, _ => 0.0 };
            if v < self.bars[n].x && v == 0.0 { self.bars[n].jump(0.0); } self.bars[n].to = v;
            let bv = self.bars[n].x.clamp(0.0, 1.0);
            if bv > 0.0 && mk < 0.99 { let l = r(tx, a.bottom() - 7.0, a.right() - tx - 10.0, 3.0); g.round(l, 1.5, alpha(0xFFFFE8D8, 0.1 * (1.0 - mk))); g.round(r(l.x, l.y, l.w * bv, 3.0), 1.5, alpha(RUST2, 1.0 - mk)); }
        }
        if items.is_empty() { g.text("Всё самое новое", r(q.x, y, q.w, rh), ui(14.0), Al::C, DIM); }
        let picked = items.iter().filter(|i| i.on && i.step != Step::Done).count();
        let me = items.iter().any(|i| i.idx.is_none() && i.step == Step::Done);
        let (l, on) = match ph { Phase::Work => ("Устанавливаем…", false), Phase::Done if me => ("Перезапустить «Ржавчину»", true), Phase::Done => ("Готово", true), Phase::Failed if items.iter().any(|i| matches!(i.step, Step::Fail(_))) => ("Попробовать ещё раз", picked > 0), _ => ("Установить", picked > 0) };
        let bq = r(q.x + 24.0, q.bottom() - 62.0, q.w - 48.0, 42.0);
        if k > 0.97 || self.sheet.to > 0.0 { self.button(g, r(bq.x, bq.y, bq.w, bq.h), l, Act::Install, true, on); }
        g.end_layer();
    }
    fn mouse(&self) -> (f32, f32) { unsafe { let mut p = POINT::default(); let _ = GetCursorPos(&mut p); let _ = windows::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, &mut p); let s = scale(self.hwnd); (p.x as f32 / s, p.y as f32 / s) } }
}
fn mb(n: u64) -> String { if n < 1 << 20 { format!("{} КБ", n.div_ceil(1024)) } else { format!("{:.1} МБ", n as f64 / 1048576.0).replace('.', ",") } }
pub fn why(c: u32) -> String { windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(c)).message() }
fn target(s: &State) -> f32 { if matches!(s, State::Rust | State::Broken) { 1.0 } else { 0.0 } }
/// Одно подтверждение UAC: перезапускаем себя с правами только на время переключения.
fn elevate(h: usize, arg: &str) -> u32 {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let Ok(me) = std::env::current_exe() else { return 2 };
        let (f, p) = (w(&me.to_string_lossy()), w(arg));
        let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI, hwnd: HWND(h as _), lpVerb: wl!("runas"), lpFile: PCWSTR(f.as_ptr()), lpParameters: PCWSTR(p.as_ptr()), nShow: SW_HIDE.0, ..Default::default() };
        if ShellExecuteExW(&mut i).is_err() { return GetLastError().0; }
        WaitForSingleObject(i.hProcess, INFINITE);
        let mut c = 0;
        let _ = GetExitCodeProcess(i.hProcess, &mut c);
        let _ = CloseHandle(i.hProcess);
        c
    }
}
/// Открывает версию на Rust один раз, ничего не заменяя.
fn preview(m: &Mod, on: bool) -> Result<(), u32> {
    let mut p = Place::system();
    if !on { p.dir = p.home.join("try"); p.home = p.dir.clone(); }
    let f = p.put(m)?;
    std::process::Command::new(f).args(m.demo.split_whitespace()).spawn().map(|_| ()).map_err(|e| e.raw_os_error().unwrap_or(31) as u32)
}
fn plural(n: usize) -> &'static str { match (n % 10, n % 100) { (1, x) if x != 11 => "программа", (2..=4, x) if !(12..=14).contains(&x) => "программы", _ => "программ" } }
impl win::App for App {
    fn paint(&mut self, g: &mut Gfx, cx: &Ctx) {
        // Если анимации в Windows выключены, всё сразу встаёт на место.
        let dt = if self.still { 3.0 } else { self.clk.tick() };
        let t = if self.still { 9.0 } else { self.born.elapsed().as_secs_f32() };
        let mut go = t < 1.2;
        for s in self.pos.iter_mut().chain(&mut self.open).chain([&mut self.count, &mut self.bell, &mut self.sheet]).chain(&mut self.bars).chain(&mut self.ticks).chain(&mut self.marks) { go |= s.step(dt); }
        for s in self.hov.values_mut() { go |= s.0.step(dt) | s.1.step(dt); }
        self.hits.clear();
        g.fill(r(0.0, 0.0, g.w, g.h), BG);
        self.side(g, ease(t / 0.9));
        g.text("Ржавчина", r(20.0, 0.0, 200.0, TITLE), ui(12.0), Al::L, DIM);
        self.list(g, t);
        self.sheet(g);
        caption_buttons(g, &Theme::new(true), cx, TITLE, false);
        // Цели могли поменяться уже во время рисования (наведение, уведомление).
        go |= self.hov.values().any(|s| s.0.moving() || s.1.moving()) || [&self.bell, &self.sheet].iter().any(|s| s.moving()) || self.bars.iter().chain(&self.ticks).chain(&self.marks).any(|s| s.moving());
        if go { cx.redraw(); }
    }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        let at = |s: &App, x, y| s.hits.iter().rev().find(|h| h.0.has(x, y)).map(|h| h.1);
        match e {
            Ev::Move(x, y) => { let h = at(self, x, y); if h != self.hot { self.hot = h; cx.redraw(); } }
            Ev::Leave => { self.hot = None; cx.redraw(); }
            Ev::Down(x, y, _) => { self.down = at(self, x, y); self.hot = self.down; self.focus = None; cx.capture(true); cx.redraw(); }
            Ev::Up(x, y) => { cx.capture(false); let d = self.down.take(); if d.is_some() && d == at(self, x, y) { self.act(d.unwrap()); } cx.redraw(); }
            Ev::Key(k) => {
                let n = MODS.len(); let k = VIRTUAL_KEY(k as u16);
                if self.sheet.to > 0.0 { match k { VK_ESCAPE => self.act(Act::Close), VK_RETURN if self.upd.lock().unwrap().phase != Phase::Work => self.act(Act::Install), _ => {} } return cx.redraw(); }
                match k {
                    VK_TAB | VK_DOWN => self.focus = Some(self.focus.map_or(0, |f| (f + 1) % n)),
                    VK_UP => self.focus = Some(self.focus.map_or(n - 1, |f| (f + n - 1) % n)),
                    VK_LEFT => if let Some(f) = self.focus { self.act(Act::Side(f, false)); },
                    VK_RIGHT => if let Some(f) = self.focus { self.act(Act::Side(f, true)); },
                    VK_SPACE => if let Some(f) = self.focus { self.act(Act::Side(f, self.st[f] != State::Rust)); },
                    VK_RETURN => if let Some(f) = self.focus { self.act(Act::Row(f)); },
                    VK_ESCAPE => if let Some(i) = self.sel { self.act(Act::Row(i)); } else { self.focus = None; },
                    _ => {}
                }
                cx.redraw();
            }
            // Пока окно было в фоне, подмену могла изменить другая программа.
            Ev::Focus(true) if !self.busy => { self.refresh(); cx.redraw(); }
            Ev::User(1, c, on) => {
                self.busy = false;
                self.note = match c as u32 { 0 if on == 0 => ("Готово. Если Windows спросит, чем открывать файлы, выберите прежнюю программу.".into(), false), 0 => (NOTE.into(), false), 1223 => ("Отменено, ничего не изменилось.".into(), false), c => (format!("Не получилось: {}", why(c)), true) };
                self.refresh();
                // Встроенная версия могла быть старше выпуска.
                if c == 0 { update::check(self.upd.clone(), self.hwnd); }
                if self.st[4] != State::Windows || c != 0 { if self.note.0.starts_with("Готово") { self.note.0 = NOTE.into(); } }
                cx.redraw();
            }
            Ev::User(2, ..) => { if self.upd.lock().unwrap().phase == Phase::Done { self.refresh(); } cx.redraw(); }
            Ev::Timer(2) => update::check(self.upd.clone(), self.hwnd),
            _ => {}
        }
    }
    fn hit(&self, x: f32, y: f32, w: f32) -> Hit { caption_hit(x, y, w, TITLE, false) }
    fn theme(&self) -> Theme { Theme::new(true) }
    fn min_size(&self) -> (f32, f32) { SIZE }
    fn cursor(&self) -> Option<PCWSTR> { Some(if self.hot.is_some_and(|h| h != Act::Block) { IDC_HAND } else { IDC_ARROW }) }
    /// Пока идёт переключение или установка, закрывать нельзя: останется половина.
    fn close(&mut self, _: &Ctx) -> bool { !self.busy && self.upd.lock().unwrap().phase != Phase::Work }
}
fn mix(a: u32, b: u32, k: f32) -> u32 { (0..4).fold(0, |s, i| { let f = |v: u32| (v >> (i * 8) & 255) as f32; s | ((f(a) + (f(b) - f(a)) * k).round() as u32) << (i * 8) }) }
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if let Some(op) = a.first().filter(|o| *o == "/apply" || *o == "/revert") {
        let p = Place::system();
        let c = MODS.iter().filter(|m| m.kind == Kind::Ifeo && a.get(1).is_none_or(|t| t.split(',').any(|t| t.eq_ignore_ascii_case(m.target)))).fold(0, |c, m| { let r = if op == "/apply" { p.apply(m) } else { p.revert(m) }; if c == 0 { r.err().unwrap_or(0) } else { c } });
        std::process::exit(c as i32);
    }
    if a.first().is_some_and(|o| o == "/update") { std::process::exit(update::admin(&a[1..]) as i32); }
    if let Ok(f) = std::env::current_exe() { let _ = std::fs::remove_file(f.with_extension("old")); }
    std::thread::spawn(|| Place::system().sweep());
    let class = if std::env::var_os("RUSTWIN_HOME").is_some() { "RustWinSwitcherTest" } else { "RustWinSwitcher" };
    win::run(Opts { class, title: "Ржавчина", size: SIZE, pos: None, icon: 1, resizable: false, caption_h: TITLE, kind: win::Frame::Normal }, |h| Box::new(App::new(h)));
}
