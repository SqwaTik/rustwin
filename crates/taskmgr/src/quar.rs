//! Удаление с возможностью вернуть. Всё, что убираем, сначала записывается в хранилище, и только потом трогается система.
use crate::model::{in_windows, is_host};
use crate::recent::{Item, Kind, Origin, SERVICES};
use crate::sign::Trust;
use crate::startup::{Entry, Src};
use crate::{act, elevated, startup};
use std::path::{Path, PathBuf};
use windows::core::{BSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Services::*;
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::*;
use wingfx::reg::Key;
use wingfx::{from_w, w};

#[derive(Clone)]
pub enum Step { Svc(String, bool), Startup(Entry), Task(String), Kill(Vec<u32>, String), File(String) }
impl PartialEq for Step { fn eq(&self, _: &Step) -> bool { false } }
impl Step {
    /// Заведомо не получится без прав администратора.
    pub fn admin(&self) -> bool {
        match self {
            Step::Svc(..) => true,
            Step::Startup(e) => matches!(&e.src, Src::Approved(true, ..)),
            Step::File(p) => { let l = p.to_lowercase(); in_windows(&l) || l.contains(r":\program files") }
            _ => false,
        }
    }
}
#[derive(Default, Debug)]
pub struct Report { pub done: usize, pub errs: Vec<String>, pub reboot: bool }

type Val = (String, String, u32, Vec<u8>); // подключ, имя, тип, данные
#[derive(Clone, PartialEq, Debug)]
enum Rec { File(String, u32), Reg(bool, String, String, u32, Vec<u8>), Svc(String, Vec<Val>), Task(String, i32, String), TaskOff(String) }

fn esc(s: &str) -> String { s.replace('\\', r"\\").replace('\t', r"\t").replace('\n', r"\n").replace('\r', r"\r") }
fn unesc(s: &str) -> String {
    let (mut o, mut it) = (String::new(), s.chars());
    while let Some(c) = it.next() { o.push(if c == '\\' { match it.next() { Some('t') => '\t', Some('n') => '\n', Some('r') => '\r', Some(x) => x, None => break } } else { c }); }
    o
}
fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }
fn unhex(s: &str) -> Option<Vec<u8>> { if s.len() % 2 != 0 || !s.is_ascii() { return None; } (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()).collect() }
impl Rec {
    fn save(&self) -> String {
        let f: Vec<String> = match self {
            Rec::File(p, n) => vec!["file".into(), p.clone(), n.to_string()],
            Rec::Reg(m, p, v, t, d) => vec!["reg".into(), (*m as u8).to_string(), p.clone(), v.clone(), t.to_string(), hex(d)],
            Rec::Svc(n, v) => { let mut f = vec!["svc".into(), n.clone()]; for x in v { f.extend([x.0.clone(), x.1.clone(), x.2.to_string(), hex(&x.3)]); } f }
            Rec::Task(p, l, x) => vec!["task".into(), p.clone(), l.to_string(), x.clone()],
            Rec::TaskOff(p) => vec!["taskoff".into(), p.clone()],
        };
        f.iter().map(|s| esc(s)).collect::<Vec<_>>().join("\t")
    }
    fn load(l: &str) -> Option<Rec> {
        let f: Vec<String> = l.split('\t').map(unesc).collect();
        let s: Vec<&str> = f.iter().map(|x| x.as_str()).collect();
        Some(match s[..] {
            ["file", p, n] => Rec::File(p.into(), n.parse().ok()?),
            ["reg", m, p, v, t, d] => Rec::Reg(m == "1", p.into(), v.into(), t.parse().ok()?, unhex(d)?),
            ["svc", n, ref r @ ..] if r.len() % 4 == 0 => Rec::Svc(n.into(), r.chunks(4).map(|c| Some((c[0].into(), c[1].into(), c[2].parse().ok()?, unhex(c[3])?))).collect::<Option<_>>()?),
            ["task", p, l, x] => Rec::Task(p.into(), l.parse().ok()?, x.into()),
            ["taskoff", p] => Rec::TaskOff(p.into()),
            _ => return None,
        })
    }
    fn label(&self) -> &'static str { match self { Rec::File(..) => "файл", Rec::Reg(..) => "автозагрузка", Rec::Svc(..) => "служба или драйвер", Rec::Task(..) | Rec::TaskOff(_) => "задание" } }
}

/// Одно удаление: папка со списком и сами файлы под номерами.
#[derive(Clone)]
pub struct Pack { pub dir: PathBuf, pub time: i64, pub title: String, recs: Vec<Rec> }
impl PartialEq for Pack { fn eq(&self, o: &Pack) -> bool { self.dir == o.dir } }
const LIST: &str = "list.txt";
impl Pack {
    fn save(&self) -> Result<(), String> {
        let mut s = format!("rustwin1\t{}\t{}\n", self.time, esc(&self.title));
        for r in &self.recs { s += &r.save(); s.push('\n'); }
        let tmp = self.dir.join("list.new");
        std::fs::write(&tmp, s).and_then(|_| std::fs::rename(&tmp, self.dir.join(LIST))).map_err(io)
    }
    fn load(dir: PathBuf) -> Option<Pack> {
        let s = std::fs::read_to_string(dir.join(LIST)).ok()?;
        let mut l = s.lines();
        let h: Vec<&str> = l.next()?.split('\t').collect();
        let ["rustwin1", t, n] = h[..] else { return None };
        Some(Pack { dir, time: t.parse().ok()?, title: unesc(n), recs: l.map(Rec::load).collect::<Option<_>>()? })
    }
    pub fn text(&self) -> String {
        let mut v: Vec<&str> = vec![];
        for r in &self.recs { if !v.contains(&r.label()) { v.push(r.label()); } }
        format!("{} — {} ({})", self.title, crate::recent::date(self.time), v.join(", "))
    }
    fn bin(&self, n: u32) -> PathBuf { self.dir.join(format!("{n}.bin")) }
    fn admin(&self) -> bool { self.dir.starts_with(admin_base()) }
    fn drop_dir(&self) { let _ = std::fs::remove_file(self.dir.join(LIST)); let _ = std::fs::remove_dir(&self.dir); }
}
fn admin_base() -> PathBuf { PathBuf::from(std::env::var("ProgramFiles").unwrap_or(r"C:\Program Files".into())).join(r"RustWin\Removed") }
fn user_base() -> PathBuf { PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join(r"RustWin\Removed") }
pub fn base() -> PathBuf { if elevated() { admin_base() } else { user_base() } }
pub fn list() -> Vec<Pack> { let mut v: Vec<Pack> = [admin_base(), user_base()].iter().flat_map(|b| list_in(b)).collect(); v.sort_by_key(|p| -p.time); v }
fn list_in(b: &Path) -> Vec<Pack> { std::fs::read_dir(b).into_iter().flatten().flatten().filter_map(|d| Pack::load(d.path())).collect() }

fn e(x: windows::core::Error) -> String { let m = x.message().trim().trim_end_matches('.').to_string(); if m.is_empty() { format!("Ошибка {:#x}.", x.code().0) } else { m + "." } }
fn we(x: WIN32_ERROR) -> String { e(windows::core::Error::from(x.to_hresult())) }
fn io(x: std::io::Error) -> String { x.raw_os_error().map_or(x.to_string(), |c| we(WIN32_ERROR(c as u32))) }
fn hive(m: bool) -> HKEY { if m { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER } }
fn multi(k: &Key, n: &str) -> Vec<String> { k.bytes(n).map_or(vec![], |(_, b)| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).split('\0').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect()) }

/// Почему службу или драйвер нельзя убрать отсюда. Ошибиться здесь — значит оставить человека без загрузки, сети или клавиатуры.
pub fn guard(name: &str) -> Result<(), String> {
    let k = Key::open(HKEY_LOCAL_MACHINE, &format!(r"{SERVICES}\{name}")).ok_or("Такой службы уже нет.")?;
    let driver = k.u32("Type").unwrap_or(0) & 0xB != 0;
    if driver && k.u32("Start") == Some(0) { return Err("Этот драйвер нужен для загрузки Windows: без него компьютер может не включиться.".into()); }
    let dev = || Err("Это драйвер устройства или фильтр к нему. Убирайте его через диспетчер устройств или программой, которая его установила, иначе устройство перестанет работать.".to_string());
    if driver && k.bytes("Owners").is_some() { return dev(); }
    let uses = |k: &Key| k.str("Service").is_some_and(|s| s.eq_ignore_ascii_case(name)) || ["UpperFilters", "LowerFilters"].iter().any(|f| multi(k, f).iter().any(|s| s.eq_ignore_ascii_case(name)));
    let below = |k: &Key| -> Vec<Key> { k.subkeys().iter().filter_map(|n| Key::open(k.0, n)).collect() };
    if let Some(c) = Key::open(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Class") { if below(&c).iter().any(uses) { return dev(); } }
    if let Some(c) = Key::open(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Enum") { for b in below(&c) { for d in below(&b) { if below(&d).iter().any(uses) { return dev(); } } } }
    if let Some(c) = Key::open(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Network") { for b in below(&c) { for i in below(&b) { if Key::open(i.0, "Ndi").is_some_and(|n| uses(&n)) { return Err("Это сетевой компонент: без него может пропасть интернет. Уберите его в свойствах сетевого подключения или удалите программу, которая его установила.".into()); } } } }
    Ok(())
}
fn same(a: &str, b: &str) -> bool { a.to_lowercase() == b.to_lowercase() }
fn ours(p: &str) -> bool { std::env::current_exe().is_ok_and(|x| same(&x.to_string_lossy(), p)) }
/// Можно ли вообще трогать сам файл.
fn movable(i: &Item) -> bool { !i.missing && i.sig.trust != Trust::Windows && !is_host(i.path.rsplit('\\').next().unwrap_or("")) && !ours(&i.path) && Path::new(&i.path).is_file() }
fn step(i: &Item) -> Result<(Step, String), String> {
    if i.windows { return Err("Это часть Windows, подпись Microsoft настоящая. Такое отсюда не удаляется.".into()); }
    let host = is_host(i.path.rsplit('\\').next().unwrap_or(""));
    Ok(match &i.origin {
        Origin::Service { name, .. } => {
            if i.sig.trust == Trust::Windows && !host { return Err("Файл подписан Windows: это системный компонент. Такое отсюда не удаляется.".into()); }
            guard(name)?;
            let d = i.kind == Kind::Driver;
            (Step::Svc(name.clone(), d), format!("{} «{name}»", if d { "Драйвер" } else { "Служба" }))
        }
        Origin::Startup(x) => (Step::Startup(x.clone()), format!("{} «{}»", if matches!(x.src, Src::Package(_)) { "Выключить автозагрузку" } else { "Автозагрузка" }, x.name)),
        Origin::Task(p) => (Step::Task(p.clone()), format!("Задание «{}»", p.trim_start_matches('\\'))),
        _ => return Err(String::new()),
    })
}
/// Всё, что связано с выбранной строкой: (действие, подпись, отмечено).
pub fn plan(i: &Item, all: &[Item], procs: &[(u32, String)]) -> Result<Vec<(Step, String, bool)>, String> {
    if ours(&i.path) { return Err("Это сам диспетчер задач.".into()); }
    let mut v = vec![];
    if i.windows || !matches!(i.origin, Origin::Process | Origin::Uninstall(..)) { let s = step(i)?; v.push((s.0, s.1, true)); }
    if !movable(i) { return if v.is_empty() { Err("Этот файл отсюда не удаляется.".into()) } else { Ok(v) }; }
    for o in all.iter().filter(|o| o.id() != i.id() && same(&o.path, &i.path)) { if let Ok(s) = step(o) { v.push((s.0, s.1, true)); } }
    let pids: Vec<u32> = procs.iter().filter(|p| same(&p.1, &i.path)).map(|p| p.0).collect();
    if pids.iter().any(|&p| act::is_critical(p)) { return Err("Программа отмечена как критически важная: если её завершить, Windows сразу выключится с ошибкой.".into()); }
    if !pids.is_empty() { v.push((Step::Kill(pids.clone(), i.path.clone()), format!("Завершить работу программы (процессов: {})", pids.len()), true)); }
    // Подписанный файл обычно часть нормальной программы: по умолчанию убираем только запуск.
    let bad = !matches!(i.sig.trust, Trust::Signed | Trust::Windows | Trust::Unknown) && !in_windows(&i.path);
    v.push((Step::File(i.path.clone()), format!("Файл {}", i.path), bad));
    Ok(v)
}

pub fn remove(base: &Path, title: &str, steps: Vec<Step>) -> Report {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    let mut r = Report::default();
    let time = crate::recent::now();
    let mut p = Pack { dir: base.join(format!("{time:x}")), time, title: title.into(), recs: vec![] };
    if let Err(x) = std::fs::create_dir_all(&p.dir).map_err(io).and_then(|_| p.save()) { r.errs.push(format!("Не удалось создать хранилище, ничего не тронуто. {x}")); return r; }
    for s in steps {
        let (n, o) = match &s {
            Step::Svc(n, d) => (n.clone(), del_service(&mut p, n, *d)),
            Step::Startup(x) => (x.name.clone(), del_startup(&mut p, x).map(|_| false)),
            Step::Task(t) => (t.clone(), del_task(&mut p, t).map(|_| false)),
            Step::Kill(v, f) => ("Завершение программы".into(), v.iter().try_for_each(|&x| kill(x, f)).map(|_| false)),
            Step::File(f) => (f.clone(), del_file(&mut p, f)),
        };
        match o { Ok(b) => { r.done += 1; r.reboot |= b; } Err(x) => r.errs.push(format!("{n}: {x}")) }
    }
    if p.recs.is_empty() { p.drop_dir(); }
    r
}
/// Запись появляется в списке раньше, чем меняется система; при неудаче — убирается.
fn with(p: &mut Pack, rec: Rec, f: impl FnOnce(&Pack) -> Result<bool, String>) -> Result<bool, String> {
    p.recs.push(rec);
    let r = p.save().and_then(|_| f(p));
    if r.is_err() { p.recs.pop(); let _ = p.save(); }
    r
}
fn kill(pid: u32, path: &str) -> Result<(), String> {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return if act::prio(pid) == 0 { Ok(()) } else { Err(we(ERROR_ACCESS_DENIED)) } };
        let h = crate::sys::Owned(h);
        let (mut b, mut n) = ([0u16; 1024], 1024);
        QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).map_err(e)?;
        if !same(&from_w(&b), path) { return Ok(()); } // номер уже достался другой программе
        TerminateProcess(h.0, 1).map_err(e)?;
        WaitForSingleObject(h.0, 3000);
        Ok(())
    }
}
fn del_file(p: &mut Pack, f: &str) -> Result<bool, String> {
    if matches!(crate::sign::verify(f).trust, Trust::Windows) || ours(f) { return Err("Это файл Windows.".into()); }
    let n = p.recs.iter().filter(|r| matches!(r, Rec::File(..))).count() as u32;
    with(p, Rec::File(f.into(), n), |p| unsafe {
        let to = p.bin(n);
        let (a, b) = (w(f), w(&to.to_string_lossy()));
        let (a, b) = (PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr()));
        let at = GetFileAttributesW(a);
        if at != u32::MAX && at & 1 != 0 { let _ = SetFileAttributesW(a, FILE_FLAGS_AND_ATTRIBUTES(at & !1)); }
        let Err(x) = MoveFileExW(a, b, MOVEFILE_WRITE_THROUGH) else { return Ok(false) };
        let other = x.code() == ERROR_NOT_SAME_DEVICE.to_hresult();
        if other {
            CopyFileW(a, b, true).map_err(e)?;
            if DeleteFileW(a).is_ok() { return Ok(false); }
        }
        // Файл занят: пусть его уберёт сама Windows при перезагрузке.
        if MoveFileExW(a, if other { PCWSTR::null() } else { b }, MOVEFILE_DELAY_UNTIL_REBOOT).is_ok() { return Ok(true); }
        if other { let _ = DeleteFileW(b); }
        Err(e(x))
    })
}
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
fn del_startup(p: &mut Pack, x: &Entry) -> Result<(), String> {
    match &x.src {
        Src::Package(k) => {
            let (t, d) = Key::open(HKEY_CURRENT_USER, k).and_then(|k| k.bytes("State")).ok_or("Запись уже исчезла.")?;
            with(p, Rec::Reg(false, k.clone(), "State".into(), t, d), |_| startup::toggle(x, false).map(|_| false))?;
        }
        Src::Approved(m, ap, v) if ap.ends_with("StartupFolder") => {
            let id = if *m { &FOLDERID_CommonStartup } else { &FOLDERID_Startup };
            let dir = unsafe { let q = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(e)?; let s = q.to_string().unwrap_or_default(); CoTaskMemFree(Some(q.0 as _)); s };
            del_file(p, &format!(r"{dir}\{v}"))?;
            let _ = del_value(p, *m, ap, v);
        }
        Src::Approved(m, ap, v) => {
            del_value(p, *m, &if ap.ends_with("Run32") { RUN.replace("Software\\", r"Software\WOW6432Node\") } else { RUN.into() }, v)?;
            let _ = del_value(p, *m, ap, v);
        }
    }
    Ok(())
}
fn del_value(p: &mut Pack, m: bool, path: &str, v: &str) -> Result<bool, String> {
    let (t, d) = Key::open(hive(m), path).and_then(|k| k.bytes(v)).ok_or("Запись уже исчезла.")?;
    with(p, Rec::Reg(m, path.into(), v.into(), t, d), |_| Key::open_sam(hive(m), path, KEY_SET_VALUE).ok_or_else(|| we(ERROR_ACCESS_DENIED))?.delete(v).map(|_| false).map_err(we))
}
fn tree(k: &Key, sub: &str, v: &mut Vec<Val>) {
    for n in k.values() { if let Some((t, d)) = k.bytes(&n) { if n != "DeleteFlag" { v.push((sub.into(), n, t, d)); } } }
    for s in k.subkeys() { if let Some(q) = Key::open(k.0, &s) { tree(&q, &if sub.is_empty() { s } else { format!(r"{sub}\{s}") }, v); } }
}
struct Sc(SC_HANDLE);
impl Drop for Sc { fn drop(&mut self) { unsafe { let _ = CloseServiceHandle(self.0); } } }
fn del_service(p: &mut Pack, n: &str, driver: bool) -> Result<bool, String> {
    guard(n)?;
    let k = Key::open(HKEY_LOCAL_MACHINE, &format!(r"{SERVICES}\{n}")).ok_or("Такой службы уже нет.")?;
    let mut v = vec![];
    tree(&k, "", &mut v);
    drop(k);
    unsafe {
        let m = Sc(OpenSCManagerW(None, None, SC_MANAGER_CONNECT).map_err(e)?);
        let s = Sc(OpenServiceW(m.0, PCWSTR(w(n).as_ptr()), 0x10000 | SERVICE_STOP | SERVICE_QUERY_STATUS).map_err(e)?); // DELETE
        with(p, Rec::Svc(n.into(), v), |_| {
            let mut st = SERVICE_STATUS::default();
            // Работающий драйвер не выгружаем: неаккуратно написанный при этом роняет Windows.
            if !driver && ControlService(s.0, SERVICE_CONTROL_STOP, &mut st).is_ok() {
                for _ in 0..50 { if QueryServiceStatus(s.0, &mut st).is_err() || st.dwCurrentState == SERVICE_STOPPED { break; } std::thread::sleep(std::time::Duration::from_millis(100)); }
            }
            let live = QueryServiceStatus(s.0, &mut st).is_ok() && st.dwCurrentState != SERVICE_STOPPED;
            DeleteService(s.0).map_err(e)?;
            Ok(live)
        })
    }
}
fn scheduler() -> Result<ITaskFolder, String> {
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).map_err(e)?;
        let v = VARIANT::default();
        s.Connect(&v, &v, &v, &v).map_err(e)?;
        s.GetFolder(&BSTR::from("\\")).map_err(e)
    }
}
fn del_task(p: &mut Pack, t: &str) -> Result<(), String> {
    unsafe {
        let f = scheduler()?;
        let q = f.GetTask(&BSTR::from(t)).map_err(e)?;
        let mut l = TASK_LOGON_TYPE::default();
        q.Definition().and_then(|d| d.Principal()).and_then(|x| x.LogonType(&mut l)).map_err(e)?;
        // Задание с сохранённым паролем заново не создать, поэтому только выключаем.
        if l == TASK_LOGON_PASSWORD || l == TASK_LOGON_INTERACTIVE_TOKEN_OR_PASSWORD { with(p, Rec::TaskOff(t.into()), |_| q.SetEnabled(VARIANT_FALSE).map(|_| false).map_err(e))?; return Ok(()); }
        let x = q.Xml().map_err(e)?.to_string();
        with(p, Rec::Task(t.into(), l.0, x), |_| f.DeleteTask(&BSTR::from(t), 0).map(|_| false).map_err(e))?;
    }
    Ok(())
}

pub fn restore(p: &Pack) -> Report {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    let mut r = Report::default();
    // Папку пользователя может изменить любая его программа. С правами администратора её спискам доверять нельзя.
    if elevated() && !p.admin() && !cfg!(test) { r.errs.push(format!("«{}» убрано без прав администратора. Чтобы вернуть, откройте диспетчер задач обычным способом.", p.title)); return r; }
    if p.admin() && !elevated() { r.errs.push(format!("«{}»: {}", p.title, we(ERROR_ACCESS_DENIED))); return r; }
    let Some(mut p) = Pack::load(p.dir.clone()) else { r.errs.push(format!("«{}»: список повреждён или уже возвращён.", p.title)); return r };
    // Сначала файлы, потом то, что на них ссылается.
    for i in (0..p.recs.len()).rev() {
        match put(&p, &p.recs[i]) { Ok(()) => { p.recs.remove(i); r.done += 1; let _ = p.save(); } Err(x) => r.errs.push(format!("«{}», {}: {x}", p.title, p.recs[i].label())) }
    }
    if p.recs.is_empty() { p.drop_dir(); }
    r
}
fn put(p: &Pack, r: &Rec) -> Result<(), String> {
    match r {
        Rec::File(f, n) => unsafe {
            let from = p.bin(*n);
            if Path::new(f).exists() { return Err(if from.exists() { "на прежнем месте уже есть другой файл.".into() } else { "файл ещё не убран: перезагрузите компьютер.".into() }); }
            if let Some(d) = Path::new(f).parent() { let _ = std::fs::create_dir_all(d); }
            MoveFileExW(PCWSTR(w(&from.to_string_lossy()).as_ptr()), PCWSTR(w(f).as_ptr()), MOVEFILE_COPY_ALLOWED | MOVEFILE_WRITE_THROUGH).map_err(e)
        },
        Rec::Reg(m, path, v, t, d) => Key::create(hive(*m), path, KEY_SET_VALUE).and_then(|k| k.set(v, REG_VALUE_TYPE(*t), d)).map_err(we),
        Rec::Task(t, l, x) => unsafe { let v = VARIANT::default(); scheduler()?.RegisterTask(&BSTR::from(t.as_str()), &BSTR::from(x.as_str()), TASK_CREATE.0, &v, &v, TASK_LOGON_TYPE(*l), &v).map(|_| ()).map_err(e) },
        Rec::TaskOff(t) => unsafe { scheduler()?.GetTask(&BSTR::from(t.as_str())).and_then(|q| q.SetEnabled(VARIANT_TRUE)).map_err(e) },
        Rec::Svc(n, v) => put_service(n, v),
    }
}
fn put_service(n: &str, v: &[Val]) -> Result<(), String> {
    let raw = |k: &str| v.iter().find(|x| x.0.is_empty() && x.1.eq_ignore_ascii_case(k)).map(|x| &x.3);
    let num = |k: &str, d: u32| raw(k).and_then(|b| b.get(..4)).map_or(d, |b| u32::from_le_bytes(b.try_into().unwrap()));
    let wide = |k: &str| raw(k).map(|b| { let mut u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect(); u.extend([0, 0]); u });
    let (img, disp, grp, dep, acc) = (wide("ImagePath"), wide("DisplayName"), wide("Group"), wide("DependOnService"), wide("ObjectName"));
    let ptr = |x: &Option<Vec<u16>>| x.as_ref().map_or(PCWSTR::null(), |u| PCWSTR(u.as_ptr()));
    let driver = num("Type", 0) & 0xB != 0;
    // Драйвер мог быть записан без пути — тогда Windows берёт drivers\имя.sys.
    let img = img.or_else(|| driver.then(|| w(&format!(r"System32\drivers\{n}.sys"))));
    unsafe {
        let m = Sc(OpenSCManagerW(None, None, SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE).map_err(e)?);
        let h = CreateServiceW(m.0, PCWSTR(w(n).as_ptr()), ptr(&disp), SERVICE_QUERY_STATUS, ENUM_SERVICE_TYPE(num("Type", 16)), SERVICE_START_TYPE(num("Start", 3)), SERVICE_ERROR(num("ErrorControl", 1)), ptr(&img), ptr(&grp), None, ptr(&dep), if driver { PCWSTR::null() } else { ptr(&acc) }, PCWSTR::null());
        let _s = Sc(h.map_err(|x| if x.code() == ERROR_SERVICE_MARKED_FOR_DELETE.to_hresult() { "служба ещё не исчезла до конца: перезагрузите компьютер и повторите.".into() } else { e(x) })?);
    }
    for (sub, name, t, d) in v {
        let path = if sub.is_empty() { format!(r"{SERVICES}\{n}") } else { format!(r"{SERVICES}\{n}\{sub}") };
        if let Ok(k) = Key::create(HKEY_LOCAL_MACHINE, &path, KEY_SET_VALUE) { let _ = k.set(name, REG_VALUE_TYPE(*t), d); }
    }
    Ok(())
}
pub fn purge(p: &Pack) -> Result<(), String> {
    let Some(mut p) = Pack::load(p.dir.clone()) else { return Ok(()) };
    while let Some(r) = p.recs.last().cloned() {
        if let Rec::File(_, n) = r { let f = p.bin(n); if f.exists() { std::fs::remove_file(f).map_err(io)?; } }
        p.recs.pop();
        p.save()?;
    }
    p.drop_dir();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dir(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("rwt_quar_{n}_{}", std::process::id())); std::fs::create_dir_all(&d).unwrap(); d }
    #[test] fn records() {
        for r in [Rec::File("C:\\t\\n\\r\tя\n".into(), 3), Rec::Reg(true, r"a\b".into(), "".into(), 3, vec![0, 255]), Rec::Svc("x".into(), vec![("".into(), "Type".into(), 4, vec![1, 0, 0, 0]), ("P".into(), "".into(), 1, vec![])]), Rec::Svc("y".into(), vec![]), Rec::Task(r"\a".into(), 3, "<x>\r\n</x>".into()), Rec::TaskOff("t".into())] { assert_eq!(Rec::load(&r.save()), Some(r)); }
        assert_eq!(Rec::load("file\tx\t../../a"), None);
    }
    #[test] fn file_there_and_back() {
        let d = dir("file");
        let f = d.join("вирус.exe");
        std::fs::write(&f, b"data").unwrap();
        let (b, s) = (d.join("store"), f.to_string_lossy().into_owned());
        let r = remove(&b, "Проба", vec![Step::File(s.clone())]);
        assert!(r.errs.is_empty() && !r.reboot && !f.exists(), "{r:?}");
        let p = list_in(&b).remove(0);
        // Чужой файл на прежнем месте не затираем.
        std::fs::write(&f, b"other").unwrap();
        assert_eq!(restore(&p).errs.len(), 1);
        assert_eq!(std::fs::read(&f).unwrap(), b"other");
        std::fs::remove_file(&f).unwrap();
        assert!(restore(&p).errs.is_empty());
        assert_eq!(std::fs::read(&f).unwrap(), b"data");
        assert!(list_in(&b).is_empty());
        remove(&b, "Проба", vec![Step::File(s)]);
        purge(&list_in(&b).remove(0)).unwrap();
        assert!(!f.exists() && list_in(&b).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }
    /// Работающую программу можно убрать сразу: завершаем и переносим.
    #[test] fn running_program() {
        let d = dir("run");
        let f = d.join("rwt_run.exe");
        let me = std::env::current_exe().unwrap();
        std::fs::copy(me, &f).unwrap();
        let mut c = std::process::Command::new(&f).args(["--exact", "quar::tests::sleeper", "--ignored"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(c.try_wait().unwrap().is_none());
        let s = f.to_string_lossy().into_owned();
        let r = remove(&d.join("store"), "Проба", vec![Step::Kill(vec![c.id()], s.clone()), Step::File(s)]);
        assert!(r.errs.is_empty() && !f.exists() && !r.reboot, "{r:?}");
        assert!(c.try_wait().unwrap().is_some());
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test] #[ignore] fn sleeper() { std::thread::sleep(std::time::Duration::from_secs(20)); }
    #[test] fn windows_file_refused() {
        let d = dir("win");
        let r = remove(&d.join("store"), "Проба", vec![Step::File(r"C:\Windows\notepad.exe".into())]);
        assert_eq!(r.errs.len(), 1);
        assert!(Path::new(r"C:\Windows\notepad.exe").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test] fn registry_there_and_back() {
        let d = dir("reg");
        let path = format!(r"Software\RustWin\Test{}", std::process::id());
        Key::create(HKEY_CURRENT_USER, &path, KEY_SET_VALUE).unwrap().set_str("a", "b").unwrap();
        let mut p = Pack { dir: d.clone(), time: 1, title: "Проба".into(), recs: vec![] };
        del_value(&mut p, false, &path, "a").unwrap();
        assert!(Key::open(HKEY_CURRENT_USER, &path).unwrap().str("a").is_none());
        assert!(restore(&p).errs.is_empty());
        assert_eq!(Key::open(HKEY_CURRENT_USER, &path).unwrap().str("a").unwrap(), "b");
        unsafe { let _ = RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(w(&path).as_ptr())); }
        let _ = std::fs::remove_dir_all(&d);
    }
    /// Своё задание без расписания, выключенное: создать, убрать, вернуть, стереть.
    #[test] fn task_there_and_back() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let d = dir("task");
        let t = format!(r"\RustWinTest{}", std::process::id());
        let x = r#"<?xml version="1.0" encoding="UTF-16"?><Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task"><Triggers/><Settings><Enabled>false</Enabled></Settings><Actions><Exec><Command>rwt_none.exe</Command></Exec></Actions></Task>"#;
        put(&Pack { dir: d.clone(), time: 1, title: "".into(), recs: vec![] }, &Rec::Task(t.clone(), 3, x.into())).unwrap();
        let has = || unsafe { scheduler().unwrap().GetTask(&BSTR::from(t.as_str())).is_ok() };
        assert!(has());
        let b = d.join("store");
        let r = remove(&b, "Проба", vec![Step::Task(t.clone())]);
        let gone = !has();
        let q = restore(&list_in(&b).remove(0));
        let back = has();
        unsafe { let _ = scheduler().unwrap().DeleteTask(&BSTR::from(t.as_str()), 0); }
        assert!(r.errs.is_empty() && gone && q.errs.is_empty() && back, "{r:?} {q:?}");
        assert!(!has());
        std::fs::remove_dir_all(&d).unwrap();
    }
    /// Только чтение: важное для загрузки, дисков и сети защищено.
    #[test] fn live_guard() {
        for n in ["disk", "kbdclass", "mouclass", "partmgr", "volmgr"] { assert!(guard(n).is_err(), "{n}"); }
        let t = std::time::Instant::now();
        assert!(guard("нет такой").is_err());
        let _ = guard("Spooler");
        println!("проверка {:?}", t.elapsed());
    }
}
