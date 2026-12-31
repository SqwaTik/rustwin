//! Значки и миниатюры: грузятся в фоне, старое вытесняется, чтобы память не росла.
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::HKEY_CLASSES_ROOT;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::reg::Key as Reg;
use wingfx::*;
use crate::model::{ext, Entry};

/// Что рисовать: общий значок типа, обычную папку, значок самого файла, миниатюру или стрелку ярлыка.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Ic { Ext(Box<str>), Folder, Path(Box<str>), Thumb(Box<str>, i64), Arrow }
type Key = (Ic, u32);
struct Job { key: Key, path: Box<str> }
struct Px { w: u32, h: u32, b: Vec<u8> }
enum Slot { Wait, Raw(Px), Gpu(u32, ID2D1Bitmap, f32, f32), None(u8) }
#[derive(Default)]
struct Q { jobs: Vec<Job>, stop: bool }
type Queue = Arc<(Mutex<Q>, Condvar)>;
pub struct Icons { map: HashMap<Key, (Slot, u64, usize)>, icons: Queue, thumbs: Queue, rx: mpsc::Receiver<(Key, Option<Px>)>, tick: u64, bytes: usize }
const LIMIT: usize = 72 << 20;
const PLAIN: &str = r"C:\Program Files\Common Files";

pub fn thumbable(e: &str) -> bool {
    static C: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let k = e.to_lowercase();
    if k.is_empty() { return false; }
    let mut c = C.get_or_init(Default::default).lock().unwrap();
    *c.entry(k.clone()).or_insert_with(|| {
        const H: &str = r"ShellEx\{e357fccd-a995-4576-b01f-234630154e96}";
        let has = |p: String| Reg::open(HKEY_CLASSES_ROOT, &p).is_some();
        let r = Reg::open(HKEY_CLASSES_ROOT, &k);
        let perc = r.as_ref().and_then(|r| r.str("PerceivedType")).unwrap_or_default().to_lowercase();
        let id = r.as_ref().and_then(|r| r.str("")).unwrap_or_default();
        perc == "image" || perc == "video" || has(format!(r"{k}\{H}")) || has(format!(r"SystemFileAssociations\{k}\{H}")) || !id.is_empty() && has(format!(r"{id}\{H}"))
    })
}
/// У этих файлов значок свой, а не общий для типа.
fn own(e: &str) -> bool { ["exe", "ico", "lnk", "url", "cur", "ani", "scr", "msc", "cpl", "pif", "appref-ms", "library-ms"].iter().any(|x| e.get(1..).is_some_and(|e| e.eq_ignore_ascii_case(x))) }
pub fn of(e: &Entry, full: &str, thumbs: bool) -> Ic {
    if e.free.is_some() { return Ic::Path(full.into()); }
    if thumbs && (e.dir() || thumbable(ext(&e.name))) { return Ic::Thumb(full.into(), e.mtime); }
    plain(e, full)
}
pub fn plain(e: &Entry, full: &str) -> Ic {
    if e.dir() { return if e.attr & 5 != 0 { Ic::Path(full.into()) } else { Ic::Folder }; }
    let x = ext(&e.name);
    if own(x) { Ic::Path(full.into()) } else { Ic::Ext(x.to_lowercase().into()) }
}

impl Icons {
    pub fn new(h: HWND, msg: u32) -> Icons {
        let (tx, rx) = mpsc::channel();
        let (icons, thumbs): (Queue, Queue) = Default::default();
        let h = h.0 as isize;
        for q in [&icons, &icons, &thumbs, &thumbs, &thumbs] {
            let (q, tx) = (q.clone(), tx.clone());
            std::thread::spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                loop {
                    let j = { let mut g = q.0.lock().unwrap(); loop { if g.stop { return; } if let Some(k) = g.jobs.pop() { break k; } g = q.1.wait(g).unwrap(); } };
                    let p = load(&j);
                    if tx.send((j.key, p)).is_err() { return; }
                    let _ = PostMessageW(Some(HWND(h as _)), msg, WPARAM(0), LPARAM(0));
                }
            });
        }
        Icons { map: HashMap::new(), icons, thumbs, rx, tick: 0, bytes: 0 }
    }
    /// Забирает готовое; `true` — есть что перерисовать.
    pub fn take(&mut self) -> bool {
        let mut any = false;
        while let Ok((k, p)) = self.rx.try_recv() {
            let tries = match self.map.get(&k) { Some((Slot::None(n), ..)) => n + 1, _ => 1 };
            let (s, n) = match p { Some(p) => { let n = p.b.len(); (Slot::Raw(p), n) } None => (Slot::None(tries), 0) };
            if let Some(o) = self.map.insert(k, (s, self.tick, n)) { self.bytes -= o.2; }
            self.bytes += n;
            any = true;
        }
        if self.bytes > LIMIT {
            // Выбрасываем то, что дольше всего не показывали.
            let mut v: Vec<(u64, usize, Key)> = self.map.iter().filter(|(_, s)| s.2 > 0 && s.1 < self.tick).map(|(k, s)| (s.1, s.2, k.clone())).collect();
            v.sort_by_key(|x| x.0);
            for (_, n, k) in v { if self.bytes <= LIMIT * 3 / 4 { break; } self.map.remove(&k); self.bytes -= n; }
        }
        any
    }
    pub fn frame(&mut self) { self.tick += 1; }
    /// Забывает ещё не начатую работу: показана другая папка.
    pub fn drop_queue(&mut self) {
        for q in [&self.icons, &self.thumbs] {
            for j in std::mem::take(&mut q.0.lock().unwrap().jobs) { self.map.remove(&j.key); }
        }
    }
    pub fn refresh(&mut self) { self.drop_queue(); self.map.retain(|_, s| !matches!(s.0, Slot::None(_))); }
    fn ask(&mut self, k: Key, path: &str) {
        let q = if matches!(k.0, Ic::Thumb(..)) { self.thumbs.clone() } else { self.icons.clone() };
        if let Some(o) = self.map.insert(k.clone(), (Slot::Wait, self.tick, 0)) { self.bytes -= o.2; }
        let mut g = q.0.lock().unwrap();
        g.jobs.push(Job { key: k, path: path.into() });
        if g.jobs.len() > 600 { for j in g.jobs.drain(..200) { self.map.remove(&j.key); } }
        q.1.notify_one();
    }
    /// Рисует в квадрате `a`; `low` — прижать к нижнему краю. `path` — файл-образец для общего значка.
    pub fn draw(&mut self, g: &Gfx, ic: &Ic, path: &str, a: R, low: bool, op: f32) -> bool {
        let k = (ic.clone(), (a.w * g.scale).round() as u32);
        let t = self.tick;
        if let Some(s) = self.map.get_mut(&k) {
            s.1 = t;
            match &mut s.0 {
                Slot::Wait => return false,
                Slot::None(n) => { if *n < 3 && matches!(k.0, Ic::Ext(_)) { let n = *n; self.ask(k.clone(), path); if let Some(s) = self.map.get_mut(&k) { s.0 = Slot::None(n); } } return false; }
                Slot::Gpu(id, b, w, h) if *id == g.id => { put(g, b, a, *w, *h, low, op); return true; }
                Slot::Gpu(..) => {}
                r => {
                    let Slot::Raw(p) = std::mem::replace(r, Slot::None(9)) else { return false };
                    let Some(b) = g.bitmap(p.w, p.h, &p.b) else { return false };
                    let (w, h) = (p.w as f32 / g.scale, p.h as f32 / g.scale);
                    put(g, &b, a, w, h, low, op);
                    *r = Slot::Gpu(g.id, b, w, h);
                    return true;
                }
            }
        }
        self.ask(k, path);
        false
    }
}
impl Drop for Icons { fn drop(&mut self) { for q in [&self.icons, &self.thumbs] { q.0.lock().unwrap().stop = true; q.1.notify_all(); } } }
/// Маленькие картинки не растягиваются.
fn put(g: &Gfx, b: &ID2D1Bitmap, a: R, w: f32, h: f32, low: bool, op: f32) {
    let k = (a.w / w).min(a.h / h).min(1.0);
    let (w, h) = (w * k, h * k);
    g.image(b, r(a.x + (a.w - w) / 2.0, if low { a.bottom() - h } else { a.y + (a.h - h) / 2.0 }, w, h), op);
}
unsafe fn load(j: &Job) -> Option<Px> {
    let px = j.key.1;
    let (path, fl) = match &j.key.0 {
        Ic::Arrow => return arrow(px),
        Ic::Folder => (PLAIN, SIIGBF_ICONONLY),
        Ic::Ext(_) => (&*j.path, SIIGBF_ICONONLY),
        Ic::Path(p) => (&**p, SIIGBF_ICONONLY),
        Ic::Thumb(p, _) => (&**p, SIIGBF_RESIZETOFIT),
    };
    let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w(path).as_ptr()), None).ok()?;
    bits(f.GetImage(SIZE { cx: px as i32, cy: px as i32 }, fl).ok()?)
}
unsafe fn arrow(px: u32) -> Option<Px> {
    let mut i = SHSTOCKICONINFO { cbSize: size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
    SHGetStockIconInfo(SIID_LINK, SHGSI_ICONLOCATION, &mut i).ok()?;
    let mut ic = HICON::default();
    SHDefExtractIconW(PCWSTR(i.szPath.as_ptr()), i.iIcon, 0, Some(&mut ic), None, px).ok().ok()?;
    let mut n = ICONINFO::default();
    GetIconInfo(ic, &mut n).ok()?;
    let _ = DestroyIcon(ic);
    let _ = DeleteObject(n.hbmMask.into());
    bits(n.hbmColor)
}
unsafe fn bits(b: HBITMAP) -> Option<Px> {
    let mut i = BITMAP::default();
    GetObjectW(b.into(), size_of::<BITMAP>() as i32, Some(&mut i as *mut _ as _));
    let (bw, bh) = (i.bmWidth, i.bmHeight.abs());
    let mut v = vec![0u8; (bw * bh * 4) as usize];
    let mut bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: bw, biHeight: -bh, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
    let dc = CreateCompatibleDC(None);
    let n = GetDIBits(dc, b, 0, bh as u32, Some(v.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
    let _ = DeleteDC(dc);
    let _ = DeleteObject(b.into());
    if n == 0 || bw == 0 || bh == 0 { return None; }
    if v.chunks_exact(4).all(|c| c[3] == 0) { for c in v.chunks_exact_mut(4) { c[3] = 255; } }
    if v.chunks_exact(4).any(|c| c[0].max(c[1]).max(c[2]) > c[3]) { for c in v.chunks_exact_mut(4) { let a = c[3] as u32; for x in 0..3 { c[x] = (c[x] as u32 * a / 255) as u8; } } }
    Some(Px { w: bw as u32, h: bh as u32, b: v })
}
/// Ширина текста без окна: для размеров меню и числа строк в подписях.
#[derive(Default)]
pub struct Cw(HashMap<char, f32>);
impl Cw {
    pub fn w(&mut self, s: &str, sz: f32) -> f32 { s.chars().map(|c| self.one(c)).sum::<f32>() * sz }
    fn one(&mut self, c: char) -> f32 {
        *self.0.entry(c).or_insert_with(|| unsafe {
            let dc = CreateCompatibleDC(None);
            let f = CreateFontW(-1000, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, windows::core::w!("Segoe UI"));
            let old = SelectObject(dc, f.into());
            let mut b = [0u16; 2];
            let mut s = SIZE::default();
            let _ = GetTextExtentPoint32W(dc, c.encode_utf16(&mut b), &mut s);
            SelectObject(dc, old);
            let _ = DeleteObject(f.into());
            let _ = DeleteDC(dc);
            s.cx as f32 / 1000.0
        })
    }
    /// На сколько строк ляжет подпись шириной `w`.
    pub fn lines(&mut self, s: &str, sz: f32, w: f32) -> u32 {
        let (mut n, mut x) = (1, 0.0);
        for word in s.split_inclusive([' ', '-']) {
            let all = self.w(word, sz);
            let vis = self.w(word.trim_end(), sz);
            if x > 0.0 && x + vis > w { n += 1; x = 0.0; }
            if vis > w { for c in word.chars() { let k = self.one(c) * sz; if x + k > w { n += 1; x = 0.0; } x += k; } } else { x += all; }
        }
        n
    }
}
