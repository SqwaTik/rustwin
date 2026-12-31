//! Чтение картинок в фоне: открытая — первой, затем соседи и миниатюры (последние запрошенные раньше).
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::img::{self, Img};

/// Больше стольких точек на видеокарту не отдаём.
pub const LIMIT: f64 = 64e6;
#[derive(Clone, Debug, Default, PartialEq)] pub struct Meta { pub w: u32, pub h: u32, pub size: u64, pub time: String, pub taken: String, pub camera: String, pub frames: u32 }
pub enum Done { Pic(PathBuf, u32, u32, Result<(Img, Meta), String>), Thumb(PathBuf, Option<Img>), Gif(PathBuf, Vec<(Img, u32)>), Dir(PathBuf, Vec<PathBuf>), Gallery(Vec<(String, Vec<PathBuf>)>), Saved(Result<PathBuf, String>), Turned(PathBuf, Result<(), String>), Base(PathBuf, Option<Img>), Text(PathBuf, Result<Vec<crate::sys::Line>, String>) }
/// Картинка: путь, сторона, номер запроса, нужна ли анимация.
pub enum Job { Pic(PathBuf, u32, u32, bool), Thumb(PathBuf), Run(Box<dyn FnOnce() -> Option<Done> + Send>) }
#[derive(Clone)] pub struct Pool { q: Arc<(Mutex<Vec<Job>>, Condvar)>, out: Arc<Mutex<Vec<Done>>>, h: Arc<AtomicIsize> }
/// Размер, до которого уменьшать: в `box_` точек, но не больше предела видеокарты.
pub fn bound(w: u32, h: u32, side: u32) -> Option<(u32, u32)> {
    let k = (LIMIT / (w as f64 * h as f64).max(1.0)).sqrt().min(16000.0 / w.max(h).max(1) as f64).min(if side == 0 { 1.0 } else { side as f64 / w.max(h).max(1) as f64 });
    (k < 1.0).then(|| ((w as f64 * k).ceil() as u32, (h as f64 * k).ceil() as u32))
}
pub fn read(p: &Path, side: u32) -> Result<(Img, Meta), String> {
    let e = |e: windows::core::Error| if e.code().0 as u32 == 0x88982F50 { "Этот формат Windows прочитать не может".to_string() } else { e.message().trim().to_string() };
    let i = img::info(p).map_err(e)?;
    let m = std::fs::metadata(p).ok();
    let meta = Meta { w: i.w, h: i.h, size: m.as_ref().map_or(0, |m| m.len()), time: m.and_then(|m| m.modified().ok()).map(crate::sys::date).unwrap_or_default(), taken: i.taken, camera: i.camera, frames: i.frames };
    Ok((img::load(p, bound(i.w, i.h, side)).map_err(e)?, meta))
}
impl Pool {
    pub fn new() -> Pool {
        let p = Pool { q: Default::default(), out: Default::default(), h: Default::default() };
        for _ in 0..3 { let p = p.clone(); std::thread::spawn(move || loop {
            let j = { let mut q = p.q.0.lock().unwrap(); loop { if let Some(j) = q.pop() { break j; } q = p.q.1.wait(q).unwrap(); } };
            let d = match j {
                Job::Pic(f, side, id, gif) => {
                    let r = read(&f, side);
                    let many = gif && r.as_ref().is_ok_and(|x| x.1.frames > 1);
                    p.done(Done::Pic(f.clone(), side, id, r));
                    if many { img::frames(&f, 400 << 20).ok().filter(|v| v.len() > 1).map(|v| Done::Gif(f, v)) } else { None }
                }
                Job::Thumb(f) => { let t = img::load(&f, Some((420, 420))).ok(); Some(Done::Thumb(f, t)) }
                Job::Run(f) => f(),
            };
            if let Some(d) = d { p.done(d); }
        }); }
        p
    }
    fn done(&self, d: Done) { self.out.lock().unwrap().push(d); let h = self.h.load(Ordering::Acquire); if h != 0 { unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_APP + 1, WPARAM(0), LPARAM(0)); } } }
    pub fn window(&self, h: HWND) { self.h.store(h.0 as isize, Ordering::Release); }
    pub fn take(&self) -> Vec<Done> { std::mem::take(&mut self.out.lock().unwrap()) }
    /// `first` — выполнить раньше всего остального. Старые миниатюры, до которых не дошло, отбрасываем.
    pub fn add(&self, j: Job, first: bool) -> Vec<PathBuf> {
        let mut q = self.q.0.lock().unwrap();
        let mut lost = vec![];
        if first { q.push(j); } else { let i = q.iter().rposition(|x| !matches!(x, Job::Pic(..))).map_or(0, |i| i + 1); q.insert(i, j); }
        if q.len() > 200 { let mut i = 0; while q.len() > 150 && i < q.len() { if matches!(q[i], Job::Thumb(_)) { if let Job::Thumb(p) = q.remove(i) { lost.push(p); } } else { i += 1; } } }
        self.q.1.notify_one();
        lost
    }
    pub fn run(&self, f: impl FnOnce() -> Option<Done> + Send + 'static) { self.add(Job::Run(Box::new(f)), true); }
}
pub fn is_pic(p: &Path) -> bool { let e = p.extension().unwrap_or_default().to_string_lossy().to_lowercase(); ["jpg", "jpeg", "jfif", "jpe", "png", "bmp", "dib", "gif", "tif", "tiff", "webp", "heic", "heif", "avif", "ico", "jxr", "wdp", "dng", "cr2", "cr3", "nef", "arw", "jxl"].contains(&e.as_str()) }
/// Картинки папки в том же порядке, что и в Проводнике.
pub fn dir(d: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| !t.is_dir())).map(|e| e.path()).filter(|p| is_pic(p)).collect();
    let key = |p: &Path| wingfx::w(&p.file_name().unwrap_or_default().to_string_lossy());
    let mut k: Vec<(Vec<u16>, PathBuf)> = v.drain(..).map(|p| (key(&p), p)).collect();
    k.sort_by(|a, b| unsafe { windows::Win32::UI::Shell::StrCmpLogicalW(windows::core::PCWSTR(a.0.as_ptr()), windows::core::PCWSTR(b.0.as_ptr())) }.cmp(&0));
    k.into_iter().map(|x| x.1).collect()
}
/// Все картинки папки и вложенных папок, новые сверху, по месяцам.
pub fn gallery(root: &Path) -> Vec<(String, Vec<PathBuf>)> {
    let (mut st, mut v) = (vec![(root.to_path_buf(), 0)], vec![]);
    while let Some((d, n)) = st.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() { if n < 6 { st.push((e.path(), n + 1)); } } else if is_pic(&e.path()) { if let Some(m) = e.metadata().ok().and_then(|m| m.modified().ok()) { v.push((m, e.path())); } }
        }
        if v.len() > 20000 { break; }
    }
    v.sort_by(|a, b| b.0.cmp(&a.0));
    let mut o: Vec<(String, Vec<PathBuf>)> = vec![];
    for (t, p) in v { let k = crate::sys::month(t); if o.last().is_none_or(|x| x.0 != k) { o.push((k, vec![])); } o.last_mut().unwrap().1.push(p); }
    o
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn limits() {
        assert_eq!(bound(2400, 1600, 0), None); assert_eq!(bound(2400, 1600, 1200), Some((1200, 800)));
        let (a, b) = bound(20000, 10000, 0).unwrap(); assert!((a as f64 * b as f64) < LIMIT * 1.001 && a <= 16001);
    }
    #[test] fn folder_order_and_months() {
        let d = std::env::temp_dir().join("rustwin-photos-dir"); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(d.join("в")).unwrap();
        for n in ["b10.png", "b2.PNG", "a.txt", "в/c.jpg"] { std::fs::write(d.join(n), b"x").unwrap(); }
        let v: Vec<_> = dir(&d).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect(); assert_eq!(v, ["b2.PNG", "b10.png"]);
        let g = gallery(&d); assert_eq!((g.len(), g[0].1.len()), (1, 3)); let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn unreadable_file_gives_a_reason() { let p = std::env::temp_dir().join("rustwin-bad.png"); std::fs::write(&p, b"not a picture").unwrap(); assert!(!read(&p, 0).err().unwrap().is_empty()); let _ = std::fs::remove_file(&p); }
}
