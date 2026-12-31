//! Индекс диска: имена всех файлов и вес всех папок. Диск обходится один раз, дальше изменения
//! берутся из журнала NTFS (без прав администратора он отдаёт номера папок, где что-то поменялось).
use crate::model::{join, long, norm};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use wingfx::w;

const NONE: u32 = u32::MAX;
const WAIT: u8 = 0; const DONE: u8 = 1; const DENY: u8 = 2; const DEAD: u8 = 3;
struct Dir { name: Box<str>, parent: u32, frn: u64, own: u64, total: u64, files: Box<[u8]>, kids: Vec<u32>, n: u32, pend: u32, state: u8, hidden: bool }
#[derive(Default)]
pub struct Tree { dirs: Vec<Dir>, free: Vec<u32>, frn: HashMap<u64, u32>, nfiles: u64 }
/// Содержимое одной папки, прочитанное с диска.
#[derive(Default)]
struct List { files: Vec<u8>, own: u64, n: u32, subs: Vec<(Box<str>, u64, bool)>, deny: bool }

// Запись о файле: длина имени и признаки, вес (оба числа — переменной длины), имя.
fn put(v: &mut Vec<u8>, mut n: u64) { while n > 127 { v.push(n as u8 | 128); n >>= 7; } v.push(n as u8); }
fn get(b: &[u8], i: &mut usize) -> u64 { let (mut n, mut s) = (0, 0); while let Some(&c) = b.get(*i) { *i += 1; n |= ((c & 127) as u64) << s; if c < 128 { break; } s += 7; } n }
struct File<'a> { name: &'a [u8], size: u64, hidden: bool, link: bool, at: u32 }
fn files(b: &[u8]) -> impl Iterator<Item = File<'_>> {
    let mut i = 0;
    std::iter::from_fn(move || {
        if i >= b.len() { return None; }
        let at = i as u32;
        let k = get(b, &mut i);
        let size = get(b, &mut i);
        let e = (i + (k >> 2) as usize).min(b.len());
        let name = &b[i..e];
        i = e;
        Some(File { name, size, hidden: k & 1 != 0, link: k & 2 != 0, at })
    })
}

fn open(path: &str, acc: u32) -> windows::core::Result<HANDLE> {
    unsafe { CreateFileW(PCWSTR(w(&long(path)).as_ptr()), acc, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None) }
}
/// `None` — папки больше нет.
fn list(path: &str, buf: &mut [u64]) -> Option<List> {
    let mut l = List::default();
    let h = match open(path, FILE_LIST_DIRECTORY.0) {
        Ok(h) => h,
        Err(e) => { let c = WIN32_ERROR(e.code().0 as u32 & 0xFFFF); if c == ERROR_FILE_NOT_FOUND || c == ERROR_PATH_NOT_FOUND { return None; } l.deny = true; return Some(l); }
    };
    let mut name = String::new();
    unsafe {
        while GetFileInformationByHandleEx(h, FileIdBothDirectoryInfo, buf.as_mut_ptr() as _, (buf.len() * 8) as u32).is_ok() {
            let mut p = buf.as_ptr() as *const u8;
            loop {
                let d = &*(p as *const FILE_ID_BOTH_DIR_INFO);
                let u = std::slice::from_raw_parts(d.FileName.as_ptr(), d.FileNameLength as usize / 2);
                name.clear();
                name.extend(char::decode_utf16(u.iter().copied()).map(|c| c.unwrap_or('\u{FFFD}')));
                if name != "." && name != ".." {
                    let a = d.FileAttributes;
                    let hid = a & FILE_ATTRIBUTE_HIDDEN.0 != 0;
                    // Ссылки на другие папки не обходим: иначе вес считался бы дважды или по кругу.
                    let link = a & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 && d.EaSize & 0x2000_0000 != 0;
                    if a & FILE_ATTRIBUTE_DIRECTORY.0 != 0 && !link { l.subs.push((name.as_str().into(), d.FileId as u64, hid)); }
                    else {
                        let dir = a & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
                        let s = if dir { 0 } else { d.EndOfFile.max(0) as u64 };
                        put(&mut l.files, (name.len() as u64) << 2 | (dir as u64) << 1 | hid as u64);
                        put(&mut l.files, s);
                        l.files.extend_from_slice(name.as_bytes());
                        l.own += s;
                        l.n += 1;
                    }
                }
                if d.NextEntryOffset == 0 { break; }
                p = p.add(d.NextEntryOffset as usize);
            }
        }
        let _ = CloseHandle(h);
    }
    Some(l)
}

impl Tree {
    fn alloc(&mut self, name: Box<str>, parent: u32, frn: u64, hidden: bool) -> u32 {
        let d = Dir { name, parent, frn, own: 0, total: 0, files: Box::default(), kids: vec![], n: 0, pend: 1, state: WAIT, hidden };
        let i = match self.free.pop() { Some(i) => { self.dirs[i as usize] = d; i } None => { self.dirs.push(d); self.dirs.len() as u32 - 1 } };
        if frn != 0 { self.frn.insert(frn, i); }
        i
    }
    fn kill(&mut self, i: u32) {
        let mut st = vec![i];
        while let Some(i) = st.pop() {
            let d = &mut self.dirs[i as usize];
            if d.state == DEAD { continue; }
            st.append(&mut d.kids);
            self.nfiles -= d.n as u64;
            let f = d.frn;
            *d = Dir { name: Box::default(), parent: NONE, frn: 0, own: 0, total: 0, files: Box::default(), kids: vec![], n: 0, pend: 0, state: DEAD, hidden: false };
            if self.frn.get(&f) == Some(&i) { self.frn.remove(&f); }
            self.free.push(i);
        }
    }
    fn up(&mut self, mut i: u32, size: i64, pend: i32) {
        while i != NONE { let d = &mut self.dirs[i as usize]; d.total = d.total.wrapping_add_signed(size); d.pend = d.pend.wrapping_add_signed(pend); i = d.parent; }
    }
    fn path(&self, root: &str, i: u32) -> String {
        let mut v = vec![];
        let mut k = i;
        while k != NONE && self.dirs[k as usize].parent != NONE { v.push(&*self.dirs[k as usize].name); k = self.dirs[k as usize].parent; }
        let mut s = root.to_string();
        for n in v.iter().rev() { s = join(&s, n); }
        s
    }
    /// Записывает содержимое папки; возвращает новые подпапки, которые ещё предстоит обойти.
    fn commit(&mut self, i: u32, l: Option<List>) -> Vec<u32> {
        let mut new = vec![];
        if self.dirs[i as usize].state == DEAD { return new; }
        let Some(l) = l else {
            let (p, t, n) = { let d = &self.dirs[i as usize]; (d.parent, d.total, d.pend) };
            if p == NONE { return new; }
            self.up(p, -(t as i64), -(n as i32));
            self.dirs[p as usize].kids.retain(|k| *k != i);
            self.kill(i);
            return new;
        };
        let old = std::mem::take(&mut self.dirs[i as usize].kids);
        let mut have: HashMap<(u64, Box<str>), u32> = old.iter().map(|k| { let d = &self.dirs[*k as usize]; ((d.frn, d.name.clone()), *k) }).collect();
        let mut kids = Vec::with_capacity(l.subs.len());
        for (name, frn, hidden) in l.subs {
            if have.is_empty() { let k = self.alloc(name, i, frn, hidden); new.push(k); kids.push(k); continue; }
            let key = (frn, name);
            match have.remove(&key) { Some(k) => { self.dirs[k as usize].hidden = hidden; kids.push(k) } None => { let k = self.alloc(key.1, i, frn, hidden); new.push(k); kids.push(k); } }
        }
        let (mut size, mut pend) = (0i64, new.len() as i32);
        for k in have.into_values() { size -= self.dirs[k as usize].total as i64; pend -= self.dirs[k as usize].pend as i32; self.kill(k); }
        let d = &mut self.dirs[i as usize];
        size += l.own as i64 - d.own as i64;
        if d.state == WAIT { pend -= 1; }
        self.nfiles = self.nfiles + l.n as u64 - d.n as u64;
        d.own = l.own; d.n = l.n; d.files = l.files.into(); d.kids = kids;
        d.state = if l.deny { DENY } else { DONE };
        self.up(i, size, pend);
        new
    }
    fn find(&self, root: &str, path: &str) -> Option<u32> {
        let (r, p) = (norm(root), norm(path));
        let rest = p.get(r.len()..).filter(|_| p.is_char_boundary(r.len()) && p[..r.len()].eq_ignore_ascii_case(&r))?;
        if !rest.is_empty() && !rest.starts_with('\\') && !r.ends_with('\\') { return None; }
        let mut i = 0;
        for s in rest.split('\\').filter(|s| !s.is_empty()) {
            let d = &self.dirs[i as usize];
            i = d.kids.iter().copied().find(|k| self.dirs[*k as usize].name.eq_ignore_ascii_case(s)).or_else(|| { let s = s.to_lowercase(); d.kids.iter().copied().find(|k| self.dirs[*k as usize].name.to_lowercase() == s) })?;
        }
        Some(i)
    }
    fn within(&self, mut i: u32, top: u32) -> bool { loop { if i == top { return true; } if i == NONE { return false; } i = self.dirs[i as usize].parent; } }
}

#[derive(Default)]
struct Q { hot: Vec<u32>, cold: Vec<u32>, busy: usize, focus: String }
pub struct Vol { pub root: String, tree: RwLock<Tree>, q: Mutex<Q>, cv: Condvar, ntfs: bool, file: Option<String>, usn: AtomicU64, jid: AtomicU64, saved: AtomicU64, stop: AtomicBool, watch: AtomicBool, pub ready: AtomicBool, ver: AtomicU32, tell: Tell }
pub type Tell = Arc<Mutex<Vec<(isize, u32)>>>;
/// Вес папки: байты, досчитана ли до конца, закрыта ли для нас.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sz { pub size: u64, pub done: bool, pub deny: bool }

impl Vol {
    pub fn new(root: &str, file: Option<String>, tell: Tell) -> Arc<Vol> {
        let mut t = Tree::default();
        t.alloc(Box::default(), NONE, 0, false);
        let mut fs = [0u16; 16];
        unsafe { let _ = GetVolumeInformationW(PCWSTR(w(&root[..3.min(root.len())]).as_ptr()), None, None, None, None, Some(&mut fs)); }
        Arc::new(Vol { root: norm(root), tree: RwLock::new(t), q: Mutex::default(), cv: Condvar::new(), ntfs: wingfx::from_w(&fs) == "NTFS", file, usn: AtomicU64::new(0), jid: AtomicU64::new(0), saved: AtomicU64::new(0), stop: AtomicBool::new(false), watch: AtomicBool::new(true), ready: AtomicBool::new(false), ver: AtomicU32::new(0), tell })
    }
    fn notify(&self) { self.ver.fetch_add(1, Relaxed); for (h, m) in self.tell.lock().unwrap().iter() { unsafe { let _ = PostMessageW(Some(HWND(*h as _)), *m, WPARAM(0), LPARAM(0)); } } }
    pub fn version(&self) -> u32 { self.ver.load(Relaxed) }
    pub fn files(&self) -> Option<(u64, bool)> { self.tree.try_read().ok().map(|t| (t.nfiles, t.dirs[0].pend == 0)) }
    /// Веса подпапок. `None` — индекс как раз обновляется, спросите позже.
    pub fn kids(&self, dir: &str, mut f: impl FnMut(&str, Sz)) -> Option<bool> {
        let t = self.tree.try_read().ok()?;
        let Some(i) = t.find(&self.root, dir) else { return Some(false) };
        for k in &t.dirs[i as usize].kids { let d = &t.dirs[*k as usize]; f(&d.name, Sz { size: d.total, done: d.pend == 0, deny: d.state == DENY }); }
        Some(true)
    }
    #[cfg(test)] pub fn size(&self, path: &str) -> Option<Sz> {
        let t = self.tree.try_read().ok()?;
        let d = &t.dirs[t.find(&self.root, path)? as usize];
        Some(Sz { size: d.total, done: d.pend == 0, deny: d.state == DENY })
    }
    /// Эту папку сейчас смотрят: считать её раньше остальных.
    pub fn focus(&self, path: &str) {
        { let mut q = self.q.lock().unwrap(); if q.focus == path { return; } q.focus = path.into(); if q.cold.is_empty() && q.hot.is_empty() { return; } }
        let t = self.tree.read().unwrap();
        // Папка могла ещё не попасть в индекс — тогда берём ближайшую известную над ней.
        let mut p = path.to_string();
        let i = loop { if let Some(i) = t.find(&self.root, &p) { break i; } match crate::model::parent(&p) { Some(x) => p = x, None => return } };
        let mut q = self.q.lock().unwrap();
        let all: Vec<u32> = { let q = &mut *q; q.cold.drain(..).chain(q.hot.drain(..)).collect() };
        let (h, c) = all.into_iter().partition(|k| t.within(*k, i) || t.within(i, *k));
        q.hot = h; q.cold = c;
    }
    fn is_hot(&self, t: &Tree, i: u32, focus: &str) -> bool { if focus.is_empty() { return false; } let p = t.path(&self.root, i); crate::model::under(&p, focus) || crate::model::under(focus, &p) }
    fn push(&self, v: Vec<u32>, hot: bool) { if v.is_empty() { return; } let mut q = self.q.lock().unwrap(); if hot { q.hot.extend(v) } else { q.cold.extend(v) } drop(q); self.cv.notify_all(); }
    fn worker(&self, last: &Mutex<Instant>) {
        unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); }
        let mut buf = vec![0u64; 16384];
        loop {
            let (i, focus) = {
                let mut q = self.q.lock().unwrap();
                loop {
                    if self.stop.load(Relaxed) { return; }
                    if let Some(i) = q.hot.pop().or_else(|| q.cold.pop()) { q.busy += 1; break (i, q.focus.clone()); }
                    if q.busy == 0 { drop(q); self.cv.notify_all(); return; }
                    q = self.cv.wait_timeout(q, Duration::from_millis(50)).unwrap().0;
                }
            };
            let p = { let t = self.tree.read().unwrap(); (t.dirs[i as usize].state != DEAD).then(|| t.path(&self.root, i)) };
            if let Some(p) = p {
                let l = list(&p, &mut buf);
                let mut t = self.tree.write().unwrap();
                let new = t.commit(i, l);
                let hot = new.first().is_some_and(|n| self.is_hot(&t, *n, &focus));
                drop(t);
                // Точка сохранности: сначала новая работа, потом «я свободен».
                self.push(new, hot);
            }
            self.q.lock().unwrap().busy -= 1;
            if let Ok(mut l) = last.try_lock() { if l.elapsed() > Duration::from_millis(300) { *l = Instant::now(); self.notify(); } }
        }
    }
    /// Обходит всё, что стоит в очереди.
    fn drain(&self) {
        let n = { let q = self.q.lock().unwrap(); q.hot.len() + q.cold.len() };
        if n == 0 { return; }
        let last = Mutex::new(Instant::now());
        let k = if n < 8 && self.ready.load(Relaxed) { 1 } else { std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 12) };
        std::thread::scope(|s| for _ in 0..k { s.spawn(|| self.worker(&last)); });
    }
    fn journal(&self) -> Option<(u64, u64, u64)> {
        if !self.ntfs || self.root.len() != 3 { return None; }
        let h = open(&self.root, FILE_TRAVERSE.0).ok()?;
        let mut q = USN_JOURNAL_DATA_V0::default();
        let mut n = 0;
        let r = unsafe { DeviceIoControl(h, FSCTL_QUERY_USN_JOURNAL, None, 0, Some(&mut q as *mut _ as _), size_of::<USN_JOURNAL_DATA_V0>() as u32, Some(&mut n), None) };
        unsafe { let _ = CloseHandle(h); }
        r.ok()?;
        Some((q.UsnJournalID, q.NextUsn as u64, q.FirstUsn as u64))
    }
    /// Папки, изменившиеся с прошлого раза. `None` — журнал уже перезаписан, нужен полный обход.
    fn changes(&self) -> Option<HashSet<u64>> {
        let (jid, next, first) = self.journal()?;
        let from = self.usn.load(Relaxed);
        if jid != self.jid.load(Relaxed) || from < first { return None; }
        let mut out = HashSet::new();
        if next == from { return Some(out); }
        let h = open(&self.root, FILE_TRAVERSE.0).ok()?;
        let mask = USN_REASON_DATA_EXTEND | USN_REASON_DATA_TRUNCATION | USN_REASON_FILE_CREATE | USN_REASON_FILE_DELETE | USN_REASON_RENAME_NEW_NAME | USN_REASON_RENAME_OLD_NAME | USN_REASON_HARD_LINK_CHANGE | USN_REASON_REPARSE_POINT_CHANGE;
        let mut rd = READ_USN_JOURNAL_DATA_V0 { StartUsn: from as i64, ReasonMask: mask, UsnJournalID: jid, ..Default::default() };
        let mut b = vec![0u64; 8192];
        let ok = loop {
            let mut n = 0u32;
            // FSCTL_READ_UNPRIVILEGED_USN_JOURNAL
            if unsafe { DeviceIoControl(h, 0x903AB, Some(&rd as *const _ as _), size_of_val(&rd) as u32, Some(b.as_mut_ptr() as _), 65536, Some(&mut n), None) }.is_err() { break false; }
            let base = b.as_ptr() as *const u8;
            let mut o = 8usize;
            while o + size_of::<USN_RECORD_V2>() <= n as usize + 8 {
                let u = unsafe { &*(base.add(o) as *const USN_RECORD_V2) };
                if u.RecordLength == 0 { break; }
                if u.MajorVersion == 2 { out.insert(u.ParentFileReferenceNumber); }
                o += u.RecordLength as usize;
                if o >= n as usize { break; }
            }
            let nx = b[0] as i64;
            if nx <= rd.StartUsn || n <= 8 { rd.StartUsn = rd.StartUsn.max(nx); break true; }
            rd.StartUsn = nx;
            if nx as u64 >= next { break true; }
        };
        unsafe { let _ = CloseHandle(h); }
        if !ok { return None; }
        self.usn.store((rd.StartUsn as u64).max(from), Relaxed);
        Some(out)
    }
    fn full(&self) {
        if let Some((j, n, _)) = self.journal() { self.jid.store(j, Relaxed); self.usn.store(n, Relaxed); }
        { let mut t = self.tree.write().unwrap(); *t = Tree::default(); t.alloc(Box::default(), NONE, root_frn(&self.root), false); }
        { let mut q = self.q.lock().unwrap(); q.hot.clear(); q.cold.clear(); }
        self.push(vec![0], false);
        self.drain();
    }
    /// Помечает папку изменившейся (для дисков без журнала).
    pub fn touch(&self, dir: &str) {
        if self.ntfs { self.cv.notify_all(); return; }
        if !self.ready.load(Relaxed) { return; }
        if let Some(i) = self.tree.read().ok().and_then(|t| t.find(&self.root, dir)) { self.push(vec![i], true); }
    }
    pub fn run(self: &Arc<Vol>) {
        let v = self.clone();
        std::thread::spawn(move || {
            let mut fresh = !v.load();
            if !fresh { v.ready.store(true, Relaxed); v.notify(); match v.changes() { Some(c) => { v.queue(c); v.drain(); } None => { v.ready.store(false, Relaxed); fresh = true; } } }
            if fresh { v.full(); if v.stop.load(Relaxed) { return; } v.ready.store(true, Relaxed); v.save(); }
            v.notify();
            loop {
                {
                    let q = v.q.lock().unwrap();
                    if q.hot.is_empty() && q.cold.is_empty() && !v.stop.load(Relaxed) { let _ = v.cv.wait_timeout(q, Duration::from_millis(if v.watch.load(Relaxed) { 2000 } else { 20_000 })).unwrap(); }
                }
                if v.stop.load(Relaxed) { return; }
                if v.ntfs && v.root.len() == 3 { match v.changes() { Some(c) => v.queue(c), None => v.full() } }
                let any = { let q = v.q.lock().unwrap(); !q.hot.is_empty() || !q.cold.is_empty() };
                if any { v.drain(); v.notify(); }
            }
        });
    }
    fn queue(&self, c: HashSet<u64>) {
        let ids: Vec<u32> = { let t = self.tree.read().unwrap(); c.iter().filter_map(|f| t.frn.get(f).copied()).collect() };
        self.push(ids, false);
    }
    /// Окно видно — следим каждые две секунды, свёрнуто — изредка.
    pub fn watch(&self, on: bool) { if self.watch.swap(on, Relaxed) != on && on { self.cv.notify_all(); } }
    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
        self.cv.notify_all();
        // Сохраняем, только когда журнал ушёл далеко: иначе следующий запуск и так быстро догонит.
        if self.ready.load(Relaxed) && self.usn.load(Relaxed).saturating_sub(self.saved.load(Relaxed)) > 8 << 20 { self.save(); }
    }

    fn save(&self) {
        let Some(f) = &self.file else { return };
        if !self.ntfs { return; }
        let t = self.tree.read().unwrap();
        if t.dirs[0].pend != 0 { return; }
        let usn = self.usn.load(Relaxed);
        let mut b = Vec::with_capacity(32 << 20);
        b.extend_from_slice(MAGIC);
        for n in [self.jid.load(Relaxed), usn, serial(&self.root), t.nfiles] { b.extend_from_slice(&n.to_le_bytes()); }
        // Порядок «родитель раньше детей» даёт ссылку на родителя одним числом.
        let mut order = vec![0u32];
        let mut k = 0;
        while k < order.len() { order.extend_from_slice(&t.dirs[order[k] as usize].kids); k += 1; }
        let mut no = vec![0u32; t.dirs.len()];
        for (n, i) in order.iter().enumerate() { no[*i as usize] = n as u32; }
        put(&mut b, order.len() as u64);
        for i in &order {
            let d = &t.dirs[*i as usize];
            put(&mut b, if d.parent == NONE { 0 } else { no[d.parent as usize] as u64 });
            b.extend_from_slice(&d.frn.to_le_bytes());
            b.push(d.state | (d.hidden as u8) << 4);
            for n in [d.own, d.n as u64, d.name.len() as u64, d.files.len() as u64] { put(&mut b, n); }
            b.extend_from_slice(d.name.as_bytes());
            b.extend_from_slice(&d.files);
        }
        drop(t);
        let s = sum(&b);
        b.extend_from_slice(&s.to_le_bytes());
        if let Some(p) = crate::model::parent(f) { let _ = std::fs::create_dir_all(p); }
        let tmp = format!("{f}.tmp");
        if std::fs::write(&tmp, &b).is_ok() && std::fs::rename(&tmp, f).is_ok() { self.saved.store(usn, Relaxed); }
    }
    fn load(&self) -> bool {
        let Some(b) = self.file.as_ref().and_then(|f| std::fs::read(f).ok()) else { return false };
        if b.len() < 64 || &b[..8] != MAGIC { return false; }
        let (b, s) = b.split_at(b.len() - 8);
        if sum(b).to_le_bytes() != s { return false; }
        let u = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
        if u(24) != serial(&self.root) { return false; }
        let mut i = 40;
        let n = get(b, &mut i) as usize;
        if n == 0 || n > b.len() { return false; }
        let mut t = Tree { nfiles: u(32), ..Default::default() };
        t.dirs.reserve(n);
        t.frn.reserve(n);
        for k in 0..n {
            let p = get(b, &mut i) as u32;
            if i + 9 > b.len() || k > 0 && p as usize >= k { return false; }
            let (frn, st) = (u(i), b[i + 8]);
            i += 9;
            let own = get(b, &mut i);
            let cnt = get(b, &mut i) as u32;
            let nl = get(b, &mut i) as usize;
            let fl = get(b, &mut i) as usize;
            if nl > b.len() || fl > b.len() || i + nl + fl > b.len() { return false; }
            let Ok(name) = std::str::from_utf8(&b[i..i + nl]) else { return false };
            t.dirs.push(Dir { name: name.into(), parent: if k == 0 { NONE } else { p }, frn, own, total: own, files: b[i + nl..i + nl + fl].into(), kids: vec![], n: cnt, pend: 0, state: st & 15, hidden: st & 16 != 0 });
            i += nl + fl;
            if k > 0 { t.dirs[p as usize].kids.push(k as u32); }
            if frn != 0 { t.frn.insert(frn, k as u32); }
        }
        for k in (1..n).rev() { let (s, p) = (t.dirs[k].total, t.dirs[k].parent); t.dirs[p as usize].total += s; }
        for d in &mut t.dirs { d.kids.shrink_to_fit(); }
        self.jid.store(u(8), Relaxed);
        self.usn.store(u(16), Relaxed);
        self.saved.store(u(16), Relaxed);
        *self.tree.write().unwrap() = t;
        true
    }
}
const MAGIC: &[u8; 8] = b"RWINDEX2";
fn sum(b: &[u8]) -> u64 { b.chunks(8).fold(0xcbf29ce484222325, |h, c| { let mut x = [0; 8]; x[..c.len()].copy_from_slice(c); (h ^ u64::from_le_bytes(x)).wrapping_mul(0x9E3779B97F4A7C15).rotate_left(29) }) }
fn serial(root: &str) -> u64 { let mut s = 0; unsafe { let _ = GetVolumeInformationW(PCWSTR(w(&root[..3.min(root.len())]).as_ptr()), None, Some(&mut s), None, None, None); } s as u64 }
fn root_frn(root: &str) -> u64 {
    let Ok(h) = open(root, FILE_TRAVERSE.0) else { return 0 };
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { let _ = GetFileInformationByHandle(h, &mut i); let _ = CloseHandle(h); }
    (i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64
}

// ---------- Поиск ----------

/// Имя для сравнения: строчные буквы, «ё» как «е». Быстрые пути для латиницы и кириллицы.
fn fold(s: &[u8], o: &mut Vec<u8>) {
    o.clear();
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if c < 128 { o.push(c.to_ascii_lowercase()); i += 1; continue; }
        let d = s.get(i + 1).copied().unwrap_or(0);
        match (c, d) {
            (0xD0, 0x90..=0x9F) => { o.extend([0xD0, d + 0x20]); i += 2; }
            (0xD0, 0xA0..=0xAF) => { o.extend([0xD1, d - 0x20]); i += 2; }
            (0xD0, 0x81) | (0xD1, 0x91) => { o.extend([0xD0, 0xB5]); i += 2; }
            (0xD0, 0xB0..=0xBF) | (0xD1, 0x80..=0x8F) => { o.extend([c, d]); i += 2; }
            _ => {
                let n = if c >= 0xF0 { 4 } else if c >= 0xE0 { 3 } else { 2 };
                let e = (i + n).min(s.len());
                if let Ok(t) = std::str::from_utf8(&s[i..e]) { for ch in t.chars().flat_map(char::to_lowercase) { o.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes()); } }
                i = e;
            }
        }
    }
}
pub fn folded(s: &str) -> String { let mut v = vec![]; fold(s.as_bytes(), &mut v); String::from_utf8(v).unwrap_or_default() }
fn sepr(c: u8) -> bool { matches!(c, b' ' | b'-' | b'_' | b'.' | b'(' | b')' | b'[' | b']' | b'+' | b',' | b'\'') }
fn squeeze(s: &[u8], o: &mut Vec<u8>) { o.clear(); o.extend(s.iter().filter(|c| !sepr(**c))); }
fn pos(h: &[u8], n: &[u8]) -> Option<usize> {
    if n.is_empty() { return Some(0); }
    if h.len() < n.len() { return None; }
    (0..=h.len() - n.len()).find(|&i| h[i] == n[0] && &h[i..i + n.len()] == n)
}
/// Есть ли в `h` место, похожее на `p` с точностью до `k` ошибок (алгоритм Ву — Манбера).
fn near(h: &str, p: &[char], k: usize) -> bool {
    let m = p.len().min(63);
    let mut r = [0u64; 4];
    for (j, x) in r.iter_mut().enumerate().take(k + 1) { *x = (1 << j) - 1; }
    for c in h.chars() {
        let mut mask = 0u64;
        for (i, q) in p[..m].iter().enumerate() { if *q == c { mask |= 1 << i; } }
        let mut prev = r[0];
        r[0] = (r[0] << 1 | 1) & mask;
        for j in 1..=k { let t = r[j]; r[j] = (t << 1 | 1) & mask | prev | prev << 1 | r[j - 1] << 1 | 1; prev = t; }
        if r[k] >> (m - 1) & 1 == 1 { return true; }
    }
    false
}
/// Тот же набор клавиш в другой раскладке: «фыекфд» → «meteor».
pub fn relayout(s: &str) -> Option<String> {
    const E: &str = "`qwertyuiop[]asdfghjkl;'zxcvbnm,.";
    const R: &str = "ёйцукенгшщзхъфывапролджэячсмитьбю";
    let ru = s.chars().any(|c| ('а'..='я').contains(&c));
    let (a, b): (Vec<char>, Vec<char>) = if ru { (R.chars().collect(), E.chars().collect()) } else { (E.chars().collect(), R.chars().collect()) };
    let o: String = s.chars().map(|c| a.iter().position(|x| *x == c).map_or(c, |i| b[i])).collect();
    (o != s).then_some(o)
}
#[derive(Clone)]
pub struct Query { words: Vec<Vec<u8>>, tight: Vec<u8>, mask: Option<String>, fuzzy: Option<(Vec<char>, usize)> }
impl Query {
    pub fn new(s: &str) -> Option<Query> {
        let s = folded(s.trim().trim_matches('"'));
        if s.is_empty() { return None; }
        let mask = s.contains(['*', '?']).then(|| s.clone());
        let mut tight = vec![];
        squeeze(s.as_bytes(), &mut tight);
        Some(Query { words: s.split_whitespace().map(|w| w.as_bytes().to_vec()).collect(), tight, mask, fuzzy: None })
    }
    /// Та же строка, но с опечатками; для коротких слов бессмысленно.
    pub fn fuzzy(s: &str) -> Option<Query> {
        let mut q = Query::new(s)?;
        let p: Vec<char> = String::from_utf8_lossy(&q.tight).chars().collect();
        if q.mask.is_some() || p.len() < 5 { return None; }
        let k = if p.len() >= 9 { 2 } else { 1 };
        q.fuzzy = Some((p, k));
        Some(q)
    }
    /// Чем меньше, тем лучше; `None` — не подходит. `up` проверяет слово в именах папок выше.
    fn score(&self, n: &[u8], t: &mut Vec<u8>, up: &mut dyn FnMut(&[u8]) -> bool) -> Option<u32> {
        if let Some(m) = &self.mask { return crate::model::matches(std::str::from_utf8(n).ok()?, m).then_some(3); }
        if let Some((p, k)) = &self.fuzzy { squeeze(n, t); return near(std::str::from_utf8(t).ok()?, p, *k).then_some(6); }
        let w0 = &self.words[0];
        let all = |n: &[u8]| self.words.iter().all(|w| pos(n, w).is_some());
        if all(n) {
            let at = pos(n, w0).unwrap();
            let stem = n.iter().rposition(|c| *c == b'.').filter(|i| *i > 0).unwrap_or(n.len());
            let one = self.words.len() == 1;
            return Some(if one && at == 0 && (w0.len() == stem || w0.len() == n.len()) { 0 } else if at == 0 { 1 } else if sepr(n[at - 1]) { 2 } else { 3 });
        }
        if self.tight.len() >= 3 { squeeze(n, t); if let Some(i) = pos(t, &self.tight) { return Some(if i == 0 { 2 } else { 4 }); } }
        // Часть слов — в имени, остальные — в пути: «steam exe», «проект отчёт».
        if self.words.len() > 1 && self.words.iter().any(|w| pos(n, w).is_some()) && self.words.iter().all(|w| pos(n, w).is_some() || up(w)) { return Some(5); }
        None
    }
}
pub struct Found { pub path: String, pub size: u64, pub dir: bool, pub hidden: bool, pub near: bool, score: u32 }
impl Vol {
    /// Лучшие `limit` совпадений и общее их число. Сначала — из папки `scope`.
    pub fn search(&self, q: &Query, scope: &str, limit: usize, hidden: bool, stop: &AtomicBool) -> (Vec<Found>, usize) {
        let t = self.tree.read().unwrap();
        let t = &*t;
        let sc = if scope.is_empty() { None } else { t.find(&self.root, scope) };
        let n = t.dirs.len();
        let th = std::thread::available_parallelism().map_or(4, |n| n.get()).min(12);
        let next = AtomicU32::new(0);
        const STEP: usize = 2048;
        let mut all: Vec<(u32, u32, u32)> = vec![];
        let mut total = 0;
        std::thread::scope(|s| {
            let hs: Vec<_> = (0..th).map(|_| s.spawn(|| {
                let (mut v, mut a, mut b, mut c, mut cnt) = (vec![], vec![], vec![], vec![], 0usize);
                loop {
                    let i = next.fetch_add(STEP as u32, Relaxed) as usize;
                    if i >= n || stop.load(Relaxed) { break; }
                    for i in i..(i + STEP).min(n) {
                        let d = &t.dirs[i];
                        if d.state == DEAD { continue; }
                        let mut info: Option<(bool, u32)> = None;
                        let mut up = |w: &[u8], from: u32| { let mut k = from; while k != NONE { let d = &t.dirs[k as usize]; fold(d.name.as_bytes(), &mut c); if pos(&c, w).is_some() { return true; } k = d.parent; } false };
                        let mut add = |sc0: u32, at: u32, len: usize, top: bool| {
                            // Сведения о папке нужны, только если в ней что-то нашлось.
                            let (hid, pen) = *info.get_or_insert_with(|| t.place(i as u32, sc));
                            if hid && !hidden { return; }
                            cnt += 1;
                            v.push((pen + sc0 * 512 + if top { 0 } else { 256 } + len.min(255) as u32, i as u32, at));
                        };
                        if d.parent != NONE && (hidden || !d.hidden) {
                            fold(d.name.as_bytes(), &mut a);
                            if let Some(s) = q.score(&a, &mut b, &mut |w| up(w, d.parent)) { add(s, NONE, a.len(), true); }
                        }
                        for f in files(&d.files) {
                            if f.hidden && !hidden { continue; }
                            fold(f.name, &mut a);
                            if let Some(s) = q.score(&a, &mut b, &mut |w| up(w, i as u32)) { add(s, f.at, a.len(), a.ends_with(b".exe") || a.ends_with(b".lnk")); }
                        }
                    }
                    if v.len() > limit * 4 { v.select_nth_unstable(limit); v.truncate(limit); }
                }
                (v, cnt)
            })).collect();
            for h in hs { let (v, c) = h.join().unwrap(); all.extend(v); total += c; }
        });
        all.sort_unstable();
        all.truncate(limit);
        let out = all.into_iter().map(|(score, i, at)| {
            let d = &t.dirs[i as usize];
            let p = t.path(&self.root, i);
            if at == NONE { Found { path: p, size: d.total, dir: true, hidden: d.hidden, near: score < FAR, score } }
            else { let f = files(&d.files[at as usize..]).next().unwrap(); Found { path: join(&p, std::str::from_utf8(f.name).unwrap_or("")), size: f.size, dir: f.link, hidden: f.hidden, near: score < FAR, score } }
        }).collect();
        (out, total)
    }
}
const FAR: u32 = 1 << 20;
impl Tree {
    /// Скрыта ли папка (или та, что над ней) и штраф: чужие места ниже своих, служебные — ещё ниже.
    fn place(&self, i: u32, sc: Option<u32>) -> (bool, u32) {
        let (mut k, mut hid, mut near, mut junk) = (i, false, sc.is_none(), false);
        while k != NONE {
            let d = &self.dirs[k as usize];
            if Some(k) == sc { near = true; }
            // Скрытость корня диска ничего не значит.
            if d.parent != NONE {
                hid |= d.hidden;
                let n = &*d.name;
                junk |= ["WinSxS", "servicing", "$Recycle.Bin", "Temp", "Prefetch", "Installer", "assembly", "SoftwareDistribution", "node_modules", "Cache", "INetCache"].iter().any(|x| n.eq_ignore_ascii_case(x));
            }
            k = d.parent;
        }
        (hid, if near { 0 } else { FAR } + if junk { 1 << 16 } else { 0 })
    }
}
/// Ищет по нескольким дискам сразу; если точных совпадений нет — в другой раскладке, затем с опечатками.
pub fn find(vols: &[Arc<Vol>], text: &str, scope: &str, limit: usize, hidden: bool, stop: &AtomicBool) -> (Vec<Found>, usize, u8) {
    let one = |q: &Query| {
        let (mut v, mut n) = (vec![], 0);
        for x in vols { let (a, c) = x.search(q, scope, limit, hidden, stop); v.extend(a); n += c; }
        if !scope.is_empty() { let own = vols.iter().any(|x| crate::model::under(scope, &x.root)); if !own { for f in &mut v { f.near = false; } } }
        v.sort_by(|a, b| b.near.cmp(&a.near).then(a.score.cmp(&b.score)).then_with(|| a.path.cmp(&b.path)));
        v.truncate(limit);
        (v, n)
    };
    let Some(q) = Query::new(text) else { return (vec![], 0, 0) };
    let (v, n) = one(&q);
    if n > 0 || stop.load(Relaxed) { return (v, n, 0); }
    let alt = relayout(&folded(text));
    if let Some(q) = alt.as_deref().and_then(Query::new) { let (v, n) = one(&q); if n > 0 { return (v, n, 1); } }
    if let Some(q) = Query::fuzzy(text) { let (v, n) = one(&q); if n > 0 { return (v, n, 2); } }
    (vec![], 0, 0)
}
/// Все индексы программы.
#[derive(Default)]
pub struct Index { pub vols: Vec<Arc<Vol>>, pub tell: Tell, home: String }
impl Index {
    pub fn new(home: &str) -> Index { Index { home: home.into(), ..Default::default() } }
    /// Запускает индексы всех постоянных дисков.
    pub fn start(&mut self) {
        let m = unsafe { GetLogicalDrives() };
        for i in 0..26 { if m >> i & 1 == 1 { let r = format!("{}:\\", (b'A' + i as u8) as char); if unsafe { GetDriveTypeW(PCWSTR(w(&r).as_ptr())) } == 3 { self.add(&r, true); } } }
    }
    fn add(&mut self, root: &str, keep: bool) {
        let f = keep.then(|| format!("{}\\index-{}.bin", self.home, &root[..1]));
        let v = Vol::new(root, f, self.tell.clone());
        v.run();
        self.vols.push(v);
    }
    /// Индекс диска, на котором лежит путь. Флешку начинаем считать, когда на неё зашли.
    pub fn of(&mut self, path: &str) -> Option<Arc<Vol>> {
        if path.as_bytes().get(1) != Some(&b':') { return None; }
        let r = path[..1].to_uppercase() + ":\\";
        if let Some(v) = self.vols.iter().find(|v| v.root == r) { return Some(v.clone()); }
        if unsafe { GetDriveTypeW(PCWSTR(w(&r).as_ptr())) } != 2 { return None; }
        self.add(&r, false);
        self.vols.last().cloned()
    }
    pub fn stop(&self) { for v in &self.vols { v.stop(); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tmp(n: &str) -> String { let p = std::env::temp_dir().join(format!("rwidx-{}-{n}", std::process::id())); let _ = std::fs::remove_dir_all(&p); std::fs::create_dir_all(&p).unwrap(); p.to_str().unwrap().into() }
    fn wr(p: &str, n: usize) { std::fs::create_dir_all(crate::model::parent(p).unwrap()).unwrap(); std::fs::write(p, vec![1u8; n]).unwrap(); }
    fn vol(d: &str) -> Arc<Vol> { let v = Vol::new(d, Some(format!("{d}.bin")), Tell::default()); v.full(); v.ready.store(true, Relaxed); v }
    fn rescan(v: &Vol, d: &str) { let i = v.tree.read().unwrap().find(&v.root, d).unwrap(); v.push(vec![i], false); v.drain(); }
    fn names(v: &Arc<Vol>, q: &str, scope: &str) -> Vec<String> { find(&[v.clone()], q, scope, 100, true, &AtomicBool::new(false)).0.iter().map(|f| crate::model::leaf(&f.path).to_string()).collect() }
    #[test] fn weights_follow_changes() {
        let d = tmp("w");
        wr(&join(&d, r"a\1.bin"), 1000); wr(&join(&d, r"a\b\2.bin"), 500); wr(&join(&d, r"c\3.bin"), 7);
        let v = vol(&d);
        assert_eq!(v.size(&d), Some(Sz { size: 1507, done: true, deny: false }));
        assert_eq!(v.size(&join(&d, r"A\B")).unwrap().size, 500);
        wr(&join(&d, r"a\b\new\4.bin"), 40); rescan(&v, &join(&d, r"a\b"));
        assert_eq!((v.size(&d).unwrap().size, v.size(&join(&d, "a")).unwrap().size), (1547, 1540));
        std::fs::remove_dir_all(join(&d, "a")).unwrap(); rescan(&v, &d);
        assert_eq!(v.size(&d), Some(Sz { size: 7, done: true, deny: false })); assert!(v.size(&join(&d, "a")).is_none());
        assert_eq!(v.files(), Some((1, true)));
        // Папка исчезла между уведомлением и чтением.
        std::fs::remove_dir_all(join(&d, "c")).unwrap(); rescan(&v, &join(&d, "c")); assert_eq!(v.size(&d).unwrap().size, 0);
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn saved_and_loaded_the_same() {
        let d = tmp("s");
        wr(&join(&d, r"Игры\Meteor Sim\MeteorSim.exe"), 300); wr(&join(&d, "x.txt"), 5);
        let v = vol(&d); v.save();
        let f = format!("{d}.bin");
        if v.ntfs {
            let u = Vol::new(&d, Some(f.clone()), Tell::default()); assert!(u.load());
            assert_eq!(u.size(&d), v.size(&d)); assert_eq!(names(&u, "meteorsim", ""), names(&v, "meteorsim", "")); assert_eq!(u.files(), v.files());
            let mut b = std::fs::read(&f).unwrap(); let n = b.len() / 2; b[n] ^= 1; std::fs::write(&f, &b).unwrap();
            assert!(!Vol::new(&d, Some(f.clone()), Tell::default()).load());
            for cut in [0, 10, 70] { std::fs::write(&f, &b[..cut.min(b.len())]).unwrap(); assert!(!Vol::new(&d, Some(f.clone()), Tell::default()).load()); }
        }
        let _ = std::fs::remove_file(f); let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn search_finds_what_people_type() {
        let d = tmp("q");
        for p in [r"Games\Meteor Sim\MeteorSim.exe", r"Games\Meteor Sim\MeteorSim_Data\level0", r"Docs\Мой ОТЧЁТ 2024.docx", r"Docs\meteor-sim notes.txt", r"Temp\meteorsim.exe", r"Other\readme.md"] { wr(&join(&d, p), 3); }
        let v = vol(&d);
        let a = names(&v, "meteorsim", "");
        // Сам exe первым; копия из Temp — ниже него; «meteor-sim» и «Meteor Sim» тоже находятся.
        assert_eq!(a[0], "MeteorSim.exe"); assert!(a.contains(&"meteor-sim notes.txt".into()) && a.contains(&"Meteor Sim".into()) && a.contains(&"meteorsim.exe".into()));
        for q in ["METEOR SIM", "meteor sim.exe", "sim exe", "games meteorsim", "ьуеущкышь", "meteorsym", "metoersim"] { assert!(names(&v, q, "").contains(&"MeteorSim.exe".into()), "{q}: {:?}", names(&v, q, "")); }
        assert_eq!(names(&v, "отчет", ""), ["Мой ОТЧЁТ 2024.docx"]); assert_eq!(names(&v, "*.docx", "").len(), 1);
        assert!(names(&v, "qqqqqqqq", "").is_empty());
        // Своя папка впереди, остальной диск — следом.
        let f = find(&[v.clone()], "meteorsim", &join(&d, "Docs"), 100, true, &AtomicBool::new(false)).0;
        assert!(f[0].near && f[0].path.ends_with("notes.txt") && f[1..].iter().all(|x| !x.near) && f.len() > 3);
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn folding() { assert_eq!(folded("ЁЖ Ünïcode ПРИВЕТ яЯ"), "еж ünïcode привет яя"); assert_eq!(relayout("ьуеущк").as_deref(), Some("meteor")); assert_eq!(relayout("ghbdtn").as_deref(), Some("привет")); }
    /// Скорость поиска по готовому индексу диска C (путь к нему — в RUSTWIN_INDEX).
    #[test] #[ignore] fn typing_speed() {
        let t = Instant::now(); let u = Vol::new(r"C:\", Some(std::env::var("RUSTWIN_INDEX").unwrap()), Tell::default()); assert!(u.load()); println!("загрузка {:?}", t.elapsed());
        for q in ["a", "as", "ast", "astr", "meteorsim", "exe", "*.dll", "meteorzim", "notepad exe"] { let mut m = Duration::MAX; let mut n = 0; for _ in 0..5 { let t = Instant::now(); n = find(&[u.clone()], q, r"C:\", 3000, true, &AtomicBool::new(false)).1; m = m.min(t.elapsed()); } println!("«{q}» {m:?}: {n}"); }
    }
    #[test] #[ignore] fn whole_disk() {
        let t = Instant::now(); let v = Vol::new(r"C:\", Some(std::env::temp_dir().join("rwidx-c.bin").to_str().unwrap().into()), Tell::default()); v.full();
        let r = v.tree.read().unwrap(); println!("обход {:?}: файлов {}, папок {}, вес {}", t.elapsed(), r.nfiles, r.dirs.len(), crate::model::fsize(r.dirs[0].total)); drop(r);
        v.ready.store(true, Relaxed);
        let t = Instant::now(); v.save(); println!("запись {:?}, {} МБ", t.elapsed(), std::fs::metadata(v.file.as_ref().unwrap()).map_or(0, |m| m.len() >> 20));
        let u = Vol::new(r"C:\", v.file.clone(), Tell::default());
        let t = Instant::now(); assert!(u.load()); println!("загрузка {:?}", t.elapsed());
        let t = Instant::now(); let c = u.changes().unwrap(); let n = c.len(); u.queue(c); u.drain(); println!("догнать журнал {:?}, папок {n}", t.elapsed());
        // Новый файл должен появиться в индексе сам, через журнал.
        let d = tmp("live"); wr(&join(&d, r"deep\zzunikalno777.exe"), 12345); let c = u.changes().unwrap(); u.queue(c); u.drain();
        assert_eq!(names(&u, "zzunikalno777", ""), ["zzunikalno777.exe"]); assert_eq!(u.size(&d).unwrap().size, 12345); let _ = std::fs::remove_dir_all(&d);
        for q in ["meteorsim", "exe", "a", "notepad exe", "qzxwvkjqq", "*.dll"] { let t = Instant::now(); let f = find(&[u.clone()], q, "", 3000, true, &AtomicBool::new(false)); println!("«{q}» {:?}: {} всего, {:?}", t.elapsed(), f.1, f.0.iter().take(4).map(|x| &x.path).collect::<Vec<_>>()); }
        let _ = std::fs::remove_file(v.file.as_ref().unwrap());
    }
}
