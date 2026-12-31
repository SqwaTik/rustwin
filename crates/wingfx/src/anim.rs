//! Плавность: пружины, которые шагают вместе с кадрами экрана.
use std::time::Instant;

/// Пружина без лишних колебаний (или с лёгким отскоком, если `damp` < 1).
#[derive(Clone, Copy, Debug)]
pub struct Spring { pub x: f32, v: f32, pub to: f32, k: f32, damp: f32 }
impl Spring {
    pub fn new(x: f32, k: f32, damp: f32) -> Spring { Spring { x, v: 0.0, to: x, k, damp } }
    pub fn jump(&mut self, x: f32) { self.x = x; self.to = x; self.v = 0.0; }
    pub fn moving(&self) -> bool { self.x != self.to || self.v != 0.0 }
    /// `true`, пока движение не закончилось. Шаг мелкий, поэтому пропущенный кадр не даёт рывка.
    pub fn step(&mut self, dt: f32) -> bool {
        if !self.moving() { return false; }
        let c = 2.0 * self.k.sqrt() * self.damp;
        let n = (dt / 0.004).ceil().max(1.0);
        let h = dt / n;
        for _ in 0..n as u32 { self.v += (self.k * (self.to - self.x) - c * self.v) * h; self.x += self.v * h; }
        let e = (self.to.abs().max(1.0)) * 0.0008;
        if (self.x - self.to).abs() < e && self.v.abs() < e * 20.0 { self.jump(self.to); }
        self.moving()
    }
}
/// Время между кадрами; после простоя считается обычным кадром.
pub struct Clock(Option<Instant>);
impl Default for Clock { fn default() -> Clock { Clock(None) } }
impl Clock {
    pub fn tick(&mut self) -> f32 { let n = Instant::now(); let d = self.0.replace(n).map_or(0.016, |p| (n - p).as_secs_f32()); if d > 0.1 { 0.016 } else { d } }
}
/// Разрешены ли в Windows анимации.
pub fn enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut on = windows::core::BOOL(1);
    unsafe { let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); }
    on.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn spring_arrives_and_stops() {
        for (k, d) in [(300.0, 1.0), (260.0, 0.7), (900.0, 0.8)] { for dt in [0.004, 0.0166, 0.05] {
            let mut s = Spring::new(0.0, k, d); s.to = 1.0;
            let mut n = 0; while s.step(dt) { n += 1; assert!(n < 1000 && s.x > -0.1 && s.x < 1.2, "{} {n}", s.x); }
            assert_eq!(s.x, 1.0); assert!(n as f32 * dt < 1.2);
        } }
    }
}
