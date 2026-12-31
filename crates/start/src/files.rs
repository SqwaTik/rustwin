//! Поиск файлов и папок: прямой запрос к индексу Windows Search (OLE DB), без обхода диска.
use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use windows::core::{Interface, Result, GUID, PCWSTR};
use windows::Win32::System::Com::*;
use windows::Win32::System::Search::*;
use wingfx::w;

#[derive(Clone, Debug, PartialEq)]
pub struct File { pub name: String, pub path: String, pub dir: bool }

pub struct Finder { tx: mpsc::Sender<(u64, String)>, gen: Arc<AtomicU64> }
impl Finder {
    /// `done` вызывается в потоке поиска, если за это время не ввели новый запрос.
    /// Последний параметр — программа из PATH, если введено её имя.
    pub fn new(done: impl Fn(u64, Vec<File>, Option<String>) + Send + 'static) -> Finder {
        let (tx, rx) = mpsc::channel::<(u64, String)>();
        let gen = Arc::new(AtomicU64::new(0));
        let g = gen.clone();
        std::thread::spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            let mut ses = None;
            while let Ok(mut q) = rx.recv() {
                while let Ok(n) = rx.try_recv() { q = n; }
                let live = || g.load(Ordering::Relaxed) == q.0;
                // Служба индекса могла перезапуститься — тогда соединяемся заново.
                let mut v = Err(windows::core::Error::empty());
                for _ in 0..2 {
                    if ses.is_none() { ses = connect().ok(); }
                    let Some(s) = &ses else { break };
                    v = find(s, &q.1, &live);
                    if v.is_ok() { break; }
                    ses = None;
                }
                let cmd = if live() { crate::launch::in_path(&q.1) } else { None };
                if live() { done(q.0, v.unwrap_or_default(), cmd); }
            }
        });
        Finder { tx, gen }
    }
    pub fn ask(&self, q: &str) -> u64 {
        let n = self.gen.fetch_add(1, Ordering::Relaxed) + 1;
        if q.trim().chars().count() >= 2 { let _ = self.tx.send((n, q.into())); }
        n
    }
}
fn connect() -> Result<IDBCreateCommand> {
    const COLLATOR: GUID = GUID::from_u128(0x9E175B8B_F52A_11D8_B9A5_505054503030);
    unsafe {
        let d: IDBInitialize = CoCreateInstance(&COLLATOR, None, CLSCTX_INPROC_SERVER)?;
        d.Initialize()?;
        d.cast::<IDBCreateSession>()?.CreateSession(None, &IDBCreateCommand::IID)?.cast()
    }
}
/// Запрос: каждое слово — начало слова в имени файла. Кавычки и спецсимволы из ввода убираются.
pub fn sql(q: &str) -> Option<String> {
    let t: Vec<String> = q.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|s| !s.is_empty()).map(|s| format!("CONTAINS(System.FileName,'\"{s}*\"')")).collect();
    if t.is_empty() { return None; }
    Some(format!("SELECT TOP 150 System.ItemUrl, System.ItemType FROM SystemIndex WHERE SCOPE='file:' AND {} ORDER BY System.DateModified DESC", t.join(" AND ")))
}
/// Служебные места, которые в поиске только мешают.
pub fn noise(path: &str) -> bool {
    let p = path.to_lowercase();
    [r"\appdata\", r"\node_modules\", r"\.git\", r"\start menu\", r"\programdata\", r"\$recycle.bin\", r"\target\debug\", r"\target\release\"].iter().any(|n| p.contains(n)) || p.get(1..).is_some_and(|r| r.starts_with(r":\windows\")) || p.ends_with(".lnk") || p.ends_with("desktop.ini")
}
pub fn url_path(u: &str) -> Option<String> { u.strip_prefix("file:").map(|p| p.trim_start_matches("///").replace('/', "\\")) }

#[repr(C)]
struct Row { s0: u32, s1: u32, l0: usize, l1: usize, url: [u16; 1024], ty: [u16; 64] }
fn find(c: &IDBCreateCommand, q: &str, live: &dyn Fn() -> bool) -> Result<Vec<File>> {
    const DIALECT: GUID = GUID::from_u128(0xC8B521FB_5CF3_11CE_ADE5_00AA0044773D);
    let Some(s) = sql(q) else { return Ok(vec![]) };
    unsafe {
        let t: ICommandText = c.CreateCommand(None, &ICommandText::IID)?.cast()?;
        t.SetCommandText(&DIALECT, PCWSTR(w(&s).as_ptr()))?;
        let mut rs = None;
        t.Execute(None, &IRowset::IID, None, None, Some(&mut rs))?;
        let Some(rs) = rs else { return Ok(vec![]) };
        let rs: IRowset = rs.cast()?;
        let acc: IAccessor = rs.cast()?;
        let b = |n, v, l, st, max| DBBINDING { iOrdinal: n, obValue: v, obLength: l, obStatus: st, dwPart: (DBPART_VALUE.0 | DBPART_LENGTH.0 | DBPART_STATUS.0) as u32, cbMaxLen: max, wType: DBTYPE_WSTR.0 as u16, ..std::mem::zeroed() };
        let bs = [b(1, offset_of!(Row, url), offset_of!(Row, l0), offset_of!(Row, s0), 2048), b(2, offset_of!(Row, ty), offset_of!(Row, l1), offset_of!(Row, s1), 128)];
        let mut h = HACCESSOR::default();
        acc.CreateAccessor(DBACCESSOR_ROWDATA.0 as u32, 2, bs.as_ptr(), size_of::<Row>(), &mut h, None)?;
        let mut out: Vec<File> = vec![];
        while live() && out.len() < 60 {
            let (mut n, mut rows) = (0usize, [0usize; 32]);
            let mut p: [*mut usize; 32] = [std::ptr::null_mut(); 32];
            p[0] = rows.as_mut_ptr();
            // Провайдер пишет дескрипторы в наш массив: *prghrows указывает на него.
            let _ = rs.GetNextRows(0, 0, &mut n, &mut p);
            if n == 0 { break; }
            for &r in &rows[..n] {
                let mut d: Box<Row> = Box::new(std::mem::zeroed());
                if rs.GetData(r, h, &mut *d as *mut Row as *mut c_void).is_err() || d.s0 != 0 { continue; }
                let u = wingfx::from_w(&d.url);
                let Some(path) = url_path(&u) else { continue };
                if noise(&path) { continue; }
                let dir = d.s1 == 0 && wingfx::from_w(&d.ty) == "Directory";
                let name = path.rsplit('\\').next().unwrap_or("").to_string();
                if !name.is_empty() { out.push(File { name, path, dir }); }
            }
            let _ = rs.ReleaseRows(n, rows.as_ptr(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
        }
        let _ = acc.ReleaseAccessor(h, None);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn query_is_safe_and_paths_are_real() {
        assert_eq!(sql("a'b\"c*").unwrap().matches("CONTAINS").count(), 3);
        assert!(sql("  '\"%").is_none());
        assert_eq!(url_path("file:C:/Users/я/a b.txt").as_deref(), Some(r"C:\Users\я\a b.txt"));
        assert!(noise(r"C:\Windows\x.txt") && noise(r"C:\Users\я\AppData\Local\x") && !noise(r"D:\Работа\windows\x.txt"));
    }
    #[test]
    #[ignore]
    fn show_files() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let t = std::time::Instant::now();
        let s = connect().unwrap();
        println!("соединение {:?}", t.elapsed());
        for q in ["re", "readme", "main", "отчет", "photo", "qwertyzzz", "скрин"] {
            let t = std::time::Instant::now();
            let v = find(&s, q, &|| true);
            println!("{q}: {:?} {:?}", t.elapsed(), v.map(|v| (v.len(), v.into_iter().take(4).map(|f| (f.path, f.dir)).collect::<Vec<_>>())));
        }
    }
}
