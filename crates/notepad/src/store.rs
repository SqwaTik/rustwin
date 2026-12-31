//! Настройки и незакрытые вкладки: `%LOCALAPPDATA%\RustWin\notepad`.
use crate::buf::Buf;
use crate::file::*;
use crate::view::{Face, Top};
use std::path::{Path, PathBuf};

pub fn root() -> PathBuf { std::env::var_os("RUSTWIN_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("RustWin")).join("notepad") }
#[derive(Clone, PartialEq, Debug)]
pub struct Set { pub face: Face, pub wrap: bool, pub status: bool, pub theme: u32, pub tabs: bool, pub resume: bool, pub spell: bool, pub zoom: u32, pub recent: Vec<String>, pub pos: Option<(i32, i32, i32, i32, bool)> }
impl Default for Set { fn default() -> Set { Set { face: Face { family: "Consolas".into(), bold: false, italic: false, pt: 11.0 }, wrap: true, status: true, theme: 0, tabs: true, resume: true, spell: true, zoom: 100, recent: vec![], pos: None } } }
impl Set {
    pub fn load(d: &Path) -> Set {
        let mut s = Set::default();
        for l in std::fs::read_to_string(d.join("settings.txt")).unwrap_or_default().lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            let b = v == "1";
            match k {
                "font" => s.face.family = v.into(), "bold" => s.face.bold = b, "italic" => s.face.italic = b, "size" => s.face.pt = v.parse().unwrap_or(11.0f32).clamp(4.0, 200.0),
                "wrap" => s.wrap = b, "status" => s.status = b, "theme" => s.theme = v.parse().unwrap_or(0), "tabs" => s.tabs = b, "resume" => s.resume = b, "spell" => s.spell = b,
                "zoom" => s.zoom = v.parse().unwrap_or(100).clamp(10, 500), "recent" => s.recent.push(v.into()),
                "pos" => { let p: Vec<i32> = v.split(',').filter_map(|x| x.parse().ok()).collect(); if let [a, b, c, d, m] = p[..] { s.pos = Some((a, b, c, d, m != 0)); } }
                _ => {}
            }
        }
        s
    }
    pub fn save(&self, d: &Path) {
        let mut o = format!("font={}\nbold={}\nitalic={}\nsize={}\nwrap={}\nstatus={}\ntheme={}\ntabs={}\nresume={}\nspell={}\nzoom={}\n", self.face.family, self.face.bold as u8, self.face.italic as u8, self.face.pt, self.wrap as u8, self.status as u8, self.theme, self.tabs as u8, self.resume as u8, self.spell as u8, self.zoom);
        for r in &self.recent { o += &format!("recent={r}\n"); }
        if let Some(p) = self.pos { o += &format!("pos={},{},{},{},{}\n", p.0, p.1, p.2, p.3, p.4 as u8); }
        let _ = std::fs::create_dir_all(d);
        let _ = write(&d.join("settings.txt"), o.as_bytes());
    }
    pub fn used(&mut self, p: &Path) { let p = p.to_string_lossy().into_owned(); self.recent.retain(|r| !r.eq_ignore_ascii_case(&p)); self.recent.insert(0, p); self.recent.truncate(10); }
}
struct Op { at: usize, del: String, ins: String, was: (usize, usize), group: u32 }
pub struct Tab { pub id: u64, pub path: Option<PathBuf>, pub buf: Buf, pub anchor: usize, pub cur: usize, pub top: Top, pub x: f32, pub enc: Enc, pub eol: Eol, pub md: bool, undo: Vec<Op>, redo: Vec<Op>, group: u32, open: bool, clean: Option<usize>, pub rev: u64, pub kept: u64, pub time: Option<std::time::SystemTime> }
fn uid() -> u64 { static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0); std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64) + N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }
pub fn stamp(p: &Path) -> Option<std::time::SystemTime> { std::fs::metadata(p).ok()?.modified().ok() }
impl Tab {
    pub fn new() -> Tab { Tab { id: uid(), path: None, buf: Buf::new(String::new()), anchor: 0, cur: 0, top: Top::default(), x: 0.0, enc: Enc::Utf8, eol: Eol::Crlf, md: false, undo: vec![], redo: vec![], group: 0, open: false, clean: Some(0), rev: 1, kept: 1, time: None } }
    pub fn open(p: &Path) -> std::io::Result<Tab> {
        let m = std::fs::metadata(p)?;
        if m.len() > 1 << 30 { return Err(std::io::Error::other("Файл больше 1 ГБ")); }
        let (s, enc, eol) = decode(std::fs::read(p)?);
        Ok(Tab { path: Some(p.into()), buf: Buf::new(s), enc, eol, md: p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md")), time: stamp(p), ..Tab::new() })
    }
    pub fn dirty(&self) -> bool { self.clean != Some(self.undo.len()) }
    pub fn name(&mut self) -> String {
        if let Some(p) = &self.path { return p.file_name().unwrap_or_default().to_string_lossy().into(); }
        let l = self.buf.line(0); let l = l.trim();
        if l.is_empty() { "Без имени".into() } else { l.chars().take(40).collect() }
    }
    pub fn sel(&self) -> (usize, usize) { (self.cur.min(self.anchor), self.cur.max(self.anchor)) }
    fn put(&mut self, a: usize, b: usize, t: &str, group: u32) {
        let del = self.buf.text(a, b);
        if del.is_empty() && t.is_empty() { return; }
        if self.clean.is_some_and(|c| c > self.undo.len()) { self.clean = None; }
        self.redo.clear();
        self.undo.push(Op { at: a, del, ins: t.into(), was: (self.anchor, self.cur), group });
        self.buf.replace(a, b, t);
        self.rev += 1;
    }
    pub fn edit(&mut self, a: usize, b: usize, t: &str) { self.group += 1; self.open = false; self.put(a, b, t, self.group); self.cur = a + t.len(); self.anchor = self.cur; }
    /// Набор подряд отменяется целиком до пробела или перевода строки, как в Блокноте.
    pub fn typed(&mut self, t: &str) {
        let (a, b) = self.sel();
        let joined = self.open && a == b && t != "\n" && self.clean != Some(self.undo.len()) && self.undo.last().is_some_and(|o| o.at + o.ins.len() == a && !o.ins.ends_with([' ', '\n']));
        if joined { self.redo.clear(); self.undo.last_mut().unwrap().ins.push_str(t); self.buf.replace(a, b, t); self.rev += 1; } else { self.group += 1; self.put(a, b, t, self.group); }
        self.cur = a + t.len(); self.anchor = self.cur; self.open = true;
    }
    pub fn erase(&mut self, a: usize, b: usize) {
        let joined = self.open && self.clean != Some(self.undo.len()) && self.undo.last().is_some_and(|o| o.ins.is_empty() && (o.at == b || o.at == a));
        if joined && a != b { let d = self.buf.text(a, b); let o = self.undo.last_mut().unwrap(); if o.at == b { o.del.insert_str(0, &d); o.at = a; } else { o.del.push_str(&d); } self.redo.clear(); self.buf.replace(a, b, ""); self.rev += 1; }
        else { self.group += 1; self.put(a, b, "", self.group); }
        self.cur = a; self.anchor = a; self.open = true;
    }
    pub fn stop(&mut self) { self.open = false; }
    pub fn can(&self) -> (bool, bool) { (!self.undo.is_empty(), !self.redo.is_empty()) }
    pub fn undo(&mut self) -> bool {
        let Some(g) = self.undo.last().map(|o| o.group) else { return false };
        while self.undo.last().is_some_and(|o| o.group == g) { let o = self.undo.pop().unwrap(); self.buf.replace(o.at, o.at + o.ins.len(), &o.del); (self.anchor, self.cur) = o.was; self.redo.push(o); }
        self.rev += 1; self.open = false; true
    }
    pub fn redo(&mut self) -> bool {
        let Some(g) = self.redo.last().map(|o| o.group) else { return false };
        while self.redo.last().is_some_and(|o| o.group == g) { let o = self.redo.pop().unwrap(); self.buf.replace(o.at, o.at + o.del.len(), &o.ins); self.cur = o.at + o.ins.len(); self.anchor = self.cur; self.undo.push(o); }
        self.rev += 1; self.open = false; true
    }
    /// Пишет файл; `Ok(false)` — часть знаков в этой кодировке не сохранить, файл не тронут.
    pub fn save(&mut self, p: &Path, enc: Enc, lossy: bool) -> std::io::Result<bool> {
        let (b, ok) = encode(self.buf.all(), enc, self.eol);
        if !ok && !lossy { return Ok(false); }
        write(p, &b)?;
        self.path = Some(p.into()); self.enc = enc; self.clean = Some(self.undo.len()); self.open = false; self.time = stamp(p); self.rev += 1;
        Ok(true)
    }
    pub fn mark_dirty(&mut self) { self.clean = None; }
}
fn esc(s: &str) -> String { s.replace('\t', " ").replace('\n', " ") }
/// Пишет вкладки окна в его папку; тексты — только изменившиеся.
pub fn keep(d: &Path, tabs: &mut [Tab], cur: usize) -> std::io::Result<()> {
    std::fs::create_dir_all(d)?;
    let mut o = format!("{cur}\n");
    let mut live = vec![];
    for t in tabs.iter_mut() {
        let dirty = t.dirty() && (t.path.is_some() || t.buf.len() > 0);
        let f = format!("{}.txt", t.id);
        if dirty { if t.kept != t.rev || !d.join(&f).exists() { write(&d.join(&f), t.buf.all().as_bytes())?; t.kept = t.rev; } live.push(f); }
        o += &format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", t.id, dirty as u8, t.path.as_ref().map_or(String::new(), |p| esc(&p.to_string_lossy())), t.cur, t.anchor, t.top.i, t.enc.ix(), t.eol as u8, t.md as u8);
    }
    write(&d.join("tabs.txt"), o.as_bytes())?;
    for e in std::fs::read_dir(d)?.flatten() { let n = e.file_name().to_string_lossy().into_owned(); if n != "tabs.txt" && !live.contains(&n) { let _ = std::fs::remove_file(e.path()); } }
    Ok(())
}
/// Возвращает вкладки прошлых окон; `all` — и те, в которых нечего терять.
pub fn restore(root: &Path, all: bool) -> (Vec<Tab>, usize, Vec<PathBuf>) {
    let (mut v, mut cur, mut dirs) = (vec![], 0, vec![]);
    let mut ds: Vec<PathBuf> = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.join("tabs.txt").exists()).collect();
    ds.sort();
    for d in ds {
        let s = std::fs::read_to_string(d.join("tabs.txt")).unwrap_or_default();
        let mut it = s.lines();
        let c: usize = it.next().and_then(|c| c.parse().ok()).unwrap_or(0);
        let mut lost = false;
        for (k, l) in it.enumerate() {
            let f: Vec<&str> = l.split('\t').collect();
            let [id, dirty, path, a, b, top, enc, eol, md] = f[..] else { continue };
            let n = |s: &str| s.parse::<usize>().unwrap_or(0);
            let path = (!path.is_empty()).then(|| PathBuf::from(path));
            let mut t = if dirty == "1" {
                let Ok(s) = std::fs::read_to_string(d.join(format!("{id}.txt"))) else { lost = true; continue };
                let mut t = Tab { path: path.clone(), buf: Buf::new(s), enc: ENC[n(enc).min(4)].0, eol: [Eol::Crlf, Eol::Lf, Eol::Cr][n(eol).min(2)], time: path.as_deref().and_then(stamp), ..Tab::new() }; t.mark_dirty(); t
            } else { if !all { continue; } match &path { Some(p) => match Tab::open(p) { Ok(t) => t, Err(_) => continue }, None => Tab::new() } };
            let fix = |b: &Buf, p: usize| { let p = p.min(b.len()); let i = b.at(p); let s = b.line(i); let mut k = (p - b.start(i)).min(s.len()); while !s.is_char_boundary(k) { k -= 1; } b.start(i) + k };
            t.id = id.parse().unwrap_or(t.id); t.kept = 0; t.cur = fix(&t.buf, n(a)); t.anchor = fix(&t.buf, n(b)); t.top = Top { i: n(top).min(t.buf.chunks() - 1), y: 0.0 }; t.md = md == "1";
            if k == c { cur = v.len(); }
            v.push(t);
        }
        if !lost { dirs.push(d); }
    }
    (v, cur, dirs)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn undo_restores_everything() {
        let mut t = Tab::new(); for c in "привет мир".chars() { t.typed(&c.to_string()); } assert!(t.dirty());
        t.undo(); assert_eq!(t.buf.all(), "привет "); t.undo(); assert_eq!(t.buf.all(), ""); assert!(!t.dirty() && !t.undo()); t.redo(); t.redo(); assert_eq!(t.buf.all(), "привет мир"); assert!(!t.redo());
        let n = t.buf.len(); t.erase(n - 2, n); t.erase(n - 4, n - 2); assert_eq!(t.buf.all(), "привет м"); t.undo(); assert_eq!(t.buf.all(), "привет мир");
        t.anchor = 0; t.typed("x"); t.undo(); assert_eq!((t.buf.all().to_string(), t.sel().0), ("привет мир".into(), 0));
    }
    #[test] fn session_survives_restart() {
        let d = std::env::temp_dir().join(format!("rustwin-np-{}", uid())); let f = d.join("файл.txt"); std::fs::create_dir_all(&d).unwrap(); std::fs::write(&f, "раз\r\nдва").unwrap();
        let mut v = vec![Tab::new(), Tab::open(&f).unwrap(), Tab::open(&f).unwrap()]; v[0].typed("черновик"); let e = v[1].buf.len(); v[1].cur = e; v[1].anchor = e; v[1].typed("!"); v[2].cur = 6;
        keep(&d.join("w1"), &mut v, 1).unwrap(); keep(&d.join("w1"), &mut v, 1).unwrap();
        let (mut r, c, ds) = restore(&d, true); assert_eq!((r.len(), c, ds.len()), (3, 1, 1)); assert_eq!(r[0].buf.all(), "черновик"); assert_eq!(r[1].buf.all(), "раз\nдва!"); assert!(r[0].dirty() && r[1].dirty() && r[1].eol == Eol::Crlf && !r[2].dirty() && r[2].cur == 6);
        assert_eq!(restore(&d, false).0.len(), 2);
        r[1].save(&f, Enc::Utf8, false).unwrap(); assert_eq!(std::fs::read(&f).unwrap(), "раз\r\nдва!".as_bytes()); assert!(!r[1].dirty()); assert!(!r[1].undo()); r[1].typed("?"); assert!(r[1].dirty()); r[1].undo(); assert!(!r[1].dirty());
        let mut s = Set::default(); s.used(&f); s.zoom = 130; s.save(&d); assert_eq!(Set::load(&d), s); let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn ansi_refuses_to_lose_letters() { let mut t = Tab::new(); t.typed("日本"); let p = std::env::temp_dir().join("rustwin-np-ansi.txt"); assert!(!t.save(&p, Enc::Ansi, false).unwrap()); assert!(!p.exists()); }
}
