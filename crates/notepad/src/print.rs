//! Печать обычными средствами Windows: выбор принтера, поля, номера страниц внизу.
use crate::view::Face;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::*;
use windows::Win32::UI::Controls::Dialogs::*;
use wingfx::w;
/// Поля в сотых долях миллиметра.
#[derive(Clone, Copy)] pub struct Page { pub m: RECT, pub land: bool }
impl Default for Page { fn default() -> Page { Page { m: RECT { left: 2000, top: 2500, right: 2000, bottom: 2500 }, land: false } } }
pub fn setup(h: HWND, p: &mut Page) {
    let mut d = PAGESETUPDLGW { lStructSize: size_of::<PAGESETUPDLGW>() as u32, hwndOwner: h, Flags: PSD_MARGINS | PSD_INHUNDREDTHSOFMILLIMETERS, rtMargin: p.m, ..Default::default() };
    unsafe { if PageSetupDlgW(&mut d).as_bool() { p.m = d.rtMargin; p.land = d.ptPaperSize.x > d.ptPaperSize.y; } }
}
pub fn ask(h: HWND, name: &str, text: &str, f: &Face, p: &Page) {
    unsafe {
        let mut d = PRINTDLGW { lStructSize: size_of::<PRINTDLGW>() as u32, hwndOwner: h, Flags: PD_RETURNDC | PD_NOSELECTION | PD_NOPAGENUMS | PD_USEDEVMODECOPIESANDCOLLATE, nCopies: 1, ..Default::default() };
        if PrintDlgW(&mut d).as_bool() { run(d.hDC, name, text, f, p, None); let _ = DeleteDC(d.hDC); }
    }
}
/// Печатает на готовое устройство, возвращает число страниц.
pub unsafe fn run(dc: HDC, name: &str, text: &str, f: &Face, p: &Page, out: Option<&str>) -> u32 {
    unsafe {
        let c = |i| GetDeviceCaps(Some(dc), i);
        let (dx, dy) = (c(LOGPIXELSX), c(LOGPIXELSY));
        let mm = |v: i32, d: i32| v * d / 2540;
        let (ox, oy) = (c(PHYSICALOFFSETX), c(PHYSICALOFFSETY));
        let (l, t) = ((mm(p.m.left, dx) - ox).max(0), (mm(p.m.top, dy) - oy).max(0));
        let (r, b) = ((c(PHYSICALWIDTH) - mm(p.m.right, dx) - ox).min(c(HORZRES)), (c(PHYSICALHEIGHT) - mm(p.m.bottom, dy) - oy).min(c(VERTRES)));
        let ft = CreateFontW(-(f.pt * dy as f32 / 72.0) as i32, 0, 0, 0, if f.bold { 700 } else { 400 }, f.italic as u32, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, DEFAULT_QUALITY, 0, PCWSTR(w(&f.family).as_ptr()));
        let (n, o) = (w(name), out.map(w));
        let di = DOCINFOW { cbSize: size_of::<DOCINFOW>() as i32, lpszDocName: PCWSTR(n.as_ptr()), lpszOutput: o.as_ref().map_or(PCWSTR::null(), |o| PCWSTR(o.as_ptr())), ..Default::default() };
        if StartDocW(dc, &di) <= 0 { let _ = DeleteObject(ft.into()); return 0; }
        let (mut page, mut y, mut lh) = (0, i32::MAX / 2, 0);
        let foot = |page: i32| { let t = w(&format!("Страница {page}")); SetTextAlign(dc, TA_CENTER); let _ = TextOutW(dc, (l + r) / 2, b + lh_of(dc), &t[..t.len() - 1]); SetTextAlign(dc, TA_LEFT); };
        for line in text.split('\n') {
            let u: Vec<u16> = line.replace('\t', "        ").encode_utf16().collect();
            let mut s = 0;
            loop {
                if y + lh > b { if page > 0 { foot(page); EndPage(dc); } StartPage(dc); page += 1; SelectObject(dc, ft.into()); lh = lh_of(dc); y = t; }
                let mut n = fit(dc, &u[s..], r - l);
                if s + n < u.len() { if let Some(k) = u[s..s + n].iter().rposition(|c| *c == 32) { n = k + 1; } }
                let _ = TextOutW(dc, l, y, &u[s..s + n]);
                y += lh; s += n;
                if s >= u.len() { break; }
            }
        }
        foot(page);
        EndPage(dc); EndDoc(dc);
        let _ = DeleteObject(ft.into());
        page as u32
    }
}
unsafe fn lh_of(dc: HDC) -> i32 { let mut m = TEXTMETRICW::default(); unsafe { let _ = GetTextMetricsW(dc, &mut m); } (m.tmHeight + m.tmExternalLeading).max(1) }
unsafe fn fit(dc: HDC, u: &[u16], width: i32) -> usize {
    if u.is_empty() { return 0; }
    let (mut n, mut z) = (0, SIZE::default());
    let k = u.len().min(4000);
    unsafe { let _ = GetTextExtentExPointW(dc, PCWSTR(u.as_ptr()), k as i32, width, Some(&mut n), None, &mut z); }
    (n as usize).clamp(1, k)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn prints_to_pdf_file() {
        let p = std::env::temp_dir().join("rustwin-print.pdf"); let _ = std::fs::remove_file(&p);
        let n = w("Microsoft Print to PDF");
        let dc = unsafe { CreateDCW(PCWSTR::null(), PCWSTR(n.as_ptr()), PCWSTR::null(), None) };
        if dc.is_invalid() { eprintln!("нет принтера PDF"); return; }
        let t = "Строка для печати, довольно длинная, чтобы проверить перенос на следующую строку листа и поля\n".repeat(60);
        let k = unsafe { run(dc, "проба", &t, &Face { family: "Consolas".into(), bold: false, italic: false, pt: 11.0 }, &Page::default(), Some(&p.to_string_lossy())) };
        unsafe { let _ = DeleteDC(dc); }
        assert!(k >= 2, "{k}"); for _ in 0..50 { if std::fs::metadata(&p).is_ok_and(|m| m.len() > 1000) { let _ = std::fs::remove_file(&p); return; } std::thread::sleep(std::time::Duration::from_millis(100)); } panic!("файл не появился");
    }
}
