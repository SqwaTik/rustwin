//! Запуск программ, параметров и команд, питание компьютера.
use crate::apps::{expand, App};
use crate::settings::Go;
use std::path::Path;
use windows::core::{w as wl, Result, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::SearchPathW;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Shutdown::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::reg::Key;
use wingfx::w;

/// В режиме проверки ничего не запускается: действие только записывается в журнал.
pub static TEST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Пробный запуск из «Ржавчины»: клавиши не перехватываются, после закрытия программа выходит.
pub static TRY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn trial() -> bool { TRY.load(std::sync::atomic::Ordering::Relaxed) }
pub fn test() -> bool { TEST.load(std::sync::atomic::Ordering::Relaxed) }
fn dry(s: String) -> bool {
    if !test() { return false; }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("rustwin-start-test.log")) { let _ = writeln!(f, "{s}"); }
    true
}
fn home() -> String { std::env::var("USERPROFILE").unwrap_or_default() }
/// Оболочка может думать секунды (сеть, UAC), поэтому запускаем в отдельном потоке.
fn spawn(f: impl FnOnce() + Send + 'static) {
    // Разрешаем запускаемой программе выйти вперёд, пока активны мы сами.
    unsafe { let _ = AllowSetForegroundWindow(ASFW_ANY); }
    std::thread::spawn(move || unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE); f() });
}
pub fn shell(owner: Option<HWND>, file: &str, args: &str, admin: bool, quiet: bool) -> std::result::Result<(), WIN32_ERROR> {
    unsafe {
        let (f, a, d) = (w(file), w(args), w(&home()));
        let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOASYNC | if quiet { SEE_MASK_FLAG_NO_UI } else { 0 }, hwnd: owner.unwrap_or_default(), lpVerb: if admin { wl!("runas") } else { PCWSTR::null() },
            lpFile: PCWSTR(f.as_ptr()), lpParameters: if args.is_empty() { PCWSTR::null() } else { PCWSTR(a.as_ptr()) }, lpDirectory: PCWSTR(d.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default() };
        if ShellExecuteExW(&mut i).is_ok() { Ok(()) } else { Err(GetLastError()) }
    }
}
pub fn app(a: &App, admin: bool) {
    let n = a.shell_name();
    if dry(format!("app {admin} {n}")) { return; }
    spawn(move || { let _ = shell(None, &n, "", admin, false); });
}
pub fn path(p: &str, admin: bool) {
    let p = p.to_string();
    if dry(format!("path {admin} {p}")) { return; }
    spawn(move || { let _ = shell(None, &p, "", admin, false); });
}
pub fn command(c: &str, admin: bool) {
    if dry(format!("cmd {admin} {c}")) { return; }
    let (f, a) = split(&expand(c));
    spawn(move || { let _ = shell(None, &f, &a, admin, false); });
}
/// Открывает папку и выделяет в ней файл.
pub fn reveal(p: &str) {
    let p = p.to_string();
    if dry(format!("reveal {p}")) { return; }
    spawn(move || unsafe {
        let mut id = std::ptr::null_mut();
        if SHParseDisplayName(PCWSTR(w(&p).as_ptr()), None, &mut id, 0, None).is_ok() { let _ = SHOpenFolderAndSelectItems(id, None, 0); CoTaskMemFree(Some(id as _)); }
    });
}
pub fn setting(g: &Go) {
    if dry(format!("set {g:?}")) { return; }
    match g.clone() {
        Go::Control(n) => spawn(move || { let _ = shell(None, "control.exe", &format!("/name {n}"), false, false); }),
        Go::Page(p, t) => spawn(move || {
            let r: Result<u32> = unsafe { CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER).and_then(|m| {
                let _ = CoAllowSetForegroundWindow(&m, None);
                let a = if t.is_empty() { format!("page={p}") } else { format!("page={p}&target={t}") };
                m.ActivateApplication(wl!("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"), PCWSTR(w(&a).as_ptr()), AO_NONE)
            }) };
            if r.is_err() { let _ = shell(None, "ms-settings:", "", false, false); }
        }),
    }
}

// ---- разбор команды ----
/// Делит «программа параметры». Путь с пробелами без кавычек тоже понимает, если такой файл есть.
pub fn split(c: &str) -> (String, String) { split_with(c, &|p| Path::new(p).exists() || ["exe", "com", "bat", "cmd", "msc", "cpl"].iter().any(|e| Path::new(&format!("{p}.{e}")).is_file())) }
fn split_with(c: &str, exists: &dyn Fn(&str) -> bool) -> (String, String) {
    let c = c.trim();
    if let Some(r) = c.strip_prefix('"') { let (f, a) = r.split_once('"').unwrap_or((r, "")); return (f.trim().into(), a.trim().into()); }
    if exists(c) { return (c.into(), String::new()); }
    // Адреса и имена вида shell:… пробелами не делятся.
    if c.split(' ').next().is_some_and(|f| f.contains("://") || f.to_lowercase().starts_with("shell:") || f.to_lowercase().starts_with("ms-settings:")) { return (c.into(), String::new()); }
    if c.contains('\\') || c.contains('/') {
        for (i, _) in c.match_indices(' ') { if exists(&c[..i]) && c[..i].contains(['\\', '/']) { return (c[..i].into(), c[i..].trim().into()); } }
    }
    c.split_once(' ').map_or((c.into(), String::new()), |(f, a)| (f.into(), a.trim().into()))
}
/// Возвращает введённую команду, если её первое слово — программа из PATH, существующий путь или адрес.
pub fn in_path(q: &str) -> Option<String> {
    let q = q.trim();
    let e = expand(q);
    let low = e.to_lowercase();
    if ["http://", "https://", "shell:", "ms-settings:", "ftp://"].iter().any(|p| low.starts_with(p) && low.len() > p.len()) { return Some(q.into()); }
    if (low.get(1..3) == Some(":\\") || low.starts_with("\\\\") && low.len() > 4) && Path::new(&split(&e).0).exists() { return Some(q.into()); }
    let f = split(&e).0;
    if f.chars().count() < 2 || f.contains(['\\', '/', ':', '*', '?']) { return None; }
    let ok = if f.to_lowercase().ends_with(".msc") || f.to_lowercase().ends_with(".cpl") || f.to_lowercase().ends_with(".exe") { find(&f, None) } else { find(&f, Some(".exe")) };
    ok.then(|| q.into())
}
fn find(f: &str, ext: Option<&str>) -> bool {
    unsafe {
        let e = ext.map(w);
        let mut b = [0u16; 1024];
        SearchPathW(None, PCWSTR(w(f).as_ptr()), e.as_ref().map_or(PCWSTR::null(), |e| PCWSTR(e.as_ptr())), Some(&mut b), None) != 0
    }
}

// ---- питание ----
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Power { Lock, Sleep, Hibernate, Off, Restart, SignOut }
/// Пункты меню питания с учётом возможностей компьютера и настроек.
pub fn power_items() -> Vec<Power> {
    let k = Key::open(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\FlyoutMenuSettings");
    let on = |n: &str, d: bool| k.as_ref().and_then(|k| k.u32(n)).map_or(d, |v| v != 0);
    let mut c = SYSTEM_POWER_CAPABILITIES::default();
    unsafe { let _ = GetPwrCapabilities(&mut c); }
    let mut v = vec![];
    if on("ShowLockOption", true) { v.push(Power::Lock); }
    if on("ShowSleepOption", true) && (c.SystemS3 || c.SystemS1 || c.AoAc) { v.push(Power::Sleep); }
    if on("ShowHibernateOption", false) && c.SystemS4 && c.HiberFilePresent { v.push(Power::Hibernate); }
    v.extend([Power::Off, Power::Restart]);
    v
}
pub fn power(p: Power) {
    if dry(format!("power {p:?}")) { return; }
    std::thread::spawn(move || unsafe {
        if p == Power::Lock { let _ = LockWorkStation(); return; }
        privilege();
        match p {
            Power::Sleep => { SetSuspendState(false, false, false); }
            Power::Hibernate => { SetSuspendState(true, false, false); }
            Power::SignOut => { let _ = ExitWindowsEx(EWX_LOGOFF, REASON); }
            _ => {
                // Как и Windows: выключение с быстрым запуском, если он включён в системе.
                let fast = Key::open(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Power").and_then(|k| k.u32("HiberbootEnabled")) == Some(1);
                let f = if p == Power::Restart { SHUTDOWN_RESTART | SHUTDOWN_RESTARTAPPS } else if fast { SHUTDOWN_POWEROFF | SHUTDOWN_HYBRID } else { SHUTDOWN_POWEROFF };
                InitiateShutdownW(None, None, 0, f, REASON);
            }
        }
    });
}
const REASON: SHUTDOWN_REASON = SHUTDOWN_REASON(SHTDN_REASON_MAJOR_OTHER.0 | SHTDN_REASON_FLAG_PLANNED.0);
unsafe fn privilege() {
    let mut t = HANDLE::default();
    if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut t).is_err() { return; }
    let mut p = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
    p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    if LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut p.Privileges[0].Luid).is_ok() { let _ = AdjustTokenPrivileges(t, false, Some(&p), 0, None, None); }
    let _ = CloseHandle(t);
}

/// Имя и картинка пользователя.
pub fn user() -> (String, Option<String>) {
    let name = std::env::var("USERNAME").unwrap_or_default();
    let pic = (|| unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).ok()?;
        let mut b = [0u64; 32];
        let mut n = 0;
        GetTokenInformation(t, TokenUser, Some(b.as_mut_ptr() as _), 256, &mut n).ok()?;
        let _ = CloseHandle(t);
        let mut s = windows::core::PWSTR::null();
        Authorization::ConvertSidToStringSidW((*(b.as_ptr() as *const TOKEN_USER)).User.Sid, &mut s).ok()?;
        let sid = s.to_string().ok()?;
        let _ = LocalFree(Some(HLOCAL(s.0 as _)));
        let k = Key::open(HKEY_LOCAL_MACHINE, &format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\AccountPicture\Users\{sid}"))?;
        ["Image240", "Image192", "Image448", "Image96", "Image64"].iter().find_map(|n| k.str(n).filter(|p| Path::new(p).is_file()))
    })();
    (name, pic.or_else(|| Some(r"C:\ProgramData\Microsoft\User Account Pictures\user-192.png".into()).filter(|p: &String| Path::new(p).is_file())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits_commands_like_the_run_box() {
        let ex = |p: &str| [r"C:\Program Files\A B\x.exe", r"C:\Program Files"].contains(&p);
        let s = |c: &str| { let r = split_with(c, &ex); (r.0, r.1) };
        let t = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(s("notepad  C:\\a b.txt"), t("notepad", "C:\\a b.txt"));
        assert_eq!(s(r#""C:\Program Files\A B\x.exe" /k "z z""#), t(r"C:\Program Files\A B\x.exe", r#"/k "z z""#));
        assert_eq!(s(r"C:\Program Files\A B\x.exe /k"), t(r"C:\Program Files\A B\x.exe", "/k"));
        assert_eq!(s(r"C:\Program Files"), t(r"C:\Program Files", ""));
        assert_eq!(s("https://a.b/c d"), t("https://a.b/c d", ""));
        assert_eq!(s("cmd"), t("cmd", ""));
    }
    #[test]
    fn knows_programs_in_path() {
        assert_eq!(in_path("cmd /k dir").as_deref(), Some("cmd /k dir"));
        assert!(in_path("services.msc").is_some() && in_path(r"C:\Windows").is_some() && in_path("%windir%").is_some());
        assert!(in_path("нетакойкоманды").is_none() && in_path("c").is_none());
    }
}
