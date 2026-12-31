//! «Недавно добавленное»: всё, что умеет запускаться само, с датой появления, подписью и признаками подозрительности.
use crate::model::{in_windows, is_host, is_windows};
use crate::sign::{self, Sig, Trust};
use crate::startup::{exe_of, expand};
use crate::sys::FileEntry;
use std::collections::{HashMap, HashSet};
use std::sync::{atomic::{AtomicUsize, Ordering::Relaxed}, Arc, Mutex};
use windows::core::{Interface, BSTR, PCWSTR};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::SHLoadIndirectString;
use wingfx::reg::Key;
use wingfx::{from_w, w};

pub const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Kind { Driver, Service, Startup, Task, Program, Process }
impl Kind {
    pub fn text(self) -> &'static str { match self { Kind::Driver => "Драйвер", Kind::Service => "Служба", Kind::Startup => "Автозагрузка", Kind::Task => "Задание планировщика", Kind::Program => "Установленная программа", Kind::Process => "Запущенная программа" } }
    /// Запускается без участия человека.
    fn auto(self) -> bool { matches!(self, Kind::Driver | Kind::Service | Kind::Startup | Kind::Task) }
}
#[derive(Clone)]
pub enum Origin {
    Service { name: String, start: u32, pnp: bool },
    Startup(crate::startup::Entry),
    Task(String),
    /// Команда удаления; из общего ли раздела реестра (раздел пользователя может изменить любая его программа).
    Uninstall(String, bool),
    Process,
}
#[derive(Clone)]
pub struct Item {
    pub name: String, pub kind: Kind, pub path: String, pub cmd: String, pub file: Arc<FileEntry>, pub sig: Sig, pub added: i64, pub on: bool,
    /// Чем подозрителен; пусто — ничем.
    pub why: Vec<&'static str>, pub notes: Vec<&'static str>,
    /// Часть Windows: по умолчанию не показываем.
    pub windows: bool, pub missing: bool, pub origin: Origin,
}
impl Item {
    /// Постоянный номер строки: переживает повторный поиск и перезапуск с правами.
    pub fn id(&self) -> u32 {
        let o = match &self.origin { Origin::Service { name, .. } => name.as_str(), Origin::Task(t) => t.as_str(), _ => "" };
        [self.kind.text(), &self.name, &self.path, &self.cmd, o].iter().flat_map(|s| s.bytes().chain([0])).fold(0x811C9DC5u32, |h, b| (h ^ b as u32).wrapping_mul(0x01000193))
    }
    pub fn signer(&self) -> String { signer(&self.sig) }
    pub fn note(&self) -> String { self.why.iter().chain(&self.notes).copied().collect::<Vec<_>>().join("; ") }
    pub fn state(&self) -> &'static str {
        match &self.origin {
            _ if self.missing && self.kind != Kind::Program => "Файла нет",
            Origin::Process => "Выполняется", Origin::Uninstall(..) => "Установлена",
            Origin::Service { start: 3, .. } => "По запросу", _ => if self.on { "Включено" } else { "Отключено" },
        }
    }
}
pub fn signer(s: &Sig) -> String {
    match s.trust {
        Trust::Unsigned => "Нет подписи".into(), Trust::Broken => "Подпись повреждена".into(), Trust::Unknown => String::new(),
        Trust::Untrusted if s.signer.is_empty() => "Не подтверждена".into(), Trust::Untrusted => format!("{} (не подтверждена)", s.signer), _ => s.signer.clone(),
    }
}
pub fn now() -> i64 { let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() }; (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64 }
/// Местные число и время из FILETIME.
fn local(t: i64) -> Option<windows::Win32::Foundation::SYSTEMTIME> {
    use windows::Win32::{Foundation::{FILETIME, SYSTEMTIME}, System::Time::*};
    let f = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let (mut u, mut l) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe { FileTimeToSystemTime(&f, &mut u).ok()?; SystemTimeToTzSpecificLocalTime(None, &u, &mut l).ok()?; }
    (t > 0).then_some(l)
}
pub fn date(t: i64) -> String { local(t).map_or(String::new(), |l| format!("{:02}.{:02}.{} {:02}:{:02}", l.wDay, l.wMonth, l.wYear, l.wHour, l.wMinute)) }
const DAY: i64 = 864_000_000_000;
/// Раздел списка: 0 — подозрительное, 1 — сегодня, 2 — неделя, 3 — месяц, 4 — раньше.
pub fn section(i: &Item, now: i64) -> u8 {
    if !i.why.is_empty() { return 0; }
    let same = |a: i64, b: i64| matches!((local(a), local(b)), (Some(x), Some(y)) if (x.wDay, x.wMonth, x.wYear) == (y.wDay, y.wMonth, y.wYear));
    if same(i.added, now) { 1 } else if i.added <= 0 || now - i.added > 30 * DAY { 4 } else if now - i.added > 7 * DAY { 3 } else { 2 }
}
pub const SECTIONS: [&str; 5] = ["Подозрительное", "Сегодня", "За последние 7 дней", "За последние 30 дней", "Раньше"];

fn low_env(n: &str) -> String { let v = std::env::var(n).unwrap_or_default().to_lowercase(); if v.is_empty() { "?".into() } else { format!("{}\\", v.trim_end_matches('\\')) } }
/// Признаки подозрительности. Это повод посмотреть внимательнее, а не приговор.
pub fn judge(kind: Kind, path: &str, cmd: &str, t: Trust, missing: bool) -> (Vec<&'static str>, Vec<&'static str>) {
    let (mut why, mut notes) = (vec![], vec![]);
    let (p, c) = (path.to_lowercase(), cmd.to_lowercase());
    let file = p.rsplit('\\').next().unwrap_or("");
    let unsigned = matches!(t, Trust::Unsigned | Trust::Broken | Trust::Untrusted);
    if t == Trust::Broken { why.push("файл изменён после подписания"); }
    if kind == Kind::Driver && matches!(t, Trust::Unsigned | Trust::Untrusted) { why.push("драйвер без действительной подписи"); }
    if is_windows(file) && file.contains('.') && t != Trust::Windows && t != Trust::Unknown { why.push("называется как системный файл, но подписан не Windows"); }
    let temp = p.starts_with(&low_env("TEMP")) || p.contains(r"\appdata\local\temp\") || (in_windows(&p) && p.contains(r"\windows\temp\"));
    let user = p.starts_with(&low_env("USERPROFILE")) || p.starts_with(&low_env("ProgramData")) || p.contains(r"\users\");
    if temp && kind.auto() && (missing || t != Trust::Windows) { why.push(if kind == Kind::Driver { "драйвер загружался из временной папки" } else { "запускается сама из временной папки" }); }
    else if unsigned && temp { why.push("без подписи, запускается из временной папки"); }
    else if unsigned && user && kind.auto() && kind != Kind::Driver { why.push("запускается сама, без подписи, из папки пользователя"); }
    let mut ext = file.rsplit('.');
    if matches!(ext.next(), Some("exe" | "scr" | "com" | "bat" | "cmd" | "js" | "vbs")) && matches!(ext.next(), Some("pdf" | "doc" | "docx" | "xls" | "xlsx" | "jpg" | "jpeg" | "png" | "txt" | "mp4" | "mp3" | "zip" | "rar")) { why.push("двойное расширение"); }
    let host = exe_of(cmd).rsplit('\\').next().is_some_and(is_host);
    if host && kind.auto() {
        let hidden = [" -enc", " -ec ", " -e ", "frombase64", "downloadstring", "downloadfile", "invoke-webrequest", "invoke-expression", "iex ", "iex(", "http://", "https://", "javascript:", "vbscript:"].iter().any(|k| c.contains(k));
        if hidden { why.push("скрытая или загружаемая из сети команда"); } else { notes.push("выполняет команду или сценарий"); }
    }
    if missing { if kind != Kind::Program { notes.push("файл не найден"); } }
    else if why.is_empty() && unsigned { notes.push(if t == Trust::Unsigned { "нет подписи" } else { "подпись не подтверждена" }); }
    (why, notes)
}
/// Путь к файлу службы из записи реестра: там бывает пять разных видов.
fn image(name: &str, img: &str, driver: bool) -> String {
    let sys = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into());
    if img.trim().is_empty() { return if driver { format!(r"{sys}\System32\drivers\{name}.sys") } else { String::new() }; }
    let s = img.trim().trim_start_matches(r"\??\");
    let l = s.to_lowercase();
    let s = if l.starts_with(r"\systemroot\") { format!(r"{sys}{}", &s[11..]) } else if l.starts_with(r"system32\") || l.starts_with(r"syswow64\") { format!(r"{sys}\{s}") } else { s.to_string() };
    if driver { expand(&s) } else { exe_of(&s) }
}
/// Файл, ради которого запущен cmd, powershell, rundll32 и подобные.
fn target(cmd: &str) -> Option<String> {
    let exe = exe_of(cmd);
    if !is_host(exe.rsplit('\\').next()?) { return None; }
    let c = expand(cmd.trim());
    let mut rest = c.strip_prefix('"').and_then(|r| r.split_once('"')).map_or_else(|| c.get(exe.len()..).unwrap_or(""), |r| r.1);
    while !rest.is_empty() {
        let (tok, r) = match rest.trim_start().strip_prefix('"') { Some(q) => q.split_once('"').unwrap_or((q, "")), None => { let t = rest.trim_start(); t.split_once(' ').unwrap_or((t, "")) } };
        rest = r;
        let t = tok.split(',').next().unwrap_or("").trim_matches(|c| c == '"' || c == '\'');
        if t.len() > 3 && t.as_bytes()[1] == b':' && std::path::Path::new(t).is_file() && !is_host(t.rsplit('\\').next().unwrap_or("")) { return Some(t.to_string()); }
    }
    None
}
fn text(s: &str) -> String {
    if !s.starts_with('@') { return s.to_string(); }
    if let Some((_, t)) = s.rsplit_once(';') { return t.to_string(); } // @oem12.inf,%name%;Название
    let mut b = [0u16; 512];
    if unsafe { SHLoadIndirectString(PCWSTR(w(s).as_ptr()), &mut b, None) }.is_ok() { from_w(&b) } else { String::new() }
}
struct Raw { name: String, kind: Kind, path: String, cmd: String, added: i64, on: bool, inbox: bool, origin: Origin }

fn services(v: &mut Vec<Raw>) {
    let Some(k) = Key::open(HKEY_LOCAL_MACHINE, SERVICES) else { return };
    for n in k.subkeys() {
        let Some(s) = Key::open(k.0, &n) else { continue };
        let Some(ty) = s.u32("Type") else { continue };
        let driver = ty & 0xB != 0;
        // 0x80 — временные копии пользовательских служб, 4 — адаптеры.
        if ty & 0x80 != 0 || (!driver && ty & 0x70 == 0) { continue; }
        let img = s.str("ImagePath").unwrap_or_default();
        if img.is_empty() && !driver { continue; }
        let start = s.u32("Start").unwrap_or(3);
        let mut path = image(&n, &img, driver);
        if path.to_lowercase().ends_with(r"\svchost.exe") {
            let dll = Key::open(s.0, "Parameters").and_then(|p| p.str("ServiceDll")).or_else(|| s.str("ServiceDll"));
            if let Some(d) = dll { path = expand(&d); }
        }
        let name = s.str("DisplayName").map(|d| text(&d)).filter(|d| !d.is_empty()).unwrap_or_else(|| n.clone());
        v.push(Raw { name, kind: if driver { Kind::Driver } else { Kind::Service }, path, cmd: if driver { String::new() } else { img }, added: s.modified(), on: start != 4, inbox: false, origin: Origin::Service { name: n, start, pnp: s.bytes("Owners").is_some() } });
    }
}
fn tasks(v: &mut Vec<Raw>) -> windows::core::Result<()> {
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let e = VARIANT::default();
        s.Connect(&e, &e, &e, &e)?;
        let mut dirs = vec![s.GetFolder(&BSTR::from("\\"))?];
        while let Some(d) = dirs.pop() {
            if let Ok(f) = d.GetFolders(0) { for i in 1..=f.Count().unwrap_or(0) { if let Ok(x) = f.get_Item(&VARIANT::from(i)) { dirs.push(x); } } }
            let Ok(t) = d.GetTasks(1) else { continue }; // 1 — вместе со скрытыми
            for i in 1..=t.Count().unwrap_or(0) { if let Ok(t) = t.get_Item(&VARIANT::from(i)) { let _ = task(&t, v); } }
        }
    }
    Ok(())
}
unsafe fn task(t: &IRegisteredTask, v: &mut Vec<Raw>) -> windows::core::Result<()> {
    let full = t.Path()?.to_string();
    let def = t.Definition()?;
    let acts = def.Actions()?;
    let mut n = 0;
    acts.Count(&mut n)?;
    for i in 1..=n {
        let Ok(x) = acts.get_Item(i).and_then(|a| a.cast::<IExecAction>()) else { continue };
        let (mut p, mut a, mut d) = (BSTR::new(), BSTR::new(), BSTR::new());
        x.Path(&mut p)?;
        let _ = x.Arguments(&mut a);
        if let Ok(r) = def.RegistrationInfo() { let _ = r.Date(&mut d); }
        let p = p.to_string().trim_matches('"').to_string();
        if p.is_empty() { continue; }
        let mut path = expand(&p);
        if !path.contains('\\') { path = which(&path); }
        v.push(Raw { name: full.rsplit('\\').next().unwrap_or("").to_string(), kind: Kind::Task, cmd: format!("\"{path}\" {a}").trim_end().to_string(), path, added: iso(&d.to_string()), on: t.Enabled().is_ok_and(|e| e.as_bool()), inbox: full.starts_with(r"\Microsoft\"), origin: Origin::Task(full.clone()) });
        break; // удалять всё равно задание целиком
    }
    Ok(())
}
fn which(f: &str) -> String {
    let sys = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into());
    let f = if f.contains('.') { f.to_string() } else { format!("{f}.exe") };
    [format!(r"{sys}\System32\{f}"), format!(r"{sys}\System32\WindowsPowerShell\v1.0\{f}"), format!(r"{sys}\{f}")].into_iter().find(|p| std::path::Path::new(p).is_file()).unwrap_or(f)
}
/// «2026-12-30T10:20:30» → FILETIME; пояс не учитываем, нужен день.
fn iso(s: &str) -> i64 {
    let n: Vec<u16> = s.split(|c: char| !c.is_ascii_digit()).take(6).filter_map(|x| x.parse().ok()).collect();
    if n.len() < 3 { return 0; }
    let g = |i: usize| n.get(i).copied().unwrap_or(0);
    ft(g(0), g(1), g(2), g(3), g(4), g(5))
}
fn ft(y: u16, m: u16, d: u16, h: u16, mi: u16, s: u16) -> i64 {
    use windows::Win32::{Foundation::{FILETIME, SYSTEMTIME}, System::Time::*};
    let l = SYSTEMTIME { wYear: y, wMonth: m, wDay: d, wHour: h, wMinute: mi, wSecond: s, ..Default::default() };
    let (mut u, mut f) = (SYSTEMTIME::default(), FILETIME::default());
    unsafe { if TzSpecificLocalTimeToSystemTime(None, &l, &mut u).is_err() || SystemTimeToFileTime(&u, &mut f).is_err() { return 0; } }
    (f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64
}
fn programs(v: &mut Vec<Raw>) {
    for (r, p) in [(HKEY_LOCAL_MACHINE, UNINSTALL.to_string()), (HKEY_LOCAL_MACHINE, UNINSTALL.replace("Software\\", r"Software\WOW6432Node\")), (HKEY_CURRENT_USER, UNINSTALL.to_string())] {
        let Some(k) = Key::open(r, &p) else { continue };
        for n in k.subkeys() {
            let Some(s) = Key::open(k.0, &n) else { continue };
            if s.u32("SystemComponent") == Some(1) || s.str("ParentKeyName").is_some() { continue; }
            let (Some(name), Some(un)) = (s.str("DisplayName").filter(|x| !x.is_empty()), s.str("UninstallString").filter(|x| !x.is_empty())) else { continue };
            let icon = s.str("DisplayIcon").map(|i| expand(i.trim().trim_matches('"').rsplit_once(',').map_or(i.trim(), |x| x.0).trim_matches('"'))).filter(|i| i.to_lowercase().ends_with(".exe"));
            let path = icon.or_else(|| s.str("InstallLocation").map(|x| x.trim_matches('"').trim_end_matches('\\').to_string()).filter(|x| x.len() > 3)).unwrap_or_default();
            let d = s.str("InstallDate").filter(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit())).map_or(0, |d| ft(d[..4].parse().unwrap(), d[4..6].parse().unwrap(), d[6..].parse().unwrap(), 0, 0, 0));
            v.push(Raw { name, kind: Kind::Program, path, cmd: un.clone(), added: if d > 0 { d } else { s.modified() }, on: true, inbox: false, origin: Origin::Uninstall(un, r == HKEY_LOCAL_MACHINE) });
        }
    }
}
/// `run` — файлы работающих сейчас программ.
pub fn scan(run: Vec<(String, Arc<FileEntry>)>, progress: &(dyn Fn(usize, usize) + Sync)) -> Vec<Item> {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    let com = || unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); };
    let later = std::thread::spawn(move || { com(); let mut v = vec![]; let _ = tasks(&mut v); v });
    let mut raw = vec![];
    services(&mut raw);
    for e in crate::startup::scan() {
        raw.push(Raw { name: e.name.clone(), kind: Kind::Startup, path: e.file.as_ref().map_or(String::new(), |f| f.path.clone()), cmd: e.cmd.clone(), added: 0, on: e.on, inbox: false, origin: Origin::Startup(e) });
    }
    raw.extend(later.join().unwrap_or_default());
    programs(&mut raw);
    for r in &mut raw { if matches!(r.kind, Kind::Service | Kind::Startup | Kind::Task) { if let Some(t) = target(&r.cmd) { r.path = t; } } }
    let known: HashSet<String> = raw.iter().map(|r| r.path.to_lowercase()).collect();
    let mut files: HashMap<String, Arc<FileEntry>> = HashMap::new();
    for (name, f) in run {
        let l = f.path.to_lowercase();
        if std::env::current_exe().is_ok_and(|x| x.to_string_lossy().to_lowercase() == l) { continue; }
        if files.insert(l.clone(), f.clone()).is_none() && !known.contains(&l) { raw.push(Raw { name, kind: Kind::Process, path: f.path.clone(), cmd: String::new(), added: 0, on: true, inbox: false, origin: Origin::Process }); }
    }
    for r in &raw { if !r.path.is_empty() { files.entry(r.path.to_lowercase()).or_insert_with(|| Arc::new(FileEntry::new(r.path.clone()))); } }
    // Проверка подписи — в основном чтение с диска, поэтому в несколько потоков.
    let all: Vec<Arc<FileEntry>> = files.values().cloned().collect();
    let (next, sigs) = (AtomicUsize::new(0), Mutex::new(HashMap::new()));
    std::thread::scope(|s| for _ in 0..6 {
        s.spawn(|| {
            sign::low_priority();
            while let Some(f) = all.get(next.fetch_add(1, Relaxed)) {
                let sig = f.sig.get().filter(|s| s.trust != Trust::Unknown).cloned().unwrap_or_else(|| sign::verify(&f.path));
                let _ = f.sig.set(sig.clone());
                let mut m = sigs.lock().unwrap();
                m.insert(f.path.to_lowercase(), sig);
                if m.len() % 16 == 0 { progress(m.len(), all.len()); }
            }
        });
    });
    let sigs = sigs.into_inner().unwrap();
    let empty = Arc::new(FileEntry::new(String::new()));
    let mut out: Vec<Item> = raw.into_iter().map(|r| {
        let l = r.path.to_lowercase();
        let file = files.get(&l).cloned().unwrap_or(empty.clone());
        let sig = sigs.get(&l).cloned().unwrap_or_default();
        let missing = r.path.is_empty() || !std::path::Path::new(&r.path).exists();
        let (why, notes) = judge(r.kind, &r.path, &r.cmd, sig.trust, missing);
        let host = is_host(l.rsplit('\\').next().unwrap_or(""));
        // Неизменённый файл Windows скрываем; но cmd и ему подобные выполняют чужие команды.
        let windows = why.is_empty() && r.kind != Kind::Program && ((sig.trust == Trust::Windows && (!host || r.inbox || r.kind == Kind::Process)) || (missing && in_windows(&r.path) && r.kind != Kind::Startup));
        // Создание файла точнее: ключ службы Windows переписывает при каждом запуске.
        let added = match r.kind { Kind::Program => r.added, Kind::Task if r.added > 0 && host => r.added, _ if !missing && sig.created > 0 && !host => sig.created, _ => r.added };
        Item { name: r.name, kind: r.kind, path: r.path, cmd: r.cmd, file, sig, added, on: r.on, why, notes, windows, missing, origin: r.origin }
    }).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| for _ in 0..4 {
        s.spawn(|| while let Some(i) = out.get(next.fetch_add(1, Relaxed)) { if i.file.info.get().is_none() && !i.windows && !i.missing { let _ = i.file.info.set(crate::fileinfo::load(&i.path, 32)); } });
    });
    for i in &mut out {
        if i.kind == Kind::Process { if let Some(d) = i.file.info.get().map(|f| &f.desc).filter(|d| !d.is_empty()) { i.name = d.clone(); } }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn paths() {
        let sys = std::env::var("SystemRoot").unwrap();
        assert_eq!(image("abc", "", true), format!(r"{sys}\System32\drivers\abc.sys"));
        assert_eq!(image("a", r"\SystemRoot\System32\drivers\a.sys", true), format!(r"{sys}\System32\drivers\a.sys"));
        assert_eq!(image("a", r"system32\drivers\a.sys", true), format!(r"{sys}\system32\drivers\a.sys"));
        assert_eq!(image("a", r"\??\C:\x y\a.sys", true), r"C:\x y\a.sys");
        assert_eq!(image("a", r#""C:\x y\a.exe" -k"#, false), r"C:\x y\a.exe");
        assert_eq!(target(&format!(r#"rundll32.exe "{sys}\System32\shell32.dll",Control_RunDLL"#)).unwrap(), format!(r"{sys}\System32\shell32.dll"));
        assert_eq!(target(r"C:\a\b.exe C:\Windows\win.ini"), None);
    }
    #[test] fn suspicion() {
        use Trust::*;
        let j = |k, p, c, t| !judge(k, p, c, t, false).0.is_empty();
        assert!(j(Kind::Driver, r"C:\Windows\System32\drivers\x.sys", "", Unsigned));
        assert!(!j(Kind::Driver, r"C:\Windows\System32\drivers\x.sys", "", Signed));
        assert!(j(Kind::Process, r"C:\Users\u\svchost.exe", "", Signed));
        assert!(!j(Kind::Process, r"C:\Windows\System32\svchost.exe", "", Windows));
        assert!(j(Kind::Startup, r"C:\Users\u\AppData\Roaming\x.exe", "", Unsigned));
        assert!(!j(Kind::Startup, r"C:\Users\u\AppData\Roaming\x.exe", "", Signed));
        assert!(judge(Kind::Driver, r"C:\Users\u\AppData\Local\Temp\uwudUTz", "", Unknown, true).0.len() == 1);
        assert!(!j(Kind::Process, r"D:\proj\x.exe", "", Unsigned));
        assert!(j(Kind::Process, r"D:\фото.jpg.exe", "", Signed));
        assert!(j(Kind::Task, r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe -w hidden -enc AAA=", Windows));
    }
    #[test] fn sections() {
        let e = Arc::new(FileEntry::new(String::new()));
        let mut i = Item { name: "".into(), kind: Kind::Process, path: "".into(), cmd: "".into(), file: e, sig: Sig::default(), added: now(), on: true, why: vec![], notes: vec![], windows: false, missing: false, origin: Origin::Process };
        assert_eq!(section(&i, now()), 1);
        i.added = now() - 3 * DAY; assert_eq!(section(&i, now()), 2);
        i.added = now() - 20 * DAY; assert_eq!(section(&i, now()), 3);
        i.added = 0; assert_eq!(section(&i, now()), 4);
        i.why.push("x"); assert_eq!(section(&i, now()), 0);
        assert_eq!(date(iso("2026-12-30T10:20:30")), "30.12.2026 10:20");
    }
    #[test] fn live_recent() {
        let t = std::time::Instant::now();
        let v = scan(vec![], &|_, _| {});
        println!("всего {} за {:?}", v.len(), t.elapsed());
        for k in [Kind::Driver, Kind::Service, Kind::Startup, Kind::Task, Kind::Program] { println!("{}: {} из них Windows {}", k.text(), v.iter().filter(|i| i.kind == k).count(), v.iter().filter(|i| i.kind == k && i.windows).count()); }
        let n = now();
        let mut s: Vec<_> = v.iter().filter(|i| !i.windows).collect();
        s.sort_by_key(|i| (section(i, n), -i.added));
        for i in s { println!("#{} | {} | {} | {} | {} | {} | {}", section(i, n), date(i.added), i.kind.text(), i.name, i.signer(), i.note(), i.path); }
        assert!(v.iter().any(|i| i.kind == Kind::Driver && i.windows));
    }
}
