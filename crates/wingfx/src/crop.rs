//! Рамка обрезки и цвета рисования: общие для «Фотографий» и «Ножниц».
pub const COLORS: [u32; 12] = [0xFF000000, 0xFFFFFFFF, 0xFFE81224, 0xFFF7630C, 0xFFFFB900, 0xFF16C60C, 0xFF00B7C3, 0xFF0078D4, 0xFF886CE4, 0xFFE3008C, 0xFF8E562E, 0xFF7A7574];
pub type Rc4 = (f32, f32, f32, f32);
/// Двигает край, угол (биты 1 лево, 2 верх, 4 право, 8 низ) или всю рамку (0). `k` — отношение сторон в долях, 0 — любое.
pub fn drag(c: Rc4, h: u8, dx: f32, dy: f32, k: f32) -> Rc4 {
    const M: f32 = 0.03;
    if h == 0 { let (x, y) = (dx.clamp(-c.0, 1.0 - c.2), dy.clamp(-c.1, 1.0 - c.3)); return (c.0 + x, c.1 + y, c.2 + x, c.3 + y); }
    let mut n = c;
    if h & 1 != 0 { n.0 = (c.0 + dx).clamp(0.0, c.2 - M); }
    if h & 4 != 0 { n.2 = (c.2 + dx).clamp(c.0 + M, 1.0); }
    if h & 2 != 0 { n.1 = (c.1 + dy).clamp(0.0, c.3 - M); }
    if h & 8 != 0 { n.3 = (c.3 + dy).clamp(c.1 + M, 1.0); }
    if k <= 0.0 { return n; }
    // Противоположный край стоит на месте, у боковых ручек — середина.
    let (mut w, mut hh) = (n.2 - n.0, n.3 - n.1);
    if h & 5 == 0 || (h & 10 != 0 && w / k < hh) { w = hh * k; } else { hh = w / k; }
    let room = |a: f32, b: f32, lo: bool, hi: bool| if lo { b } else if hi { 1.0 - a } else { ((a + b) / 2.0).min(1.0 - (a + b) / 2.0) * 2.0 };
    let q = (room(c.0, c.2, h & 1 != 0, h & 4 != 0) / w).min(room(c.1, c.3, h & 2 != 0, h & 8 != 0) / hh).min(1.0);
    w *= q; hh *= q;
    let put = |a: f32, b: f32, lo: bool, hi: bool, s: f32| if lo { (b - s, b) } else if hi { (a, a + s) } else { ((a + b - s) / 2.0, (a + b + s) / 2.0) };
    let (x, y) = (put(c.0, c.2, h & 1 != 0, h & 4 != 0, w), put(c.1, c.3, h & 2 != 0, h & 8 != 0, hh));
    (x.0.max(0.0), y.0.max(0.0), x.1.min(1.0), y.1.min(1.0))
}
/// Наибольшая рамка с таким отношением сторон внутри нынешней.
pub fn fit_ratio(c: Rc4, k: f32) -> Rc4 { if k <= 0.0 { return c; } let (w, h) = (c.2 - c.0, c.3 - c.1); let (w, h) = if w / h > k { (h * k, h) } else { (w, w / k) }; let (x, y) = ((c.0 + c.2) / 2.0, (c.1 + c.3) / 2.0); (x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0) }
