//! Рукописные линии: ручка и маркер. Одни и те же точки рисуются на экране и впечатываются в картинку.
use crate::img::Img;
use crate::{alpha, Gfx};

#[derive(Clone, Debug, PartialEq)] pub struct Stroke { pub p: Vec<(f32, f32)>, pub w: f32, pub c: u32, pub hi: bool }
fn dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx * dx + dy * dy;
    let t = if l == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l).clamp(0.0, 1.0) };
    ((p.0 - a.0 - dx * t).powi(2) + (p.1 - a.1 - dy * t).powi(2)).sqrt()
}
impl Stroke {
    fn op(&self) -> f32 { if self.hi { 0.42 } else { 1.0 } }
    fn seg(&self) -> impl Iterator<Item = ((f32, f32), (f32, f32))> + '_ { (0..self.p.len().max(2) - 1).map(|i| (self.p[i], *self.p.get(i + 1).unwrap_or(&self.p[i]))) }
    pub fn near(&self, x: f32, y: f32, rad: f32) -> bool { !self.p.is_empty() && self.seg().any(|(a, b)| dist((x, y), a, b) <= rad + self.w / 2.0) }
    /// На экран: `f` переводит точки картинки в точки окна, `k` — масштаб толщины.
    pub fn show(&self, g: &Gfx, f: impl Fn(f32, f32) -> (f32, f32), k: f32) {
        let mut v: Vec<_> = self.p.iter().map(|p| f(p.0, p.1)).collect();
        if v.len() == 1 { v.push((v[0].0 + 0.01, v[0].1)); }
        g.poly(&v, alpha(self.c, self.op()), self.w * k, None, false);
    }
    /// В картинку, с мягкими краями; самопересечения маркера не темнеют.
    pub fn draw(&self, i: &mut Img) {
        if self.p.is_empty() { return; }
        let h = self.w / 2.0;
        let m = |f: fn(f32, f32) -> f32, k: fn(&(f32, f32)) -> f32, s: f32| self.p.iter().map(k).fold(s, f);
        let (x0, y0) = ((m(f32::min, |p| p.0, f32::MAX) - h - 1.0).max(0.0) as usize, (m(f32::min, |p| p.1, f32::MAX) - h - 1.0).max(0.0) as usize);
        let (x1, y1) = (((m(f32::max, |p| p.0, f32::MIN) + h + 2.0).max(0.0) as usize).min(i.w as usize), ((m(f32::max, |p| p.1, f32::MIN) + h + 2.0).max(0.0) as usize).min(i.h as usize));
        if x0 >= x1 || y0 >= y1 { return; }
        let n = x1 - x0;
        let mut mask = vec![0f32; n * (y1 - y0)];
        for (a, b) in self.seg() {
            let lim = |v: f32, lo: usize, hi: usize| (v.max(lo as f32) as usize).min(hi);
            for y in lim(a.1.min(b.1) - h - 1.0, y0, y1)..lim(a.1.max(b.1) + h + 2.0, y0, y1) { for x in lim(a.0.min(b.0) - h - 1.0, x0, x1)..lim(a.0.max(b.0) + h + 2.0, x0, x1) {
                let v = (h + 0.5 - dist((x as f32 + 0.5, y as f32 + 0.5), a, b)).clamp(0.0, 1.0);
                let q = &mut mask[(y - y0) * n + x - x0]; if v > *q { *q = v; }
            } }
        }
        let c = [self.c as u8, (self.c >> 8) as u8, (self.c >> 16) as u8, 255];
        for y in y0..y1 { for x in x0..x1 {
            let a = mask[(y - y0) * n + x - x0] * self.op();
            if a > 0.0 { let e = (y * i.w as usize + x) * 4; for k in 0..4 { let p = &mut i.px[e + k]; *p = (*p as f32 * (1.0 - a) + c[k] as f32 * a).round() as u8; } }
        } }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn pen_and_marker() {
        let mut i = Img { w: 40, h: 20, px: vec![255; 3200] };
        let s = Stroke { p: vec![(5.0, 10.0), (30.0, 10.0)], w: 6.0, c: 0xFFFF0000, hi: false }; s.draw(&mut i);
        let at = |i: &Img, x: usize, y: usize| { let e = (y * 40 + x) * 4; [i.px[e], i.px[e + 1], i.px[e + 2]] };
        assert_eq!((at(&i, 15, 10), at(&i, 15, 2), at(&i, 38, 10)), ([0, 0, 255], [255; 3], [255; 3]));
        assert!(s.near(15.0, 12.0, 1.0) && !s.near(15.0, 18.0, 1.0));
        // Маркер, прошедший по одному месту дважды, не темнеет.
        let (mut a, mut b) = (Img { w: 40, h: 20, px: vec![255; 3200] }, Img { w: 40, h: 20, px: vec![255; 3200] });
        Stroke { p: vec![(5.0, 10.0), (30.0, 10.0)], w: 6.0, c: 0xFFFFFF00, hi: true }.draw(&mut a);
        Stroke { p: vec![(5.0, 10.0), (30.0, 10.0), (5.0, 10.0)], w: 6.0, c: 0xFFFFFF00, hi: true }.draw(&mut b); assert!(a == b);
        Stroke { p: vec![(-50.0, -50.0)], w: 4.0, c: !0, hi: false }.draw(&mut a); Stroke { p: vec![(39.0, 19.0)], w: 30.0, c: !0, hi: false }.draw(&mut a);
    }
}
