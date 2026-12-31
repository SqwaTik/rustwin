//! Кнопки, которые собираются при рисовании: что нарисовано, то и нажимается. И подсказки к ним.
use crate::*;
use std::time::Instant;

pub struct Ui<A> { pub hits: Vec<(R, A)>, pub m: (f32, f32), pub down: Option<A>, tips: Vec<(R, &'static str)>, tip: Option<(R, &'static str, Instant)> }
impl<A: Copy + PartialEq> Default for Ui<A> { fn default() -> Self { Ui { hits: vec![], m: (-1.0, -1.0), down: None, tips: vec![], tip: None } } }
impl<A: Copy + PartialEq> Ui<A> {
    pub fn clear(&mut self) { self.hits.clear(); self.tips.clear(); }
    pub fn over(&self, a: R) -> bool { a.has(self.m.0, self.m.1) }
    pub fn at(&self, x: f32, y: f32) -> Option<A> { self.hits.iter().rev().find(|h| h.0.has(x, y)).map(|h| h.1) }
    pub fn hit(&mut self, a: R, act: A) { self.hits.push((a, act)); }
    /// Указатель на этой кнопке, а не на том, что лежит поверх неё.
    pub fn hot(&self, a: R, act: A) -> bool { self.over(a) && self.down.is_none_or(|d| d == act) }
    /// Кнопка со значком, с подписью или с тем и другим.
    pub fn btn(&mut self, g: &mut Gfx, t: &Theme, a: R, gl: u32, s: &str, act: A, solid: bool, tip: &'static str) {
        let hot = self.hot(a, act); let dn = hot && self.down == Some(act);
        if hot || solid { g.round(a, 4.0, if dn { t.ctl_press } else if hot { t.ctl_hover } else { t.ctl }); }
        let c = if dn { t.text2 } else { t.text };
        if s.is_empty() { if gl != 0 { g.glyph(gl, a, 16.0, c); } } else {
            let w = g.tw(s, var(14.0)); let ic = if gl != 0 { 26.0 } else { 0.0 }; let x = a.x + (a.w - w - ic) / 2.0;
            if gl != 0 { g.glyph(gl, r(x, a.y, 16.0, a.h), 16.0, c); }
            g.text(s, r(x + ic, a.y, w + 4.0, a.h), var(14.0), Al::L, c);
        }
        self.hits.push((a, act)); if !tip.is_empty() { self.tips.push((a, tip)); }
    }
    pub fn accent(&mut self, g: &mut Gfx, t: &Theme, a: R, s: &str, act: A) {
        let hot = self.hot(a, act); g.round(a, 4.0, if hot { alpha(t.accent, if self.down == Some(act) { 0.8 } else { 0.9 }) } else { t.accent });
        g.text(s, a, var(14.0), Al::C, t.on_accent); self.hits.push((a, act));
    }
    pub fn tip_for(&mut self, a: R, s: &'static str) { self.tips.push((a, s)); }
    /// Подсказка, когда указатель постоял на кнопке. `true` — скоро нужен ещё один кадр.
    pub fn tips(&mut self, g: &mut Gfx, t: &Theme) -> bool {
        let now = self.tips.iter().rev().find(|x| self.over(x.0)).copied().filter(|_| self.down.is_none());
        match (now, &self.tip) { (Some((a, s)), Some(p)) if p.1 == s && p.0.x == a.x => {} (Some((a, s)), _) => self.tip = Some((a, s, Instant::now())), _ => self.tip = None }
        let Some((a, s, at)) = self.tip else { return false };
        if at.elapsed().as_millis() < 550 { return true; }
        let w = g.tw(s, var(12.0)) + 18.0; let y = if a.y > g.h / 2.0 { a.y - 38.0 } else { a.bottom() + 8.0 };
        let q = r((a.x + a.w / 2.0 - w / 2.0).clamp(4.0, (g.w - w - 4.0).max(4.0)), y, w, 30.0);
        g.shadow(q, 4.0, 8.0, 2.0, 0.3); g.round(q, 4.0, t.flyout); g.stroke(q, 4.0, t.ctl_stroke, 1.0); g.text(s, q, var(12.0), Al::C, t.text);
        false
    }
}
