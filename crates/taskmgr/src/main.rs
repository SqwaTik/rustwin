#![windows_subsystem = "windows"]
//! Диспетчер задач.
mod act; mod cfg; mod cmd; mod dlg; mod etw; mod fileinfo; mod model; mod nt; mod perf; mod quar; mod recent; mod sign; mod startup; mod sys; mod table; mod view;
use cfg::*;
use dlg::*;
use model::*;
use std::collections::HashMap;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use sys::*;
use table::*;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::edit::{ctrl, shift, Edit};
use wingfx::win::*;
use wingfx::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act { Nop, Nav(usize), Burger, Search, Clear, Reset, Cmd(u32), Row(usize), Exp(usize), Head(usize), Size(usize), Bar, HBar, Perf(usize), Chart, Side, Combo(u8), Set(u32), DBtn(usize), DItem(usize), DCheck }
pub const P_PROC: usize = 0; pub const P_PERF: usize = 1; pub const P_HIST: usize = 2; pub const P_START: usize = 3; pub const P_USERS: usize = 4; pub const P_DET: usize = 5; pub const P_SVC: usize = 6; pub const P_SET: usize = 7; pub const P_NEW: usize = 8;
/// Порядок страниц на панели слева.
pub const ORDER: [usize; 9] = [P_PROC, P_PERF, P_HIST, P_START, P_USERS, P_DET, P_SVC, P_NEW, P_SET];
const CLASS: &str = "RustWinTaskManager";
const MSG_JOB: u32 = 2;
const MSG_TRAY: u32 = 3;
const MSG_SCAN: u32 = 4;
pub enum Done { Say(Dlg), Startup(Vec<startup::Entry>), Refresh, Recent(Vec<recent::Item>), Removed(String, quar::Report), Restored(quar::Report) }
unsafe impl Send for Done {}

pub struct App {
    pub hwnd: HWND, pub cfg: Cfg, pub th: Theme, pub page: usize, pub snap: Option<Snap>, pub sh: Arc<Shared>, pub tabs: Vec<Table>, pub hits: Vec<(R, Act)>,
    pub mouse: (f32, f32), pub hot: Option<Act>, pub down: Option<Act>, pub grab: f32, pub search: Edit, pub search_r: R, pub dlg: Option<Dlg>, pub modal: Option<Modal>,
    pub hist: perf::Hist, pub psel: Option<perf::K>, pub pscroll: [f32; 3], pub pheights: [f32; 3], pub only: bool, pub side_only: bool, pub entries: Vec<startup::Entry>, pub entries_ok: bool, pub usage: Usage, pub last_snap: std::time::Instant,
    pub icons: HashMap<usize, Option<ID2D1Bitmap>>, pub icons_id: u32, pub app_icon: Option<Vec<u8>>, pub app_bmp: Option<ID2D1Bitmap>, pub over: Vec<(u32, &'static str, bool)>, pub bar: (R, f32, f32), pub hbar: (R, f32, f32), pub tray: bool,
    pub recent: Vec<recent::Item>, pub recent_ok: bool, pub scanning: Option<(usize, usize)>, pub show_win: bool, pub said: String,
    /// Строка, которую надо выделить, когда список будет готов: номер или путь к файлу.
    pub pick: Option<(u32, String)>,
}
impl App {
    fn new(hwnd: HWND, cfg: Cfg) -> App {
        let sh = sys::start(hwnd, cfg.period());
        let tabs = (0..9).map(|p| { let mut t = Table::new(p); if let Some(s) = cfg.cols.get(p) { t.load(s); } if p < 7 && p != P_PERF { t.sort = Some((C::Name, false)); } if p == P_NEW { t.sort = Some((C::Added, true)); } t }).collect();
        let sysd = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into());
        let mut a = App { hwnd, th: Theme::new(false), page: cfg.start as usize, cfg, snap: None, sh, tabs, hits: vec![], mouse: (-1.0, -1.0), hot: None, down: None, grab: 0.0, search: Edit::default(), search_r: R::default(), dlg: None, modal: None,
            hist: Default::default(), psel: None, pscroll: [0.0; 3], pheights: [0.0; 3], only: false, side_only: false, entries: vec![], entries_ok: false, usage: Usage::load(), last_snap: std::time::Instant::now(),
            icons: HashMap::new(), icons_id: 0, app_icon: fileinfo::file_icon(&format!(r"{sysd}\System32\Taskmgr.exe"), 32), app_bmp: None, over: vec![], bar: Default::default(), hbar: Default::default(), tray: false,
            recent: vec![], recent_ok: false, scanning: None, show_win: false, said: String::new(), pick: None };
        // После перезапуска с правами возвращаемся к той же строке.
        for x in std::env::args() { if x == "/new" { a.page = P_NEW; } if let Some(i) = x.strip_prefix("/sel=").and_then(|x| x.parse().ok()) { a.pick = Some((i, String::new())); } }
        a.retheme();
        a.set_window_icon(&format!(r"{sysd}\System32\Taskmgr.exe"));
        a.topmost();
        a.go(a.page);
        a
    }
    fn set_window_icon(&self, p: &str) {
        unsafe {
            let (mut l, mut s) = (HICON::default(), HICON::default());
            ExtractIconExW(PCWSTR(w(p).as_ptr()), 0, Some(&mut l), Some(&mut s), 1);
            for (k, i) in [(ICON_BIG, l), (ICON_SMALL, s)] { if !i.is_invalid() { SendMessageW(self.hwnd, WM_SETICON, Some(WPARAM(k as usize)), Some(LPARAM(i.0 as isize))); } }
        }
    }
    pub fn retheme(&mut self) { self.th = Theme::new(match self.cfg.theme { 1 => false, 2 => true, _ => system_dark() }); }
    pub fn topmost(&self) { unsafe { let _ = SetWindowPos(self.hwnd, Some(if self.cfg.top { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); } }
    pub fn go(&mut self, p: usize) {
        self.page = p;
        self.sh.want.store(match p { P_PERF => W_PERF, P_SVC => W_SERVICES, P_USERS => W_USERS, _ => 0 }, Relaxed);
        if p == P_START && !self.entries_ok { self.scan_startup(); }
        if p == P_NEW && !self.recent_ok && self.snap.is_some() { self.scan_recent(); }
        self.rebuild();
        self.pick();
        self.sh.wake();
    }
    pub fn scan_startup(&self) {
        self.job(|| {
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
            Done::Startup(startup::scan())
        });
    }
    pub fn scan_recent(&mut self) {
        if self.scanning.is_some() { return; }
        self.scanning = Some((0, 0));
        let mut seen = std::collections::HashSet::new();
        let run = self.snap.as_ref().map_or(vec![], |s| s.procs.iter().filter_map(|p| p.st.file.as_ref().filter(|f| seen.insert(f.path.to_lowercase())).map(|f| (p.name.to_string(), f.clone()))).collect());
        let h = self.hwnd.0 as usize;
        self.job(move || Done::Recent(recent::scan(run, &|n, of| unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_APP + MSG_SCAN, WPARAM(n), LPARAM(of as isize)); })));
    }
    fn pick(&mut self) {
        if self.page != P_NEW || !self.recent_ok || self.snap.is_none() { return; }
        let Some((id, path)) = self.pick.take() else { return };
        let Some(i) = self.recent.iter().filter(|i| if path.is_empty() { i.id() == id } else { i.path.eq_ignore_ascii_case(&path) }).min_by_key(|i| i.windows) else { return };
        let k = Key::Item(i.id());
        if i.windows { self.show_win = true; }
        self.rebuild();
        let t = self.tab();
        t.sel = Some(k);
        if let Some(i) = t.sel_idx() { t.reveal(i); }
    }
    /// Долгая операция в отдельном потоке; результат возвращается сообщением окну.
    pub fn job(&self, f: impl FnOnce() -> Done + Send + 'static) {
        let h = self.hwnd.0 as usize;
        std::thread::spawn(move || {
            let p = Box::into_raw(Box::new(f()));
            unsafe { if PostMessageW(Some(HWND(h as _)), WM_APP + MSG_JOB, WPARAM(0), LPARAM(p as isize)).is_err() { drop(Box::from_raw(p)); } }
        });
    }
    pub fn tab(&mut self) -> &mut Table { &mut self.tabs[self.page] }
    pub fn rebuild(&mut self) {
        let Some(s) = &self.snap else { return };
        let q = self.search.text().trim().to_lowercase();
        let t = &mut self.tabs[self.page];
        let so = t.sort.unwrap_or((C::Name, false));
        t.rows = match self.page {
            P_PROC => processes(s, &t.exp, self.cfg.group, &q, so),
            P_USERS => {
                let mut v = users(s, &t.exp, &q, so);
                if !self.cfg.full_name { for r in &mut v { if matches!(r.key, Key::User(_)) { if let Some(i) = r.name.find('\\') { r.name = r.name[i + 1..].into(); } } } }
                v
            }
            P_DET => details(s, &q, so),
            P_SVC => services(s, &q, so),
            P_START => {
                let mut v: Vec<Row> = self.entries.iter().enumerate().filter(|(_, e)| q.is_empty() || e.name.to_lowercase().contains(&q) || e.publisher.to_lowercase().contains(&q)).map(|(i, e)| Row { file: e.file.clone(), idx: i, glyph: 0xE737, ..Row::new(Key::Item(i as u32), e.name.clone()) }).collect();
                let k = |r: &Row| { let e = &self.entries[r.idx]; match so.0 { C::Publisher => e.publisher.to_lowercase(), C::Status => (!e.on).to_string(), C::Cmd => e.cmd.to_lowercase(), _ => String::new() } };
                v.sort_by(|a, b| { let o = if so.0 == C::Name { a.name.to_lowercase().cmp(&b.name.to_lowercase()) } else { k(a).cmp(&k(b)) }; (if so.1 { o.reverse() } else { o }).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())) });
                v
            }
            P_NEW => recent_rows(&self.recent, &t.exp, self.show_win, &q, so),
            P_HIST => {
                let mut v: Vec<Row> = self.usage.v.iter().enumerate().filter(|(_, u)| !u.name.is_empty() && (self.cfg.all_hist || packaged(&u.path)) && (q.is_empty() || u.name.to_lowercase().contains(&q))).map(|(i, u)| Row { file: u.file.clone(), idx: i, glyph: 0xE737, ..Row::new(Key::Item(i as u32), u.name.clone()) }).collect();
                v.sort_by(|a, b| { let (x, y) = (&self.usage.v[a.idx], &self.usage.v[b.idx]); let o = match so.0 { C::CpuTime => x.cpu.cmp(&y.cpu), C::Net => x.net.total_cmp(&y.net), _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()) }; (if so.1 { o.reverse() } else { o }).then(a.idx.cmp(&b.idx)) });
                v
            }
            _ => vec![],
        };
    }
    fn take(&mut self, only_info: bool) {
        // Зажатый Ctrl замораживает список, как в оригинале.
        if !only_info {
            let Some(s) = self.sh.snap.lock().unwrap().take() else { return };
            if s.fresh {
                self.hist.add(&s);
                self.usage.add(&s, self.last_snap.elapsed().as_secs_f64().min(10.0));
                self.last_snap = std::time::Instant::now();
            }
            if ctrl() && unsafe { GetForegroundWindow() } == self.hwnd && self.snap.is_some() { return; }
            self.snap = Some(s);
            if self.page == P_NEW && !self.recent_ok { self.scan_recent(); }
        }
        self.rebuild();
    }
    fn hit_at(&self, x: f32, y: f32) -> Option<Act> { self.hits.iter().rev().find(|h| h.0.has(x, y)).map(|h| h.1) }
    fn press(&mut self, x: f32, y: f32, dbl: bool, cx: &Ctx) {
        let a = self.hit_at(x, y);
        self.down = a;
        self.search.focus = a == Some(Act::Search);
        match a {
            Some(Act::Search) => { let r = self.search_r; self.modal = None; self.grab = x - r.x; cx.redraw(); }
            Some(Act::Row(i)) => { self.select(i); if dbl { self.activate(i); } }
            Some(Act::Bar | Act::HBar) => {
                let (r, pos, v) = if a == Some(Act::Bar) { let b = self.bar; (b.0, b.1, y) } else { let b = self.hbar; (b.0, b.1, x) };
                let len = if a == Some(Act::Bar) { self.bar.2 } else { self.hbar.2 };
                self.grab = if v >= pos && v < pos + len { v - pos } else { len / 2.0 };
                let _ = r;
                cx.capture(true);
                self.drag(x, y);
            }
            Some(Act::Size(i)) => { self.grab = x - self.tabs[self.page].cols[i].w; if dbl { self.tab().cols[i].w = defaults(self.page)[i].w; self.down = None; } else { cx.capture(true); } }
            Some(Act::Chart) if dbl => { self.only = !self.only; self.side_only = false; }
            Some(Act::Perf(_) | Act::Side) if dbl => { self.side_only = !self.side_only; self.only = false; }
            None if self.page != P_SET => { if y > 96.0 && !self.tabs[self.page].cols.is_empty() { self.tab().sel = None; } }
            _ => {}
        }
        cx.redraw();
    }
    fn drag(&mut self, x: f32, y: f32) {
        match self.down {
            Some(Act::Bar) => { let (tr, _, len) = self.bar; let k = ((y - self.grab - tr.y) / (tr.h - len).max(1.0)).clamp(0.0, 1.0); self.scroll_to(k); }
            Some(Act::HBar) => { let (tr, _, len) = self.hbar; let k = ((x - self.grab - tr.x) / (tr.w - len).max(1.0)).clamp(0.0, 1.0); let t = self.tab(); t.sx = k * (t.total_w - tr.w - view::GUT).max(0.0); }
            Some(Act::Size(i)) => { let g = self.grab; self.tab().cols[i].w = (x - g).clamp(40.0, 1200.0); }
            _ => {}
        }
    }
    fn scroll_to(&mut self, k: f32) { if self.page == P_SET || self.page == P_PERF { let i = if self.page == P_SET { 2 } else { 1 }; self.pscroll[i] = k * self.pheights[i]; } else { let t = self.tab(); t.sy = k * (t.total_h - t.view).max(0.0); } }
    pub fn select(&mut self, i: usize) { let t = self.tab(); if let Some(r) = t.rows.get(i) { t.sel = Some(r.key); } }
    fn activate(&mut self, i: usize) {
        let Some(r) = self.tabs[self.page].rows.get(i) else { return };
        if r.exp.is_some() { self.toggle(i); } else if r.hwnd != 0 { act::switch_to(r.hwnd); self.used(); } else if self.page == P_NEW { self.command(cmd::INFO); }
    }
    pub fn used(&self) { if self.cfg.min_use { unsafe { let _ = ShowWindow(self.hwnd, SW_MINIMIZE); } } }
    pub fn toggle(&mut self, i: usize) { let t = self.tab(); if let Some(r) = t.rows.get(i) { let k = r.key; if !t.exp.remove(&k) { t.exp.insert(k); } } self.rebuild(); }
    fn release(&mut self, x: f32, y: f32, cx: &Ctx) {
        let d = self.down.take();
        cx.capture(false);
        if d.is_none() || d != self.hit_at(x, y) { self.persist(); cx.redraw(); return; }
        match d.unwrap() {
            Act::Nav(p) => { self.only = false; self.side_only = false; self.go(p); }
            Act::Burger => { self.cfg.nav = !self.cfg.nav; }
            Act::Clear | Act::Reset => { self.search.set(""); self.rebuild(); }
            Act::Cmd(c) => self.command(c),
            Act::Exp(i) => { self.select(i); self.toggle(i); }
            Act::Head(i) => { let t = self.tab(); let c = t.cols[i].c; t.sort = Some(match t.sort { Some((o, d)) if o == c => (c, !d), _ => (c, desc_first(c)) }); self.rebuild(); }
            Act::Size(_) => self.persist(),
            Act::Perf(i) => { if let Some(s) = &self.snap { if let Some(it) = perf::items(s).get(i) { if self.psel != Some(it.k) { self.psel = Some(it.k); self.pscroll[1] = 0.0; } } } }
            Act::Combo(n) => self.combo(n),
            Act::Set(c) => self.command(c),
            Act::DBtn(i) => { if let Some(id) = self.dlg.as_ref().and_then(|d| d.btns.get(i)).map(|b| b.1) { self.dlg_done(id); } }
            Act::DItem(i) => self.dlg_item(i),
            Act::DCheck => if let Some(c) = self.dlg.as_mut().and_then(|d| d.check.as_mut()) { c.1 = !c.1; },
            _ => {}
        }
        cx.redraw();
    }
    pub fn persist(&mut self) { for p in 0..9 { if !self.tabs[p].cols.is_empty() { self.cfg.cols[p] = self.tabs[p].save(); } } self.cfg.save(); }
    fn key(&mut self, k: u32, cx: &Ctx) {
        let v = VIRTUAL_KEY(k as u16);
        let alt = unsafe { GetKeyState(VK_MENU.0 as i32) < 0 };
        if let Some(d) = &self.dlg {
            match v { VK_ESCAPE if d.kind != Kind::Busy => self.dlg_done(B_CANCEL), VK_RETURN => { if let Some(b) = d.btns.first().map(|b| b.1) { if d.enabled(b) { self.dlg_done(b); } } } _ => {} }
            return cx.redraw();
        }
        if ctrl() && v == VIRTUAL_KEY(0x46) { self.search.focus = true; self.search.select_all(); return cx.redraw(); }
        if ctrl() && v == VK_TAB { let n = ORDER.len(); let i = ORDER.iter().position(|&p| p == self.page).unwrap_or(0); self.go(ORDER[if shift() { i + n - 1 } else { i + 1 } % n]); return cx.redraw(); }
        if self.search.focus {
            if v == VK_ESCAPE { if self.search.is_empty() { self.search.focus = false; } else { self.search.set(""); self.rebuild(); } }
            else if v == VK_DOWN || v == VK_RETURN { self.search.focus = false; }
            else if let Some(ch) = self.search.key(k) { if ch { self.rebuild(); } }
            return cx.redraw();
        }
        match v {
            VK_F5 => { if self.page == P_START { self.scan_startup(); } if self.page == P_NEW { self.said.clear(); self.scan_recent(); } self.sh.wake(); }
            VK_ESCAPE => { self.only = false; self.side_only = false; }
            VIRTUAL_KEY(0x4E) if alt => self.command(cmd::RUN),
            VIRTUAL_KEY(0x45) if alt => self.command(cmd::END),
            VK_DELETE if matches!(self.page, P_PROC | P_DET | P_USERS) => self.command(cmd::END),
            VK_DELETE if self.page == P_NEW => self.command(cmd::DEL),
            VIRTUAL_KEY(0x43) if ctrl() => self.command(cmd::COPY),
            VK_UP | VK_DOWN if self.page == P_PERF => if let Some(s) = &self.snap {
                let it = perf::items(s);
                let i = it.iter().position(|i| Some(i.k) == self.psel).unwrap_or(0);
                self.psel = it.get(if v == VK_UP { i.saturating_sub(1) } else { (i + 1).min(it.len() - 1) }).map(|i| i.k);
            },
            VK_APPS | VK_F10 if v == VK_APPS || shift() => { let (x, y) = (self.mouse.0.max(100.0), self.mouse.1.max(150.0)); self.context(x, y); }
            VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_LEFT | VK_RIGHT | VK_RETURN => {
                let t = &mut self.tabs[self.page];
                if t.rows.is_empty() { return; }
                let n = t.rows.len();
                let cur = t.sel_idx();
                let pg = (t.view / 28.0) as usize;
                let i = match (v, cur) {
                    (VK_HOME, _) => 0, (VK_END, _) => n - 1, (VK_LEFT | VK_RIGHT | VK_RETURN, None) => return, (_, None) => 0,
                    (VK_UP, Some(i)) => i.saturating_sub(1), (VK_DOWN, Some(i)) => (i + 1).min(n - 1),
                    (VK_PRIOR, Some(i)) => i.saturating_sub(pg), (VK_NEXT, Some(i)) => (i + pg).min(n - 1),
                    (VK_RETURN, Some(i)) => { self.activate(i); return cx.redraw(); }
                    (_, Some(i)) => {
                        let (e, d) = (t.rows[i].exp, t.rows[i].depth);
                        if e == Some(v == VK_LEFT) { self.toggle(i); return cx.redraw(); }
                        if v == VK_RIGHT { if e == Some(true) { (i + 1).min(n - 1) } else { i } } else if d > 0 { (0..i).rev().find(|&j| t.rows[j].depth < d).unwrap_or(i) } else { i }
                    }
                };
                t.sel = Some(t.rows[i].key);
                t.reveal(i);
            }
            _ => {}
        }
        cx.redraw();
    }
    fn wheel(&mut self, d: f32) {
        if let Some(q) = &mut self.dlg { q.sy -= d * 64.0; return; }
        let px = d * 84.0;
        match self.page { P_PERF => { let side = self.mouse.0 < view::nav_w(self) + view::SIDE_W || self.side_only; self.pscroll[!side as usize] -= px; } P_SET => self.pscroll[2] -= px, _ => { if shift() { self.tab().sx -= px; } else { self.tab().sy -= px; } } }
    }
    fn tray(&mut self, on: bool) {
        if on == self.tray { return; }
        self.tray = on;
        unsafe {
            let ic = HICON(SendMessageW(self.hwnd, WM_GETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(0))).0 as _);
            let mut n = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: WM_APP + MSG_TRAY, hIcon: ic, ..Default::default() };
            for (a, b) in n.szTip.iter_mut().zip("Диспетчер задач".encode_utf16()) { *a = b; }
            let _ = Shell_NotifyIconW(if on { NIM_ADD } else { NIM_DELETE }, &n);
        }
    }
    fn save_pos(&mut self) {
        unsafe {
            let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if GetWindowPlacement(self.hwnd, &mut p).is_ok() { let q = p.rcNormalPosition; self.cfg.pos = Some((q.left, q.top, q.right - q.left, q.bottom - q.top, p.showCmd == SW_SHOWMAXIMIZED.0 as u32)); }
        }
    }
}
impl win::App for App {
    fn paint(&mut self, g: &mut Gfx, cx: &Ctx) { view::paint(self, g, cx); }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        match e {
            Ev::Move(x, y) => {
                self.mouse = (x, y);
                if matches!(self.down, Some(Act::Bar | Act::HBar | Act::Size(_))) { self.drag(x, y); return cx.redraw(); }
                let h = self.hit_at(x, y);
                if h != self.hot { self.hot = h; cx.redraw(); }
            }
            Ev::Leave => if !matches!(self.down, Some(Act::Bar | Act::HBar | Act::Size(_))) && self.hot.is_some() { self.hot = None; cx.redraw(); },
            Ev::Down(x, y, d) => self.press(x, y, d, cx),
            Ev::Up(x, y) => self.release(x, y, cx),
            Ev::RDown(x, y) => { if let Some(Act::Row(i) | Act::Exp(i)) = self.hit_at(x, y) { self.select(i); cx.redraw(); } }
            Ev::RUp(x, y) => { self.context(x, y); cx.redraw(); }
            Ev::Wheel(d) => { self.wheel(d); cx.redraw(); }
            Ev::HWheel(d) => { if !self.tabs[self.page].cols.is_empty() { self.tab().sx += d * 84.0; cx.redraw(); } }
            Ev::Key(k) => self.key(k, cx),
            Ev::Char(c) => if self.dlg.is_none() && self.search.focus && self.search.char(c) { self.rebuild(); cx.redraw(); },
            Ev::User(MSG_SNAP, wp, _) => { self.take(wp == 1); cx.redraw(); }
            Ev::User(MSG_JOB, _, lp) => {
                match *unsafe { Box::from_raw(lp as *mut Done) } {
                    Done::Say(d) => self.dlg = Some(d),
                    Done::Startup(v) => { self.entries = v; self.entries_ok = true; self.rebuild(); }
                    Done::Recent(v) => {
                        self.recent = v; self.recent_ok = true; self.scanning = None;
                        self.tabs[P_NEW].rows.clear();
                        self.rebuild(); self.pick();
                    }
                    Done::Removed(n, r) => {
                        let some = r.done > 0;
                        self.dlg = if !r.errs.is_empty() { Some(cmd::failure(if some { "Убрано не всё" } else { "Не удалось удалить" }, r.errs.join("\n"))) }
                            else if r.reboot { Some(Dlg::msg("Осталась перезагрузка", &format!("«{n}» больше не запустится сама. Работающая сейчас часть исчезнет после перезагрузки компьютера."))) } else { None };
                        self.said = if some { format!("«{n}»: убрано. Передумаете — «Вернуть удалённое».") } else { String::new() };
                        self.entries_ok = false;
                        self.sh.wake(); self.scan_recent();
                    }
                    Done::Restored(r) => {
                        self.dlg = if r.errs.is_empty() { None } else { Some(cmd::failure("Возвращено не всё", r.errs.join("\n"))) };
                        self.said = if r.done > 0 { "Возвращено на место.".into() } else { String::new() };
                        self.entries_ok = false;
                        self.sh.wake(); self.scan_recent();
                    }
                    Done::Refresh => { if self.dlg.as_ref().is_some_and(|d| d.kind == Kind::Busy) { self.dlg = None; } self.sh.wake(); }
                }
                cx.redraw();
            }
            Ev::User(MSG_SCAN, n, of) => { if let Some(s) = &mut self.scanning { *s = (n.max(s.0), of as usize); } cx.redraw(); }
            Ev::User(MSG_TRAY, _, lp) => if matches!(lp as u32, WM_LBUTTONUP | WM_LBUTTONDBLCLK) { unsafe { let _ = ShowWindow(self.hwnd, SW_RESTORE); let _ = SetForegroundWindow(self.hwnd); } self.tray(false); },
            Ev::Theme => self.retheme(),
            Ev::Size(min) => {
                self.sh.hidden.store(min, Relaxed);
                if min && self.cfg.hide_min { self.tray(true); unsafe { let _ = ShowWindow(self.hwnd, SW_HIDE); } }
                if !min { self.tray(false); self.sh.wake(); }
            }
            Ev::Modal(id) => { if id != 0 { self.command(id); } self.down = None; self.hot = None; cx.redraw(); }
            Ev::Destroy => { self.tray(false); etw::stop(); }
            _ => {}
        }
    }
    fn hit(&self, x: f32, y: f32, w: f32) -> Hit { if self.dlg.is_none() && self.search_r.has(x, y) { Hit::Client } else { caption_hit(x, y, w, view::TITLE, true) } }
    fn modal(&mut self) -> Option<Modal> { self.modal.take() }
    fn theme(&self) -> Theme { self.th }
    fn min_size(&self) -> (f32, f32) { (420.0, 320.0) }
    fn cursor(&self) -> Option<PCWSTR> { match self.down.or(self.hot) { Some(Act::Size(_)) => Some(IDC_SIZEWE), Some(Act::Search) => Some(IDC_IBEAM), _ => Some(IDC_ARROW) } }
    fn close(&mut self, _: &Ctx) -> bool { self.save_pos(); self.persist(); self.usage.save(); true }
}
/// Строки «Недавно добавленного»: разделы по давности, подозрительное сверху.
fn recent_rows(v: &[recent::Item], exp: &std::collections::HashSet<Key>, win: bool, q: &str, so: (C, bool)) -> Vec<Row> {
    let now = recent::now();
    let mut s: Vec<(u8, String, usize)> = v.iter().enumerate()
        .filter(|(_, i)| (win || !i.windows) && (q.is_empty() || [&i.name, &i.path, &i.signer(), i.kind.text()].iter().any(|x| x.to_lowercase().contains(q))))
        .map(|(n, i)| (recent::section(i, now), match so.0 { C::Type => i.kind.text().into(), C::Signer => i.signer(), C::Note => i.note(), C::Status => i.state().into(), C::Path => i.path.to_lowercase(), C::Added => String::new(), _ => i.name.to_lowercase() }, n)).collect();
    s.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| { let o = if so.0 == C::Added { v[a.2].added.cmp(&v[b.2].added) } else { a.1.cmp(&b.1) }; if so.1 { o.reverse() } else { o } }).then_with(|| v[b.2].added.cmp(&v[a.2].added)).then(a.2.cmp(&b.2)));
    let mut out = vec![];
    for g in s.chunk_by(|a, b| a.0 == b.0) {
        let k = Key::Group(g[0].0);
        let open = !exp.contains(&k);
        out.push(Row { exp: Some(open), ..Row::new(k, format!("{} ({})", recent::SECTIONS[g[0].0 as usize], g.len())) });
        if open { out.extend(g.iter().map(|x| { let i = &v[x.2]; Row { file: Some(i.file.clone()), idx: x.2, glyph: match i.kind { recent::Kind::Driver => 0xE950, recent::Kind::Service => 0xEA86, recent::Kind::Task => 0xE823, _ => 0xE737 }, ..Row::new(Key::Item(i.id()), i.name.clone()) } })); }
    }
    out
}
fn main() {
    // Второй запуск показывает уже открытое окно; после повышения прав старое уже закрывается.
    if !std::env::args().any(|a| a == "/restart") {
        unsafe {
            if let Ok(h) = FindWindowW(PCWSTR(w(CLASS).as_ptr()), None) {
                if IsIconic(h).as_bool() || !IsWindowVisible(h).as_bool() { let _ = ShowWindowAsync(h, SW_RESTORE); }
                let _ = SetForegroundWindow(h);
                return;
            }
        }
    }
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
    let cfg = Cfg::load();
    win::run(Opts { class: CLASS, title: "Диспетчер задач", size: (780.0, 822.0), pos: cfg.pos, icon: 1, resizable: true, caption_h: view::TITLE, kind: win::Frame::Normal }, |h| Box::new(App::new(h, cfg)));
}
