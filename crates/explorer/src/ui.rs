//! Окно Проводника: вкладки, переходы, выделение, мышь и клавиатура.
use crate::{fly, grid::*, icons::*, index::Index, load::{self, *}, model::*, ops};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{atomic::*, mpsc, Arc};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::edit::{ctrl, shift, Edit};
use wingfx::reg::Key;
use wingfx::win::*;
use wingfx::*;

pub const PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
pub const HOME: &str = "::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}";
/// Общее для всех окон программы.
pub struct Shared { pub index: Index, pub class: String, pub reg: String }
thread_local!(pub static G: RefCell<Option<Shared>> = const { RefCell::new(None) });
pub fn glob<T>(f: impl FnOnce(&mut Shared) -> T) -> T { G.with(|g| f(g.borrow_mut().as_mut().expect("общие данные"))) }

/// Что находится под указателем.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Z { Tab(usize), TabX(usize), NewTab, Nav(u8), Addr, Root, Crumb(usize), Chev(usize), Dots, Find, FindX, Cmd(u32), Tree(usize), TreeX(usize), Split, Head(usize), HeadX(usize), Group(usize), VBar, HBar, Mode(u8), Pill(bool), InfoSplit, Pane }
pub enum Drag { No, Item(f32, f32, usize), Marq { x: f32, y: f64, base: Vec<bool>, flip: bool }, VBar(f32), HBar(f32), Split, Info, Col(usize, f32, f32), Tab(usize), Addr, Find, Name }
pub struct Find { pub text: String, pub here: usize, pub total: usize, pub mode: u8, pub last: bool, pub stop: Arc<AtomicBool>, pub rel: bool, pub on: bool }
pub struct Tab {
    pub loc: Loc, pub hist: Vec<Loc>, pub pos: usize, marks: HashMap<String, (f64, String)>,
    pub v: Vec<Entry>, pub sel: Vec<bool>, pub cur: Option<usize>, pub anchor: usize, pub sx: f32, pub sy: f64,
    pub gen: u64, hold: Option<Hold>, pub err: Option<u32>, pub ready: bool,
    pub view: View, pub sort: Sort, pub cols: Vec<(By, f32)>, pub folded: HashSet<String>,
    pub grid: Grid, laid: (f32, f32), pub dirty: bool,
    pub crumbs: Vec<(String, Loc)>, pub title: String, pub find: Option<Find>, pub np: usize, want: Option<(Vec<String>, bool)>, back: Option<(View, Sort, Vec<(By, f32)>)>,
}
pub struct Row { pub node: Node, pub loc: Loc, pub depth: u8, pub sep: bool, pub open: Option<bool>, pub ic: Ic }
pub struct Ui {
    pub h: HWND, pub t: Theme, pub tabs: Vec<Tab>, pub at: usize, pub out: Out, rx: mpsc::Receiver<Got>, pub icons: Icons, pub cw: Cw,
    pub opt: Opt, pub zones: Vec<(R, Z)>, pub hot: Option<Z>, pub down: Option<Z>, pub over: Option<usize>, pub mouse: (f32, f32), pub drag: Drag, pub w: f32, pub hh: f32,
    pub pins: Vec<Node>, pub cloud: Vec<Node>, pub drives: Vec<Entry>, pub rows: Vec<Row>, pub open: HashSet<String>, pub subs: HashMap<String, Vec<Node>>, pub tsy: f32,
    pub addr: Edit, pub addr_on: bool, pub finder: Edit, pub name: Option<(usize, Edit, R)>,
    pub tw: f32, pub info: bool, pub iw: f32, pub active: bool, pub modal: Option<Modal>, pub drops: ops::Map,
    pub fly: [(HWND, fly::Sh); 2], pub menu: Option<crate::menus::Open>, pub acts: Vec<crate::menus::Act>,
    pub cut: (HashSet<String>, u32), typed: (String, Option<Instant>), gen: u64, armed: Option<usize>, resort: Option<Instant>, pub tip: Option<(f32, f32, String)>, pub grip: f32, pub grip2: f32, pub quiet: bool, pub shared: bool, pub favs: Vec<Node>,
}
pub fn key_of(l: &Loc) -> String { match l { Loc::Home => "home".into(), Loc::Pc => "pc".into(), Loc::Dir(d) => d.to_lowercase() } }
pub fn parse_loc(s: &str) -> Option<Loc> {
    let s = s.trim().trim_matches('"').trim();
    let l = s.to_lowercase();
    if l.is_empty() { return None; }
    if l.contains("{20d04fe0-3aea-1069-a2d8-08002b30309d}") && l.matches('{').count() == 1 || l == "shell:mycomputerfolder" || l == "этот компьютер" { return Some(Loc::Pc); }
    if l.contains("{679f85cb") || l.contains("{f874310e") || l == "главная" { return Some(Loc::Home); }
    if l.contains("::{") { return None; }
    let mut p = s.to_string();
    if let Some(r) = l.strip_prefix("file:///") { p = s[s.len() - r.len()..].replace('/', "\\").replace("%20", " "); }
    if p.contains('%') { p = expand(&p); }
    if let Some(k) = l.strip_prefix("shell:") { p = shell_path(&format!("shell:{k}"))?; }
    if p.len() == 2 && p.ends_with(':') { p.push('\\'); }
    let p = norm(&p);
    std::fs::metadata(long(&p)).ok().filter(|m| m.is_dir()).map(|_| Loc::Dir(p))
}
fn shell_path(s: &str) -> Option<String> { unsafe { item_name(&ops::item(s).ok()?, windows::Win32::UI::Shell::SIGDN_FILESYSPATH) } }
fn expand(s: &str) -> String {
    let mut b = vec![0u16; 4096];
    let n = unsafe { windows::Win32::System::Environment::ExpandEnvironmentStringsW(PCWSTR(w(s).as_ptr()), Some(&mut b)) } as usize;
    if n == 0 || n > b.len() { s.into() } else { from_w(&b[..n]) }
}
const COLS: [(By, f32); 4] = [(By::Name, 272.0), (By::Date, 144.0), (By::Type, 120.0), (By::Size, 80.0)];

impl Tab {
    fn new() -> Tab {
        Tab { loc: Loc::Home, hist: vec![], pos: 0, marks: HashMap::new(), v: vec![], sel: vec![], cur: None, anchor: 0, sx: 0.0, sy: 0.0, gen: 0, hold: None, err: None, ready: false,
            view: View::Details, sort: Sort::default(), cols: COLS.to_vec(), folded: HashSet::new(), grid: Grid::default(), laid: (0.0, 0.0), dirty: true, crumbs: vec![], title: String::new(), find: None, np: 0, want: None, back: None }
    }
    pub fn dir(&self) -> Option<&str> { match &self.loc { Loc::Dir(d) => Some(d), _ => None } }
    pub fn full(&self, i: usize) -> String { self.v[i].full(self.dir().unwrap_or("")) }
    pub fn picked(&self) -> Vec<usize> { (0..self.v.len()).filter(|i| self.sel[*i]).collect() }
    pub fn npicked(&self) -> usize { self.sel.iter().filter(|x| **x).count() }
    pub fn head(&self) -> f32 { if self.view == View::Details && self.loc != Loc::Home && self.loc != Loc::Pc { 25.6 } else { 0.0 } }
    fn only(&mut self, i: usize) { self.sel.fill(false); if i < self.sel.len() { self.sel[i] = true; self.cur = Some(i); self.anchor = i; } }
    fn range(&mut self, i: usize, keep: bool) { if !keep { self.sel.fill(false); } let (a, b) = (self.anchor.min(i), self.anchor.max(i)); for k in a..=b.min(self.sel.len().saturating_sub(1)) { self.sel[k] = true; } self.cur = Some(i); }
    /// Заменяет содержимое, сохраняя выделение, фокус и свёрнутые группы.
    fn put(&mut self, v: Vec<Entry>) {
        let id = |e: &Entry| e.path.clone().unwrap_or_else(|| e.name.clone());
        let had: HashSet<Box<str>> = self.v.iter().zip(&self.sel).filter(|x| *x.1).map(|x| id(x.0)).collect();
        let cur = self.cur.and_then(|c| self.v.get(c)).map(id);
        let anc = self.v.get(self.anchor).map(id);
        self.sel = v.iter().map(|e| !had.is_empty() && had.contains(&id(e))).collect();
        self.v = v;
        self.cur = cur.and_then(|c| self.v.iter().position(|e| id(e) == c));
        self.anchor = anc.and_then(|c| self.v.iter().position(|e| id(e) == c)).unwrap_or(0);
        self.dirty = true;
    }
    fn resort(&mut self) {
        if self.loc == Loc::Home || self.loc == Loc::Pc && self.find.is_none() { return; }
        let mut v = self.v.clone();
        match &mut self.find { Some(f) => { if f.rel { return; } let h = f.here.min(v.len()); let s = Sort { group: None, ..self.sort }; sort(&mut v[..h], &s); sort(&mut v[h..], &s); } None => sort(&mut v, &self.sort) }
        self.put(v);
    }
}
impl Ui {
    pub fn new(h: HWND, fly: [(HWND, fly::Sh); 2]) -> Ui {
        let (tx, rx) = mpsc::channel();
        let out = Out { tx, h: h.0 as isize };
        let k = Key::open(windows::Win32::System::Registry::HKEY_CURRENT_USER, &glob(|g| g.reg.clone()));
        let n = |s: &str, d: u32| k.as_ref().and_then(|k| k.u32(s)).unwrap_or(d);
        let drops = ops::Map::default();
        ops::accept(h, drops.clone());
        glob(|g| { let mut t = g.index.tell.lock().unwrap(); t.push((h.0 as isize, MSG_INDEX)); });
        load::side(out.clone());
        Ui { h, t: Theme::new(system_dark()), tabs: vec![], at: 0, out, rx, icons: Icons::new(h, WM_APP + 2), cw: Cw::default(), opt: Opt::load(), zones: vec![], hot: None, down: None, over: None, mouse: (-1.0, -1.0), drag: Drag::No, w: 1185.6, hh: 752.8,
            pins: vec![], cloud: vec![], drives: vec![], rows: vec![], open: HashSet::new(), subs: HashMap::new(), tsy: 0.0, addr: Edit::default(), addr_on: false, finder: Edit::default(), name: None,
            tw: (n("Tree", 1600) as f32 / 10.0).clamp(60.0, 600.0), info: n("Info", 0) == 1, iw: 300.0, active: true, modal: None, drops, fly, menu: None, acts: vec![], cut: Default::default(), typed: Default::default(), gen: 0, armed: None, resort: None, tip: None, grip: 0.0, grip2: 0.0, quiet: false, shared: false, favs: vec![] }
    }
    pub fn tab(&self) -> &Tab { &self.tabs[self.at] }
    pub fn tm(&mut self) -> &mut Tab { let a = self.at; &mut self.tabs[a] }
    pub fn redraw(&self) { unsafe { let _ = InvalidateRect(Some(self.h), None, false); } }
    pub fn timer(&self, id: usize, ms: u32) { unsafe { if ms == 0 { let _ = KillTimer(Some(self.h), id); } else { SetTimer(Some(self.h), id, ms, None); } } }
    pub fn save_u32(&self, n: &str, v: u32) { if let Ok(k) = Key::create(windows::Win32::System::Registry::HKEY_CURRENT_USER, &glob(|g| g.reg.clone()), windows::Win32::System::Registry::KEY_WRITE) { k.set_u32(n, v); } }
    // ---------- Вкладки и переходы ----------
    pub fn new_tab(&mut self, l: Loc, front: bool) {
        let a = if self.tabs.is_empty() { 0 } else { self.at + 1 };
        self.tabs.insert(a, Tab::new());
        let old = self.at;
        self.at = a;
        self.go(l);
        if !front { self.at = old; }
    }
    pub fn close_tab(&mut self, i: usize) {
        if self.tabs.len() < 2 { unsafe { let _ = PostMessageW(Some(self.h), WM_CLOSE, WPARAM(0), LPARAM(0)); } return; }
        self.leave();
        self.tabs.remove(i);
        if self.at > i || self.at >= self.tabs.len() { self.at -= 1; }
        self.shown();
    }
    pub fn pick_tab(&mut self, i: usize) { if i < self.tabs.len() && i != self.at { self.leave(); self.at = i; self.shown(); } }
    /// Уходим с вкладки: незаконченная правка имени и адреса закрывается.
    fn leave(&mut self) { self.end_name(true); self.addr_on = false; self.addr.focus = false; self.finder.focus = false; self.icons.drop_queue(); }
    fn shown(&mut self) {
        let t = self.tab().find.as_ref().map(|f| f.text.clone()).unwrap_or_default();
        self.finder.set(&t);
        self.over = None;
        self.weigh();
        self.caption();
        self.rows();
        self.redraw();
    }
    fn caption(&self) { unsafe { let _ = SetWindowTextW(self.h, PCWSTR(w(&format!("{} — проводник", self.tab().title)).as_ptr())); } }
    pub fn go(&mut self, l: Loc) {
        let t = self.tm();
        if !t.hist.is_empty() { t.hist.truncate(t.pos + 1); }
        if t.hist.last() != Some(&l) { t.hist.push(l.clone()); }
        t.pos = t.hist.len() - 1;
        self.load(l);
    }
    pub fn step(&mut self, d: i32) {
        let n = self.tab().pos as i32 + d;
        if self.tab().find.is_some() && d < 0 { self.finder.set(""); self.no_find(); return; }
        if n >= 0 && (n as usize) < self.tab().hist.len() { self.tm().pos = n as usize; let l = self.tab().hist[n as usize].clone(); self.load(l); }
    }
    pub fn up(&mut self) {
        match self.tab().loc.clone() {
            Loc::Dir(d) => { let n = leaf(&d).to_string(); match parent(&d) { Some(p) if !(p.starts_with(r"\\") && p[2..].matches('\\').count() < 1) => { self.go(Loc::Dir(p)); self.reveal(vec![n], false); } _ => self.go(Loc::Pc) } }
            Loc::Pc => {}
            Loc::Home => {}
        }
    }
    fn mark(&mut self) {
        let t = self.tm();
        let n = t.cur.and_then(|c| t.v.get(c)).map(|e| e.name.to_string()).unwrap_or_default();
        if t.ready && t.find.is_none() { let (k, y) = (key_of(&t.loc), t.sy); t.marks.insert(k, (y, n)); }
    }
    fn load(&mut self, l: Loc) {
        self.end_name(false);
        self.mark();
        self.addr_on = false; self.addr.focus = false; self.finder.focus = false; self.finder.set("");
        self.gen += 1;
        let gen = self.gen;
        self.icons.drop_queue();
        let (view, sort, cols) = self.prefs(&l);
        let t = self.tm();
        if let Some(f) = t.find.take() { f.stop.store(true, Ordering::Relaxed); }
        t.back = None; t.want = None;
        (t.view, t.sort, t.cols) = (view, sort, cols);
        t.loc = l.clone(); t.gen = gen; t.hold = None; t.err = None; t.ready = false; t.folded.clear();
        t.crumbs = crumbs(&l);
        t.title = t.crumbs.last().map(|c| c.0.clone()).unwrap_or_default();
        t.v.clear(); t.sel.clear(); t.cur = None; t.anchor = 0; t.sx = 0.0; t.sy = 0.0; t.dirty = true;
        match &l {
            Loc::Dir(d) => {
                let h = load::open(d, self.opt, gen, self.out.clone());
                self.tm().hold = Some(h);
                if let Some(v) = glob(|g| g.index.of(d)) { v.focus(d); }
                // Обычная папка читается за миллисекунды: показываем её сразу целиком, без пустого кадра.
                let t0 = Instant::now();
                while !self.tab().ready { let Some(left) = Duration::from_millis(80).checked_sub(t0.elapsed()) else { break }; match self.rx.recv_timeout(left) { Ok(g) => self.got(g), Err(_) => break } }
            }
            Loc::Pc => { if self.drives.is_empty() { self.drives = drives(); } let v = self.drives.clone(); let t = self.tm(); t.put(v); t.ready = true; }
            Loc::Home => { let v = self.home_items(); let np = self.pins.len(); let t = self.tm(); t.np = np; t.put(v); t.ready = true; }
        }
        self.over = None;
        self.caption();
        self.rows();
        self.redraw();
    }
    fn home_items(&self) -> Vec<Entry> { self.pins.iter().map(|n| (n, 16)).chain(self.favs.iter().map(|n| (n, 0))).map(|(n, a)| { let mut e = item(&n.path, a, 0, 0, &self.opt); e.show = Some(n.name.clone().into()); e }).collect() }
    pub fn refresh(&mut self) {
        self.icons.refresh();
        load::side(self.out.clone());
        let t = self.tab();
        if t.find.is_some() { let q = self.finder.text(); self.tm().find.as_mut().unwrap().text.clear(); self.search(&q); }
        else if let Some(h) = &t.hold { h.0.again(); } else if let Loc::Dir(_) = t.loc { let l = t.loc.clone(); self.load(l); }
        if let Some(d) = self.tab().dir().map(str::to_string) { if let Some(v) = glob(|g| g.index.of(&d)) { v.touch(&d); } }
    }
    /// Выделить эти имена, когда папка прочитается.
    pub fn reveal(&mut self, v: Vec<String>, rename: bool) { self.tm().want = Some((v, rename)); self.wanted(); }
    fn wanted(&mut self) {
        let t = self.tm();
        if !t.ready || t.want.is_none() { return; }
        let (v, rename) = t.want.clone().unwrap();
        let s: HashSet<String> = v.iter().map(|x| leaf(x).to_lowercase()).collect();
        let hit: Vec<usize> = (0..t.v.len()).filter(|i| s.contains(&t.v[*i].name.to_lowercase())).collect();
        if hit.is_empty() { return; }
        t.want = None;
        t.sel.fill(false);
        for i in &hit { t.sel[*i] = true; }
        t.cur = Some(hit[0]); t.anchor = hit[0];
        self.layout();
        self.show(hit[0]);
        if rename { self.rename(); }
        self.redraw();
    }
    fn got(&mut self, g: Got) {
        match g {
            Got::Dir { gen, res } => {
                let Some(i) = self.tabs.iter().position(|t| t.gen == gen) else { return };
                let first = !self.tabs[i].ready;
                match res {
                    Ok(mut v) => {
                        let t = &mut self.tabs[i];
                        t.err = None; t.ready = true;
                        if t.find.is_some() { return; }
                        // Веса переживают перечитывание, чтобы столбец не мигал.
                        if !first { let old: HashMap<&str, (u64, Known)> = t.v.iter().filter(|e| e.dir()).map(|e| (&*e.name, (e.size, e.known))).collect(); for e in v.iter_mut().filter(|e| e.dir()) { if let Some(o) = old.get(&*e.name) { (e.size, e.known) = *o; } } }
                        let editing = if i == self.at { self.name.as_ref().map(|n| t.v[n.0].name.clone()) } else { None };
                        weigh(t, &mut v);
                        sort(&mut v, &t.sort);
                        t.put(v);
                        if first { if let Some((y, n)) = t.marks.get(&key_of(&t.loc)).cloned() { t.sy = y; if !n.is_empty() { if let Some(c) = t.v.iter().position(|e| *e.name == *n) { t.cur = Some(c); t.anchor = c; } } } }
                        if let Some(n) = editing { match self.tabs[i].v.iter().position(|e| e.name == n) { Some(k) => self.name.as_mut().unwrap().0 = k, None => self.name = None } }
                        if i == self.at { self.over = None; self.wanted(); }
                    }
                    Err(e) => {
                        // Папку удалили или отключили диск — поднимаемся туда, где ещё что-то есть.
                        if !first && (e == 2 || e == 3) { let mut p = self.tabs[i].dir().map(str::to_string); while let Some(q) = &p { if std::path::Path::new(q).is_dir() { break; } p = parent(q); } let l = p.map_or(Loc::Pc, Loc::Dir); let a = std::mem::replace(&mut self.at, i); self.go(l); self.at = a; }
                        else { let t = &mut self.tabs[i]; t.err = Some(e); t.ready = true; t.put(vec![]); }
                    }
                }
                self.redraw();
            }
            Got::Side { pins, favs, cloud, drives } => {
                (self.pins, self.favs, self.cloud, self.drives) = (pins, favs, cloud, drives);
                for i in 0..self.tabs.len() { if self.tabs[i].find.is_some() { continue; } match self.tabs[i].loc { Loc::Home => { let v = self.home_items(); self.tabs[i].np = self.pins.len(); self.tabs[i].put(v); } Loc::Pc => { let v = self.drives.clone(); self.tabs[i].put(v); } _ => {} } }
                self.rows();
                self.redraw();
            }
            Got::Kids(d, v) => { self.subs.insert(d.to_lowercase(), v); self.rows(); self.redraw(); }
            Got::Found { gen, v, here, total, mode, last } => {
                let Some(t) = self.tabs.iter_mut().find(|t| t.gen == gen) else { return };
                let Some(f) = &mut t.find else { return };
                (f.here, f.total, f.mode, f.last) = (here, total, mode, last);
                if !f.on { f.on = true; t.view = View::Details; t.sort = Sort::default(); t.cols = vec![(By::Name, 272.0), (By::Path, 300.0), (By::Date, 144.0), (By::Type, 120.0), (By::Size, 80.0)]; t.sel.clear(); t.v.clear(); t.sx = 0.0; }
                let (new, rel) = (!t.ready, f.rel);
                t.ready = true;
                t.put(v);
                if !rel { t.resort(); }
                if new { t.sy = 0.0; t.cur = None; }
                self.redraw();
            }
        }
    }
    pub fn drain(&mut self) { while let Ok(g) = self.rx.try_recv() { self.got(g); } }
    // ---------- Вес папок ----------
    pub fn weigh(&mut self) {
        let t = self.tm();
        if t.find.is_some() || !t.ready { return; }
        let mut v = std::mem::take(&mut t.v);
        let r = weigh(t, &mut v);
        t.v = v;
        match r {
            None => self.timer(1, 120),
            Some(false) => {}
            Some(true) => {
                if self.tab().sort.by == By::Size || self.tab().sort.group == Some(By::Size) {
                    // Порядок пересобираем не чаще раза в секунду, чтобы строки не прыгали под рукой.
                    let busy = self.name.is_some() || !matches!(self.drag, Drag::No);
                    if !busy && self.resort.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) { self.resort = Some(Instant::now()); self.tm().resort(); } else { self.timer(1, 1000); }
                }
                self.redraw();
            }
        }
    }
    // ---------- Поиск ----------
    pub fn search(&mut self, q: &str) {
        if q.trim().is_empty() { self.no_find(); return; }
        if self.tab().find.as_ref().is_some_and(|f| f.text == q) { return; }
        self.mark();
        self.gen += 1;
        let (gen, opt, out) = (self.gen, self.opt, self.out.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let t = self.tm();
        let old = t.find.take();
        // Прежние находки (или сама папка) остаются на экране, пока не готовы новые: иначе список дёргается на каждой букве.
        let (here, total, mode, last, on) = old.as_ref().map_or((0, 0, 0, false, false), |f| (f.here, f.total, f.mode, f.last, f.on));
        if let Some(f) = old { f.stop.store(true, Ordering::Relaxed); if t.back.is_none() { t.back = Some((t.view, t.sort, t.cols.clone())); } }
        else { t.back = Some((t.view, t.sort, t.cols.clone())); }
        t.gen = gen; t.ready = false; t.err = None;
        t.find = Some(Find { text: q.into(), here, total, mode, last, stop: stop.clone(), rel: true, on });
        t.title = format!("{} — результаты поиска", q.trim());
        let dir = t.dir().unwrap_or("").to_string();
        let vols = glob(|g| { if !dir.is_empty() { g.index.of(&dir); } g.index.vols.clone() });
        load::search(vols, q.into(), dir, opt, gen, stop, out);
        self.caption();
        self.redraw();
    }
    pub fn no_find(&mut self) {
        let t = self.tm();
        if t.find.is_none() { return; }
        if let Some((v, s, c)) = t.back.take() { (t.view, t.sort, t.cols) = (v, s, c); }
        let l = t.loc.clone();
        let f = self.finder.focus;
        t_ready_off(self.tm());
        self.load(l);
        self.finder.focus = f;
    }
    // ---------- Вид папки ----------
    fn prefs(&self, l: &Loc) -> (View, Sort, Vec<(By, f32)>) {
        let mut r = (View::Details, Sort::default(), COLS.to_vec());
        if *l == Loc::Pc || *l == Loc::Home { r.0 = View::Tiles; return r; }
        let Loc::Dir(d) = l else { return r };
        let up = std::env::var("USERPROFILE").unwrap_or_default();
        let is = |n: &str| self.pins.iter().any(|p| p.name == n && same(&p.path, d));
        if is("Загрузки") || same(d, &join(&up, "Downloads")) { r.1 = Sort { by: By::Date, desc: true, group: Some(By::Date), gdesc: true }; }
        if is("Изображения") || is("Видео") || same(d, &join(&up, "Pictures")) || same(d, &join(&up, "Videos")) { r.0 = View::Large; }
        let s = Key::open(windows::Win32::System::Registry::HKEY_CURRENT_USER, &(glob(|g| g.reg.clone()) + r"\Folders")).and_then(|k| k.str(&d.to_lowercase()));
        if let Some(s) = s {
            let n: Vec<i32> = s.split(',').filter_map(|x| x.parse().ok()).collect();
            if n.len() >= 5 {
                let by = |i: i32| BYS.get(i as usize).copied();
                r.0 = VIEWS.get(n[0] as usize).copied().unwrap_or(View::Details);
                r.1 = Sort { by: by(n[1]).unwrap_or(By::Name), desc: n[2] == 1, group: by(n[3]), gdesc: n[4] == 1 };
                for (c, w) in r.2.iter_mut().zip(&n[5..]) { c.1 = (*w as f32 / 10.0).clamp(24.0, 2000.0); }
            }
        }
        r
    }
    pub fn save_prefs(&self) {
        let t = self.tab();
        if t.find.is_some() { return; }
        let Some(d) = t.dir() else { return };
        let ix = |b: By| BYS.iter().position(|x| *x == b).unwrap_or(0) as i32;
        let mut s = format!("{},{},{},{},{}", VIEWS.iter().position(|v| *v == t.view).unwrap(), ix(t.sort.by), t.sort.desc as i32, t.sort.group.map_or(-1, ix), t.sort.gdesc as i32);
        for c in &t.cols { s += &format!(",{}", (c.1 * 10.0) as i32); }
        if let Ok(k) = Key::create(windows::Win32::System::Registry::HKEY_CURRENT_USER, &(glob(|g| g.reg.clone()) + r"\Folders"), windows::Win32::System::Registry::KEY_WRITE) { let _ = k.set_str(&d.to_lowercase(), &s); }
    }
    pub fn set_view(&mut self, v: View) {
        if matches!(self.tab().loc, Loc::Home) && self.tab().find.is_none() { return; }
        let t = self.tm();
        t.view = v; t.dirty = true; t.sx = 0.0; t.sy = 0.0;
        self.save_prefs();
        self.layout();
        if let Some(c) = self.tab().cur { self.show(c); }
        self.redraw();
    }
    pub fn set_sort(&mut self, s: Sort) {
        let t = self.tm();
        t.sort = s;
        if let Some(f) = &mut t.find { f.rel = false; }
        t.resort();
        t.sy = 0.0;
        self.save_prefs();
        self.redraw();
    }
    pub fn sort_by(&mut self, by: By) {
        let s = self.tab().sort;
        let rel = self.tab().find.as_ref().is_some_and(|f| f.rel);
        // Вес и даты интереснее с большого конца.
        let desc = if s.by == by && !rel { !s.desc } else { matches!(by, By::Size | By::Date | By::Created) };
        self.set_sort(Sort { by, desc, ..s });
    }
    // ---------- Раскладка ----------
    /// Область списка без заголовков столбцов.
    /// Область сведений прячется, когда окну не хватает ширины.
    pub fn panel(&self) -> bool { self.info && self.w - self.tw - self.iw >= 200.0 }
    pub fn area(&self) -> R { let y = 136.0 + self.tab().head() + self.note_h(); r(self.tw, y, (self.w - self.tw - if self.panel() { self.iw } else { 0.0 }).max(40.0), (self.hh - 24.8 - y).max(20.0)) }
    /// Полоса с пояснением над находками.
    pub fn note(&self) -> Option<String> {
        let f = self.tab().find.as_ref().filter(|f| f.on)?;
        let busy = glob(|g| g.index.vols.iter().filter(|v| !v.ready.load(Ordering::Relaxed)).filter_map(|v| v.files()).map(|x| x.0).reduce(|a, b| a + b));
        if let Some(n) = busy { return Some(format!("Составляю список файлов диска, это нужно один раз. Просмотрено: {n}. Находки появляются по ходу.")); }
        // Полоса есть всегда, пока открыт поиск, — чтобы список под ней не прыгал.
        if self.tab().v.is_empty() { return Some("Найдено: 0".into()); }
        match f.mode { 1 => Some("По запросу ничего нет — показано для того же текста в другой раскладке клавиатуры.".into()), 2 => Some("Точных совпадений нет — показаны похожие имена.".into()), _ if f.total > f.here.max(self.tab().v.len()) => Some(format!("Показаны лучшие совпадения из {}. Уточните запрос, чтобы сузить список.", f.total)), _ => Some(format!("Найдено: {}", self.tab().v.len())) }
    }
    pub fn note_h(&self) -> f32 { if self.tab().find.is_some() && self.note().is_some() { 32.0 } else { 0.0 } }
    pub fn layout(&mut self) {
        let a = self.area();
        let Ui { tabs, at, cw, .. } = self;
        let t = &mut tabs[*at];
        if t.dirty || t.laid != (a.w, a.h) {
            t.laid = (a.w, a.h); t.dirty = false;
            let mut gr: Vec<(usize, String, bool)> = vec![];
            if let Some(f) = t.find.as_ref().filter(|f| f.on) { if t.loc != Loc::Home && t.loc != Loc::Pc { if f.here > 0 { gr.push((0, "В этой папке".into(), false)); } if t.v.len() > f.here { gr.push((f.here, "В остальных местах".into(), false)); } } }
            else if t.loc == Loc::Pc { if !t.v.is_empty() { gr.push((0, "Устройства и диски".into(), false)); } }
            else if let Some(g) = t.sort.group { let c = Clock::now(); for (i, e) in t.v.iter().enumerate() { let n = group_of(e, g, &c).1; if gr.last().is_none_or(|x| x.1 != n) { gr.push((i, n, false)); } } }
            for g in &mut gr { g.2 = t.folded.contains(&g.1); }
            let list_w = if t.view == View::List { t.v.iter().map(|e| cw.w(e.label(), 12.0)).fold(0.0, f32::max).clamp(60.0, 400.0) + 60.0 } else { 0.0 };
            let (view, v) = (t.view, &t.v);
            t.grid = Grid::new(In { view, n: v.len(), groups: gr, w: a.w, h: a.h, cols_w: t.cols.iter().map(|c| c.1).sum(), list_w,
                lines: &mut |i| match view { View::Large | View::Medium => cw.lines(v[i].label(), 12.0, view_w(view) - 11.2).min(2), View::Tiles => (!v[i].dir() && !v[i].name.to_lowercase().ends_with(".zip") || v[i].free.is_some()) as u32, _ => 1 } });
        }
        let h = t.content();
        t.sy = t.sy.clamp(0.0, (h - a.h as f64).max(0.0));
        t.sx = t.sx.clamp(0.0, (t.grid.w - a.w).max(0.0));
        if t.loc == Loc::Home { t.sx = 0.0; }
    }
    /// Прямоугольник элемента в окне.
    pub fn rect(&self, i: usize) -> Option<R> {
        let (a, t) = (self.area(), self.tab());
        let (x, y, w, h) = if t.is_home() {
            let c = home_cols(a.w);
            let fav = i >= t.np;
            if t.folded.contains(if fav { "home1" } else { "home0" }) || fav && self.shared { return None; }
            let (k, y0) = if fav { (i - t.np, t.home2(a.w) + 64.0) } else { (i, 44.0) };
            (((a.w - c as f32 * 284.0) / 2.0 - 3.6).max(11.2) + (k % c) as f32 * 284.0, y0 as f64 + (k / c) as f64 * 60.8, 276.0, 58.4)
        } else { t.grid.rect(i)? };
        Some(r(a.x + x - t.sx, (a.y as f64 + y - t.sy) as f32, w, h))
    }
    pub fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        let (a, t) = (self.area(), self.tab());
        if !a.has(x, y) { return None; }
        if t.is_home() { return (0..t.v.len()).find(|i| self.rect(*i).is_some_and(|q| q.has(x, y))); }
        t.grid.at(x - a.x + t.sx, (y - a.y) as f64 + t.sy)
    }
    pub fn show(&mut self, i: usize) {
        self.layout();
        let a = self.area();
        let Some(q) = self.rect(i) else { return };
        let t = self.tm();
        if q.y < a.y { t.sy -= (a.y - q.y) as f64 + if i == 0 { 50.0 } else { 0.0 }; } else if q.bottom() > a.bottom() { t.sy += (q.bottom() - a.bottom()) as f64; }
        if t.view == View::List { if q.x < a.x { t.sx -= a.x - q.x; } else if q.right() > a.right() { t.sx += q.right() - a.right(); } }
        self.layout();
    }
    // ---------- Дерево ----------
    pub fn rows(&mut self) {
        let mut v: Vec<Row> = vec![];
        let n = |name: &str, path: &str, pin| Node { name: name.into(), path: path.into(), pin };
        let sep = || Row { node: Node { name: String::new(), path: String::new(), pin: false }, loc: Loc::Home, depth: 0, sep: true, open: None, ic: Ic::Folder };
        v.push(Row { node: n("Главная", HOME, false), loc: Loc::Home, depth: 0, sep: false, open: None, ic: Ic::Path(HOME.into()) });
        for c in &self.cloud { self.branch(&mut v, c, 0, Some(Ic::Path(c.path.as_str().into()))); }
        if !self.pins.is_empty() { v.push(sep()); for p in &self.pins { v.push(Row { node: p.clone(), loc: Loc::Dir(p.path.clone()), depth: 0, sep: false, open: None, ic: Ic::Path(p.path.as_str().into()) }); } }
        v.push(sep());
        let open = !self.open.contains("-pc");
        v.push(Row { node: n("Этот компьютер", PC, false), loc: Loc::Pc, depth: 0, sep: false, open: Some(open), ic: Ic::Path(PC.into()) });
        if open { for d in &self.drives { let p = d.full(""); if p.len() == 3 { self.branch(&mut v, &n(&d.name, &p, false), 1, Some(Ic::Path(p.as_str().into()))); } } }
        self.rows = v;
    }
    fn branch(&self, v: &mut Vec<Row>, n: &Node, depth: u8, ic: Option<Ic>) {
        let k = n.path.to_lowercase();
        let open = self.open.contains(&k);
        let ic = ic.unwrap_or(Ic::Folder);
        let has = self.subs.get(&k).is_none_or(|s| !s.is_empty());
        v.push(Row { node: n.clone(), loc: Loc::Dir(n.path.clone()), depth, sep: false, open: has.then_some(open), ic });
        if open { if let Some(s) = self.subs.get(&k) { for c in s { self.branch(v, c, depth + 1, None); } } }
    }
    pub fn toggle(&mut self, i: usize) {
        let Some(q) = self.rows.get(i) else { return };
        let k = if q.loc == Loc::Pc { "-pc".into() } else { q.node.path.to_lowercase() };
        let p = q.node.path.clone();
        if !self.open.remove(&k) { self.open.insert(k.clone()); if k != "-pc" { load::kids(p, self.opt, self.out.clone()); } }
        self.rows();
        self.redraw();
    }
    /// Строка дерева, отвечающая открытой папке.
    pub fn tree_sel(&self) -> Option<usize> {
        let l = &self.tab().loc;
        if let Some(i) = self.rows.iter().position(|q| !q.sep && match (&q.loc, l) { (Loc::Dir(a), Loc::Dir(b)) => same(a, b), (a, b) => a == b }) { return Some(i); }
        let Loc::Dir(d) = l else { return None };
        let mut best: Option<(usize, usize)> = None;
        for (i, q) in self.rows.iter().enumerate() { if let (Loc::Dir(a), false) = (&q.loc, q.node.pin) { if under(d, a) && best.is_none_or(|b| b.1 < a.len()) { best = Some((i, a.len())); } } }
        best.map(|b| b.0)
    }
    // ---------- Имя, адрес ----------
    pub fn rename(&mut self) {
        let Some(i) = self.tab().cur.filter(|i| self.tab().sel.get(*i) == Some(&true)) else { return };
        if self.tab().v[i].free.is_some() { return; }
        self.show(i);
        let e = &self.tab().v[i];
        let mut ed = Edit::default();
        let (n, x) = (e.name.to_string(), if self.opt.exts && !e.dir() { e.ext().chars().count() } else { 0 });
        let n = if self.opt.exts || e.dir() { n } else { e.label().to_string() };
        ed.set(&n);
        ed.focus = true;
        // Выделяется имя без расширения.
        ed.key(VK_HOME.0 as u32);
        let k = n.chars().count();
        ed.pick(0, if x < k { k - x } else { k });
        self.name = Some((i, ed, r(0.0, 0.0, 0.0, 0.0)));
        self.redraw();
    }
    pub fn end_name(&mut self, ok: bool) {
        let Some((i, ed, _)) = self.name.take() else { return };
        self.redraw();
        let t = self.tab();
        let Some(e) = t.v.get(i) else { return };
        let mut n = ed.text().trim_end_matches(['.', ' ']).trim_start().to_string();
        if !self.opt.exts && !e.dir() && e.show.is_some() { n += e.ext(); }
        if !ok || n.is_empty() || n == *e.name { return; }
        if bad_name(&n) { self.modal = Some(message("Имя файла не должно содержать следующих знаков:\n\\ / : * ? \" < > |", "Переименование")); return; }
        let (old, new) = (e.ext().to_lowercase(), ext(&n).to_lowercase());
        let p = t.full(i);
        load::release(&[p.clone()]);
        if !e.dir() && old != new && self.opt.exts && !old.is_empty() {
            let h = self.h.0 as isize;
            self.modal = Some(Box::new(move |_| unsafe { if MessageBoxW(Some(HWND(h as _)), windows::core::w!("После изменения расширения файл может перестать открываться.\n\nИзменить расширение?"), windows::core::w!("Переименование"), MB_YESNO | MB_ICONWARNING) == IDYES { ops::run(HWND(h as _), ops::Op::Rename(p, n)); } 0 }));
        } else { ops::run(self.h, ops::Op::Rename(p, n)); }
    }
    pub fn edit_addr(&mut self) {
        let s = match &self.tab().loc { Loc::Dir(d) => d.clone(), Loc::Pc => "Этот компьютер".into(), Loc::Home => "Главная".into() };
        self.addr.set(&s); self.addr.select_all(); self.addr.focus = true; self.addr_on = true; self.finder.focus = false;
        self.redraw();
    }
    fn enter_addr(&mut self) {
        let s = self.addr.text();
        let s = s.trim().trim_matches('"');
        let rel = self.tab().dir().map(|d| join(d, s));
        if let Some(l) = parse_loc(s).filter(|_| !s.starts_with('.')).or_else(|| rel.as_deref().and_then(parse_loc)) { self.go(l); return; }
        if s.is_empty() { self.addr_on = false; return; }
        self.addr_on = false; self.addr.focus = false;
        // «cmd», «notepad» и адреса сайтов: как в Windows, запускаются из открытой папки.
        let (f, a) = if std::path::Path::new(&expand(s)).exists() { (expand(s), None) } else { match s.split_once(' ') { Some((a, b)) => (a.to_string(), Some(b.to_string())), None => (s.to_string(), None) } };
        ops::exec(self.h, &f, None, a.as_deref(), self.tab().dir().map(str::to_string).or_else(|| std::env::var("USERPROFILE").ok()));
    }
    // ---------- Действия ----------
    pub fn files(&self) -> Vec<String> { let t = self.tab(); t.picked().into_iter().map(|i| t.full(i)).collect() }
    pub fn activate(&mut self) {
        let v = self.tab().picked();
        let one = v.len() == 1;
        for i in v.into_iter().take(15) {
            let (p, d, e) = { let t = self.tab(); (t.full(i), t.v[i].dir(), t.v[i].ext().to_lowercase()) };
            let l = if d { if p.starts_with("::") || p.starts_with(r"\\?\") { ops::exec(self.h, "explorer.exe", None, Some(&p), None); continue; } Some(p.clone()) } else if e == ".lnk" { ops::link_dir(&p) } else { None };
            match l { Some(l) if one => { self.go(Loc::Dir(l)); return; } Some(l) => self.new_tab(Loc::Dir(l), false), None => ops::open(self.h, &p, None) }
        }
    }
    pub fn client_px(&self, x: f32, y: f32) -> (i32, i32) { let s = scale(self.h); let mut p = POINT { x: (x * s) as i32, y: (y * s) as i32 }; unsafe { let _ = ClientToScreen(self.h, &mut p); } (p.x, p.y) }
    pub fn mark_cut(&mut self, v: Vec<String>) { self.cut = (v.into_iter().map(|x| x.to_lowercase()).collect(), unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }); }
    fn typing(&mut self, c: char) {
        if self.typed.1.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) { self.typed.0.clear(); }
        if self.typed.0.is_empty() && c == ' ' { return; }
        self.typed.0.extend(c.to_lowercase());
        self.typed.1 = Some(Instant::now());
        let t = self.tab();
        let n = t.v.len();
        if n == 0 { return; }
        // Одна и та же буква подряд перебирает элементы на эту букву.
        let one = { let mut i = self.typed.0.chars(); let f = i.next().unwrap(); i.all(|c| c == f).then_some(f) };
        let q = one.map_or_else(|| self.typed.0.clone(), String::from);
        let from = t.cur.map_or(0, |c| if one.is_some() { c + 1 } else { c });
        if let Some(i) = (0..n).map(|k| (from + k) % n).find(|i| t.v[*i].label().to_lowercase().starts_with(&q)) { self.tm().only(i); self.show(i); self.redraw(); }
    }
    pub fn zone(&self, x: f32, y: f32) -> Option<Z> { self.zones.iter().rev().find(|z| z.0.has(x, y)).map(|z| z.1) }
    pub fn zone_rect(&self, z: Z) -> R { self.zones.iter().find(|q| q.1 == z).map_or(r(0.0, 0.0, 0.0, 0.0), |q| q.0) }
    fn scroll(&mut self, dy: f64, dx: f32) { self.end_name(true); let t = self.tm(); t.sy += dy; t.sx += dx; self.layout(); let (x, y) = self.mouse; self.over = self.item_at(x, y).filter(|_| self.zone(x, y).is_none()); self.tip = None; self.redraw(); }

    fn mouse_down(&mut self, x: f32, y: f32, dbl: bool, cx: &Ctx) {
        self.tip = None; self.timer(4, 0);
        self.armed = None; self.timer(2, 0);
        if self.menu.is_some() { let z = self.zone(x, y); let same = self.menu.as_ref().is_some_and(|m| m.from == z && z.is_some()); self.close_menu(); if same { return; } }
        if let Some((_, e, q)) = &mut self.name { if q.has(x, y) { let w = &mut self.cw; e.click(|s| w.w(s, 12.0), x - q.x - 4.0, shift()); self.drag = Drag::Name; cx.capture(true); self.redraw(); return; } self.end_name(true); }
        let z = self.zone(x, y);
        if z != Some(Z::Find) { self.finder.focus = false; }
        if z != Some(Z::Addr) && self.addr_on { self.addr_on = false; self.addr.focus = false; }
        self.down = z;
        match z {
            Some(Z::Tab(i)) => { self.pick_tab(i); self.drag = Drag::Tab(i); cx.capture(true); }
            Some(Z::Addr) => { if self.addr_on { if dbl { self.addr.select_all(); } else { let a = self.zone_rect(Z::Addr); let w = &mut self.cw; self.addr.click(|s| w.w(s, 14.0), x - a.x - 9.6, shift()); self.drag = Drag::Addr; cx.capture(true); } } else { self.edit_addr(); self.down = None; } }
            Some(Z::Find) => { if !self.finder.focus { self.finder.focus = true; self.finder.select_all(); } else if dbl { self.finder.select_all(); } else { let a = self.zone_rect(Z::Find); let w = &mut self.cw; self.finder.click(|s| w.w(s, 14.0), x - a.x - 14.4, shift()); self.drag = Drag::Find; cx.capture(true); } }
            Some(Z::Split) => { self.drag = Drag::Split; cx.capture(true); }
            Some(Z::InfoSplit) => { self.drag = Drag::Info; cx.capture(true); }
            Some(Z::HeadX(c)) => { if dbl { self.fit_col(c); } else { self.drag = Drag::Col(c, x, self.tab().cols[c].1); cx.capture(true); } }
            Some(Z::VBar) => { let b = self.zone_rect(Z::VBar); if !(y >= b.y + self.grip && y <= b.y + self.grip + self.grip2) { self.vbar(y - b.y - self.grip2 / 2.0); } let g = y - b.y - self.grip; self.drag = Drag::VBar(g); cx.capture(true); }
            Some(Z::HBar) => { self.drag = Drag::HBar(x + self.tab().sx * -1.0 * (self.area().w / self.tab().grid.w.max(1.0))); cx.capture(true); }
            Some(Z::Group(g)) if self.tab().is_home() => { let k = format!("home{g}"); let t = self.tm(); if !t.folded.remove(&k) { t.folded.insert(k); } }
            Some(Z::Group(g)) => { let tw = self.tw; let t = self.tm(); if let Some(h) = t.grid.heads.get(g).map(|h| (h.title.clone(), h.first, h.n)) { if x < tw + 28.0 || dbl { if !t.folded.remove(&h.0) { t.folded.insert(h.0); } t.dirty = true; } else { if !ctrl() { t.sel.fill(false); } for i in h.1..h.1 + h.2 { t.sel[i] = true; } } } }
            Some(Z::TreeX(i)) => self.toggle(i),
            Some(Z::Tree(i)) if dbl && self.rows[i].open.is_some() => self.toggle(i),
            Some(_) => {}
            None => {
                if !self.area().has(x, y) { self.redraw(); return; }
                match self.item_at(x, y) {
                    Some(_) if dbl => { self.activate(); }
                    Some(i) => {
                        let (c, s) = (ctrl(), shift());
                        let solo = self.active && self.tab().sel[i] && self.tab().npicked() == 1 && self.tab().cur == Some(i) && !c && !s && !self.quiet;
                        let t = self.tm();
                        if s { t.range(i, c); } else if c { t.sel[i] = !t.sel[i]; t.cur = Some(i); t.anchor = i; } else if !t.sel[i] { t.only(i); } else { t.cur = Some(i); }
                        if solo && self.on_name(i, x, y) { self.armed = Some(i); }
                        self.drag = Drag::Item(x, y, i);
                        cx.capture(true);
                    }
                    None => {
                        let keep = ctrl() || shift();
                        let a = self.area();
                        let t = self.tm();
                        if !keep { t.sel.fill(false); }
                        self.drag = Drag::Marq { x: x - a.x + t.sx, y: (y - a.y) as f64 + t.sy, base: t.sel.clone(), flip: ctrl() };
                        cx.capture(true);
                    }
                }
            }
        }
        self.quiet = false;
        self.redraw();
    }
    fn on_name(&self, i: usize, x: f32, y: f32) -> bool { let (t, Some(q)) = (self.tab(), self.rect(i)) else { return false }; let p = parts(t.view, q.w, q.h).1; let w = if t.view == View::Details { t.cols[0].1 - 40.0 } else { p.w }; !t.is_home() && t.v[i].free.is_none() && r(q.x + p.x, q.y + p.y, w, p.h.max(18.0)).has(x, y) }
    fn vbar(&mut self, top: f32) { let a = self.area(); let k = self.tab().content() / a.h as f64; self.tm().sy = top as f64 * k; self.layout(); self.redraw(); }
    fn fit_col(&mut self, c: usize) {
        let (by, n) = (self.tab().cols[c].0, self.tab().v.len().min(3000));
        let mut m = self.cw.w(by.title(), 12.0) + 14.0;
        for i in 0..n { let s = crate::draw::cell(&self.tab().v[i], by); m = m.max(self.cw.w(&s, 12.0) + if by == By::Name { 48.0 } else { 16.0 }); }
        self.tm().cols[c].1 = m.clamp(40.0, 900.0); self.tm().dirty = true; self.save_prefs();
    }
    fn mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        match &self.drag {
            Drag::No => {
                let z = self.zone(x, y);
                let o = if z.is_none() { self.item_at(x, y) } else { None };
                if z != self.hot || o != self.over { self.hot = z; self.over = o; self.tip = None; self.redraw(); self.timer(4, if z.is_some() || o.is_some() { 600 } else { 0 }); }
            }
            Drag::Item(a, b, _) => if (x - a).abs() > 4.0 || (y - b).abs() > 4.0 {
                self.drag = Drag::No; self.armed = None; self.down = None;
                let v: Vec<String> = self.files().into_iter().filter(|p| !p.starts_with("::")).collect();
                if !v.is_empty() { self.modal = Some(Box::new(move |_| { unsafe { let _ = ReleaseCapture(); } ops::drag(&v); 0xF010 })); }
            },
            Drag::Marq { .. } => { self.marquee(); let a = self.area(); if y < a.y || y > a.bottom() || x < a.x || x > a.right() { self.timer(3, 30); } else { self.timer(3, 0); } }
            Drag::VBar(g) => { let b = self.zone_rect(Z::VBar); let t = y - b.y - g; self.vbar(t); }
            Drag::HBar(g) => { let k = self.tab().grid.w / self.area().w; let v = (x - g) * k; self.tm().sx = v; self.layout(); self.redraw(); }
            Drag::Split => { self.tw = (x + 1.0).clamp(60.0, (self.w - 240.0).max(80.0)); self.redraw(); }
            Drag::Info => { self.iw = (self.w - x).clamp(200.0, (self.w - self.tw - 200.0).max(220.0)); self.redraw(); }
            Drag::Col(c, x0, w0) => { let (c, v) = (*c, (w0 + x - x0).max(24.0)); self.tm().cols[c].1 = v; self.tm().dirty = true; self.redraw(); }
            Drag::Tab(i) => { let i = *i; if let Some(Z::Tab(j)) = self.zone(x, 24.0) { let (a, b) = (self.zone_rect(Z::Tab(j)), i); if j != b && (x - a.x - a.w / 2.0) * (j as f32 - b as f32) > 0.0 { self.tabs.swap(i, j); self.at = j; self.drag = Drag::Tab(j); self.redraw(); } } }
            Drag::Addr => { let a = self.zone_rect(Z::Addr); let w = &mut self.cw; self.addr.click(|s| w.w(s, 14.0), x - a.x - 9.6, true); self.redraw(); }
            Drag::Find => { let a = self.zone_rect(Z::Find); let w = &mut self.cw; self.finder.click(|s| w.w(s, 14.0), x - a.x - 14.4, true); self.redraw(); }
            Drag::Name => { if let Some((_, e, q)) = &mut self.name { let w = &mut self.cw; e.click(|s| w.w(s, 12.0), x - q.x - 4.0, true); } self.redraw(); }
        }
    }
    /// Рамка выделения в координатах содержимого.
    pub fn frame(&self) -> Option<(f32, f64, f32, f64)> {
        let Drag::Marq { x, y, .. } = &self.drag else { return None };
        let (a, t) = (self.area(), self.tab());
        let (mx, my) = (self.mouse.0.clamp(a.x, a.right()) - a.x + t.sx, (self.mouse.1.clamp(a.y, a.bottom()) - a.y) as f64 + t.sy);
        Some((x.min(mx), y.min(my), x.max(mx), y.max(my)))
    }
    fn marquee(&mut self) {
        let Some(f) = self.frame() else { return };
        let Drag::Marq { base, flip, .. } = &self.drag else { return };
        let (mut s, flip) = (base.clone(), *flip);
        let mut last = None;
        if self.tab().is_home() { let a = self.area(); let t = self.tab(); for i in 0..t.v.len() { if let Some(q) = self.rect(i) { let (qx, qy) = (q.x - a.x, (q.y - a.y) as f64 + t.sy); if qx < f.2 && qx + q.w > f.0 && qy < f.3 && qy + q.h as f64 > f.1 { s[i] = true; } } } }
        else { self.tab().grid.within(f.0, f.1, f.2, f.3, |i| { if i < s.len() { s[i] = if flip { !s[i] } else { true }; last = Some(i); } }); }
        let t = self.tm();
        t.sel = s;
        if last.is_some() { t.cur = last; }
        self.redraw();
    }
    fn mouse_up(&mut self, x: f32, y: f32, cx: &Ctx) {
        cx.capture(false);
        self.timer(3, 0);
        let (d, z) = (std::mem::replace(&mut self.drag, Drag::No), self.zone(x, y));
        let dn = self.down.take();
        match d {
            Drag::Item(_, _, i) => { if !ctrl() && !shift() && self.tab().npicked() > 1 { self.tm().only(i); } if self.armed.is_some() { self.timer(2, unsafe { GetDoubleClickTime() } + 50); } }
            Drag::Split => self.save_u32("Tree", (self.tw * 10.0) as u32),
            Drag::Col(..) => self.save_prefs(),
            Drag::Marq { .. } => {}
            _ => if dn.is_some() && dn == z { self.click(z.unwrap()); }
        }
        self.redraw();
    }
    fn click(&mut self, z: Z) {
        match z {
            Z::TabX(i) => self.close_tab(i),
            Z::NewTab => self.new_tab(start_loc(), true),
            Z::Nav(0) => self.step(-1), Z::Nav(1) => self.step(1), Z::Nav(2) => self.up(), Z::Nav(_) => self.refresh(),
            Z::Crumb(i) => { let l = self.tab().crumbs[i].1.clone(); if self.tab().find.is_some() || l != self.tab().loc { self.go(l); } }
            Z::Root | Z::Dots | Z::Chev(_) => self.crumb_menu(z),
            Z::FindX => { self.finder.set(""); self.no_find(); }
            Z::Cmd(c) => self.command(c),
            Z::Tree(i) => { let l = self.rows[i].loc.clone(); if self.tab().loc != l || self.tab().find.is_some() { self.go(l); } }
            Z::Head(c) => { let b = self.tab().cols[c].0; self.sort_by(b); }
            Z::Pill(b) => self.shared = b,
            Z::Mode(0) => self.set_view(View::Details), Z::Mode(_) => self.set_view(View::Large),
            _ => {}
        }
    }
    fn arrows(&mut self, dx: i32, dy: i32, page: bool) {
        self.layout();
        let ah = self.area().h;
        let t = self.tab();
        if t.v.is_empty() { return; }
        let i = match t.cur { None => t.grid.first().unwrap_or(0), Some(c) if t.is_home() => { let k = home_cols(self.area().w) as i32; (c as i32 + dx + dy * k).clamp(0, t.v.len() as i32 - 1) as usize } Some(c) => t.grid.step(c, dx, dy, page.then_some(ah)) };
        self.to(i);
    }
    fn to(&mut self, i: usize) {
        let t = self.tm();
        if i >= t.v.len() { return; }
        if shift() { t.range(i, ctrl()); } else if ctrl() { t.cur = Some(i); } else { t.only(i); }
        self.show(i);
        self.redraw();
    }
    fn key(&mut self, k: u32) {
        let (c, s) = (ctrl(), shift());
        let alt = unsafe { GetKeyState(VK_MENU.0 as i32) < 0 };
        self.tip = None;
        if self.menu.is_some() { self.menu_key(k); return; }
        let vk = VIRTUAL_KEY(k as u16);
        if let Some((_, e, _)) = &mut self.name {
            match vk { VK_RETURN => self.end_name(true), VK_ESCAPE => self.end_name(false), VK_TAB => { let i = self.name.as_ref().unwrap().0; self.end_name(true); let n = self.tab().v.len(); let j = if s { (i + n - 1) % n } else { (i + 1) % n }; self.tm().only(j); self.rename(); } _ => { e.key(k); } }
            self.redraw(); return;
        }
        if self.addr_on && !(alt || vk == VK_F5) {
            match vk { VK_RETURN => self.enter_addr(), VK_ESCAPE => { self.addr_on = false; self.addr.focus = false; } _ => { self.addr.key(k); } }
            self.redraw(); return;
        }
        if self.finder.focus && !alt && vk != VK_F5 && !(c && matches!(k as u8, b'W' | b'T' | b'N' | b'F' | b'L')) && vk != VK_F3 {
            match vk {
                VK_ESCAPE => { if self.finder.is_empty() { self.finder.focus = false; } else { self.finder.set(""); self.no_find(); } }
                // Стрелка вниз и Enter переводят к найденному.
                VK_DOWN | VK_RETURN | VK_TAB => { self.finder.focus = false; if !self.tab().v.is_empty() { self.to(0); } }
                _ => { if self.finder.key(k) == Some(true) { let q = self.finder.text(); self.search(&q); } }
            }
            self.redraw(); return;
        }
        let l = k as u8;
        match vk {
            VK_UP if alt => self.up(), VK_LEFT if alt => self.step(-1), VK_RIGHT if alt => self.step(1), VK_BACK => self.step(-1),
            VK_RETURN if alt => self.command(crate::menus::PROPS),
            VK_RETURN if c => { for p in self.files() { if std::path::Path::new(&p).is_dir() { self.new_tab(Loc::Dir(p), false); } } }
            VK_RETURN => self.activate(),
            VK_UP => self.arrows(0, -1, false), VK_DOWN => self.arrows(0, 1, false), VK_LEFT => self.arrows(-1, 0, false), VK_RIGHT => self.arrows(1, 0, false),
            VK_PRIOR => self.arrows(0, -1, true), VK_NEXT => self.arrows(0, 1, true),
            VK_HOME => self.to(0), VK_END => { let n = self.tab().v.len(); if n > 0 { self.to(self.tab().grid.last().unwrap_or(n - 1)); } }
            VK_SPACE if c => { let t = self.tm(); if let Some(i) = t.cur { t.sel[i] = !t.sel[i]; } }
            VK_DELETE => self.delete(s), VK_F2 => self.rename(), VK_F3 => { self.finder.focus = true; self.finder.select_all(); } VK_F4 => self.edit_addr(), VK_F5 => self.refresh(),
            VK_F11 => unsafe { let _ = ShowWindow(self.h, if IsZoomed(self.h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }); },
            VK_ESCAPE => { let t = self.tm(); t.sel.fill(false); self.cut.0.clear(); }
            VK_APPS => self.key_menu(false), VK_F10 if s => self.key_menu(true),
            VK_TAB if c => { let n = self.tabs.len(); let i = if s { (self.at + n - 1) % n } else { (self.at + 1) % n }; self.pick_tab(i); }
            _ if alt && l == b'D' => self.edit_addr(),
            _ if alt && l == b'P' => self.command(crate::menus::INFO),
            _ if c && s => match l { b'N' => self.command(crate::menus::NEWDIR), b'C' => self.command(crate::menus::PATHS), b'1'..=b'8' => self.set_view(VIEWS[(l - b'1') as usize]), _ => {} },
            _ if c && !alt => match l {
                b'A' => { let t = self.tm(); t.sel.fill(true); } b'C' => self.command(crate::menus::COPY), b'X' => self.command(crate::menus::CUT), b'V' => self.command(crate::menus::PASTE), b'Z' => ops::undo(self.h), b'D' => self.delete(false),
                b'T' => self.new_tab(start_loc(), true), b'W' => self.close_tab(self.at), b'N' => { let l = self.tab().loc.clone(); crate::window(Some(l), vec![]); }
                b'L' => self.edit_addr(), b'F' | b'E' => { self.finder.focus = true; self.finder.select_all(); } b'R' => self.refresh(),
                b'1'..=b'9' => { let i = if l == b'9' { self.tabs.len() - 1 } else { (l - b'1') as usize }; self.pick_tab(i); }
                _ => {} },
            _ => {}
        }
        self.redraw();
    }
    pub fn delete(&mut self, forever: bool) {
        let v = self.files();
        if v.is_empty() || self.tab().loc == Loc::Pc && self.tab().find.is_none() || self.tab().is_home() { return; }
        load::release(&v);
        ops::run(self.h, ops::Op::Delete(v, forever));
    }
    fn after(&mut self) {
        for (v, rename) in ops::done(self.h) {
            if let Some(d) = self.tab().dir() { if v.iter().any(|p| parent(p).is_some_and(|q| same(&q, d))) && self.tab().find.is_none() { self.reveal(v, rename); } }
        }
        for t in &self.tabs { if let Some(h) = &t.hold { h.0.again(); } }
        if self.tab().find.is_some() { self.refresh(); }
        if let Some(d) = self.tab().dir().map(str::to_string) { if let Some(v) = glob(|g| g.index.of(&d)) { v.touch(&d); } }
    }
}
fn t_ready_off(t: &mut Tab) { t.ready = false; }
pub fn message(s: &str, t: &str) -> Modal { let (s, t) = (w(s), w(t)); Box::new(move |h| unsafe { MessageBoxW(Some(h), PCWSTR(s.as_ptr()), PCWSTR(t.as_ptr()), MB_OK | MB_ICONINFORMATION); 0 }) }
pub fn view_w(v: View) -> f32 { match v { View::Large => 104.8, View::Medium => 74.4, _ => 218.4 } }
pub fn home_cols(w: f32) -> usize { (((w - 18.4) / 284.0) as usize).max(1) }
/// Что показывать в новой вкладке: настройка Windows «Открывать проводник для».
pub fn start_loc() -> Loc { if adv("LaunchTo") == Some(1) { Loc::Pc } else { Loc::Home } }
impl Tab {
    /// Где начинается второй раздел «Главной».
    pub fn home2(&self, w: f32) -> f32 { if self.folded.contains("home0") { 44.0 } else { 44.0 + self.np.div_ceil(home_cols(w)) as f32 * 60.8 } }
    pub fn is_home(&self) -> bool { self.loc == Loc::Home && !self.find.as_ref().is_some_and(|f| f.on) }
    pub fn content(&self) -> f64 { if self.is_home() { let w = self.laid.0; let f = (self.v.len() - self.np.min(self.v.len())).div_ceil(home_cols(w)); self.home2(w) as f64 + if f > 0 { 72.0 + f as f64 * 60.8 } else { 300.0 } }
 else { self.grid.h } }
}
/// Проставляет веса папок. `None` — индекс занят, `Some(true)` — что-то изменилось.
fn weigh(t: &Tab, v: &mut [Entry]) -> Option<bool> {
    let Some(d) = t.dir() else { return Some(false) };
    let Some(vol) = glob(|g| g.index.of(d)) else { return Some(false) };
    let mut m: HashMap<String, (u64, Known)> = HashMap::new();
    vol.kids(d, |n, s| { m.insert(n.into(), (s.size, if s.deny { Known::Deny } else if s.done { Known::Done } else { Known::Part })); })?;
    let mut ch = false;
    for e in v.iter_mut().filter(|e| e.dir()) { if let Some(x) = m.get(&*e.name) { if (e.size, e.known) != *x { (e.size, e.known) = *x; ch = true; } } }
    Some(ch)
}
fn crumbs(l: &Loc) -> Vec<(String, Loc)> {
    match l {
        Loc::Home => vec![("Главная".into(), Loc::Home)], Loc::Pc => vec![("Этот компьютер".into(), Loc::Pc)],
        Loc::Dir(d) => {
            let mut v = vec![]; let mut p = Some(d.clone());
            while let Some(q) = p {
                let n = if q.len() == 3 { drive_name(&q) } else { localized(&q).unwrap_or_else(|| leaf(&q).into()) };
                p = parent(&q);
                v.push((n, Loc::Dir(q)));
            }
            if !d.starts_with(r"\\") { v.push(("Этот компьютер".into(), Loc::Pc)); }
            v.reverse(); v
        }
    }
}
fn drive_name(p: &str) -> String { display_name(p).unwrap_or_else(|| p.into()) }
/// Имя папки на языке Windows («Пользователи» вместо Users), если оно задано.
fn localized(p: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::GetFileAttributesW;
    let a = unsafe { GetFileAttributesW(PCWSTR(w(&long(p)).as_ptr())) };
    if a == u32::MAX || a & 5 == 0 { return None; }
    display_name(p)
}

impl App for Ui {
    fn theme(&self) -> Theme { self.t }
    fn min_size(&self) -> (f32, f32) { (480.0, 320.0) }
    fn modal(&mut self) -> Option<Modal> { self.modal.take() }
    fn hit(&self, x: f32, y: f32, w: f32) -> Hit { if y < 40.8 && self.zone(x, y).is_some() { return Hit::Client; } caption_hit(x, y, w, 40.8, true) }
    fn cursor(&self) -> Option<PCWSTR> {
        if let Some((_, _, q)) = &self.name { if q.has(self.mouse.0, self.mouse.1) { return Some(IDC_IBEAM); } }
        match self.hot { Some(Z::Split | Z::HeadX(_) | Z::InfoSplit) => Some(IDC_SIZEWE), Some(Z::Find) => Some(IDC_IBEAM), Some(Z::Addr) if self.addr_on => Some(IDC_IBEAM), _ => match self.drag { Drag::Split | Drag::Col(..) | Drag::Info => Some(IDC_SIZEWE), _ => None } }
    }
    fn close(&mut self, _: &Ctx) -> bool { self.end_name(true); true }
    fn paint(&mut self, g: &mut Gfx, cx: &Ctx) { self.drain(); self.draw(g, cx); }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        self.drain();
        match e {
            Ev::Move(x, y) => self.mouse_move(x, y),
            Ev::Leave => { if matches!(self.drag, Drag::No) { self.hot = None; self.over = None; self.mouse = (-1.0, -1.0); self.tip = None; self.timer(4, 0); self.redraw(); } }
            Ev::Down(x, y, d) => self.mouse_down(x, y, d, cx),
            Ev::Up(x, y) => self.mouse_up(x, y, cx),
            Ev::RDown(x, y) => {
                self.close_menu(); self.end_name(true); self.tip = None;
                if self.zone(x, y).is_none() && self.area().has(x, y) { match self.item_at(x, y) { Some(i) => { if !self.tab().sel[i] { self.tm().only(i); } else { self.tm().cur = Some(i); } } None => self.tm().sel.fill(false) } }
                self.redraw();
            }
            Ev::RUp(x, y) => self.context(x, y),
            Ev::Middle(x, y) => match self.zone(x, y) {
                Some(Z::Tab(i) | Z::TabX(i)) => self.close_tab(i),
                Some(Z::Tree(i)) => { let l = self.rows[i].loc.clone(); self.new_tab(l, false); self.redraw(); }
                Some(Z::Crumb(i)) => { let l = self.tab().crumbs[i].1.clone(); self.new_tab(l, false); self.redraw(); }
                None => { if let Some(i) = self.item_at(x, y) { if self.tab().v[i].dir() { let p = self.tab().full(i); self.new_tab(Loc::Dir(p), false); self.redraw(); } } }
                _ => {}
            },
            Ev::Side(f) => self.step(if f { 1 } else { -1 }),
            Ev::Wheel(n) => {
                self.close_menu();
                if self.mouse.0 < self.tw && self.mouse.0 >= 0.0 && self.mouse.1 > 136.0 { self.tsy = (self.tsy - n * 72.0).max(0.0); self.redraw(); return; }
                if ctrl() { let i = VIEWS.iter().position(|v| *v == self.tab().view).unwrap() as i32; self.set_view(VIEWS[(i - n.signum() as i32).clamp(0, 7) as usize]); return; }
                if shift() { self.step(if n > 0.0 { 1 } else { -1 }); return; }
                let l = match self.tab().view { View::Details | View::Small => 64.8, View::List => 0.0, _ => 120.0 };
                if self.tab().view == View::List { self.scroll(0.0, -n * 170.0); } else { self.scroll(-(n as f64) * l, 0.0); }
            }
            Ev::HWheel(n) => self.scroll(0.0, n * 60.0),
            Ev::Key(k) => self.key(k),
            Ev::Char(c) => {
                if self.menu.is_some() || c == '\u{7f}' { return; }
                if let Some((_, e, _)) = &mut self.name { if !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { e.char(c); } }
                else if self.addr_on { self.addr.char(c); }
                else if self.finder.focus { if self.finder.char(c) { let q = self.finder.text(); self.search(&q); } }
                else if !c.is_control() && !ctrl() { self.typing(c); }
                self.redraw();
            }
            Ev::Timer(1) => { self.timer(1, 0); self.weigh(); }
            Ev::Timer(2) => { self.timer(2, 0); if let Some(i) = self.armed.take() { if self.tab().cur == Some(i) && self.tab().npicked() == 1 && self.active { self.rename(); } } }
            Ev::Timer(3) => { let a = self.area(); let (x, y) = self.mouse; let d = |v: f32, lo: f32, hi: f32| if v < lo { (v - lo).max(-60.0) } else if v > hi { (v - hi).min(60.0) } else { 0.0 }; let (dx, dy) = (d(x, a.x, a.right()), d(y, a.y, a.bottom())); let t = self.tm(); t.sx += dx; t.sy += dy as f64; self.layout(); self.marquee(); }
            Ev::Timer(4) => { self.timer(4, 0); self.make_tip(); }
            Ev::Timer(6) => { self.timer(6, 0); self.menu_open_sub(); }
            Ev::User(2, ..) | Ev::User(6, ..) => self.redraw(),
            Ev::User(fly::PICK, l, i) => self.menu_pick(l, i),
            Ev::User(fly::HOT, l, i) => self.menu_hot(l, i),
            Ev::User(5, k, _) => { if k == 0 { self.after(); } else { self.refresh(); } self.redraw(); }
            Ev::User(7, ..) => { self.weigh(); if self.tab().find.is_some() || self.tab().loc == Loc::Pc { self.redraw(); } }
            Ev::User(9, ..) => { let l = start_loc(); self.new_tab(l, true); }
            Ev::Focus(on) => {
                self.active = on; if on { self.quiet = true; } else { self.close_menu(); self.tip = None; }
                let min = unsafe { IsIconic(self.h).as_bool() };
                glob(|g| for v in &g.index.vols { v.watch(on || !min); });
                self.redraw();
            }
            Ev::Size(m) => { self.close_menu(); if m { self.icons.drop_queue(); } glob(|g| for v in &g.index.vols { v.watch(!m); }); }
            Ev::Theme => { self.t = Theme::new(system_dark()); self.redraw(); }
            Ev::Modal(v) => self.modal_done(v),
            Ev::Data(b) => crate::open_args(&String::from_utf8_lossy(&b)),
            Ev::Destroy => {
                let h = self.h.0 as isize;
                glob(|g| g.index.tell.lock().unwrap().retain(|x| x.0 != h));
                unsafe { for f in &self.fly { let _ = DestroyWindow(f.0); } let _ = windows::Win32::System::Ole::RevokeDragDrop(self.h); }
                self.tabs.clear();
            }
            _ => {}
        }
    }
}

