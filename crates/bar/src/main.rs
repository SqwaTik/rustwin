#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
//! Панель задач. Встаёт на место панели Windows, а та остаётся в системе скрытой и возвращается по `/quit`.
mod act;
mod guard;
mod sys;
mod tasks;
mod thumbs;
mod tray;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use windows::core::{w as wl, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::anim::{Clock, Spring};
use wingfx::icons::Icons;
use wingfx::menu::{mi, sep, sub, Mi};
use wingfx::reg::Key;
use wingfx::ui::Ui;
use wingfx::win::{self, App, Ctx, Ev, Frame, Hit, Modal, Opts};
use wingfx::*;
use tasks::{Pin, Win};
use thumbs::{Card, Pop, Rasters, View};
use tray::Click;

pub const TASKS: u32 = 1;
const ICONS: u32 = 2;
pub const TRAY: u32 = 3;
const SYS: u32 = 4;
pub const FLY: u32 = 5;
pub const SHOWN: u32 = 6;
const QUIT: u32 = 0x13;

/// Настоящая замена, показ рядом с панелью Windows или проверка в отдельной папке.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode { Real, Try, Test, /// Полный цикл на отдельном рабочем столе.
    Desk }
static MODE: AtomicU8 = AtomicU8::new(0);
fn mode() -> Mode { [Mode::Real, Mode::Try, Mode::Test, Mode::Desk][MODE.load(Relaxed) as usize] }
fn real() -> bool { matches!(mode(), Mode::Real | Mode::Desk) }
pub fn test() -> bool { matches!(mode(), Mode::Test | Mode::Desk) }
pub fn class() -> PCWSTR { if test() { wl!("RustWinBarTest") } else { wl!("RustWinBar") } }
pub fn dir() -> PathBuf { std::env::var_os("RUSTWIN_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join(r"RustWin\bar")) }

const H: f32 = 48.0;
const PITCH: f32 = 44.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act { Start, Search, View, Btn(u32), Chevron, Icon(usize), Lang, Sys, Clock, Desk }
struct Btn { id: u32, key: String, pin: Option<Pin>, wins: Vec<Win>, x: Spring, grow: Spring, pill: Spring, press: Spring }

/// Порядок кнопок: прежние остаются на местах, новые закреплённые встают за соседом, новые окна — в конец.
fn arrange(old: &[String], pins: &[String], open: &[String]) -> Vec<String> {
    let mut v: Vec<String> = old.iter().filter(|k| pins.contains(k) || open.contains(k)).cloned().collect();
    for (i, p) in pins.iter().enumerate() {
        if v.contains(p) { continue; }
        let at = pins[..i].iter().rev().find_map(|q| v.iter().position(|k| k == q)).map_or(0, |n| n + 1);
        v.insert(at, p.clone());
    }
    for k in open { if !v.contains(k) { v.push(k.clone()); } }
    v
}
/// Начало середины панели и шаг кнопок: по центру, пока не мешают значки справа.
fn middle(w: f32, right: f32, fixed: f32, n: usize, left: bool) -> (f32, f32) {
    let room = right - 8.0 - fixed;
    let p = if n as f32 * PITCH > room { (room / n as f32).max(20.0) } else { PITCH };
    let all = fixed + n as f32 * p;
    (if left { 0.0 } else { ((w - all) / 2.0).min(right - 8.0 - all).max(0.0) }, p)
}

/// Настройки панели, выбранные в Windows.
#[derive(Clone, PartialEq, Debug)]
struct Set { left: bool, search: u32, view: bool, secs: bool, desk: bool, dark: bool, tint: bool }
fn settings() -> Set {
    let a = Key::open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
    let n = |k: &str, d: u32| a.as_ref().and_then(|a| a.u32(k)).unwrap_or(d);
    let p = Key::open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let q = |k: &str| p.as_ref().and_then(|p| p.u32(k));
    let mut s = Set { left: n("TaskbarAl", 1) == 0, search: Key::open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Search").and_then(|k| k.u32("SearchboxTaskbarMode")).unwrap_or(2),
        view: n("ShowTaskViewButton", 1) != 0, secs: n("ShowSecondsInSystemClock", 0) != 0, desk: n("TaskbarSd", 1) != 0, dark: q("SystemUsesLightTheme") == Some(0), tint: q("ColorPrevalence") == Some(1) };
    // Для снимков в проверках: `RUSTWIN_LOOK=light,left,search=3,tint`.
    if let (true, Ok(l)) = (test(), std::env::var("RUSTWIN_LOOK")) { for w in l.split(',') { match w { "light" => s.dark = false, "dark" => s.dark = true, "left" => s.left = true, "tint" => s.tint = true, "secs" => s.secs = true, _ => if let Some(n) = w.strip_prefix("search=").and_then(|n| n.parse().ok()) { s.search = n; } } } }
    s
}
/// Меню панели зависит от темы Windows, а не от темы программ.
fn theme(s: &Set) -> Theme { fmenu::THEME.store(if s.dark { 2 } else { 1 }, Relaxed); Theme::new(s.dark) }

#[derive(Clone, PartialEq)]
enum Menu { None, Task(u32), Win(isize), Start, Bar, Lang, Sys, Clock, Tray }
#[derive(Clone, Copy, PartialEq)]
enum Shown { None, Thumbs(u32), Tray }
struct Drag { id: u32, from: f32, off: f32, on: bool }

struct Bar {
    t: Theme, set: Set, ui: Ui<Act>, clk: Clock, tasks: tasks::Tasks, pins: Vec<Pin>, btns: Vec<Btn>, next: u32, first: bool, org: Spring, pitch: f32, active: isize, flash: Vec<isize>,
    icons: Icons, px: Rasters, tray: tray::Tray, at: Vec<tray::Id>, sys: sys::Shared, cmd: std::sync::mpsc::Sender<sys::Cmd>, bat: Option<sys::Bat>, time: String, date: String, lang: u32,
    thumbs: Pop, tip: Pop, shown: Shown, away: u32, tip_for: Option<Act>, over: Option<usize>, drag: Option<Drag>,
    menu: Menu, open: Option<Modal>, docs: Vec<(String, String)>, langs: Vec<u32>, full: bool, guard: Option<std::process::Child>, born: std::time::Instant,
    /// Закреплённые читаются отдельным потоком, пока создаётся окно и собирается список программ.
    late: Option<std::thread::JoinHandle<Vec<tasks::Pin>>>,
}
const TICK: usize = 1;
const HOVER: usize = 2;
const LEAVE: usize = 3;

fn monitor() -> MONITORINFO { let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }; unsafe { let _ = GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut m); } m }
/// Место панели. Пробная стоит над панелью Windows, проверочная — за краем экрана, чтобы никому не мешать.
fn place(k: f32) -> RECT {
    let m = monitor();
    let h = (H * k).round() as i32;
    let b = match mode() { Mode::Real | Mode::Desk => m.rcMonitor.bottom, Mode::Try => m.rcWork.bottom, Mode::Test => if std::env::var_os("RUSTWIN_SEE").is_some() { m.rcWork.bottom } else { m.rcMonitor.bottom + 1500 } };
    RECT { left: m.rcMonitor.left, top: b - h, right: m.rcMonitor.right, bottom: b }
}
fn rect(h: HWND) -> RECT { let mut a = RECT::default(); unsafe { let _ = GetWindowRect(h, &mut a); } a }
fn cursor() -> POINT { let mut p = POINT::default(); unsafe { let _ = GetCursorPos(&mut p); } p }
fn inside(a: &RECT, p: POINT) -> bool { p.x >= a.left && p.x < a.right && p.y >= a.top && p.y < a.bottom }
fn held(k: VIRTUAL_KEY) -> bool { unsafe { GetAsyncKeyState(k.0 as i32) < 0 } }

impl Bar {
    fn regroup(&mut self) {
        let s = self.tasks.clone();
        let s = s.lock().unwrap();
        self.active = s.active;
        self.flash = s.flash.iter().copied().collect();
        self.lang = s.lang;
        let mut map: HashMap<String, Vec<Win>> = HashMap::new();
        let mut open: Vec<String> = vec![];
        for w in &s.wins {
            let k = self.pins.iter().find(|p| p.owns(w.aumid.as_deref(), &w.exe)).map_or_else(|| w.key(), |p| p.name.clone());
            if !open.contains(&k) { open.push(k.clone()); }
            map.entry(k).or_default().push(w.clone());
        }
        drop(s);
        let old: Vec<String> = self.btns.iter().map(|b| b.key.clone()).collect();
        let pins: Vec<String> = self.pins.iter().map(|p| p.name.clone()).collect();
        let mut was = std::mem::take(&mut self.btns);
        for k in arrange(&old, &pins, &open) {
            let wins = map.remove(&k).unwrap_or_default();
            let pin = self.pins.iter().find(|p| p.name == k).cloned();
            let mut b = match was.iter().position(|b| b.key == k) {
                Some(i) => was.swap_remove(i),
                None => { self.next += 1; Btn { id: self.next, key: k, pin: None, wins: vec![], x: Spring::new(-1.0, 420.0, 1.0), grow: Spring::new(if self.first { 1.0 } else { 0.0 }, 420.0, 0.85), pill: Spring::new(0.0, 420.0, 1.0), press: Spring::new(1.0, 900.0, 0.9) } }
            };
            b.grow.to = 1.0;
            b.pill.to = if wins.is_empty() { 0.0 } else if wins.iter().any(|w| w.h == self.active) { 16.0 } else { 6.0 };
            if self.first || !anim::enabled() { b.pill.jump(b.pill.to); b.grow.jump(1.0); }
            (b.pin, b.wins) = (pin, wins);
            self.btns.push(b);
        }
        self.px.tidy();
    }
    fn btn(&self, id: u32) -> Option<&Btn> { self.btns.iter().find(|b| b.id == id) }
    fn title(b: &Btn) -> String { b.pin.as_ref().map(|p| p.title.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| b.wins.first().map(|w| { if w.exe.is_empty() { w.title.clone() } else { w.exe.rsplit('\\').next().unwrap_or("").trim_end_matches(".exe").to_string() } }).unwrap_or_default()) }

    // ---- рисование ----
    fn plate(&self, g: &mut Gfx, a: R, act: Act, on: bool) {
        let hot = self.ui.hot(a, act);
        let dn = hot && self.ui.down == Some(act);
        let (f, e) = if self.t.dark { (if on && hot { 0x17FFFFFF } else if on { 0x0FFFFFFF } else { 0x10FFFFFF }, 0x12FFFFFF) } else { (if on { 0xB0FFFFFF } else { 0x80FFFFFF }, 0x18000000) };
        if on || hot { g.round(a, 4.0, if dn { if self.t.dark { 0x0AFFFFFF } else { 0x50FFFFFF } } else { f }); g.stroke(a, 4.0, e, 1.0); }
    }
    fn logo(&self, g: &mut Gfx, x: f32) {
        let k = 1.0 / g.scale;
        let (cx, cy) = (g.snap(x) + if g.scale == 1.25 { 0.4 } else { 0.0 }, g.snap(H / 2.0));
        let s = (11.2 * g.scale).round() * k;
        let st = [(0.0, 0xFF7ADBFF), (0.5, 0xFF3EC2FF), (1.0, 0xFF109DFF)];
        for (tx, ty) in [(cx - s - k * 0.5, cy - s), (cx + k * 0.5, cy - s), (cx - s - k * 0.5, cy + k), (cx + k * 0.5, cy + k)] { g.grad(r(tx, ty, s, s), 0.5, (cx - s, cy - s), (cx + s, cy + s), &st); }
    }
    fn lens(&self, g: &mut Gfx, x: f32) {
        let (c, y) = (x - 0.4, 21.8);
        if self.t.dark { g.circle(c, y, 8.0, 0xFF4B4B4B); } else { g.circle(c, y, 8.0, 0xFFE8F3FA); }
        let (a, b) = if self.t.dark { (0xFFF4F5F6, 0xFFD6DADE) } else { (0xFF5B6670, 0xFF3F4A54) };
        g.line(c + 5.8, y + 6.6, c + 11.4, y + 12.6, b, 3.2);
        g.arc(c, y, 7.9, 0.0, 359.9, a, 2.1);
    }
    fn battery(&self, g: &mut Gfx, x: f32, b: sys::Bat) {
        let t = &self.t;
        let y = H / 2.0;
        let a = r(x, y - 5.2, 18.6, 10.4);
        let c = if b.ac { if t.dark { 0xFF9FD9A0 } else { 0xFF0F7B0F } } else if b.saver { 0xFFFCE100 } else if b.pct <= 20 { if t.dark { 0xFFFF99A4 } else { 0xFFC42B1C } } else { t.text };
        g.round(r(a.right() - 0.6, y - 2.6, 2.4, 5.2), 1.4, t.text);
        g.round(r(a.x + 2.0, a.y + 2.2, (a.w - 4.0) * (b.pct as f32 / 100.0).max(0.08), a.h - 4.4), 1.0, c);
        g.stroke(a, 3.6, t.text, 1.2);
        if b.ac {
            // Молния поверх, вокруг неё — просвет цвета панели.
            let z = [(9.2, -8.0), (10.6, -8.0), (10.6, -5.6), (12.2, -5.6), (12.2, -4.4), (9.8, 0.0), (8.8, 0.0), (8.8, -3.0), (7.2, -3.2), (7.2, -4.0), (9.2, -8.0)].map(|p| (x + p.0, y + p.1));
            let bg = if t.dark { 0xFF222222 } else { 0xFFEEEEEE };
            g.poly(&z, bg, 2.2, Some((z[0].1, bg)), false);
            g.poly(&z, 0, 0.1, Some((z[0].1, t.text)), false);
        }
    }
    fn sys_w(&self) -> f32 { if self.bat.is_some() { 92.0 } else { 60.0 } }
    fn hidden(&self) -> usize { self.tray.lock().unwrap().iter().filter(|i| !i.hidden && !i.shown).count() }

    // ---- всплывающие окна ----
    fn cell_of(&self, a: Act) -> Option<R> { self.ui.hits.iter().find(|h| h.1 == a).map(|h| h.0) }
    fn pop(&mut self, big: bool, v: View, size: (f32, f32), at: R, h: HWND, slide: bool) {
        let (b, k) = (rect(h), win::scale(h));
        let cx = b.left + ((at.x + at.w / 2.0) * k) as i32;
        let gap = if big { 12.0 } else { 8.0 };
        let p = if big { &mut self.thumbs } else { &mut self.tip };
        p.show(v, size, cx, b.top - (gap * k) as i32, (b.left, b.right), k, slide);
    }
    fn show_thumbs(&mut self, id: u32, h: HWND) {
        let Some(b) = self.btn(id).filter(|b| !b.wins.is_empty()) else { return self.shut() };
        let pin = b.pin.as_ref().map(|p| p.title.clone()).unwrap_or_default();
        let c: Vec<Card> = b.wins.iter().map(|w| Card { h: w.h, title: if w.title.is_empty() { pin.clone() } else { w.title.clone() }, icon: w.icon.clone(), active: w.h == self.active, src: thumbs::source(w.h, self.thumbs.h) }).collect();
        let (w, hh, at) = thumbs::layout(&c.iter().map(|c| c.src.unwrap_or((1600.0, 900.0))).collect::<Vec<_>>(), (rect(h).right - rect(h).left) as f32 / win::scale(h) - 24.0);
        let Some(a) = self.cell_of(Act::Btn(id)) else { return };
        self.tip.hide();
        self.shown = Shown::Thumbs(id);
        self.away = 0;
        self.pop(true, View::Thumbs(c, at), (w, hh), a, h, true);
        unsafe { SetTimer(Some(h), LEAVE, 60, None); }
    }
    fn show_tray(&mut self, h: HWND) {
        tray::refresh(&self.tray);
        let v: Vec<tray::Ico> = self.tray.lock().unwrap().iter().filter(|i| !i.hidden && !i.shown).cloned().collect();
        let Some(a) = self.cell_of(Act::Chevron).filter(|_| !v.is_empty()) else { return self.shut() };
        self.tip.hide();
        self.shown = Shown::Tray;
        let n = v.len();
        let (_, w, hh) = thumbs::grid(n);
        let ids: Vec<tray::Id> = v.iter().map(|i| i.id()).collect();
        self.pop(true, View::Tray(v), (w, hh), a, h, true);
        let (b, k) = (rect(h), win::scale(h));
        let p = self.thumbs.rect();
        let top = b.top - ((12.0 + hh) * k) as i32;
        for (i, id) in ids.iter().enumerate() { let c = thumbs::cell(i, n); self.seat(*id, p.left, top, c, k); }
        unsafe { SetTimer(Some(h), LEAVE, 60, None); }
    }
    /// Запоминает, где стоит значок: программа может спросить.
    fn seat(&self, id: tray::Id, x: i32, y: i32, c: R, k: f32) { if let Some(i) = self.tray.lock().unwrap().iter_mut().find(|i| i.id() == id) { i.at = [x + (c.x * k) as i32, y + (c.y * k) as i32, x + (c.right() * k) as i32, y + (c.bottom() * k) as i32]; } }
    fn shut(&mut self) { self.shown = Shown::None; self.thumbs.hide(); self.tip.hide(); self.tip_for = None; }
    fn tip_text(&self, a: Act) -> String {
        let s = self.sys.lock().unwrap();
        match a {
            Act::Start => "Пуск".into(), Act::Search => "Поиск".into(), Act::View => "Представление задач".into(), Act::Chevron => "Показать скрытые значки".into(), Act::Desk => "Свернуть все окна".into(),
            Act::Btn(id) => self.btn(id).filter(|b| b.wins.is_empty()).map(Self::title).unwrap_or_default(),
            Act::Icon(i) => self.at.get(i).and_then(|id| self.tray.lock().unwrap().iter().find(|i| i.id() == *id).filter(|i| !i.popup).map(|i| i.tip.replace('\r', ""))).unwrap_or_default(),
            Act::Lang => format!("{}\n\nДля переключения методов ввода нажмите\nклавиши Windows+ПРОБЕЛ.", sys::lang_long(self.lang)),
            Act::Clock => { let d = sys::weekday(); let mut c = d.chars(); format!("{}\n\n{}", sys::date(true), c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()) }
            Act::Sys => match self.cell_of(Act::Sys).map(|a| self.ui.m.0 - a.x).unwrap_or(0.0) {
                x if x < 30.0 => match s.net { sys::Net::Off => "Нет подключения".into(), n => format!("{}\n{}", if n == sys::Net::Wire { "Сеть" } else { "Wi-Fi" }, if s.online { "Доступ к Интернету" } else { "Без доступа к Интернету" }) },
                x if x < 58.0 => match s.vol { None => "Устройства вывода звука не найдены".into(), Some((v, m)) => format!("{}: {}", s.dev, if m { "звук выключен".into() } else { format!("{} %", (v * 100.0).round()) }) },
                _ => self.bat.map(|b| if b.ac { format!("Состояние батареи: доступно {} % (подключено к сети)", b.pct) } else { format!("Осталось {} %", b.pct) }).unwrap_or_default(),
            },
        }
    }
    fn show_tip(&mut self, a: Act, h: HWND) {
        let s = self.tip_text(a);
        let Some(c) = self.cell_of(a).filter(|_| !s.trim().is_empty()) else { return self.tip.hide() };
        let n = s.lines().count() as f32;
        let w = s.lines().map(|l| l.chars().map(|c| if c.is_uppercase() { 8.2 } else if " .,:!il".contains(c) { 3.6 } else { 6.5 }).sum::<f32>()).fold(0.0, f32::max);
        self.tip_for = Some(a);
        self.pop(false, View::Tip(s), (w + 18.0, n * 16.0 + 14.0), c, h, false);
    }

    // ---- меню ----
    fn popup(&mut self, m: Menu, v: Vec<Mi>, x: f32) {
        self.shut();
        self.menu = m;
        let w = fmenu::size(&v).0;
        self.open = Some(fmenu::popup(v, (x - w / 2.0).max(8.0), -12.0, false));
    }
    fn task_menu(&mut self, id: u32) {
        let Some(b) = self.btn(id) else { return };
        let Some(c) = self.cell_of(Act::Btn(id)) else { return };
        let aumid = b.pin.as_ref().and_then(|p| p.aumid.clone()).or_else(|| b.wins.first().and_then(|w| w.aumid.clone()));
        let (name, pinned, n) = (Self::title(b), b.pin.is_some(), b.wins.len());
        let docs = aumid.map(|a| tasks::recents(&a)).unwrap_or_default();
        let mut v = vec![];
        if !docs.is_empty() { v.push(mi(0, "Последние").on(false)); for (i, d) in docs.iter().take(8).enumerate() { v.push(mi(100 + i as u32, &short(&d.0, 38)).gl(0xE8A5)); } v.push(sep()); }
        self.docs = docs;
        v.push(mi(1, &short(&name, 38)).gl(0xE737));
        v.push(if pinned { mi(2, "Открепить от панели задач").gl(0xE77A) } else { mi(3, "Закрепить на панели задач").gl(0xE718) });
        if n > 0 { v.push(mi(4, if n > 1 { "Закрыть все окна" } else { "Закрыть окно" }).gl(0xE8BB)); }
        self.popup(Menu::Task(id), v, c.x + c.w / 2.0);
    }
    fn start_menu(&mut self) {
        let mut v = vec![];
        for (i, (s, ..)) in START.iter().enumerate() { v.push(if s.is_empty() { sep() } else { mi(10 + i as u32, s) }); }
        v.extend([mi(50, "Поиск"), mi(51, "Выполнить"), sep(), sub("Завершение работы или выход из системы", vec![mi(60, "Выйти"), mi(61, "Спящий режим"), mi(62, "Завершить работу"), mi(63, "Перезагрузить")]), mi(52, "Рабочий стол")]);
        let x = self.cell_of(Act::Start).map_or(0.0, |c| c.x + c.w / 2.0);
        self.popup(Menu::Start, v, x);
    }
    fn bar_menu(&mut self, x: f32) {
        let mut v = vec![mi(1, "Диспетчер задач").gl(0xE9D9), mi(2, "Параметры панели задач").gl(0xE713)];
        if mode() == Mode::Try { v.extend([sep(), mi(3, "Закрыть пробную панель").gl(0xE8BB)]); } else if held(VK_SHIFT) { v.extend([sep(), mi(3, "Вернуть панель Windows").gl(0xE7A7)]); }
        self.popup(Menu::Bar, v, x);
    }
    fn chosen(&mut self, n: u32, cx: &Ctx) {
        let m = std::mem::replace(&mut self.menu, Menu::None);
        if n == 0 { return; }
        match m {
            Menu::Task(id) => {
                let Some(i) = self.btns.iter().position(|b| b.id == id) else { return };
                match n {
                    1 => self.launch(id, false),
                    2 => { let b = &mut self.btns[i]; let name = b.pin.as_ref().map(|p| p.name.clone()); if let Some(w) = b.wins.first() { b.key = w.key(); } self.pins.retain(|p| Some(&p.name) != name.as_ref()); self.keep(); }
                    3 => {
                        let w = &self.btns[i].wins[0];
                        let name = if w.aumid.as_deref() == Some(tasks::EXPLORER) || w.known { format!("shell:AppsFolder\\{}", w.aumid.as_deref().unwrap_or("")) } else { w.exe.clone() };
                        if let Some(p) = tasks::pin(&name) { self.btns[i].key = p.name.clone(); self.pins.push(p); self.keep(); }
                    }
                    4 => for w in &self.btns[i].wins { act::close(w.h); },
                    n => if let Some(d) = self.docs.get(n as usize - 100) { act::run(&d.1, "", false); },
                }
            }
            Menu::Win(h) => act::close(h),
            Menu::Start => match n { 50 => act::start(0x11), 51 => act::start(0x12), 52 => act::win_key(Some(VK_D)), 60 => act::power(act::Power::SignOut), 61 => act::power(act::Power::Sleep), 62 => act::power(act::Power::Off), 63 => act::power(act::Power::Restart), n => if let Some((_, f, admin)) = START.get(n as usize - 10) {
                if *f == "wt" { act::run(if has_wt() { "wt.exe" } else { "powershell.exe" }, "", *admin) } else if *f == "explorer" { act::run("shell:AppsFolder\\Microsoft.Windows.Explorer", "", false) } else { act::run(f, "", *admin) } } },
            Menu::Bar => match n { 1 => act::run("taskmgr.exe", "", false), 2 => act::run("ms-settings:taskbar", "", false), _ => self.leave(cx) },
            Menu::Lang => if n == 99 { act::run("ms-settings:regionlanguage", "", false) } else if let Some(h) = self.langs.get(n as usize - 1) { act::set_lang(*h) },
            Menu::Sys => act::run(["", "ms-settings:sound", "ms-settings:apps-volume", "ms-settings:network", "ms-settings:powersleep"][n as usize], "", false),
            Menu::Clock => act::run(if n == 1 { "ms-settings:dateandtime" } else { "ms-settings:notifications" }, "", false),
            Menu::Tray => act::run("ms-settings:taskbar", "", false),
            Menu::None => {}
        }
        self.regroup();
        cx.redraw();
    }
    /// Порядок закреплённых повторяет порядок кнопок.
    fn keep(&mut self) {
        let at = |p: &Pin| self.btns.iter().position(|b| b.key == p.name).unwrap_or(usize::MAX);
        let mut v = self.pins.clone();
        v.sort_by_key(at);
        self.pins = v;
        tasks::save_pins(&self.pins.iter().collect::<Vec<_>>());
    }
    fn launch(&mut self, id: u32, admin: bool) { if let Some(b) = self.btn(id) { act::launch(b.pin.as_ref(), b.wins.first(), admin); } }
    fn click(&mut self, id: u32, cx: &Ctx) {
        let Some(b) = self.btn(id) else { return };
        let (shift, ctrl) = (held(VK_SHIFT), held(VK_CONTROL));
        if b.wins.is_empty() || shift { self.shut(); return self.launch(id, shift && ctrl); }
        if b.wins.len() == 1 { let h = b.wins[0].h; self.shut(); return if h == self.active && unsafe { !IsIconic(HWND(h as _)).as_bool() } { act::minimize(h) } else { act::activate(h) }; }
        if ctrl { let i = b.wins.iter().position(|w| w.h == self.active).map_or(0, |i| (i + 1) % b.wins.len()); return act::activate(b.wins[i].h); }
        if self.shown == Shown::Thumbs(id) { self.shut(); } else { self.show_thumbs(id, cx.hwnd); }
    }
    fn icon(&self, i: usize, k: Click) { if let Some(x) = self.at.get(i).and_then(|id| self.tray.lock().unwrap().iter().find(|i| i.id() == *id).cloned()) { let p = cursor(); tray::click(&x, k, p.x, p.y); } }

    // ---- жизнь панели ----
    fn leave(&mut self, cx: &Ctx) { self.restore(); unsafe { let _ = DestroyWindow(cx.hwnd); } }
    fn restore(&mut self) { tray::QUIT.store(true, Relaxed); if real() { guard::show_original(); } unsafe { PostQuitMessage(0); } }
    fn tick(&mut self, cx: &Ctx) {
        unsafe {
            let now = windows::Win32::System::SystemInformation::GetLocalTime();
            SetTimer(Some(cx.hwnd), TICK, 1005 - now.wMilliseconds as u32, None);
            let (a, b, c) = (sys::time(self.set.secs), sys::date(false), sys::battery());
            if (&a, &b, &c) != (&self.time, &self.date, &self.bat) { (self.time, self.date, self.bat) = (a, b, c); cx.redraw(); }
            tasks::poke();
            if tray::sweep(&self.tray) { cx.redraw(); }
            let k = win::scale(cx.hwnd);
            let (p, q) = (place(k), rect(cx.hwnd));
            if p != q { let _ = SetWindowPos(cx.hwnd, None, p.left, p.top, p.right - p.left, p.bottom - p.top, SWP_NOZORDER | SWP_NOACTIVATE); }
            if real() {
                // Страховка сначала, прятать панель Windows — потом.
                if self.guard.as_mut().is_none_or(|g| !matches!(g.try_wait(), Ok(None))) { self.guard = guard::spawn(); }
                if self.guard.is_some() { guard::hide_original(); }
                // Место под панель занимает скрытая панель Windows; если его нет, окна залезли бы под нашу.
                let m = monitor();
                if mode() == Mode::Real && !self.full && m.rcWork.bottom > p.top { let mut w = RECT { bottom: p.top, ..m.rcWork }; let _ = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut w as *mut _ as _), SPIF_SENDCHANGE); }
            } else if mode() == Mode::Try && self.born.elapsed().as_secs() >= 20 && self.menu == Menu::None { self.leave(cx); }
        }
    }
    /// Полноэкранной игре или видео панель уступает место.
    fn yield_full(&mut self, cx: &Ctx) {
        let f = self.tasks.lock().unwrap().full;
        if f == self.full { return; }
        self.full = f;
        if f { self.shut(); }
        unsafe { let _ = SetWindowPos(cx.hwnd, Some(if f { HWND_BOTTOM } else { HWND_TOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    }
    fn hover(&mut self, now: Option<Act>, cx: &Ctx) {
        unsafe {
            if self.tip_for != now { self.tip.hide(); self.tip_for = None; }
            match (self.shown, now) {
                // Миниатюры уже открыты: к соседней кнопке они переходят сразу.
                (Shown::Thumbs(a), Some(Act::Btn(b))) if a != b => if self.btn(b).is_some_and(|b| !b.wins.is_empty()) { self.show_thumbs(b, cx.hwnd) } else { self.shut(); },
                (Shown::None, Some(_)) if self.ui.down.is_none() => { SetTimer(Some(cx.hwnd), HOVER, 400, None); }
                _ => { let _ = KillTimer(Some(cx.hwnd), HOVER); }
            }
        }
    }
}
fn short(s: &str, n: usize) -> String { let s = s.replace('\t', " "); if s.chars().count() <= n { s } else { s.chars().take(n - 1).collect::<String>().trim_end().to_string() + "…" } }
fn has_wt() -> bool { std::env::var_os("LOCALAPPDATA").is_some_and(|d| std::fs::symlink_metadata(PathBuf::from(d).join(r"Microsoft\WindowsApps\wt.exe")).is_ok()) }
/// Меню правой кнопки «Пуска» (Win+X): название, что открыть, от имени администратора.
const START: [(&str, &str, bool); 15] = [("Установленные приложения", "ms-settings:appsfeatures", false), ("Электропитание", "ms-settings:powersleep", false), ("Просмотр событий", "eventvwr.msc", false), ("Система", "ms-settings:about", false), ("Диспетчер устройств", "devmgmt.msc", false), ("Сетевые подключения", "ms-settings:network", false), ("Управление дисками", "diskmgmt.msc", false), ("Управление компьютером", "compmgmt.msc", false), ("Терминал", "wt", false), ("Терминал (Администратор)", "wt", true), ("", "", false), ("Диспетчер задач", "taskmgr.exe", false), ("Параметры", "ms-settings:", false), ("Проводник", "explorer", false), ("", "", false)];

impl App for Bar {
    fn theme(&self) -> Theme { self.t }
    fn hit(&self, _: f32, _: f32, _: f32) -> Hit { Hit::Client }
    fn paint(&mut self, g: &mut Gfx, cx: &Ctx) {
        let t = self.t;
        let dt = self.clk.tick();
        let mut busy = false;
        self.ui.clear();
        let all = r(0.0, 0.0, g.w, H);
        if self.set.tint { g.fill(all, alpha(accent_palette()[4], 0.92)); } else { g.fill(all, if t.dark { 0x01FFFFFF } else { 0x40FFFFFF }); }
        g.fill(r(0.0, 0.0, g.w, 1.0 / g.scale), if t.dark { 0x24FFFFFF } else { 0x1A000000 });

        // Правая часть строится от края экрана.
        let f = var(12.0);
        let mut x = g.w;
        if self.set.desk { x -= 12.0; let a = r(x, 0.0, 12.0, H); if self.ui.hot(a, Act::Desk) { g.fill(r(x + 4.0, 16.0, 1.0, 16.0), t.text3); } self.ui.hit(a, Act::Desk); }
        // Ширина считается по нулям, чтобы соседи не дрожали каждую секунду.
        let zero = |s: &str| s.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect::<String>();
        let w = g.tw(&zero(&self.time), f).max(g.tw(&zero(&self.date), f)).ceil() + 16.0;
        x -= w;
        let a = r(x, 0.0, w, H);
        self.plate(g, a.inset(0.0, 4.0), Act::Clock, false);
        for (s, y) in [(&self.time, 14.8), (&self.date, 32.0)] { g.text(s, r(x, y - 9.0, w - 7.2, 18.0), f, Al::R, t.text); }
        self.ui.hit(a, Act::Clock);
        let w = self.sys_w();
        x -= w;
        let a = r(x, 0.0, w, H);
        self.plate(g, a.inset(0.0, 4.0), Act::Sys, false);
        let s = self.sys.lock().unwrap().clone();
        g.glyph(sys::net_glyph(s.net, s.online), r(x + 9.8, 0.0, 16.0, H), 16.0, t.text);
        // Недостающие волны звука видны бледными.
        if let Some((v, false)) = s.vol { if v < 0.66 { g.glyph(0xE995, r(x + 38.0, 0.0, 16.0, H), 16.0, alpha(t.text, 0.3)); } }
        g.glyph(sys::vol_glyph(s.vol), r(x + 38.0, 0.0, 16.0, H), 16.0, t.text);
        if let Some(b) = self.bat { self.battery(g, x + 65.8, b); }
        self.ui.hit(a, Act::Sys);
        if self.lang != 0 && self.langs.len() > 1 {
            let l = sys::lang_short(self.lang);
            let w = (g.tw(&l, f) + 18.0).round();
            x -= w;
            let a = r(x, 0.0, w, H);
            self.plate(g, a.inset(0.0, 4.0), Act::Lang, false);
            g.text(&l, a, f, Al::C, t.text);
            self.ui.hit(a, Act::Lang);
        }
        let v: Vec<tray::Ico> = self.tray.lock().unwrap().iter().filter(|i| !i.hidden && i.shown).cloned().collect();
        self.at = v.iter().map(|i| i.id()).collect();
        x -= v.len() as f32 * 32.0;
        let o = rect(cx.hwnd);
        for (i, k) in v.iter().enumerate() {
            let a = r(x + i as f32 * 32.0, 0.0, 32.0, H);
            self.plate(g, a.inset(0.0, 4.0), Act::Icon(i), false);
            if let Some(p) = &k.px { self.px.draw(g, p, a.x + 16.0, H / 2.0, 16.0); }
            self.ui.hit(a, Act::Icon(i));
            self.seat(k.id(), o.left, o.top, a, g.scale);
        }
        if self.hidden() > 0 { x -= 32.0; let a = r(x, 0.0, 32.0, H); self.plate(g, a.inset(0.0, 4.0), Act::Chevron, false); g.glyph(if self.shown == Shown::Tray { 0xE70D } else { 0xE70E }, a, 12.0, t.text); self.ui.hit(a, Act::Chevron);
            // Скрытые значки «живут» под стрелкой: туда программы ставят свои окошки.
            if self.shown != Shown::Tray { let ids: Vec<_> = self.tray.lock().unwrap().iter().filter(|i| !i.shown).map(|i| i.id()).collect(); for i in ids { self.seat(i, o.left, o.top, a, g.scale); } } }

        // Середина: «Пуск», поиск, представление задач, программы.
        let sw = match self.set.search { 0 => 0.0, 1 => PITCH, 3 => 104.0, _ => 224.0 };
        let fixed = PITCH + sw + if self.set.view { PITCH } else { 0.0 } + 1.6;
        let (x0, pitch) = middle(g.w, x, fixed, self.btns.len(), self.set.left);
        self.pitch = pitch;
        let still = self.first || !anim::enabled();
        self.org.to = x0;
        if still { self.org.jump(x0); }
        busy |= self.org.step(dt);
        let mut x = self.org.x;
        let a = r(x, 0.0, PITCH, H);
        self.plate(g, a.inset(2.0, 4.0), Act::Start, false);
        let k = if self.ui.down == Some(Act::Start) { 0.88 } else { 1.0 };
        g.zoom(k, x + PITCH / 2.0, H / 2.0); self.logo(g, x + PITCH / 2.0); g.unrotate();
        self.ui.hit(a, Act::Start);
        x += PITCH;
        if sw > 0.0 {
            let a = r(x, 0.0, sw, H);
            if sw == PITCH { self.plate(g, a.inset(2.0, 4.0), Act::Search, false); self.lens(g, x + PITCH / 2.0); } else {
                let b = r(x + 4.0, 8.0, sw - 8.0, 32.0);
                let hot = self.ui.hot(a, Act::Search);
                g.round(b, 16.0, if t.dark { if hot { 0x1EFFFFFF } else { 0x14FFFFFF } } else if hot { 0xE0FFFFFF } else { 0xB0FFFFFF });
                g.stroke(b, 16.0, if t.dark { 0x16FFFFFF } else { 0x18000000 }, 1.0);
                g.glyph(0xE721, r(b.x + 12.0, b.y, 16.0, b.h), 14.0, t.text);
                g.text("Поиск", r(b.x + 38.0, b.y, b.w - 44.0, b.h), var(14.0), Al::L, t.text2);
            }
            self.ui.hit(a, Act::Search);
            x += sw;
        }
        if self.set.view {
            let a = r(x, 0.0, PITCH, H);
            self.plate(g, a.inset(2.0, 4.0), Act::View, false);
            let c = x + PITCH / 2.0;
            g.round(r(c - 6.0, 13.0, 17.0, 17.0), 3.0, if t.dark { 0xFF8A8A8A } else { 0xFF9A9A9A });
            g.round(r(c - 11.0, 18.0, 17.0, 17.0), 3.0, if t.dark { 0xFFF2F2F2 } else { 0xFF4A4A4A });
            self.ui.hit(a, Act::View);
            x += PITCH;
        }
        x += 1.6;
        let tasks = self.tasks.clone();
        let tasks = tasks.lock().unwrap();
        let mut btns = std::mem::take(&mut self.btns);
        // Кнопка, которую тащат, рисуется поверх остальных.
        let held = self.drag.as_ref().filter(|d| d.on).map(|d| (d.id, d.off));
        let n = btns.len();
        for i in (0..n).filter(|&i| Some(btns[i].id) != held.map(|h| h.0)).chain((0..n).filter(|&i| Some(btns[i].id) == held.map(|h| h.0))).collect::<Vec<_>>() {
            let b = &mut btns[i];
            b.x.to = i as f32 * pitch;
            if still || b.x.x < 0.0 { b.x.jump(b.x.to); }
            if let Some((id, off)) = held { if id == b.id { b.x.jump((self.ui.m.0 - off - x).clamp(0.0, (n - 1) as f32 * pitch)); } }
            let act = Act::Btn(b.id);
            b.press.to = if self.ui.down == Some(act) && held.is_none() { 0.86 } else { 1.0 };
            // Последние доли пикселя не видны, а кадры на них уходят.
            if (b.pill.x - b.pill.to).abs() < 0.12 { b.pill.jump(b.pill.to); }
            for s in [&mut b.x, &mut b.grow, &mut b.pill, &mut b.press] { busy |= s.step(dt); }
            let a = r(x + b.x.x, 0.0, pitch, H);
            let c = a.x + pitch / 2.0;
            let pl = r(g.snap(c - (pitch - 4.0) / 2.0), 4.0, pitch - 4.0, 40.0);
            let on = b.wins.iter().any(|w| w.h == self.active);
            let call = b.wins.iter().any(|w| tasks.flash.contains(&w.h));
            if b.wins.len() > 1 && (on || self.ui.hot(a, act)) { g.clip(r(pl.right() - 4.0, 0.0, 8.0, H)); g.round(r(pl.x + 3.0, pl.y, pl.w, pl.h), 4.0, if t.dark { 0x0CFFFFFF } else { 0x60FFFFFF }); g.unclip(); }
            if call { g.round(pl, 4.0, if t.dark { 0x30FF99A4 } else { 0x30C42B1C }); }
            self.plate(g, pl, act, on);
            let k = b.press.x * b.grow.x;
            if k < 0.999 { g.zoom(k.max(0.01), c, H / 2.0); }
            let sz = (pitch - 20.0).clamp(16.0, 24.0);
            let name = b.pin.as_ref().map(|p| p.name.clone()).or_else(|| b.wins.first().filter(|w| w.known).map(|w| format!("shell:AppsFolder\\{}", w.aumid.as_deref().unwrap_or(""))));
            let own = b.wins.iter().find_map(|w| w.icon.as_ref());
            match (name, own, b.wins.first()) {
                (Some(s), _, _) => { self.icons.draw(g, &s, c, H / 2.0, sz); }
                (_, Some(p), _) => self.px.draw(g, p, c, H / 2.0, sz),
                (_, _, Some(w)) if !w.exe.is_empty() => { let e = w.exe.clone(); self.icons.draw(g, &e, c, H / 2.0, sz); }
                _ => g.glyph(0xE737, r(c - 12.0, 12.0, 24.0, 24.0), 20.0, t.text),
            }
            if let Some(p) = b.wins.iter().rev().find_map(|w| tasks.badge.get(&w.h)) { self.px.draw(g, p, c + 10.0, H / 2.0 - 8.0, 16.0); }
            if k < 0.999 { g.unrotate(); }
            let y = 40.0;
            if let Some((s, v)) = b.wins.iter().find_map(|w| tasks.prog.get(&w.h)) {
                let c0 = match s { 4 => 0xFFFF99A4, 8 => 0xFFFCE100, _ => t.accent };
                let p = r(c - 12.0, y, 24.0, 3.0);
                g.round(p, 1.5, if t.dark { 0xFF6A6A6A } else { 0xFFB0B0B0 });
                if *s == 1 { let k = (self.born.elapsed().as_secs_f32() * 0.7).fract() * 32.0 - 8.0; g.clip(p); g.round(r(p.x + k, y, 8.0, 3.0), 1.5, c0); g.unclip(); busy = true; } else { g.round(r(p.x, y, (24.0 * v).max(3.0), 3.0), 1.5, c0); }
            } else if b.pill.x > 0.5 {
                let col = if call { if t.dark { 0xFFFF99A4 } else { 0xFFC42B1C } } else if on { t.accent } else if t.dark { 0xFF9A9A9A } else { 0xFF868686 };
                let w = if call { 16.0 } else { b.pill.x };
                g.round(r(c - w / 2.0, y, w, 3.0), 1.5, col);
            }
            self.ui.hit(a, act);
        }
        drop(tasks);
        self.btns = btns;
        if !self.btns.is_empty() { self.first = false; }
        if busy { cx.redraw(); }
    }
    fn modal(&mut self) -> Option<Modal> { self.open.take() }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        let h = cx.hwnd;
        match e {
            Ev::User(TASKS, quiet, _) => {
                if let Some(j) = self.late.take() { self.pins = j.join().unwrap_or_default(); }
                self.regroup();
                self.yield_full(cx);
                if let Shown::Thumbs(id) = self.shown { if self.btn(id).is_none_or(|b| b.wins.is_empty()) { self.shut(); } else { let n = if let View::Thumbs(c, _) = &*self.thumbs.v.borrow() { c.iter().map(|c| c.h).collect::<Vec<_>>() } else { vec![] }; if self.btn(id).is_some_and(|b| b.wins.iter().map(|w| w.h).ne(n)) { self.show_thumbs(id, h); } } }
                // Сменился только заголовок: на самой панели ничего не изменилось.
                if quiet == 0 { cx.redraw(); }
            }
            Ev::User(ICONS, ..) => if self.icons.take() { cx.redraw(); },
            Ev::User(TRAY, ..) => { if self.shown == Shown::Tray { let gone = self.hidden() == 0; if gone { self.shut(); } else if let View::Tray(v) = &mut *self.thumbs.v.borrow_mut() { let now: Vec<_> = self.tray.lock().unwrap().iter().filter(|i| !i.hidden && !i.shown).cloned().collect(); if now.len() == v.len() { *v = now; unsafe { let _ = InvalidateRect(Some(self.thumbs.h), None, false); } } } } cx.redraw(); }
            Ev::User(SYS, ..) => { if self.tip_for == Some(Act::Sys) { self.show_tip(Act::Sys, h); } cx.redraw(); }
            Ev::User(SHOWN, ..) => if real() && self.guard.is_some() { guard::hide_original(); },
            Ev::User(QUIT, ..) => self.leave(cx),
            Ev::User(FLY, a, l) => match a {
                thumbs::PICK => { self.shut(); if unsafe { IsWindow(Some(HWND(l as _))).as_bool() } { act::activate(l); } }
                thumbs::CLOSE => act::close(l),
                thumbs::MENU => { let x = (cursor().x - rect(h).left) as f32 / win::scale(h); self.popup(Menu::Win(l), vec![mi(1, "Закрыть окно").gl(0xE8BB)], x); }
                a => {
                    const K: [Click; 9] = [Click::Down, Click::Up, Click::Dbl, Click::RDown, Click::RUp, Click::Mid, Click::Enter, Click::Leave, Click::Over];
                    let (i, k) = (l as usize, K[(a - thumbs::ICON).min(8)]);
                    let x = if let View::Tray(v) = &*self.thumbs.v.borrow() { v.get(i).cloned() } else { None };
                    let Some(x) = x else { return };
                    let p = cursor();
                    tray::click(&x, k, p.x, p.y);
                    match k {
                        Click::Enter if !x.popup && !x.tip.trim().is_empty() => {
                            let c = thumbs::cell(i, if let View::Tray(v) = &*self.thumbs.v.borrow() { v.len() } else { 1 });
                            let (f, s) = (self.thumbs.rect(), win::scale(h));
                            let w = x.tip.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f32 * 6.8 + 18.0;
                            let b = rect(h);
                            self.tip.show(View::Tip(x.tip.replace('\r', "")), (w, x.tip.lines().count() as f32 * 16.0 + 14.0), f.left + ((c.x + 20.0) * s) as i32, f.top + ((c.y - 4.0) * s) as i32, (b.left, b.right), s, false);
                        }
                        Click::Leave | Click::Down => self.tip.hide(),
                        Click::Up | Click::RUp => self.shut(),
                        _ => {}
                    }
                }
            },
            Ev::Timer(TICK) => self.tick(cx),
            Ev::Timer(HOVER) => {
                unsafe { let _ = KillTimer(Some(h), HOVER); }
                if self.menu != Menu::None { return; }
                let now = self.ui.at(self.ui.m.0, self.ui.m.1);
                match now { Some(Act::Btn(id)) if self.btn(id).is_some_and(|b| !b.wins.is_empty()) => self.show_thumbs(id, h), Some(a) => self.show_tip(a, h), None => {} }
            }
            Ev::Timer(LEAVE) => {
                if self.shown == Shown::None { unsafe { let _ = KillTimer(Some(h), LEAVE); } return; }
                // Пробная копия управляется сообщениями, настоящий указатель в другом месте.
                if test() { return; }
                let (p, mut f, b) = (cursor(), self.thumbs.rect(), rect(h));
                f.bottom = b.top;
                if self.shown == Shown::Tray { if (held(VK_LBUTTON) || held(VK_RBUTTON)) && !inside(&f, p) && !inside(&b, p) || held(VK_ESCAPE) { self.shut(); cx.redraw(); } return; }
                let on = self.shown == self.ui.at(self.ui.m.0, self.ui.m.1).map_or(Shown::None, |a| if let Act::Btn(i) = a { Shown::Thumbs(i) } else { Shown::None });
                self.away = if on || inside(&f, p) { 0 } else { self.away + 1 };
                if self.away >= 5 { self.shut(); }
            }
            Ev::Move(x, y) => {
                let was = self.ui.at(self.ui.m.0, self.ui.m.1);
                self.ui.m = (x, y);
                if let Some(d) = &mut self.drag {
                    if !d.on && (x - d.from).abs() > 6.0 { d.on = true; }
                    if d.on {
                        let (id, off) = (d.id, d.off);
                        self.shut();
                        let base = self.cell_of(Act::Btn(self.btns[0].id)).map_or(0.0, |c| c.x - self.btns[0].x.x);
                        let to = (((x - off - base) / self.pitch).round().max(0.0) as usize).min(self.btns.len() - 1);
                        if let Some(i) = self.btns.iter().position(|b| b.id == id) { if i != to { let b = self.btns.remove(i); self.btns.insert(to, b); } }
                        cx.redraw();
                        return;
                    }
                }
                let now = self.ui.at(x, y);
                let ic = |a: Option<Act>| if let Some(Act::Icon(i)) = a { Some(i) } else { None };
                if ic(now) != self.over { if let Some(i) = self.over { self.icon(i, Click::Leave); } if let Some(i) = ic(now) { self.icon(i, Click::Enter); } self.over = ic(now); }
                if let Some(i) = self.over { self.icon(i, Click::Over); }
                if was != now { self.hover(now, cx); cx.redraw(); }
            }
            Ev::Leave => { if test() || self.drag.as_ref().is_some_and(|d| d.on) { return; } self.ui.m = (-1.0, -1.0); if let Some(i) = self.over.take() { self.icon(i, Click::Leave); } self.hover(None, cx); cx.redraw(); }
            Ev::Down(x, y, dbl) => {
                self.ui.m = (x, y);
                let a = self.ui.at(x, y);
                self.ui.down = a;
                self.tip.hide();
                unsafe { let _ = KillTimer(Some(h), HOVER); }
                match a { Some(Act::Icon(i)) => self.icon(i, if dbl { Click::Dbl } else { Click::Down }), Some(Act::Btn(id)) => { if let Some(c) = self.cell_of(Act::Btn(id)) { self.drag = Some(Drag { id, from: x, off: x - c.x, on: false }); cx.capture(true); } } _ => {} }
                cx.redraw();
            }
            Ev::Up(x, y) => {
                let (d, n) = (self.ui.down.take(), self.ui.at(x, y));
                cx.capture(false);
                cx.redraw();
                if self.drag.take().is_some_and(|d| d.on) {
                    let was: Vec<String> = self.pins.iter().map(|p| p.name.clone()).collect();
                    let now: Vec<&String> = self.btns.iter().filter(|b| b.pin.is_some()).map(|b| &b.key).collect();
                    if was.iter().collect::<Vec<_>>() != now { self.keep(); }
                    return;
                }
                if d != n { return; }
                let Some(n) = n else { return self.shut() };
                if !matches!(n, Act::Btn(_) | Act::Chevron) { self.shut(); }
                match n {
                    Act::Start => act::start(0x10), Act::Search => act::start(0x11), Act::View => act::win_key(Some(VK_TAB)), Act::Desk => act::win_key(Some(VK_D)), Act::Sys => act::win_key(Some(VK_A)), Act::Clock => act::win_key(Some(VK_N)),
                    Act::Btn(id) => self.click(id, cx),
                    Act::Icon(i) => self.icon(i, Click::Up),
                    Act::Chevron => if self.shown == Shown::Tray { self.shut() } else { self.show_tray(h) },
                    Act::Lang => {
                        self.langs = sys::layouts();
                        let mut v: Vec<Mi> = self.langs.iter().enumerate().map(|(i, l)| mi(i as u32 + 1, &sys::lang_long(*l)).check(*l == self.lang)).collect();
                        v.extend([sep(), mi(99, "Дополнительные параметры клавиатуры")]);
                        let c = self.cell_of(Act::Lang).unwrap_or_default();
                        self.popup(Menu::Lang, v, c.x + c.w / 2.0);
                    }
                }
            }
            Ev::Middle(x, y) => match self.ui.at(x, y) { Some(Act::Btn(id)) => { self.shut(); self.launch(id, false) } Some(Act::Icon(i)) => self.icon(i, Click::Mid), _ => {} },
            Ev::RDown(x, y) => if let Some(Act::Icon(i)) = self.ui.at(x, y) { self.icon(i, Click::RDown); },
            Ev::RUp(x, y) => {
                self.ui.m = (x, y);
                match self.ui.at(x, y) {
                    Some(Act::Btn(id)) => self.task_menu(id), Some(Act::Start) => self.start_menu(), Some(Act::Icon(i)) => { self.shut(); self.icon(i, Click::RUp) }
                    Some(Act::Sys) => { let mut v = vec![mi(1, "Параметры звука").gl(0xE767), mi(2, "Микшер громкости").gl(0xE9E9), mi(3, "Параметры сети и Интернета").gl(0xE839)]; if self.bat.is_some() { v.push(mi(4, "Параметры питания").gl(0xE83E)); } self.popup(Menu::Sys, v, x); }
                    Some(Act::Clock) => self.popup(Menu::Clock, vec![mi(1, "Настроить дату и время").gl(0xE823), mi(2, "Параметры уведомлений").gl(0xEA8F)], x),
                    Some(Act::Chevron) => self.popup(Menu::Tray, vec![mi(1, "Параметры панели задач").gl(0xE713)], x),
                    _ => self.bar_menu(x),
                }
            }
            Ev::Wheel(d) => if self.ui.at(self.ui.m.0, self.ui.m.1) == Some(Act::Sys) { if !test() { let _ = self.cmd.send(sys::Cmd::Step(d * 2.0)); } },
            Ev::Modal(n) => self.chosen(n, cx),
            Ev::Theme => {
                let s = settings();
                self.langs = sys::layouts();
                if s != self.set { let d = s.dark != self.set.dark; self.set = s; self.t = theme(&self.set); if d { self.thumbs.theme(self.t.dark); self.tip.theme(self.t.dark); } self.time = sys::time(self.set.secs); } else { self.t = theme(&self.set); }
                if tray::refresh(&self.tray) || true { cx.redraw(); }
            }
            Ev::Destroy => self.restore(),
            _ => {}
        }
    }
    fn close(&mut self, _: &Ctx) -> bool { self.restore(); true }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let cmd = a.first().map_or("/run", |s| s.as_str());
    let home = std::env::var_os("RUSTWIN_HOME").is_some();
    MODE.store(if home && std::env::var_os("RUSTWIN_DESK").is_some() { 3 } else if home { 2 } else if cmd == "/try" { 1 } else { 0 }, Relaxed);
    unsafe {
        use windows::Win32::UI::HiDpi::*;
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Полная проверка — только на отдельном рабочем столе, чтобы не спрятать настоящую панель.
        if mode() == Mode::Desk && desktop() == "Default" { return; }
        if cmd == "/guard" { if let Some(p) = a.get(1).and_then(|p| p.parse().ok()) { guard::watch(p); } return; }
        if cmd == "/quit" {
            if let Ok(h) = FindWindowW(class(), None) { let _ = PostMessageW(Some(h), WM_APP + QUIT, WPARAM(0), LPARAM(0)); for _ in 0..60 { if !IsWindow(Some(h)).as_bool() { break; } Sleep(50); } }
            if !home { guard::show_original(); }
            return;
        }
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        let _m = CreateMutexW(None, true, match mode() { Mode::Real => wl!(r"Local\RustWinBar"), Mode::Try => wl!(r"Local\RustWinBarTry"), _ => wl!(r"Local\RustWinBarTest") });
        if GetLastError() == ERROR_ALREADY_EXISTS { return; }
        let late = std::thread::spawn(|| { use windows::Win32::System::Com::*; let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); let v = tasks::load_pins(); CoUninitialize(); v });
        let k = GetDpiForSystem() as f32 / 96.0;
        let p = place(k);
        let _ = std::fs::create_dir_all(dir());
        let (tasks, tray) = (tasks::Tasks::default(), tray::Tray::default());
        let (t2, y2) = (tasks.clone(), tray.clone());
        let name = if test() { "RustWinBarTest" } else { "RustWinBar" };
        let (h, _) = win::create(Opts { class: name, title: "Панель задач", size: (800.0, H), pos: Some((p.left, p.top, p.right - p.left, p.bottom - p.top, false)), icon: 1, resizable: false, caption_h: 0.0, kind: Frame::Bar }, |h| {
            let set = settings();
            let t = theme(&set);
            let sys = sys::Shared::default();
            let cmd = sys::start(h, WM_APP + SYS, sys.clone());
            
            let b = Box::new(Bar { t, ui: Ui::default(), clk: Clock::default(), tasks: t2, pins: vec![], btns: vec![], next: 0, first: true, org: Spring::new(0.0, 420.0, 1.0), pitch: PITCH, active: 0, flash: vec![], icons: Icons::new(h, WM_APP + ICONS, 2), px: Rasters::default(), tray: y2, at: vec![], sys, cmd,
                bat: sys::battery(), time: sys::time(set.secs), date: sys::date(false), lang: 0, thumbs: Pop::new(h, t, false), tip: Pop::new(h, t, true), shown: Shown::None, away: 0, tip_for: None, over: None, drag: None, menu: Menu::None, open: None, docs: vec![], langs: sys::layouts(), full: false, guard: None, born: std::time::Instant::now(), late: Some(late), set });
            b
        });
        tasks::watch(h, tasks.clone());
        // Панель сначала рисуется целиком и только потом закрывает собой прежнюю.
        for _ in 0..40 { if !tasks.lock().unwrap().wins.is_empty() { break; } Sleep(10); }
        SendMessageW(h, WM_APP + TASKS, None, None);
        win::popup_show(h, p.left, p.top, p.right - p.left, p.bottom - p.top, 0, None);
        if real() { tray::host(h, tray, tasks); }
        SendMessageW(h, WM_TIMER, Some(WPARAM(TICK)), None);
        win::pump();
        // Окно-посредник исчезает раньше, чем закроется процесс.
        Sleep(150);
    }
}
unsafe fn desktop() -> String {
    use windows::Win32::System::StationsAndDesktops::*;
    let Ok(d) = GetThreadDesktop(GetCurrentThreadId()) else { return "Default".into() };
    let mut b = [0u16; 128];
    let _ = GetUserObjectInformationW(HANDLE(d.0), UOI_NAME, Some(b.as_mut_ptr() as _), 256, None);
    from_w(&b)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(s: &str) -> Vec<String> { s.split_whitespace().map(String::from).collect() }
    #[test] fn button_order() {
        assert_eq!(arrange(&[], &v("a b c"), &v("x b")), v("a b c x"));
        assert_eq!(arrange(&v("b x a"), &v("a b"), &v("x y")), v("b x a y"), "порядок пользователя сохраняется");
        assert_eq!(arrange(&v("a b c x"), &v("a c"), &v("x")), v("a c x"), "закрытое незакреплённое исчезает");
        assert_eq!(arrange(&v("a c x"), &v("a b c"), &v("x")), v("a b c x"), "новое закреплённое встаёт за соседом");
    }
    #[test] fn middle_part() {
        assert_eq!(middle(1536.0, 1250.0, 88.0, 5, false), ((1536.0 - 308.0) / 2.0, 44.0));
        assert_eq!(middle(1536.0, 1250.0, 88.0, 5, true).0, 0.0);
        let (x, p) = middle(1000.0, 700.0, 88.0, 12, false);
        assert!(p == 44.0 && x + 88.0 + 12.0 * p <= 692.1, "сдвигается влево от значков");
        let (x, p) = middle(1000.0, 700.0, 88.0, 30, false);
        assert!(p < 44.0 && x >= 0.0 && x + 88.0 + 30.0 * p <= 692.1, "кнопки сжимаются");
    }
    #[test] fn long_names() { assert_eq!(short("коротко", 20), "коротко"); assert_eq!(short("очень длинное имя", 8), "очень д…"); }
}
