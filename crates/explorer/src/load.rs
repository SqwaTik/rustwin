//! Фоновая работа окна: чтение папки и слежение за ней, дерево слева, «Главная», поиск.
use crate::index::{self, Vol};
use crate::model::{self, *};
use std::sync::{atomic::*, mpsc::Sender, Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::reg::Key;

/// Строка дерева слева или папка на «Главной».
#[derive(Clone, Debug, PartialEq)]
pub struct Node { pub name: String, pub path: String, pub pin: bool }
pub enum Got {
    Dir { gen: u64, res: Result<Vec<Entry>, u32> },
    Side { pins: Vec<Node>, favs: Vec<Node>, cloud: Vec<Node>, drives: Vec<Entry> },
    Kids(String, Vec<Node>),
    Found { gen: u64, v: Vec<Entry>, here: usize, total: usize, mode: u8, last: bool },
}
pub const MSG_GOT: u32 = WM_APP + 6;
pub const MSG_INDEX: u32 = WM_APP + 7;
#[derive(Clone)]
pub struct Out { pub tx: Sender<Got>, pub h: isize }
impl Out { pub fn send(&self, g: Got) { if self.tx.send(g).is_ok() { unsafe { let _ = PostMessageW(Some(HWND(self.h as _)), MSG_GOT, WPARAM(0), LPARAM(0)); } } } }

/// Слежение за открытой папкой; прекращается, когда на него больше никто не ссылается.
pub struct Watch { ev: isize, stop: AtomicBool, pause: AtomicBool, now: AtomicBool, dir: String }
unsafe impl Send for Watch {}
unsafe impl Sync for Watch {}
static ALL: Mutex<Vec<Weak<Watch>>> = Mutex::new(Vec::new());
impl Watch {
    fn ring(&self) { unsafe { let _ = SetEvent(HANDLE(self.ev as _)); } }
    /// Перечитать прямо сейчас.
    pub fn again(&self) { self.now.store(true, Ordering::Relaxed); self.ring(); }
}
pub struct Hold(pub Arc<Watch>);
impl Drop for Hold { fn drop(&mut self) { self.0.stop.store(true, Ordering::Relaxed); self.0.ring(); } }
impl Drop for Watch { fn drop(&mut self) { unsafe { let _ = CloseHandle(HANDLE(self.ev as _)); } } }
/// Папку собираются переименовать или удалить: слежение внутри неё мешало бы Windows это сделать.
pub fn release(v: &[String]) {
    let mut a = ALL.lock().unwrap();
    a.retain(|w| w.strong_count() > 0);
    let mut any = false;
    for w in a.iter().filter_map(|w| w.upgrade()) { if v.iter().any(|p| under(&w.dir, p)) { w.pause.store(true, Ordering::Relaxed); w.ring(); any = true; } }
    drop(a);
    if any { std::thread::sleep(Duration::from_millis(30)); }
}
pub fn open(dir: &str, opt: Opt, gen: u64, out: Out) -> Hold {
    let ev = unsafe { CreateEventW(None, false, false, None) }.unwrap_or_default().0 as isize;
    let w = Arc::new(Watch { ev, stop: false.into(), pause: false.into(), now: false.into(), dir: dir.into() });
    ALL.lock().unwrap().push(Arc::downgrade(&w));
    let k = w.clone();
    std::thread::spawn(move || watch(&k, opt, gen, &out));
    Hold(w)
}
fn watch(w: &Watch, opt: Opt, gen: u64, out: &Out) {
    let ev = HANDLE(w.ev as _);
    let p = wingfx::w(&long(&w.dir));
    let sub = || unsafe { FindFirstChangeNotificationW(PCWSTR(p.as_ptr()), false, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_ATTRIBUTES | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE) }.ok();
    let mut n = sub();
    loop {
        let t = Instant::now();
        let res = read_dir(&w.dir, &opt, &w.stop);
        if w.stop.load(Ordering::Relaxed) { break; }
        let bad = res.is_err();
        out.send(Got::Dir { gen, res });
        if bad { break; }
        // Большую папку, в которую непрерывно пишут, перечитываем реже, чтобы не занимать процессор.
        let quiet = (t.elapsed() * 5).clamp(Duration::from_millis(60), Duration::from_secs(5));
        unsafe {
            let hs = [ev, n.unwrap_or_default()];
            let r = WaitForMultipleObjects(&hs[..if n.is_some() { 2 } else { 1 }], false, if n.is_some() { INFINITE } else { 3000 });
            if w.stop.load(Ordering::Relaxed) { break; }
            if w.pause.swap(false, Ordering::Relaxed) {
                if let Some(h) = n.take() { let _ = FindCloseChangeNotification(h); }
                WaitForSingleObject(ev, 1500);
                if w.stop.load(Ordering::Relaxed) { return; }
                n = sub();
                continue;
            }
            if w.now.swap(false, Ordering::Relaxed) { continue; }
            if r.0 == 1 {
                WaitForSingleObject(ev, quiet.as_millis() as u32);
                if w.stop.load(Ordering::Relaxed) { break; }
                if let Some(h) = n { if FindNextChangeNotification(h).is_err() { let _ = FindCloseChangeNotification(h); n = None; } }
            }
        }
    }
    if let Some(h) = n { unsafe { let _ = FindCloseChangeNotification(h); } }
}

// ---------- Дерево и «Главная» ----------
pub fn side(out: Out) {
    crate::ops::sta(move || {
        let (mut pins, mut favs) = (vec![], vec![]);
        let _ = shell_items("shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}", |i| unsafe {
            let Some(path) = item_name(i, SIGDN_DESKTOPABSOLUTEPARSING) else { return };
            // Там же лежат недавние файлы — нам нужны только закреплённые.
            let Ok(m) = std::fs::metadata(&path) else { return };
            let pin = pinned(i);
            if pin { if m.is_dir() { &mut pins } else { &mut favs }.push(Node { name: item_name(i, SIGDN_NORMALDISPLAY).unwrap_or_else(|| leaf(&path).into()), path, pin }); }
        });
        out.send(Got::Side { pins, favs, cloud: cloud(), drives: drives() });
    });
}
unsafe fn pinned(i: &IShellItem) -> bool {
    use windows::core::Interface;
    let Ok(i) = i.cast::<IShellItem2>() else { return true };
    let mut k = windows::Win32::Foundation::PROPERTYKEY::default();
    if PropertiesSystem::PSGetPropertyKeyFromName(windows::core::w!("System.Home.IsPinned"), &mut k).is_err() { return true; }
    i.GetBool(&k).map_or(false, |b| b.as_bool())
}
fn cloud() -> Vec<Node> {
    let ns = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace";
    let mut v = vec![];
    let Some(k) = Key::open(windows::Win32::System::Registry::HKEY_CURRENT_USER, ns) else { return v };
    for id in k.subkeys() {
        let c = |s: &str| Key::open(windows::Win32::System::Registry::HKEY_CURRENT_USER, &format!(r"Software\Classes\CLSID\{id}{s}"));
        let title = c("").and_then(|k| k.str("")).unwrap_or_default();
        // OneDrive хранит путь отдельно, а не в свойствах значка.
        let Some(p) = c(r"\Instance\InitPropertyBag").and_then(|k| k.str("TargetFolderPath")).or_else(|| title.starts_with("OneDrive").then(|| std::env::var("OneDrive").ok()).flatten()) else { continue };
        let name = display_name(&format!("shell:::{id}")).filter(|n| !n.is_empty()).unwrap_or(if title.is_empty() { leaf(&p).into() } else { title });
        if std::path::Path::new(&p).is_dir() { v.push(Node { name: name.replace(" - ", " — "), path: p, pin: false }); }
    }
    v
}
/// Подпапки для раскрытия дерева и списков в адресной строке.
pub fn kids(dir: String, opt: Opt, out: Out) {
    std::thread::spawn(move || { let v = subdirs(&dir, &opt); out.send(Got::Kids(dir, v)); });
}
pub fn subdirs(dir: &str, opt: &Opt) -> Vec<Node> {
    let mut v = read_dir(dir, opt, &AtomicBool::new(false)).unwrap_or_default();
    v.retain(|e| e.dir());
    sort(&mut v, &Sort::default());
    v.into_iter().map(|e| Node { name: e.label().into(), path: e.full(dir), pin: false }).collect()
}

// ---------- Поиск ----------
const LIMIT: usize = 3000;
/// Ищет по индексу; пока диск ещё обходится, повторяет поиск по мере готовности.
/// Сначала идут находки из открытой папки (`here` штук), затем из остальных мест.
pub fn search(vols: Vec<Arc<Vol>>, text: String, dir: String, opt: Opt, gen: u64, stop: Arc<AtomicBool>, out: Out) {
    std::thread::spawn(move || {
        let off = |s: &AtomicBool| s.load(Ordering::Relaxed);
        let covered = dir.is_empty() || vols.iter().any(|v| under(&dir, &v.root));
        if !covered { return walk(&dir, &text, &opt, gen, &stop, &out); }
        let (mut seen, mut first) = (u64::MAX, true);
        loop {
            let ready = vols.iter().all(|v| v.ready.load(Ordering::Relaxed));
            let ver = vols.iter().map(|v| v.version() as u64).sum::<u64>();
            if ver != seen {
                seen = ver;
                // Один проход: находки из открытой папки в списке первыми, за ними остальные.
                let (fa, total, mode) = index::find(&vols, &text, &dir, LIMIT, opt.hidden, &stop);
                if off(&stop) { return; }
                let here = fa.iter().take_while(|f| f.near).count();
                let mk = |f: &index::Found| { let mut e = item(&f.path, if f.dir { 16 } else { 0 } | if f.hidden { 2 } else { 0 }, f.size, 0, &opt); if f.dir { e.known = Known::Done; } e };
                let mut v: Vec<Entry> = fa.iter().map(mk).collect();
                // Даты видимой части узнаём сразу: строки появляются готовыми и больше не меняются.
                let n = v.len().min(80);
                stat(&mut v[..n], &stop);
                if off(&stop) { return; }
                if v.len() > n && first { out.send(Got::Found { gen, v: v.clone(), here, total, mode, last: false }); }
                first = false;
                stat(&mut v[n..], &stop);
                if off(&stop) { return; }
                out.send(Got::Found { gen, v, here, total, mode, last: ready });
            }
            for _ in 0..if ready { 20 } else { 7 } { if off(&stop) { return; } std::thread::sleep(Duration::from_millis(100)); }
        }
    });
}
/// Дописывает находкам даты и точные размеры.
fn stat(v: &mut [Entry], stop: &AtomicBool) {
    let k = v.len().div_ceil(8).max(64);
    std::thread::scope(|s| for c in v.chunks_mut(k) { s.spawn(move || for e in c {
        if stop.load(Ordering::Relaxed) { return; }
        let p = wingfx::w(&long(e.path.as_deref().unwrap_or("")));
        let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
        if unsafe { GetFileAttributesExW(PCWSTR(p.as_ptr()), GetFileExInfoStandard, &mut d as *mut _ as _) }.is_ok() {
            let t = |f: FILETIME| (f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64;
            e.mtime = t(d.ftLastWriteTime); e.ctime = t(d.ftCreationTime); e.attr = d.dwFileAttributes;
            if !e.dir() { e.size = (d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64; }
        }
    }); });
}
/// Поиск там, где индекса нет (сетевые папки): обычный обход вглубь.
fn walk(dir: &str, text: &str, opt: &Opt, gen: u64, stop: &AtomicBool, out: &Out) {
    let (mut q, mut v, mut t) = (std::collections::VecDeque::from([dir.to_string()]), vec![], Instant::now());
    while let Some(d) = q.pop_front() {
        let Ok(l) = read_dir(&d, opt, stop) else { continue };
        if stop.load(Ordering::Relaxed) { return; }
        for mut e in l {
            let p = e.full(&d);
            if e.dir() && e.attr & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 { q.push_back(p.clone()); }
            if model::matches(&e.name, text) && v.len() < LIMIT { e.path = Some(p.into()); v.push(e); }
        }
        if t.elapsed() > Duration::from_millis(400) { t = Instant::now(); out.send(Got::Found { gen, here: v.len(), total: v.len(), v: v.clone(), mode: 0, last: false }); }
    }
    out.send(Got::Found { gen, here: v.len(), total: v.len(), v, mode: 0, last: true });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn folder_changes_arrive() {
        let d = std::env::temp_dir().join(format!("rwload{}", std::process::id())); std::fs::create_dir_all(d.join("вложенная")).unwrap();
        let p = d.to_str().unwrap().to_string();
        let (tx, rx) = std::sync::mpsc::channel(); let opt = Opt { hidden: true, system: true, exts: true };
        let w = open(&p, opt, 1, Out { tx: tx.clone(), h: 0 });
        let n = |rx: &std::sync::mpsc::Receiver<Got>| match rx.recv_timeout(Duration::from_secs(3)) { Ok(Got::Dir { res: Ok(v), .. }) => v.len(), _ => 999 };
        assert_eq!(n(&rx), 1); std::fs::write(d.join("a.txt"), "1").unwrap();
        let mut k = 0; for _ in 0..4 { k = n(&rx); if k == 2 { break; } } assert_eq!(k, 2);
        // Переименование папки, внутри которой открыта вкладка.
        let w2 = open(&join(&p, "вложенная"), opt, 2, Out { tx, h: 0 }); std::thread::sleep(Duration::from_millis(80));
        release(&[join(&p, "вложенная")]); std::fs::rename(d.join("вложенная"), d.join("другая")).unwrap();
        drop(w); drop(w2); std::thread::sleep(Duration::from_millis(50)); std::fs::remove_dir_all(&d).unwrap();
    }
}
