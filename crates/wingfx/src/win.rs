//! Окно с собственным заголовком. Модальные вещи (меню, системные диалоги) приложение
//! отдаёт наружу через `modal`, чтобы вложенный цикл сообщений не застал его состояние занятым.
use crate::*;
use crate::reg::Key;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use std::cell::{Cell, RefCell};
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit { Client, Caption, Min, Max, Close }
pub enum Ev {
    Move(f32, f32), Leave, Down(f32, f32, bool), Up(f32, f32), RDown(f32, f32), RUp(f32, f32),
    Wheel(f32), HWheel(f32), Key(u32), Char(char), Timer(usize), User(u32, usize, isize),
    Focus(bool), Theme, Size(bool), Modal(u32), Destroy,
    /// Средняя кнопка; боковые кнопки мыши (`true` — вперёд); данные от другой копии программы.
    Middle(f32, f32), Side(bool), Data(Vec<u8>),
    /// Файлы, перетащенные на окно (нужен `DragAcceptFiles`).
    Files(Vec<String>),
}
pub type Modal = Box<dyn FnOnce(HWND) -> u32>;
pub trait App {
    fn paint(&mut self, g: &mut Gfx, cx: &Ctx);
    fn event(&mut self, e: Ev, cx: &Ctx);
    fn hit(&self, x: f32, y: f32, w: f32) -> Hit;
    fn modal(&mut self) -> Option<Modal> { None }
    fn theme(&self) -> Theme;
    fn min_size(&self) -> (f32, f32) { (480.0, 360.0) }
    fn cursor(&self) -> Option<PCWSTR> { None }
    /// `false` — окно не закрывать.
    fn close(&mut self, _cx: &Ctx) -> bool { true }
}
pub struct Ctx { pub hwnd: HWND, pub cap: Option<Hit>, pub cap_down: Option<Hit>, pub active: bool, pub max: bool }
impl Ctx {
    pub fn redraw(&self) { unsafe { let _ = InvalidateRect(Some(self.hwnd), None, false); } }
    pub fn capture(&self, on: bool) { unsafe { if on { SetCapture(self.hwnd); } else { let _ = ReleaseCapture(); } } }
}
pub struct Opts<'a> { pub class: &'a str, pub title: &'a str, pub size: (f32, f32), pub pos: Option<(i32, i32, i32, i32, bool)>, pub icon: u16, pub resizable: bool, pub caption_h: f32, pub kind: Frame }
/// Обычное окно; всплывающая панель, которая забирает фокус; всплывающее меню без фокуса.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Frame { Normal, Panel, Flyout,
    /// Окно поверх всего рабочего стола: без скругления и размытия.
    Cover,
    /// Полоса у края экрана: поверх окон, без скругления, фокус не забирает.
    Bar }

struct State { app: RefCell<Box<dyn App>>, g: RefCell<Option<Gfx>>, cap: Cell<Option<Hit>>, down: Cell<Option<Hit>>, active: Cell<bool>, track: Cell<bool>, kind: Frame, resizable: bool, slide: Cell<Option<Slide>> }
#[derive(Clone, Copy)]
struct Slide { t0: std::time::Instant, ms: f32, x: i32, y: i32, dy: i32 }
const WM_SLIDE: u32 = WM_APP + 0x101;

thread_local!(static ST: RefCell<Vec<(isize, std::rc::Rc<State>)>> = const { RefCell::new(Vec::new()) });
fn st(h: HWND) -> Option<std::rc::Rc<State>> { ST.with(|s| s.borrow().iter().find(|x| x.0 == h.0 as isize).map(|x| x.1.clone())) }

pub fn scale(h: HWND) -> f32 { unsafe { GetDpiForWindow(h).max(96) as f32 / 96.0 } }

/// Тёмные системные меню и рамка окна.
pub fn apply_theme(h: HWND, dark: bool) { theme_as(h, dark, Frame::Normal) }
/// Размытый фон панелей и меню. Обычный DWMSBT_TRANSIENTWINDOW без фокуса становится ровным серым, а меню фокуса не получает никогда.
unsafe fn acrylic(h: HWND, dark: bool, bar: bool) {
    #[repr(C)]
    struct Accent { state: u32, flags: u32, color: u32, anim: u32 }
    #[repr(C)]
    struct Data { attr: u32, data: *mut Accent, size: usize }
    unsafe {
        // Если прозрачность в Windows выключена, фон сплошной.
        let clear = Key::open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").and_then(|k| k.u32("EnableTransparency")) != Some(0);
        let c = match (dark, bar) { (true, false) => 0x2C2C2C, (true, true) => 0x202020, (false, false) => 0xF6F6F6, _ => 0xF0F0F0 };
        let mut a = Accent { state: if clear { 4 } else { 1 }, flags: 0, color: c | if clear { 0xEC000000 } else { 0xFF000000 }, anim: 0 };
        let Ok(u) = LoadLibraryExW(windows::core::w!("user32.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        if let Some(f) = GetProcAddress(u, windows::core::s!("SetWindowCompositionAttribute")) {
            let f: extern "system" fn(HWND, *mut Data) -> BOOL = std::mem::transmute(f);
            let _ = f(h, &mut Data { attr: 19, data: &mut a, size: size_of::<Accent>() });
        }
    }
}
fn theme_as(h: HWND, dark: bool, kind: Frame) {
    unsafe {
        let v = BOOL::from(dark);
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &v as *const _ as _, 4);
        let back = if kind == Frame::Normal { DWMSBT_MAINWINDOW } else { DWMSBT_NONE };
        let _ = DwmSetWindowAttribute(h, DWMWA_SYSTEMBACKDROP_TYPE, &back as *const _ as _, 4);
        if kind == Frame::Cover || kind == Frame::Bar { let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_DONOTROUND as *const _ as _, 4); let _ = DwmSetWindowAttribute(h, DWMWA_TRANSITIONS_FORCEDISABLED, &BOOL(1) as *const _ as _, 4); if kind == Frame::Bar { acrylic(h, dark, true); } }
        else if kind != Frame::Normal { let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND as *const _ as _, 4); acrylic(h, dark, false); }
        if let Ok(ux) = LoadLibraryExW(windows::core::w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) {
            if let Some(f) = GetProcAddress(ux, windows::core::PCSTR(135 as _)) {
                let f: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
                f(if dark { 2 } else { 3 }); // ForceDark / ForceLight
            }
            if let Some(f) = GetProcAddress(ux, windows::core::PCSTR(136 as _)) {
                let f: extern "system" fn() = std::mem::transmute(f);
                f();
            }
        }
    }
}

pub fn run(o: Opts, make: impl FnOnce(HWND) -> Box<dyn App>) {
    let (h, show) = create(o, make);
    unsafe {
        paint(h);
        let _ = ShowWindow(h, show);
    }
    pump();
}
/// Цикл сообщений потока; по выходе освобождает окна.
pub fn pump() {
    unsafe {
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    // Direct3D ждёт свои потоки: освобождать его надо здесь, а не в деструкторах при выгрузке процесса.
    let last = ST.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(last);
}
pub fn create(o: Opts, make: impl FnOnce(HWND) -> Box<dyn App>) -> (HWND, SHOW_WINDOW_CMD) {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let cls = w(o.class);
        let ico = |m| LoadImageW(Some(hi), PCWSTR(o.icon as usize as _), IMAGE_ICON, GetSystemMetrics(m), GetSystemMetrics(m), LR_SHARED).map(|h| HICON(h.0)).unwrap_or_default();
        let wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: hi,
            hIcon: ico(SM_CXICON), hIconSm: ico(SM_CXSMICON), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: PCWSTR(cls.as_ptr()), ..Default::default() };
        RegisterClassExW(&wc);
        let mut style = WS_OVERLAPPEDWINDOW;
        if !o.resizable { style &= !(WS_THICKFRAME | WS_MAXIMIZEBOX); }
        let mut ex = WS_EX_NOREDIRECTIONBITMAP;
        if o.kind != Frame::Normal { style = WS_POPUP; ex |= WS_EX_TOOLWINDOW | WS_EX_TOPMOST; }
        if matches!(o.kind, Frame::Flyout | Frame::Bar) { ex |= WS_EX_NOACTIVATE; }
        let h = CreateWindowExW(ex, PCWSTR(cls.as_ptr()), PCWSTR(w(o.title).as_ptr()), style, CW_USEDEFAULT, CW_USEDEFAULT, 100, 100, None, None, Some(hi), None).expect("окно");
        let s = scale(h);
        let mut show = SW_SHOWDEFAULT;
        match o.pos {
            Some((x, y, cw, ch, m)) if !MonitorFromRect(&RECT { left: x, top: y, right: x + cw, bottom: y + ch }, MONITOR_DEFAULTTONULL).is_invalid() => {
                let _ = SetWindowPos(h, None, x, y, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE);
                if m { show = SW_SHOWMAXIMIZED; }
            }
            _ => {
                let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY), &mut mi);
                let a = mi.rcWork;
                let (cw, ch) = (((o.size.0 * s) as i32).min(a.right - a.left), ((o.size.1 * s) as i32).min(a.bottom - a.top));
                let _ = SetWindowPos(h, None, a.left + (a.right - a.left - cw) / 2, a.top + (a.bottom - a.top - ch) / 2, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        if o.kind == Frame::Normal {
        // Меню окна создаётся вместе с WS_SYSMENU и остаётся; сам стиль снимаем, иначе DWM рисует под нашими кнопками свои.
        let _ = GetSystemMenu(h, false);
        SetWindowLongPtrW(h, GWL_STYLE, GetWindowLongPtrW(h, GWL_STYLE) & !(WS_SYSMENU.0 as isize));
        }
        let app = make(h);
        theme_as(h, app.theme().dark, o.kind);
        let _ = DwmExtendFrameIntoClientArea(h, &MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 });
        let state = std::rc::Rc::new(State { app: RefCell::new(app), g: RefCell::new(None), cap: Cell::new(None), down: Cell::new(None), active: Cell::new(true), track: Cell::new(false), kind: o.kind, resizable: o.resizable, slide: Cell::new(None) });
        ST.with(|s| s.borrow_mut().push((h.0 as isize, state)));
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        (h, show)
    }
}
/// Показывает всплывающее окно (координаты в пикселях экрана). `slide` — на сколько пикселей оно выезжает
/// снизу; `below` — окно (панель задач), из-под которого оно должно появляться.
pub fn popup_show(h: HWND, x: i32, y: i32, cw: i32, ch: i32, slide: i32, below: Option<HWND>) {
    let Some(s) = st(h) else { return };
    unsafe {
        let mut on = BOOL(1);
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let anim = on.as_bool() && slide != 0;
        let _ = SetWindowPos(h, None, x, y + if anim { slide } else { 0 }, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE);
        paint(h);
        let _ = SetWindowPos(h, Some(below.unwrap_or(HWND_TOPMOST)), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        s.slide.set(anim.then(|| Slide { t0: std::time::Instant::now(), ms: 180.0, x, y, dy: slide }));
        if anim { let _ = PostMessageW(Some(h), WM_SLIDE, WPARAM(0), LPARAM(0)); }
    }
}
/// Скрытому окну Direct3D не нужен: отдаём память, при следующем показе всё создастся заново.
pub fn unload(h: HWND) { if let Some(s) = st(h) { if let Ok(mut g) = s.g.try_borrow_mut() { *g = None; } } unsafe { use windows::Win32::System::Threading::*; let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX); } }
pub fn popup_hide(h: HWND) {
    if let Some(s) = st(h) {
        s.slide.set(None);
        unsafe { let _ = ShowWindow(h, SW_HIDE); }
        if let Ok(mut g) = s.g.try_borrow_mut() { if let Some(g) = g.as_mut() { g.trim(); } };
    }
}
unsafe fn slide_step(h: HWND, s: &State) {
    let Some(a) = s.slide.get() else { return };
    let _ = DwmFlush();
    let t = (a.t0.elapsed().as_secs_f32() * 1000.0 / a.ms).min(1.0);
    let k = (1.0 - t).powi(4);
    let _ = SetWindowPos(h, None, a.x, a.y + (a.dy as f32 * k).round() as i32, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    // Набор текста не должен ждать конца анимации.
    let mut m = MSG::default();
    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE | PM_QS_INPUT).as_bool() { let _ = TranslateMessage(&m); DispatchMessageW(&m); }
    let _ = UpdateWindow(h);
    if t < 1.0 { if s.slide.get().is_some() { let _ = PostMessageW(Some(h), WM_SLIDE, WPARAM(0), LPARAM(0)); } } else { s.slide.set(None); }
}

fn ctx(h: HWND, s: &State) -> Ctx { Ctx { hwnd: h, cap: s.cap.get(), cap_down: s.down.get(), active: s.active.get(), max: unsafe { IsZoomed(h).as_bool() } } }

fn send(h: HWND, e: Ev) {
    let Some(s) = st(h) else { return };
    let c = ctx(h, &s);
    let m = {
        let Ok(mut a) = s.app.try_borrow_mut() else { return };
        a.event(e, &c);
        a.modal()
    };
    if let Some(m) = m {
        let v = m(h);
        send(h, Ev::Modal(v));
    }
}

fn paint(h: HWND) {
    let Some(s) = st(h) else { return };
    let (Ok(mut a), Ok(mut gs)) = (s.app.try_borrow_mut(), s.g.try_borrow_mut()) else { return };
    let c = ctx(h, &s);
    let mut rc = RECT::default();
    unsafe { let _ = GetClientRect(h, &mut rc); }
    let (pw, ph, sc) = (rc.right.max(1) as u32, rc.bottom.max(1) as u32, scale(h));
    for _ in 0..2 {
        if gs.is_none() { *gs = Gfx::new(h, pw, ph, sc).ok(); }
        let Some(g) = gs.as_mut() else { return };
        if g.resize(pw, ph, sc).is_ok() {
            g.begin();
            a.paint(g, &c);
            if g.end().is_ok() { return; }
        }
        // Устройство потеряно (сон, смена драйвера) — собираем заново.
        *gs = None;
    }
}

fn frame_px(h: HWND) -> i32 { unsafe { let d = GetDpiForWindow(h); GetSystemMetricsForDpi(SM_CXPADDEDBORDER, d) + GetSystemMetricsForDpi(SM_CYSIZEFRAME, d) } }

extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let Some(s) = st(h) else { return DefWindowProcW(h, m, wp, lp) };
        let sc = scale(h);
        let xy = || ((lp.0 as i16) as f32 / sc, ((lp.0 >> 16) as i16) as f32 / sc);
        let client = |l: LPARAM| { let mut p = POINT { x: (l.0 as i16) as i32, y: ((l.0 >> 16) as i16) as i32 }; let _ = ScreenToClient(h, &mut p); p };
        let redraw = || { let _ = InvalidateRect(Some(h), None, false); };
        match m {
            WM_NCCALCSIZE if s.kind != Frame::Normal => return LRESULT(0),
            WM_NCHITTEST if s.kind != Frame::Normal => return LRESULT(HTCLIENT as isize),
            WM_MOUSEACTIVATE if matches!(s.kind, Frame::Flyout | Frame::Bar) => return LRESULT(MA_NOACTIVATE as isize),
            WM_NCACTIVATE if s.kind != Frame::Normal => { return DefWindowProcW(h, m, WPARAM(1), LPARAM(-1)); }
            WM_SLIDE => { slide_step(h, &s); return LRESULT(0); }
            WM_NCCALCSIZE if wp.0 != 0 => {
                let p = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
                let top = p.rgrc[0].top;
                let r = DefWindowProcW(h, m, wp, lp);
                p.rgrc[0].top = top + if IsZoomed(h).as_bool() { frame_px(h) } else { 0 };
                return r;
            }
            WM_NCHITTEST => {
                let d = DefWindowProcW(h, m, wp, lp);
                if d.0 != HTCLIENT as isize { return d; }
                let p = client(lp);
                if s.resizable && !IsZoomed(h).as_bool() && GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 && p.y < frame_px(h) / 2 { return LRESULT(HTTOP as isize); }
                let mut rc = RECT::default();
                let _ = GetClientRect(h, &mut rc);
                let Ok(a) = s.app.try_borrow() else { return d };
                return LRESULT(match a.hit(p.x as f32 / sc, p.y as f32 / sc, rc.right as f32 / sc) {
                    Hit::Client => HTCLIENT, Hit::Caption => HTCAPTION, Hit::Min => HTMINBUTTON, Hit::Max => HTMAXBUTTON, Hit::Close => HTCLOSE } as isize);
            }
            WM_NCMOUSEMOVE => {
                let n = ht(wp.0);
                if s.cap.get() != n { s.cap.set(n); redraw(); }
                let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
                send(h, Ev::Leave);
            }
            WM_NCMOUSELEAVE => { s.cap.set(None); s.down.set(None); redraw(); }
            WM_NCLBUTTONDOWN if ht(wp.0).is_some() => { s.down.set(ht(wp.0)); redraw(); return LRESULT(0); }
            WM_NCLBUTTONDOWN => { let p = client(lp); send(h, Ev::Down(p.x as f32 / sc, p.y as f32 / sc, false)); }
            WM_NCLBUTTONUP if ht(wp.0).is_some() => {
                let (d, n) = (s.down.take(), ht(wp.0));
                redraw();
                if d == n {
                    let c = match n { Some(Hit::Min) => SC_MINIMIZE, Some(Hit::Close) => SC_CLOSE, _ => if IsZoomed(h).as_bool() { SC_RESTORE } else { SC_MAXIMIZE } };
                    let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(c as usize), LPARAM(0));
                }
                return LRESULT(0);
            }
            WM_NCRBUTTONUP if wp.0 as u32 == HTCAPTION => { sysmenu(h, lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32); return LRESULT(0); }
            WM_SYSCOMMAND if wp.0 as u32 & 0xFFF0 == SC_KEYMENU && lp.0 == 32 => { let mut p = POINT::default(); let _ = ClientToScreen(h, &mut p); sysmenu(h, p.x, p.y + (32.0 * sc) as i32); return LRESULT(0); }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(h, &mut ps);
                if !IsIconic(h).as_bool() { paint(h); }
                let _ = EndPaint(h, &ps);
                return LRESULT(0);
            }
            WM_SIZE => {
                let min = wp.0 as u32 == SIZE_MINIMIZED;
                if min { if let Ok(mut g) = s.g.try_borrow_mut() { if let Some(g) = g.as_mut() { g.trim(); } } }
                send(h, Ev::Size(min));
                if !min { paint(h); }
            }
            WM_DPICHANGED if matches!(s.kind, Frame::Cover | Frame::Bar) => { redraw(); return LRESULT(0); }
            WM_DPICHANGED => {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                redraw();
            }
            WM_GETMINMAXINFO => {
                if let Ok(a) = s.app.try_borrow() {
                    let q = a.min_size();
                    (*(lp.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (q.0 * sc) as i32, y: (q.1 * sc) as i32 };
                }
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                if s.cap.get().is_some() { s.cap.set(None); redraw(); }
                if !s.track.replace(true) {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                let (x, y) = xy();
                send(h, Ev::Move(x, y));
            }
            WM_MOUSELEAVE => { s.track.set(false); send(h, Ev::Leave); }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => { let (x, y) = xy(); send(h, Ev::Down(x, y, m == WM_LBUTTONDBLCLK)); return LRESULT(0); }
            WM_LBUTTONUP => { let (x, y) = xy(); send(h, Ev::Up(x, y)); return LRESULT(0); }
            WM_RBUTTONDOWN => { let (x, y) = xy(); send(h, Ev::RDown(x, y)); return LRESULT(0); }
            WM_RBUTTONUP => { let (x, y) = xy(); send(h, Ev::RUp(x, y)); return LRESULT(0); }
            WM_MBUTTONUP => { let (x, y) = xy(); send(h, Ev::Middle(x, y)); return LRESULT(0); }
            WM_XBUTTONUP => { send(h, Ev::Side((wp.0 >> 16) as u16 == 2)); return LRESULT(1); }
            WM_COPYDATA => {
                let d = &*(lp.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT);
                if d.cbData < 1 << 20 && !d.lpData.is_null() { let v = std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize).to_vec(); send(h, Ev::Data(v)); }
                return LRESULT(1);
            }
            WM_MOUSEWHEEL => { send(h, Ev::Wheel((wp.0 >> 16) as i16 as f32 / 120.0)); return LRESULT(0); }
            WM_MOUSEHWHEEL => { send(h, Ev::HWheel((wp.0 >> 16) as i16 as f32 / 120.0)); return LRESULT(0); }
            WM_KEYDOWN => { send(h, Ev::Key(wp.0 as u32)); return LRESULT(0); }
            WM_SYSKEYDOWN if wp.0 as u16 != VK_MENU.0 && wp.0 as u16 != VK_F4.0 && wp.0 as u16 != VK_SPACE.0 => { send(h, Ev::Key(wp.0 as u32)); return LRESULT(0); }
            WM_SYSCHAR if wp.0 != 32 => return LRESULT(0),
            WM_CHAR => {
                // Эмодзи приходят двумя половинами.
                thread_local!(static HI: Cell<u16> = const { Cell::new(0) });
                let c = wp.0 as u16;
                if (0xD800..0xDC00).contains(&c) { HI.set(c); return LRESULT(0); }
                for c in char::decode_utf16([HI.take(), c].into_iter().filter(|c| *c != 0)).flatten() { send(h, Ev::Char(c)); }
                return LRESULT(0);
            }
            WM_DROPFILES => {
                use windows::Win32::UI::Shell::*;
                let d = HDROP(wp.0 as _);
                let v = (0..DragQueryFileW(d, u32::MAX, None)).map(|i| { let mut b = vec![0u16; DragQueryFileW(d, i, None) as usize + 1]; DragQueryFileW(d, i, Some(&mut b)); from_w(&b) }).collect();
                DragFinish(d);
                send(h, Ev::Files(v));
                return LRESULT(0);
            }
            WM_SETCURSOR if lp.0 as u16 as u32 == HTCLIENT => {
                if let Some(c) = s.app.try_borrow().ok().and_then(|a| a.cursor()) {
                    SetCursor(LoadCursorW(None, c).ok());
                    return LRESULT(1);
                }
            }
            WM_TIMER => { send(h, Ev::Timer(wp.0)); return LRESULT(0); }
            WM_ACTIVATE => { s.active.set(wp.0 as u16 != 0); send(h, Ev::Focus(wp.0 as u16 != 0)); redraw(); }
            WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => {
                send(h, Ev::Theme);
                if let Ok(a) = s.app.try_borrow() { theme_as(h, a.theme().dark, s.kind); }
                redraw();
            }
            WM_CLOSE => {
                let c = ctx(h, &s);
                let ok = s.app.try_borrow_mut().map_or(true, |mut a| a.close(&c));
                if ok { let _ = DestroyWindow(h); }
                return LRESULT(0);
            }
            WM_DESTROY => {
                send(h, Ev::Destroy);
                // Последнее обычное окно освобождается в `pump`, остальные — сразу.
                if s.kind == Frame::Normal && ST.with(|v| v.borrow().iter().filter(|x| x.1.kind == Frame::Normal).count()) == 1 { PostQuitMessage(0); }
                else { let gone = ST.with(|v| { let mut v = v.borrow_mut(); v.iter().position(|x| x.0 == h.0 as isize).map(|i| v.remove(i)) }); drop(gone); }
                return LRESULT(0);
            }
            _ if (WM_APP..WM_APP + 0x100).contains(&m) => { send(h, Ev::User(m - WM_APP, wp.0, lp.0)); return LRESULT(0); }
            _ => {}
        }
        DefWindowProcW(h, m, wp, lp)
    }
}
/// Обычное меню окна: восстановить, переместить, размер, свернуть, развернуть, закрыть.
fn sysmenu(h: HWND, x: i32, y: i32) {
    unsafe {
        let (m, z, st) = (GetSystemMenu(h, false), IsZoomed(h).as_bool(), GetWindowLongPtrW(h, GWL_STYLE) as u32);
        let rs = st & WS_THICKFRAME.0 != 0;
        for (c, on) in [(SC_RESTORE, z), (SC_MOVE, !z), (SC_SIZE, !z && rs), (SC_MINIMIZE, true), (SC_MAXIMIZE, !z && rs), (SC_CLOSE, true)] {
            let _ = EnableMenuItem(m, c, MF_BYCOMMAND | if on { MF_ENABLED } else { MF_GRAYED });
        }
        let c = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, None, h, None);
        if c.0 != 0 { let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(c.0 as usize), LPARAM(0)); }
    }
}
fn ht(c: usize) -> Option<Hit> {
    match c as u32 { HTMINBUTTON => Some(Hit::Min), HTMAXBUTTON => Some(Hit::Max), HTCLOSE => Some(Hit::Close), _ => None }
}

/// Кнопки «свернуть / развернуть / закрыть» по 46 DIP.
/// Высота системных кнопок окна: они прижаты к верху, строка заголовка может быть выше.
const CAP_H: f32 = 29.0;
pub fn caption_buttons(g: &mut Gfx, t: &Theme, c: &Ctx, h: f32, max: bool) {
    // У Проводника кнопки чуть крупнее, чем у остальных программ.
    let (bw, h) = if h == 40.8 { (46.8, 32.0) } else { (46.0, h.min(CAP_H)) };
    let all: &[(Hit, u32)] = if max { &[(Hit::Close, 0xE8BB), (Hit::Max, 0xE922), (Hit::Min, 0xE921)] } else { &[(Hit::Close, 0xE8BB), (Hit::Min, 0xE921)] };
    for (i, &(k, gl)) in all.iter().enumerate() {
        let b = r(g.w - bw * (i as f32 + 1.0), 0.0, bw, h);
        let (hot, dn) = (c.cap == Some(k), c.cap_down == Some(k));
        let mut col = if c.active { t.text } else { t.text_dis };
        if hot {
            if k == Hit::Close { g.fill(b, if dn { 0xE5C42B1C } else { 0xFFC42B1C }); col = 0xFFFFFFFF; } else { g.fill(b, if dn { t.press } else { t.hover }); }
        }
        g.glyph(if k == Hit::Max && c.max { 0xE923 } else { gl }, b, 10.0, col);
    }
}
pub fn caption_hit(x: f32, y: f32, w: f32, h: f32, max: bool) -> Hit {
    if y >= h { return Hit::Client; }
    let (bw, ch) = if h == 40.8 { (46.8, 32.0) } else { (46.0, CAP_H) };
    if y >= ch { return Hit::Caption; }
    match ((w - x) / bw) as i32 { 0 => Hit::Close, 1 if max => Hit::Max, 1 => Hit::Min, 2 if max => Hit::Min, _ => Hit::Caption }
}
