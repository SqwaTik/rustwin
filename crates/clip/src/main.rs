#![windows_subsystem = "windows"]
//! «Буфер обмена»: Win + V, история скопированного рядом с местом ввода.
mod store;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use store::{Item, Store};
use windows::core::w as wl;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::anim::{self, Clock, Spring};
use wingfx::hotkey::{self, Combo};
use wingfx::ui::Ui;
use wingfx::win::{self, App, Ctx, Ev, Frame, Hit, Modal, Opts};
use wingfx::*;

const NEW: u32 = 1;
const TOGGLE: u32 = 0x10;
const QUIT: u32 = 0x13;
/// Пробный запуск из «Ржавчины»: Win + V не перехватываем и выходим, как только окно закроется.
static TRY: AtomicBool = AtomicBool::new(false);
const W: f32 = 360.0;
const H: f32 = 480.0;
const HEAD: f32 = 52.0;
#[derive(Clone, Copy, PartialEq, Debug)] enum Act { Clear, Item(u32), More(u32), Pin(u32), Plain(u32), Del(u32), Bar }
/// Где карточка сейчас и куда едет; при удалении соседи плавно смыкаются.
struct Card { id: u32, y: Spring, h: f32, k: Spring, more: Spring, bmp: Option<(u32, ID2D1Bitmap)> }
struct Clip { t: Theme, ui: Ui<Act>, s: Store, cards: Vec<Card>, q: Arc<Mutex<Vec<Item>>>, sel: usize, open: Option<u32>, scroll: Spring, full: f32, up: bool, fg: isize, clk: Clock, next: Option<Modal>, bar: Option<f32>, wait: bool }
fn home() -> Option<PathBuf> { std::env::var_os("RUSTWIN_HOME").map(PathBuf::from) }
fn data() -> PathBuf { home().unwrap_or_else(|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("RustWin").join("clip")) }
/// Место ввода в чужом окне; если программа его не сообщает — указатель мыши.
unsafe fn anchor() -> RECT {
    let fg = GetForegroundWindow(); let mut g = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    if GetGUIThreadInfo(GetWindowThreadProcessId(fg, None), &mut g).is_ok() && !g.hwndCaret.is_invalid() && g.rcCaret.bottom > g.rcCaret.top {
        let (mut a, mut b) = (POINT { x: g.rcCaret.left, y: g.rcCaret.top }, POINT { x: g.rcCaret.right, y: g.rcCaret.bottom }); let _ = ClientToScreen(g.hwndCaret, &mut a); let _ = ClientToScreen(g.hwndCaret, &mut b); return RECT { left: a.x, top: a.y, right: b.x, bottom: b.y };
    }
    let mut p = POINT::default(); let _ = GetCursorPos(&mut p); RECT { left: p.x, top: p.y, right: p.x, bottom: p.y }
}
/// Под строкой ввода, а если не помещается — над ней.
fn put_at(a: RECT, m: RECT, w: i32, h: i32, g: i32) -> (i32, i32) {
    let x = a.left.min(m.right - w - g).max(m.left + g); let y = if a.bottom + g + h <= m.bottom { a.bottom + g } else if a.top - g - h >= m.top { a.top - g - h } else { m.bottom - g - h }; (x, y.max(m.top))
}
impl Clip {
    fn show(&mut self, h: HWND) {
        self.up = true; self.sel = 0; self.open = None; self.scroll.jump(0.0); self.cards.clear(); self.ui.m = (-1.0, -1.0); self.wait = false;
        unsafe {
            self.fg = GetForegroundWindow().0 as isize; let a = anchor(); let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromRect(&a, MONITOR_DEFAULTTONEAREST), &mut m); let s = win::scale(h); let (w, hh) = ((W * s) as i32, (H * s) as i32); let (x, y) = put_at(a, m.rcWork, w, hh, (8.0 * s) as i32);
            let _ = KillTimer(Some(h), 2); GetAsyncKeyState(VK_LBUTTON.0 as i32); GetAsyncKeyState(VK_RBUTTON.0 as i32); SetTimer(Some(h), 1, 50, None); hotkey::GRAB.store(true, Ordering::Relaxed);
            self.next = Some(Box::new(move |h| { win::popup_show(h, x, y, w, hh, (28.0 * s) as i32, None); 0 }));
        }
    }
    fn hide(&mut self, h: HWND) { if !self.up { return; } self.up = false; hotkey::GRAB.store(false, Ordering::Relaxed); win::popup_hide(h); self.cards.clear(); unsafe { let _ = KillTimer(Some(h), 1); SetTimer(Some(h), 2, if TRY.load(Ordering::Relaxed) { 400 } else { 20000 }, None); } }
    /// Кладёт запись в буфер и вставляет её туда, где был курсор.
    fn paste(&mut self, id: u32, plain: bool, h: HWND) {
        let Some(i) = self.s.items.iter().find(|i| i.id == id) else { return };
        if home().is_some() { return self.hide(h); }
        let ok = i.put(Some(h), plain); self.hide(h);
        if ok { unsafe {
            let k = |v: VIRTUAL_KEY, f| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: v, wScan: MapVirtualKeyW(v.0 as u32, MAPVK_VK_TO_VSC) as u16, dwFlags: f, ..Default::default() } } };
            // Зажатый Shift превратил бы вставку в другую команду.
            let mut v = vec![]; for m in [VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN] { if GetAsyncKeyState(m.0 as i32) < 0 { v.push(k(m, KEYEVENTF_KEYUP)); } }
            v.extend([k(VK_CONTROL, KEYBD_EVENT_FLAGS(0)), k(VK_V, KEYBD_EVENT_FLAGS(0)), k(VK_V, KEYEVENTF_KEYUP), k(VK_CONTROL, KEYEVENTF_KEYUP)]); SendInput(&v, size_of::<INPUT>() as i32);
        } }
    }
    fn view(&self) -> f32 { H - HEAD - 8.0 }
    fn lim(&self) -> f32 { (self.full - self.view()).max(0.0) }
    fn reveal(&mut self) { if let Some(c) = self.s.items.get(self.sel).and_then(|i| self.cards.iter().find(|c| c.id == i.id)) { let (a, b) = (c.y.to, c.y.to + c.h + 8.0); let v = self.view(); if a < self.scroll.to { self.scroll.to = a; } else if b > self.scroll.to + v { self.scroll.to = b - v; } } self.scroll.to = self.scroll.to.clamp(0.0, self.lim()); }
    fn act(&mut self, a: Act, h: HWND) {
        match a {
            Act::Clear => { self.s.clear(); self.sel = 0; self.open = None; }
            Act::Item(i) => self.paste(i, false, h), Act::Plain(i) => self.paste(i, true, h),
            Act::More(i) => self.open = if self.open == Some(i) { None } else { Some(i) },
            Act::Pin(i) => self.s.pin(i), Act::Del(i) => { self.s.remove(i); self.open = None; self.sel = self.sel.min(self.s.items.len().saturating_sub(1)); }
            Act::Bar => {}
        }
    }
}
/// Начало текста для карточки: пустые строки сверху не нужны, длинный хвост рисовать незачем.
fn head(s: &str) -> String { let s = s.trim_start_matches(['\r', '\n']).trim_end(); let mut o: String = s.lines().take(4).collect::<Vec<_>>().join("\n").replace('\t', "    "); if let Some((i, _)) = o.char_indices().nth(400) { o.truncate(i); } o }
impl App for Clip {
    fn theme(&self) -> Theme { self.t }
    fn hit(&self, _: f32, _: f32, _: f32) -> Hit { Hit::Client }
    fn modal(&mut self) -> Option<Modal> { self.next.take() }
    fn paint(&mut self, g: &mut Gfx, cx: &Ctx) {
        let dt = if anim::enabled() { self.clk.tick() } else { 10.0 }; let t = self.t; let mut ui = std::mem::take(&mut self.ui); ui.clear();
        g.fill(r(0.0, 0.0, g.w, g.h), if t.dark { 0x18FFFFFF } else { 0x60FFFFFF });
        // Раскладка: высота карточки по содержимому, место — пружиной.
        let (cw, fresh) = (g.w - 24.0, self.cards.is_empty()); let mut y = 0.0;
        for (n, i) in self.s.items.iter().enumerate() {
            let p = self.cards.iter().position(|c| c.id == i.id).unwrap_or_else(|| {
                let h = match (&i.thumb, i.text()) { (Some(m), _) => (m.h as f32 / m.w.max(1) as f32 * (cw - 64.0)).clamp(48.0, 120.0).min(i.size.1 as f32 / g.scale).max(48.0) + 24.0, (_, Some(s)) => (g.para_h(&head(s), cw - 64.0, var(14.0)).min(75.0) + 26.0).max(76.0), _ => 76.0 };
                let mut k = Spring::new(if fresh { 1.0 } else { 0.0 }, 300.0, 1.0); k.to = 1.0; self.cards.push(Card { id: i.id, y: Spring::new(y, 420.0, 1.0), h, k, more: Spring::new(0.0, 520.0, 1.0), bmp: None }); self.cards.len() - 1
            });
            let c = &mut self.cards[p]; c.y.to = y; if n == 0 && !fresh && c.k.x == 0.0 { c.y.jump(y - 20.0); c.y.to = y; } c.more.to = if self.open == Some(i.id) { 1.0 } else { 0.0 }; y += c.h + 8.0;
        }
        self.full = y; let ids: Vec<u32> = self.s.items.iter().map(|i| i.id).collect(); self.cards.retain(|c| ids.contains(&c.id));
        self.scroll.to = self.scroll.to.clamp(0.0, self.lim()); self.scroll.step(dt); let mut mv = self.scroll.moving();
        for c in &mut self.cards { for s in [&mut c.y, &mut c.k, &mut c.more] { s.step(dt); mv |= s.moving(); } }
        g.text("Буфер обмена", r(16.0, 10.0, 200.0, 32.0), var(14.0).w(600), Al::L, t.text);
        if self.s.items.iter().any(|i| !i.pin) { let w = g.tw("Очистить все", var(14.0)) + 24.0; ui.btn(g, &t, r(g.w - 12.0 - w, 10.0, w, 32.0), 0, "Очистить все", Act::Clear, true, ""); }
        if self.s.items.is_empty() {
            g.glyph(0xE77F, r(0.0, g.h / 2.0 - 70.0, g.w, 44.0), 32.0, t.text3); g.text("Здесь пока пусто", r(0.0, g.h / 2.0 - 16.0, g.w, 24.0), var(14.0).w(600), Al::C, t.text);
            g.text("Скопированные текст и картинки", r(0.0, g.h / 2.0 + 10.0, g.w, 20.0), var(12.0), Al::C, t.text2); g.text("появятся в этом списке", r(0.0, g.h / 2.0 + 28.0, g.w, 20.0), var(12.0), Al::C, t.text2);
        }
        let area = r(0.0, HEAD, g.w, g.h - HEAD); g.clip(area); let inside = area.has(ui.m.0, ui.m.1);
        for (n, i) in self.s.items.iter().enumerate() {
            let Some(c) = self.cards.iter_mut().find(|c| c.id == i.id) else { continue }; let a = r(12.0, HEAD + c.y.x - self.scroll.x, cw, c.h); if a.bottom() < HEAD || a.y > g.h { continue; }
            let hot = inside && ui.over(a); let k = c.k.x.clamp(0.0, 1.0); if k < 1.0 { g.layer(area, 0.0, k); }
            g.round(a, 6.0, if hot && ui.down == Some(Act::Item(i.id)) { t.ctl_press } else if hot { t.ctl_hover } else { t.ctl }); g.stroke(a, 6.0, t.card_stroke, 1.0); if n == self.sel { g.stroke(a.inset(0.5, 0.5), 6.0, t.accent, 1.5); }
            if inside { ui.hit(a, Act::Item(i.id)); }
            let b = r(a.x + 12.0, a.y + 12.0, a.w - 64.0, a.h - 24.0); g.clip(b.intersect(&area));
            if let Some(m) = &i.thumb {
                if c.bmp.as_ref().is_none_or(|b| b.0 != g.id) { c.bmp = g.bitmap(m.w, m.h, &m.px).map(|b| (g.id, b)); }
                let (w, h) = (i.size.0 as f32 / g.scale, i.size.1 as f32 / g.scale); let q = (b.w / w).min(b.h / h).min(1.0); if let Some(p) = &c.bmp { g.photo(&p.1, r(b.x, b.y + (b.h - h * q) / 2.0, w * q, h * q), None, false); }
            } else if let Some(s) = i.text() { g.para(&head(s), b.x, b.y - 2.0, b.w, var(14.0), t.text); }
            g.unclip();
            let (e, p) = (r(a.right() - 40.0, a.y + 6.0, 32.0, 28.0), r(a.right() - 40.0, a.bottom() - 34.0, 32.0, 28.0));
            if inside { ui.btn(g, &t, e, 0xE712, "", Act::More(i.id), false, ""); } else { g.glyph(0xE712, e, 16.0, t.text); }
            if hot || i.pin || n == self.sel { let gl = if i.pin { 0xE842 } else { 0xE718 }; if inside { ui.btn(g, &t, p, 0, "", Act::Pin(i.id), false, ""); } g.glyph(gl, p, 14.0, if i.pin { t.accent } else { t.text2 }); }
            let q = c.more.x.clamp(0.0, 1.0);
            if q > 0.01 {
                let n = if i.text().is_some() { 2.0 } else { 1.0 }; let w = 8.0 + n * 40.0; let f = r(e.x - 4.0 - w + (1.0 - q) * 16.0, a.y + 4.0, w, 40.0);
                g.layer(area, 0.0, q); g.shadow(f, 8.0, 12.0, 4.0, 0.3); g.round(f, 8.0, t.flyout); g.stroke(f, 8.0, t.ctl_stroke, 1.0); if inside { ui.hit(f, Act::Bar); }
                let mut x = f.x + 6.0; if i.text().is_some() { ui.btn(g, &t, r(x, f.y + 4.0, 36.0, 32.0), 0xE8D2, "", Act::Plain(i.id), false, "Вставить как текст"); x += 40.0; } ui.btn(g, &t, r(x, f.y + 4.0, 36.0, 32.0), 0xE74D, "", Act::Del(i.id), false, "Удалить"); g.end_layer();
            }
            if k < 1.0 { g.end_layer(); }
        }
        if self.lim() > 0.0 { let v = self.view(); let h = (v * v / self.full).max(28.0); let y = HEAD + (v - h) * self.scroll.x / self.lim(); let wide = ui.m.0 > g.w - 12.0 || self.bar.is_some(); let w = if wide { 6.0 } else { 2.0 }; g.round(r(g.w - 3.0 - w, y, w, h), w / 2.0, t.text3); }
        g.unclip(); self.wait = ui.tips(g, &t); self.ui = ui; if mv { cx.redraw(); }
    }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        let h = cx.hwnd;
        match e {
            Ev::User(TOGGLE, ..) => if self.up { self.hide(h) } else { self.show(h) },
            Ev::User(NEW, ..) => { let v = std::mem::take(&mut *self.q.lock().unwrap()); for i in v { self.s.add(i); } if self.up { cx.redraw(); } }
            Ev::User(QUIT, ..) => unsafe { PostQuitMessage(0) },
            Ev::User(hotkey::KEYS, k, _) if self.up => self.event(Ev::Key(k as u32), cx),
            Ev::Key(k) => {
                let n = self.s.items.len(); let id = self.s.items.get(self.sel).map(|i| i.id);
                match VIRTUAL_KEY(k as u16) { VK_ESCAPE => if self.open.take().is_none() { return self.hide(h); }, VK_UP => self.sel = self.sel.saturating_sub(1), VK_DOWN => self.sel = (self.sel + 1).min(n.saturating_sub(1)), VK_HOME => self.sel = 0, VK_END => self.sel = n.saturating_sub(1), VK_RETURN => if let Some(i) = id { return self.paste(i, false, h); }, VK_DELETE => if let Some(i) = id { self.act(Act::Del(i), h); }, _ => {} }
                self.reveal(); cx.redraw();
            }
            Ev::Wheel(d) => { self.scroll.to = (self.scroll.to - d * 96.0).clamp(0.0, self.lim()); cx.redraw(); }
            Ev::Move(x, y) => { if self.ui.m == (x, y) { return; } self.ui.m = (x, y); if let Some(p) = self.bar { let v = self.view(); let b = (v * v / self.full).max(28.0); let to = ((y - p - HEAD) / (v - b) * self.lim()).clamp(0.0, self.lim()); self.scroll.jump(to); } cx.redraw(); }
            Ev::Leave => { self.ui.m = (-1.0, -1.0); cx.redraw(); }
            Ev::Down(x, y, _) => {
                self.ui.m = (x, y); if x > W - 12.0 && y > HEAD && self.lim() > 0.0 { let v = self.view(); let b = (v * v / self.full).max(28.0); let t = HEAD + (v - b) * self.scroll.x / self.lim(); self.bar = Some(if y >= t && y <= t + b { y - t } else { b / 2.0 }); cx.capture(true); }
                else { self.ui.down = self.ui.at(x, y); } cx.redraw();
            }
            Ev::Up(x, y) => { if self.bar.take().is_some() { cx.capture(false); } if let Some(d) = self.ui.down.take() { if self.ui.at(x, y) == Some(d) { self.act(d, h); } } cx.redraw(); }
            Ev::Timer(2) => { unsafe { let _ = KillTimer(Some(h), 2); if TRY.load(Ordering::Relaxed) { PostQuitMessage(0); } } if !self.up { self.next = Some(Box::new(|h| { win::unload(h); 0 })); } }
            Ev::Timer(_) => unsafe {
                if !self.up { return; } if self.wait { cx.redraw(); }
                // Окно без фокуса: само следит, не нажали ли мимо и не сменилась ли программа.
                // Младший бит ловит и щелчок короче промежутка между проверками.
                let out = ((GetAsyncKeyState(VK_LBUTTON.0 as i32) != 0) | (GetAsyncKeyState(VK_RBUTTON.0 as i32) != 0)) && { let (mut p, mut q) = (POINT::default(), RECT::default()); let _ = GetCursorPos(&mut p); let _ = GetWindowRect(h, &mut q); !PtInRect(&q, p).as_bool() };
                if self.bar.is_none() && (out || GetForegroundWindow().0 as isize != self.fg) { self.hide(h); }
            },
            Ev::Theme => { self.t = Theme::new(system_dark()); cx.redraw(); }
            _ => {}
        }
    }
}
/// Чтение буфера обмена в своём потоке: большая картинка не задержит ни окно, ни программу, которая её скопировала.
fn listen(to: HWND, q: Arc<Mutex<Vec<Item>>>) {
    thread_local! { static X: std::cell::RefCell<Option<(isize, Arc<Mutex<Vec<Item>>>)>> = const { std::cell::RefCell::new(None) }; }
    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m == WM_CLIPBOARDUPDATE { if let Some(i) = store::read(Some(h)) { X.with(|x| if let Some((to, q)) = &*x.borrow() { q.lock().unwrap().push(i); let _ = PostMessageW(Some(HWND(*to as _)), WM_APP + NEW, WPARAM(0), LPARAM(0)); }); } return LRESULT(0); }
        DefWindowProcW(h, m, w, l)
    }
    let to = to.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        X.with(|x| *x.borrow_mut() = Some((to, q)));
        let c = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: wl!("RustWinClipListen"), ..Default::default() }; RegisterClassW(&c);
        let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), c.lpszClassName, None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) else { return };
        let _ = AddClipboardFormatListener(h); SendMessageW(h, WM_CLIPBOARDUPDATE, None, None);
        let mut m = MSG::default(); while GetMessageW(&mut m, None, 0, 0).as_bool() { DispatchMessageW(&m); }
    });
}
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect(); let test = home().is_some();
    let msg = match a.first().map(|s| s.as_str()) { Some("/run") => 0, Some("/quit") => QUIT, _ => TOGGLE };
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        let (cls, name) = if test { (wl!("RustWinClipTest"), "RustWinClipTest") } else { (wl!("RustWinClip"), "RustWinClip") };
        let _m = CreateMutexW(None, true, if test { wl!(r"Local\RustWinClipTest") } else { wl!(r"Local\RustWinClip") });
        if GetLastError() == ERROR_ALREADY_EXISTS { for _ in 0..40 { if let Ok(h) = FindWindowW(cls, None) { if msg != 0 { let _ = PostMessageW(Some(h), WM_APP + msg, WPARAM(0), LPARAM(0)); } return; } Sleep(50); } return; }
        if msg == QUIT { return; }
        let q = Arc::new(Mutex::new(vec![])); let q2 = q.clone(); let mut s = Store::open(&data());
        // Пробная копия показывает образцы и настоящий буфер обмена не читает.
        if test { if let Ok(d) = std::fs::read_dir(data().join("seed")) { let mut v: Vec<_> = d.flatten().map(|e| e.path()).collect(); v.sort(); for p in v { let b = std::fs::read(&p).unwrap_or_default(); if p.extension().is_some_and(|e| e == "png") { if let Some(i) = Item::of_png(b) { s.add(i); } } else { s.add(Item::of_text(&String::from_utf8_lossy(&b))); } } } }
        let (h, _) = win::create(Opts { class: name, title: "Буфер обмена", size: (W, H), pos: None, icon: 1, resizable: false, caption_h: 0.0, kind: Frame::Flyout }, |_| Box::new(Clip { t: Theme::new(system_dark()), ui: Ui::default(), s, cards: vec![], q: q2, sel: 0, open: None, scroll: Spring::new(0.0, 380.0, 1.0), full: 0.0, up: false, fg: 0, clk: Clock::default(), next: None, bar: None, wait: false }));
        let once = a.first().is_some_and(|s| s == "/try"); TRY.store(once, Ordering::Relaxed);
        if !test { listen(h, q); }
        if !test && !once { hotkey::start(h, vec![Combo { vk: 0x56, win: true, shift: false, msg: WM_APP + TOGGLE }]); }
        if msg != 0 { let _ = PostMessageW(Some(h), WM_APP + msg, WPARAM(0), LPARAM(0)); }
        win::pump();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn placement() {
        let m = RECT { left: 0, top: 0, right: 1000, bottom: 800 }; let c = |x, y| RECT { left: x, top: y, right: x + 1, bottom: y + 20 };
        assert_eq!(put_at(c(100, 100), m, 300, 400, 8), (100, 128)); assert_eq!(put_at(c(900, 700), m, 300, 400, 8), (692, 292)); assert_eq!(put_at(c(5, 390), m, 300, 400, 8), (8, 392));
    }
    #[test] fn preview_text() { assert_eq!(head("\r\n\n  a\tb\n1\n2\n3\n4\n5"), "  a    b\n1\n2\n3"); assert_eq!(head(&"я".repeat(900)).chars().count(), 400); }
}
