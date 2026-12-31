//! Однострочное поле ввода.
use crate::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub fn ctrl() -> bool { unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 } }
pub fn shift() -> bool { unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 } }

#[derive(Default)]
pub struct Edit { s: Vec<char>, cur: usize, anchor: usize, scroll: f32, pub focus: bool }
impl Edit {
    pub fn text(&self) -> String { self.s.iter().collect() }
    pub fn is_empty(&self) -> bool { self.s.is_empty() }
    pub fn set(&mut self, t: &str) { self.s = t.chars().collect(); self.cur = self.s.len(); self.anchor = self.cur; }
    pub fn select_all(&mut self) { self.anchor = 0; self.cur = self.s.len(); }
    /// Выделяет символы от `a` до `b`.
    pub fn pick(&mut self, a: usize, b: usize) { self.anchor = a.min(self.s.len()); self.cur = b.min(self.s.len()); }
    fn sel(&self) -> (usize, usize) { (self.cur.min(self.anchor), self.cur.max(self.anchor)) }
    fn cut(&mut self) -> bool { let (a, b) = self.sel(); self.s.drain(a..b); self.cur = a; self.anchor = a; a != b }
    fn insert(&mut self, t: &str) {
        self.cut();
        for c in t.chars().filter(|c| !c.is_control()) { self.s.insert(self.cur, c); self.cur += 1; }
        self.anchor = self.cur;
    }
    /// `true`, если текст изменился.
    pub fn char(&mut self, c: char) -> bool {
        if c.is_control() { return false; }
        let mut b = [0; 4];
        self.insert(c.encode_utf8(&mut b));
        true
    }
    fn word(&self, back: bool) -> usize {
        let mut i = self.cur;
        if back { while i > 0 && self.s[i - 1] == ' ' { i -= 1; } while i > 0 && self.s[i - 1] != ' ' { i -= 1; } }
        else { while i < self.s.len() && self.s[i] != ' ' { i += 1; } while i < self.s.len() && self.s[i] == ' ' { i += 1; } }
        i
    }
    /// `Some(изменился)`, если клавиша обработана.
    pub fn key(&mut self, k: u32) -> Option<bool> {
        let (c, sh) = (ctrl(), shift());
        let mv = |e: &mut Edit, p: usize| { e.cur = p; if !sh { e.anchor = p; } Some(false) };
        match VIRTUAL_KEY(k as u16) {
            VK_LEFT => { let p = if c { self.word(true) } else if !sh && self.cur != self.anchor { self.sel().0 } else { self.cur.saturating_sub(1) }; mv(self, p) }
            VK_RIGHT => { let p = if c { self.word(false) } else if !sh && self.cur != self.anchor { self.sel().1 } else { (self.cur + 1).min(self.s.len()) }; mv(self, p) }
            VK_HOME => mv(self, 0),
            VK_END => mv(self, self.s.len()),
            VK_BACK | VK_DELETE => {
                if self.cur == self.anchor {
                    let back = k == VK_BACK.0 as u32;
                    self.anchor = if c { self.word(back) } else if back { self.cur.saturating_sub(1) } else { (self.cur + 1).min(self.s.len()) };
                }
                Some(self.cut())
            }
            VIRTUAL_KEY(0x41) if c => { self.select_all(); Some(false) }
            VIRTUAL_KEY(0x43) | VIRTUAL_KEY(0x58) if c => {
                let (a, b) = self.sel();
                if a != b { clip_set(&self.s[a..b].iter().collect::<String>()); }
                Some(k == 0x58 && self.cut())
            }
            VIRTUAL_KEY(0x56) if c => { if let Some(t) = clip_get() { self.insert(&t); } Some(true) }
            _ => None,
        }
    }
    pub fn click(&mut self, g_w: impl FnMut(&str) -> f32, x: f32, extend: bool) {
        let mut g_w = g_w;
        let x = x + self.scroll;
        let mut best = (f32::MAX, 0);
        for i in 0..=self.s.len() {
            let d = (g_w(&self.s[..i].iter().collect::<String>()) - x).abs();
            if d < best.0 { best = (d, i); }
        }
        self.cur = best.1;
        if !extend { self.anchor = self.cur; }
    }
    pub fn paint(&mut self, g: &mut Gfx, a: R, f: Font, col: u32, hint: &str, hint_col: u32, accent: u32) {
        g.clip(a);
        let pre = |s: &[char], i: usize| s[..i].iter().collect::<String>();
        if self.s.is_empty() { g.text(hint, a, f, Al::L, hint_col); }
        let cx = g.tw(&pre(&self.s, self.cur), f);
        self.scroll = self.scroll.clamp((cx - a.w + 2.0).max(0.0), cx);
        let x = a.x - self.scroll;
        if self.focus {
            let (s, e) = self.sel();
            if s != e {
                let (p, q) = (g.tw(&pre(&self.s, s), f), g.tw(&pre(&self.s, e), f));
                g.fill(r(x + p, a.y + a.h / 2.0 - 10.0, q - p, 20.0), alpha(accent, 0.45));
            }
        }
        let t = self.text();
        g.text(&t, r(x, a.y, a.w + self.scroll + 4000.0, a.h), f, Al::L, col);
        if self.focus { g.fill(r(x + cx, a.y + a.h / 2.0 - 9.0, g.px1(), 18.0), col); }
        g.unclip();
    }
}

pub fn clip_set(t: &str) {
    unsafe {
        if OpenClipboard(None).is_err() { return; }
        let _ = EmptyClipboard();
        let v = w(t);
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, v.len() * 2) {
            let p = GlobalLock(h) as *mut u16;
            std::ptr::copy_nonoverlapping(v.as_ptr(), p, v.len());
            let _ = GlobalUnlock(h);
            let _ = SetClipboardData(13, Some(HANDLE(h.0)));
        }
        let _ = CloseClipboard();
    }
}
pub fn clip_get() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let t = GetClipboardData(13).ok().map(|h| {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            let s = if p.is_null() { String::new() } else { from_w(std::slice::from_raw_parts(p, GlobalSize(g) / 2)) };
            let _ = GlobalUnlock(g);
            s
        });
        let _ = CloseClipboard();
        t
    }
}
