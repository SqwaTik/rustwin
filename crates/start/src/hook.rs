//! Перехват клавиши Win, Win+R, Win+S/Q, Ctrl+Esc и щелчка по кнопке «Пуск».
use std::cell::{Cell, RefCell};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Do { Pass, Start, Run, Search, Eat, Tap }
/// Чистая логика: какие нажатия наши. `Tap` — отпустили Win, ничего больше не нажав.
#[derive(Default)]
pub struct Keys { win: Option<u32>, lone: bool, ate: Vec<u32> }
const LW: u32 = VK_LWIN.0 as u32;
const RW: u32 = VK_RWIN.0 as u32;
impl Keys {
    /// `held` — удерживается ли Win на самом деле (отпускание могли пропустить, например, на экране блокировки).
    pub fn on(&mut self, vk: u32, down: bool, ctrl: bool, alt: bool, shift: bool, held: bool) -> Do {
        if self.win.is_some() && !held && !(vk == LW || vk == RW) { self.win = None; }
        if vk == LW || vk == RW {
            if down {
                if self.win.is_none() || !held { self.win = Some(vk); self.lone = !(ctrl || alt || shift); }
                return Do::Pass;
            }
            let lone = self.lone && self.win == Some(vk);
            self.win = None;
            self.lone = false;
            return if lone { Do::Tap } else { Do::Pass };
        }
        if !down {
            if let Some(i) = self.ate.iter().position(|k| *k == vk) { self.ate.remove(i); return Do::Eat; }
            return Do::Pass;
        }
        if self.ate.contains(&vk) { return Do::Eat; }
        if self.win.is_some() {
            self.lone = false;
            if ctrl || alt || shift { return Do::Pass; }
            let d = match vk { 0x52 => Do::Run, 0x53 | 0x51 => Do::Search, _ => return Do::Pass };
            self.ate.push(vk);
            return d;
        }
        if vk == VK_ESCAPE.0 as u32 && ctrl && !alt && !shift { self.ate.push(vk); return Do::Start; }
        Do::Pass
    }
    pub fn click(&mut self) { self.lone = false; }
}

/// Метка наших собственных нажатий.
const MAGIC: usize = 0x5257_5354;
thread_local! {
    static K: RefCell<Keys> = RefCell::default();
    static TO: Cell<isize> = const { Cell::new(0) };
    static MOUSE: Cell<isize> = const { Cell::new(0) };
    static PRESSED: Cell<bool> = const { Cell::new(false) };
}
fn post(msg: u32) { unsafe { let _ = PostMessageW(Some(HWND(TO.get() as _)), msg, WPARAM(0), LPARAM(0)); } }
/// Пустая клавиша между нажатием и отпусканием Win: система не считает Win нажатой одиноко.
pub fn mask(up: Option<u32>) {
    let k = |vk: u16, f| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: f, dwExtraInfo: MAGIC, ..Default::default() } } };
    let mut v = vec![k(0xE8, KEYBD_EVENT_FLAGS(0)), k(0xE8, KEYEVENTF_KEYUP)];
    if let Some(u) = up { v.push(k(u as u16, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY)); }
    unsafe { SendInput(&v, size_of::<INPUT>() as i32); }
}
extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let i = &*(lp.0 as *const KBDLLHOOKSTRUCT);
            if i.dwExtraInfo != MAGIC {
                let dn = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
                let d = K.with(|k| k.borrow_mut().on(i.vkCode, !i.flags.contains(LLKHF_UP), dn(VK_CONTROL), dn(VK_MENU), dn(VK_SHIFT), dn(VK_LWIN) || dn(VK_RWIN)));
                match d {
                    Do::Pass => {}
                    Do::Tap => { mask(Some(i.vkCode)); post(crate::MSG_START); return LRESULT(1); }
                    Do::Eat => return LRESULT(1),
                    d => {
                        // Win уже нажата, а букву система не увидит: без пустой клавиши она открыла бы свой «Пуск».
                        mask(None);
                        post(match d { Do::Run => crate::MSG_RUN, Do::Search => crate::MSG_SEARCH, _ => crate::MSG_START });
                        return LRESULT(1);
                    }
                }
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}
/// Кнопка «Пуск» на панели задач под этой точкой?
unsafe fn on_start(p: POINT) -> bool {
    let Ok(t) = FindWindowW(w!("Shell_TrayWnd"), None) else { return false };
    let Ok(b) = FindWindowExW(Some(t), None, w!("Start"), None) else { return false };
    let mut r = RECT::default();
    GetWindowRect(b, &mut r).is_ok() && p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom && GetAncestor(WindowFromPoint(p), GA_ROOT) == t
}
extern "system" fn mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && wp.0 as u32 != WM_MOUSEMOVE {
            let p = (*(lp.0 as *const MSLLHOOKSTRUCT)).pt;
            K.with(|k| k.borrow_mut().click());
            match wp.0 as u32 {
                WM_LBUTTONDOWN if on_start(p) => { PRESSED.set(true); return LRESULT(1); }
                WM_LBUTTONUP if PRESSED.replace(false) => { if on_start(p) { mask(None); post(crate::MSG_START); } return LRESULT(1); }
                _ => {}
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}
/// Запускает перехват в отдельном потоке с высоким приоритетом: задержка здесь — задержка всей клавиатуры.
pub fn start(to: HWND) {
    let to = to.0 as isize;
    std::thread::spawn(move || unsafe {
        use windows::Win32::System::Threading::*;
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        TO.set(to);
        let hi = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok().map(|h| HINSTANCE(h.0));
        let mut kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), hi, 0).ok();
        // Перехват мыши нужен только у панели задач: в играх и программах он не должен стоять на пути мыши.
        SetCoalescableTimer(None, 0, 100, None, 40);
        let mut n = 0u32;
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.message != WM_TIMER { continue; }
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let near = FindWindowW(w!("Shell_TrayWnd"), None).ok().and_then(|t| FindWindowExW(Some(t), None, w!("Start"), None).ok()).is_some_and(|b| {
                let mut r = RECT::default();
                GetWindowRect(b, &mut r).is_ok() && p.x > r.left - 500 && p.x < r.right + 500 && p.y > r.top - 260 && p.y < r.bottom + 260
            });
            let on = MOUSE.get();
            if near && on == 0 { if let Ok(h) = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), hi, 0) { MOUSE.set(h.0 as isize); } }
            if !near && on != 0 && !PRESSED.get() { let _ = UnhookWindowsHookEx(HHOOK(on as _)); MOUSE.set(0); }
            // Windows молча снимает перехватчик, если он однажды не успел ответить. Раз в минуту ставим заново.
            n += 1;
            if n % 600 == 0 && GetAsyncKeyState(LW as i32) >= 0 {
                if let Some(h) = kb.take() { let _ = UnhookWindowsHookEx(h); }
                kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), hi, 0).ok();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Прогоняет нажатия: «+W» — нажали, «-W» — отпустили; W — Win, C/A/S — Ctrl, Alt, Shift.
    fn go(s: &str) -> Vec<Do> {
        let mut k = Keys::default();
        let (mut c, mut a, mut sh, mut win) = (false, false, false, false);
        s.split(' ').map(|t| {
            let (d, n) = (t.starts_with('+'), &t[1..]);
            let vk = match n { "W" => LW, "C" => 0xA2, "A" => 0xA4, "S" => 0xA0, "Esc" => 0x1B, "r" => 0x52, "s" => 0x53, "e" => 0x45, _ => panic!() };
            let v = k.on(vk, d, c, a, sh, win);
            match n { "C" => c = d, "A" => a = d, "S" => sh = d, "W" => win = d, _ => {} }
            v
        }).collect()
    }
    use Do::*;
    #[test]
    fn lone_win_opens_start() { assert_eq!(go("+W -W"), [Pass, Tap]); assert_eq!(go("+W +W +W -W"), [Pass, Pass, Pass, Tap]); }
    #[test]
    fn our_chords_are_taken_whole() {
        assert_eq!(go("+W +r +r -r -W"), [Pass, Run, Eat, Eat, Pass]);
        assert_eq!(go("+W +r -W -r"), [Pass, Run, Pass, Eat]);
        assert_eq!(go("+W +s -s -W"), [Pass, Search, Eat, Pass]);
        assert_eq!(go("+C +Esc -Esc -C"), [Pass, Start, Eat, Pass]);
    }
    #[test]
    fn system_chords_stay_with_windows() {
        assert_eq!(go("+W +e -e -W"), [Pass; 4]);
        assert_eq!(go("+W +S +s -s -S -W"), [Pass; 6]);
        assert_eq!(go("+C +W -W -C"), [Pass; 4]);
        assert_eq!(go("+C +S +Esc -Esc -S -C"), [Pass; 6]);
        assert_eq!(go("+r -r +s -s +Esc -Esc"), [Pass; 6]);
    }
    #[test]
    fn missed_release_does_not_stick() {
        let mut k = Keys::default();
        k.on(LW, true, false, false, false, false);
        // Win+L: отпускание ушло на экран блокировки. Обычная «r» после входа — просто буква.
        assert_eq!(k.on(0x52, true, false, false, false, false), Pass);
        k.on(LW, true, false, false, false, false);
        assert_eq!(k.on(LW, false, false, false, false, true), Tap);
    }
}
