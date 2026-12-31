//! Окно «Выполнить». Шаблон окна берётся из самой Windows, поэтому оно выглядит так же; логика наша.
use crate::{apps::expand, launch};
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::core::{w as wl, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::reg::Key;
use wingfx::w;

static OPEN: AtomicIsize = AtomicIsize::new(0);
const MRU: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\RunMRU";
const EDIT: i32 = 0x300A;

/// История: порядок букв в MRUList, значение «команда\1».
pub fn history() -> Vec<String> {
    let Some(k) = Key::open(HKEY_CURRENT_USER, MRU) else { return vec![] };
    k.str("MRUList").unwrap_or_default().chars().filter_map(|c| k.str(&c.to_string())).map(|s| s.strip_suffix("\\1").map(str::to_string).unwrap_or(s)).collect()
}
/// Новый порядок после команды `c`: (буква, MRUList).
pub fn remember(list: &str, have: &dyn Fn(char) -> Option<String>, c: &str) -> (char, String) {
    let l = list.chars().find(|x| have(*x).is_some_and(|h| h.eq_ignore_ascii_case(c)))
        .or_else(|| ('a'..='z').find(|x| !list.contains(*x)))
        .or_else(|| list.chars().last()).unwrap_or('a');
    (l, std::iter::once(l).chain(list.chars().filter(|x| *x != l)).collect())
}
fn save(c: &str) {
    if launch::test() { return; }
    let Ok(k) = Key::create(HKEY_CURRENT_USER, MRU, KEY_READ | KEY_SET_VALUE) else { return };
    let v = format!("{c}\\1");
    let (l, m) = remember(&k.str("MRUList").unwrap_or_default(), &|x| k.str(&x.to_string()), &v);
    let _ = k.set_str(&l.to_string(), &v).and_then(|_| k.set_str("MRUList", &m));
}
pub fn is_open() -> bool { OPEN.load(Ordering::Relaxed) != 0 }
pub fn open(done: impl FnOnce() + Send + 'static) {
    let h = OPEN.load(Ordering::Relaxed);
    if h != 0 { if h != 1 { unsafe { let _ = SetForegroundWindow(HWND(h as _)); } } return; }
    OPEN.store(1, Ordering::Relaxed);
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(m) = LoadLibraryExW(wl!("shell32.dll"), None, LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_SEARCH_SYSTEM32) {
            DialogBoxParamW(Some(HINSTANCE(m.0)), PCWSTR(1003 as _), None, Some(proc), LPARAM(0));
        }
        OPEN.store(0, Ordering::Relaxed);
        done();
    });
}
unsafe fn text(h: HWND) -> String { let mut b = [0u16; 2048]; let n = GetDlgItemTextW(h, EDIT, &mut b); String::from_utf16_lossy(&b[..n as usize]) }
unsafe fn enable(h: HWND, on: bool) { if let Ok(b) = GetDlgItem(Some(h), 1) { let _ = EnableWindow(b, on); } }
extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, _lp: LPARAM) -> isize {
    unsafe {
        match m {
            WM_INITDIALOG => {
                OPEN.store(h.0 as isize, Ordering::Relaxed);
                let s = LoadLibraryExW(wl!("shell32.dll"), None, LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_SEARCH_SYSTEM32).ok().map(|m| HINSTANCE(m.0));
                let ico = |x, y| LoadImageW(s, PCWSTR(25 as _), IMAGE_ICON, GetSystemMetrics(x), GetSystemMetrics(y), LR_SHARED).map_or(0, |i| i.0 as isize);
                SendDlgItemMessageW(h, 0x3009, STM_SETICON, WPARAM(ico(SM_CXICON, SM_CYICON) as usize), LPARAM(0));
                SendMessageW(h, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(ico(SM_CXSMICON, SM_CYSMICON))));
                SendMessageW(h, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(ico(SM_CXICON, SM_CYICON))));
                // Строка «задание будет создано с правами администратора» — только когда это правда.
                let adm = IsUserAnAdmin().as_bool();
                for i in [0x3010, 0x3012] { if let Ok(c) = GetDlgItem(Some(h), i) { let _ = ShowWindow(c, if adm { SW_SHOW } else { SW_HIDE }); } }
                let hist = history();
                for c in &hist { SendDlgItemMessageW(h, EDIT, CB_ADDSTRING, WPARAM(0), LPARAM(w(c).as_ptr() as isize)); }
                if !hist.is_empty() { SendDlgItemMessageW(h, EDIT, CB_SETCURSEL, WPARAM(0), LPARAM(0)); }
                if let Some(e) = GetDlgItem(Some(h), EDIT).ok().and_then(|c| GetWindow(c, GW_CHILD).ok()) { let _ = SHAutoComplete(e, SHACF_FILESYSTEM | SHACF_URLALL); }
                let ih = SendDlgItemMessageW(h, EDIT, CB_GETITEMHEIGHT, WPARAM(usize::MAX), LPARAM(0)).0;
                SendDlgItemMessageW(h, EDIT, CB_SETITEMHEIGHT, WPARAM(usize::MAX), LPARAM(ih + 2));
                enable(h, !hist.is_empty());
                let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY), &mut mi);
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                let g = windows::Win32::UI::HiDpi::GetDpiForWindow(h) as i32 / 10;
                let _ = SetWindowPos(h, None, mi.rcWork.left + g, mi.rcWork.bottom - (r.bottom - r.top) - g, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
                if !launch::test() { crate::front(h); }
                if let Ok(c) = GetDlgItem(Some(h), EDIT) { let _ = SetFocus(Some(c)); }
                0
            }
            WM_COMMAND => {
                let (id, code) = ((wp.0 & 0xFFFF) as i32, (wp.0 >> 16) as u32);
                match id {
                    1 => go(h),
                    2 => { let _ = EndDialog(h, 0); }
                    0x3000 => browse(h),
                    EDIT if code == CBN_EDITCHANGE => enable(h, !text(h).trim().is_empty()),
                    EDIT if code == CBN_SELCHANGE => enable(h, true),
                    _ => return 0,
                }
                1
            }
            // Верх окна белый, полоса с кнопками серая — как рисует сама Windows.
            WM_ERASEBKGND => {
                let dc = HDC(wp.0 as _);
                let (mut c, mut b) = (RECT::default(), RECT::default());
                let _ = GetClientRect(h, &mut c);
                if let Ok(k) = GetDlgItem(Some(h), 1) { let _ = GetWindowRect(k, &mut b); }
                let mut p = [POINT { x: b.left, y: b.top }];
                MapWindowPoints(None, Some(h), &mut p);
                let y = p[0].y - windows::Win32::UI::HiDpi::GetDpiForWindow(h) as i32 * 20 / 96;
                FillRect(dc, &c, GetSysColorBrush(COLOR_3DFACE));
                FillRect(dc, &RECT { left: 1, top: 1, right: c.right - 1, bottom: y + 1 }, GetSysColorBrush(COLOR_WINDOW));
                SetWindowLongPtrW(h, WINDOW_LONG_PTR_INDEX(0), 1);
                1
            }
            WM_CTLCOLORSTATIC => { SetBkMode(HDC(wp.0 as _), TRANSPARENT); GetSysColorBrush(COLOR_WINDOW).0 as isize }
            WM_CLOSE => { let _ = EndDialog(h, 0); 1 }
            _ => 0,
        }
    }
}
unsafe fn go(h: HWND) {
    let t = text(h);
    let t = t.trim();
    if t.is_empty() { return; }
    // Ctrl+Shift+Enter — от имени администратора.
    let admin = GetKeyState(VK_CONTROL.0 as i32) < 0 && GetKeyState(VK_SHIFT.0 as i32) < 0;
    let (f, a) = launch::split(&expand(t));
    if launch::test() { launch::command(t, admin); let _ = EndDialog(h, 1); return; }
    let _ = ShowWindow(h, SW_HIDE);
    match launch::shell(Some(h), &f, &a, admin, true) {
        Ok(()) => { save(t); let _ = EndDialog(h, 1); }
        Err(e) => {
            let _ = ShowWindow(h, SW_SHOW);
            if e != ERROR_CANCELLED {
                let s = if matches!(e, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) { format!("Не удается найти \"{f}\". Проверьте, правильно ли указано имя и повторите попытку.") } else { windows::core::Error::from_hresult(e.to_hresult()).message() };
                MessageBoxW(Some(h), PCWSTR(w(&s).as_ptr()), PCWSTR(w(&f).as_ptr()), MB_OK | MB_ICONERROR);
            }
            if let Ok(c) = GetDlgItem(Some(h), EDIT) { let _ = SetFocus(Some(c)); SendMessageW(c, CB_SETEDITSEL, Some(WPARAM(0)), Some(LPARAM(-1isize << 16))); }
        }
    }
}
unsafe fn browse(h: HWND) {
    let f = w("Программы\0*.exe;*.pif;*.com;*.bat;*.cmd\0Все файлы\0*.*\0");
    let mut b = [0u16; 2048];
    let mut o = OPENFILENAMEW { lStructSize: size_of::<OPENFILENAMEW>() as u32, hwndOwner: h, lpstrFilter: PCWSTR(f.as_ptr()), lpstrFile: windows::core::PWSTR(b.as_mut_ptr()), nMaxFile: 2048, lpstrTitle: wl!("Обзор"), Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_NODEREFERENCELINKS, ..Default::default() };
    if GetOpenFileNameW(&mut o).as_bool() {
        let p = wingfx::from_w(&b);
        let _ = SetDlgItemTextW(h, EDIT, PCWSTR(w(&if p.contains(' ') { format!("\"{p}\"") } else { p }).as_ptr()));
        enable(h, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_order_matches_windows() {
        let have = |c: char| match c { 'a' => Some("cmd\\1".to_string()), 'b' => Some("regedit\\1".into()), _ => None };
        assert_eq!(remember("", &|_| None, "x"), ('a', "a".into()));
        assert_eq!(remember("ba", &have, "CMD\\1"), ('a', "ab".into()));
        assert_eq!(remember("ba", &have, "calc\\1"), ('c', "cba".into()));
        let full: String = ('a'..='z').collect();
        assert_eq!(remember(&full, &|_| None, "x").0, 'z');
    }
}
