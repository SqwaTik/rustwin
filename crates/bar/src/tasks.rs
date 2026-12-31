//! Окна, которым положена кнопка на панели, и закреплённые программы. Следит за окнами отдельный поток.
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use windows::core::{w as wl, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::icons::{of_hicon, Px};
use wingfx::reg::Key;
use wingfx::{from_w, w};

/// Проводник Windows и Проводник на Rust делят одну кнопку.
pub const EXPLORER: &str = "Microsoft.Windows.Explorer";

#[derive(Clone)]
pub struct Win { pub h: isize, pub aumid: Option<String>, pub exe: String, pub title: String, pub icon: Option<Arc<Px>>, /// Есть ли такая программа в списке установленных: тогда значок берётся оттуда.
    pub known: bool }
impl Win {
    /// Окна с одним ключом собираются под одной кнопкой.
    pub fn key(&self) -> String { self.aumid.clone().unwrap_or_else(|| self.exe.to_lowercase()) }
}
#[derive(Default)]
pub struct Shared { pub wins: Vec<Win>, pub active: isize, pub flash: HashSet<isize>, pub prog: HashMap<isize, (u32, f32)>, pub badge: HashMap<isize, Arc<Px>>, pub full: bool, pub lang: u32 }
pub type Tasks = Arc<Mutex<Shared>>;

// ---- закреплённые ----
#[derive(Clone, PartialEq, Debug)]
pub struct Pin { /// Имя для запуска и значка: путь к ярлыку или `shell:AppsFolder\…`.
    pub name: String, pub title: String, pub aumid: Option<String>, pub exe: String }
impl Pin {
    pub fn owns(&self, aumid: Option<&str>, exe: &str) -> bool {
        match (&self.aumid, aumid) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            // Приложения из браузера живут в том же exe, но своей кнопкой.
            (None, Some(b)) if b.contains("_crx_") => false,
            _ => !self.exe.is_empty() && self.exe.eq_ignore_ascii_case(exe),
        }
    }
}
/// Делит запись `Favorites` на отдельные PIDL: [0][длина u32][PIDL]… и 0xFF в конце.
pub fn split_pins(b: &[u8]) -> Vec<&[u8]> {
    let (mut v, mut i) = (vec![], 0);
    while b.get(i) == Some(&0) {
        let Some(n) = b.get(i + 1..i + 5).map(|x| u32::from_le_bytes(x.try_into().unwrap()) as usize) else { break };
        let Some(p) = b.get(i + 5..i + 5 + n) else { break };
        // Цепочка должна кончаться нулевым звеном, иначе оболочка прочтёт лишнее.
        if whole(p) { v.push(p); }
        i += 5 + n;
    }
    v
}
fn whole(p: &[u8]) -> bool {
    let mut i = 0;
    loop { match p.get(i..i + 2).map(|x| u16::from_le_bytes([x[0], x[1]]) as usize) { Some(0) => return i > 0, Some(n) if n >= 2 => i += n, _ => return false } }
}
fn win_pins() -> Vec<String> {
    let blob = Key::open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband").and_then(|k| k.bytes("Favorites")).map(|b| b.1).unwrap_or_default();
    let mut v: Vec<String> = split_pins(&blob).into_iter().filter_map(|p| unsafe {
        // PIDL должен лежать по чётному адресу.
        let mut q = vec![0u16; p.len() / 2 + 2];
        std::ptr::copy_nonoverlapping(p.as_ptr(), q.as_mut_ptr() as *mut u8, p.len());
        let s = SHGetNameFromIDList(q.as_ptr() as _, SIGDN_DESKTOPABSOLUTEPARSING).ok()?;
        Some(take(s))
    }).collect();
    if v.is_empty() {
        if let Some(d) = std::env::var_os("APPDATA") {
            let d = Path::new(&d).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
            v = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "lnk")).map(|p| p.to_string_lossy().into_owned()).collect();
            v.sort();
        }
    }
    v
}
unsafe fn take(p: PWSTR) -> String { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }
/// Приложения из общего списка приходят как `::{…}\AUMID` — приводим к виду, который понимает оболочка.
pub fn shell_name(s: &str) -> String { match s.strip_prefix("::{4234D49B-0245-4DF3-B780-3893943456E1}\\").or_else(|| s.strip_prefix("shell:AppsFolder\\")) { Some(a) => format!("shell:AppsFolder\\{a}"), None => s.into() } }
/// Сведения о программе по имени в оболочке.
pub fn pin(name: &str) -> Option<Pin> {
    let name = shell_name(name);
    unsafe {
        let i: IShellItem2 = SHCreateItemFromParsingName(PCWSTR(w(&name).as_ptr()), None).ok()?;
        let title = i.GetDisplayName(SIGDN_NORMALDISPLAY).map(|s| take(s)).unwrap_or_default();
        let prop = |k| i.GetString(k).ok().map(|s| take(s)).filter(|s| !s.is_empty());
        let aumid = name.strip_prefix("shell:AppsFolder\\").filter(|a| !a.contains('\\')).map(String::from).or_else(|| prop(&PKEY_AppUserModel_ID));
        let exe = prop(&PKEY_Link_TargetParsingPath).unwrap_or_else(|| if name.to_lowercase().ends_with(".exe") { name.clone() } else { String::new() });
        let title = title.strip_suffix(".lnk").unwrap_or(&title).to_string();
        Some(Pin { name, title, aumid, exe })
    }
}
fn own() -> std::path::PathBuf { crate::dir().join("pins.txt") }
/// Свой порядок появляется после первого изменения; до этого — тот же, что у панели Windows.
pub fn load_pins() -> Vec<Pin> {
    let v = match std::fs::read_to_string(own()) { Ok(s) => s.lines().filter(|l| !l.is_empty()).map(String::from).collect(), Err(_) => win_pins() };
    v.iter().filter_map(|n| pin(n)).collect()
}
pub fn save_pins(v: &[&Pin]) { let _ = std::fs::create_dir_all(crate::dir()); let _ = std::fs::write(own(), v.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join("\n")); }

// ---- окна ----
fn class(h: HWND) -> String { let mut b = [0u16; 128]; unsafe { GetClassNameW(h, &mut b) }; from_w(&b) }
fn cloaked(h: HWND) -> bool { let mut c = 0u32; unsafe { let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as _, 4); } c != 0 }
/// Правила Windows: видимое окно без владельца и не вспомогательное, либо с явным WS_EX_APPWINDOW.
fn wanted(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() { return false; }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        if ex & WS_EX_APPWINDOW == WINDOW_EX_STYLE(0) && (ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != WINDOW_EX_STYLE(0) || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid())) { return false; }
        // Программа могла сама убрать кнопку через ITaskbarList::DeleteTab.
        if !GetPropW(h, wl!("ITaskList_Deleted")).is_invalid() { return false; }
        !cloaked(h) && !matches!(class(h).as_str(), "Windows.UI.Core.CoreWindow" | "Progman" | "WorkerW")
    }
}
pub fn exe_of(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let (mut b, mut n) = ([0u16; 1024], 1024);
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if ok { from_w(&b) } else { String::new() }
    }
}
fn aumid_of(h: HWND, pid: u32) -> Option<String> {
    unsafe {
        if let Ok(s) = SHGetPropertyStoreForWindow::<IPropertyStore>(h) {
            if let Ok(v) = s.GetValue(&PKEY_AppUserModel_ID) { let s = v.to_string(); if !s.is_empty() { return Some(s); } }
        }
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut b, mut n) = ([0u16; 256], 256);
        let r = GetApplicationUserModelId(p, &mut n, Some(PWSTR(b.as_mut_ptr())));
        let _ = CloseHandle(p);
        (r == ERROR_SUCCESS).then(|| from_w(&b))
    }
}
fn title(h: HWND) -> String { let mut b = [0u16; 512]; unsafe { GetWindowTextW(h, &mut b) }; from_w(&b) }
fn icon(h: HWND) -> Option<Arc<Px>> {
    unsafe {
        let ask = |k: u32| { let mut r = 0usize; SendMessageTimeoutW(h, WM_GETICON, WPARAM(k as usize), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, 100, Some(&mut r)); r };
        let mut i = ask(ICON_BIG);
        if i == 0 { i = GetClassLongPtrW(h, GCLP_HICON); }
        if i == 0 { i = ask(ICON_SMALL2); }
        if i == 0 { i = GetClassLongPtrW(h, GCLP_HICONSM); }
        if i == 0 { None } else { of_hicon(HICON(i as _)).map(Arc::new) }
    }
}
fn describe(h: HWND, seen: &mut HashMap<String, bool>) -> Win {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
    let exe = exe_of(pid);
    let base = exe.rsplit('\\').next().unwrap_or("").to_lowercase();
    let aumid = if (base == "explorer.exe" && matches!(class(h).as_str(), "CabinetWClass" | "ExploreWClass")) || base == "rustexplorer.exe" { Some(EXPLORER.into()) } else { aumid_of(h, pid) };
    let known = aumid.as_ref().is_some_and(|a| *seen.entry(a.clone()).or_insert_with(|| unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w(&format!("shell:AppsFolder\\{a}")).as_ptr()), None).is_ok() }));
    Win { h: h.0 as isize, aumid, exe, title: title(h), icon: icon(h), known }
}
/// Окно закрывает весь экран: панель должна уступить место игре или видео.
fn covers(f: HWND) -> bool {
    unsafe {
        if f.is_invalid() || !IsWindowVisible(f).as_bool() || matches!(class(f).as_str(), "Progman" | "WorkerW") || cloaked(f) { return false; }
        let mut pid = 0;
        GetWindowThreadProcessId(f, Some(&mut pid));
        if pid == GetCurrentProcessId() { return false; }
        // Системные слои (меню «Пуск», переключатель окон) полноэкранными не считаются.
        if GetWindowLongPtrW(f, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0 != 0 || class(f) == "XamlExplorerHostIslandWindow" || class(f) == "Windows.UI.Core.CoreWindow" { return false; }
        let mut r = RECT::default();
        let _ = GetWindowRect(f, &mut r);
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut m);
        let m = m.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

struct Watch { to: isize, tasks: Tasks, cache: HashMap<isize, Win>, dirty: HashSet<isize>, seen: HashMap<String, bool>, hook: u32, last: Option<Seen> }
/// Всё, от чего зависит вид самой панели; заголовки видны только во всплывающих окнах.
#[derive(PartialEq)]
struct Seen { wins: Vec<(isize, usize)>, active: isize, full: bool, lang: u32, flash: HashSet<isize>, extra: usize }
thread_local!(static ME: std::cell::RefCell<Option<Watch>> = const { std::cell::RefCell::new(None) });
impl Watch {
    fn scan(&mut self) {
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL { if wanted(h) { (*(l.0 as *mut Vec<HWND>)).push(h); } BOOL(1) }
        let mut v: Vec<HWND> = vec![];
        unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize)); }
        let live: HashSet<isize> = v.iter().map(|h| h.0 as isize).collect();
        self.cache.retain(|h, _| live.contains(h));
        let (mut renamed, mut moved) = (false, false);
        for &h in &v {
            let k = h.0 as isize;
            if self.dirty.contains(&k) || !self.cache.contains_key(&k) {
                let mut d = describe(h, &mut self.seen);
                // Тот же значок остаётся тем же объектом: по нему видно, что рисовать заново нечего.
                if let Some(o) = self.cache.get(&k) { if o.icon == d.icon { d.icon = o.icon.clone(); } renamed |= o.title != d.title; moved |= o.aumid != d.aumid; }
                self.cache.insert(k, d);
            }
        }
        self.dirty.clear();
        let (active, full, lang) = unsafe {
            let f = GetForegroundWindow();
            (GetAncestor(f, GA_ROOTOWNER).0 as isize, covers(f), GetKeyboardLayout(GetWindowThreadProcessId(f, None)).0 as usize as u32)
        };
        let mut s = self.tasks.lock().unwrap();
        // Кнопки стоят в порядке появления окон, а не по их положению на экране.
        s.wins.retain(|w| live.contains(&w.h));
        // Перечисление идёт сверху вниз, поэтому давно открытые — в конце.
        for h in v.iter().rev() { let Some(d) = self.cache.get(&(h.0 as isize)) else { continue }; match s.wins.iter_mut().find(|w| w.h == d.h) { Some(w) => *w = d.clone(), None => s.wins.push(d.clone()) } }
        s.active = if live.contains(&active) { active } else { 0 };
        s.full = full; if lang != 0 { s.lang = lang; }
        let a = s.active;
        s.flash.retain(|h| live.contains(h) && *h != a);
        s.prog.retain(|h, _| live.contains(h));
        s.badge.retain(|h, _| live.contains(h));
        let now = Seen { wins: s.wins.iter().map(|w| (w.h, w.icon.as_ref().map_or(0, |i| Arc::as_ptr(i) as usize))).collect(), active: a, full, lang: s.lang, flash: s.flash.clone(), extra: s.prog.len() + s.badge.len() };
        drop(s);
        let same = !moved && self.last.as_ref() == Some(&now);
        self.last = Some(now);
        if !same || renamed { unsafe { let _ = PostMessageW(Some(HWND(self.to as _)), WM_APP + crate::TASKS, WPARAM(same as usize), LPARAM(0)); } }
    }
}
fn soon(h: HWND) { unsafe { SetTimer(Some(h), 1, 12, None); } }
extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    ME.with(|x| {
        let Ok(mut b) = x.try_borrow_mut() else { return };
        let Some(s) = b.as_mut() else { return };
        if m == s.hook {
            match wp.0 as u32 {
                0x8006 => { s.tasks.lock().unwrap().flash.insert(lp.0); soon(h); }
                HSHELL_REDRAW => { s.tasks.lock().unwrap().flash.remove(&lp.0); s.dirty.insert(lp.0); soon(h); }
                HSHELL_CREATED => { s.dirty.insert(lp.0); soon(h); }
                HSHELL_GETMIN => {}
                HSHELL_LANG => { s.tasks.lock().unwrap().lang = 0; soon(h); }
                _ => soon(h),
            }
        } else if m == WM_TIMER { unsafe { let _ = KillTimer(Some(h), 1); } s.scan(); } else if m == WM_USER + 1 { soon(h); }
    });
    unsafe { DefWindowProcW(h, m, wp, lp) }
}
const HSHELL_CREATED: u32 = 1;
const HSHELL_GETMIN: u32 = 5;
const HSHELL_REDRAW: u32 = 6;
const HSHELL_LANG: u32 = 8;
thread_local!(static HW: std::cell::Cell<isize> = const { std::cell::Cell::new(0) });
unsafe extern "system" fn winevent(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj == OBJID_WINDOW.0 && !h.is_invalid() { soon(HWND(HW.get() as _)); }
}
/// Поток, который следит за окнами; о переменах окно `to` узнаёт сообщением.
pub fn watch(to: HWND, tasks: Tasks) {
    let to = to.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let c = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: wl!("RustWinBarWatch"), ..Default::default() };
        RegisterClassW(&c);
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, c.lpszClassName, None, WS_POPUP, 0, 0, 0, 0, None, None, None, None) else { return };
        HW.set(h.0 as isize);
        WATCH.store(h.0 as isize, Relaxed);
        ME.with(|x| *x.borrow_mut() = Some(Watch { to, tasks, cache: HashMap::new(), dirty: HashSet::new(), seen: HashMap::new(), last: None, hook: RegisterWindowMessageW(wl!("SHELLHOOK")) }));
        let _ = RegisterShellHookWindow(h);
        let own = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let hooks = [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND)].map(|(a, b)| SetWinEventHook(a, b, None, Some(winevent), 0, 0, own));
        soon(h);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() { DispatchMessageW(&m); }
        for k in hooks { let _ = UnhookWinEvent(k); }
    });
}
/// Просит пересчитать окна: полноэкранный режим, например, меняется без событий.
pub fn poke() { let h = WATCH.load(Relaxed); if h != 0 { unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_USER + 1, WPARAM(0), LPARAM(0)); } } }
static WATCH: AtomicIsize = AtomicIsize::new(0);

/// Недавние документы программы для меню кнопки.
pub fn recents(aumid: &str) -> Vec<(String, String)> {
    unsafe {
        let go = || -> windows::core::Result<Vec<(String, String)>> {
            let l: IApplicationDocumentLists = CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER)?;
            l.SetAppID(PCWSTR(w(aumid).as_ptr()))?;
            let a: Common::IObjectArray = l.GetList(ADLT_RECENT, 10)?;
            let mut v = vec![];
            for i in 0..a.GetCount()? {
                if let Ok(s) = a.GetAt::<IShellItem>(i) {
                    if let (Ok(n), Ok(p)) = (s.GetDisplayName(SIGDN_NORMALDISPLAY), s.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)) { v.push((take(n), take(p))); }
                }
            }
            Ok(v)
        };
        go().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn favorites_blob() {
        let pidl = [4u8, 0, 7, 7, 0, 0];
        let mut b = vec![];
        for _ in 0..2 { b.push(0); b.extend(6u32.to_le_bytes()); b.extend(pidl); }
        b.push(0xFF);
        assert_eq!(split_pins(&b), [&pidl[..], &pidl[..]]);
        assert!(split_pins(&[]).is_empty() && split_pins(&[0xFF]).is_empty() && split_pins(&[0, 200, 0, 0, 0, 1]).is_empty());
        // оборванная цепочка в оболочку не уходит
        assert!(split_pins(&[0, 4, 0, 0, 0, 9, 0, 7, 7]).is_empty());
    }
    #[test] fn pin_matching() {
        let p = |a: Option<&str>, e: &str| Pin { name: String::new(), title: String::new(), aumid: a.map(String::from), exe: e.into() };
        assert!(p(Some("Brave"), r"C:\b.exe").owns(Some("brave"), r"C:\b.exe"));
        assert!(!p(Some("Brave"), r"C:\b.exe").owns(Some("Brave._crx_abc"), r"C:\b.exe"));
        assert!(!p(None, r"C:\b.exe").owns(Some("Brave._crx_abc"), r"C:\b.exe"));
        assert!(p(None, r"C:\B.exe").owns(None, r"c:\b.EXE") && p(Some("X"), r"C:\b.exe").owns(None, r"C:\b.exe"));
        assert!(!p(None, "").owns(None, ""));
    }
    #[test] fn names() { assert_eq!(shell_name("::{4234D49B-0245-4DF3-B780-3893943456E1}\\A!B"), "shell:AppsFolder\\A!B"); assert_eq!(shell_name(r"C:\a.lnk"), r"C:\a.lnk"); }
}
