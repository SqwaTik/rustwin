//! Картинки через Windows Imaging Component: чтение любых установленных форматов, запись, буфер обмена.
use crate::w;
use std::path::Path;
use windows::core::{Interface, Result, GUID, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Shell::SHCreateMemStream;

/// Точки BGRA с предумноженной прозрачностью.
#[derive(Clone, Default, PartialEq)] pub struct Img { pub w: u32, pub h: u32, pub px: Vec<u8> }
#[derive(Clone, Default, Debug, PartialEq)] pub struct Info { pub w: u32, pub h: u32, pub frames: u32, pub taken: String, pub camera: String }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Fmt { Png, Jpg, Bmp, Tiff }

fn fac() -> Result<IWICImagingFactory> {
    thread_local!(static F: std::cell::RefCell<Option<IWICImagingFactory>> = const { std::cell::RefCell::new(None) });
    F.with(|f| {
        if let Some(x) = f.borrow().as_ref() { return Ok(x.clone()); }
        let x: IWICImagingFactory = unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE); CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
        *f.borrow_mut() = Some(x.clone());
        Ok(x)
    })
}
fn open(p: &Path) -> Result<IWICBitmapDecoder> {
    use std::os::windows::ffi::OsStrExt;
    let v: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe { fac()?.CreateDecoderFromFilename(PCWSTR(v.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand) }
}
fn meta(q: &IWICMetadataQueryReader, n: &str) -> Option<PROPVARIANT> { let mut v = PROPVARIANT::default(); unsafe { q.GetMetadataByName(PCWSTR(w(n).as_ptr()), &mut v).ok()?; } Some(v) }
fn num(q: &IWICMetadataQueryReader, n: &str) -> Option<u32> { let v = meta(q, n)?; unsafe { PropVariantToUInt32(&v).ok() } }
fn txt(q: &IWICMetadataQueryReader, n: &str) -> Option<String> { let v = meta(q, n)?; unsafe { let p = PropVariantToStringAlloc(&v).ok()?; let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s.map(|s| s.trim_matches(['\0', ' ']).to_string()).filter(|s| !s.is_empty()) } }
/// Как повернуть кадр по данным камеры.
fn turn(f: &IWICBitmapFrameDecode) -> i32 {
    let Ok(q) = (unsafe { f.GetMetadataQueryReader() }) else { return 0 };
    let o = num(&q, "/app1/ifd/{ushort=274}").or_else(|| num(&q, "/ifd/{ushort=274}")).unwrap_or(1);
    match o { 2 => 8, 3 => 2, 4 => 16, 5 => 1 | 8, 6 => 1, 7 => 3 | 8, 8 => 3, _ => 0 }
}
pub fn info(p: &Path) -> Result<Info> {
    unsafe {
        let d = open(p)?;
        let f = d.GetFrame(0)?;
        let (mut a, mut b) = (0, 0);
        f.GetSize(&mut a, &mut b)?;
        if turn(&f) & 1 == 1 { std::mem::swap(&mut a, &mut b); }
        let mut i = Info { w: a, h: b, frames: d.GetFrameCount()?, ..Default::default() };
        if let Ok(q) = f.GetMetadataQueryReader() {
            i.taken = txt(&q, "/app1/ifd/exif/{ushort=36867}").unwrap_or_default();
            i.camera = [txt(&q, "/app1/ifd/{ushort=271}"), txt(&q, "/app1/ifd/{ushort=272}")].into_iter().flatten().collect::<Vec<_>>().join(" ");
        }
        Ok(i)
    }
}
unsafe fn pull(s: &IWICBitmapSource, rot: i32, max: Option<(u32, u32)>) -> Result<Img> {
    unsafe {
        let f = fac()?;
        let (mut a, mut b) = (0, 0);
        s.GetSize(&mut a, &mut b)?;
        let mut s = s.clone();
        // Уменьшаем до поворота: так кодек JPEG распаковывает сразу маленькую картинку.
        if let Some((mw, mh)) = max {
            let (mw, mh) = if rot & 1 == 1 { (mh, mw) } else { (mw, mh) };
            let k = (mw as f64 / a as f64).min(mh as f64 / b as f64);
            if k < 1.0 {
                (a, b) = (((a as f64 * k).round() as u32).max(1), ((b as f64 * k).round() as u32).max(1));
                let z = f.CreateBitmapScaler()?;
                z.Initialize(&s, a, b, WICBitmapInterpolationModeFant)?;
                s = z.cast()?;
            }
        }
        let c = f.CreateFormatConverter()?;
        c.Initialize(&s, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut i = Img { w: a, h: b, px: vec![0; a as usize * b as usize * 4] };
        c.CopyPixels(std::ptr::null(), a * 4, &mut i.px)?;
        if rot & 8 != 0 { i.flip(true); }
        if rot & 16 != 0 { i.flip(false); }
        Ok(i.turned(rot & 3))
    }
}
/// Читает картинку, уменьшая её до `max` точек, если она больше.
pub fn load(p: &Path, max: Option<(u32, u32)>) -> Result<Img> { unsafe { let f = open(p)?.GetFrame(0)?; pull(&f.cast()?, turn(&f), max) } }
pub fn from_mem(b: &[u8], max: Option<(u32, u32)>) -> Result<Img> {
    unsafe {
        let s = SHCreateMemStream(Some(b)).ok_or_else(|| windows::core::Error::from_hresult(E_OUTOFMEMORY))?;
        let f = fac()?.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        pull(&f.cast()?, 0, max)
    }
}
/// Кадры анимации GIF, уже наложенные друг на друга, и время показа каждого в миллисекундах.
pub fn frames(p: &Path, limit: usize) -> Result<Vec<(Img, u32)>> {
    unsafe {
        let d = open(p)?;
        let q = d.GetMetadataQueryReader()?;
        let n = d.GetFrameCount()?;
        let (cw, ch) = (num(&q, "/logscrdesc/Width").unwrap_or(0), num(&q, "/logscrdesc/Height").unwrap_or(0));
        let mut out: Vec<(Img, u32)> = vec![];
        if cw == 0 || ch == 0 || cw as usize * ch as usize * 4 * n as usize > limit { return Err(windows::core::Error::from_hresult(E_FAIL)); }
        let mut base = Img { w: cw, h: ch, px: vec![0; (cw * ch * 4) as usize] };
        for i in 0..n {
            let f = d.GetFrame(i)?;
            let m = f.GetMetadataQueryReader()?;
            let g = |s: &str| num(&m, s).unwrap_or(0);
            let (x, y, dis, t) = (g("/imgdesc/Left"), g("/imgdesc/Top"), g("/grctlext/Disposal"), g("/grctlext/Delay"));
            let k = pull(&f.cast()?, 0, None)?;
            let mut now = base.clone();
            for r in 0..k.h.min(ch.saturating_sub(y)) { for c in 0..k.w.min(cw.saturating_sub(x)) { let s = ((r * k.w + c) * 4) as usize; if k.px[s + 3] != 0 { let e = (((r + y) * cw + c + x) * 4) as usize; now.px[e..e + 4].copy_from_slice(&k.px[s..s + 4]); } } }
            match dis {
                2 => { base = now.clone(); for r in y..(y + k.h).min(ch) { let a = ((r * cw + x) * 4) as usize; let b = ((r * cw + (x + k.w).min(cw)) * 4) as usize; base.px[a..b].fill(0); } }
                3 => {}
                _ => base = now.clone(),
            }
            out.push((now, if t < 2 { 100 } else { t * 10 }));
        }
        Ok(out)
    }
}
/// Поворачивает файл на четверти. У JPEG и TIFF меняется только отметка о повороте: точки и данные камеры остаются как были.
pub fn turn_file(p: &Path, q: i32) -> Result<()> {
    let ext = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let f = match ext.as_str() { "jpg" | "jpeg" | "jfif" | "jpe" | "tif" | "tiff" => return retag(p, q, ext.starts_with('t')), "png" => Fmt::Png, "bmp" | "dib" => Fmt::Bmp, _ => return Err(windows::core::Error::from_hresult(E_NOTIMPL)) };
    load(p, None)?.turned(q).save(p, f)
}
fn retag(p: &Path, q: i32, tiff: bool) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let t = p.with_extension("rw~");
    let r = (|| unsafe {
        let fa = fac()?;
        let d = open(p)?;
        // Порядок отметок EXIF при повороте по часовой стрелке: обычные и зеркальные кадры отдельно.
        let q0 = d.GetFrame(0)?.GetMetadataQueryReader().ok().and_then(|m| num(&m, if tiff { "/ifd/{ushort=274}" } else { "/app1/ifd/{ushort=274}" })).unwrap_or(1);
        let ring: [u32; 4] = if matches!(q0, 2 | 4 | 5 | 7) { [2, 7, 4, 5] } else { [1, 6, 3, 8] };
        let o = ring[((ring.iter().position(|v| *v == q0).unwrap_or(0) as i32 + q).rem_euclid(4)) as usize];
        let s = fa.CreateStream()?;
        let v: Vec<u16> = t.as_os_str().encode_wide().chain(Some(0)).collect();
        s.InitializeFromFilename(PCWSTR(v.as_ptr()), GENERIC_WRITE.0)?;
        let e = fa.CreateEncoder(&d.GetContainerFormat()?, std::ptr::null())?;
        e.Initialize(&s, WICBitmapEncoderNoCache)?;
        for i in 0..d.GetFrameCount()? {
            let f = d.GetFrame(i)?;
            let (mut fr, mut bag) = (None, None);
            e.CreateNewFrame(&mut fr, &mut bag)?;
            let fr = fr.unwrap();
            fr.Initialize(bag.as_ref())?;
            let (mut a, mut b) = (0, 0);
            f.GetSize(&mut a, &mut b)?;
            fr.SetSize(a, b)?;
            let (mut dx, mut dy) = (96.0, 96.0);
            let _ = f.GetResolution(&mut dx, &mut dy);
            if dx > 0.0 && dy > 0.0 { let _ = fr.SetResolution(dx, dy); }
            let mut pf = f.GetPixelFormat()?;
            fr.SetPixelFormat(&mut pf)?;
            // Блоки данных камеры переносим целиком, затем правим одну отметку.
            if let (Ok(r), Ok(w)) = (f.cast::<IWICMetadataBlockReader>(), fr.cast::<IWICMetadataBlockWriter>()) { let _ = w.InitializeFromBlockReader(&r); }
            if i == 0 {
                let v = PROPVARIANT { Anonymous: PROPVARIANT_0 { Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 { vt: windows::Win32::System::Variant::VT_UI2, Anonymous: PROPVARIANT_0_0_0 { uiVal: o as u16 }, ..Default::default() }) } };
                fr.GetMetadataQueryWriter()?.SetMetadataByName(PCWSTR(w(if tiff { "/ifd/{ushort=274}" } else { "/app1/ifd/{ushort=274}" }).as_ptr()), &v)?;
            }
            fr.WriteSource(&f, std::ptr::null())?;
            fr.Commit()?;
        }
        e.Commit()
    })().and_then(|_| std::fs::rename(&t, p).map_err(|e| windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(e.raw_os_error().unwrap_or(31) as u32))));
    if r.is_err() { let _ = std::fs::remove_file(&t); }
    r
}
impl Img {
    pub fn flip(&mut self, horiz: bool) {
        let n = self.w as usize * 4;
        if horiz { for row in self.px.chunks_exact_mut(n) { let (mut a, mut b) = (0, n - 4); while a < b { for k in 0..4 { row.swap(a + k, b + k); } a += 4; b -= 4; } } }
        else { let h = self.h as usize; for y in 0..h / 2 { let (a, b) = self.px.split_at_mut((h - 1 - y) * n); a[y * n..y * n + n].swap_with_slice(&mut b[..n]); } }
    }
    /// Поворот на четверти по часовой стрелке.
    pub fn turned(self, q: i32) -> Img {
        let q = q.rem_euclid(4);
        if q == 0 { return self; }
        let (sw, sh) = (self.w as usize, self.h as usize);
        let (dw, dh) = if q == 2 { (sw, sh) } else { (sh, sw) };
        let mut o = vec![0u8; self.px.len()];
        for y in 0..sh { for x in 0..sw {
            let (nx, ny) = match q { 1 => (sh - 1 - y, x), 2 => (sw - 1 - x, sh - 1 - y), _ => (y, sw - 1 - x) };
            let (s, e) = ((y * sw + x) * 4, (ny * dw + nx) * 4);
            o[e..e + 4].copy_from_slice(&self.px[s..s + 4]);
        } }
        Img { w: dw as u32, h: dh as u32, px: o }
    }
    pub fn crop(&self, x: u32, y: u32, cw: u32, ch: u32) -> Img {
        let (x, y) = (x.min(self.w), y.min(self.h));
        let (cw, ch) = (cw.min(self.w - x), ch.min(self.h - y));
        let mut px = Vec::with_capacity((cw * ch * 4) as usize);
        for r in y..y + ch { let a = ((r * self.w + x) * 4) as usize; px.extend_from_slice(&self.px[a..a + cw as usize * 4]); }
        Img { w: cw, h: ch, px }
    }
    unsafe fn write(&self, s: &IWICStream, f: Fmt) -> Result<()> {
        unsafe {
            let fa = fac()?;
            let id: GUID = match f { Fmt::Png => GUID_ContainerFormatPng, Fmt::Jpg => GUID_ContainerFormatJpeg, Fmt::Bmp => GUID_ContainerFormatBmp, Fmt::Tiff => GUID_ContainerFormatTiff };
            let e = fa.CreateEncoder(&id, std::ptr::null())?;
            e.Initialize(s, WICBitmapEncoderNoCache)?;
            let (mut fr, mut bag) = (None, None);
            e.CreateNewFrame(&mut fr, &mut bag)?;
            let (fr, bag) = (fr.unwrap(), bag);
            if f == Fmt::Jpg { if let Some(b) = &bag { let mut n = w("ImageQuality"); let o = PROPBAG2 { pstrName: windows::core::PWSTR(n.as_mut_ptr()), ..Default::default() }; let _ = b.Write(1, &o, &windows::Win32::System::Variant::VARIANT::from(0.92f32)); } }
            fr.Initialize(bag.as_ref())?;
            fr.SetSize(self.w, self.h)?;
            // Прозрачность понимает только PNG и TIFF; для остальных подкладываем белый.
            let keep = matches!(f, Fmt::Png | Fmt::Tiff) && self.px.chunks_exact(4).any(|p| p[3] != 255);
            let flat;
            let px = if keep { &self.px } else { flat = self.px.chunks_exact(4).flat_map(|p| { let k = 255 - p[3]; [p[0].saturating_add(k), p[1].saturating_add(k), p[2].saturating_add(k), 255] }).collect::<Vec<u8>>(); &flat };
            let b = fa.CreateBitmapFromMemory(self.w, self.h, if keep { &GUID_WICPixelFormat32bppPBGRA } else { &GUID_WICPixelFormat32bppBGR }, self.w * 4, px)?;
            let mut pf = if keep { GUID_WICPixelFormat32bppBGRA } else { GUID_WICPixelFormat24bppBGR };
            fr.SetPixelFormat(&mut pf)?;
            let c = fa.CreateFormatConverter()?;
            c.Initialize(&b, &pf, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            fr.WriteSource(&c, std::ptr::null())?;
            fr.Commit()?;
            e.Commit()
        }
    }
    /// Пишет рядом и переименовывает: сбой на середине не испортит существующий файл.
    pub fn save(&self, p: &Path, f: Fmt) -> Result<()> {
        use std::os::windows::ffi::OsStrExt;
        let t = p.with_extension(format!("{}.rw~", p.extension().unwrap_or_default().to_string_lossy()));
        let r = unsafe {
            let s = fac()?.CreateStream()?;
            let v: Vec<u16> = t.as_os_str().encode_wide().chain(Some(0)).collect();
            s.InitializeFromFilename(PCWSTR(v.as_ptr()), GENERIC_WRITE.0)?;
            self.write(&s, f)
        }.and_then(|_| std::fs::rename(&t, p).map_err(|e| windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(e.raw_os_error().unwrap_or(31) as u32))));
        if r.is_err() { let _ = std::fs::remove_file(&t); }
        r
    }
    pub fn png(&self) -> Result<Vec<u8>> {
        unsafe {
            let m = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
            let s = fac()?.CreateStream()?;
            s.InitializeFromIStream(&m)?;
            self.write(&s, Fmt::Png)?;
            let h = GetHGlobalFromStream(&m)?;
            let mut st = STATSTG::default();
            m.Stat(&mut st, STATFLAG_NONAME)?;
            let p = GlobalLock(h) as *const u8;
            let v = std::slice::from_raw_parts(p, st.cbSize as usize).to_vec();
            let _ = GlobalUnlock(h);
            Ok(v)
        }
    }
    /// Кладёт в буфер обмена и точки (для старых программ), и PNG (с прозрачностью).
    pub fn to_clipboard(&self, owner: Option<HWND>) -> bool {
        unsafe {
            if !open_clip(owner) { return false; }
            let _ = EmptyClipboard();
            let mut b = Vec::with_capacity(40 + self.px.len());
            for v in [40u32, self.w, self.h, 1 | 32 << 16, 0, self.px.len() as u32, 0, 0, 0, 0] { b.extend_from_slice(&v.to_le_bytes()); }
            for row in self.px.chunks_exact(self.w as usize * 4).rev() { b.extend_from_slice(row); }
            let ok = put(8, &b);
            if let Ok(p) = self.png() { put(png_format(), &p); }
            let _ = CloseClipboard();
            ok
        }
    }
}
pub fn png_format() -> u32 { unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) } }
/// Буфер обмена на мгновение может держать другая программа.
pub fn open_clip(h: Option<HWND>) -> bool { for _ in 0..20 { if unsafe { OpenClipboard(h) }.is_ok() { return true; } std::thread::sleep(std::time::Duration::from_millis(10)); } false }
pub fn put(f: u32, b: &[u8]) -> bool {
    unsafe {
        let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, b.len().max(1)) else { return false };
        std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(h) as *mut u8, b.len());
        let _ = GlobalUnlock(h);
        SetClipboardData(f, Some(HANDLE(h.0))).is_ok()
    }
}
/// Данные формата из уже открытого буфера обмена.
pub fn get(f: u32) -> Option<Vec<u8>> {
    unsafe {
        let g = HGLOBAL(GetClipboardData(f).ok()?.0);
        let p = GlobalLock(g) as *const u8;
        if p.is_null() { return None; }
        let v = std::slice::from_raw_parts(p, GlobalSize(g)).to_vec();
        let _ = GlobalUnlock(g);
        Some(v)
    }
}
/// Картинка из данных CF_DIB: дописываем заголовок файла BMP и отдаём кодеку.
pub fn from_dib(d: &[u8]) -> Option<Img> {
    let u = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let (hs, bits, comp, used) = (u(0)?, u(14)? >> 0 & 0xFFFF, u(16)?, u(32)?);
    let pal = if bits <= 8 { (if used == 0 { 1 << bits } else { used }) * 4 } else if comp == 3 && hs == 40 { 12 } else { 0 };
    let mut b = b"BM".to_vec();
    b.extend_from_slice(&(14 + d.len() as u32).to_le_bytes()); b.extend_from_slice(&[0; 4]); b.extend_from_slice(&(14 + hs + pal).to_le_bytes());
    b.extend_from_slice(d);
    let mut i = from_mem(&b, None).ok()?;
    // Многие программы оставляют прозрачность нулевой: такая картинка на самом деле непрозрачна.
    if i.px.chunks_exact(4).all(|p| p[3] == 0) { let s = hs as usize + pal as usize; if bits == 32 { let n = i.w as usize * 4; for (y, row) in i.px.chunks_exact_mut(n).rev().enumerate() { if let Some(q) = d.get(s + y * n..s + (y + 1) * n) { row.copy_from_slice(q); } } } for p in i.px.chunks_exact_mut(4) { p[3] = 255; } }
    Some(i)
}
/// Снимок прямоугольника экрана (координаты в пикселях всего рабочего стола).
pub fn screen(x: i32, y: i32, cw: i32, ch: i32) -> Img {
    unsafe {
        let d = GetDC(None);
        let m = CreateCompatibleDC(Some(d));
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: cw, biHeight: -ch, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut p = std::ptr::null_mut();
        let mut i = Img { w: cw as u32, h: ch as u32, px: vec![] };
        if let Ok(b) = CreateDIBSection(Some(d), &bi, DIB_RGB_COLORS, &mut p, None, 0) {
            let o = SelectObject(m, b.into());
            let _ = BitBlt(m, 0, 0, cw, ch, Some(d), x, y, SRCCOPY | CAPTUREBLT);
            let _ = GdiFlush();
            i.px = std::slice::from_raw_parts(p as *const u8, (cw * ch * 4) as usize).to_vec();
            for q in i.px.chunks_exact_mut(4) { q[3] = 255; }
            SelectObject(m, o);
            let _ = DeleteObject(b.into());
        }
        let _ = DeleteDC(m);
        ReleaseDC(None, d);
        i
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn pic() -> Img { Img { w: 3, h: 2, px: (0..6u8).flat_map(|i| [i * 40, 10 + i, 200 - i, 255]).collect() } }
    #[test] fn turns_and_flips() {
        let a = pic(); let at = |i: &Img, x: u32, y: u32| i.px[((y * i.w + x) * 4) as usize];
        let b = a.clone().turned(1); assert_eq!((b.w, b.h, at(&b, 1, 0), at(&b, 0, 0), at(&b, 1, 2)), (2, 3, 0, 120, 80));
        assert!(b.clone().turned(3) == a && a.clone().turned(2).turned(2) == a && a.clone().turned(5) == b);
        let mut c = a.clone(); c.flip(true); assert_eq!(at(&c, 0, 0), 80); c.flip(true); assert!(c == a); c.flip(false); assert_eq!(at(&c, 0, 0), 120);
        assert!(a.crop(1, 1, 9, 9).px == a.px[16..24]);
    }
    #[test] fn files_round_trip() {
        let a = pic(); assert!(from_mem(&a.png().unwrap(), None).unwrap() == a);
        let d = std::env::temp_dir().join("rustwin-img-test"); let _ = std::fs::create_dir_all(&d);
        for (n, f) in [("a.png", Fmt::Png), ("a.bmp", Fmt::Bmp), ("a.tif", Fmt::Tiff)] { let p = d.join(n); a.save(&p, f).unwrap(); a.save(&p, f).unwrap(); assert!(load(&p, None).unwrap() == a, "{n}"); }
        let p = d.join("a.jpg"); a.save(&p, Fmt::Jpg).unwrap(); let i = info(&p).unwrap(); assert_eq!((i.w, i.h, i.frames), (3, 2, 1));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 4); let _ = std::fs::remove_dir_all(&d);
        let big = Img { w: 400, h: 200, px: vec![255; 320000] }; let s = from_mem(&big.png().unwrap(), Some((100, 100))).unwrap(); assert_eq!((s.w, s.h), (100, 50));
    }
    #[test] fn turning_a_file_keeps_the_points() {
        let d = std::env::temp_dir().join("rustwin-turn-test"); let _ = std::fs::create_dir_all(&d);
        let a = Img { w: 64, h: 32, px: (0..64 * 32u32).flat_map(|i| [(i % 64 * 4) as u8, (i / 64 * 8) as u8, 90, 255]).collect() };
        for (n, f) in [("a.jpg", Fmt::Jpg), ("a.tif", Fmt::Tiff), ("a.png", Fmt::Png)] {
            let p = d.join(n); a.save(&p, f).unwrap(); let b = load(&p, None).unwrap();
            turn_file(&p, 1).unwrap(); assert!(load(&p, None).unwrap() == b.clone().turned(1), "{n}"); assert_eq!((info(&p).unwrap().w, info(&p).unwrap().h), (32, 64));
            turn_file(&p, 1).unwrap(); turn_file(&p, 2).unwrap(); assert!(load(&p, None).unwrap() == b, "{n}");
        }
        assert!(turn_file(&d.join("a.gif"), 1).is_err()); assert_eq!(std::fs::read_dir(&d).unwrap().count(), 3); let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn dib_without_alpha_is_opaque() {
        let a = pic(); let mut b = vec![];
        for v in [40u32, 3, 2, 1 | 32 << 16, 0, 24, 0, 0, 0, 0] { b.extend_from_slice(&v.to_le_bytes()); }
        for r in a.px.chunks(12).rev() { b.extend(r.chunks(4).flat_map(|p| [p[0], p[1], p[2], 0])); }
        assert!(from_dib(&b).unwrap() == a);
    }
}
