//! Пуск, поиск и окно «Выполнить». Живёт в фоне и открывается клавишей Win, Win+S, Win+R или кнопкой «Пуск».
//! Запуск: без параметров — фоном; /start /search /run — открыть; /quit — выйти; /try — открыть без перехвата клавиш.
#![windows_subsystem = "windows"]
mod apps;
mod files;
mod flyout;
mod hook;
mod icons;
mod launch;
mod panel;
mod run;
mod search;
mod settings;
mod store;
use std::sync::atomic::Ordering;
use windows::core::w as wl;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::win::{self, Frame, Opts};
use wingfx::Theme;

pub const MSG_START: u32 = WM_APP + 0x10;
pub const MSG_SEARCH: u32 = WM_APP + 0x11;
pub const MSG_RUN: u32 = WM_APP + 0x12;
pub const MSG_QUIT: u32 = WM_APP + 0x13;
pub const MSG_DONE: u32 = WM_APP + 0x14;

/// У «Пуска» и панели задач своя настройка темы, отдельная от темы программ.
pub fn theme() -> Theme {
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;
    let v = wingfx::reg::Key::open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").and_then(|k| k.u32("SystemUsesLightTheme"));
    Theme::new(v == Some(0))
}
/// Цвет ссылок и отметки «Новое».
pub fn link(t: &Theme) -> u32 { if t.dark { wingfx::accent_palette()[0] } else { wingfx::accent_palette()[5] } }
/// Папка, по которой берётся обычный жёлтый значок.
pub fn folder_icon() -> &'static str {
    static P: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    P.get_or_init(|| apps::known(&windows::Win32::UI::Shell::FOLDERID_ProgramFilesCommon).to_string_lossy().into_owned())
}
/// Выводит окно вперёд. Windows разрешает это не всегда, поэтому есть запасной путь.
pub fn front(h: HWND) {
    unsafe {
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h { return; }
        let (me, other) = (GetCurrentThreadId(), GetWindowThreadProcessId(GetForegroundWindow(), None));
        let a = other != 0 && other != me && AttachThreadInput(me, other, true).as_bool();
        let _ = SetForegroundWindow(h);
        let _ = SetFocus(Some(h));
        if a { let _ = AttachThreadInput(me, other, false); }
    }
}
fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default().to_lowercase();
    let test = arg == "/test";
    launch::TEST.store(test, Ordering::Relaxed);
    launch::TRY.store(arg == "/try", Ordering::Relaxed);
    let msg = match arg.as_str() { "/start" | "/try" | "/test" => MSG_START, "/search" => MSG_SEARCH, "/run" => MSG_RUN, "/quit" => MSG_QUIT, _ => 0 };
    unsafe {
        // Вторая копия только передаёт просьбу первой.
        let _m = CreateMutexW(None, true, if test { wl!(r"Local\RustWinStartTest") } else { wl!(r"Local\RustWinStart") });
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if test { return; }
            for _ in 0..40 {
                if let Ok(h) = FindWindowW(wl!("RustWinStart"), None) {
                    let mut p = 0;
                    GetWindowThreadProcessId(h, Some(&mut p));
                    let _ = AllowSetForegroundWindow(p);
                    if msg != 0 { let _ = PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0)); }
                    return;
                }
                Sleep(50);
            }
            return;
        }
        if msg == MSG_QUIT { return; }
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let cls = if test { "RustWinStartTest" } else { "RustWinStart" };
        let o = |class, kind| Opts { class, title: "Пуск", size: (642.4, 726.4), pos: None, icon: 1, resizable: false, caption_h: 0.0, kind };
        let sh = flyout::Sh::default();
        let s2 = sh.clone();
        let cell = std::rc::Rc::new(std::cell::Cell::new(HWND::default()));
        // Меню создаётся первым, чтобы панель сразу знала его окно, а владельца меню узнаёт из ячейки.
        let c2 = cell.clone();
        let (main, _) = win::create(o(cls, Frame::Panel), |h| {
            let (f, _) = win::create(o("RustWinStartMenu", Frame::Flyout), |fh| Box::new(flyout::Fly::new(fh, h, s2.clone(), theme())));
            c2.set(f);
            let mut p = panel::Panel::new(h);
            p.link(f, s2);
            Box::new(p)
        });
        if !test && arg != "/try" { hook::start(main); }
        if msg != 0 { let _ = PostMessageW(Some(main), msg, WPARAM(0), LPARAM(0)); }
        win::pump();
    }
}
