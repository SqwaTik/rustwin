//! Текст в UTF-8 с «дырой» в месте правки и таблицей начал строк. Очень длинные строки режутся на куски,
//! поэтому файл в одну строку на сотню мегабайт печатается и прокручивается так же быстро, как обычный.
const SOFT: u32 = 1 << 31;
const MAX: usize = 4096;
pub struct Buf { d: Vec<u8>, g: (usize, usize), st: Vec<u32>, soft: usize, pub chars: usize }
fn count(b: &[u8]) -> usize { b.iter().filter(|c| **c & 0xC0 != 0x80).count() }
fn split(t: &[u8], base: usize, soft: bool, last: bool, out: &mut Vec<u32>) {
    let mut p = 0;
    out.push(base as u32 | if soft { SOFT } else { 0 });
    loop {
        let lim = (p + MAX).min(t.len());
        if let Some(i) = t[p..lim].iter().position(|c| *c == b'\n') { p += i + 1; if p == t.len() && !last { return; } out.push((base + p) as u32); continue; }
        if lim == t.len() { return; }
        p = lim;
        while t[p] & 0xC0 == 0x80 { p -= 1; }
        out.push((base + p) as u32 | SOFT);
    }
}
impl Buf {
    pub fn new(s: String) -> Buf {
        let d = s.into_bytes();
        let mut st = vec![];
        split(&d, 0, false, true, &mut st);
        Buf { g: (d.len(), d.len()), soft: st.iter().filter(|s| **s & SOFT != 0).count(), chars: count(&d), d, st }
    }
    pub fn len(&self) -> usize { self.d.len() - (self.g.1 - self.g.0) }
    pub fn chunks(&self) -> usize { self.st.len() }
    pub fn start(&self, i: usize) -> usize { (self.st[i] & !SOFT) as usize }
    pub fn is_soft(&self, i: usize) -> bool { self.st.get(i).is_some_and(|s| s & SOFT != 0) }
    pub fn end(&self, i: usize) -> usize { if i + 1 < self.st.len() { self.start(i + 1) } else { self.len() } }
    /// Кусок, которому принадлежит позиция.
    pub fn at(&self, p: usize) -> usize { self.st.partition_point(|s| (s & !SOFT) as usize <= p) - 1 }
    fn byte(&self, p: usize) -> u8 { self.d[if p < self.g.0 { p } else { p + self.g.1 - self.g.0 }] }
    pub fn text(&self, a: usize, b: usize) -> String {
        let mut v = Vec::with_capacity(b - a);
        let g = self.g.1 - self.g.0;
        if a < self.g.0 { v.extend_from_slice(&self.d[a..b.min(self.g.0)]); }
        if b > self.g.0 { v.extend_from_slice(&self.d[a.max(self.g.0) + g..b + g]); }
        String::from_utf8(v).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    }
    /// Строка без знака перевода.
    pub fn line(&self, i: usize) -> String { let (a, b) = (self.start(i), self.end(i)); self.text(a, if b > a && self.byte(b - 1) == b'\n' { b - 1 } else { b }) }
    pub fn line_end(&self, i: usize) -> usize { let (a, b) = (self.start(i), self.end(i)); if b > a && self.byte(b - 1) == b'\n' { b - 1 } else { b } }
    fn gap(&mut self, p: usize, need: usize) {
        let (a, b) = self.g;
        if p < a { self.d.copy_within(p..a, b - (a - p)); } else if p > a { self.d.copy_within(b..b + p - a, a); }
        let n = b - a;
        self.g = (p, p + n);
        if n < need {
            let add = need - n + 4096 + self.d.len() / 16;
            let old = self.d.len();
            self.d.resize(old + add, 0);
            self.d.copy_within(p + n..old, p + n + add);
            self.g.1 += add;
        }
    }
    /// Весь текст одним куском.
    pub fn all(&mut self) -> &str { let n = self.len(); self.gap(n, 0); std::str::from_utf8(&self.d[..n]).unwrap_or("") }
    /// Меняет байты `a..b` на `ins`; границы должны стоять между символами.
    pub fn replace(&mut self, a: usize, b: usize, ins: &str) {
        let (ca, cb) = (self.at(a), self.at(b));
        let (s, e, last, was) = (self.start(ca), self.end(cb), cb + 1 == self.st.len(), self.is_soft(ca));
        self.chars -= count(self.text(a, b).as_bytes());
        self.chars += count(ins.as_bytes());
        self.gap(a, 0);
        self.g.1 += b - a;
        self.gap(a, ins.len());
        self.d[a..a + ins.len()].copy_from_slice(ins.as_bytes());
        self.g.0 += ins.len();
        let dl = ins.len() as i64 - (b - a) as i64;
        let mut n = vec![];
        split(self.text(s, (e as i64 + dl) as usize).as_bytes(), s, was, last, &mut n);
        let k = |v: &[u32]| v.iter().filter(|s| **s & SOFT != 0).count();
        self.soft = self.soft + k(&n) - k(&self.st[ca..=cb]);
        for x in &mut self.st[cb + 1..] { *x = (*x as i64 + dl) as u32; }
        self.st.splice(ca..=cb, n);
    }
    pub fn char_at(&self, p: usize) -> Option<char> { if p >= self.len() { return None; } let mut e = p + 1; while e < self.len() && self.byte(e) & 0xC0 == 0x80 { e += 1; } self.text(p, e).chars().next() }
    fn step(&self, mut p: usize, fwd: bool) -> usize {
        if fwd { if p < self.len() { p += 1; while p < self.len() && self.byte(p) & 0xC0 == 0x80 { p += 1; } } }
        else if p > 0 { p -= 1; while p > 0 && self.byte(p) & 0xC0 == 0x80 { p -= 1; } }
        p
    }
    /// Соседняя позиция курсора: буква с ударением или эмодзи из нескольких знаков проходится за один шаг.
    pub fn next(&self, p: usize) -> usize { let mut q = self.step(p, true); while let Some(c) = self.char_at(q) { if !joins(c) && self.char_at(self.step(q, false)) != Some('\u{200D}') { break; } if q == p { break; } q = self.step(q, true); } q }
    pub fn prev(&self, p: usize) -> usize { let mut q = self.step(p, false); while q > 0 && (self.char_at(q).is_some_and(joins) || self.char_at(self.step(q, false)) == Some('\u{200D}')) { q = self.step(q, false); } q }
    pub fn word_next(&self, mut p: usize) -> usize {
        let Some(c) = self.char_at(p) else { return p };
        if c == '\n' { return self.step(p, true); }
        let k = class(c);
        while self.char_at(p).is_some_and(|c| class(c) == k && k != 0) { p = self.step(p, true); }
        while self.char_at(p).is_some_and(|c| class(c) == 0 && c != '\n') { p = self.step(p, true); }
        p
    }
    pub fn word_prev(&self, mut p: usize) -> usize {
        let b = |p: usize| if p == 0 { None } else { self.char_at(self.step(p, false)) };
        if b(p) == Some('\n') { return p - 1; }
        while b(p).is_some_and(|c| class(c) == 0 && c != '\n') { p = self.step(p, false); }
        let Some(k) = b(p).map(class) else { return p };
        while b(p).is_some_and(|c| class(c) == k && c != '\n') { p = self.step(p, false); }
        p
    }
    /// Слово под курсором, вместе с пробелом после него — как выделяет двойной щелчок.
    pub fn word_at(&self, p: usize) -> (usize, usize) {
        let Some(k) = self.char_at(p).filter(|c| *c != '\n').map(class) else { return (p, p) };
        let (mut a, mut b) = (p, p);
        while a > 0 && self.char_at(self.step(a, false)).is_some_and(|c| class(c) == k && c != '\n') { a = self.step(a, false); }
        while self.char_at(b).is_some_and(|c| class(c) == k && c != '\n') { b = self.step(b, true); }
        (a, b)
    }
    /// Номер настоящей строки (с нуля), в которой начинается кусок.
    pub fn number(&self, i: usize) -> usize { if self.soft == 0 { i } else { i - self.st[..=i].iter().filter(|s| **s & SOFT != 0).count() } }
    pub fn lines(&self) -> usize { self.st.len() - self.soft }
    /// Первый кусок строки с этим номером.
    pub fn chunk_of(&self, n: usize) -> usize {
        if self.soft == 0 { return n.min(self.st.len() - 1); }
        let mut k = 0;
        for (i, s) in self.st.iter().enumerate() { if s & SOFT == 0 { if k == n { return i; } k += 1; } }
        self.st.len() - 1
    }
    /// Строка и столбец, с нуля.
    pub fn place(&self, p: usize) -> (usize, usize) { let mut i = self.at(p); let n = self.number(i); while self.is_soft(i) { i -= 1; } (n, count(self.text(self.start(i), p).as_bytes())) }
}
fn joins(c: char) -> bool { matches!(c as u32, 0x300..=0x36F | 0x483..=0x489 | 0x200D | 0xFE00..=0xFE0F | 0x20D0..=0x20FF | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F) }
fn class(c: char) -> u8 { if c.is_whitespace() { 0 } else if c.is_alphanumeric() || c == '_' || joins(c) { 1 } else { 2 } }

fn low(c: char) -> char { let mut l = c.to_lowercase(); match (l.next(), l.next()) { (Some(x), None) => x, _ => c } }
/// Ищет от `from` в нужную сторону; `wrap` — продолжать с другого конца.
pub fn find(t: &str, what: &str, from: usize, back: bool, case: bool, wrap: bool) -> Option<(usize, usize)> {
    if what.is_empty() { return None; }
    if case {
        let g = |r: &str, o: usize| if back { r.rfind(what) } else { r.find(what) }.map(|i| (i + o, i + o + what.len()));
        return if back { g(&t[..from], 0) } else { g(&t[from..], from) }.or_else(|| wrap.then(|| g(t, 0)).flatten());
    }
    let n: Vec<char> = what.chars().map(low).collect();
    // Байты, с которых может начинаться совпадение: остальное пропускаем, не разбирая.
    let mut first = [false; 256];
    let mut b = [0; 4];
    for c in what.chars().next().into_iter().flat_map(|c| c.to_lowercase().chain(c.to_uppercase()).chain([c, low(c)])) { first[c.encode_utf8(&mut b).as_bytes()[0] as usize] = true; }
    if !what.chars().next().unwrap().is_ascii() { for f in first.iter_mut().skip(0xC0) { *f = true; } } else { first[0xC5] = true; first[0xE2] = true; }
    let y = t.as_bytes();
    let hit = |i: usize| {
        if !first[y[i] as usize] { return None; }
        let mut e = i;
        let mut it = t[i..].chars();
        for c in &n { let d = it.next()?; if low(d) != *c { return None; } e += d.len_utf8(); }
        Some((i, e))
    };
    let run = |a: usize, z: usize| if back { (a..z).rev().find_map(hit).filter(|h| h.1 <= z) } else { (a..z).find_map(hit) };
    if back { run(0, from) } else { run(from, t.len()) }.or_else(|| wrap.then(|| run(0, t.len())).flatten())
}
pub fn replace_all(t: &str, what: &str, with: &str, case: bool) -> (String, usize) {
    let (mut o, mut p, mut n) = (String::with_capacity(t.len()), 0, 0);
    while let Some((a, b)) = find(t, what, p, false, case, false) { o.push_str(&t[p..a]); o.push_str(with); p = b; n += 1; }
    o.push_str(&t[p..]);
    (o, n)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn check(b: &mut Buf, m: &str) {
        assert_eq!(b.len(), m.len()); assert_eq!(b.text(0, b.len()), m); assert_eq!(b.chars, m.chars().count());
        assert_eq!(b.lines(), m.matches('\n').count() + 1);
        let v: String = (0..b.chunks()).map(|i| b.text(b.start(i), b.end(i))).collect(); assert_eq!(v, m);
        for i in 0..b.chunks() { assert!(b.end(i) - b.start(i) <= MAX * 2 + 1); assert_eq!(b.is_soft(i), b.start(i) > 0 && m.as_bytes()[b.start(i) - 1] != b'\n'); }
        assert_eq!(b.soft, (0..b.chunks()).filter(|i| b.is_soft(*i)).count());
    }
    #[test] fn random_edits_match_a_plain_string() {
        let mut s = 7u64; let mut rnd = |n: usize| { s ^= s << 13; s ^= s >> 7; s ^= s << 17; (s % n.max(1) as u64) as usize };
        let mut m = String::new(); let mut b = Buf::new(String::new()); let long = "длинная ".repeat(1500);
        let parts = ["а", "б\n", "xyz", "\n\n", "😀", "", "строка\nещё\n", &long];
        for _ in 0..1500 {
            let mut p = |m: &str| { let mut p = rnd(m.len() + 1); while !m.is_char_boundary(p) { p -= 1; } p };
            let (x, y) = (p(&m), p(&m)); let (a, mut z) = (x.min(y), x.max(y)); if rnd(3) > 0 { z = a; }
            let i = parts[rnd(if m.len() > 60000 { 7 } else { 8 })]; b.replace(a, z, i); m.replace_range(a..z, i);
            if rnd(20) == 0 { check(&mut b, &m); assert_eq!(b.all(), m); }
        }
        check(&mut b, &m);
    }
    #[test] fn places_and_words() {
        let b = Buf::new("раз два\nтри".into()); assert_eq!(b.place(b.len()), (1, 3)); assert_eq!(b.word_next(0), 7); assert_eq!(b.word_prev(13), 7); assert_eq!(b.word_at(9), (7, 13));
        let e = Buf::new("a👨‍👩‍👧b".into()); assert_eq!(e.next(1), e.len() - 1); assert_eq!(e.prev(e.len() - 1), 1);
        let l = Buf::new("я".repeat(9000) + "\nконец"); assert_eq!((l.lines(), l.place(l.len()), l.start(l.chunk_of(1))), (2, (1, 5), 18001)); assert_eq!(l.place(18000), (0, 9000));
    }
    #[test] fn finds_both_ways() {
        let t = "Кот и кот, КОТ"; let f = |p, b, c, w| find(t, "кот", p, b, c, w).map(|x| t[..x.0].chars().count());
        assert_eq!((f(0, false, false, true), f(6, false, false, false), f(t.len(), true, false, false), f(0, true, false, true), f(0, true, false, false)), (Some(0), Some(6), Some(11), Some(11), None));
        assert_eq!((f(0, false, true, true), f(t.len(), true, true, false)), (Some(6), Some(6)));
        assert_eq!(replace_all(t, "кот", "пёс", false), ("пёс и пёс, пёс".into(), 3)); assert_eq!(replace_all("aaa", "a", "aa", true), ("aaaaaa".into(), 3));
    }
    #[test] fn big_file_is_fast() {
        let mut b = Buf::new("обычная строка текста номер один\n".repeat(400_000)); let t = std::time::Instant::now();
        let p = b.start(200_000); for i in 0..200 { b.replace(p + i, p + i, "x"); } let d = t.elapsed(); eprintln!("200 нажатий в файле {} МБ: {d:?}", b.len() >> 20); assert!(d.as_millis() < 1500);
    }
}
