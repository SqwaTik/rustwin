//! Проводник: вкладки, вес папок, мгновенный поиск по диску.
//! Запуск: путь, /select,путь, /quit. Все окна живут в одном процессе.
#![windows_subsystem = "windows"]
mod art; mod draw; mod fly; mod grid; mod icons; mod index; mod load; mod menus; mod model; mod ops; mod ui;
use model::*;
use std::cell::Cell;
use std::rc::Rc;
use windows::core::{w as wl, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::{DataExchange::COPYDATASTRUCT, Environment::GetCommandLineW, Threading::*};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::win::{self, Frame, Opts};
use wingfx::*;

/// Хвост командной строки как есть: «"C:\"» обычный разбор ломает.
pub fn tail(s: &str) -> String { let s = s.trim_start(); (if let Some(q) = s.strip_prefix('"') { q.split_once('"').map_or("", |x| x.1) } else { s.split_once(' ').map_or("", |x| x.1) }).trim().into() }
pub enum Ask { Open(Loc, Vec<String>), File(String), System(String), Start }
pub fn parse(a: &str) -> Ask {
    let a = a.trim();
    let clean = |s: &str| s.trim().trim_matches('"').trim().to_string();
    let l = a.to_lowercase();
    if l.is_empty() { return Ask::Start; }
    if let Some(i) = l.find("/select,") { let p = norm(&clean(&a[i + 8..])); return match parent(&p) { Some(d) => Ask::Open(Loc::Dir(d), vec![p]), None => ui::parse_loc(&p).map_or(Ask::Start, |l| Ask::Open(l, vec![])) }; }
    let mut p = clean(a);
    while let Some(r) = ["/n", "/e", "/root"].iter().find_map(|k| p.to_lowercase().starts_with(k).then(|| p[k.len()..].to_string())) { if !r.is_empty() && !r.starts_with([',', ' ']) { break; } p = clean(r.trim_start_matches([',', ' '])); }
    if p.is_empty() { return Ask::Start; }
    if let Some(l) = ui::parse_loc(&p) { return Ask::Open(l, vec![]); }
    if p.contains("::{") || p.to_lowercase().starts_with("shell:") { return Ask::System(p); }
    if std::path::Path::new(&long(&p)).is_file() { return Ask::File(p); }
    // Папки нет: открываем её, окно само скажет, что она не найдена.
    if p.len() > 2 && (p.as_bytes()[1] == b':' || p.starts_with(r"\\")) { Ask::Open(Loc::Dir(norm(&p)), vec![]) } else { Ask::System(p) }
}
pub fn open_args(a: &str) {
    match parse(a) {
        Ask::Open(l, v) => window(Some(l), v),
        Ask::Start => window(None, vec![]),
        Ask::File(p) => ops::open(HWND::default(), &p, None),
        Ask::System(p) => ops::exec(HWND::default(), &menus::win_explorer(), None, Some(&p), None),
    }
}
pub fn window(l: Option<Loc>, sel: Vec<String>) {
    let (class, reg) = ui::glob(|g| (g.class.clone(), g.reg.clone()));
    let k = reg::Key::open(windows::Win32::System::Registry::HKEY_CURRENT_USER, &reg);
    let g = |n: &str| k.as_ref().and_then(|k| k.u32(n));
    let mut pos = match (g("X"), g("Y"), g("W"), g("H")) { (Some(x), Some(y), Some(w), Some(h)) => Some((x as i32, y as i32, w as i32, h as i32, g("Max") == Some(1))), _ => None };
    // Следующее окно открывается со сдвигом, чтобы не закрыть предыдущее целиком.
    unsafe { if let (Some(p), Ok(h)) = (&mut pos, FindWindowW(PCWSTR(w(&class).as_ptr()), None)) { let mut q = RECT::default(); let _ = GetWindowRect(h, &mut q); if !IsIconic(h).as_bool() && !IsZoomed(h).as_bool() { *p = (q.left + 32, q.top + 32, q.right - q.left, q.bottom - q.top, false); } } }
    let o = |class, kind| Opts { class, title: "Проводник", size: (1200.0, 760.0), pos, icon: 1, resizable: true, caption_h: 40.8, kind };
    let cell = Rc::new(Cell::new(HWND::default()));
    let (h, show) = win::create(o(&class, Frame::Normal), |h| {
        cell.set(h);
        let t = Theme::new(system_dark());
        let f = [0usize, 1].map(|l| { let sh = fly::Sh::default(); let s = sh.clone(); let (f, _) = win::create(Opts { pos: None, ..o("RustWinExplorerMenu", Frame::Flyout) }, |fh| Box::new(fly::Fly::new(fh, h, l, s, t))); (f, sh) });
        let mut u = ui::Ui::new(h, f);
        u.new_tab(l.unwrap_or_else(ui::start_loc), true);
        if !sel.is_empty() { u.reveal(sel, false); }
        Box::new(u)
    });
    unsafe {
        icon(h);
        let _ = ShowWindow(h, show);
        front(h);
        let _ = windows::Win32::Graphics::Gdi::UpdateWindow(h);
    }
}
/// Значок окна берём у проводника Windows.
unsafe fn icon(h: HWND) {
    thread_local!(static I: Cell<Option<(HICON, HICON)>> = const { Cell::new(None) });
    let (b, s) = I.get().unwrap_or_else(|| { let (mut b, mut s) = (HICON::default(), HICON::default()); ExtractIconExW(PCWSTR(w(&menus::win_explorer()).as_ptr()), 0, Some(&mut b), Some(&mut s), 1); I.set(Some((b, s))); (b, s) });
    if !b.is_invalid() { SendMessageW(h, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(b.0 as isize))); SendMessageW(h, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(s.0 as isize))); }
}
unsafe fn front(h: HWND) {
    if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h { return; }
    let (me, other) = (GetCurrentThreadId(), GetWindowThreadProcessId(GetForegroundWindow(), None));
    let a = other != 0 && other != me && AttachThreadInput(me, other, true).as_bool();
    let _ = SetForegroundWindow(h);
    let _ = SetFocus(Some(h));
    if a { let _ = AttachThreadInput(me, other, false); }
}
fn main() {
    let test = std::env::var("RUSTWIN_TEST").ok();
    let arg = tail(&unsafe { GetCommandLineW().to_string() }.unwrap_or_default());
    let class = if test.is_some() { "RustWinExplorerTest" } else { "RustWinExplorer" };
    let quit = arg.eq_ignore_ascii_case("/quit");
    unsafe {
        let _m = CreateMutexW(None, true, if test.is_some() { wl!(r"Local\RustWinExplorerTest") } else { wl!(r"Local\RustWinExplorer") });
        // Окно уже есть — просим его открыть ещё одно: так папка появляется мгновенно.
        if GetLastError() == ERROR_ALREADY_EXISTS {
            for _ in 0..40 {
                if let Ok(h) = FindWindowW(PCWSTR(w(class).as_ptr()), None) {
                    let mut p = 0;
                    GetWindowThreadProcessId(h, Some(&mut p));
                    let _ = AllowSetForegroundWindow(p);
                    if quit { let mut v: Vec<HWND> = vec![]; let _ = EnumWindows(Some(collect), LPARAM(&mut v as *mut _ as isize)); for h in v { let mut q = 0; GetWindowThreadProcessId(h, Some(&mut q)); let mut c = [0u16; 64]; let n = GetClassNameW(h, &mut c) as usize; if q == p && from_w(&c[..n]) == class { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); } } return; }
                    // Относительный путь понятен только из нашей папки.
                    let a = match parse(&arg) { Ask::Open(..) | Ask::Start | Ask::System(_) => arg.clone(), Ask::File(p) => std::path::absolute(&p).map_or(p, |x| x.to_string_lossy().into()) };
                    let b = a.as_bytes();
                    let c = COPYDATASTRUCT { dwData: 1, cbData: b.len() as u32, lpData: b.as_ptr() as _ };
                    let mut r = 0;
                    if SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&c as *const _ as isize), SMTO_ABORTIFHUNG, 5000, Some(&mut r)).0 != 0 { return; }
                }
                Sleep(50);
            }
            if quit { return; }
        }
        if quit { return; }
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        let _ = SetCurrentProcessExplicitAppUserModelID(if test.is_some() { wl!("RustWin.ExplorerTest") } else { wl!("Microsoft.Windows.Explorer") });
        let home = test.filter(|t| t.len() > 3).unwrap_or_else(|| std::env::var("LOCALAPPDATA").unwrap_or_default() + r"\RustWin");
        let _ = std::fs::create_dir_all(&home);
        let reg = format!(r"Software\RustWin\Explorer{}", if class.ends_with("Test") { "Test" } else { "" });
        ui::G.with(|g| *g.borrow_mut() = Some(ui::Shared { index: index::Index::new(&home), class: class.into(), reg }));
        match parse(&arg) { Ask::File(_) | Ask::System(_) => { open_args(&arg); Sleep(1500); return; } _ => open_args(&arg) }
        ui::glob(|g| g.index.start());
        win::pump();
        ui::glob(|g| g.index.stop());
        windows::Win32::System::Ole::OleUninitialize();
    }
}
unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> windows::core::BOOL { (*(l.0 as *mut Vec<HWND>)).push(h); true.into() }

#[cfg(test)]
mod tests {
    use super::*;
    fn s(a: Ask) -> String { match a { Ask::Open(l, v) => format!("open {} {}", ui::key_of(&l), v.join("|")).trim().into(), Ask::File(p) => format!("file {p}"), Ask::System(p) => format!("sys {p}"), Ask::Start => "start".into() } }
    #[test] fn command_line() {
        assert_eq!(tail(r#""C:\a b\x.exe" "C:\""#), r#""C:\""#);
        assert_eq!(tail(r"x.exe C:\Windows"), r"C:\Windows");
        assert_eq!(tail(r#""C:\x.exe""#), "");
        for (a, b) in [("", "start"), (r#""C:\""#, r"open c:\"), (r#""C:\Windows""#, r"open c:\windows"), (r#"/select,"C:\Windows\explorer.exe""#, r"open c:\windows C:\Windows\explorer.exe"), (r"/e,C:\Windows", r"open c:\windows"), ("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", "open pc"), ("shell:RecycleBinFolder", "sys shell:RecycleBinFolder"), (r#""C:\Windows\win.ini""#, r"file C:\Windows\win.ini"), (r"C:\нет такой", r"open c:\нет такой"), ("/n", "start"), ("%windir%", r"open c:\windows")] { assert_eq!(s(parse(a)), b, "{a}"); }
    }
}
