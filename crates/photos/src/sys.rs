//! То, что делает сама Windows: удаление, печать, «Поделиться», распознавание текста, даты.
use crate::load::Done;
use std::path::{Path, PathBuf};
use windows::core::{Interface, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::img::{self, Fmt, Img};
use wingfx::w;
pub use wingfx::sysui::{ask_save, fmt_of, ocr, share, Line};

const MON: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];
const MONTH: [&str; 12] = ["Январь", "Февраль", "Март", "Апрель", "Май", "Июнь", "Июль", "Август", "Сентябрь", "Октябрь", "Ноябрь", "Декабрь"];
fn local(t: std::time::SystemTime) -> SYSTEMTIME {
    let d = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64 / 100 + 116444736000000000;
    let f = FILETIME { dwLowDateTime: d as u32, dwHighDateTime: (d >> 32) as u32 };
    let (mut u, mut l) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe { let _ = windows::Win32::System::Time::FileTimeToSystemTime(&f, &mut u); let _ = windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime(None, &u, &mut l); }
    l
}
pub fn date(t: std::time::SystemTime) -> String { let s = local(t); format!("{} {} {} г., {}:{:02}", s.wDay, MON[(s.wMonth as usize).clamp(1, 12) - 1], s.wYear, s.wHour, s.wMinute) }
pub fn month(t: std::time::SystemTime) -> String { let s = local(t); format!("{} {}", MONTH[(s.wMonth as usize).clamp(1, 12) - 1], s.wYear) }
/// Дата съёмки из EXIF: «2024:05:01 12:30:00».
pub fn exif_date(s: &str) -> String { let n: Vec<usize> = s.split([':', ' ']).filter_map(|x| x.parse().ok()).collect(); if n.len() < 5 || !(1..=12).contains(&n[1]) { return s.into(); } format!("{} {} {} г., {}:{:02}", n[2], MON[n[1] - 1], n[0], n[3], n[4]) }
/// Как в «Фотографиях»: «270.4 КБ».
pub fn size(b: u64) -> String { let (mut v, mut i) = (b as f64, 0); while v >= 1024.0 && i < 4 { v /= 1024.0; i += 1; } let u = ["Б", "КБ", "МБ", "ГБ", "ТБ"][i]; if i == 0 { format!("{b} {u}") } else { format!("{v:.1} {u}") } }

/// Удаляет в корзину; из корзины файл можно вернуть.
pub fn trash(p: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let v: Vec<u16> = p.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut o = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: PCWSTR(v.as_ptr()), fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING).0 as u16, ..Default::default() };
    unsafe { SHFileOperationW(&mut o) == 0 && !o.fAnyOperationsAborted.as_bool() }
}
pub fn copy_file(h: HWND, p: &Path) {
    // Вместе с точками кладём и сам файл: тогда вставка работает и в редакторе, и в Проводнике.
    let i = img::load(p, crate::load::bound(1, 1, 0)).ok();
    let ok = i.is_some_and(|i| i.to_clipboard(Some(h)));
    unsafe {
        if ok && img::open_clip(Some(h)) {
            let mut b = Vec::new();
            for v in [20u32, 0, 0, 0, 1] { b.extend_from_slice(&v.to_le_bytes()); }
            for c in w(&p.to_string_lossy()).into_iter().chain([0]) { b.extend_from_slice(&c.to_le_bytes()); }
            img::put(15, &b);
            let _ = windows::Win32::System::DataExchange::CloseClipboard();
        }
    }
}
pub fn exec(h: HWND, f: &str, verb: &str, args: &str) { unsafe { ShellExecuteW(Some(h), PCWSTR(w(verb).as_ptr()), PCWSTR(w(f).as_ptr()), if args.is_empty() { PCWSTR::null() } else { PCWSTR(w(args).as_ptr()) }, None, SW_SHOWNORMAL); } }
pub fn reveal(p: &Path) { unsafe { if let Ok(i) = SHParse(p) { let _ = SHOpenFolderAndSelectItems(i, None, 0); CoTaskMemFree(Some(i as _)); } } }
#[allow(non_snake_case)] unsafe fn SHParse(p: &Path) -> Result<*const Common::ITEMIDLIST> { let mut o = std::ptr::null_mut(); unsafe { SHParseDisplayName(PCWSTR(w(&p.to_string_lossy()).as_ptr()), None, &mut o, 0, None)?; } Ok(o) }
pub fn props(h: HWND, p: &Path) { unsafe { let _ = SHObjectProperties(Some(h), SHOP_FILEPATH, PCWSTR(w(&p.to_string_lossy()).as_ptr()), None); } }
pub fn wallpaper(p: &Path) -> bool { unsafe { let v = w(&p.to_string_lossy()); CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL).and_then(|d| d.SetWallpaper(None, PCWSTR(v.as_ptr()))).is_ok() } }
pub fn open_with(h: HWND, p: &Path) { let v = w(&p.to_string_lossy()); let i = OPENASINFO { pcszFile: PCWSTR(v.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC }; unsafe { let _ = SHOpenWithDialog(Some(h), &i); } }
/// Программы, которые умеют открыть такой файл.
pub fn handlers(p: &Path, run: Option<usize>) -> Vec<String> {
    let mut o = vec![];
    unsafe {
        let ext = w(&format!(".{}", p.extension().unwrap_or_default().to_string_lossy()));
        let Ok(e) = SHAssocEnumHandlers(PCWSTR(ext.as_ptr()), ASSOC_FILTER_RECOMMENDED) else { return o };
        loop {
            let mut a = [None]; let mut n = 0;
            if e.Next(&mut a, Some(&mut n)).is_err() || n == 0 { break; }
            let Some(a) = a[0].take() else { break };
            let Ok(s) = a.GetUIName() else { continue };
            let name = s.to_string().unwrap_or_default(); CoTaskMemFree(Some(s.0 as _));
            if name.contains("RustPhotos") || name == "Фотографии на Rust" { continue; }
            if run == Some(o.len()) {
                if let Ok(d) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w(&p.to_string_lossy()).as_ptr()), None).and_then(|i| i.BindToHandler::<_, IDataObject>(None, &BHID_DataObject)) { let _ = a.Invoke(&d); }
                return o;
            }
            o.push(name);
        }
    }
    o
}
pub fn ask_open(h: HWND) -> Option<PathBuf> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let v = (w("Изображения"), w("*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.tif;*.tiff;*.webp;*.heic;*.avif;*.ico"), w("Все файлы"), w("*.*"));
        d.SetFileTypes(&[Common::COMDLG_FILTERSPEC { pszName: PCWSTR(v.0.as_ptr()), pszSpec: PCWSTR(v.1.as_ptr()) }, Common::COMDLG_FILTERSPEC { pszName: PCWSTR(v.2.as_ptr()), pszSpec: PCWSTR(v.3.as_ptr()) }]).ok()?;
        d.Show(Some(h)).ok()?;
        let s = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let p = PathBuf::from(s.to_string().ok()?); CoTaskMemFree(Some(s.0 as _)); Some(p)
    }
}
pub fn print(h: HWND, p: &Path) {
    unsafe {
        let mut d = PRINTDLGW { lStructSize: size_of::<PRINTDLGW>() as u32, hwndOwner: h, Flags: PD_RETURNDC | PD_NOSELECTION | PD_NOPAGENUMS | PD_USEDEVMODECOPIESANDCOLLATE, nCopies: 1, ..Default::default() };
        if PrintDlgW(&mut d).as_bool() { if let Ok(i) = img::load(p, Some((6000, 6000))) { page(d.hDC, i, &p.file_name().unwrap_or_default().to_string_lossy(), None); } let _ = DeleteDC(d.hDC); }
    }
}
/// Одна страница: картинка по центру листа, целиком.
pub unsafe fn page(dc: HDC, i: Img, name: &str, out: Option<&str>) -> bool {
    unsafe {
        let (pw, ph) = (GetDeviceCaps(Some(dc), HORZRES), GetDeviceCaps(Some(dc), VERTRES));
        let i = if (i.w > i.h) != (pw > ph) { i.turned(1) } else { i };
        let k = (pw as f32 / i.w as f32).min(ph as f32 / i.h as f32);
        let (cw, ch) = ((i.w as f32 * k) as i32, (i.h as f32 * k) as i32);
        let (n, o) = (w(name), out.map(w));
        let di = DOCINFOW { cbSize: size_of::<DOCINFOW>() as i32, lpszDocName: PCWSTR(n.as_ptr()), lpszOutput: o.as_ref().map_or(PCWSTR::null(), |o| PCWSTR(o.as_ptr())), ..Default::default() };
        if StartDocW(dc, &di) <= 0 { return false; }
        StartPage(dc);
        // Прозрачное на бумаге — белое.
        let px: Vec<u8> = i.px.chunks_exact(4).flat_map(|p| { let k = 255 - p[3]; [p[0].saturating_add(k), p[1].saturating_add(k), p[2].saturating_add(k), 0] }).collect();
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: i.w as i32, biHeight: -(i.h as i32), biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        SetStretchBltMode(dc, HALFTONE);
        let r = StretchDIBits(dc, (pw - cw) / 2, (ph - ch) / 2, cw, ch, 0, 0, i.w as i32, i.h as i32, Some(px.as_ptr() as _), &bi, DIB_RGB_COLORS, SRCCOPY);
        EndPage(dc); EndDoc(dc);
        r > 0
    }
}
pub fn text(p: PathBuf) -> Option<Done> { let r = img::load(&p, Some((3000, 3000))).and_then(|i| ocr(&i)); Some(Done::Text(p, r.map_err(|e| e.message()))) }
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn words() { assert_eq!((size(276890).as_str(), size(512).as_str()), ("270.4 КБ", "512 Б")); assert_eq!(exif_date("2024:05:01 12:30:00"), "1 мая 2024 г., 12:30"); assert_eq!(exif_date("?"), "?"); }
    #[test] fn prints_one_page() {
        let p = std::env::temp_dir().join("rustwin-photo.pdf"); let _ = std::fs::remove_file(&p);
        let dc = unsafe { CreateDCW(PCWSTR::null(), PCWSTR(w("Microsoft Print to PDF").as_ptr()), PCWSTR::null(), None) };
        if dc.is_invalid() { eprintln!("нет принтера PDF"); return; }
        assert!(unsafe { page(dc, Img { w: 300, h: 100, px: vec![128; 120000] }, "проба", Some(&p.to_string_lossy())) }); unsafe { let _ = DeleteDC(dc); }
        for _ in 0..50 { if std::fs::metadata(&p).is_ok_and(|m| m.len() > 800) { let _ = std::fs::remove_file(&p); return; } std::thread::sleep(std::time::Duration::from_millis(100)); } panic!("файл не появился");
    }
}
