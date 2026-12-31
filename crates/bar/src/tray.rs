//! Значки у часов. Программы шлют их окну класса `Shell_TrayWnd`: ставим перед настоящим своё,
//! запоминаем значки и передаём всё дальше, поэтому панель Windows остаётся в курсе и её можно вернуть.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use windows::core::w as wl;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::from_w;
use wingfx::icons::{of_hicon, Px};
use wingfx::reg::Key;
use crate::tasks::Tasks;

pub type Id = (isize, u32, u128);
#[derive(Clone, Default)]
pub struct Ico { pub hwnd: isize, pub uid: u32, pub guid: u128, pub cb: u32, pub ver: u32, pub tip: String, pub popup: bool, pub px: Option<Arc<Px>>, pub hidden: bool, pub shown: bool, /// Место на экране: программы спрашивают его, чтобы открыть своё окно рядом.
    pub at: [i32; 4] }
impl Ico { pub fn id(&self) -> Id { (self.hwnd, self.uid, self.guid) } }
pub type Tray = Arc<Mutex<Vec<Ico>>>;
pub static QUIT: AtomicBool = AtomicBool::new(false);

/// Разобранный запрос Shell_NotifyIcon.
#[derive(Default, Debug, PartialEq)]
pub struct Nid { pub msg: u32, pub hwnd: isize, pub uid: u32, pub flags: u32, pub cb: u32, pub icon: u32, pub tip: String, pub state: u32, pub mask: u32, pub ver: u32, pub guid: u128 }
pub fn parse(b: &[u8]) -> Option<Nid> {
    let u = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    if u(0)? != 0x3475_3423 { return None; }
    let s = |o: usize, n: usize| b.get(o..o + n * 2).map(|x| from_w(&x.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())).unwrap_or_default();
    let flags = u(20)?;
    Some(Nid { msg: u(4)?, hwnd: u(12)? as i32 as isize, uid: u(16)?, flags, cb: u(24)?, icon: u(28)?, tip: s(32, 128), state: u(288).unwrap_or(0), mask: u(292).unwrap_or(0), ver: u(808).unwrap_or(0),
        guid: if flags & NIF_GUID.0 != 0 { b.get(944..960).map_or(0, |x| u128::from_le_bytes(x.try_into().unwrap())) } else { 0 } })
}
/// Громкость, сеть, питание и подобные значки самой Windows: их панель рисует сама.
fn builtin(g: u128) -> bool { let b = g.to_le_bytes(); b[4..] == [0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C] && matches!(u32::from_le_bytes(b[..4].try_into().unwrap()), 0x7820_AE73..=0x7820_AE76 | 0x7820_AE82 | 0x7820_AE83) }
/// Применяет запрос к списку; результат — ответ программе.
pub fn apply(v: &mut Vec<Ico>, n: &Nid, icon: &dyn Fn(u32) -> Option<Arc<Px>>, shown: &dyn Fn(&Nid) -> bool) -> bool {
    let at = v.iter().position(|i| if n.guid != 0 { i.guid == n.guid } else { i.hwnd == n.hwnd && i.uid == n.uid });
    let set = |i: &mut Ico| {
        if n.flags & NIF_MESSAGE.0 != 0 { i.cb = n.cb; }
        if n.flags & NIF_ICON.0 != 0 { i.px = icon(n.icon); }
        if n.flags & NIF_TIP.0 != 0 { i.tip = n.tip.clone(); }
        if n.flags & NIF_STATE.0 != 0 && n.mask & NIS_HIDDEN.0 != 0 { i.hidden = n.state & NIS_HIDDEN.0 != 0; }
        // Без этого флага программа новой версии сама показывает подсказку.
        i.popup = i.ver >= 4 && n.flags & NIF_SHOWTIP.0 == 0;
    };
    match (n.msg, at) {
        (0, Some(_)) => false,
        // Правка незнакомого значка: программа добавила его до нашего запуска.
        (0, None) | (1, None) => { if n.msg == 1 && n.flags & NIF_ICON.0 == 0 { return false; } let mut i = Ico { hwnd: n.hwnd, uid: n.uid, guid: n.guid, shown: shown(n), ..Default::default() }; set(&mut i); v.push(i); true }
        (1, Some(k)) => { if n.guid != 0 { v[k].hwnd = n.hwnd; } set(&mut v[k]); true }
        (2, Some(k)) => { v.remove(k); true }
        (4, Some(k)) => { v[k].ver = n.ver; true }
        (3, Some(_)) => true,
        _ => false,
    }
}
/// Держит ли пользователь этот значок на виду: Windows хранит выбор в реестре.
fn promoted(exe: &str, uid: u32, guid: u128) -> bool {
    if crate::test() { return uid == 2; }
    let Some(k) = Key::open(HKEY_CURRENT_USER, r"Control Panel\NotifyIconSettings") else { return false };
    let g = (guid != 0).then(|| format!("{{{:?}}}", windows::core::GUID::from_u128(swap(guid))));
    let tail = |s: &str| s.rsplit_once('}').map_or(s.to_string(), |x| x.1.to_string()).to_lowercase();
    k.subkeys().iter().filter_map(|n| Key::open(HKEY_CURRENT_USER, &format!(r"Control Panel\NotifyIconSettings\{n}"))).any(|k| {
        k.u32("IsPromoted") == Some(1) && match (&g, k.str("IconGuid")) { (Some(a), Some(b)) => a.eq_ignore_ascii_case(&b), _ => k.u32("UID").is_none_or(|u| u == uid) && k.str("ExecutablePath").is_some_and(|p| exe.to_lowercase().ends_with(&tail(&p))) }
    })
}
/// Из порядка байтов в памяти — в порядок записи.
fn swap(g: u128) -> u128 { let b = g.to_le_bytes(); let mut o = b; o[0..4].reverse(); o[4..6].reverse(); o[6..8].reverse(); u128::from_be_bytes(o) }
/// Перечитывает выбор пользователя и убирает значки закрывшихся программ.
pub fn refresh(t: &Tray) -> bool {
    let v: Vec<(Id, bool)> = t.lock().unwrap().iter().map(|i| (i.id(), i.shown)).collect();
    let now: Vec<(Id, bool, Option<bool>)> = v.into_iter().map(|(id, was)| unsafe { let h = HWND(id.0 as _); let live = IsWindow(Some(h)).as_bool(); (id, was, live.then(|| promoted(&exe(h), id.1, id.2))) }).collect();
    let mut g = t.lock().unwrap();
    let mut any = false;
    for (id, was, n) in now { match n { None => { g.retain(|i| i.id() != id); any = true; } Some(p) if p != was => { if let Some(i) = g.iter_mut().find(|i| i.id() == id) { i.shown = p; any = true; } } _ => {} } }
    any
}
/// Убирает значки программ, которые закрылись, не попрощавшись.
pub fn sweep(t: &Tray) -> bool { let mut g = t.lock().unwrap(); let n = g.len(); g.retain(|i| unsafe { IsWindow(Some(HWND(i.hwnd as _))).as_bool() }); g.len() != n }
fn exe(h: HWND) -> String { let mut p = 0; unsafe { GetWindowThreadProcessId(h, Some(&mut p)); } crate::tasks::exe_of(p) }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Click { Down, Up, Dbl, RDown, RUp, Mid, Enter, Leave, Over }
/// Сообщения, которые программа ждёт в ответ на действие мыши.
pub fn replies(k: Click, ver: u32, popup: bool) -> Vec<u32> {
    let n = ver >= 3;
    match k {
        Click::Down => vec![WM_LBUTTONDOWN], Click::Dbl => vec![WM_LBUTTONDBLCLK],
        Click::Up => if n { vec![WM_LBUTTONUP, 0x400] } else { vec![WM_LBUTTONUP] },
        Click::RDown => vec![WM_RBUTTONDOWN], Click::RUp => if n { vec![WM_RBUTTONUP, WM_CONTEXTMENU] } else { vec![WM_RBUTTONUP] },
        Click::Mid => vec![WM_MBUTTONDOWN, WM_MBUTTONUP], Click::Over => vec![WM_MOUSEMOVE],
        Click::Enter => if popup { vec![0x406] } else { vec![] }, Click::Leave => if popup { vec![0x407] } else { vec![] },
    }
}
pub fn click(i: &Ico, k: Click, x: i32, y: i32) {
    if i.cb == 0 { return; }
    unsafe {
        let h = HWND(i.hwnd as _);
        let mut p = 0;
        GetWindowThreadProcessId(h, Some(&mut p));
        // Меню программы должно закрываться щелчком мимо, а для этого ей нужен передний план.
        if !matches!(k, Click::Enter | Click::Leave | Click::Over) { let _ = AllowSetForegroundWindow(p); }
        for m in replies(k, i.ver, i.popup) {
            let (w, l) = if i.ver >= 4 { ((x as u16 as usize) | (y as u16 as usize) << 16, (m & 0xFFFF) as isize | (i.uid as u16 as isize) << 16) } else { (i.uid as usize, m as isize) };
            let _ = SendNotifyMessageW(h, i.cb, WPARAM(w), LPARAM(l));
        }
    }
}

/// Настоящая панель Windows (не наше окно с тем же классом).
pub fn original() -> Option<HWND> {
    unsafe {
        let mut h = HWND::default();
        loop {
            h = FindWindowExW(None, Some(h), wl!("Shell_TrayWnd"), None).ok().filter(|h| !h.is_invalid())?;
            let mut p = 0;
            GetWindowThreadProcessId(h, Some(&mut p));
            if p != GetCurrentProcessId() { return Some(h); }
        }
    }
}
struct Host { to: isize, orig: isize, band: isize, tray: Tray, tasks: Tasks }
thread_local!(static ME: std::cell::RefCell<Option<Host>> = const { std::cell::RefCell::new(None) });
fn state() -> Option<(HWND, HWND, HWND, Tray, Tasks)> { ME.with(|m| m.borrow().as_ref().map(|h| (HWND(h.to as _), HWND(h.orig as _), HWND(h.band as _), h.tray.clone(), h.tasks.clone()))) }
unsafe fn pass(o: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<isize> { let mut r = 0; (SendMessageTimeoutW(o, m, w, l, SMTO_ABORTIFHUNG, 3000, Some(&mut r)).0 != 0).then_some(r as isize) }
/// Запрос «у края экрана» несёт память, доступную только получателю: делаем копию для настоящей панели и возвращаем ответ обратно.
unsafe fn appbar(o: HWND, w: WPARAM, d: &COPYDATASTRUCT) -> Option<isize> {
    let mut b = std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize).to_vec();
    let u = |b: &[u8], o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let send = |b: &[u8]| { let c = COPYDATASTRUCT { dwData: 0, cbData: b.len() as u32, lpData: b.as_ptr() as _ }; pass(o, WM_COPYDATA, w, LPARAM(&c as *const _ as isize)) };
    // Данные запроса 40 байт, номер @40, ручка общей памяти @48, её владелец @56 — одинаково для 32- и 64-разрядных программ.
    if b.len() < 60 || u(&b, 48) == 0 { return send(&b); }
    let (h, pid) = (HANDLE(u(&b, 48) as usize as _), u(&b, 56));
    let p = SHLockShared(h, pid);
    if p.is_null() { return send(&b); }
    let n = u(&b, 0).clamp(40, 64);
    let mut tp = 0;
    GetWindowThreadProcessId(o, Some(&mut tp));
    let c = SHAllocShared(Some(p), n, tp);
    let mut r = None;
    if !c.is_invalid() {
        b[48..52].copy_from_slice(&(c.0 as usize as u32).to_le_bytes());
        b[56..60].copy_from_slice(&tp.to_le_bytes());
        r = send(&b);
        let q = SHLockShared(c, tp);
        if !q.is_null() { std::ptr::copy_nonoverlapping(q as *const u8, p as *mut u8, n as usize); let _ = SHUnlockShared(q); }
        let _ = SHFreeShared(c, tp);
    }
    let _ = SHUnlockShared(p);
    r
}
unsafe fn copydata(w: WPARAM, l: LPARAM) -> LRESULT {
    let Some((to, o, _, tray, _)) = state() else { return LRESULT(0) };
    if l.0 == 0 { return LRESULT(0); }
    let d = &*(l.0 as *const COPYDATASTRUCT);
    if d.lpData.is_null() || d.cbData > 1 << 16 { return LRESULT(0); }
    let b = std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize);
    match d.dwData {
        0 => return LRESULT(appbar(o, w, d).unwrap_or(0)),
        1 => if let Some(n) = parse(b).filter(|n| !builtin(n.guid)) {
            // Значок копируем сразу: после ответа программа вправе его уничтожить.
            let show = |n: &Nid| promoted(&exe(HWND(n.hwnd as _)), n.uid, n.guid);
            let r = { let mut v = tray.lock().unwrap(); apply(&mut v, &n, &|i| of_hicon(HICON(i as usize as _)).map(Arc::new), &show) };
            let _ = PostMessageW(Some(to), WM_APP + crate::TRAY, WPARAM(0), LPARAM(0));
            let q = pass(o, WM_COPYDATA, w, l);
            return LRESULT((r || q.is_some_and(|q| q != 0)) as isize);
        },
        3 if b.len() >= 24 => {
            let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
            let (h, uid, g) = (u(16) as i32 as isize, u(20), b.get(24..40).map_or(0, |x| u128::from_le_bytes(x.try_into().unwrap())));
            let at = tray.lock().unwrap().iter().find(|i| if g != 0 { i.guid == g } else { i.hwnd == h && i.uid == uid }).map(|i| i.at);
            if let Some(a) = at { let (x, y) = if u(4) == 1 { (a[0], a[1]) } else { (a[2] - a[0], a[3] - a[1]) }; return LRESULT((x as u16 as u32 | (y as u16 as u32) << 16) as isize); }
        }
        _ => {}
    }
    LRESULT(pass(o, WM_COPYDATA, w, l).unwrap_or(0))
}
extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_COPYDATA { return copydata(w, l); }
        // Остальные запросы к панели (от её имени говорят многие программы) получает настоящая.
        if m >= WM_USER && m < 0xC000 { if let Some((_, o, ..)) = state() { return LRESULT(pass(o, m, w, l).unwrap_or(0)); } }
        DefWindowProcW(h, m, w, l)
    }
}
/// Прогресс и значки-метки на кнопках: сюда их присылает ITaskbarList3.
extern "system" fn band(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if (WM_USER..0xC000).contains(&m) {
            if let Some((to, o, _, _, t)) = state() {
                let k = w.0 as i32 as isize;
                let mut s = t.lock().unwrap();
                match m {
                    0x440 => { let e = s.prog.entry(k).or_insert((2, 0.0)); if e.0 < 2 { e.0 = 2; } e.1 = (l.0 as u32 as f32 / 65535.0).clamp(0.0, 1.0); }
                    0x441 => if l.0 == 0 { s.prog.remove(&k); } else { s.prog.entry(k).or_insert((0, 0.0)).0 = l.0 as u32; },
                    0x44F => match (l.0 != 0).then(|| of_hicon(HICON(l.0 as _))).flatten() { Some(p) => { s.badge.insert(k, Arc::new(p)); } None => { s.badge.remove(&k); } },
                    _ => {}
                }
                drop(s);
                if matches!(m, 0x440 | 0x441 | 0x44F) { let _ = PostMessageW(Some(to), WM_APP + crate::TASKS, WPARAM(0), LPARAM(0)); }
                let b = HWND(GetPropW(o, wl!("TaskbandHWND")).0);
                return LRESULT(if b.is_invalid() { 0 } else { pass(b, m, w, l).unwrap_or(0) });
            }
        }
        DefWindowProcW(h, m, w, l)
    }
}
unsafe extern "system" fn shown(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj == OBJID_WINDOW.0 { if let Some((to, o, ..)) = state() { if h == o { let _ = PostMessageW(Some(to), WM_APP + crate::SHOWN, WPARAM(0), LPARAM(0)); } } }
}
/// Поток нашего окна-посредника. Оно существует, только пока жива настоящая панель:
/// иначе Проводник Windows при перезапуске решил бы, что панель уже есть.
pub fn host(to: HWND, tray: Tray, tasks: Tasks) {
    let to = to.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        for (n, p) in [(wl!("Shell_TrayWnd"), proc as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT), (wl!("TrayNotifyWnd"), proc), (wl!("RustWinBarBand"), band)] { RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(p), lpszClassName: n, ..Default::default() }); }
        let created = RegisterWindowMessageW(wl!("TaskbarCreated"));
        while !QUIT.load(Relaxed) {
            let Some(o) = original() else { Sleep(200); continue };
            let mut pid = 0;
            GetWindowThreadProcessId(o, Some(&mut pid));
            let Ok(live) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { Sleep(1000); continue };
            let mut r = RECT::default();
            let _ = GetWindowRect(o, &mut r);
            let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let mk = |c, ex, st, p: Option<HWND>| CreateWindowExW(ex, c, None, st, r.left, r.top, r.right - r.left, r.bottom - r.top, p, None, None, None).unwrap_or_default();
            let b = mk(wl!("RustWinBarBand"), WS_EX_TOOLWINDOW, WS_POPUP, None);
            ME.with(|m| *m.borrow_mut() = Some(Host { to, orig: o.0 as isize, band: b.0 as isize, tray: tray.clone(), tasks: tasks.clone() }));
            let f = mk(wl!("Shell_TrayWnd"), ex, WS_POPUP, None);
            mk(wl!("TrayNotifyWnd"), WINDOW_EX_STYLE(0), WS_CHILD, Some(f));
            let _ = SetPropW(f, wl!("TaskbandHWND"), Some(HANDLE(b.0)));
            for (h, m) in [(f, WM_COPYDATA), (f, created), (b, 0x440), (b, 0x441), (b, 0x44F)] { let _ = ChangeWindowMessageFilterEx(h, m, MSGFLT_ALLOW, None); }
            let hook = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(shown), pid, 0, WINEVENT_OUTOFCONTEXT);
            let top = || { if FindWindowW(wl!("Shell_TrayWnd"), None).ok() != Some(f) { let _ = SetWindowPos(f, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); } };
            top();
            // Программы в ответ пришлют свои значки заново.
            let _ = PostMessageW(Some(HWND_BROADCAST), created, WPARAM(0), LPARAM(0));
            while !QUIT.load(Relaxed) && IsWindow(Some(o)).as_bool() {
                if MsgWaitForMultipleObjects(Some(&[live]), false, 1000, QS_ALLINPUT) == WAIT_OBJECT_0 { break; }
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); }
                top();
            }
            let _ = UnhookWinEvent(hook);
            let _ = RemovePropW(f, wl!("TaskbandHWND"));
            let _ = DestroyWindow(f);
            let _ = DestroyWindow(b);
            ME.with(|m| *m.borrow_mut() = None);
            let _ = CloseHandle(live);
            // Панель перезапускается: программы пришлют значки заново, старые больше не нужны.
            if !QUIT.load(Relaxed) { tray.lock().unwrap().clear(); let _ = PostMessageW(Some(HWND(to as _)), WM_APP + crate::TRAY, WPARAM(0), LPARAM(0)); }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn blob(msg: u32, hwnd: u32, uid: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 976];
        for (o, v) in [(0, 0x3475_3423u32), (4, msg), (8, 956), (12, hwnd), (16, uid), (20, flags), (24, 0x8001), (28, 77), (808, 4)] { b[o..o + 4].copy_from_slice(&v.to_le_bytes()); }
        for (i, c) in tip.encode_utf16().enumerate() { b[32 + i * 2..34 + i * 2].copy_from_slice(&c.to_le_bytes()); }
        b
    }
    #[test] fn icon_life() {
        let mut v = vec![];
        let mut go = |b: Vec<u8>| { let n = parse(&b).unwrap(); (apply(&mut v, &n, &|_| None, &|_| true), v.clone()) };
        let (r, l) = go(blob(0, 5, 1, 7, "Привет"));
        assert!(r && l.len() == 1 && l[0].tip == "Привет" && l[0].cb == 0x8001 && l[0].shown);
        assert!(!go(blob(0, 5, 1, 7, "")).0, "второе добавление не проходит");
        assert_eq!(go(blob(4, 5, 1, 0, "")).1[0].ver, 4);
        let (r, l) = go(blob(1, 5, 1, 4, "Новое"));
        assert!(r && l[0].tip == "Новое" && l[0].cb == 0x8001 && l[0].popup);
        assert_eq!(go(blob(1, 6, 9, 2, "")).1.len(), 2, "правка незнакомого значка добавляет его");
        assert_eq!(go(blob(2, 5, 1, 0, "")).1.len(), 1);
        assert!(!go(blob(2, 5, 1, 0, "")).0);
        assert!(parse(&[0; 64]).is_none() && parse(&[]).is_none());
    }
    #[test] fn click_messages() {
        assert_eq!(replies(Click::Up, 0, false), [WM_LBUTTONUP]);
        assert_eq!(replies(Click::Up, 4, false), [WM_LBUTTONUP, 0x400]);
        assert_eq!(replies(Click::RUp, 4, false), [WM_RBUTTONUP, WM_CONTEXTMENU]);
        assert!(replies(Click::Enter, 4, false).is_empty());
    }
    #[test] fn windows_own_icons() {
        let g = |s: &str| { let g = windows::core::GUID::try_from(s).unwrap(); let mut b = [0u8; 16]; b[..4].copy_from_slice(&g.data1.to_le_bytes()); b[4..6].copy_from_slice(&g.data2.to_le_bytes()); b[6..8].copy_from_slice(&g.data3.to_le_bytes()); b[8..].copy_from_slice(&g.data4); u128::from_le_bytes(b) };
        assert!(builtin(g("7820AE73-23E3-4229-82C1-E41CB67D5B9C")) && !builtin(g("7820AE78-23E3-4229-82C1-E41CB67D5B9C")) && !builtin(0));
        assert_eq!(format!("{:?}", windows::core::GUID::from_u128(swap(g("7820AE73-23E3-4229-82C1-E41CB67D5B9C")))), "7820AE73-23E3-4229-82C1-E41CB67D5B9C");
    }
}
