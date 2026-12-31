//! Меню в стиле Windows 11 из того же описания, что и системное. Клавиши справа отделяются «\t».
use crate::menu::Mi;
use crate::win::{self, App, Ctx, Ev, Frame, Hit, Opts};
use crate::*;
use std::cell::RefCell;
use std::rc::Rc;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Тема меню: 0 — как в системе, 1 — светлая, 2 — тёмная.
pub static THEME: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
fn dark() -> bool { match THEME.load(std::sync::atomic::Ordering::Relaxed) { 1 => false, 2 => true, _ => system_dark() } }

#[derive(Default)] struct Sh { v: [Vec<Mi>; 2], hot: [Option<usize>; 2], done: Option<u32>, open: Option<usize>, w: [f32; 2] }
struct Fly { sh: Rc<RefCell<Sh>>, l: usize, t: Theme }
thread_local!(static WINS: RefCell<Option<([HWND; 2], Rc<RefCell<Sh>>)>> = const { RefCell::new(None) });
fn rh(i: &Mi) -> f32 { if i.text.is_empty() { 5.0 } else { 32.0 } }
fn y_of(v: &[Mi], i: usize) -> f32 { 3.0 + v[..i].iter().map(rh).sum::<f32>() }
fn at(v: &[Mi], y: f32) -> Option<usize> { (0..v.len()).find(|&i| { let a = y_of(v, i); y >= a && y < a + rh(&v[i]) }).filter(|&i| !v[i].text.is_empty()) }
fn next(v: &[Mi], from: Option<usize>, d: i32) -> Option<usize> { let n = v.len() as i32; let mut i = from.map_or(if d > 0 { -1 } else { n }, |x| x as i32); for _ in 0..n { i = (i + d).rem_euclid(n); if v[i as usize].on && !v[i as usize].text.is_empty() { return Some(i as usize); } } None }
/// Размер меню в DIP.
pub fn size(v: &[Mi]) -> (f32, f32) {
    let m = |s: &str, k: f32| s.chars().count() as f32 * k;
    let (mut a, mut b) = (0f32, 0f32);
    for i in v { let (t, k) = i.text.split_once('\t').unwrap_or((&i.text, "")); a = a.max(m(t, 7.6)); b = b.max(if !i.sub.is_empty() { 28.0 } else if k.is_empty() { 0.0 } else { m(k, 6.8) + 28.0 }); }
    ((pad(v) + a + b + 16.0).clamp(140.0, 460.0), 6.0 + v.iter().map(rh).sum::<f32>())
}
fn pad(v: &[Mi]) -> f32 { if v.iter().any(|i| i.check || i.gl != 0) { 38.0 } else { 15.0 } }
impl App for Fly {
    fn theme(&self) -> Theme { self.t }
    fn hit(&self, _: f32, _: f32, _: f32) -> Hit { Hit::Client }
    fn paint(&mut self, g: &mut Gfx, _: &Ctx) {
        let s = self.sh.borrow();
        let (t, v) = (self.t, &s.v[self.l]);
        g.fill(r(0.0, 0.0, g.w, g.h), if t.dark { 0x08FFFFFF } else { 0x60FFFFFF });
        let p = pad(v);
        for (i, k) in v.iter().enumerate() {
            let a = r(0.0, y_of(v, i), g.w, rh(k));
            if k.text.is_empty() { g.hline(0.0, a.y + 2.0, g.w, t.divider); continue; }
            let c = if k.on { t.text } else { t.text_dis };
            if (s.hot[self.l] == Some(i) || (self.l == 0 && s.open == Some(i))) && k.on { g.round(a.inset(4.0, 1.0), 4.0, t.hover); }
            if k.radio && k.check { g.circle(21.0, a.y + 16.0, 2.6, c); } else if k.check { g.glyph(0xE73E, r(9.0, a.y, 24.0, 32.0), 12.0, c); } else if k.gl != 0 { g.glyph(k.gl, r(8.0, a.y, 28.0, 32.0), 16.0, c); }
            let (x, key) = k.text.split_once('\t').unwrap_or((&k.text, ""));
            g.text(x, r(p, a.y, g.w - p - 10.0, 32.0), var(14.0), Al::L, c);
            if !key.is_empty() { g.text(key, r(0.0, a.y, g.w - 14.0, 32.0), var(12.0), Al::R, if k.on { t.text2 } else { c }); }
            if !k.sub.is_empty() { g.glyph(0xE76C, r(g.w - 30.0, a.y, 20.0, 32.0), 10.0, c); }
        }
    }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        let mut s = self.sh.borrow_mut();
        match e {
            Ev::Move(_, y) => { let n = at(&s.v[self.l], y); if s.hot[self.l] != n { s.hot[self.l] = n; cx.redraw(); } }
            Ev::Up(_, y) => if let Some(i) = at(&s.v[self.l], y) { let k = &s.v[self.l][i]; if k.on && k.sub.is_empty() { s.done = Some(k.id); } },
            Ev::Theme => self.t = Theme::new(dark()),
            _ => {}
        }
    }
}
fn wins() -> ([HWND; 2], Rc<RefCell<Sh>>) {
    WINS.with(|w| w.borrow_mut().get_or_insert_with(|| {
        let sh = Rc::new(RefCell::new(Sh::default()));
        let h = [0, 1].map(|l| win::create(Opts { class: "RustWinMenu", title: "", size: (200.0, 100.0), pos: None, icon: 1, resizable: false, caption_h: 0.0, kind: Frame::Flyout }, |_| Box::new(Fly { sh: sh.clone(), l, t: Theme::new(dark()) })).0);
        (h, sh)
    }).clone())
}
/// Показывает меню и ждёт выбора; координаты в DIP окна, результат — id пункта или 0.
pub fn popup(v: Vec<Mi>, x: f32, y: f32, right: bool) -> win::Modal {
    Box::new(move |h| unsafe {
        let (f, sh) = wins();
        // Программа могла сменить тему с прошлого показа.
        thread_local!(static WAS: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) });
        let d = dark();
        if WAS.replace(Some(d)).is_some_and(|x| x != d) { for x in f { SendMessageW(x, WM_SETTINGCHANGE, None, None); } }
        let s = win::scale(h);
        let mut p = POINT { x: (x * s) as i32, y: (y * s) as i32 };
        let _ = ClientToScreen(h, &mut p);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut mi);
        let wa = mi.rcWork;
        let show = |l: usize, px: i32, py: i32, flip: i32| {
            let (a, b) = size(&sh.borrow().v[l]);
            let (cw, ch) = ((a * s) as i32, (b * s).round() as i32);
            let px = if px + cw > wa.right { if l == 1 { flip - cw } else { wa.right - cw } } else { px }.max(wa.left);
            let py = if py + ch > wa.bottom { if l == 0 && py - ch > wa.top { py - ch } else { wa.bottom - ch } } else { py }.max(wa.top);
            sh.borrow_mut().w[l] = a;
            win::popup_show(f[l], px, py, cw, ch, if l == 0 { -(10.0 * s) as i32 } else { 0 }, None);
        };
        *sh.borrow_mut() = Sh { v: [v, vec![]], ..Default::default() };
        let w0 = (size(&sh.borrow().v[0]).0 * s) as i32;
        show(0, if right { p.x - w0 } else { p.x }, p.y, 0);
        let tm = SetTimer(None, 0, 100, None);
        let mut m = MSG::default();
        let open = |i: usize, sel: bool| {
            let q = { let mut b = sh.borrow_mut(); b.open = Some(i); let n = b.v[0][i].sub.iter().map(|k| Mi { id: k.id, text: k.text.clone(), on: k.on, check: k.check, radio: k.radio, def: k.def, gl: k.gl, sub: vec![] }).collect(); b.v[1] = n; b.hot[1] = sel.then(|| next(&b.v[1], None, 1)).flatten(); y_of(&b.v[0], i) };
            let mut rc = RECT::default();
            let _ = GetWindowRect(f[0], &mut rc);
            show(1, rc.right - 3, rc.top + ((q - 3.0) * s) as i32, rc.left + 3);
        };
        let front = GetForegroundWindow();
        while sh.borrow().done.is_none() && GetMessageW(&mut m, None, 0, 0).as_bool() {
            let ours = f.contains(&m.hwnd);
            if GetForegroundWindow() != front { break; }
            // Меню окна без фокуса само следит за щелчком в чужом окне и за Esc.
            if m.message == WM_TIMER && m.hwnd.is_invalid() {
                let dn = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
                let mut c = POINT::default();
                let _ = GetCursorPos(&mut c);
                if (dn(VK_LBUTTON) || dn(VK_RBUTTON)) && GetWindowThreadProcessId(WindowFromPoint(c), None) != windows::Win32::System::Threading::GetCurrentThreadId() { break; }
                if dn(VK_ESCAPE) && front != h { break; }
            }
            match m.message {
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN if !ours => break,
                WM_MOUSEMOVE | WM_NCMOUSEMOVE | WM_LBUTTONUP | WM_RBUTTONUP | WM_CHAR | WM_KEYUP | WM_MOUSEWHEEL if !ours => continue,
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    let l = sh.borrow().open.map_or(0, |_| 1);
                    let mv = |d: i32| { let mut b = sh.borrow_mut(); b.hot[l] = next(&b.v[l], b.hot[l], d); };
                    let pick = || { let b = sh.borrow(); b.hot[l].map(|i| (i, b.v[l][i].id, b.v[l][i].sub.is_empty())) };
                    let shut = || { let _ = sh.borrow_mut().open.take(); win::popup_hide(f[1]); };
                    match VIRTUAL_KEY(m.wParam.0 as u16) {
                        VK_ESCAPE if l == 1 => shut(), VK_LEFT if l == 1 => shut(),
                        VK_ESCAPE | VK_MENU | VK_F10 => break,
                        VK_DOWN | VK_TAB => mv(1), VK_UP => mv(-1),
                        VK_RIGHT => if let Some((i, _, false)) = pick() { open(i, true); },
                        VK_RETURN | VK_SPACE => match pick() { Some((i, _, false)) => open(i, true), Some((_, id, _)) => { sh.borrow_mut().done = Some(id); } None => {} },
                        _ => {}
                    }
                    for x in f { let _ = InvalidateRect(Some(x), None, false); }
                    continue;
                }
                _ => {}
            }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
            if ours && m.message == WM_MOUSEMOVE && m.hwnd == f[0] {
                let (hot, op) = { let b = sh.borrow(); (b.hot[0], b.open) };
                if hot != op && hot.is_some() {
                    let has = !sh.borrow().v[0][hot.unwrap()].sub.is_empty() && sh.borrow().v[0][hot.unwrap()].on;
                    if has { open(hot.unwrap(), false); } else if op.is_some() { sh.borrow_mut().open = None; win::popup_hide(f[1]); }
                    let _ = InvalidateRect(Some(f[0]), None, false);
                }
            }
        }
        let _ = KillTimer(None, tm);
        for x in f { win::popup_hide(x); }
        let c = sh.borrow_mut().done.take().unwrap_or(0);
        *sh.borrow_mut() = Sh::default();
        c
    })
}
