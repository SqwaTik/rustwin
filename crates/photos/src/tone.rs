//! Обработка: свет, цвет, фильтры, наклон и обрезка. Одинаково для просмотра и для сохранения.
use wingfx::img::Img;
use wingfx::ink::Stroke;

/// Яркость, экспозиция, контрастность, светлые участки, тени, виньетка, насыщенность, теплота, оттенок: от −1 до 1.
pub type Adj = [f32; 9];
pub const NAMES: [&str; 9] = ["Яркость", "Экспозиция", "Контрастность", "Светлые участки", "Тени", "Виньетка", "Насыщенность", "Теплота", "Оттенок"];
/// Имя, поправки, доля чёрно-белого, доля сепии, приподнятый чёрный.
pub const FILTERS: [(&str, Adj, f32, f32, f32); 10] = [
    ("Оригинал", [0.0; 9], 0.0, 0.0, 0.0),
    ("Сочный", [0.0, 0.03, 0.18, 0.0, 0.08, 0.0, 0.38, 0.0, 0.0], 0.0, 0.0, 0.0),
    ("Тёплый", [0.02, 0.03, 0.06, 0.0, 0.05, 0.0, 0.1, 0.38, 0.02], 0.0, 0.0, 0.0),
    ("Холодный", [0.0, 0.0, 0.1, 0.0, 0.0, 0.0, -0.05, -0.38, 0.0], 0.0, 0.0, 0.0),
    ("Кино", [-0.03, 0.0, 0.22, -0.15, 0.1, 0.3, -0.12, 0.12, -0.12], 0.0, 0.0, 0.03),
    ("Выцветший", [0.04, 0.0, -0.2, -0.1, 0.0, 0.0, -0.28, 0.12, 0.05], 0.0, 0.0, 0.1),
    ("Закат", [0.0, 0.05, 0.08, -0.1, 0.1, 0.2, 0.22, 0.55, 0.22], 0.0, 0.0, 0.0),
    ("Сепия", [0.0, 0.0, 0.05, 0.0, 0.0, 0.15, 0.0, 0.0, 0.0], 0.0, 0.85, 0.02),
    ("Ч/б", [0.0, 0.0, 0.05, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 1.0, 0.0, 0.0),
    ("Нуар", [-0.04, 0.0, 0.5, 0.1, -0.1, 0.45, 0.0, 0.0, 0.0], 1.0, 0.0, 0.0),
];
#[derive(Clone, PartialEq, Debug)]
pub struct Edit { pub q: i32, pub fx: bool, pub fy: bool, pub ang: f32, pub crop: (f32, f32, f32, f32), pub adj: Adj, pub filter: usize, pub ink: Vec<Stroke> }
impl Default for Edit { fn default() -> Edit { Edit { q: 0, fx: false, fy: false, ang: 0.0, crop: (0.0, 0.0, 1.0, 1.0), adj: [0.0; 9], filter: 0, ink: vec![] } } }

pub fn tone(i: &mut Img, a: &Adj, filter: usize) {
    let (_, f, mono, sepia, lift) = FILTERS[filter.min(FILTERS.len() - 1)];
    if a.iter().all(|x| *x == 0.0) && filter == 0 { return; }
    let v: Vec<f32> = (0..9).map(|k| (a[k] + f[k]).clamp(-1.5, 1.5)).collect();
    // Всё, что зависит только от самой яркости точки, считаем один раз.
    let ex = 2f32.powf(v[1] * 1.5);
    let lut: Vec<f32> = (0..256).map(|x| {
        let mut x = (x as f32 / 255.0 * ex).min(1.0);
        x = x.powf(2f32.powf(-v[0]));
        let k = v[2];
        x = if k >= 0.0 { let s = x * x * (3.0 - 2.0 * x); let s = s * s * (3.0 - 2.0 * s) * 0.5 + s * 0.5; x + (s - x) * k.min(1.0) } else { 0.5 + (x - 0.5) * (1.0 + k * 0.6) };
        lift + x * (1.0 - lift)
    }).collect();
    let (w, h) = (i.w as usize, i.h as usize);
    let (hi, sh, vg, sat, warm, tint) = (v[3], v[4], v[5], 1.0 + v[6], v[7] * 0.18, v[8] * 0.14);
    let n = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let rows = h.div_ceil(n).max(1);
    std::thread::scope(|s| for (ci, ch) in i.px.chunks_mut(rows * w * 4).enumerate() { let lut = &lut; s.spawn(move || for (y, row) in ch.chunks_exact_mut(w * 4).enumerate() {
        let dy = ((y + ci * rows) as f32 / h as f32 - 0.5) * 2.0;
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            let al = p[3] as f32 / 255.0;
            if al == 0.0 { continue; }
            let g = |c: u8| lut[if p[3] == 255 { c as usize } else { (c as f32 / al).min(255.0) as usize }];
            let (mut b, mut gr, mut r) = (g(p[0]), g(p[1]), g(p[2]));
            let l = 0.114 * b + 0.587 * gr + 0.299 * r;
            let m = 1.0 + (sh * 0.9 * (1.0 - l).powi(3) + hi * 0.45 * l * l) * if l > 0.0 { 1.0 } else { 0.0 };
            r *= m * (1.0 + warm + tint * 0.5); gr *= m * (1.0 - tint); b *= m * (1.0 - warm + tint * 0.5);
            let l = 0.114 * b + 0.587 * gr + 0.299 * r;
            let k = sat.max(0.0) * (1.0 - mono);
            r = l + (r - l) * k; gr = l + (gr - l) * k; b = l + (b - l) * k;
            if sepia > 0.0 { r += (l * 1.07 + 0.05 - r) * sepia; gr += (l * 0.86 + 0.03 - gr) * sepia; b += (l * 0.66 - b) * sepia; }
            if vg != 0.0 { let dx = (x as f32 / w as f32 - 0.5) * 2.0; let d = ((dx * dx + dy * dy) / 2.0).powf(1.3); if vg > 0.0 { let k = 1.0 - vg.min(1.0) * d; r *= k; gr *= k; b *= k; } else { let k = -vg * d; r += (1.0 - r) * k; gr += (1.0 - gr) * k; b += (1.0 - b) * k; } }
            for (q, c) in p.iter_mut().zip([b, gr, r]) { *q = (c.clamp(0.0, 1.0) * al * 255.0 + 0.5) as u8; }
        }
    }); });
}
/// Во сколько раз увеличить наклонённую картинку, чтобы она закрыла прежний прямоугольник.
pub fn cover(w: f32, h: f32, deg: f32) -> f32 { let (s, c) = deg.abs().to_radians().sin_cos(); c + s * (w / h).max(h / w) }
/// Точка картинки (в точках) после наклона и обратно.
pub fn lean(x: f32, y: f32, w: f32, h: f32, deg: f32, back: bool) -> (f32, f32) {
    let k = cover(w, h, deg); let (s, c) = (if back { -deg } else { deg }).to_radians().sin_cos();
    let k = if back { 1.0 / k } else { k };
    let (dx, dy) = (x - w / 2.0, y - h / 2.0);
    (w / 2.0 + (dx * c - dy * s) * k, h / 2.0 + (dx * s + dy * c) * k)
}
pub fn frame(mut i: Img, e: &Edit) -> Img { i = i.turned(e.q); if e.fx { i.flip(true); } if e.fy { i.flip(false); } i }
/// Полный проход: поворот, цвет, рисунок, наклон, обрезка. `ink` хранится в долях ширины.
pub fn bake(i: Img, e: &Edit) -> Img {
    let mut i = frame(i, e);
    tone(&mut i, &e.adj, e.filter);
    let w = i.w as f32;
    for s in &e.ink { Stroke { p: s.p.iter().map(|p| (p.0 * w, p.1 * w)).collect(), w: s.w * w, ..s.clone() }.draw(&mut i); }
    if e.ang != 0.0 { i = leaned(&i, e.ang); }
    let (w, h) = (i.w as f32, i.h as f32);
    if e.crop == (0.0, 0.0, 1.0, 1.0) { return i; }
    let (x, y) = ((e.crop.0 * w).round(), (e.crop.1 * h).round());
    i.crop(x as u32, y as u32, ((e.crop.2 * w).round() - x).max(1.0) as u32, ((e.crop.3 * h).round() - y).max(1.0) as u32)
}
fn leaned(i: &Img, deg: f32) -> Img {
    let (w, h) = (i.w as usize, i.h as usize);
    let mut o = Img { w: i.w, h: i.h, px: vec![0; i.px.len()] };
    let n = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let rows = h.div_ceil(n).max(1);
    std::thread::scope(|s| for (ci, ch) in o.px.chunks_mut(rows * w * 4).enumerate() { s.spawn(move || for (y, row) in ch.chunks_exact_mut(w * 4).enumerate() { for (x, p) in row.chunks_exact_mut(4).enumerate() {
        let (sx, sy) = lean(x as f32 + 0.5, (y + ci * rows) as f32 + 0.5, w as f32, h as f32, deg, true);
        let (sx, sy) = ((sx - 0.5).clamp(0.0, w as f32 - 1.0), (sy - 0.5).clamp(0.0, h as f32 - 1.0));
        let (x0, y0) = (sx as usize, sy as usize); let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1)); let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
        for k in 0..4 { let g = |x: usize, y: usize| i.px[(y * w + x) * 4 + k] as f32; p[k] = ((g(x0, y0) * (1.0 - fx) + g(x1, y0) * fx) * (1.0 - fy) + (g(x0, y1) * (1.0 - fx) + g(x1, y1) * fx) * fy + 0.5) as u8; }
    } }); });
    o
}
/// Уменьшает или увеличивает до точного размера.
pub fn sized(i: &Img, w: u32, h: u32) -> Img {
    // Сначала по строкам, затем по столбцам; при уменьшении усредняем все попавшие точки.
    fn axis(src: &[u8], n: usize, m: usize, lines: usize, step: usize, line: usize, out: &mut [u8], os: usize, ol: usize) {
        let k = n as f32 / m as f32;
        let r = k.max(1.0);
        let ws: Vec<(usize, Vec<f32>)> = (0..m).map(|x| { let c = (x as f32 + 0.5) * k; let (a, b) = (((c - r).floor().max(0.0)) as usize, ((c + r).ceil() as usize).min(n)); let mut v: Vec<f32> = (a..b).map(|q| (1.0 - ((q as f32 + 0.5 - c) / r).abs()).max(0.0)).collect(); let s: f32 = v.iter().sum(); v.iter_mut().for_each(|x| *x /= s); (a, v) }).collect();
        for l in 0..lines { for (x, (a, v)) in ws.iter().enumerate() { let mut c = [0f32; 4]; for (j, q) in v.iter().enumerate() { let e = l * line + (a + j) * step; for k in 0..4 { c[k] += src[e + k] as f32 * q; } } let e = l * ol + x * os; for k in 0..4 { out[e + k] = (c[k] + 0.5) as u8; } } }
    }
    let (sw, sh, dw, dh) = (i.w as usize, i.h as usize, w.max(1) as usize, h.max(1) as usize);
    let mut t = vec![0; dw * sh * 4]; axis(&i.px, sw, dw, sh, 4, sw * 4, &mut t, 4, dw * 4);
    let mut o = vec![0; dw * dh * 4]; axis(&t, sh, dh, dw, dw * 4, 4, &mut o, dw * 4, 4);
    Img { w: dw as u32, h: dh as u32, px: o }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn pic(w: u32, h: u32) -> Img { Img { w, h, px: (0..w * h).flat_map(|i| [(i % w * 255 / w) as u8, (i / w * 255 / h) as u8, 120, 255]).collect() } }
    #[test] fn untouched_picture_does_not_change() { let a = pic(50, 30); assert!(bake(a.clone(), &Edit::default()) == a); }
    #[test] fn light_and_colour_go_the_right_way() {
        let avg = |i: &Img, k: usize| i.px.iter().skip(k).step_by(4).map(|x| *x as f64).sum::<f64>() / (i.w * i.h) as f64;
        let a = pic(64, 48);
        for (k, up) in [(0, true), (1, true), (4, true), (5, false)] { let mut b = a.clone(); let mut v = [0.0; 9]; v[k] = 0.7; tone(&mut b, &v, 0); assert_eq!((0..3).map(|c| avg(&b, c)).sum::<f64>() > (0..3).map(|c| avg(&a, c)).sum(), up, "{k}"); }
        let mut b = a.clone(); tone(&mut b, &[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0], 0); assert!(b.px.chunks(4).all(|p| p[0].abs_diff(p[2]) < 2));
        let mut b = a.clone(); tone(&mut b, &[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0], 0); assert!(avg(&b, 2) > avg(&a, 2) && avg(&b, 0) < avg(&a, 0));
        for f in 1..FILTERS.len() { let mut b = a.clone(); tone(&mut b, &[0.0; 9], f); assert!(b != a && b.px.chunks(4).all(|p| p[3] == 255)); }
        // Прозрачные точки не должны вылезать за свою прозрачность.
        let mut b = Img { w: 2, h: 1, px: vec![40, 40, 40, 80, 0, 0, 0, 0] }; tone(&mut b, &[1.0; 9], 1); assert!(b.px[..4].iter().all(|x| *x <= 80) && b.px[4..] == [0; 4]);
    }
    #[test] fn lean_covers_and_reverses() {
        let (w, h) = (300.0, 200.0);
        for d in [-45.0, -10.0, 3.0, 30.0] { let p = lean(20.0, 30.0, w, h, d, false); let q = lean(p.0, p.1, w, h, d, true); assert!((q.0 - 20.0).abs() < 0.01 && (q.1 - 30.0).abs() < 0.01);
            for (x, y) in [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)] { let s = lean(x, y, w, h, d, true); assert!(s.0 > -0.5 && s.1 > -0.5 && s.0 < w + 0.5 && s.1 < h + 0.5, "{d} {s:?}"); } }
        assert!(leaned(&Img { w: 60, h: 40, px: vec![255; 9600] }, 20.0).px.iter().all(|p| *p == 255));
    }
    #[test] fn crop_ink_and_size() {
        let mut e = Edit { crop: (0.25, 0.5, 0.75, 1.0), ..Default::default() }; e.ink.push(Stroke { p: vec![(0.5, 0.45)], w: 0.1, c: 0xFFFF0000, hi: false });
        let b = bake(Img { w: 100, h: 60, px: vec![255; 24000] }, &e); assert_eq!((b.w, b.h), (50, 30)); let k = ((15 * 50 + 25) * 4) as usize; assert_eq!(b.px[k..k + 3], [0, 0, 255]);
        e.q = 1; e.ink.clear(); let b = bake(pic(100, 60), &e); assert_eq!((b.w, b.h), (30, 50));
        let s = sized(&Img { w: 100, h: 60, px: vec![200; 24000] }, 33, 20); assert!((s.w, s.h) == (33, 20) && s.px.iter().all(|x| x.abs_diff(200) < 2)); assert_eq!(sized(&s, 120, 7).px.len(), 3360);
    }
}
