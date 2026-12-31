//! Сочетания клавиш, которые Windows держит за собой (Win + V, Win + Shift + S): перехват в отдельном потоке.
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Клавиша, нужны ли Win и Shift, и сообщение, которое получит окно.
#[derive(Clone, Copy)] pub struct Combo { pub vk: u32, pub win: bool, pub shift: bool, pub msg: u32 }
/// Пока включено, стрелки, Enter, Esc и Delete уходят окну `Ev::User(KEYS, код, 0)`, а не программе под ним.
pub static GRAB: AtomicBool = AtomicBool::new(false);
pub const KEYS: u32 = 0x7F;
/// Своя метка, не такая, как у «Пуска»: он должен увидеть нажатие и понять, что Win нажата не одна.
const MAGIC: usize = 0x5257_5355;
thread_local! { static TO: Cell<isize> = const { Cell::new(0) }; static C: RefCell<Vec<Combo>> = const { RefCell::new(vec![]) }; static ATE: RefCell<Vec<u32>> = const { RefCell::new(vec![]) }; }

pub fn find(c: &[Combo], vk: u32, win: bool, shift: bool, other: bool) -> Option<u32> { c.iter().find(|c| c.vk == vk && c.win == win && c.shift == shift && !other).map(|c| c.msg) }
fn post(m: u32, wp: usize) { unsafe { let _ = PostMessageW(Some(HWND(TO.get() as _)), m, WPARAM(wp), LPARAM(0)); } }
extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let i = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        if code == HC_ACTION as i32 && !i.flags.contains(LLKHF_INJECTED) {
            let vk = i.vkCode;
            if i.flags.contains(LLKHF_UP) { if ATE.with(|a| { let mut a = a.borrow_mut(); a.iter().position(|k| *k == vk).map(|i| a.remove(i)) }).is_some() { return LRESULT(1); } }
            else {
                let dn = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
                let eat = |m: u32, w: usize| { ATE.with(|a| { let mut a = a.borrow_mut(); if !a.contains(&vk) { a.push(vk); } }); post(m, w); LRESULT(1) };
                let win = dn(VK_LWIN) || dn(VK_RWIN);
                if let Some(m) = C.with(|c| find(&c.borrow(), vk, win, dn(VK_SHIFT), dn(VK_CONTROL) || dn(VK_MENU))) {
                    // Повтор при удержании не должен открывать и закрывать окно снова и снова.
                    if ATE.with(|a| a.borrow().contains(&vk)) { return LRESULT(1); }
                    if win {
                        let k = |f| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), dwFlags: f, dwExtraInfo: MAGIC, ..Default::default() } } };
                        SendInput(&[k(KEYBD_EVENT_FLAGS(0)), k(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
                    }
                    return eat(m, 0);
                }
                if GRAB.load(Ordering::Relaxed) && !win && matches!(VIRTUAL_KEY(vk as u16), VK_UP | VK_DOWN | VK_HOME | VK_END | VK_RETURN | VK_ESCAPE | VK_DELETE) { return eat(WM_APP + KEYS, vk as usize); }
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}
pub fn start(to: HWND, c: Vec<Combo>) {
    let to = to.0 as isize;
    std::thread::spawn(move || unsafe {
        use windows::Win32::System::Threading::*;
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        TO.set(to); C.with(|x| *x.borrow_mut() = c);
        let hi = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok().map(|h| HINSTANCE(h.0));
        let mut kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), hi, 0).ok();
        // Windows молча снимает перехватчик, который однажды не успел ответить: раз в минуту ставим заново.
        SetTimer(None, 0, 60000, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.message == WM_TIMER { if let Some(h) = kb.take() { let _ = UnhookWindowsHookEx(h); } kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), hi, 0).ok(); }
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn only_exact_chords() {
        let c = [Combo { vk: 0x53, win: true, shift: true, msg: 1 }, Combo { vk: 0x2C, win: false, shift: false, msg: 2 }];
        assert_eq!(find(&c, 0x53, true, true, false), Some(1));
        assert_eq!(find(&c, 0x53, true, false, false), None); assert_eq!(find(&c, 0x53, false, true, false), None); assert_eq!(find(&c, 0x53, true, true, true), None);
        assert_eq!(find(&c, 0x2C, false, false, false), Some(2)); assert_eq!(find(&c, 0x2C, true, false, false), None);
    }
}
