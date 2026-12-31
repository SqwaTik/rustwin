//! Раскладка элементов во всех видах папки. Координаты — от левого верхнего угла содержимого, в DIP.
use wingfx::{r, R};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View { Huge, Large, Medium, Small, List, Details, Tiles, Content }
pub const VIEWS: [View; 8] = [View::Huge, View::Large, View::Medium, View::Small, View::List, View::Details, View::Tiles, View::Content];
impl View {
    pub fn title(self) -> &'static str { ["Огромные значки", "Крупные значки", "Обычные значки", "Мелкие значки", "Список", "Таблица", "Плитка", "Содержимое"][self as usize] }
    pub fn icon(self) -> f32 { match self { View::Huge => 204.8, View::Large => 96.0, View::Medium | View::Tiles => 48.0, View::Content => 32.0, _ => 16.0 } }
    /// Подпись под картинкой.
    pub fn big(self) -> bool { matches!(self, View::Huge | View::Large | View::Medium) }
    pub fn thumbs(self) -> bool { self.big() || matches!(self, View::Tiles | View::Content) }
}
pub struct Block { pub y: f64, pub first: usize, pub n: usize, pub cols: usize, pub pitch: f32, pub h: f32 }
pub struct Head { pub y: f64, pub title: String, pub first: usize, pub n: usize, pub fold: bool }
pub struct Grid { pub blocks: Vec<Block>, pub heads: Vec<Head>, cw: f32, px: f32, x0: f32, pub w: f32, pub h: f64, flow: bool }
pub const HEAD: f32 = 24.0;
const PAD: f64 = 6.4;
/// Кого раскладываем: число элементов, группы (начало, заголовок, свёрнута), размеры подписей.
pub struct In<'a> {
    pub view: View, pub n: usize, pub groups: Vec<(usize, String, bool)>, pub w: f32, pub h: f32, pub cols_w: f32, pub list_w: f32,
    /// Число строк подписи (крупные виды) или признак полной плитки.
    pub lines: &'a mut dyn FnMut(usize) -> u32,
}
impl Default for Grid { fn default() -> Grid { Grid { blocks: vec![], heads: vec![], cw: 1.0, px: 1.0, x0: 0.0, w: 0.0, h: 0.0, flow: false } } }
impl Grid {
    pub fn new(i: In) -> Grid {
        let (cw, px) = match i.view {
            View::Huge => (218.4, 248.0), View::Large => (104.8, 112.0), View::Medium => (74.4, 77.6), View::Small => (308.0, 308.8),
            View::List => (i.list_w, i.list_w + 0.8), View::Details => (i.cols_w - 18.4, 1e9), View::Tiles => (250.4, 254.4), View::Content => ((i.w - 31.2).max(200.0), 1e9),
        };
        let mut g = Grid { cw, px, x0: 14.4, ..Default::default() };
        if i.view == View::List && i.groups.is_empty() {
            let rows = (((i.h as f64 - PAD - 6.0) / 20.8) as usize).max(1);
            g.flow = true;
            g.blocks.push(Block { y: PAD, first: 0, n: i.n, cols: rows, pitch: 20.8, h: 20.0 });
            g.w = 14.4 + i.n.div_ceil(rows) as f32 * px + 8.0;
            g.h = 0.0;
            return g;
        }
        let cols = if px > 1e6 { 1 } else { (((i.w - 14.0 - cw) / px) as usize + 1).max(1) };
        let (mut y, single) = (PAD, vec![(0, String::new(), false)]);
        let gs = if i.groups.is_empty() { &single } else { &i.groups };
        for (k, (a, t, fold)) in gs.iter().enumerate() {
            let b = gs.get(k + 1).map_or(i.n, |x| x.0);
            if !i.groups.is_empty() { g.heads.push(Head { y, title: t.clone(), first: *a, n: b - a, fold: *fold }); y += HEAD as f64; }
            if *fold { y += 6.0; continue; }
            let one = |g: &mut Grid, y: &mut f64, pitch: f32, h: f32| { g.blocks.push(Block { y: *y, first: *a, n: b - a, cols, pitch, h }); *y += (b - a).div_ceil(cols) as f64 * pitch as f64; };
            match i.view {
                View::Details => one(&mut g, &mut y, 21.6, 22.4),
                View::List => one(&mut g, &mut y, 20.8, 20.0),
                View::Small => one(&mut g, &mut y, 22.4, 21.6),
                View::Content => one(&mut g, &mut y, 48.0, 48.8),
                _ => {
                    let mut s = *a;
                    while s < b {
                        let e = (s + cols).min(b);
                        let m = (s..e).map(&mut *i.lines).max().unwrap_or(1);
                        let (h, gap) = match i.view {
                            View::Huge => (226.4 + (m - 1) as f32 * 16.0, 0.8), View::Large => (117.6 + (m - 1) as f32 * 16.0, 0.8),
                            View::Medium => (69.6 + (m - 1) as f32 * 16.0, 0.8), _ => (if m > 0 { 55.2 } else { 52.8 }, 4.0),
                        };
                        // Одинаковые соседние ряды хранятся одним блоком.
                        match g.blocks.last_mut() {
                            Some(l) if l.h == h && l.first + l.n == s && l.n % cols == 0 && s != *a => l.n += e - s,
                            _ => g.blocks.push(Block { y, first: s, n: e - s, cols, pitch: h + gap, h }),
                        }
                        y += (h + gap) as f64;
                        s = e;
                    }
                }
            }
            if !i.groups.is_empty() { y += 8.0; }
        }
        g.h = y + 6.0;
        g.w = if i.view == View::Details { i.cols_w } else { 14.4 + cw };
        g
    }
    fn block(&self, i: usize) -> Option<&Block> {
        let k = self.blocks.partition_point(|b| b.first <= i);
        self.blocks[..k].last().filter(|b| i < b.first + b.n)
    }
    /// Место элемента: x, y, ширина, высота.
    pub fn rect(&self, i: usize) -> Option<(f32, f64, f32, f32)> {
        let b = self.block(i)?;
        let k = i - b.first;
        let (row, col) = if self.flow { (k % b.cols, k / b.cols) } else { (k / b.cols, k % b.cols) };
        Some((self.x0 + if col > 0 { col as f32 * self.px } else { 0.0 }, b.y + row as f64 * b.pitch as f64, self.cw, b.h))
    }
    /// Элементы, задевающие прямоугольник.
    pub fn within(&self, x0: f32, y0: f64, x1: f32, y1: f64, mut f: impl FnMut(usize)) {
        let c = |x: f32| (((x - self.x0) / self.px).max(-1.0)).floor();
        let (c0, c1) = (if x0 - self.x0 - c(x0).max(0.0) * self.px > self.cw { c(x0) + 1.0 } else { c(x0).max(0.0) }, c(x1));
        if c1 < 0.0 { return; }
        let (c0, c1) = (c0 as usize, c1 as usize);
        let s = if self.flow { 0 } else { self.blocks.partition_point(|b| b.y + b.n.div_ceil(b.cols) as f64 * b.pitch as f64 + 1.0 < y0) };
        for b in &self.blocks[s..] {
            if b.y > y1 { break; }
            let p = b.pitch as f64;
            let mut a = ((y0 - b.y) / p).floor().max(0.0);
            if y0 - b.y - a * p > b.h as f64 { a += 1.0; }
            let e = ((y1 - b.y) / p).floor();
            if e < 0.0 { continue; }
            let (a, e) = (a as usize, e as usize);
            if self.flow {
                for col in c0..=c1.min(b.n.div_ceil(b.cols)) { for row in a..=e.min(b.cols - 1) { let i = col * b.cols + row; if i < b.n { f(b.first + i); } } }
            } else {
                for row in a..=e.min(b.n.div_ceil(b.cols).saturating_sub(1)) { for col in c0..=c1.min(b.cols - 1) { let i = row * b.cols + col; if i < b.n { f(b.first + i); } } }
            }
        }
    }
    pub fn at(&self, x: f32, y: f64) -> Option<usize> {
        let mut o = None;
        self.within(x, y, x, y, |i| if let Some(q) = self.rect(i) { if x >= q.0 && x < q.0 + q.2 && y >= q.1 && y < q.1 + q.3 as f64 { o = Some(i); } });
        o
    }
    /// Куда ведёт стрелка: dx/dy = ±1, `page` — на экран.
    pub fn step(&self, i: usize, dx: i32, dy: i32, page: Option<f32>) -> usize {
        let Some(k) = self.blocks.iter().position(|b| i >= b.first && i < b.first + b.n) else { return self.blocks.first().map_or(0, |b| b.first) };
        if self.flow {
            let b = &self.blocks[k];
            let last = b.n.saturating_sub(1);
            return match (dx, dy, page) { (_, _, Some(_)) => if dy > 0 { (i / b.cols * b.cols + b.cols - 1).min(last) } else { i / b.cols * b.cols }, (-1, ..) => i.checked_sub(b.cols).unwrap_or(i), (1, ..) => if i + b.cols <= last { i + b.cols } else if i / b.cols < last / b.cols { last } else { i }, _ => (i as i64 + dy as i64).clamp(0, last as i64) as usize };
        }
        if let Some(h) = page {
            let q = self.rect(i).unwrap();
            let t = (q.1 + dy as f64 * (h - q.3) as f64).clamp(0.0, self.h);
            let mut best = (f64::MAX, i);
            let y = t + q.3 as f64 / 2.0;
            for b in &self.blocks {
                if b.n == 0 { continue; }
                let rows = b.n.div_ceil(b.cols);
                let row = ((y - b.y) / b.pitch as f64).floor().clamp(0.0, rows as f64 - 1.0);
                let d = (b.y + row * b.pitch as f64 + b.h as f64 / 2.0 - y).abs();
                if d < best.0 { let col = ((q.0 - self.x0) / self.px).round() as usize; best = (d, b.first + (row as usize * b.cols + col).min(b.n - 1)); }
            }
            return best.1;
        }
        let b = &self.blocks[k];
        let j = i - b.first;
        let (row, col) = (j / b.cols, j % b.cols);
        let to = |b: &Block, row: usize| b.first + (row * b.cols + col).min(b.n - 1);
        match (dx, dy) {
            (-1, _) => if j > 0 { i - 1 } else { self.blocks[..k].iter().rev().find(|b| b.n > 0).map_or(i, |b| b.first + b.n - 1) },
            (1, _) => if j + 1 < b.n { i + 1 } else { self.blocks[k + 1..].iter().find(|b| b.n > 0).map_or(i, |b| b.first) },
            (_, -1) => if row > 0 { to(b, row - 1) } else { self.blocks[..k].iter().rev().find(|b| b.n > 0).map_or(i, |b| to(b, (b.n - 1) / b.cols)) },
            _ => if row < (b.n - 1) / b.cols { to(b, row + 1) } else { self.blocks[k + 1..].iter().find(|b| b.n > 0).map_or(i, |b| to(b, 0)) },
        }
    }
    pub fn first(&self) -> Option<usize> { self.blocks.iter().find(|b| b.n > 0).map(|b| b.first) }
    pub fn last(&self) -> Option<usize> { self.blocks.iter().rev().find(|b| b.n > 0).map(|b| b.first + b.n - 1) }
}
/// Где в ячейке картинка и подпись (относительно её угла).
pub fn parts(v: View, w: f32, h: f32) -> (R, R) {
    let i = v.icon();
    match v {
        View::Huge => (r((w - i) / 2.0, 1.6, i, i), r(2.0, 207.2, w - 4.0, h - 208.0)),
        View::Large => (r((w - i) / 2.0, 1.6, i, i), r(5.6, 98.4, w - 11.2, h - 98.4)),
        View::Medium => (r((w - i) / 2.0, 1.6, i, i), r(5.6, 50.4, w - 11.2, h - 50.4)),
        View::Small | View::List => (r(32.0, (h - i) / 2.0, i, i), r(49.2, 0.0, w - 51.2, h)),
        View::Details => (r(4.0, 3.0, i, i), r(24.0, 0.0, w - 24.0, h)),
        View::Tiles => (r(6.4, 2.4, i, i), r(56.8, 1.6, w - 58.0, 17.6)),
        View::Content => (r(34.4, 8.0, i, i), r(73.6, 4.8, w - 74.0, 21.6)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn g(view: View, n: usize, groups: Vec<(usize, String, bool)>) -> Grid { Grid::new(In { view, n, groups, w: 1000.0, h: 600.0, cols_w: 616.0, list_w: 165.6, lines: &mut |i| if i % 7 == 0 { 2 } else { 1 } }) }
    #[test] fn hit_matches_rect() {
        for v in VIEWS { for gr in [vec![], vec![(0, "a".into(), false), (5, "b".into(), true), (9, "c".into(), false)]] {
            let q = g(v, 200, gr.clone());
            for i in 0..200 {
                let hidden = !gr.is_empty() && (5..9).contains(&i);
                match q.rect(i) { None => assert!(hidden, "{v:?} {i}"), Some(c) => { assert!(!hidden); assert_eq!(q.at(c.0 + c.2 / 2.0, c.1 + c.3 as f64 / 2.0), Some(i), "{v:?} {i}"); } }
            }
            let mut all = vec![]; q.within(-10.0, -10.0, 1e6, 1e9, |i| all.push(i)); all.sort(); all.dedup();
            assert_eq!(all.len(), if gr.is_empty() { 200 } else { 196 }, "{v:?}");
        } }
    }
    #[test] fn arrows_reach_everything() {
        for v in VIEWS { let q = g(v, 57, vec![]); let mut i = 0; for _ in 0..57 { i = q.step(i, 1, 0, None); if q.flow { i = q.step(i, 0, 1, None); } if v == View::Details { assert!(i < 57); } } assert!(i < 57); let mut j = 56; for _ in 0..60 { j = q.step(j, 0, -1, None); } assert!(j < 14, "{v:?} {j}"); assert!(q.step(0, 0, 1, Some(500.0)) > 0); }
    }
    #[test] fn million_rows_are_one_block() { let q = g(View::Details, 1_000_000, vec![]); assert_eq!(q.blocks.len(), 1); assert_eq!(q.at(100.0, 6.4 + 21.6 * 999_999.0 + 5.0), Some(999_999)); }
}
