//! Папки и файлы: чтение, сортировка, группы, подписи.
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering as Ao};
use std::sync::{Arc, Mutex, OnceLock};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Time::*;
use windows::Win32::UI::Shell::*;
use wingfx::reg::Key;
use wingfx::*;

#[derive(Clone, PartialEq, Debug)]
pub enum Loc { Home, Pc, Dir(String) }
#[derive(Clone)]
pub struct Entry {
    pub name: Box<str>,
    /// Подпись, если она отличается от имени файла.
    pub show: Option<Box<str>>,
    /// Полный путь, если он не «папка + имя» (диски, результаты поиска).
    pub path: Option<Box<str>>,
    pub ty: Arc<str>,
    key: Box<[u8]>,
    pub size: u64,
    pub mtime: i64,
    pub ctime: i64,
    pub attr: u32,
    /// Свободно на диске; `None` — не диск.
    pub free: Option<u64>,
    /// Вес папки: неизвестен, ещё считается, посчитан, папка закрыта.
    pub known: Known,
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Known { #[default] No, Part, Done, Deny }
impl Entry {
    pub fn dir(&self) -> bool { self.attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0 }
    pub fn label(&self) -> &str { self.show.as_deref().unwrap_or(&self.name) }
    pub fn full(&self, base: &str) -> String { match &self.path { Some(p) => p.to_string(), None => join(base, &self.name) } }
    pub fn ext(&self) -> &str { if self.dir() { "" } else { ext(&self.name) } }
    pub fn dim(&self) -> bool { self.attr & FILE_ATTRIBUTE_HIDDEN.0 != 0 }
    pub fn has_size(&self) -> bool { !self.dir() || self.free.is_some() || matches!(self.known, Known::Part | Known::Done) }
}
pub fn ext(n: &str) -> &str { n.rfind('.').map_or("", |i| &n[i..]) }
pub fn join(base: &str, name: &str) -> String { if base.ends_with('\\') { format!("{base}{name}") } else { format!("{base}\\{name}") } }
/// Папка, в которой лежит путь; у корня диска её нет.
pub fn parent(p: &str) -> Option<String> {
    let q = p.trim_end_matches('\\');
    let unc = q.starts_with("\\\\");
    let i = q.rfind('\\')?;
    if unc && q[2..].matches('\\').count() < 2 { return None; }
    Some(if i == 2 && q.as_bytes()[1] == b':' { format!("{}\\", &q[..2]) } else { q[..i].to_string() })
}
pub fn leaf(p: &str) -> &str { let q = p.trim_end_matches('\\'); q.rfind('\\').map_or(q, |i| &q[i + 1..]) }
/// Единый вид пути: без хвостовой черты, но «C:\» — с ней.
pub fn norm(p: &str) -> String {
    let p = p.trim().trim_matches('"').replace('/', "\\");
    let q = p.trim_end_matches('\\');
    if q.len() == 2 && q.ends_with(':') { format!("{}\\", q.to_uppercase()) } else { q.to_string() }
}
pub fn same(a: &str, b: &str) -> bool { a.len() == b.len() && a.to_lowercase() == b.to_lowercase() }
pub fn under(p: &str, root: &str) -> bool { let (p, r) = (p.to_lowercase(), root.trim_end_matches('\\').to_lowercase()); p.trim_end_matches('\\') == r || p.starts_with(&(r + "\\")) }
/// Путь, который Windows примет и длиннее 260 знаков.
pub fn long(p: &str) -> String {
    if p.len() < 240 || p.starts_with(r"\\?\") { p.into() } else if let Some(u) = p.strip_prefix(r"\\") { format!(r"\\?\UNC\{u}") } else { format!(r"\\?\{p}") }
}

const ADV: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
/// Общие с Windows параметры папок.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Opt { pub hidden: bool, pub system: bool, pub exts: bool }
impl Opt {
    pub fn load() -> Opt {
        let k = Key::open(HKEY_CURRENT_USER, ADV);
        let v = |n| k.as_ref().and_then(|k| k.u32(n));
        Opt { hidden: v("Hidden") == Some(1), system: v("ShowSuperHidden") == Some(1), exts: v("HideFileExt") == Some(0) }
    }
    pub fn save(&self) {
        if let Some(k) = Key::open_sam(HKEY_CURRENT_USER, ADV, KEY_SET_VALUE) {
            k.set_u32("Hidden", if self.hidden { 1 } else { 2 });
            k.set_u32("HideFileExt", !self.exts as u32);
        }
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); }
    }
}
pub fn adv(name: &str) -> Option<u32> { Key::open(HKEY_CURRENT_USER, ADV).and_then(|k| k.u32(name)) }

/// Ключ сортировки «по-человечески»: «Файл 2» раньше «Файл 10».
pub fn sort_key(s: &str) -> Box<[u8]> {
    let u: Vec<u16> = s.encode_utf16().collect();
    if u.is_empty() { return Box::default(); }
    let fl = LCMAP_SORTKEY | NORM_IGNORECASE.0 | SORT_DIGITSASNUMBERS.0 | NORM_IGNOREKANATYPE.0 | NORM_IGNOREWIDTH.0;
    let mut b = [0u16; 1024];
    unsafe {
        // Для ключей длина считается в байтах, хотя тип буфера — UTF-16.
        let n = LCMapStringEx(PCWSTR::null(), fl, &u, Some(&mut b[..]), None, None, LPARAM(0));
        if n > 0 { return std::slice::from_raw_parts(b.as_ptr() as *const u8, n as usize).into(); }
    }
    s.to_lowercase().into_bytes().into()
}
/// Название типа файла, как в столбце «Тип».
pub fn type_name(ext: &str, dir: bool) -> Arc<str> {
    static C: OnceLock<Mutex<HashMap<String, Arc<str>>>> = OnceLock::new();
    let c = C.get_or_init(Default::default);
    let k = if dir { "/".to_string() } else { ext.to_lowercase() };
    if let Some(t) = c.lock().unwrap().get(&k) { return t.clone(); }
    let t = unsafe {
        let mut i = SHFILEINFOW::default();
        let a = if dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
        SHGetFileInfoW(PCWSTR(w(&if dir { "x".into() } else { format!("x{k}") }).as_ptr()), a, Some(&mut i), size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
        Arc::<str>::from(from_w(&i.szTypeName))
    };
    c.lock().unwrap().insert(k, t.clone());
    t
}
pub fn display_name(path: &str) -> Option<String> {
    let mut i = SHFILEINFOW::default();
    let r = unsafe { SHGetFileInfoW(PCWSTR(w(path).as_ptr()), Default::default(), Some(&mut i), size_of::<SHFILEINFOW>() as u32, SHGFI_DISPLAYNAME) };
    let s = from_w(&i.szDisplayName);
    (r != 0 && !s.is_empty()).then_some(s)
}
/// Расширения, которые Windows прячет всегда.
fn never(e: &str) -> bool { [".lnk", ".url", ".pif"].iter().any(|x| e.eq_ignore_ascii_case(x)) }
pub fn shown(name: &str, attr: u32, path: impl Fn() -> String, o: &Opt) -> Option<Box<str>> {
    if attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
        // Папки со своим названием («Пользователи», «Загрузки») помечены «только чтение» или «системный».
        if attr & (FILE_ATTRIBUTE_READONLY.0 | FILE_ATTRIBUTE_SYSTEM.0) == 0 { return None; }
        return display_name(&path()).filter(|s| s != name).map(Into::into);
    }
    let e = ext(name);
    if e.is_empty() || e.len() == name.len() && !never(e) || o.exts && !never(e) { return None; }
    if !never(e) && !known_ext(e) { return None; }
    Some(name[..name.len() - e.len()].into())
}
fn known_ext(e: &str) -> bool {
    static C: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let k = e.to_lowercase();
    let mut c = C.get_or_init(Default::default).lock().unwrap();
    *c.entry(k.clone()).or_insert_with(|| Key::open(HKEY_CLASSES_ROOT, &k).and_then(|k| k.str("")).is_some_and(|s| !s.is_empty()))
}
fn ft(t: FILETIME) -> i64 { (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64 }
fn entry(d: &WIN32_FIND_DATAW, base: &str, o: &Opt) -> Option<Entry> {
    let name = from_w(&d.cFileName);
    if name == "." || name == ".." { return None; }
    let a = d.dwFileAttributes;
    if a & FILE_ATTRIBUTE_HIDDEN.0 != 0 && (!o.hidden || a & FILE_ATTRIBUTE_SYSTEM.0 != 0 && !o.system) { return None; }
    let dir = a & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    Some(Entry { show: shown(&name, a, || join(base, &name), o), path: None, ty: type_name(if dir { "" } else { ext(&name) }, dir), key: Box::default(),
        size: (d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64, mtime: ft(d.ftLastWriteTime), ctime: ft(d.ftCreationTime), attr: a, free: None, known: Known::No, name: name.into() })
}
pub fn scan(dir: &str, o: &Opt, stop: &AtomicBool, mut f: impl FnMut(Entry)) -> Result<(), u32> {
    unsafe {
        let mut d = WIN32_FIND_DATAW::default();
        let h = match FindFirstFileExW(PCWSTR(w(&long(&join(dir, "*"))).as_ptr()), FindExInfoBasic, &mut d as *mut _ as _, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH) {
            Ok(h) => h,
            Err(e) => { let c = e.code().0 as u32 & 0xFFFF; return if c == ERROR_FILE_NOT_FOUND.0 { Ok(()) } else { Err(c) }; }
        };
        loop {
            if stop.load(Ao::Relaxed) { break; }
            if let Some(e) = entry(&d, dir, o) { f(e); }
            if FindNextFileW(h, &mut d).is_err() { break; }
        }
        let _ = FindClose(h);
        Ok(())
    }
}
pub fn read_dir(dir: &str, o: &Opt, stop: &AtomicBool) -> Result<Vec<Entry>, u32> {
    let mut v = vec![];
    scan(dir, o, stop, |e| v.push(e))?;
    keys(&mut v);
    Ok(v)
}
pub fn keys(v: &mut [Entry]) {
    let one = |c: &mut [Entry]| for e in c { e.key = sort_key(e.show.as_deref().unwrap_or(&e.name)); };
    if v.len() < 5000 { return one(v); }
    let n = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let k = v.len().div_ceil(n);
    std::thread::scope(|s| for c in v.chunks_mut(k) { s.spawn(move || one(c)); });
}
/// Диски и устройства «Этого компьютера».
pub fn drives() -> Vec<Entry> {
    use windows::Win32::System::SystemServices::SFGAO_FILESYSTEM;
    let mut v = vec![];
    let _ = shell_items("shell:MyComputerFolder", |i| unsafe {
        let Some(p) = item_name(i, SIGDN_DESKTOPABSOLUTEPARSING) else { return };
        let n = item_name(i, SIGDN_NORMALDISPLAY).unwrap_or_default();
        let fs = i.GetAttributes(SFGAO_FILESYSTEM).is_ok_and(|a| a.0 != 0);
        // Личные папки Windows 11 показывает не здесь, а в «Быстром доступе».
        if fs && p.len() != 3 || !fs && p.to_lowercase().contains("::{20d04fe0") && !p.contains('?') && p.matches("::{").count() > 1 && p.to_lowercase().contains("{f8278c54") { return; }
        let (mut free, mut total) = (0u64, 0u64);
        if fs { let _ = GetDiskFreeSpaceExW(PCWSTR(w(&p).as_ptr()), Some(&mut free), Some(&mut total), None); }
        let mut i = SHFILEINFOW::default();
        if fs { SHGetFileInfoW(PCWSTR(w(&p).as_ptr()), Default::default(), Some(&mut i), size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME); }
        v.push(Entry { key: sort_key(&p), name: n.into(), show: None, path: Some(p.into()), ty: from_w(&i.szTypeName).into(), size: total, mtime: 0, ctime: 0, attr: FILE_ATTRIBUTE_DIRECTORY.0, free: Some(free), known: Known::No });
    });
    v
}
pub unsafe fn item_name(i: &IShellItem, k: SIGDN) -> Option<String> {
    let p = i.GetDisplayName(k).ok()?;
    let s = p.to_string().ok();
    windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
    s
}
pub fn shell_items(folder: &str, mut f: impl FnMut(&IShellItem)) -> windows::core::Result<()> {
    unsafe {
        let s: IShellItem = SHCreateItemFromParsingName(PCWSTR(w(folder).as_ptr()), None)?;
        let e: IEnumShellItems = s.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut v = [None];
            let mut n = 0;
            if e.Next(&mut v, Some(&mut n)).is_err() || n == 0 { return Ok(()); }
            if let Some(i) = &v[0] { f(i); }
        }
    }
}
pub fn item(path: &str, attr: u32, size: u64, mtime: i64, o: &Opt) -> Entry {
    let name = leaf(path);
    let dir = attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    Entry { show: shown(name, attr, || path.into(), o), ty: type_name(if dir { "" } else { ext(name) }, dir), key: sort_key(name), name: name.into(), path: Some(path.into()), size, mtime, ctime: mtime, attr, free: None, known: Known::No }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum By { Name, Date, Type, Size, Created, Path }
pub const BYS: [By; 6] = [By::Name, By::Date, By::Type, By::Size, By::Created, By::Path];
impl By { pub fn title(self) -> &'static str { match self { By::Name => "Имя", By::Date => "Дата изменения", By::Type => "Тип", By::Size => "Размер", By::Created => "Дата создания", By::Path => "Папка" } } }
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sort { pub by: By, pub desc: bool, pub group: Option<By>, pub gdesc: bool }
impl Default for Sort { fn default() -> Sort { Sort { by: By::Name, desc: false, group: None, gdesc: false } } }

fn cmp(a: &Entry, b: &Entry, s: &Sort) -> Ordering {
    let d = b.dir().cmp(&a.dir());
    // По датам папки всегда впереди, по остальным столбцам обратный порядок ставит их в конец.
    if matches!(s.by, By::Date | By::Created) && d != Ordering::Equal { return d; }
    let n = || a.key.cmp(&b.key);
    // По весу папки и файлы идут вперемешку: видно, что занимает место.
    if s.by == By::Size { let w = |e: &Entry| if e.has_size() { e.size + 1 } else { 0 }; let o = w(a).cmp(&w(b)); return if s.desc { o.reverse() } else { o }.then_with(|| d).then_with(n); }
    let o = d.then_with(|| match s.by {
        By::Name => n(),
        By::Date => a.mtime.cmp(&b.mtime).then_with(n),
        By::Created => a.ctime.cmp(&b.ctime).then_with(n),
        By::Type => a.ty.cmp(&b.ty).then_with(n),
        By::Size => n(),
        By::Path => a.path.cmp(&b.path).then_with(n),
    });
    if s.desc { o.reverse() } else { o }
}
pub fn sort(v: &mut [Entry], s: &Sort) {
    let Some(g) = s.group else { v.sort_by(|a, b| cmp(a, b, s)); return };
    let c = Clock::now();
    v.sort_by_cached_key(|e| { let (n, t) = group_of(e, g, &c); (if s.gdesc { -n } else { n }, if s.gdesc { String::new() } else { t }) });
    let mut i = 0;
    while i < v.len() {
        let k = group_of(&v[i], g, &c);
        let n = v[i..].iter().take_while(|e| group_of(e, g, &c) == k).count();
        v[i..i + n].sort_by(|a, b| cmp(a, b, s));
        i += n;
    }
}
/// Границы дней местного времени для групп по дате.
pub struct Clock { day: i64, week: i64, month: i64, year: i64, pmonth: i64 }
const DAY: i64 = 864_000_000_000;
impl Clock {
    pub fn now() -> Clock {
        unsafe {
            let t = windows::Win32::System::SystemInformation::GetLocalTime();
            let mk = |y, m, d| { let s = SYSTEMTIME { wYear: y, wMonth: m, wDay: d, ..Default::default() }; let mut f = FILETIME::default(); let _ = SystemTimeToFileTime(&s, &mut f); ft(f) };
            let day = mk(t.wYear, t.wMonth, t.wDay);
            let (py, pm) = if t.wMonth == 1 { (t.wYear - 1, 12) } else { (t.wYear, t.wMonth - 1) };
            Clock { day, week: day - DAY * ((t.wDayOfWeek as i64 + 6) % 7), month: mk(t.wYear, t.wMonth, 1), year: mk(t.wYear, 1, 1), pmonth: mk(py, pm, 1) }
        }
    }
}
/// Порядок группы (меньше — выше) и её заголовок.
pub fn group_of(e: &Entry, by: By, c: &Clock) -> (i32, String) {
    match by {
        By::Name => {
            let ch = e.label().chars().next().unwrap_or(' ').to_uppercase().next().unwrap_or(' ');
            match ch { '0'..='9' => (0, "0–9".into()), 'A'..='H' => (1, "A–H".into()), 'I'..='P' => (2, "I–P".into()), 'Q'..='Z' => (3, "Q–Z".into()), 'А'..='З' | 'Ё' => (4, "А–З".into()), 'И'..='П' => (5, "И–П".into()), 'Р'..='Я' => (6, "Р–Я".into()), _ => (7, "Другие".into()) }
        }
        By::Date | By::Created => {
            let t = local(if by == By::Date { e.mtime } else { e.ctime });
            let (n, s) = if t >= c.day + DAY { (9, "Позже") } else if t >= c.day { (8, "Сегодня") } else if t >= c.day - DAY { (7, "Вчера") } else if t >= c.week { (6, "Ранее на этой неделе") }
                else if t >= c.week - 7 * DAY { (5, "На прошлой неделе") } else if t >= c.month { (4, "Ранее в этом месяце") } else if t >= c.pmonth { (3, "В прошлом месяце") } else if t >= c.year { (2, "Ранее в этом году") } else { (1, "Давно") };
            (n, s.into())
        }
        By::Type => (if e.dir() { 0 } else { 1 }, e.ty.to_string()),
        By::Size => {
            if !e.has_size() { return (0, "Не указано".into()); }
            const K: u64 = 1024; const M: u64 = K * K;
            let (n, s) = match e.size { 0 => (1, "Пустой (0 КБ)"), x if x < 16 * K => (2, "Крошечный (0–16 КБ)"), x if x < M => (3, "Маленький (16 КБ – 1 МБ)"), x if x < 128 * M => (4, "Средний (1–128 МБ)"), x if x < 1024 * M => (5, "Большой (128 МБ – 1 ГБ)"), x if x < 4096 * M => (6, "Огромный (1–4 ГБ)"), _ => (7, "Гигантский (> 4 ГБ)") };
            (n, s.into())
        }
        By::Path => (0, e.path.as_deref().and_then(parent).unwrap_or_default()),
    }
}
/// Местное время с учётом летнего на ту дату.
pub fn local(t: i64) -> i64 {
    unsafe {
        let f = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
        let (mut u, mut l, mut o) = (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
        if FileTimeToSystemTime(&f, &mut u).is_err() || SystemTimeToTzSpecificLocalTime(None, &u, &mut l).is_err() || SystemTimeToFileTime(&l, &mut o).is_err() { return t; }
        ft(o)
    }
}
pub fn fdate(t: i64) -> String {
    if t <= 0 { return String::new(); }
    let l = local(t);
    let mut s = SYSTEMTIME::default();
    unsafe { let _ = FileTimeToSystemTime(&FILETIME { dwLowDateTime: l as u32, dwHighDateTime: (l >> 32) as u32 }, &mut s); }
    format!("{:02}.{:02}.{} {:02}:{:02}", s.wDay, s.wMonth, s.wYear, s.wHour, s.wMinute)
}
pub fn fkb(n: u64) -> String { let mut b = [0u16; 40]; unsafe { StrFormatKBSizeW(n as i64, &mut b); } from_w(&b) }
pub fn fsize(n: u64) -> String { let mut b = [0u16; 40]; unsafe { StrFormatByteSizeW(n as i64, &mut b); } from_w(&b) }
/// «1 элемент», «Элементов: 5».
pub fn count(n: usize) -> String { if n == 1 { "1 элемент".into() } else { format!("Элементов: {n}") } }
/// Подходит ли имя под запрос: подстрока или маска со звёздочкой.
pub fn matches(name: &str, q: &str) -> bool {
    if !q.contains(['*', '?']) { return q.split_whitespace().all(|w| name.contains(w)); }
    let (n, q): (Vec<char>, Vec<char>) = (name.chars().collect(), q.chars().collect());
    let (mut i, mut j, mut star) = (0, 0, None);
    while i < n.len() {
        if j < q.len() && (q[j] == '?' || q[j] == n[i]) && q[j] != '*' { i += 1; j += 1; }
        else if j < q.len() && q[j] == '*' { star = Some((i, j)); j += 1; }
        else if let Some((a, b)) = star { i = a + 1; j = b + 1; star = Some((a + 1, b)); }
        else { return false; }
    }
    q[j..].iter().all(|c| *c == '*')
}
/// Имя годится для файла?
pub fn bad_name(s: &str) -> bool { s.is_empty() || s.chars().all(|c| c == '.' || c == ' ') || s.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) }

#[cfg(test)]
mod tests {
    use super::*;
    fn e(n: &str, dir: bool, size: u64, t: i64) -> Entry { Entry { key: sort_key(n), name: n.into(), show: None, path: None, ty: if dir { "Папка" } else { "Файл" }.into(), size, mtime: t, ctime: t, attr: if dir { 16 } else { 32 }, free: None, known: Known::No } }
    #[test] fn paths() {
        assert_eq!(parent(r"C:\a\b"), Some(r"C:\a".into())); assert_eq!(parent(r"C:\a"), Some(r"C:\".into())); assert_eq!(parent(r"C:\"), None);
        assert_eq!(parent(r"\\srv\share"), None); assert_eq!(parent(r"\\srv\share\x"), Some(r"\\srv\share".into()));
        assert_eq!(norm("c:/"), r"C:\"); assert_eq!(norm("\"C:\\a\\\""), r"C:\a"); assert_eq!(leaf(r"C:\a\b.txt"), "b.txt");
        assert!(under(r"C:\Users\x", r"C:\users") && !under(r"C:\Users2", r"C:\Users") && under(r"C:\a", r"C:\"));
    }
    #[test] fn natural_order_matches_windows() {
        let names = ["file10.txt", "file2.txt", "File1.txt", "а-б.txt", "аб.txt", "а б.txt", "_x", "#1", "Я.txt", "z.txt", "1.txt", "02.txt", "10.txt", "a'b", "ab", "a-b", "ёж", "ель", "(1)", "file (2).txt", "file.txt", "файл — копия", "файл", ".git", "x.", "co-op", "coop", "con"];
        let mut a: Vec<&str> = names.to_vec(); a.sort_by_key(|n| sort_key(n));
        let mut b: Vec<&str> = names.to_vec(); b.sort_by(|x, y| unsafe { StrCmpLogicalW(PCWSTR(w(x).as_ptr()), PCWSTR(w(y).as_ptr())) }.cmp(&0));
        assert_eq!(a, b);
    }
    #[test] fn sorting_and_groups() {
        let mut v = vec![e("b", false, 5, 3), e("a", false, 9, 1), e("z", true, 0, 2)];
        let n = |v: &[Entry]| v.iter().map(|e| e.name.to_string()).collect::<String>();
        let mut s = Sort { by: By::Size, desc: true, ..Default::default() }; sort(&mut v, &s); assert_eq!(n(&v), "abz");
        v[2].size = 7; v[2].known = Known::Done; sort(&mut v, &s); assert_eq!(n(&v), "azb"); s.desc = false; sort(&mut v, &s); assert_eq!(n(&v), "bza");
        s = Sort::default(); sort(&mut v, &s); assert_eq!(n(&v), "zab");
        s.desc = true; sort(&mut v, &s); assert_eq!(n(&v), "baz");
        s.by = By::Date; sort(&mut v, &s); assert_eq!(n(&v), "zba");
        s = Sort { by: By::Size, desc: true, group: Some(By::Type), gdesc: false }; sort(&mut v, &s); assert_eq!(n(&v), "zab");
    }
    #[test] fn masks() { assert!(matches("отчёт.docx", "*.docx") && matches("a1b", "a?b") && !matches("ab", "a?b") && matches("мой отчёт 2024", "отчёт мой") && !matches("x", "y")); }
    #[test] fn names() { assert!(bad_name("a:b") && bad_name("..") && bad_name("") && !bad_name("a.b")); assert_eq!(count(1), "1 элемент"); assert_eq!(count(13), "Элементов: 13"); }
    #[test] fn reads_system_folder() { let v = read_dir(r"C:\Windows", &Opt { hidden: true, system: true, exts: true }, &AtomicBool::new(false)).unwrap(); assert!(v.iter().any(|e| &*e.name == "explorer.exe" && e.size > 0)); assert!(read_dir(r"C:\нет-такой", &Opt::load(), &AtomicBool::new(false)).is_err()); }
}
