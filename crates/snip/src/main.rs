#![windows_subsystem = "windows"]
//! «Ножницы»: Win + Shift + S, снимок в буфер обмена и в папку, уведомление и редактор.
mod ed;
mod shot;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;
use windows::core::w as wl;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::hotkey::{self, Combo};
use wingfx::img::{Fmt, Img};
use wingfx::ui::Ui;
use wingfx::win::{self, App, Ctx, Ev, Frame, Hit, Modal, Opts};
use wingfx::*;

const DONE: u32 = 1;
const SAVED: u32 = 2;
const SNAP: u32 = 0x10;
const FULL: u32 = 0x11;
const QUIT: u32 = 0x13;
const TW: f32 = 364.0;
const TH: f32 = 330.0;
pub fn home() -> Option<PathBuf> { std::env::var_os("RUSTWIN_HOME").map(PathBuf::from) }
pub fn folder() -> PathBuf {
    if let Some(h) = home() { return h.join("Screenshots"); }
    unsafe { windows::Win32::UI::Shell::SHGetKnownFolderPath(&windows::Win32::UI::Shell::FOLDERID_Screenshots, Default::default(), None).ok().and_then(|p| { let s = p.to_string().ok(); windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _)); s }) }.map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}
pub fn stamp() -> String { let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }; format!("Снимок экрана {}-{:02}-{:02} {:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond) }
/// Имя, которого в папке ещё нет.
pub fn free(d: &Path, name: &str) -> PathBuf { let mut p = d.join(format!("{name}.png")); let mut n = 2; while p.exists() { p = d.join(format!("{name} ({n}).png")); n += 1; } p }
/// Буфер обмена в пробном режиме не трогаем.
pub fn copy(i: &Img, h: HWND) -> bool { home().is_some() || i.to_clipboard(Some(h)) }
pub fn spawn(args: &[&std::ffi::OsStr]) { if let Ok(e) = std::env::current_exe() { let _ = std::process::Command::new(e).args(args).spawn(); } }

#[derive(Clone, Copy, PartialEq)] enum Act { Open, Close, Edit, Folder }
/// Живёт всё время; окно — это само уведомление, пока оно скрыто, Direct3D не загружен.
struct Res { t: Theme, ui: Ui<Act>, slot: shot::Slot, thumb: Option<Img>, bmp: Option<(u32, ID2D1Bitmap)>, file: Option<PathBuf>, saved: std::sync::Arc<std::sync::Mutex<Option<Result<PathBuf, String>>>>, note: String, seen: Instant, up: bool, over: Option<HWND>, next: Option<Modal>, once: bool }
impl Res {
    fn hide(&mut self, h: HWND) { self.up = false; self.bmp = None; self.thumb = None; win::popup_hide(h); unsafe { let _ = KillTimer(Some(h), 1); win::unload(h); if self.once { PostQuitMessage(0); } } }
    fn begin(&mut self, h: HWND) {
        if self.over.is_some() { return; }
        self.hide_for_shot(h);
        let slot = self.slot.clone();
        self.next = Some(Box::new(move |h| { let o = shot::begin(if home().is_some() { "RustWinSnipOverTest" } else { "RustWinSnipOver" }, h, DONE, slot); hotkey::GRAB.store(true, std::sync::atomic::Ordering::Relaxed); o.0 as usize as u32 }));
    }
    fn hide_for_shot(&mut self, h: HWND) { if self.up { self.up = false; win::popup_hide(h); unsafe { let _ = windows::Win32::Graphics::Dwm::DwmFlush(); } } }
    fn got(&mut self, i: Img, h: HWND) {
        let ok = copy(&i, h); self.note = if ok { "Снимок скопирован в буфер обмена".into() } else { "Буфер обмена занят другой программой".into() };
        // Уменьшенная копия для уведомления; полный снимок уходит в файл и сразу освобождается.
        let k = (660.0 / i.w as f32).min(400.0 / i.h as f32).min(1.0); let (w, hh) = (((i.w as f32 * k) as u32).max(1), ((i.h as f32 * k) as u32).max(1));
        self.thumb = Some(small(&i, w, hh)); self.bmp = None; self.file = None;
        let (s, to) = (self.saved.clone(), h.0 as isize);
        std::thread::spawn(move || {
            let d = folder(); let _ = std::fs::create_dir_all(&d); let p = free(&d, &stamp());
            *s.lock().unwrap() = Some(i.save(&p, Fmt::Png).map(|_| p).map_err(|e| e.message())); drop(i);
            unsafe { let _ = PostMessageW(Some(HWND(to as _)), WM_APP + SAVED, WPARAM(0), LPARAM(0)); }
        });
        self.up = true; self.seen = Instant::now();
        unsafe {
            let mut p = POINT::default(); let _ = GetCursorPos(&mut p);
            let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }; let _ = GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut m);
            let s = win::scale(h); let (w, hh, g) = ((TW * s) as i32, (TH * s) as i32, (12.0 * s) as i32); let a = m.rcWork;
            SetTimer(Some(h), 1, 250, None);
            self.next = Some(Box::new(move |h| { win::popup_show(h, a.right - w - g, a.bottom - hh - g, w, hh, (60.0 * s) as i32, None); 0 }));
        }
    }
}
/// Уменьшение усреднением: миниатюра без ряби.
fn small(i: &Img, w: u32, h: u32) -> Img {
    let mut o = Img { w, h, px: Vec::with_capacity((w * h * 4) as usize) };
    for y in 0..h { let (a, b) = (y * i.h / h, ((y + 1) * i.h / h).max(y * i.h / h + 1)); for x in 0..w {
        let (c, d) = (x * i.w / w, ((x + 1) * i.w / w).max(x * i.w / w + 1)); let mut s = [0u32; 4];
        for q in a..b { for z in c..d { let e = ((q * i.w + z) * 4) as usize; for k in 0..4 { s[k] += i.px[e + k] as u32; } } }
        o.px.extend(s.map(|v| (v / ((b - a) * (d - c))) as u8));
    } }
    o
}
impl App for Res {
    fn theme(&self) -> Theme { self.t }
    fn hit(&self, _: f32, _: f32, _: f32) -> Hit { Hit::Client }
    fn modal(&mut self) -> Option<Modal> { self.next.take() }
    fn paint(&mut self, g: &mut Gfx, _: &Ctx) {
        let t = self.t; g.fill(r(0.0, 0.0, g.w, g.h), if t.dark { 0x18FFFFFF } else { 0x60FFFFFF });
        let mut ui = std::mem::take(&mut self.ui); ui.clear();
        ui.hit(r(0.0, 0.0, g.w, g.h), Act::Open);
        g.glyph(0xF406, r(16.0, 13.0, 18.0, 18.0), 15.0, t.accent); g.text("Ножницы", r(42.0, 10.0, 200.0, 24.0), var(12.0), Al::L, t.text);
        ui.btn(g, &t, r(g.w - 40.0, 8.0, 28.0, 28.0), 0, "", Act::Close, false, ""); g.glyph(0xE711, r(g.w - 40.0, 8.0, 28.0, 28.0), 10.0, t.text2);
        g.text(&self.note, r(16.0, 40.0, g.w - 32.0, 22.0), var(14.0).w(600), Al::L, t.text);
        let s = match (&self.file, self.saved.lock().unwrap().as_ref()) { (Some(_), _) => "Сохранён в папке «Снимки экрана»".into(), (None, Some(Err(e))) => format!("Не сохранён: {e}"), _ => "Сохраняется…".to_string() };
        g.text(&s, r(16.0, 62.0, g.w - 32.0, 20.0), var(14.0), Al::L, t.text2);
        let a = r(16.0, 92.0, g.w - 32.0, 180.0); g.layer(a, 4.0, 1.0); g.fill(a, if t.dark { 0x30000000 } else { 0x14000000 });
        if self.bmp.as_ref().is_none_or(|b| b.0 != g.id) { self.bmp = self.thumb.as_ref().and_then(|i| g.bitmap(i.w, i.h, &i.px)).map(|b| (g.id, b)); }
        if let (Some(b), Some(i)) = (&self.bmp, &self.thumb) { let (w, h) = (i.w as f32 / g.scale, i.h as f32 / g.scale); let k = (a.w / w).min(a.h / h).min(1.0); let (w, h) = (w * k, h * k); g.photo(&b.1, r(a.x + (a.w - w) / 2.0, a.y + (a.h - h) / 2.0, w, h), None, false); }
        g.end_layer();
        let w = (g.w - 40.0) / 2.0; ui.btn(g, &t, r(16.0, g.h - 46.0, w, 32.0), 0, "Исправить", Act::Edit, true, ""); ui.btn(g, &t, r(24.0 + w, g.h - 46.0, w, 32.0), 0, "Открыть папку", Act::Folder, true, "");
        self.ui = ui;
    }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        match e {
            Ev::User(SNAP, ..) => self.begin(cx.hwnd),
            Ev::User(FULL, ..) => { self.hide_for_shot(cx.hwnd); let i = shot::full(); self.got(i, cx.hwnd); }
            Ev::Modal(v) => if v != 0 { self.over = Some(HWND(v as usize as _)); },
            Ev::User(hotkey::KEYS, k, _) => if let Some(o) = self.over { unsafe { let _ = PostMessageW(Some(o), WM_KEYDOWN, WPARAM(k), LPARAM(0)); } },
            Ev::User(DONE, ..) => {
                self.over = None; hotkey::GRAB.store(false, std::sync::atomic::Ordering::Relaxed);
                let i = self.slot.borrow_mut().take();
                match i { Some(i) => self.got(i, cx.hwnd), None => self.hide(cx.hwnd) }
            }
            Ev::User(SAVED, ..) => { let v = self.saved.lock().unwrap().clone(); if let Some(Ok(p)) = v { self.file = Some(p); } cx.redraw(); }
            Ev::User(QUIT, ..) => unsafe { PostQuitMessage(0) },
            Ev::Move(x, y) => { self.ui.m = (x, y); self.seen = Instant::now(); cx.redraw(); }
            Ev::Leave => { self.ui.m = (-1.0, -1.0); cx.redraw(); }
            Ev::Down(x, y, _) => { self.ui.m = (x, y); self.ui.down = self.ui.at(x, y); cx.redraw(); }
            Ev::Up(x, y) => {
                let d = self.ui.down.take(); if d.is_none() || self.ui.at(x, y) != d { return cx.redraw(); }
                match (d, self.file.clone()) {
                    (Some(Act::Close), _) => self.hide(cx.hwnd),
                    (Some(Act::Folder), Some(p)) => { let _ = std::process::Command::new("explorer.exe").arg(folder_of(&p)).spawn(); self.hide(cx.hwnd); }
                    (Some(_), Some(p)) => { spawn(&["/edit".as_ref(), p.as_os_str()]); self.hide(cx.hwnd); }
                    _ => {}
                }
            }
            Ev::Timer(_) => if self.ui.m.0 < 0.0 && self.seen.elapsed().as_secs_f32() > 6.0 { self.hide(cx.hwnd); },
            Ev::Theme => { self.t = Theme::new(system_dark()); cx.redraw(); }
            _ => {}
        }
    }
}
fn folder_of(p: &Path) -> &Path { p.parent().unwrap_or(p) }

fn main() {
    let a: Vec<_> = std::env::args_os().skip(1).collect();
    let test = home().is_some(); let cmd = a.first().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        if !matches!(cmd.as_str(), "/run" | "/snip" | "/full" | "/quit") { return ed::open(a.last().filter(|s| *s != "/edit").map(PathBuf::from)); }
        let cls = if test { wl!("RustWinSnipTest") } else { wl!("RustWinSnip") };
        let msg = match cmd.as_str() { "/snip" => SNAP, "/full" => FULL, "/quit" => QUIT, _ => 0 };
        let _m = CreateMutexW(None, true, if test { wl!(r"Local\RustWinSnipTest") } else { wl!(r"Local\RustWinSnip") });
        if GetLastError() == ERROR_ALREADY_EXISTS {
            for _ in 0..40 {
                if let Ok(h) = FindWindowW(cls, None) {
                    let mut p = 0; GetWindowThreadProcessId(h, Some(&mut p)); let _ = AllowSetForegroundWindow(p);
                    if msg != 0 { let _ = PostMessageW(Some(h), WM_APP + msg, WPARAM(0), LPARAM(0)); }
                    return;
                }
                Sleep(50);
            }
            return;
        }
        if msg == QUIT { return; }
        // Без аргумента /run программа делает один снимок и выходит, когда уведомление закроется.
        let once = msg != 0;
        let c = cls.to_string().unwrap_or_default();
        let (h, _) = win::create(Opts { class: &c, title: "Ножницы", size: (TW, TH), pos: None, icon: 1, resizable: false, caption_h: 0.0, kind: Frame::Flyout }, |_| Box::new(Res {
            t: Theme::new(system_dark()), ui: Ui::default(), slot: Rc::new(RefCell::new(None)), thumb: None, bmp: None, file: None, saved: Default::default(), note: String::new(), seen: Instant::now(), up: false, over: None, next: None, once }));
        if !test && !once {
            let mut v = vec![Combo { vk: 0x53, win: true, shift: true, msg: WM_APP + SNAP }];
            // PrtScn открывает ножницы, только если это включено в «Параметрах».
            if reg::Key::open(windows::Win32::System::Registry::HKEY_CURRENT_USER, r"Control Panel\Keyboard").and_then(|k| k.u32("PrintScreenKeyForSnippingEnabled")) != Some(0) { v.push(Combo { vk: 0x2C, win: false, shift: false, msg: WM_APP + SNAP }); }
            hotkey::start(h, v);
        }
        if msg != 0 { let _ = PostMessageW(Some(h), WM_APP + msg, WPARAM(0), LPARAM(0)); }
        win::pump();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn thumbnails_and_names() {
        let i = Img { w: 4, h: 4, px: (0..16u8).flat_map(|k| [k * 10, 0, 0, 255]).collect() }; let s = small(&i, 2, 2); assert_eq!((s.px[0], s.px[4], s.px.len()), (25, 45, 16)); assert!(small(&i, 4, 4) == i);
        let d = std::env::temp_dir().join("rustwin-snip-names"); let _ = std::fs::create_dir_all(&d); assert_eq!(free(&d, "а"), d.join("а.png")); std::fs::write(d.join("а.png"), "").unwrap(); assert_eq!(free(&d, "а"), d.join("а (2).png")); let _ = std::fs::remove_dir_all(&d);
        assert!(stamp().starts_with("Снимок экрана 20") && stamp().len() == "Снимок экрана 2024-05-01 120000".len());
    }
}
