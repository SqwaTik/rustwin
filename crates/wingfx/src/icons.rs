//! Значки программ: загрузка в фоне, растры общие для всех окон потока.
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Condvar, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use crate::*;

type Key = (String, u32);
/// Готовая картинка: BGRA, цвета умножены на прозрачность.
#[derive(PartialEq)]
pub struct Px { pub w: u32, pub h: u32, pub b: Vec<u8> }
enum Slot { Wait, Raw(Px), Gpu(u32, ID2D1Bitmap, f32), None }
type Queue = Arc<(Mutex<Vec<Key>>, Condvar)>;
pub struct Icons { map: HashMap<Key, Slot>, q: Queue, rx: mpsc::Receiver<(Key, Option<Px>)>, warm: bool }

impl Icons {
    /// О готовых значках окно узнаёт сообщением `msg`.
    pub fn new(h: HWND, msg: u32, threads: u32) -> Icons {
        let q: Queue = Default::default();
        let (tx, rx) = mpsc::channel();
        let h = h.0 as isize;
        for _ in 0..threads {
            let (q, tx) = (q.clone(), tx.clone());
            std::thread::spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                loop {
                    let k = { let mut g = q.0.lock().unwrap(); loop { if let Some(k) = g.pop() { break k; } g = q.1.wait(g).unwrap(); } };
                    let p = load(&k.0, k.1);
                    if tx.send((k, p)).is_err() { return; }
                    let _ = PostMessageW(Some(HWND(h as _)), msg, WPARAM(0), LPARAM(0));
                }
            });
        }
        Icons { map: HashMap::new(), q, rx, warm: false }
    }
    /// Забирает готовое; `true` — есть что перерисовать.
    pub fn take(&mut self) -> bool {
        let mut any = false;
        while let Ok((k, p)) = self.rx.try_recv() { self.map.insert(k, p.map_or(Slot::None, Slot::Raw)); any = true; }
        any
    }
    fn ask(&mut self, k: Key) {
        self.map.insert(k.clone(), Slot::Wait);
        let mut g = self.q.0.lock().unwrap();
        // Видимое сейчас важнее того, что греется впрок.
        if self.warm { g.insert(0, k); } else { g.push(k); }
        self.q.1.notify_one();
    }
    pub fn warm(&mut self, names: impl Iterator<Item = String>, px: u32) {
        self.warm = true;
        for n in names { let k = (n, px); if !self.map.contains_key(&k) { self.ask(k); } }
        self.warm = false;
    }
    pub fn forget(&mut self) { self.map.retain(|_, s| !matches!(s, Slot::None)); }
    /// Рисует значок по центру (x, y); размер в DIP.
    pub fn draw(&mut self, g: &Gfx, name: &str, x: f32, y: f32, sz: f32) -> bool {
        let px = (sz * g.scale).round() as u32;
        let k = (name.to_string(), px);
        let a = r(x - sz / 2.0, y - sz / 2.0, sz, sz);
        match self.map.get_mut(&k) {
            None => { self.ask(k); false }
            Some(Slot::Wait | Slot::None) => false,
            Some(Slot::Gpu(id, b, asp)) if *id == g.id => { fit(g, b, a, *asp); true }
            Some(Slot::Gpu(..)) => { self.ask(k); false }
            Some(s) => {
                let Slot::Raw(p) = std::mem::replace(s, Slot::None) else { return false };
                let Some(b) = g.bitmap(p.w, p.h, &p.b) else { return false };
                let asp = p.w as f32 / p.h as f32;
                fit(g, &b, a, asp);
                *s = Slot::Gpu(g.id, b, asp);
                true
            }
        }
    }
}
fn fit(g: &Gfx, b: &ID2D1Bitmap, a: R, asp: f32) {
    let (w, h) = if asp > 1.0 { (a.w, a.w / asp) } else { (a.h * asp, a.h) };
    g.image(b, r(a.x + (a.w - w) / 2.0, a.y + (a.h - h) / 2.0, w, h), 1.0);
}
/// «thumb:путь» — миниатюра содержимого, «face:путь» — круглая картинка пользователя, иначе значок.
unsafe fn load(name: &str, px: u32) -> Option<Px> {
    let (path, flags, round) = match name.split_once(':') {
        Some(("thumb", p)) => (p, SIIGBF_RESIZETOFIT, false),
        Some(("face", p)) => (p, SIIGBF_BIGGERSIZEOK, true),
        _ => (name, SIIGBF_ICONONLY, false),
    };
    let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w(path).as_ptr()), None).ok()?;
    let b = f.GetImage(SIZE { cx: px as i32, cy: px as i32 }, flags).ok()?;
    let mut i = BITMAP::default();
    GetObjectW(b.into(), size_of::<BITMAP>() as i32, Some(&mut i as *mut _ as _));
    let (bw, bh) = (i.bmWidth, i.bmHeight.abs());
    let mut v = vec![0u8; (bw * bh * 4) as usize];
    let mut bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: bw, biHeight: -bh, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
    let dc = CreateCompatibleDC(None);
    let n = GetDIBits(dc, b, 0, bh as u32, Some(v.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
    let _ = DeleteDC(dc);
    let _ = DeleteObject(b.into());
    if n == 0 { return None; }
    if v.chunks_exact(4).all(|c| c[3] == 0) { for c in v.chunks_exact_mut(4) { c[3] = 255; } }
    // Не умноженная на альфу картинка дала бы светлую кайму.
    if v.chunks_exact(4).any(|c| c[0].max(c[1]).max(c[2]) > c[3]) { for c in v.chunks_exact_mut(4) { let a = c[3] as u32; for x in 0..3 { c[x] = (c[x] as u32 * a / 255) as u8; } } }
    if round {
        let (rx, ry) = (bw as f32 / 2.0, bh as f32 / 2.0);
        for (i, c) in v.chunks_exact_mut(4).enumerate() {
            let (x, y) = ((i as i32 % bw) as f32 + 0.5 - rx, (i as i32 / bw) as f32 + 0.5 - ry);
            let k = (rx.min(ry) - (x * x + y * y).sqrt() + 0.5).clamp(0.0, 1.0);
            for b in c { *b = (*b as f32 * k) as u8; }
        }
    }
    Some(Px { w: bw as u32, h: bh as u32, b: v })
}

/// Значок окна или значок у часов: чужой HICON превращается в картинку сразу, пока он жив.
pub fn of_hicon(i: HICON) -> Option<Px> {
    unsafe {
        let mut f = ICONINFO::default();
        GetIconInfo(i, &mut f).ok()?;
        let dc = CreateCompatibleDC(None);
        let bits = |b: HBITMAP| -> Option<Px> {
            if b.is_invalid() { return None; }
            let mut m = BITMAP::default();
            GetObjectW(b.into(), size_of::<BITMAP>() as i32, Some(&mut m as *mut _ as _));
            let (w, h) = (m.bmWidth, m.bmHeight.abs());
            if w <= 0 || h <= 0 || w > 1024 || h > 2048 { return None; }
            let mut v = vec![0u8; (w * h * 4) as usize];
            let mut bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            (GetDIBits(dc, b, 0, h as u32, Some(v.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS) != 0).then_some(Px { w: w as u32, h: h as u32, b: v })
        };
        let (c, m) = (bits(f.hbmColor), bits(f.hbmMask));
        let _ = DeleteDC(dc);
        if !f.hbmColor.is_invalid() { let _ = DeleteObject(f.hbmColor.into()); }
        if !f.hbmMask.is_invalid() { let _ = DeleteObject(f.hbmMask.into()); }
        blend(c, m)
    }
}
/// Складывает цвет и маску значка. Чёрно-белый значок хранит обе половины в одной маске.
fn blend(c: Option<Px>, m: Option<Px>) -> Option<Px> {
    let mut c = match (c, &m) {
        (Some(c), _) => c,
        (None, Some(m)) if m.h >= 2 => { let n = m.b.len() / 2; Px { w: m.w, h: m.h / 2, b: m.b[n..].iter().enumerate().map(|(i, &v)| if i % 4 == 3 { 0 } else { v }).collect() } }
        _ => return None,
    };
    if c.b.chunks_exact(4).all(|p| p[3] == 0) {
        for (i, p) in c.b.chunks_exact_mut(4).enumerate() { p[3] = if m.as_ref().and_then(|m| m.b.get(i * 4)).is_some_and(|&v| v != 0) { 0 } else { 255 }; }
    }
    for p in c.b.chunks_exact_mut(4) { let a = p[3] as u32; for x in 0..3 { p[x] = (p[x] as u32 * a / 255) as u8; } }
    Some(c)
}
/// Картинка вместе с её копией в видеопамяти.
pub struct Raster { pub px: Arc<Px>, gpu: Option<(u32, ID2D1Bitmap)> }
impl Raster {
    pub fn new(px: Arc<Px>) -> Raster { Raster { px, gpu: None } }
    pub fn draw(&mut self, g: &Gfx, x: f32, y: f32, sz: f32) {
        if self.gpu.as_ref().is_none_or(|b| b.0 != g.id) { self.gpu = g.bitmap(self.px.w, self.px.h, &self.px.b).map(|b| (g.id, b)); }
        // Картинка точно в пикселях экрана, иначе мелкий значок размоется.
        if let Some((_, b)) = &self.gpu { let k = |v: f32| g.snap(v); fit(g, b, r(k(x - sz / 2.0), k(y - sz / 2.0), k(sz), k(sz)), self.px.w as f32 / self.px.h as f32); }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn px(w: u32, h: u32, b: &[u8]) -> Option<Px> { Some(Px { w, h, b: b.to_vec() }) }
    #[test] fn icon_masks() {
        // прозрачность есть — маска не нужна
        assert_eq!(blend(px(1, 1, &[200, 100, 0, 128]), None).unwrap().b, [100, 50, 0, 128]);
        // прозрачности нет — берётся маска
        assert_eq!(blend(px(2, 1, &[9, 9, 9, 0, 9, 9, 9, 0]), px(2, 1, &[0, 0, 0, 0, 255, 255, 255, 0])).unwrap().b, [9, 9, 9, 255, 0, 0, 0, 0]);
        // чёрно-белый значок
        assert_eq!(blend(None, px(1, 2, &[0, 0, 0, 0, 255, 255, 255, 0])).unwrap().b, [255, 255, 255, 255]);
        assert!(blend(None, None).is_none());
    }
}
