//! Описание, издатель и значок исполняемого файла.
use crate::sys::FileInfo;
use windows::core::PCWSTR;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::w;

pub fn load(path: &str, px: u32) -> FileInfo {
    let (desc, company) = version(path).unwrap_or_default();
    FileInfo { desc, company, icon: file_icon(path, px).map(|p| (px, p)) }
}
fn version(path: &str) -> Option<(String, String)> {
    unsafe {
        let p = w(path);
        let n = GetFileVersionInfoSizeW(PCWSTR(p.as_ptr()), None);
        if n == 0 { return None; }
        let mut b = vec![0u8; n as usize];
        GetFileVersionInfoW(PCWSTR(p.as_ptr()), None, n, b.as_mut_ptr() as _).ok()?;
        let (mut q, mut l) = (std::ptr::null_mut(), 0);
        let mut langs = vec![];
        if VerQueryValueW(b.as_ptr() as _, windows::core::w!("\\VarFileInfo\\Translation"), &mut q, &mut l).as_bool() {
            for t in std::slice::from_raw_parts(q as *const [u16; 2], l as usize / 4) { langs.push(format!("{:04x}{:04x}", t[0], t[1])); }
        }
        langs.extend(["040904b0".into(), "040904e4".into(), "000004b0".into()]);
        let get = |k: &str| langs.iter().find_map(|g| {
            let (mut q, mut l) = (std::ptr::null_mut(), 0);
            let ok = VerQueryValueW(b.as_ptr() as _, PCWSTR(w(&format!("\\StringFileInfo\\{g}\\{k}")).as_ptr()), &mut q, &mut l).as_bool() && l > 0;
            let s = if ok { wingfx::from_w(std::slice::from_raw_parts(q as *const u16, l as usize)).trim().to_string() } else { String::new() };
            (!s.is_empty()).then_some(s)
        }).unwrap_or_default();
        Some((get("FileDescription"), get("CompanyName")))
    }
}
pub fn file_icon(path: &str, px: u32) -> Option<Vec<u8>> {
    unsafe {
        let mut ic = [HICON::default(); 1];
        let mut p = [0u16; 260];
        for (a, b) in p.iter_mut().zip(path.encode_utf16().take(259)) { *a = b; }
        if PrivateExtractIconsW(&p, 0, px as i32, px as i32, Some(&mut ic), None, 0) == 0 || ic[0].is_invalid() {
            let mut s = SHFILEINFOW::default();
            if SHGetFileInfoW(PCWSTR(p.as_ptr()), FILE_ATTRIBUTE_NORMAL, Some(&mut s), size_of_val(&s) as u32, SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES) == 0 { return None; }
            ic[0] = s.hIcon;
        }
        let r = icon_px(ic[0], px);
        let _ = DestroyIcon(ic[0]);
        r
    }
}
/// HICON → BGRA с предумноженной альфой.
pub unsafe fn icon_px(ic: HICON, px: u32) -> Option<Vec<u8>> {
    let dc = CreateCompatibleDC(None);
    let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: px as i32, biHeight: -(px as i32), biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
    let mut bits = std::ptr::null_mut();
    let bmp = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
    let old = SelectObject(dc, bmp.into());
    let _ = DrawIconEx(dc, 0, 0, ic, px as i32, px as i32, 0, None, DI_NORMAL);
    let mut v = std::slice::from_raw_parts(bits as *const u8, (px * px * 4) as usize).to_vec();
    // DrawIconEx уже умножил цвет на альфу; у старых значков альфы нет вовсе.
    if v.chunks_exact(4).all(|c| c[3] == 0) { for c in v.chunks_exact_mut(4) { if c[0] | c[1] | c[2] != 0 { c[3] = 255; } } }
    SelectObject(dc, old);
    let _ = DeleteObject(bmp.into());
    let _ = DeleteDC(dc);
    Some(v)
}
