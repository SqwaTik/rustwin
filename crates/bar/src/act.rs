//! Действия: запуск программ, окна, клавиши Windows, питание.
use std::path::PathBuf;
use windows::core::{w as wl, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::w;
use crate::tasks::{Pin, Win, EXPLORER};

/// При проверке ничего не запускается и чужие окна не трогаются: действие только попадает в журнал.
fn dry(s: String) -> bool {
    if !crate::test() { return false; }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::dir().join("log.txt")) { let _ = writeln!(f, "{s}"); }
    true
}
pub fn run(file: &str, args: &str, admin: bool) {
    if dry(format!("run {admin} {file} {args}")) { return; }
    let (f, a, d) = (w(file), w(args), w(&std::env::var("USERPROFILE").unwrap_or_default()));
    unsafe { let _ = AllowSetForegroundWindow(ASFW_ANY); }
    // Оболочка может думать секунды (сеть, запрос прав), поэтому — отдельный поток.
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOASYNC, lpVerb: if admin { wl!("runas") } else { PCWSTR::null() }, lpFile: PCWSTR(f.as_ptr()),
            lpParameters: if a.len() < 2 { PCWSTR::null() } else { PCWSTR(a.as_ptr()) }, lpDirectory: PCWSTR(d.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default() };
        let _ = ShellExecuteExW(&mut i);
    });
}
/// Проводник на Rust, если он применён в «Ржавчине».
fn explorer() -> String {
    let p = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join(r"RustWin\RustExplorer.exe");
    if p.is_file() { p.to_string_lossy().into_owned() } else { "explorer.exe".into() }
}
pub fn launch(p: Option<&Pin>, x: Option<&Win>, admin: bool) {
    if p.and_then(|p| p.aumid.as_deref()).or(x.and_then(|x| x.aumid.as_deref())).is_some_and(|a| a.eq_ignore_ascii_case(EXPLORER)) { return run(&explorer(), "", admin); }
    match (p, x) { (Some(p), _) => run(&p.name, "", admin), (_, Some(x)) if x.known => run(&format!("shell:AppsFolder\\{}", x.aumid.as_deref().unwrap_or("")), "", admin), (_, Some(x)) => run(&x.exe, "", admin), _ => {} }
}
pub fn activate(h: isize) {
    if dry(format!("activate {h}")) { return; }
    unsafe { let h = HWND(h as _); if IsIconic(h).as_bool() { let _ = ShowWindowAsync(h, SW_RESTORE); } SwitchToThisWindow(h, true); }
}
pub fn minimize(h: isize) { if !dry(format!("minimize {h}")) { unsafe { let _ = ShowWindowAsync(HWND(h as _), SW_MINIMIZE); } } }
pub fn close(h: isize) { if !dry(format!("close {h}")) { unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)); } } }

/// Наша метка на нажатиях: «Пуск» на Rust по ней узнаёт их и не перехватывает.
const MAGIC: usize = 0x5257_5354;
/// Сочетание с клавишей Windows; без второй клавиши — просто Windows.
pub fn win_key(vk: Option<VIRTUAL_KEY>) {
    if dry(format!("win+{:?}", vk.map(|v| v.0))) { return; }
    let k = |vk, up: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, dwExtraInfo: MAGIC, ..Default::default() } } };
    let mut v = vec![k(VK_LWIN, false)];
    if let Some(x) = vk { v.extend([k(x, false), k(x, true)]); }
    v.push(k(VK_LWIN, true));
    unsafe { SendInput(&v, size_of::<INPUT>() as i32); }
}
/// Просит «Пуск» на Rust, если он работает: 0x10 — меню, 0x11 — поиск, 0x12 — «Выполнить».
pub fn start(msg: u32) {
    if dry(format!("start {msg:x}")) { return; }
    unsafe {
        if let Ok(h) = FindWindowW(wl!("RustWinStart"), None) {
            let mut p = 0;
            GetWindowThreadProcessId(h, Some(&mut p));
            let _ = AllowSetForegroundWindow(p);
            let _ = PostMessageW(Some(h), WM_APP + msg, WPARAM(0), LPARAM(0));
            return;
        }
    }
    win_key(match msg { 0x10 => None, 0x11 => Some(VK_S), _ => Some(VK_R) });
}
pub fn set_lang(h: u32) {
    if dry(format!("lang {h:x}")) { return; }
    unsafe { let f = GetForegroundWindow(); let _ = PostMessageW(Some(f), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(h as i32 as isize)); }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Power { SignOut, Sleep, Off, Restart }
pub fn power(p: Power) {
    if dry(format!("power {p:?}")) { return; }
    std::thread::spawn(move || unsafe {
        let why = SHUTDOWN_REASON(SHTDN_REASON_MAJOR_OTHER.0 | SHTDN_REASON_FLAG_PLANNED.0);
        privilege();
        match p {
            Power::Sleep => { SetSuspendState(false, false, false); }
            Power::SignOut => { let _ = ExitWindowsEx(EWX_LOGOFF, why); }
            _ => {
                let fast = wingfx::reg::Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Power").and_then(|k| k.u32("HiberbootEnabled")) == Some(1);
                InitiateShutdownW(None, None, 0, if p == Power::Restart { SHUTDOWN_RESTART | SHUTDOWN_RESTARTAPPS } else if fast { SHUTDOWN_POWEROFF | SHUTDOWN_HYBRID } else { SHUTDOWN_POWEROFF }, why);
            }
        }
    });
}
unsafe fn privilege() {
    let mut t = HANDLE::default();
    if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut t).is_err() { return; }
    let mut p = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
    p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    if LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut p.Privileges[0].Luid).is_ok() { let _ = AdjustTokenPrivileges(t, false, Some(&p), 0, None, None); }
    let _ = CloseHandle(t);
}
