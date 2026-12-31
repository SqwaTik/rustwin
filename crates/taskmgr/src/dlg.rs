//! Окна подтверждения внутри главного окна.
use crate::Act;
use wingfx::*;

#[derive(Clone, PartialEq)]
pub enum Kind { Msg, Kill(Vec<u32>), KillTree(Vec<u32>), Eco(Vec<u32>, bool), Prio(Vec<u32>, u32), Affin(u32), Cols(usize), Reset, Dump(String), LogOff(u32), Busy, Info, Remove(String, Vec<crate::quar::Step>), Uninst(String, bool), Restore(Vec<crate::quar::Pack>), Purge(Vec<crate::quar::Pack>) }
pub struct Dlg { pub kind: Kind, pub title: String, pub text: String, pub items: Vec<(String, bool)>, pub check: Option<(String, bool)>, pub need_check: bool, pub btns: Vec<(String, u32)>, pub sy: f32, pub view: f32 }
pub const B_OK: u32 = 1;
pub const B_CANCEL: u32 = 2;
pub const B_ADMIN: u32 = 3;
pub const B_COPY: u32 = 4;
pub const B_PURGE: u32 = 5;
impl Dlg {
    pub fn new(kind: Kind, title: &str, text: &str, ok: &str) -> Dlg { Dlg { kind, title: title.into(), text: text.into(), items: vec![], check: None, need_check: false, btns: vec![(ok.into(), B_OK), ("Отмена".into(), B_CANCEL)], sy: 0.0, view: 0.0 } }
    pub fn msg(title: &str, text: &str) -> Dlg { Dlg { btns: vec![("ОК".into(), B_CANCEL)], ..Dlg::new(Kind::Msg, title, text, "") } }
    pub fn enabled(&self, b: u32) -> bool { (b != B_OK && b != B_PURGE) || ((!self.need_check || self.check.as_ref().is_some_and(|c| c.1)) && (!matches!(self.kind, Kind::Affin(_) | Kind::Remove(..) | Kind::Restore(_)) || self.items.iter().any(|i| i.1))) }
    pub fn paint(&mut self, g: &mut Gfx, t: &Theme, hot: Option<Act>, hits: &mut Vec<(R, Act)>) {
        hits.clear();
        g.fill(r(0.0, 0.0, g.w, g.h), t.smoke);
        hits.push((r(0.0, 0.0, g.w, g.h), Act::Nop));
        let w = if matches!(self.kind, Kind::Info | Kind::Remove(..) | Kind::Restore(_)) { 580.0f32 } else { 460.0 }.min(g.w - 32.0);
        let iw = w - 48.0;
        let th = g.para_h(&self.title, iw, var(20.0).w(600));
        let bh = if self.text.is_empty() { 0.0 } else { g.para_h(&self.text, iw, ui(14.0)) + 12.0 };
        let all = self.items.len() as f32 * 32.0;
        let ch = if self.check.is_some() { 40.0 } else { 0.0 };
        let lh = if self.items.is_empty() { 0.0 } else { all.min(g.h - 48.0 - th - bh - ch - 140.0).clamp(64.0, 360.0) };
        self.view = lh;
        self.sy = self.sy.clamp(0.0, (all - lh).max(0.0));
        let h = 24.0 + th + 12.0 + bh + lh + ch + 24.0 + 80.0;
        let b = r(g.snap((g.w - w) / 2.0), g.snap((g.h - h) / 2.0), w, h);
        for i in 0..8 { let e = i as f32 * 2.0; g.round(r(b.x - e, b.y - e + 6.0, b.w + 2.0 * e, b.h + 2.0 * e), 8.0 + e, 0x08000000); }
        g.round(b, 8.0, if t.dark { 0xFF2B2B2B } else { 0xFFFFFFFF });
        let mut y = b.y + 24.0;
        let x = b.x + 24.0;
        g.para(&self.title, x, y, iw, var(20.0).w(600), t.text);
        y += th + 12.0;
        if bh > 0.0 { g.para(&self.text, x, y, iw, ui(14.0), t.text); y += bh; }
        if lh > 0.0 {
            let v = r(b.x + 12.0, y, w - 24.0, lh);
            g.clip(v);
            for (i, it) in self.items.iter().enumerate() {
                let q = r(v.x, y + i as f32 * 32.0 - self.sy, v.w, 32.0);
                if q.bottom() < v.y || q.y > v.bottom() { continue; }
                if hot == Some(Act::DItem(i)) { g.round(q.inset(4.0, 1.0), 4.0, t.hover); }
                checkbox(g, t, q.x + 12.0, q.y + 6.0, it.1, hot == Some(Act::DItem(i)));
                g.text(&it.0, r(q.x + 44.0, q.y, q.w - 56.0, 32.0), ui(14.0), Al::L, t.text);
                hits.push((q.intersect(&v), Act::DItem(i)));
            }
            g.unclip();
            if all > lh { let k = lh / all; g.round(r(v.right() - 6.0, v.y + self.sy * k, 3.0, lh * k), 1.5, t.ctl_strong); }
            y += lh;
        }
        if let Some(c) = &self.check {
            let q = r(x, y + 8.0, iw, 24.0);
            checkbox(g, t, q.x, q.y + 2.0, c.1, hot == Some(Act::DCheck));
            g.text(&c.0, r(q.x + 28.0, q.y, iw - 28.0, 24.0), ui(14.0), Al::L, t.text);
            hits.push((q, Act::DCheck));
        }
        let f = r(b.x, b.bottom() - 80.0, w, 80.0);
        g.clip(f);
        g.round(r(b.x, f.y - 20.0, w, 100.0), 8.0, t.solid);
        g.hline(b.x, f.y, w, t.card_stroke | 0x10000000);
        g.unclip();
        let n = self.btns.len().max(1) as f32;
        let bw = (iw - 8.0 * (n - 1.0)) / n;
        let (bw, sx) = if n == 1.0 { (iw / 2.0, x + iw / 2.0) } else { (bw, x) };
        for (i, (l, id)) in self.btns.iter().enumerate() {
            let q = r(sx + i as f32 * (bw + 8.0), f.y + 24.0, bw, 32.0);
            button(g, t, q, l, *id == B_OK, self.enabled(*id), hot == Some(Act::DBtn(i)));
            if self.enabled(*id) { hits.push((q, Act::DBtn(i))); }
        }
        g.stroke(b, 8.0, if t.dark { 0x40000000 } else { 0x20000000 }, g.px1());
    }
}
pub fn button(g: &mut Gfx, t: &Theme, q: R, l: &str, accent: bool, on: bool, hot: bool) {
    let (bg, fg) = if accent { if on { (alpha(t.accent, if hot { 0.9 } else { 1.0 }), t.on_accent) } else { (alpha(t.text, 0.16), t.text_dis) } } else if on { (if hot { t.ctl_hover } else { t.ctl }, t.text) } else { (t.ctl_press, t.text_dis) };
    g.round(q, 4.0, bg);
    if !accent { g.stroke(q, 4.0, t.ctl_stroke, g.px1()); }
    g.text(l, q.inset(6.0, 0.0), ui(14.0), Al::C, fg);
}
pub fn checkbox(g: &mut Gfx, t: &Theme, x: f32, y: f32, on: bool, hot: bool) {
    let q = r(x, y, 20.0, 20.0);
    if on { g.round(q, 4.0, alpha(t.accent, if hot { 0.9 } else { 1.0 })); g.glyph(0xE73E, q, 12.0, t.on_accent); } else { g.round(q, 4.0, if hot { t.ctl_hover } else { t.ctl_press }); g.stroke(q, 4.0, t.ctl_strong, 1.0); }
}
