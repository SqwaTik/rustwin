//! Показ текста: раскладываются только видимые строки, готовые раскладки живут, пока видны.
use crate::buf::Buf;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows_numerics::Vector2;
use wingfx::*;

pub struct Lay { l: IDWriteTextLayout, pub s: String, pub h: f32, pub w: f32, pub key: u64 }
/// Место прокрутки: кусок и сколько DIP от его верха уже за краем.
#[derive(Clone, Copy, PartialEq, Debug, Default)] pub struct Top { pub i: usize, pub y: f32 }
#[derive(Clone, PartialEq, Debug)] pub struct Face { pub family: String, pub bold: bool, pub italic: bool, pub pt: f32 }
pub struct View { dw: IDWriteFactory, fmt: Option<IDWriteTextFormat>, pub lh: f32, base: f32, pub cw: f32, cache: HashMap<u64, (Rc<Lay>, u32)>, n: u32, key: Option<(Face, u32, bool, u32, u32, bool)>, wrap: bool, pub w: f32, pub h: f32, md: bool, size: f32, scale: f32, pub widest: f32, est: Option<(usize, usize, u32, f32)> }
impl View {
    pub fn new() -> View { View { dw: unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.expect("DirectWrite"), fmt: None, lh: 18.0, base: 14.0, cw: 8.0, cache: HashMap::new(), n: 0, key: None, wrap: true, w: 400.0, h: 300.0, md: false, size: 14.0, scale: 1.0, widest: 0.0, est: None } }
    /// Подготавливает кадр; при смене шрифта, ширины или масштаба старые раскладки выбрасываются.
    pub fn setup(&mut self, f: &Face, zoom: u32, wrap: bool, w: f32, h: f32, scale: f32, md: bool) {
        self.h = h;
        self.n += 1;
        let k = (f.clone(), zoom, wrap, (w * 64.0) as u32, (scale * 100.0) as u32, md);
        if self.key.as_ref() != Some(&k) {
            self.cache.clear(); self.widest = 0.0; self.est = None;
            self.size = f.pt * 96.0 / 72.0 * zoom as f32 / 100.0;
            self.wrap = wrap; self.scale = scale; self.w = w; self.md = md;
            unsafe {
                let fm = self.dw.CreateTextFormat(PCWSTR(wingfx::w(&f.family).as_ptr()), None, if f.bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL }, if f.italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL }, DWRITE_FONT_STRETCH_NORMAL, self.size, windows::core::w!("ru-RU")).ok();
                if let Some(fm) = &fm {
                    if let Ok(l) = self.dw.CreateGdiCompatibleTextLayout(&wingfx::w("0")[..1], fm, 1e4, 1e4, scale, None, false) {
                        let (mut m, mut lm, mut c) = (DWRITE_TEXT_METRICS::default(), [DWRITE_LINE_METRICS::default()], 0);
                        let _ = l.GetMetrics(&mut m); let _ = l.GetLineMetrics(Some(&mut lm), &mut c);
                        self.lh = (lm[0].height * scale).ceil() / scale; self.base = (lm[0].baseline * scale).round() / scale; self.cw = m.widthIncludingTrailingWhitespace;
                    }
                    let _ = fm.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
                    let _ = fm.SetIncrementalTabStop(self.cw * 8.0);
                    if !md { let _ = fm.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, self.lh, self.base); }
                }
                self.fmt = fm;
            }
            self.key = Some(k);
        }
    }
    pub fn sweep(&mut self) { let n = self.n; self.cache.retain(|_, v| v.1 + 2 >= n); }
    pub fn lay(&mut self, b: &Buf, i: usize) -> Rc<Lay> {
        let s = b.line(i);
        let mut hs = std::collections::hash_map::DefaultHasher::new();
        (&s, b.is_soft(i)).hash(&mut hs);
        let key = hs.finish();
        if let Some(l) = self.cache.get_mut(&key) { l.1 = self.n; return l.0.clone(); }
        let t: Vec<u16> = s.encode_utf16().collect();
        let l = unsafe {
            let l = self.dw.CreateGdiCompatibleTextLayout(&t, self.fmt.as_ref().unwrap(), if self.wrap { self.w } else { 1e6 }, 1e6, self.scale, None, false).expect("раскладка");
            if self.md { style(&l, &s, self.size); }
            l
        };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { let _ = l.GetMetrics(&mut m); }
        let h = if self.md { m.height.max(self.lh) } else { self.lh * m.lineCount.max(1) as f32 };
        let r = Rc::new(Lay { l, s, h, w: m.widthIncludingTrailingWhitespace, key });
        self.widest = self.widest.max(r.w);
        self.cache.insert(key, (r.clone(), self.n));
        r
    }
    pub fn height(&mut self, b: &Buf, i: usize) -> f32 { if self.wrap || self.md { self.lay(b, i).h } else { self.lh } }
    /// Место курсора внутри куска: x, y и высота строки.
    pub fn pos(&mut self, b: &Buf, i: usize, p: usize) -> (f32, f32, f32) {
        let l = self.lay(b, i);
        let k = (p - b.start(i)).min(l.s.len());
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        unsafe { let _ = l.l.HitTestTextPosition(l.s[..k].encode_utf16().count() as u32, false, &mut x, &mut y, &mut m); }
        (x, y, if m.height > 0.0 { m.height } else { self.lh })
    }
    pub fn hit(&mut self, b: &Buf, i: usize, x: f32, y: f32) -> usize {
        let l = self.lay(b, i);
        let (mut tr, mut ins, mut m) = (windows::core::BOOL(0), windows::core::BOOL(0), DWRITE_HIT_TEST_METRICS::default());
        unsafe { let _ = l.l.HitTestPoint(x, y.clamp(0.0, l.h - 0.5), &mut tr, &mut ins, &mut m); }
        let u = m.textPosition + if tr.as_bool() { m.length } else { 0 };
        let (mut n, mut o) = (0, l.s.len());
        for (j, c) in l.s.char_indices() { if n >= u { o = j; break; } n += c.len_utf16() as u32; }
        b.start(i) + o
    }
    /// Кусок и смещение внутри него для точки на экране.
    pub fn at(&mut self, b: &Buf, top: Top, y: f32) -> (usize, f32) {
        let (mut i, mut y) = (top.i, y + top.y);
        while y < 0.0 && i > 0 { i -= 1; y += self.height(b, i); }
        loop { let h = self.height(b, i); if y < h || i + 1 >= b.chunks() { return (i, y); } y -= h; i += 1; }
    }
    pub fn point(&mut self, b: &Buf, top: Top, x: f32, y: f32) -> usize { let (i, y) = self.at(b, top, y); self.hit(b, i, x, y) }
    /// Прокрутка с остановкой на краях.
    pub fn scroll(&mut self, b: &Buf, top: Top, dy: f32) -> Top {
        let mut t = Top { i: top.i.min(b.chunks() - 1), y: top.y + dy };
        while t.y < 0.0 { if t.i == 0 { return Top::default(); } t.i -= 1; t.y += self.height(b, t.i); }
        loop { let h = self.height(b, t.i); if t.y < h || t.i + 1 >= b.chunks() { break; } t.y -= h; t.i += 1; }
        let e = self.last(b);
        if (t.i, t.y) > (e.i, e.y) { e } else { t }
    }
    pub fn last(&mut self, b: &Buf) -> Top {
        let (mut i, mut s) = (b.chunks() - 1, 0.0);
        loop { s += self.height(b, i); if s >= self.h { return Top { i, y: s - self.h }; } if i == 0 { return Top::default(); } i -= 1; }
    }
    /// Сдвигает экран ровно настолько, чтобы курсор стал виден.
    pub fn show(&mut self, b: &Buf, top: Top, p: usize) -> Top {
        let i = b.at(p);
        let (_, cy, ch) = self.pos(b, i, p);
        if (i, cy) < (top.i, top.y) { return Top { i, y: cy }; }
        let (mut k, mut y) = (top.i, -top.y);
        while k < i && y < self.h { y += self.height(b, k); k += 1; }
        if k == i && y + cy + ch <= self.h + 0.5 { return top; }
        // Далёкий прыжок (поиск, «Перейти») ставит строку в середину, соседний шаг — к нижнему краю.
        let far = k < i;
        self.scroll(b, Top { i, y: cy }, if far { -(self.h * 0.45) } else { ch - self.h })
    }
    /// Оценка высоты кусков до `n`: для ползунка точность до строки не нужна.
    pub fn span(&mut self, b: &Buf, n: usize) -> f32 {
        if !self.wrap { return n as f32 * self.lh; }
        let per = (self.w / self.cw).max(1.0);
        (0..n).map(|i| (((b.end(i) - b.start(i)) as f32 * 0.62 / per).ceil()).max(1.0)).sum::<f32>() * self.lh
    }
    pub fn total(&mut self, b: &Buf) -> f32 { let k = (b.len(), b.chunks(), (self.w * 8.0) as u32); if let Some(e) = self.est { if (e.0, e.1, e.2) == k { return e.3; } } let t = self.span(b, b.chunks()); self.est = Some((k.0, k.1, k.2, t)); t }
    pub fn seek(&mut self, b: &Buf, y: f32) -> Top {
        if !self.wrap { let i = ((y / self.lh) as usize).min(b.chunks() - 1); return self.scroll(b, Top { i, y: y - i as f32 * self.lh }, 0.0); }
        let per = (self.w / self.cw).max(1.0);
        let mut s = 0.0;
        for i in 0..b.chunks() { let h = (((b.end(i) - b.start(i)) as f32 * 0.62 / per).ceil()).max(1.0) * self.lh; if s + h > y { let k = (y - s) / h; let r = self.height(b, i); return self.scroll(b, Top { i, y: r * k }, 0.0); } s += h; }
        self.last(b)
    }
    pub fn rects(&self, l: &Lay, a: usize, z: usize) -> Vec<R> {
        let u = |k: usize| l.s[..k.min(l.s.len())].encode_utf16().count() as u32;
        let (a, z) = (u(a), u(z));
        if z <= a { return vec![]; }
        unsafe {
            let mut n = 0;
            let _ = l.l.HitTestTextRange(a, z - a, 0.0, 0.0, None, &mut n);
            let mut v = vec![DWRITE_HIT_TEST_METRICS::default(); n as usize];
            if v.is_empty() || l.l.HitTestTextRange(a, z - a, 0.0, 0.0, Some(&mut v), &mut n).is_err() { return vec![]; }
            v.iter().map(|m| r(m.left, m.top, m.width, m.height)).collect()
        }
    }
    pub fn draw(&self, g: &Gfx, l: &Lay, x: f32, y: f32, c: u32) { unsafe { g.dc.DrawTextLayout(Vector2 { X: g.snap(x), Y: g.snap(y) }, &l.l, &g.brush(c).cast::<ID2D1Brush>().unwrap(), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) } }
}
/// Участки Markdown: начало, конец и вид (0 — знак разметки, 1–6 — заголовок, 7 — жирный, 8 — курсив, 9 — зачёркнутый, 10 — ссылка).
pub fn marks(s: &str) -> Vec<(usize, usize, u8)> {
    let mut v = vec![];
    let h = s.bytes().take_while(|c| *c == b'#').count();
    if (1..=6).contains(&h) && s.as_bytes().get(h) == Some(&b' ') { v.push((0, s.len(), h as u8)); v.push((0, h, 0)); }
    let mut i = 0;
    while i < s.len() {
        let t = &s[i..];
        let hit = [("**", 7u8), ("~~", 9), ("*", 8)].into_iter().find_map(|(m, k)| t.strip_prefix(m).and_then(|q| q.find(m).filter(|e| *e > 0 && !q.starts_with(' ')).map(|e| (m.len(), e, k))));
        if let Some((m, e, k)) = hit { v.push((i + m, i + m + e, k)); v.push((i, i + m, 0)); v.push((i + m + e, i + 2 * m + e, 0)); i += 2 * m + e; continue; }
        if t.starts_with('[') { if let Some(e) = t.find("](") { if let Some(z) = t[e..].find(')') { v.push((i + 1, i + e, 10)); v.push((i, i + 1, 0)); v.push((i + e, i + e + z + 1, 0)); i += e + z + 1; continue; } } }
        i += t.chars().next().unwrap().len_utf8();
    }
    v
}
unsafe fn style(l: &IDWriteTextLayout, s: &str, size: f32) {
    let u = |k: usize| s[..k].encode_utf16().count() as u32;
    for (a, b, k) in marks(s) {
        let q = DWRITE_TEXT_RANGE { startPosition: u(a), length: u(b) - u(a) };
        unsafe {
            let _ = match k {
                0 => l.SetFontWeight(DWRITE_FONT_WEIGHT_LIGHT, q),
                1..=6 => { let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, q); l.SetFontSize(size * [2.0, 1.6, 1.35, 1.2, 1.1, 1.0][k as usize - 1], q) }
                7 => l.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, q),
                8 => l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, q),
                9 => l.SetStrikethrough(true, q),
                _ => l.SetUnderline(true, q),
            };
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn view(wrap: bool) -> View { let mut v = View::new(); v.setup(&Face { family: "Consolas".into(), bold: false, italic: false, pt: 11.0 }, 100, wrap, 300.0, 200.0, 1.25, false); v }
    #[test] fn scroll_stays_inside() {
        for wrap in [true, false] {
            let b = Buf::new("слово и ещё много слов в одной довольно длинной строке\nкороткая\n".repeat(300)); let mut v = view(wrap);
            let e = v.scroll(&b, Top::default(), 1e9); assert_eq!(e, v.last(&b)); assert_eq!(v.scroll(&b, e, -1e9), Top::default());
            let m = v.scroll(&b, Top::default(), 1234.5); let k = v.scroll(&b, m, -1234.5); assert!(k.i == 0 && k.y.abs() < 0.2);
            for p in [0, b.len() / 2 / 4 * 4, b.len()] { let p = b.start(b.at(p)); let t = v.show(&b, e, p); let i = b.at(p); let (mut y, mut j) = (-t.y, t.i); assert!(j <= i); while j < i { y += v.height(&b, j); j += 1; } assert!((-0.6..=200.5 - v.lh).contains(&y), "{y}"); }
        }
    }
    #[test] fn hit_and_position_agree() {
        let b = Buf::new("Привет 😀 world\n\nещё строка подлиннее, которая переносится на следующую".into()); let mut v = view(true);
        let mut p = 0; loop { let i = b.at(p); let (x, y, h) = v.pos(&b, i, p); let q = v.hit(&b, i, x + 0.4, y + h / 2.0); assert!(q == p || y == 0.0 || q < p, "{p} {q}"); if p == b.len() { break; } p = b.next(p); }
    }
    #[test] fn markdown_marks() { assert_eq!(marks("# Тест"), [(0, 10, 1), (0, 1, 0)]); assert_eq!(marks("a **b** *c*"), [(4, 5, 7), (2, 4, 0), (5, 7, 0), (9, 10, 8), (8, 9, 0), (10, 11, 0)]); assert!(marks("2 * 3 * 4").is_empty()); }
}
