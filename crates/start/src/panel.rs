//! Окно «Пуска» и поиска: одна панель, два вида.
use crate::apps::{self, App, CATS};
use crate::files::{File, Finder};
use crate::flyout::{self, Body, Item, Sh};
use crate::icons::Icons;
use crate::launch::{self, Power};
use crate::search::{self, Found, Results, What, TABS};
use crate::settings::Setting;
use crate::store::{self, Store};
use std::collections::HashMap;
use std::sync::mpsc;
use windows::core::w as wl;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::edit::{shift, Edit};
use wingfx::reg::Key;
use wingfx::win::{popup_hide, popup_show, scale, Ctx, Ev, Hit, Modal};
use wingfx::*;

const START_W: f32 = 642.4;
const SEARCH_W: f32 = 776.0;
const HIGH: f32 = 726.4;
const TOP: f32 = 64.8;
const FOOT: f32 = 64.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Start, Search }
#[derive(Clone, Copy, PartialEq, Debug)]
enum Ent { App(usize), Folder(usize) }
#[derive(Clone, Copy, PartialEq, Debug)]
enum Verb { Open, Admin, Reveal, Pin, Unpin, First, Remove, CopyPath }
#[derive(Clone, PartialEq, Debug)]
enum Act { None, Shade, Box, Ent(u8, Ent), Cat(usize), More, View, Letters, Letter(char), User, Power, Tab(u8), Hit(usize), Pick(usize), Verb(Verb), Uri(&'static str, &'static str) }
impl Act {
    /// Раздел окна, между которыми ходит Tab.
    fn zone(&self) -> u32 { match self { Act::Ent(z, _) => 10 + *z as u32, Act::Cat(_) | Act::Letters => 14, Act::Letter(_) => 3, Act::More => 2, Act::View => 13, Act::User => 90, Act::Power => 91, Act::Tab(_) => 20, Act::Hit(_) | Act::Pick(_) => 21, Act::Verb(_) => 22, Act::Uri(u, _) => if u.len() % 2 == 0 { 23 } else { 23 }, _ => 0 } }
}
struct Node { r: R, act: Act, scroll: bool }
#[derive(Clone, PartialEq, Debug)]
enum Over { Cat(usize), Folder(usize), Letters }
enum Menu { None, Power(Vec<Power>), View, User, Verbs(What, Vec<Verb>) }
enum Data { Apps(Vec<App>, u64), Sets(Vec<Setting>), Pins(Vec<String>, u64), Files(u64, Vec<File>, Option<String>) }
type After = Box<dyn FnOnce(HWND)>;

#[derive(Default)]
struct Scroll { at: f32, to: f32, max: f32, last: Option<std::time::Instant> }
impl Scroll {
    fn by(&mut self, d: f32) { self.to = (self.to + d).clamp(0.0, self.max); }
    /// `true`, пока движется.
    fn step(&mut self) -> bool {
        self.to = self.to.clamp(0.0, self.max);
        let n = std::time::Instant::now();
        let dt = self.last.replace(n).map_or(0.008, |l| (n - l).as_secs_f32().min(0.05));
        self.at += (self.to - self.at) * (1.0 - (-dt * 20.0).exp());
        if (self.to - self.at).abs() < 0.4 { self.at = self.to; self.last = None; false } else { true }
    }
}

pub struct Panel {
    hwnd: HWND, fly: HWND, sh: Sh, t: Theme, mode: Mode, open: bool,
    tx: mpsc::Sender<Data>, rx: mpsc::Receiver<Data>, finder: Finder, icons: Icons,
    store: Store, apps: Vec<App>, stamp: u64, busy: bool, sets: Vec<Setting>, user: (String, Option<String>),
    pins: Vec<usize>, rec: Vec<usize>, folders: Vec<(String, Vec<usize>)>, cats: Vec<(usize, Vec<Ent>)>, all: Vec<Ent>,
    view: u32, more: bool, over: Vec<Over>, scroll: Scroll, over_scroll: Scroll, res_scroll: Scroll, letters: HashMap<char, f32>,
    nodes: Vec<Node>, hot: Option<Act>, down: Option<Act>, sel: Option<Act>, mouse: (f32, f32),
    edit: Edit, tab: u8, gen: u64, files: Vec<File>, cmd: Option<String>, ready: bool, res: Results, pick: usize,
    menu: Menu, pend: Option<(Body, f32, f32, bool)>, after: Vec<After>,
}
const START_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Start";

impl Panel {
    pub fn new(h: HWND) -> Panel {
        let (tx, rx) = mpsc::channel();
        let (t2, raw) = (tx.clone(), h.0 as isize);
        let finder = Finder::new(move |g, v, c| { let _ = t2.send(Data::Files(g, v, c)); ping(raw); });
        let mut store = Store::load();
        if launch::test() { store.used.clear(); }
        let (apps, stamp) = apps::load_cache().unwrap_or_default();
        let mut p = Panel {
            hwnd: h, fly: HWND::default(), sh: Default::default(), t: crate::theme(), mode: Mode::Start, open: false,
            tx, rx, finder, icons: Icons::new(h, WM_APP + 2, 3), store, apps, stamp, busy: false, sets: vec![], user: launch::user(),
            pins: vec![], rec: vec![], folders: vec![], cats: vec![], all: vec![],
            view: Key::open(HKEY_CURRENT_USER, START_KEY).and_then(|k| k.u32("AllAppsViewMode")).unwrap_or(0).min(2), more: false, over: vec![], scroll: Default::default(), over_scroll: Default::default(), res_scroll: Default::default(), letters: HashMap::new(),
            nodes: vec![], hot: None, down: None, sel: None, mouse: (-1.0, -1.0),
            edit: Edit::default(), tab: 0, gen: 0, files: vec![], cmd: None, ready: true, res: Results::default(), pick: 0,
            menu: Menu::None, pend: None, after: vec![],
        };
        p.arrange();
        p.refresh();
        let (tx, raw) = (p.tx.clone(), h.0 as isize);
        std::thread::spawn(move || {
            unsafe { use windows::Win32::System::Threading::*; let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); }
            let _ = tx.send(Data::Sets(crate::settings::load()));
            ping(raw);
        });
        p
    }
    pub fn link(&mut self, fly: HWND, sh: Sh) { self.fly = fly; self.sh = sh; }
    /// В фоне сверяет список программ и закреплённое с Windows.
    fn refresh(&mut self) {
        if std::mem::replace(&mut self.busy, true) { return; }
        let (tx, raw, old, st) = (self.tx.clone(), self.hwnd.0 as isize, self.stamp, self.store.clone());
        std::thread::spawn(move || {
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
            if !st.own_pins {
                let s = apps::win_pins_stamp();
                if s != st.pins_stamp || st.pins.is_empty() { if let Some(v) = apps::win_pins() { let _ = tx.send(Data::Pins(v, s)); ping(raw); } }
            }
            let s = apps::stamp();
            let v = if s != old { apps::scan(&st) } else { vec![] };
            if !v.is_empty() && !launch::test() { apps::save_cache(&v, s); }
            let _ = tx.send(Data::Apps(v, s));
            ping(raw);
        });
    }
    /// Раскладывает программы по спискам.
    fn arrange(&mut self) {
        self.sel = None; self.hot = None; self.over.clear();
        let a = &self.apps;
        let at = |id: &str| a.iter().position(|x| x.id.eq_ignore_ascii_case(id)).or_else(|| {
            // Windows хранит прежний путь ярлыка, а он мог переехать между меню пользователя и общим.
            let n = id.rsplit('\\').next()?.to_lowercase();
            id.contains('\\').then(|| a.iter().position(|x| x.id.to_lowercase().ends_with(&format!("\\{n}")))).flatten()
        });
        self.pins = self.store.pins.iter().filter_map(|p| at(p)).collect();
        let now = store::now();
        self.rec = apps::recent(a, now).iter().take(4).filter_map(|r| at(&r.id)).collect();
        self.folders.clear();
        self.all.clear();
        for (i, x) in a.iter().enumerate().filter(|x| !x.1.hidden) {
            match &x.folder {
                None => self.all.push(Ent::App(i)),
                Some(f) => match self.folders.iter().position(|y| y.0 == *f) {
                    Some(n) => self.folders[n].1.push(i),
                    None => { self.folders.push((f.clone(), vec![i])); self.all.push(Ent::Folder(self.folders.len() - 1)); }
                },
            }
        }
        let fs = &self.folders;
        let cat = |e: &Ent| match e { Ent::App(i) => a[*i].cat, Ent::Folder(f) => {
            let mut n = [0; CATS.len()];
            for i in &fs[*f].1 { n[a[*i].cat] += 1; }
            (0..CATS.len()).max_by_key(|c| (n[*c], std::cmp::Reverse(*c))).unwrap_or(0)
        } };
        self.all.sort_by_cached_key(|e| apps::order(match e { Ent::App(i) => &a[*i].name, Ent::Folder(f) => &fs[*f].0 }));
        self.cats = (0..CATS.len()).map(|c| (c, self.all.iter().filter(|e| cat(e) == c).copied().collect::<Vec<_>>())).filter(|c| !c.1.is_empty()).collect();
    }
    fn name(&self, e: Ent) -> &str { match e { Ent::App(i) => &self.apps[i].name, Ent::Folder(f) => &self.folders[f].0 } }

    // ---- показать и спрятать ----
    fn place(&self) -> (i32, i32, i32, i32, Option<HWND>) {
        unsafe {
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut mi);
            // Панель задач на Rust стоит на месте обычной; выезжать надо из-под неё.
            let bar = FindWindowW(wl!("RustWinBar"), None).ok().filter(|h| IsWindowVisible(*h).as_bool());
            let (tray, mut tr) = (bar.or_else(|| FindWindowW(wl!("Shell_TrayWnd"), None).ok()), RECT::default());
            if let Some(t) = tray { let _ = GetWindowRect(t, &mut tr); }
            let s = scale(self.hwnd);
            let k = |v: f32| (v * s).round() as i32;
            // При автоскрытии панель задач в рабочую область не входит, а место под неё нужно.
            let bottom = mi.rcWork.bottom.min(mi.rcMonitor.bottom - (tr.bottom - tr.top)) - k(12.0);
            let h = k(HIGH).min(bottom - mi.rcWork.top - k(12.0));
            let cw = k(if self.mode == Mode::Start { START_W } else { SEARCH_W });
            let left = Key::open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced").and_then(|k| k.u32("TaskbarAl")) == Some(0);
            let x = if left { mi.rcWork.left + k(12.0) } else { mi.rcWork.left + (mi.rcWork.right - mi.rcWork.left - cw) / 2 };
            (x, bottom - h, cw, h, tray)
        }
    }
    fn show(&mut self, m: Mode) {
        self.mode = m;
        self.open = true;
        self.more = false;
        self.edit.set("");
        self.edit.focus = true;
        self.query();
        self.tab = 0;
        self.over.clear();
        self.scroll = Default::default();
        self.sel = None; self.hot = None; self.down = None;
        self.mouse = (-1.0, -1.0);
        self.icons.forget();
        self.refresh();
        let (x, y, w, h, tray) = self.place();
        let slide = (48.0 * scale(self.hwnd)) as i32;
        self.after.push(Box::new(move |me| { popup_show(me, x, y, w, h, slide, tray); if !launch::test() { crate::front(me); } }));
    }
    fn hide(&mut self) {
        if !std::mem::replace(&mut self.open, false) { return; }
        self.menu = Menu::None;
        let f = self.fly;
        self.after.push(Box::new(move |me| {
            popup_hide(f); popup_hide(me);
            // Пробный запуск не остаётся в фоне: даём запущенной программе открыться и выходим.
            if launch::trial() { let h = me.0 as isize; std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_secs(3)); done(h); }); }
        }));
    }
    fn switch(&mut self, m: Mode) {
        if self.mode == m { return; }
        self.mode = m;
        self.sel = None; self.over.clear();
        self.res_scroll = Default::default();
        let (x, y, w, h, _) = self.place();
        self.after.push(Box::new(move |me| unsafe { let _ = SetWindowPos(me, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE); }));
    }
    fn close_menu(&mut self) -> bool {
        if matches!(self.menu, Menu::None) { return false; }
        self.menu = Menu::None;
        let f = self.fly;
        self.after.push(Box::new(move |_| popup_hide(f)));
        true
    }
    /// Меню откроется после следующей отрисовки: там известна ширина текста.
    fn pop(&mut self, m: Menu, x: f32, y: f32, up: bool, cx: &Ctx) {
        let it = |glyph, text: &str| Item { glyph, text: text.into(), check: false };
        let b = match &m {
            Menu::None => return,
            Menu::Power(v) => Body::List(v.iter().map(|p| match p { Power::Lock => it(0xE72E, "Блокировка"), Power::Sleep => it(0xE708, "Спящий режим"), Power::Hibernate => it(0xE823, "Гибернация"), Power::Off => it(0xE7E8, "Завершение работы"), Power::Restart => it(0xE777, "Перезагрузка"), Power::SignOut => it(0xF3B1, "Выход") }).collect()),
            Menu::View => Body::List(["Категория", "Сетка", "Список"].iter().enumerate().map(|(i, t)| Item { glyph: 0, text: t.to_string(), check: self.view == i as u32 }).collect()),
            Menu::User => Body::User(self.user.0.clone(), self.user.1.clone()),
            Menu::Verbs(w, v) => Body::List(v.iter().map(|v| { let l = label(*v, w); it(l.0, l.1) }).collect()),
        };
        self.menu = m;
        self.pend = Some((b, x, y, up));
        cx.redraw();
    }

    // ---- действия ----
    fn verbs(&self, w: &What, menu: bool) -> Vec<Verb> {
        let mut v = vec![Verb::Open];
        match w {
            What::App(i) => {
                let a = &self.apps[*i];
                let exe = a.target.to_lowercase().ends_with(".exe");
                if menu { v.clear(); }
                if menu && self.store.pinned(&a.id) && self.pins.first() != Some(i) { v.push(Verb::First); }
                if exe || a.packaged() && !a.system { v.push(Verb::Admin); }
                if !a.packaged() { v.push(Verb::Reveal); }
                v.push(if self.store.pinned(&a.id) { Verb::Unpin } else { Verb::Pin });
                if !a.system && !a.hidden { v.push(Verb::Remove); }
            }
            What::File(_) => v.extend([Verb::Reveal, Verb::CopyPath]),
            What::Cmd(c) => if !c.contains("://") && !c.contains(":\\") { v.push(Verb::Admin); },
            What::Set(_) => {}
        }
        v
    }
    fn verb(&mut self, w: &What, v: Verb) {
        match (v, w) {
            (Verb::Open | Verb::Admin, What::App(i)) => {
                let a = &self.apps[*i];
                launch::app(a, v == Verb::Admin);
                if !launch::test() { let id = a.id.clone(); self.store.launched(&id); }
                self.apps[*i].count += 1;
                self.apps[*i].fresh = false;
            }
            (Verb::Open | Verb::Admin, What::Cmd(c)) => launch::command(c, v == Verb::Admin),
            (Verb::Open, What::Set(i)) => launch::setting(&self.sets[*i].go),
            (Verb::Open, What::File(f)) => launch::path(&f.path, false),
            (Verb::Reveal, What::App(i)) => launch::reveal(&self.apps[*i].id),
            (Verb::Reveal, What::File(f)) => launch::reveal(&f.path),
            (Verb::CopyPath, What::File(f)) => edit::clip_set(&f.path),
            (Verb::Remove, _) => launch::path("ms-settings:appsfeatures", false),
            (Verb::Pin | Verb::Unpin | Verb::First, What::App(i)) => {
                let id = self.apps[*i].id.clone();
                // Список Windows мог хранить этот же ярлык под другим путём.
                self.store.pins = self.pins.iter().map(|p| self.apps[*p].id.clone()).collect();
                if v == Verb::First { self.store.pin_first(&id) } else { self.store.pin(&id, v == Verb::Pin) }
                let o = std::mem::take(&mut self.over);
                self.arrange();
                self.over = o;
                return;
            }
            _ => return,
        }
        self.hide();
    }
    fn power_menu(&mut self, cx: &Ctx) { let v = launch::power_items(); self.pop(Menu::Power(v), 569.6, HIGH - 58.4, true, cx); }
    fn view_menu(&mut self, cx: &Ctx) { if let Some(r) = self.nodes.iter().find(|n| n.act == Act::View).map(|n| n.r) { self.pop(Menu::View, r.right() - 62.4, r.bottom() + 2.0, false, cx); } }
    fn act(&mut self, a: Act, cx: &Ctx) {
        match a {
            Act::None => {}
            Act::Shade => { self.over.pop(); self.sel = None; }
            Act::Box => { self.sel = None; self.over.clear(); }
            Act::Ent(_, Ent::App(i)) => self.verb(&What::App(i), Verb::Open),
            Act::Ent(_, Ent::Folder(f)) => self.push(Over::Folder(f)),
            Act::Cat(c) => self.push(Over::Cat(c)),
            Act::Letters => self.push(Over::Letters),
            Act::Letter(c) => { self.over.clear(); self.sel = None; if let Some(y) = self.letters.get(&c) { self.scroll.to = (y - TOP - 24.0).max(0.0); } }
            Act::More => self.more = !self.more,
            Act::View => self.view_menu(cx),
            Act::User => self.pop(Menu::User, 16.0 + 181.2, HIGH - 58.4, true, cx),
            Act::Power => self.power_menu(cx),
            Act::Tab(t) => { self.tab = t; self.build(); }
            Act::Hit(i) => { if let Some(f) = self.res.flat().get(i).map(|f| f.what.clone()) { self.verb(&f, Verb::Open); } }
            Act::Pick(i) => self.pick = i,
            Act::Verb(v) => { if let Some(f) = self.res.flat().get(self.pick).map(|f| f.what.clone()) { self.verb(&f, v); } }
            Act::Uri(u, _) => { launch::path(u, false); self.hide(); }
        }
        cx.redraw();
    }
    fn push(&mut self, o: Over) { self.over.push(o); self.over_scroll = Default::default(); self.sel = None; self.hot = None; }
    fn picked(&mut self, i: usize, cx: &Ctx) {
        match std::mem::replace(&mut self.menu, Menu::None) {
            Menu::None => {}
            Menu::Power(v) => if let Some(p) = v.get(i) { self.hide(); launch::power(*p); },
            Menu::View => {
                self.view = i as u32;
                self.sel = None;
                if !launch::test() { if let Ok(k) = Key::create(HKEY_CURRENT_USER, START_KEY, KEY_SET_VALUE) { k.set_u32("AllAppsViewMode", self.view); } }
            }
            Menu::User => { self.hide(); if i == 0 { launch::power(Power::SignOut) } else { launch::path("ms-settings:yourinfo", false) } }
            Menu::Verbs(w, v) => if let Some(v) = v.get(i) { self.verb(&w, *v); },
        }
        cx.redraw();
    }
    fn what(&self, a: &Act) -> Option<What> {
        match a { Act::Ent(_, Ent::App(i)) => Some(What::App(*i)), Act::Hit(i) | Act::Pick(i) => self.res.flat().get(*i).map(|f| f.what.clone()), _ => None }
    }

    // ---- поиск ----
    fn query(&mut self) {
        let q = self.edit.text();
        self.gen = self.finder.ask(&q);
        self.ready = q.trim().chars().count() < 2;
        self.cmd = None;
        // Прошлые файлы оставляем, если они подходят и к новому запросу: список не мигает.
        let l = q.trim().to_lowercase();
        self.files.retain(|f| search::score(&f.name.to_lowercase(), &l) > 0);
        self.build();
    }
    fn build(&mut self) {
        self.res = search::build(&self.edit.text(), self.tab, &self.apps, &self.sets, &self.files, self.cmd.as_deref());
        self.pick = 0;
        self.sel = None;
        self.res_scroll.to = 0.0;
    }
    fn enter(&mut self, cx: &Ctx) {
        if self.edit.is_empty() { return; }
        if !self.ready { self.cmd = launch::in_path(&self.edit.text()); let p = self.pick; self.build(); self.pick = p.min(self.res.flat().len().saturating_sub(1)); }
        let adm = edit::ctrl() && shift();
        if let Some(f) = self.res.flat().get(self.pick).map(|f| f.what.clone()) { self.verb(&f, if adm { Verb::Admin } else { Verb::Open }); }
        cx.redraw();
    }

    // ---- клавиатура ----
    fn first(&self) -> usize { self.nodes.iter().rposition(|n| n.act == Act::Shade).map_or(0, |i| i + 1) }
    fn step(&mut self, k: VIRTUAL_KEY) {
        let lo = self.first();
        let ns: Vec<&Node> = self.nodes[lo..].iter().filter(|n| !matches!(n.act, Act::None | Act::Shade)).collect();
        let Some(cur) = self.sel.as_ref().and_then(|s| ns.iter().find(|n| n.act == *s)) else {
            self.sel = ns.iter().find(|n| n.act != Act::Box).map(|n| n.act.clone());
            return;
        };
        let c = |r: &R| (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let (x, y) = c(&cur.r);
        let best = ns.iter().filter_map(|n| {
            let (nx, ny) = c(&n.r);
            let (dx, dy) = (nx - x, ny - y);
            let v = match k { VK_LEFT => (-dx, dy.abs(), dy.abs() < 24.0), VK_RIGHT => (dx, dy.abs(), dy.abs() < 24.0), VK_UP => (-dy, dx.abs(), true), _ => (dy, dx.abs(), true) };
            (v.0 > 6.0 && v.2).then_some((v.0 * 4.0 + v.1, n))
        }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|b| b.1.act.clone());
        if let Some(b) = best { self.sel = Some(b).filter(|b| *b != Act::Box); }
    }
    fn tabkey(&mut self, back: bool) {
        let lo = self.first();
        let mut z: Vec<(u32, Act)> = vec![];
        for n in &self.nodes[lo..] { if matches!(n.act, Act::None | Act::Shade) { continue; } if !z.iter().any(|x| x.0 == n.act.zone()) { z.push((n.act.zone(), n.act.clone())); } }
        if z.is_empty() { return; }
        let c = self.sel.as_ref().map_or(0, |s| s.zone());
        let i = z.iter().position(|x| x.0 == c).unwrap_or(0);
        let n = z[(i + if back { z.len() - 1 } else { 1 }) % z.len()].1.clone();
        self.sel = Some(n).filter(|n| *n != Act::Box);
    }
    fn reveal_sel(&mut self) {
        let Some(n) = self.sel.as_ref().and_then(|s| self.nodes.iter().rfind(|n| n.act == *s)).filter(|n| n.scroll) else { return };
        let over = !self.over.is_empty();
        let (top, bot) = if over { (OVER.y + 90.0, OVER.bottom() - 8.0) } else { (TOP + 8.0, HIGH - FOOT - 8.0) };
        let d = if n.r.y < top { n.r.y - top } else if n.r.bottom() > bot { n.r.bottom() - bot } else { 0.0 };
        if over { self.over_scroll.by(d) } else { self.scroll.by(d) }
    }
    fn key(&mut self, k: u32, cx: &Ctx) {
        let v = VIRTUAL_KEY(k as u16);
        if !matches!(self.menu, Menu::None) {
            let (n, hot) = { let s = self.sh.borrow(); (flyout::count(&s.body), s.hot) };
            match v {
                VK_ESCAPE => { self.close_menu(); }
                VK_UP | VK_DOWN if n > 0 => {
                    self.sh.borrow_mut().hot = Some(match (hot, v == VK_DOWN) { (None, true) => 0, (None, _) => n - 1, (Some(h), true) => (h + 1) % n, (Some(h), _) => (h + n - 1) % n });
                    unsafe { let _ = InvalidateRect(Some(self.fly), None, false); }
                }
                VK_RETURN | VK_SPACE => if let Some(h) = hot { let f = self.fly; self.after.push(Box::new(move |_| popup_hide(f))); self.picked(h, cx); },
                _ => {}
            }
            return;
        }
        match v {
            VK_ESCAPE => if self.over.pop().is_some() { self.sel = None; } else if self.mode == Mode::Search && !self.edit.is_empty() { self.edit.set(""); self.query(); } else { self.hide(); },
            VK_TAB => { self.tabkey(shift()); self.reveal_sel(); }
            VK_APPS => if let Some(s) = self.sel.clone().or((self.mode == Mode::Search).then_some(Act::Hit(self.pick))) { if let Some(r) = self.nodes.iter().rfind(|n| n.act == s).map(|n| n.r) { self.context(&s, r.x + r.w / 2.0, r.y + r.h / 2.0, cx); } },
            VK_F10 if shift() => return self.key(VK_APPS.0 as u32, cx),
            VK_RETURN => if let Some(s) = self.sel.clone() { self.act(s, cx) } else if self.mode == Mode::Search { self.enter(cx) },
            VK_UP | VK_DOWN if self.mode == Mode::Search && !self.edit.is_empty() && !matches!(self.sel, Some(Act::Verb(_) | Act::Tab(_))) => {
                let n = self.res.flat().len();
                if n > 0 { self.pick = if v == VK_DOWN { (self.pick + 1).min(n - 1) } else { self.pick.saturating_sub(1) }; }
                if let Some(r) = self.nodes.iter().find(|n| n.act == Act::Hit(self.pick)).map(|n| n.r) { self.res_scroll.by(if self.pick == 0 { -1e6 } else if r.y < 112.0 { r.y - 112.0 } else if r.bottom() > HIGH - 12.0 { r.bottom() - HIGH + 12.0 } else { 0.0 }); }
            }
            VK_UP | VK_DOWN => { self.step(v); self.reveal_sel(); }
            VK_LEFT | VK_RIGHT if self.sel.is_some() => { self.step(v); self.reveal_sel(); }
            VK_PRIOR | VK_NEXT | VK_HOME | VK_END if self.mode == Mode::Start && self.edit.is_empty() => {
                let d = match v { VK_PRIOR => -500.0, VK_NEXT => 500.0, VK_HOME => -1e6, _ => 1e6 };
                if self.over.is_empty() { self.scroll.by(d) } else { self.over_scroll.by(d) }
            }
            VK_SPACE if self.sel.is_some() => {}
            _ => match self.edit.key(k) { Some(true) => { if self.mode == Mode::Start && !self.edit.is_empty() { self.switch(Mode::Search); } self.query(); } Some(false) => self.sel = None, None => {} },
        }
        cx.redraw();
    }
    fn context(&mut self, a: &Act, x: f32, y: f32, cx: &Ctx) {
        if let Some(w) = self.what(a) { let v = self.verbs(&w, true); if !v.is_empty() { self.pop(Menu::Verbs(w, v), x + 1e4, y, false, cx); } }
    }
    fn at(&self, x: f32, y: f32) -> Option<Act> {
        let over = !self.over.is_empty();
        self.nodes.iter().rfind(|n| n.r.has(x, y) && (!n.scroll || if over { y >= OVER.y && y < OVER.bottom() } else if self.mode == Mode::Start { y >= TOP && y < HIGH - FOOT } else { y > 104.0 })).map(|n| n.act.clone()).filter(|a| *a != Act::None)
    }
    fn data(&mut self) {
        while let Ok(d) = self.rx.try_recv() {
            match d {
                Data::Apps(v, s) => {
                    self.busy = false;
                    self.stamp = s;
                    if v.is_empty() { continue; }
                    self.apps = v;
                    self.icons.forget();
                }
                Data::Pins(v, s) => { self.store.pins = v; self.store.pins_stamp = s; if !launch::test() { self.store.save(); } }
                Data::Sets(v) => { self.sets = v; if self.open { let p = self.pick; self.build(); self.pick = p; } continue; }
                Data::Files(g, v, c) => { if g == self.gen { self.files = v; self.cmd = c; self.ready = true; let p = self.pick; self.build(); self.pick = p.min(self.res.flat().len().saturating_sub(1)); } continue; }
            }
            self.close_menu();
            self.arrange();
            self.build();
            // Значки первого экрана готовим заранее, пока окно закрыто.
            let s = scale(self.hwnd);
            let v: Vec<String> = self.pins.iter().chain(&self.rec).copied().chain(self.cats.iter().flat_map(|c| c.1.iter().take(3)).filter_map(|e| if let Ent::App(i) = e { Some(*i) } else { None })).map(|i| self.apps[i].shell_name()).collect();
            self.icons.warm(v.into_iter(), (32.0 * s).round() as u32);
        }
    }

    // ---- рисование ----
    fn node(&mut self, r: R, act: Act, scroll: bool) { self.nodes.push(Node { r, act, scroll }); }
    fn back(&self, g: &Gfx, a: R, act: &Act, rad: f32) {
        if self.down.as_ref() == Some(act) && self.hot.as_ref() == Some(act) { g.round(a, rad, self.t.press); } else if self.hot.as_ref() == Some(act) { g.round(a, rad, self.t.hover); }
        if self.sel.as_ref() == Some(act) { g.stroke(a.inset(1.0, 1.0), rad, self.t.text, 2.0); }
    }
    fn mini(&mut self, g: &mut Gfx, v: &[Ent], x: f32, y: f32) {
        for (i, e) in v.iter().take(4).enumerate() {
            let (mx, my) = (x - 9.2 + (i % 2) as f32 * 18.4, y - 9.2 + (i / 2) as f32 * 18.4);
            match e { Ent::App(a) => { let n = self.apps[*a].shell_name(); self.icons.draw(g, &n, mx, my, 16.0); } Ent::Folder(_) => { self.icons.draw(g, "shell:::{1f3427c8-5c10-4210-aa03-2ee45287d668}", mx, my, 16.0); } }
        }
    }
    fn icon(&mut self, g: &mut Gfx, e: Ent, x: f32, y: f32, sz: f32, tile: bool) {
        match e {
            Ent::App(i) => { let n = self.apps[i].shell_name(); self.icons.draw(g, &n, x, y, sz); }
            Ent::Folder(f) if tile => {
                g.round(r(x - 19.2, y - 19.2, 38.4, 38.4), 4.0, self.t.ctl);
                let v: Vec<Ent> = self.folders[f].1.iter().take(4).map(|i| Ent::App(*i)).collect();
                self.mini(g, &v, x, y);
            }
            Ent::Folder(_) => { let d = crate::folder_icon(); self.icons.draw(g, d, x, y, sz); }
        }
    }
    fn tag(&self, e: Ent) -> Option<(&'static str, u32)> {
        let Ent::App(i) = e else { return None };
        if self.apps[i].system { Some(("Система", self.t.text2)) } else if self.apps[i].fresh { Some(("Новое", crate::link(&self.t))) } else { None }
    }
    /// Плитка сетки: значок и подпись; (x, y) — центр значка.
    fn tile(&mut self, g: &mut Gfx, z: u8, e: Ent, x: f32, y: f32, tag: bool, tile: bool) {
        let a = r(x - 48.0, y - 32.0, 96.0, 84.0);
        let act = Act::Ent(z, e);
        self.node(a, act.clone(), true);
        let (lo, hi) = if self.over.is_empty() { (TOP, HIGH - FOOT) } else { (OVER.y, OVER.bottom()) };
        if a.bottom() < lo || a.y > hi { return; }
        self.back(g, a.inset(2.0, 0.0), &act, 4.0);
        self.icon(g, e, x, y, 32.0, tile);
        let n = self.name(e).to_string();
        let t = if tag { self.tag(e) } else { None };
        g.label(&n, r(x - 44.0, y + 20.8, 88.0, 32.0), ui(12.0), if t.is_some() { 1 } else { 2 }, self.t.text);
        if let Some((s, c)) = t { g.text(s, r(x - 44.0, y + 36.8, 88.0, 16.0), ui(12.0), Al::C, c); }
    }
    fn search_box(&mut self, g: &mut Gfx) {
        let t = self.t;
        let a = r(32.8, 16.8, g.w - 65.6, 32.0);
        let f = self.over.is_empty() && self.sel.is_none();
        self.node(a, Act::Box, false);
        g.round(a, 16.0, if t.dark { if f { 0xFF1F1F1F } else { 0xFF2E2E2E } } else if f { 0xFFFFFFFF } else { 0xB3FFFFFF });
        g.stroke(a, 16.0, if t.dark { if f { 0xFF313131 } else { 0xFF363636 } } else { 0x1A000000 }, 1.0);
        magnifier(g, 56.0, 32.4, if f { None } else { Some(t.text) });
        self.edit.focus = f;
        let hint = if self.mode == Mode::Start || !self.edit.is_empty() { "Поиск приложений, параметров и документов" } else { "" };
        self.edit.paint(g, r(76.8, 16.8, a.w - 60.0, 32.0), ui(14.0), t.text, hint, if f { t.text2 } else { t.text }, t.accent_base);
    }
    fn paint_start(&mut self, g: &mut Gfx) {
        let t = self.t;
        let dim = if t.dark { 0x2B000000 } else { 0x0A000000 };
        let foot = g.h - FOOT;
        g.fill(r(0.0, 0.0, g.w, TOP - g.px1()), dim);
        g.hline(0.0, TOP - g.px1(), g.w, if t.dark { 0x40000000 } else { 0x14000000 });
        g.fill(r(0.0, foot, g.w, FOOT), dim);
        g.hline(0.0, foot - g.px1(), g.w, if t.dark { 0x40000000 } else { 0x14000000 });
        self.search_box(g);
        g.clip(r(0.0, TOP, g.w, foot - TOP));
        let top = -self.scroll.at;
        let head = ui(14.0).w(600);
        let mut y = 105.6 + top;
        g.text("Закреплено", r(64.0, y - 12.0, 300.0, 24.0), head, Al::L, t.text);
        if self.pins.len() > 12 { self.link_right(g, y, if self.more { "Свернуть" } else { "Показать все" }, if self.more { 0xE70E } else { 0xE70D }, Act::More); }
        let n = if self.more { self.pins.len() } else { self.pins.len().min(12) };
        for i in 0..n { let e = Ent::App(self.pins[i]); self.tile(g, 0, e, 80.8 + (i % 6) as f32 * 96.0, y + 51.2 + (i / 6) as f32 * 84.0, false, false); }
        y += 72.0 + 84.0 * n.div_ceil(6).max(1) as f32;
        if n == 0 { g.text("Закрепите программу через её меню — она появится здесь.", r(64.0, y - 100.0, 500.0, 24.0), ui(12.0), Al::L, t.text2); }
        if !self.rec.is_empty() {
            g.text("Рекомендуем", r(64.0, y - 12.0, 300.0, 24.0), head, Al::L, t.text);
            for i in 0..self.rec.len() {
                let (e, x, c) = (Ent::App(self.rec[i]), 52.8 + (i % 2) as f32 * 288.0, y + 52.0 + (i / 2) as f32 * 56.0);
                let (a, act) = (r(x, c - 26.0, 276.0, 52.0), Act::Ent(1, e));
                self.node(a, act.clone(), true);
                self.back(g, a, &act, 4.0);
                self.icon(g, e, x + 28.0, c, 32.0, false);
                let s = self.name(e).to_string();
                g.text(&s, r(x + 56.0, c - 16.0, 212.0, 16.0), ui(12.0), Al::L, t.text);
                g.text("Недавно добавленные", r(x + 56.0, c, 212.0, 16.0), ui(12.0), Al::L, t.text2);
            }
            y += 52.0 + 56.0 * (self.rec.len().div_ceil(2) - 1) as f32 + 76.0;
        }
        g.text("Все", r(64.0, y - 12.0, 200.0, 24.0), head, Al::L, t.text);
        self.link_right(g, y, ["Вид: Категория", "Вид: Сетка", "Вид: Список"][self.view as usize], 0xE70D, Act::View);
        let end = match self.view { 0 => self.paint_cats(g, y + 24.0), v => self.paint_all(g, y + 44.0, v == 2) };
        self.scroll.max = (end - top - foot + 16.0).max(0.0);
        g.unclip();
        if self.scroll.max > 0.0 {
            let (h, all) = (foot - TOP - 16.0, foot - TOP + self.scroll.max);
            let bar = ((foot - TOP) / all * h).max(30.0);
            g.round(r(g.w - 6.4, TOP + 8.0 + self.scroll.at / self.scroll.max * (h - bar), 2.0, bar), 1.0, if t.dark { 0xFF9D9D9D } else { 0xFF868686 });
        }
        let u = r(56.0, foot + 12.0, g.tw(&self.user.0, ui(12.0)) + 64.8, 40.0);
        self.node(u, Act::User, false);
        self.back(g, u, &Act::User, 4.0);
        g.circle(80.8, foot + 31.2, 16.0, t.ctl);
        if let Some(p) = &self.user.1 { let p = format!("face:{p}"); self.icons.draw(g, &p, 80.8, foot + 31.2, 32.0); }
        let n = self.user.0.clone();
        g.text(&n, r(108.8, foot + 19.2, 300.0, 24.0), ui(12.0), Al::L, t.text);
        let p = r(549.6, foot + 11.2, 40.0, 40.0);
        self.node(p, Act::Power, false);
        self.back(g, p, &Act::Power, 4.0);
        g.glyph(0xE7E8, p, 16.0, t.text);
    }
    fn link_right(&mut self, g: &mut Gfx, y: f32, s: &str, gl: u32, act: Act) {
        let w = g.tw(s, ui(14.0));
        let a = r(548.0 - w, y - 16.0, w + 40.0, 32.0);
        self.node(a, act.clone(), true);
        self.back(g, a, &act, 4.0);
        g.text(s, r(500.0 - w, y - 12.0, w + 60.0, 24.0), ui(14.0), Al::R, self.t.text);
        g.glyph(gl, r(565.6, y - 9.0, 16.0, 16.0), 10.0, self.t.text);
    }
    fn paint_cats(&mut self, g: &mut Gfx, y0: f32) -> f32 {
        let t = self.t;
        for i in 0..self.cats.len() {
            let (c, v) = self.cats[i].clone();
            let a = r(65.6 + (i % 3) as f32 * 178.4, y0 + (i / 3) as f32 * 204.0, 154.4, 154.4);
            let act = Act::Cat(i);
            self.node(a, act.clone(), true);
            let seen = a.bottom() + 40.0 > TOP && a.y < HIGH - FOOT;
            if seen { g.round(a, 8.0, if t.dark { 0x0AFFFFFF } else { 0x99FFFFFF }); g.stroke(a, 8.0, t.card_stroke, 1.0); self.back(g, a, &act, 8.0); }
            let big = if v.len() > 4 { 3 } else { v.len() };
            for (n, e) in v[..big].iter().enumerate() {
                let (x, y) = (a.x + 44.0 + (n % 2) as f32 * 68.0, a.y + 44.0 + (n / 2) as f32 * 68.0);
                let (cell, act) = (r(x - 34.0, y - 34.0, 68.0, 68.0), Act::Ent(4, *e));
                self.node(cell, act.clone(), true);
                if seen { self.back(g, cell, &act, 4.0); self.icon(g, *e, x, y, 32.0, true); }
            }
            if seen {
                if v.len() > 4 { self.mini(g, &v[3..], a.x + 112.0, a.y + 112.0); }
                g.text(CATS[c], r(a.x - 4.0, a.bottom() + 8.8, a.w + 8.0, 24.0), ui(12.0), Al::C, t.text);
            }
        }
        y0 + self.cats.len().div_ceil(3) as f32 * 204.0
    }
    fn paint_all(&mut self, g: &mut Gfx, y0: f32, list: bool) -> f32 {
        let t = self.t;
        let (mut y, mut last, mut col) = (y0, None, 0);
        self.letters.clear();
        for i in 0..self.all.len() {
            let e = self.all[i];
            let l = apps::letter(self.name(e));
            if last != Some(l) {
                if last.is_some() { y += if list { 48.8 } else { 85.6 }; }
                last = Some(l);
                self.letters.insert(l, y + self.scroll.at);
                let a = r(52.8, y - 16.0, if list { 536.0 } else { 32.0 }, 32.0);
                // Щелчок по букве открывает выбор буквы, как в Windows.
                self.nodes.push(Node { r: a, act: Act::Letters, scroll: true });
                g.text(&l.to_string(), r(64.0, y - 12.0, 40.0, 24.0), ui(14.0).w(600), Al::L, t.text);
                y += if list { 42.4 } else { 51.6 };
                col = 0;
            } else if list { y += 40.0; } else { col += 1; if col == 6 { col = 0; y += 84.0; } }
            if !list { self.tile(g, 3, e, 80.8 + col as f32 * 96.0, y, true, false); continue; }
            let (a, act) = (r(52.8, y - 20.0, 536.0, 40.0), Act::Ent(3, e));
            self.node(a, act.clone(), true);
            if a.bottom() < TOP || a.y > HIGH - FOOT { continue; }
            self.back(g, a.inset(0.0, 1.0), &act, 4.0);
            self.icon(g, e, 76.8, y, 24.0, false);
            let n = self.name(e).to_string();
            let tg = self.tag(e);
            g.text(&n, r(108.8, y - if tg.is_some() { 16.0 } else { 8.0 }, 440.0, 16.0), ui(12.0), Al::L, t.text);
            if let Some((s, c)) = tg { g.text(s, r(108.8, y, 300.0, 16.0), ui(12.0), Al::L, c); }
            if matches!(e, Ent::Folder(_)) { g.glyph(0xE70D, r(561.6, y - 8.0, 16.0, 16.0), 10.0, t.text2); }
        }
        y + if list { 24.0 } else { 56.0 }
    }
    fn paint_over(&mut self, g: &mut Gfx) {
        let Some(o) = self.over.last().cloned() else { return };
        let t = self.t;
        self.node(r(0.0, 0.0, g.w, g.h), Act::Shade, false);
        self.node(OVER, Act::None, false);
        g.round(OVER.inset(-1.0, -1.0), 9.0, 0x30000000);
        g.round(OVER, 8.0, if t.dark { 0xFA2D2D2D } else { 0xFAF7F7F7 });
        g.stroke(OVER, 8.0, if t.dark { 0x14FFFFFF } else { 0x14000000 }, 1.0);
        let (title, v) = match &o {
            Over::Cat(c) => (CATS[self.cats[*c].0].to_string(), self.cats[*c].1.clone()),
            Over::Folder(f) => (self.folders[*f].0.clone(), self.folders[*f].1.iter().map(|i| Ent::App(*i)).collect()),
            Over::Letters => (String::new(), vec![]),
        };
        if o == Over::Letters {
            let all = "&#ABCDEFGHIJKLMNOPQRSTUVWXYZАБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ";
            for (i, c) in all.chars().enumerate() {
                let a = r(OVER.x + 24.8 + (i % 10) as f32 * 40.0, OVER.y + 48.0 + (i / 10) as f32 * 40.0, 40.0, 40.0);
                let on = self.letters.contains_key(&c);
                if on { self.node(a, Act::Letter(c), false); self.back(g, a.inset(2.0, 2.0), &Act::Letter(c), 4.0); }
                g.text(&c.to_string(), a, ui(14.0).w(600), Al::C, if on { t.text } else { t.text_dis });
            }
            return;
        }
        g.text(&title, r(OVER.x + 20.0, 210.4, OVER.w - 40.0, 32.0), ui(20.0).w(600), Al::C, t.text);
        g.clip(r(OVER.x, 250.0, OVER.w, OVER.bottom() - 251.0));
        let y0 = 294.4 - self.over_scroll.at;
        for (i, e) in v.iter().enumerate() { self.tile(g, 5, *e, 176.8 + (i % 4) as f32 * 96.0, y0 + (i / 4) as f32 * 84.0, true, true); }
        g.unclip();
        self.over_scroll.max = (v.len().div_ceil(4) as f32 * 84.0 + 8.0 - (OVER.bottom() - 262.4)).max(0.0);
        if self.over_scroll.max > 0.0 {
            let h = OVER.bottom() - 270.0;
            let bar = h * h / (h + self.over_scroll.max);
            g.round(r(OVER.right() - 7.0, 260.0 + self.over_scroll.at / self.over_scroll.max * (h - bar), 2.0, bar), 1.0, 0xFF9D9D9D);
        }
    }
    fn paint_search(&mut self, g: &mut Gfx) {
        self.search_box(g);
        if self.edit.text().trim().is_empty() { self.paint_home(g) } else { self.paint_results(g) }
    }
    fn paint_home(&mut self, g: &mut Gfx) {
        let t = self.t;
        let head = ui(14.0).w(600);
        let find = |s: &Panel, n: &[&str]| s.apps.iter().position(|a| n.iter().any(|n| a.name.eq_ignore_ascii_case(n) || a.id.starts_with(n)));
        let mut used: Vec<usize> = (0..self.apps.len()).filter(|i| self.apps[*i].count > 0).collect();
        used.sort_by_key(|i| std::cmp::Reverse(self.apps[*i].count));
        let fill = |used: &[usize], def: Vec<Option<usize>>, n: usize| { let mut v: Vec<usize> = vec![]; for i in used.iter().copied().chain(def.into_iter().flatten()) { if v.len() < n && !v.contains(&i) { v.push(i); } } v };
        let (exp, set, ps, calc, one, paint, tips) = (find(self, &["Проводник"]), find(self, &["windows.immersivecontrolpanel"]), find(self, &["Windows PowerShell"]), find(self, &["Microsoft.WindowsCalculator"]), find(self, &["OneDrive"]), find(self, &["Microsoft.Paint_"]), find(self, &["Начало работы"]));
        let left = fill(&used, vec![tips, paint, one, calc, exp, set], 5);
        let mut main = vec![exp, set, ps, calc];
        main.extend(self.pins.iter().map(|p| Some(*p)));
        let main = fill(&used, main, 6);
        g.text("Рекомендации", r(25.6, 70.4, 280.0, 24.0), head, Al::L, t.text);
        const S: [(&str, &str, u32); 4] = [("ms-settings:emailandaccounts", "Электронная почта и учетные записи", 0xE715), ("ms-settings:windowsupdate", "Проверить наличие обновлений", 0xE895), ("ms-settings:themes", "Темы и сопутствующие настройки", 0xE771), ("ms-settings:bluetooth", "Параметры Bluetooth и других устройств", 0xE772)];
        let (mut li, mut si) = (0, 0);
        for i in 0..9 {
            let c = 124.0 + i as f32 * 45.2;
            let a = r(25.6, c - 20.6, 296.0, 41.2);
            // Порядок строк как в Windows: программа, два параметра, программа, параметр, две программы, параметр, программа.
            if [1, 2, 4, 7].contains(&i) {
                let (u, n, gl) = S[si];
                si += 1;
                let act = Act::Uri(u, "строка");
                self.node(a, act.clone(), false);
                self.back(g, a, &act, 4.0);
                g.glyph(gl, r(35.2, c - 12.0, 24.0, 24.0), 20.0, t.text);
                g.text(n, r(69.6, c - 12.0, 250.0, 24.0), ui(14.0), Al::L, t.text);
            } else if let Some(&p) = left.get(li) {
                li += 1;
                let act = Act::Ent(6, Ent::App(p));
                self.node(a, act.clone(), false);
                self.back(g, a, &act, 4.0);
                self.icon(g, Ent::App(p), 47.2, c, 24.0, false);
                let n = self.apps[p].name.clone();
                g.text(&n, r(69.6, c - 12.0, 250.0, 24.0), ui(14.0), Al::L, t.text);
            }
        }
        g.text("Запросы для быстрого поиска", r(331.2, 70.4, 360.0, 24.0), head, Al::L, t.text);
        let card = if t.dark { 0x0DFFFFFF } else { 0xB3FFFFFF };
        g.round(r(331.2, 104.0, 420.0, 145.6), 6.0, card);
        for (y, row) in [(135.2, [("ms-settings:quiethours", "Настройки фокусировки"), ("ms-settings:sound", "Настройки звука")]), (176.0, [("ms-settings:bluetooth", "Устройства и Bluetooth"), ("ms-settings:display", "Настройки дисплея")]), (217.6, [("ms-settings:colors", "Настройки цвета"), ("ms-settings:", "Поиск настроек")])] {
            let mut x = 343.2;
            for (u, n) in row {
                let a = r(x, y - 15.2, g.tw(n, ui(14.0)) + 25.6, 30.4);
                let act = Act::Uri(u, n);
                self.node(a, act.clone(), false);
                g.round(a, 15.2, if t.dark { 0x0CFFFFFF } else { 0x0A000000 });
                self.back(g, a, &act, 15.2);
                g.text(n, a, ui(14.0), Al::C, t.text);
                x += a.w + 9.6;
            }
        }
        g.text("Главные приложения", r(331.2, 268.8, 360.0, 24.0), head, Al::L, t.text);
        for (i, p) in main.into_iter().enumerate() {
            let a = r(331.2 + (i % 3) as f32 * 142.4, 301.6 + (i / 3) as f32 * 100.0, 135.2, 92.0);
            let act = Act::Ent(7, Ent::App(p));
            self.node(a, act.clone(), false);
            g.round(a, 4.0, card);
            self.back(g, a, &act, 4.0);
            self.icon(g, Ent::App(p), a.x + a.w / 2.0, a.y + 34.4, 32.0, false);
            let n = self.apps[p].name.clone();
            g.text(&n, r(a.x + 14.0, a.y + 55.2, a.w - 28.0, 24.0), ui(12.0), Al::C, t.text);
        }
    }
    fn found_icon(&mut self, g: &mut Gfx, f: &Found, x: f32, y: f32, sz: f32) {
        match &f.what {
            What::App(i) => self.icon(g, Ent::App(*i), x, y, sz, false),
            What::Set(i) => g.glyph(self.sets[*i].glyph, r(x - sz / 2.0, y - sz / 2.0, sz, sz), sz * 0.82, self.t.text),
            What::File(p) => { let n = if self.tab == 5 || sz > 40.0 && !p.dir { format!("thumb:{}", p.path) } else { p.path.clone() }; self.icons.draw(g, &n, x, y, sz); }
            What::Cmd(_) => g.glyph(0xE756, r(x - sz / 2.0, y - sz / 2.0, sz, sz), sz * 0.82, self.t.text),
        }
    }
    fn paint_results(&mut self, g: &mut Gfx) {
        let t = self.t;
        let mut x = 32.8;
        for (i, n) in TABS.iter().enumerate() {
            let on = self.tab == i as u8;
            let f = if on { ui(14.0).w(600) } else { ui(14.0) };
            let (w, act) = (g.tw(n, f), Act::Tab(i as u8));
            let a = r(x - 8.0, 60.0, w + 16.0, 32.0);
            self.node(a, act.clone(), false);
            self.back(g, a, &act, 4.0);
            g.text(n, r(x - 4.0, 60.0, w + 8.0, 32.0), f, Al::C, if on { t.text } else { t.text2 });
            if on { g.round(r(x + w / 2.0 - 8.0, 89.0, 16.0, 3.0), 1.5, t.accent); }
            x += w + 24.0;
        }
        g.hline(0.0, 100.0, g.w, t.divider);
        let flat: Vec<Found> = self.res.flat().into_iter().cloned().collect();
        if flat.is_empty() {
            if self.ready { let q = self.edit.text(); g.glyph(0xE721, r(g.w / 2.0 - 24.0, 280.0, 48.0, 48.0), 36.0, t.text3); g.text(&format!("По запросу «{}» ничего не найдено", q.trim()), r(40.0, 344.0, g.w - 80.0, 24.0), ui(14.0), Al::C, t.text2); }
            return;
        }
        g.clip(r(0.0, 104.0, 344.0, g.h - 104.0));
        let mut y = 112.0 - self.res_scroll.at;
        let head = ui(14.0).w(600);
        g.text("Лучшее соответствие", r(24.0, y, 300.0, 24.0), head, Al::L, t.text);
        y += 28.0;
        let mark = |s: &Panel, g: &mut Gfx, a: R, i: usize| { if s.pick == i { g.round(a, 4.0, if t.dark { 0x12FFFFFF } else { 0x0C000000 }); g.round(r(a.x, a.y + a.h / 2.0 - 8.0, 3.0, 16.0), 1.5, t.accent); } };
        let a = r(16.0, y, 320.0, 64.0);
        self.node(a, Act::Hit(0), true);
        mark(self, g, a, 0);
        self.back(g, a, &Act::Hit(0), 4.0);
        self.found_icon(g, &flat[0], 44.0, y + 32.0, 32.0);
        g.text(&flat[0].title, r(72.0, y + 12.0, 256.0, 20.0), head, Al::L, t.text);
        g.text(&flat[0].sub, r(72.0, y + 32.0, 256.0, 18.0), ui(12.0), Al::L, t.text2);
        y += 72.0;
        let groups: Vec<(&str, usize)> = self.res.groups.iter().map(|x| (x.0, x.1.len())).collect();
        let mut i = 1;
        for (n, c) in groups {
            g.text(n, r(24.0, y + 4.0, 300.0, 24.0), head, Al::L, t.text);
            y += 32.0;
            for _ in 0..c {
                let a = r(16.0, y, 320.0, 40.0);
                self.node(a, Act::Hit(i), true);
                self.node(r(304.0, y, 32.0, 40.0), Act::Pick(i), true);
                if a.bottom() > 104.0 && a.y < g.h {
                    mark(self, g, a, i);
                    let over = [Act::Hit(i), Act::Pick(i)].iter().any(|x| self.hot.as_ref() == Some(x));
                    if over { g.round(a, 4.0, t.hover); }
                    if self.hot == Some(Act::Pick(i)) { g.round(r(304.0, y, 32.0, 40.0), 4.0, t.hover); }
                    self.found_icon(g, &flat[i], 40.0, y + 20.0, 20.0);
                    g.text(&flat[i].title, r(60.0, y + 8.0, 240.0, 24.0), ui(14.0), Al::L, t.text);
                    g.glyph(0xE76C, r(312.0, y + 12.0, 16.0, 16.0), 10.0, t.text2);
                }
                y += 40.0;
                i += 1;
            }
            y += 8.0;
        }
        g.unclip();
        self.res_scroll.max = (y + self.res_scroll.at - g.h + 8.0).max(0.0);
        // Карточка выбранного результата.
        let Some(f) = flat.get(self.pick) else { return };
        let a = r(352.0, 112.0, g.w - 376.0, g.h - 136.0);
        g.round(a, 8.0, if t.dark { 0x0AFFFFFF } else { 0x99FFFFFF });
        g.stroke(a, 8.0, t.card_stroke, 1.0);
        let c = a.x + a.w / 2.0;
        self.found_icon(g, f, c, a.y + 56.0, 64.0);
        let h = g.label(&f.title, r(a.x + 20.0, a.y + 100.0, a.w - 40.0, 52.0), ui(20.0), 2, t.text);
        let mut y = a.y + 100.0 + h + 2.0;
        let sub = if let What::File(p) = &f.what { if p.dir { "Папка с файлами".to_string() } else { p.name.rsplit_once('.').map_or("Файл".into(), |x| format!("Файл \"{}\"", x.1.to_uppercase())) } } else { f.sub.clone() };
        g.text(&sub, r(a.x + 20.0, y, a.w - 40.0, 20.0), ui(12.0), Al::C, t.text2);
        y += 36.0;
        g.hline(a.x + 16.0, y, a.w - 32.0, t.divider);
        y += 12.0;
        if let What::File(p) = &f.what {
            g.text("Расположение", r(a.x + 24.0, y, 100.0, 24.0), ui(12.0), Al::L, t.text2);
            g.text(p.path.rsplit_once('\\').map_or("", |x| x.0), r(a.x + 128.0, y, a.w - 148.0, 24.0), ui(12.0), Al::L, t.text);
            y += 32.0;
            g.hline(a.x + 16.0, y, a.w - 32.0, t.divider);
            y += 12.0;
        }
        let w = f.what.clone();
        for v in self.verbs(&w, false) {
            let b = r(a.x + 12.0, y, a.w - 24.0, 36.0);
            let act = Act::Verb(v);
            self.node(b, act.clone(), false);
            self.back(g, b, &act, 4.0);
            let (gl, s) = label(v, &w);
            g.glyph(gl, r(b.x + 14.0, y + 8.0, 20.0, 20.0), 16.0, crate::link(&t));
            g.text(s, r(b.x + 48.0, y, b.w - 56.0, 36.0), ui(14.0), Al::L, t.text);
            y += 36.0;
        }
    }
}
const OVER: R = R { x: 96.8, y: 174.4, w: 449.6, h: 376.0 };
fn label(v: Verb, w: &What) -> (u32, &'static str) {
    match v {
        Verb::Open => (0xE8A7, "Открыть"), Verb::Admin => (0xE7EF, "Запуск от имени администратора"),
        Verb::Reveal => (0xE838, if matches!(w, What::File(f) if f.dir) { "Открыть расположение папки" } else { "Перейти к расположению файла" }),
        Verb::Pin => (0xE718, "Закрепить на начальном экране"), Verb::Unpin => (0xE77A, "Открепить от начального экрана"),
        Verb::First => (0xE898, "Переместить вперед"), Verb::Remove => (0xE74D, "Удалить"), Verb::CopyPath => (0xE8C8, "Скопировать путь"),
    }
}
fn done(h: isize) { unsafe { let _ = PostMessageW(Some(HWND(h as _)), crate::MSG_DONE, WPARAM(0), LPARAM(0)); } }
fn ping(h: isize) { unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_APP + 1, WPARAM(0), LPARAM(0)); } }
/// Лупа строки поиска: цветная, пока строка в фокусе.
fn magnifier(g: &Gfx, x: f32, y: f32, plain: Option<u32>) {
    const C: [u32; 8] = [0xFF2FA9C9, 0xFF1C93D8, 0xFF1583DB, 0xFF1583DB, 0xFF1C93D8, 0xFF2FA9C9, 0xFF45C08F, 0xFF49C784];
    let (cx, cy) = (x - 0.8, y - 0.8);
    g.line(cx + 4.4, cy + 4.4, cx + 8.2, cy + 8.2, plain.unwrap_or(0xFF1583DB), 1.9);
    match plain { Some(c) => g.arc(cx, cy, 5.8, 0.0, 359.9, c, 1.5), None => for (i, c) in C.iter().enumerate() { g.arc(cx, cy, 5.8, i as f32 * 45.0, i as f32 * 45.0 + 47.0, *c, 1.9); } }
}

impl win::App for Panel {
    fn theme(&self) -> Theme { self.t }
    fn hit(&self, _: f32, _: f32, _: f32) -> Hit { Hit::Client }
    fn cursor(&self) -> Option<windows::core::PCWSTR> { (self.hot == Some(Act::Box)).then_some(IDC_IBEAM) }
    fn modal(&mut self) -> Option<Modal> {
        if self.after.is_empty() { return None; }
        let v = std::mem::take(&mut self.after);
        Some(Box::new(move |h| { for f in v { f(h); } 0 }))
    }
    fn close(&mut self, _: &Ctx) -> bool { self.hide(); false }
    fn paint(&mut self, g: &mut Gfx, cx: &Ctx) {
        self.icons.take();
        let more = self.scroll.step() | self.over_scroll.step() | self.res_scroll.step();
        self.nodes.clear();
        if self.mode == Mode::Start { self.paint_start(g); self.paint_over(g); } else { self.paint_search(g); }
        if let Some((b, x, y, up)) = self.pend.take() {
            let (w, h) = flyout::size(g, &b);
            *self.sh.borrow_mut() = flyout::Shared { body: b, hot: None };
            // Меню у курсора: x сдвинут на 10000, чтобы отличить от меню с привязкой по центру.
            let x = if x > 5e3 { x - 1e4 } else { x - w / 2.0 };
            self.pend = Some((Body::None, x, if up { y - h } else { y }, false));
            let s = g.scale;
            let mut p = POINT { x: (x * s) as i32, y: ((if up { y - h } else { y }) * s) as i32 };
            unsafe { let _ = ClientToScreen(cx.hwnd, &mut p); }
            let (pw, ph) = ((w * s).round() as isize, (h * s).round() as isize);
            self.pend = None;
            unsafe { let _ = PostMessageW(Some(cx.hwnd), WM_APP + 4, WPARAM(((pw << 16) | ph) as usize), LPARAM(((p.x as u32 as isize) << 32) | (p.y as u32 as isize))); }
        }
        // Под неподвижной мышью после прокрутки может оказаться другой элемент.
        if more { let (x, y) = self.mouse; self.hot = self.at(x, y); cx.redraw(); }
    }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        match e {
            Ev::Move(x, y) => {
                // При появлении окна под мышью приходит ложное движение — выбор клавиатурой оно не сбивает.
                if (x, y) == self.mouse { return; }
                self.mouse = (x, y);
                let n = self.at(x, y);
                if n != self.hot { self.hot = n; cx.redraw(); }
            }
            Ev::Leave => { self.mouse = (-1.0, -1.0); if self.hot.take().is_some() { cx.redraw(); } }
            Ev::Down(x, y, _) => {
                if self.close_menu() { cx.redraw(); return; }
                self.down = self.at(x, y);
                self.sel = None;
                if self.down == Some(Act::Box) { self.edit.click(|s| s.chars().count() as f32 * 7.2, x - 76.8, shift()); }
                cx.redraw();
            }
            Ev::Up(x, y) => { let d = self.down.take(); if d.is_some() && d == self.at(x, y) { self.act(d.unwrap(), cx); } cx.redraw(); }
            Ev::RUp(x, y) => { self.close_menu(); if let Some(a) = self.at(x, y) { self.hot = Some(a.clone()); self.context(&a, x, y, cx); } }
            Ev::Wheel(d) => {
                self.close_menu();
                let d = -d * 100.0;
                if !self.over.is_empty() { self.over_scroll.by(d) } else if self.mode == Mode::Start { self.scroll.by(d) } else { self.res_scroll.by(d) }
                cx.redraw();
            }
            Ev::Key(k) => self.key(k, cx),
            Ev::Char(c) => {
                if c.is_control() || !matches!(self.menu, Menu::None) { return; }
                if c == ' ' { if let Some(s) = self.sel.clone() { self.act(s, cx); return; } }
                self.over.clear();
                self.sel = None;
                if self.edit.char(c) {
                    if !self.edit.text().trim().is_empty() { self.switch(Mode::Search); }
                    self.query();
                }
                cx.redraw();
            }
            Ev::Focus(false) => if !launch::test() { self.hide(); },
            Ev::Theme => { self.t = crate::theme(); cx.redraw(); }
            Ev::User(1, ..) => { self.data(); if self.open { cx.redraw(); } }
            Ev::User(2, ..) => if self.open { cx.redraw(); },
            Ev::User(flyout::PICK, i, _) => self.picked(i, cx),
            Ev::User(4, wh, xy) => {
                if matches!(self.menu, Menu::None) || !self.open { return; }
                let (f, w, h) = (self.fly, (wh >> 16) as i32, (wh & 0xFFFF) as i32);
                let (mut x, mut y) = ((xy >> 32) as i32, xy as i32);
                unsafe {
                    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                    let _ = GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTOPRIMARY), &mut mi);
                    if x + w > mi.rcWork.right { x -= w; }
                    if y + h > mi.rcWork.bottom { y -= h; }
                }
                self.after.push(Box::new(move |_| popup_show(f, x, y, w, h, 0, None)));
            }
            Ev::User(0x10, ..) => if self.open && self.mode == Mode::Start { self.hide() } else { self.show(Mode::Start) },
            Ev::User(0x11, ..) => if self.open && self.mode == Mode::Search { self.hide() } else { self.show(Mode::Search) },
            Ev::User(0x12, ..) => { self.hide(); let me = cx.hwnd.0 as isize; self.after.push(Box::new(move |_| crate::run::open(move || if launch::trial() { done(me); }))); }
            Ev::User(0x14, ..) => if !self.open && !crate::run::is_open() { unsafe { PostQuitMessage(0) } },
            Ev::User(0x13, ..) => unsafe { PostQuitMessage(0) },
            _ => {}
        }
    }
}
