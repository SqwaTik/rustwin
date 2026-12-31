//! Отрисовка окна Проводника. Размеры сняты с оригинала.
use crate::{art::{self, Art}, grid::*, icons::{self, Ic}, menus::*, model::*, ops, ui::*};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
use wingfx::win::*;
use wingfx::*;

pub struct Pal { pub title: u32, pub nav: u32, pub line: u32, pub field: u32, pub body: u32, pub stat: u32, pub text: u32, pub t2: u32, pub dis: u32, pub hover: u32, pub sel: u32, pub selb: u32, pub off: u32, pub hs: u32, pub hsb: u32, pub split: u32, pub rule: u32, pub cmd: u32 }
pub fn pal(t: &Theme) -> Pal {
    if t.dark { Pal { title: 0xFF202020, nav: 0xFF2C2C2C, line: 0xFF3A3A3A, field: 0xFF383838, body: 0xFF191919, stat: 0xFF1C1C1C, text: 0xFFFFFFFF, t2: 0xFFDEDEDE, dis: 0xFF6D6D6D, hover: 0xFF4D4D4D, sel: 0xFF626262, selb: 0xFF60CDFF, off: 0xFF333333, hs: 0xFF505050, hsb: 0xFFC3C3C3, split: 0xFF202020, rule: 0xFF636363, cmd: 0xFF191919 } }
    else { Pal { title: 0xFFE8E8E8, nav: 0xFFF7F7F7, line: 0xFFE5E5E5, field: 0xFFFFFFFF, body: 0xFFFFFFFF, stat: 0xFFF3F3F3, text: 0xFF000000, t2: 0xFF5D5D5D, dis: 0xFFA0A0A0, hover: 0xFFE5F3FF, sel: 0xFFCCE8FF, selb: 0xFF99D1FF, off: 0xFFD9D9D9, hs: 0xFFD8ECFF, hsb: 0xFF99D1FF, split: 0xFFF0F0F0, rule: 0xFFE5E5E5, cmd: 0xFFFFFFFF } }
}
pub fn cell(e: &Entry, by: By) -> String {
    match by {
        By::Name => e.label().into(), By::Date => fdate(e.mtime), By::Created => fdate(e.ctime), By::Type => e.ty.to_string(),
        By::Path => e.path.as_deref().and_then(parent).unwrap_or_default(),
        // Файлы — в КБ, как в оригинале; папки — крупными единицами, чтобы вес читался сразу.
        By::Size => if e.dir() { weight(e) } else { fkb(e.size) },
    }
}
pub fn weight(e: &Entry) -> String { match e.known { Known::Done | Known::Part if e.dir() => fsize(e.size), Known::Deny if e.dir() => if e.size > 0 { fsize(e.size) } else { "нет доступа".into() }, Known::No if e.dir() => String::new(), _ => fsize(e.size) } }
const MARK: u32 = 0xFFFFFFFF;

impl Ui {
    fn hov(&self, z: Z) -> bool { self.hot == Some(z) && matches!(self.drag, Drag::No) }
    fn btn(&mut self, g: &mut Gfx, a: R, z: Z, on: bool) { if on { let t = self.t; if self.hov(z) { g.round(a, 4.0, if self.down == Some(z) { t.press } else { t.hover }); } self.zones.push((a, z)); } }
    pub fn draw(&mut self, g: &mut Gfx, cx: &Ctx) {
        (self.w, self.hh) = (g.w, g.h);
        self.icons.frame();
        self.icons.take();
        self.zones.clear();
        if self.cut.1 != 0 && self.cut.1 != unsafe { GetClipboardSequenceNumber() } { self.cut = Default::default(); }
        self.layout();
        let p = pal(&self.t);
        g.fill(r(0.0, 0.0, g.w, g.h), p.body);
        self.drops.borrow_mut().at.clear();
        self.list(g, &p);
        self.head(g, &p);
        self.tree(g, &p);
        if self.panel() { self.side_info(g, &p); }
        self.status(g, &p);
        self.commands(g, &p);
        self.nav(g, &p);
        self.tab_row(g, &p, cx);
        if let Some((x, y, s)) = self.tip.clone() {
            let w = s.lines().map(|l| g.tw(l, ui(12.0))).fold(0.0, f32::max).min(520.0) + 18.0;
            let h = g.para_h(&s, w - 16.0, ui(12.0)) + 11.0;
            let (x, y) = ((x + 2.0).min(g.w - w - 4.0).max(4.0), if y + 20.0 + h > g.h { y - h - 6.0 } else { y + 20.0 });
            g.round(r(x, y, w, h), 4.0, if self.t.dark { 0xFF2B2B2B } else { 0xFFF9F9F9 });
            g.stroke(r(x, y, w, h), 4.0, p.rule, 1.0);
            g.para(&s, x + 8.0, y + 5.0, w - 16.0, ui(12.0), p.text);
        }
    }
    fn tab_row(&mut self, g: &mut Gfx, p: &Pal, cx: &Ctx) {
        let t = self.t;
        g.fill(r(0.0, 0.0, g.w, 40.8), p.title);
        let n = self.tabs.len();
        let tw = ((g.w - 8.8 - 46.0 - 138.0) / n as f32).clamp(40.0, 240.0);
        for i in 0..n {
            let a = r(8.8 + i as f32 * tw, 8.8, tw, 32.0);
            let on = i == self.at;
            if on {
                g.round(r(a.x, a.y, a.w, 40.0), 8.0, p.nav);
                g.fill(r(a.x - 4.0, 36.8, a.w + 8.0, 4.0), p.nav);
                g.circle(a.x - 4.0, 36.8, 4.0, p.title); g.circle(a.right() + 4.0, 36.8, 4.0, p.title);
            } else if self.hov(Z::Tab(i)) || self.hov(Z::TabX(i)) { g.round(a, 6.0, t.hover); }
            else if i + 1 < n && i + 1 != self.at { g.vline(a.right(), 16.8, 16.0, p.line); }
            self.zones.push((r(a.x, 4.0, a.w, 36.8), Z::Tab(i)));
            let (ic, path) = match &self.tabs[i].loc { Loc::Home => (Ic::Path(HOME.into()), HOME.to_string()), Loc::Pc => (Ic::Path(PC.into()), PC.into()), Loc::Dir(d) => (folder_ic(d), d.clone()) };
            self.icons.draw(g, &ic, &path, r(a.x + 8.0, 16.8, 16.0, 16.0), false, 1.0);
            let x = r(a.right() - 36.0, 12.8, 32.0, 24.0);
            let close = tw > 90.0;
            let title = self.tabs[i].title.clone();
            g.text(&title, r(a.x + 33.6, a.y, (a.w - 33.6 - if close { 40.0 } else { 4.0 }).max(0.0), 32.0), var(12.0).w(if on { 600 } else { 400 }), Al::L, p.text);
            if close { self.btn(g, x, Z::TabX(i), true); g.glyph(0xE8BB, x, 10.0, p.text); }
        }
        let a = r(8.8 + n as f32 * tw + 7.2, 13.6, 32.0, 24.0);
        self.btn(g, a, Z::NewTab, true);
        g.glyph(0xE710, a, 12.0, p.text);
        caption_buttons(g, &t, cx, 40.8, true);
    }
    fn nav(&mut self, g: &mut Gfx, p: &Pal) {
        let t = self.t;
        g.fill(r(0.0, 40.8, g.w, 48.0), p.nav);
        g.hline(0.0, 88.8, g.w, p.line);
        let tb = self.tab();
        let can = [tb.pos > 0 || tb.find.is_some(), tb.pos + 1 < tb.hist.len(), matches!(tb.loc, Loc::Dir(_)) || tb.loc == Loc::Home, true];
        for (i, gl) in [0xE72B, 0xE72A, 0xE74A, 0xE72C].into_iter().enumerate() {
            let a = r(27.2 + i as f32 * 48.0 - 20.0, 48.8, 40.0, 32.0);
            self.btn(g, a, Z::Nav(i as u8), can[i]);
            g.glyph(gl, a, 12.8, if can[i] { p.text } else { p.dis });
        }
        let sw = if g.w > 900.0 { 277.6 } else { ((g.w - 210.0) * 0.32).max(90.0) };
        let s = r(g.w - 11.2 - sw, 48.8, sw, 32.0);
        let a = r(201.6, 48.8, (s.x - 8.0 - 201.6).max(40.0), 32.0);
        self.field(g, a, self.addr_on, p);
        if self.addr_on {
            self.zones.push((a, Z::Addr));
            self.addr.paint(g, r(a.x + 9.6, a.y, a.w - 20.0, a.h), var(14.0), p.text, "", p.dis, t.accent_base);
        } else { self.crumbs(g, a, p); }
        self.field(g, s, self.finder.focus, p);
        self.zones.push((s, Z::Find));
        let has = !self.finder.is_empty();
        let hint = format!("Поиск в: {}", self.tab().crumbs.last().map_or("", |c| &c.0));
        self.finder.paint(g, r(s.x + 14.4, s.y, s.w - 14.4 - 36.0, s.h), var(14.0), p.text, &hint, if t.dark { 0xFFCFCFCF } else { 0xFF606060 }, t.accent_base);
        let m = r(s.right() - 34.4, s.y + 4.0, 28.0, 24.0);
        if has { self.btn(g, m, Z::FindX, true); g.glyph(0xE8BB, m, 10.0, p.text); } else { g.glyph(0xE721, m, 12.0, p.text); }
    }
    fn field(&self, g: &Gfx, a: R, focus: bool, p: &Pal) {
        g.round(a, 4.0, if focus && self.t.dark { 0xFF1F1F1F } else { p.field });
        if !self.t.dark { g.stroke(a, 4.0, p.line, 1.0); }
        if focus { g.stroke(a, 4.0, p.line, 1.0); g.fill(r(a.x + 2.0, a.bottom() - 2.0, a.w - 4.0, 2.0), self.t.accent); }
    }
    fn crumbs(&mut self, g: &mut Gfx, a: R, p: &Pal) {
        self.zones.push((a, Z::Addr));
        g.glyph(if self.tab().loc == Loc::Home { 0xE80F } else { 0xE7F4 }, r(a.x + 13.6, a.y + 8.0, 16.0, 16.0), 15.2, p.text);
        let c = r(a.x + 39.2, a.y + 4.0, 25.6, 24.0);
        self.btn(g, c, Z::Root, true);
        g.glyph(0xE76C, c, 11.0, p.text);
        let names: Vec<String> = self.tab().crumbs.iter().map(|c| c.0.clone()).collect();
        let f = var(14.0);
        let w: Vec<f32> = names.iter().map(|n| g.tw(n, f) * 1.018 + 16.0).collect();
        let (x0, end) = (a.x + 65.6, a.right() - 30.0);
        let n = names.len();
        // Не поместившееся начало пути прячется в «…».
        let mut k = 0;
        while k + 1 < n && w[k..].iter().map(|x| x + 24.0).sum::<f32>() + if k > 0 { 30.4 } else { 0.0 } > end - x0 { k += 1; }
        let mut x = x0;
        if k > 0 { let q = r(x, a.y + 4.0, 30.4, 24.0); self.btn(g, q, Z::Dots, true); g.glyph(0xE712, r(q.x + 0.8, q.y - 0.8, q.w, q.h), 13.6, p.text); x += 30.4; }
        for i in k..n {
            let q = r(x, a.y + 4.0, w[i].min((end - x - 24.0).max(20.0)), 24.0);
            self.btn(g, q, Z::Crumb(i), true);
            self.drop_at(q, i);
            g.text(&names[i], r(q.x + 8.8, q.y - 1.0, q.w, 24.0), f, Al::L, p.text);
            x += q.w;
            { let q = r(x + 1.6, a.y + 4.0, 24.0, 24.0); self.btn(g, q, Z::Chev(i), true); g.glyph(if self.menu.as_ref().is_some_and(|m| m.from == Some(Z::Chev(i))) { 0xE70D } else { 0xE76C }, q, 11.0, p.text); x += 25.6; }
        }
    }
    fn drop_at(&mut self, q: R, i: usize) { if let Loc::Dir(d) = &self.tab().crumbs[i].1 { self.drops.borrow_mut().at.push((q, d.clone(), true)); } }
    fn commands(&mut self, g: &mut Gfx, p: &Pal) {
        g.fill(r(0.0, 89.6, g.w, 46.4), p.cmd);
        g.hline(0.0, 135.2, g.w, p.line);
        let t = self.tab();
        let (home, pc) = (t.is_home(), t.loc == Loc::Pc && t.find.is_none());
        let n = t.npicked();
        let real = !home && !pc;
        let paste = real && t.find.is_none() && ops::can_paste();
        let full = g.w > if home { 960.0 } else { 850.0 };
        let view = t.view;
        let files = real && t.picked().iter().take(50).any(|i| !t.v[*i].dir());
        let fnew = real && t.find.is_none() && t.err.is_none();
        let mut x = 0.0;
        let q = |v: f32| v / 1.25 - 7.2;
        // Место значка, подпись, стрелка — в пикселях снимка оригинала.
        let mut v = vec![(NEW, Art::New, 41.0, "Создать", 62.0, 128.0, fnew), (0, Art::New, 153.0, "", 0.0, 0.0, true),
            (CUT, Art::Cut, 186.0, "", 0.0, 0.0, real && n > 0), (COPY, Art::Copy, 246.0, "", 0.0, 0.0, n > 0), (PASTE, Art::Paste, 306.0, "", 0.0, 0.0, paste), (RENAME, Art::Rename, 366.0, "", 0.0, 0.0, real && n > 0), (SHARE, Art::Share, 426.0, "", 0.0, 0.0, files), (DEL, Art::Delete, 486.0, "", 0.0, 0.0, real && n > 0),
            (0, Art::New, 519.0, "", 0.0, 0.0, true), (SORT, Art::Sort, 549.0, "Сортировать", 569.0, 669.0, real), (VIEW, Art::V(view), 720.0, "Просмотреть", 740.0, 843.0, !home)];
        let more = if home { v.push((FILTER, Art::Filter, 892.0, "Фильтр", 911.0, 974.0, false)); 1000.0 } else { 868.0 };
        v.push((0, Art::New, more, "", 0.0, 0.0, true));
        let mut end = 0.0;
        for (id, a, ic, text, tx, ch, on) in v {
            if id == 0 { let sx = if full { q(ic) } else { x += 8.0; x + 4.0 }; g.vline(sx, 97.6, 32.0, if self.t.dark { 0xFF2C2C2C } else { p.line }); end = sx; if !full { x += 8.0; } continue; }
            let c = if full { q(ic) } else { x += 40.0; x - 14.0 };
            let b = if full && !text.is_empty() { r(c - 14.0, 96.0, q(ch) - c + 28.0, 32.0) } else { r(c - 18.0, 96.0, 36.0, 32.0) };
            self.btn(g, b, Z::Cmd(id), on);
            let bg = if on && self.hov(Z::Cmd(id)) { if self.t.dark { 0xFF272727 } else { 0xFFF6F6F6 } } else { p.cmd };
            let (mc, ac) = if on { (p.text, if self.t.dark { 0xFF60CDFF } else { self.t.accent }) } else { (p.dis, if self.t.dark { 0xFF35586A } else { p.dis }) };
            art::draw(g, a, c, 113.6, mc, ac, bg);
            if full && !text.is_empty() {
                g.text(text, r(q(tx), 104.0, 120.0, 19.2), var(12.0), Al::L, if on { p.text } else { p.dis });
                g.glyph(0xE70D, r(q(ch) - 6.8, 107.6, 12.0, 12.0), 7.0, if on { p.text } else { p.dis });
            }
        }
        let b = if full { r(end + 7.0, 96.0, 36.0, 32.0) } else { r(end + 8.0, 96.0, 36.0, 32.0) };
        self.btn(g, b, Z::Cmd(MORE), true);
        g.glyph(0xE712, r(b.x, b.y + 1.6, b.w, b.h), 19.6, p.text);
        let wide = g.w > 720.0;
        let c = g.w - if wide { 92.0 } else { 26.0 };
        let b = r(c - 14.0, 96.0, if wide { 88.0 } else { 32.0 }, 32.0);
        if self.info { g.round(b, 4.0, self.t.ctl); }
        self.btn(g, b, Z::Cmd(INFO), true);
        art::draw(g, Art::Info, c, 113.6, p.text, if self.t.dark { 0xFF60CDFF } else { self.t.accent }, if self.hov(Z::Cmd(INFO)) || self.info { if self.t.dark { 0xFF272727 } else { 0xFFF6F6F6 } } else { p.cmd });
        if wide { g.text("Сведения", r(g.w - 76.8, 104.0, 70.0, 19.2), var(12.0), Al::L, p.text); }
    }
    fn tree(&mut self, g: &mut Gfx, p: &Pal) {
        let bot = g.h - 24.8;
        let a = r(0.0, 136.0, self.tw - 3.2, bot - 136.0);
        g.fill(r(0.0, 136.0, self.tw - 0.8, a.h), p.body);
        g.fill(r(a.right(), 136.0, 3.2, a.h), p.split);
        let full = self.rows.len() as f32 * 24.0 + 8.0;
        self.tsy = self.tsy.clamp(0.0, (full - a.h).max(0.0));
        let sel = self.tree_sel();
        let hot = self.drops.borrow().hot.clone();
        g.clip(a);
        for i in 0..self.rows.len() {
            let y = 140.0 + i as f32 * 24.0 - self.tsy;
            if y + 24.0 < a.y || y > bot { continue; }
            let q = r(2.4, y, a.w - 4.0, 24.0);
            if self.rows[i].sep { g.hline(10.4, y + 12.0, (a.w - 18.0).max(0.0), 0xFF383838 & if self.t.dark { 0xFFFFFFFF } else { 0 } | if self.t.dark { 0 } else { p.line }); continue; }
            let vis = q.intersect(&a);
            self.zones.push((vis, Z::Tree(i)));
            let over = self.hot == Some(Z::Tree(i)) || self.hot == Some(Z::TreeX(i));
            let row = &self.rows[i];
            let drop = matches!((&row.loc, &hot), (Loc::Dir(d), Some(h)) if d == h);
            if sel == Some(i) { g.fill(q, if self.t.dark { 0xFF333333 } else { 0xFFCCE8FF }); } else if over || drop { g.fill(q, if self.t.dark { 0xFF2D2D2D } else { p.hover }); }
            if let Loc::Dir(d) = &row.loc { self.drops.borrow_mut().at.push((vis, d.clone(), true)); }
            let x = 26.4 + row.depth as f32 * 8.0;
            self.icons.draw(g, &row.ic, &row.node.path, r(x, y + 4.0, 16.0, 16.0), false, 1.0);
            g.clip(r(x + 20.0, y, (q.right() - x - 20.0).max(0.0), 24.0));
            g.text(&row.node.name, r(x + 20.0, y, 2000.0, 24.0), ui(12.0), Al::L, p.text);
            g.unclip();
            if row.node.pin { let px = r(q.right() - 16.0, y + 6.0, 12.0, 12.0); g.fill(r(px.x - 4.0, y, 20.0, 24.0), if sel == Some(i) { if self.t.dark { 0xFF333333 } else { 0xFFCCE8FF } } else if over || drop { if self.t.dark { 0xFF2D2D2D } else { p.hover } } else { p.body }); g.glyph(0xE842, r(px.x + 2.4, px.y, 12.0, 12.0), 11.0, if self.t.dark { 0xFF9A9A9A } else { 0xFF707070 }); }
            let mx = self.mouse.0;
            if let Some(o) = row.open { if mx >= 0.0 && mx < self.tw && self.mouse.1 > 136.0 || o && row.loc != Loc::Pc { let c = r(x - 16.0, y, 15.0, 24.0); self.zones.push((c, Z::TreeX(i))); let hc = self.hot == Some(Z::TreeX(i)); g.glyph(if o { 0xE70D } else { 0xE76C }, c, 8.0, if hc { p.text } else { 0xFF9A9A9A }); } }
        }
        g.unclip();
        if full > a.h && self.mouse.0 >= 0.0 && self.mouse.0 < self.tw { let h = (a.h * a.h / full).max(24.0); g.round(r(a.right() - 4.0, a.y + (a.h - h) * self.tsy / (full - a.h), 2.0, h), 1.0, 0xFF9A9A9A); }
        self.zones.push((r(self.tw - 4.8, 136.0, 6.0, a.h), Z::Split));
    }
    fn head(&mut self, g: &mut Gfx, p: &Pal) {
        let a = self.area();
        if self.note_h() > 0.0 { if let Some(s) = self.note() { let y = a.y - self.note_h(); g.fill(r(a.x, y, a.w, 32.0), p.body); g.glyph(0xE946, r(a.x + 14.4, y + 8.0, 16.0, 16.0), 14.0, self.t.accent); g.text(&s, r(a.x + 38.4, y, a.w - 48.0, 32.0), ui(12.0), Al::L, p.t2); } }
        if self.tab().head() == 0.0 { return; }
        let h = r(a.x, 136.0, a.w, 25.6);
        g.fill(h, p.body);
        g.clip(h);
        let (cols, sx, s) = (self.tab().cols.clone(), self.tab().sx, self.tab().sort);
        let rel = self.tab().find.as_ref().is_some_and(|f| f.rel);
        let mut x = a.x - sx;
        for (i, (by, w)) in cols.iter().enumerate() {
            let q = r(x, 136.0, *w, 25.6);
            let hz = Z::Head(i);
            if self.hov(hz) { g.fill(q, if self.down == Some(hz) { 0xFF838383 } else if self.t.dark { 0xFF434343 } else { 0xFFD9EBF9 }); }
            self.zones.push((q.intersect(&h), hz));
            let tx = if i == 0 { 16.8 } else { 5.6 };
            let c = if self.t.dark { 0xFFDEDEDE } else { 0xFF4C607A };
            g.text(by.title(), r(x + tx, 136.8, (*w - tx - 4.0).max(0.0), 24.0), ui(12.0), Al::L, c);
            if s.by == *by && !rel { let m = r(x + w / 2.0, 136.0, 10.0, 5.0); g.glyph(if s.desc { 0xE70D } else { 0xE70E }, m, 7.0, c); }
            x += w;
            g.vline(x - 0.8, 136.0, 25.6, p.rule);
        }
        x = a.x - sx;
        for (i, c) in cols.iter().enumerate() { x += c.1; let q = r(x - 4.8, 136.0, 8.8, 25.6).intersect(&h); if q.w > 0.0 { self.zones.push((q, Z::HeadX(i))); } }
        g.unclip();
    }
    fn list(&mut self, g: &mut Gfx, p: &Pal) {
        let a = self.area();
        if let Loc::Dir(d) = &self.tab().loc { if self.tab().find.is_none() { self.drops.borrow_mut().at.push((a, d.clone(), true)); } }
        g.clip(a);
        let home = self.tab().is_home();
        if home { self.home(g, a, p); }
        let (sx, sy) = (self.tab().sx, self.tab().sy);
        let hot_g = self.hot;
        if !home {
            let hs: Vec<(f32, String, usize, bool)> = self.tab().grid.heads.iter().map(|h| ((h.y - sy) as f32 + a.y, h.title.clone(), h.n, h.fold)).collect();
            for (i, (y, t, n, fold)) in hs.into_iter().enumerate() {
                if y + HEAD < a.y || y > a.bottom() { continue; }
                let q = r(a.x + 4.0, y, a.w - 16.0, HEAD);
                if hot_g == Some(Z::Group(i)) { g.fill(q, if self.t.dark { 0xFF2D2D2D } else { p.hover }); }
                self.zones.push((q.intersect(&a), Z::Group(i)));
                g.glyph(if fold { 0xE76C } else { 0xE70D }, r(a.x + 4.0, y, 16.0, HEAD), 8.0, p.text);
                g.text(&if self.tab().loc == Loc::Pc { t } else { format!("{t} ({n})") }, r(a.x + 20.8, y, q.w - 20.0, HEAD), ui(12.0), Al::L, if self.t.dark { p.text } else { 0xFF003399 });
            }
        }
        let mut vis = vec![];
        if home { vis = (0..self.tab().v.len()).collect(); } else { self.tab().grid.within(sx, sy, sx + a.w, sy + a.h as f64, |i| vis.push(i)); }
        for i in vis { if let Some(q) = self.rect(i) { self.item(g, i, q, p, home); } }
        let t = self.tab();
        if !home && t.v.is_empty() && (t.ready || t.find.is_some()) {
            let s = match (t.err, &t.find) {
                (Some(5), _) => "Нет прав на просмотр этой папки.".to_string(), (Some(2 | 3), _) => "Папка не найдена. Возможно, её удалили или переместили.".into(), (Some(21), _) => "Устройство не готово.".into(),
                (Some(e), _) => windows::core::Error::from_hresult(windows::Win32::Foundation::WIN32_ERROR(e).to_hresult()).message(),
                (None, Some(f)) if f.last => "Нет файлов и папок с таким именем.".into(), (None, Some(_)) => "Поиск…".into(), _ => "Эта папка пуста.".into() };
            g.text(&s, r(a.x, a.y + 16.0, a.w, 20.0), ui(12.0), Al::C, p.t2);
        }
        if let Some((x0, y0, x1, y1)) = self.frame() { if x1 - x0 > 2.0 || y1 - y0 > 2.0 { let q = r(a.x + x0 - sx, a.y + (y0 - sy) as f32, x1 - x0, (y1 - y0) as f32); g.fill(q, alpha(self.t.accent_base, 0.35)); g.stroke(q, 0.0, self.t.accent_base, 1.0); } }
        g.unclip();
        // Полосы прокрутки: тонкие, под указателем шире.
        let full = self.tab().content();
        if full > a.h as f64 + 0.5 {
            let z = r(a.right() - 12.0, a.y, 12.0, a.h);
            let h = (a.h as f64 * a.h as f64 / full).max(24.0) as f32;
            let y = ((a.h - h) as f64 * sy / (full - a.h as f64)) as f32;
            (self.grip, self.grip2) = (y, h);
            let wide = self.hot == Some(Z::VBar) || matches!(self.drag, Drag::VBar(_));
            if wide { g.fill(z, p.stat); }
            let w = if wide { 6.0 } else { 2.0 };
            g.round(r(z.right() - 3.0 - w, a.y + y + 1.0, w, h - 2.0), w / 2.0, 0xFF9A9A9A);
            self.zones.push((z, Z::VBar));
        }
        let gw = self.tab().grid.w;
        if gw > a.w + 0.5 && !home {
            let z = r(a.x, a.bottom() - 12.0, a.w - 12.0, 12.0);
            let w = (z.w * a.w / gw).max(24.0);
            let wide = self.hot == Some(Z::HBar) || matches!(self.drag, Drag::HBar(_));
            let h = if wide { 6.0 } else { 2.0 };
            g.round(r(z.x + (z.w - w) * sx / (gw - a.w), z.bottom() - 3.0 - h, w, h), h / 2.0, 0xFF9A9A9A);
            self.zones.push((z, Z::HBar));
        }
    }
    fn item(&mut self, g: &mut Gfx, i: usize, q: R, p: &Pal, home: bool) {
        let a = self.area();
        let (active, over, dark) = (self.active || self.menu.is_some(), self.over == Some(i) && !matches!(self.drag, Drag::Marq { .. }), self.t.dark);
        let hotd = self.drops.borrow().hot.clone();
        let Ui { tabs, at, icons, cut, name, opt, .. } = self;
        let t = &tabs[*at];
        let e = &t.v[i];
        let full = t.full(i);
        let drop = hotd.as_deref() == Some(&*full);
        if e.dir() || e.free.is_some() { self.drops.borrow_mut().at.push((q.intersect(&a), full.clone(), true)); }
        let sel = t.sel[i];
        let (bg, bd) = if drop { (Some(p.sel), Some(p.selb)) } else if sel && over { (Some(p.hs), Some(p.hsb)) } else if sel && active { (Some(p.sel), Some(p.selb)) } else if sel { (Some(p.off), None) } else if over { (Some(p.hover), None) } else { (None, None) };
        if let Some(c) = bg { g.round(q, 1.6, c); }
        if let Some(c) = bd { g.stroke(q, 1.6, c, 1.0); } else if !sel && active && t.cur == Some(i) && t.npicked() > 0 { g.stroke(q, 1.6, p.text, 1.0); }
        let view = if home { View::Tiles } else { t.view };
        let (mut ic, mut tx) = parts(view, q.w, q.h);
        if home { ic = r(6.4, 7.2, 48.0, 48.0); tx = r(67.2, 7.0, q.w - 70.0, 17.6); }
        let op = if e.dim() || cut.0.contains(&full.to_lowercase()) { 0.5 } else { 1.0 };
        let c1 = if op < 1.0 { alpha(p.text, 0.6) } else { p.text };
        let small = !view.thumbs();
        let icr = r(q.x + ic.x, q.y + ic.y, ic.w, ic.h);
        let k = if home { Ic::Path(full.as_str().into()) } else { icons::of(e, &full, view.thumbs()) };
        if !icons.draw(g, &k, &full, icr, view.big(), op) { let k = icons::plain(e, &full); icons.draw(g, &k, &full, icr, view.big(), op); }
        if e.name.to_ascii_lowercase().ends_with(".lnk") { let s = if small { 8.0 } else { (ic.w * 0.33).min(32.0).max(12.0) }; icons.draw(g, &Ic::Arrow, "", r(icr.x, icr.bottom() - s, s, s), true, op); }
        let edit = name.as_ref().is_some_and(|n| n.0 == i);
        let label = e.label().to_string();
        let tr = r(q.x + tx.x, q.y + tx.y, tx.w, tx.h);
        let mut er = tr;
        match view {
            View::Huge | View::Large | View::Medium => { er = r(tr.x, tr.y, tr.w, 20.0); if !edit { g.label(&label, tr, ui(12.0), 2, c1); } }
            View::Small | View::List => { er.h = q.h; if !edit { g.text(&label, tr, ui(12.0), Al::L, c1); } }
            View::Details => {
                let mut x = a.x - t.sx;
                for (j, (by, w)) in t.cols.iter().enumerate() {
                    if j == 0 { er = r(tr.x, q.y, (x + w - tr.x - 4.0).max(10.0), q.h); if !edit { g.text(&label, er, ui(12.0), Al::L, c1); } }
                    else if x < a.right() && x + w > a.x {
                        let s = cell(e, *by);
                        let c = if op < 1.0 { alpha(p.t2, 0.6) } else if *by == By::Size && e.dir() && e.known == Known::Part { p.dis } else { p.t2 };
                        if *by == By::Size { g.text(&s, r(x + 2.0, q.y, w - 10.0, q.h), ui(12.0), Al::R, c); } else { g.text(&s, r(x + 5.6, q.y, w - 10.0, q.h), ui(12.0), Al::L, c); }
                    }
                    x += w;
                }
            }
            View::Tiles if home => {
                g.text(&label, tr, ui(12.0), Al::L, c1);
                g.text(if full.starts_with(r"\\") { "Хранится в сети" } else { "Хранится локально" }, r(tr.x, tr.y + 16.0, tr.w, 17.6), ui(12.0), Al::L, if dark { 0xFFB0B0B0 } else { p.t2 });
                g.glyph(0xE840, r(tr.x + 3.0, tr.y + 34.4, 12.0, 12.0), 11.0, 0xFFA0A0A0);
            }
            View::Tiles => {
                if let Some(free) = e.free {
                    g.text(&label, r(tr.x - 1.6, q.y + 2.4, tr.w, 17.6), ui(12.0), Al::L, c1);
                    if e.size > 0 {
                        let b = r(tr.x - 0.8, q.y + 20.0, 189.6, 14.4);
                        g.fill(b, 0xFFE6E6E6);
                        let u = 1.0 - free as f32 / e.size as f32;
                        g.fill(r(b.x, b.y, b.w * u, b.h), if u > 0.9 { 0xFFC42B1C } else { 0xFF26A0DA });
                        g.stroke(b, 0.0, 0xFFBCBCBC, 1.0);
                        g.text(&format!("{} свободно из {}", fsize(free), fsize(e.size)), r(tr.x - 1.6, q.y + 35.2, tr.w + 2.0, 17.6), ui(12.0), Al::L, p.t2);
                    }
                } else {
                    // Вес папки занимает вторую строку плитки.
                    let two = !e.dir() && !e.name.to_lowercase().ends_with(".zip");
                    let w = if e.dir() { weight(e) } else { String::new() };
                    let y = if two { 0.0 } else if w.is_empty() { 8.8 } else { 6.0 };
                    er = r(tr.x, tr.y + y, tr.w, 17.6);
                    if !edit { g.text(&label, er, ui(12.0), Al::L, c1); }
                    let c = if dark { 0xFFB0B0B0 } else { p.t2 };
                    if two { g.text(&e.ty, r(tr.x, tr.y + 16.8, tr.w, 17.6), ui(12.0), Al::L, c); g.text(&fsize(e.size), r(tr.x, tr.y + 33.6, tr.w, 17.6), ui(12.0), Al::L, c); }
                    else if !w.is_empty() { g.text(&w, r(tr.x, tr.y + 22.8, tr.w, 17.6), ui(12.0), Al::L, c); }
                }
            }
            View::Content => {
                g.hline(q.x, q.bottom() - 0.8, q.w, p.line);
                er = r(tr.x, tr.y, tr.w * 0.6, 21.6);
                if !edit { g.text(&label, er, ui(14.0), Al::L, c1); }
                let c = if dark { 0xFFB0B0B0 } else { p.t2 };
                let pair = |g: &mut Gfx, x: f32, y: f32, k: &str, v: &str| { if v.is_empty() { return; } let w = g.tw(k, ui(12.0)) + 4.0; g.text(k, r(x, y, w + 4.0, 17.6), ui(12.0), Al::L, c); g.text(v, r(x + w, y, (q.right() - x - w - 4.0).max(0.0), 17.6), ui(12.0), Al::L, c1); };
                let rx = q.right() - 326.4;
                if !e.dir() && q.w > 500.0 { pair(g, tr.x, q.y + 26.4, "Тип:", &e.ty); }
                if q.w > 420.0 {
                    pair(g, rx, q.y + 8.8, "Дата изменения:", &fdate(e.mtime));
                    pair(g, rx, q.y + 26.4, if e.dir() { "Вес:" } else { "Размер:" }, &weight(e));
                }
            }
        }
        if let (true, Some((_, ed, zr))) = (edit, name) {
            let w = if view.big() { er.w } else { (g.tw(&ed.text(), ui(12.0)) + 14.0).clamp(40.0, er.w.max(40.0)) };
            let b = r(er.x - if view.big() { 0.0 } else { 2.4 }, er.y + (er.h - 20.0) / 2.0, w, 20.0);
            *zr = b;
            g.fill(b, if dark { 0xFF2D2D2D } else { MARK });
            g.stroke(b, 0.0, p.t2, 1.0);
            ed.paint(g, r(b.x + 2.4, b.y, b.w - 4.0, b.h), ui(12.0), p.text, "", p.dis, 0xFF0078D4);
        }
        let _ = opt;
    }
    fn home(&mut self, g: &mut Gfx, a: R, p: &Pal) {
        let y0 = a.y - self.tab().sy as f32;
        let (y2, open) = (y0 + self.tab().home2(a.w), !self.tab().folded.contains("home0"));
        let c = r(a.x + 20.0, y0 + 14.4, 20.0, 20.8);
        self.btn(g, c, Z::Group(0), true);
        g.glyph(if open { 0xE70D } else { 0xE76C }, c, 12.0, p.text);
        g.text("Быстрый доступ", r(a.x + 58.4, y0 + 13.6, 300.0, 22.0), var(14.0).w(600), Al::L, p.text);
        let open2 = !self.tab().folded.contains("home1");
        let c = r(a.x + 20.0, y2 + 24.8, 20.0, 20.8);
        self.btn(g, c, Z::Group(1), true);
        g.glyph(if open2 { 0xE70D } else { 0xE76C }, c, 12.0, p.text);
        for (i, (x, w, gl, s)) in [(54.4, 120.0, 0xE734, "Избранное"), (182.4, 141.6, 0xE716, "Общий доступ")].into_iter().enumerate() {
            let q = r(a.x + x, y2 + 19.2, w, 31.2);
            let on = self.shared == (i == 1);
            let z = Z::Pill(i == 1);
            g.round(q, 15.6, if on { self.t.accent } else if self.hov(z) { p.line } else { p.nav });
            let c = if on { self.t.on_accent } else { p.text };
            g.glyph(gl, r(q.x + 12.0, q.y + 7.6, 16.0, 16.0), 16.0, c);
            g.text(s, r(q.x + 36.0, q.y, w - 38.0, 30.4), var(14.0), Al::L, c);
            self.zones.push((q, z));
        }
        if !open2 || !self.shared && self.tab().v.len() > self.tab().np { return; }
        let (cx, y) = (a.x + a.w / 2.0 - 8.0 + 24.0 - 8.4, y2 + 124.8);
        g.round(r(cx - 58.4, y + 6.4, 116.8, 52.0), 3.0, 0xFFE8E8E8);
        g.round(r(cx - 36.0, y, 72.0, 72.0), 3.0, 0xFFF3F3F3);
        let b = 0xFF69CDFB;
        g.round(r(cx - 17.0, y + 19.0, 34.0, 34.0), 2.0, b);
        g.glyph(if self.shared { 0xE716 } else { 0xE735 }, r(cx - 12.0, y + 24.0, 24.0, 24.0), 20.0, 0xFFFFFFFF);
        for s in [-1.0f32, 1.0] {
            g.arc(cx + s * 26.0, y + 36.0, 14.0, if s < 0.0 { 190.0 } else { 10.0 }, if s < 0.0 { 290.0 } else { 110.0 }, b, 6.0);
        }
        let (h, l1, l2) = if self.shared { ("Общие файлы здесь не показываются", "Список файлов, которыми с вами поделились,", "выдаёт только проводник Windows.") } else { ("Здесь будет находиться избранное", "Выберите файл, а затем нажмите кнопку \"Добавить в избранное\",", "чтобы получить к нему доступ.") };
        g.text(h, r(a.x + 16.0, y + 109.0, a.w - 16.0, 19.2), var(12.0).w(600), Al::C, p.text);
        g.text(l1, r(a.x + 16.0, y + 129.0, a.w - 16.0, 19.2), var(12.0), Al::C, p.text);
        g.text(l2, r(a.x + 16.0, y + 149.0, a.w - 16.0, 19.2), var(12.0), Al::C, p.text);
    }
    fn status(&mut self, g: &mut Gfx, p: &Pal) {
        let y = g.h - 24.8;
        g.fill(r(0.0, y, g.w, 24.8), p.stat);
        let t = self.tab();
        let f = ui(12.0);
        let mut x = 13.6;
        let mut put = |g: &mut Gfx, s: &str| { if s.is_empty() || x > g.w - 120.0 { return; } let w = g.tw(s, f); g.text(s, r(x, y + 1.6, w + 2.0, 20.0), f, Al::L, p.t2); g.vline(x + w + 9.0, y + 5.6, 12.8, p.t2); x += w + 20.0; };
        let sum = |v: &mut dyn Iterator<Item = &Entry>| { let (mut n, mut part, mut any) = (0u64, false, false); for e in v { if e.free.is_some() { return String::new(); } if e.dir() { match e.known { Known::No => {} Known::Part => { part = true; n += e.size; any = true; } _ => { n += e.size; any = true; } } } else { n += e.size; any = true; } } if !any { String::new() } else if part { format!("{}+", fsize(n)) } else { fsize(n) } };
        put(g, &count(t.v.len()));
        let n = t.npicked();
        if n > 0 { let s = sum(&mut t.v.iter().zip(&t.sel).filter(|x| *x.1).map(|x| x.0)); put(g, &format!("Выбран{} {n} элем.{}", if n == 1 { "" } else { "о" }, if s.is_empty() { String::new() } else { format!(": {s}") })); }
        else if !t.is_home() && t.loc != Loc::Pc && t.find.is_none() { let s = sum(&mut t.v.iter()); if !s.is_empty() { put(g, &format!("Всего: {s}")); } }
        let run = glob(|g| g.index.vols.iter().filter_map(|v| v.files()).filter(|x| !x.1).map(|x| x.0).sum::<u64>());
        if run > 0 { put(g, &format!("Считаю вес папок: просмотрено {run}")); }
        let v = t.view;
        for (i, (x, gl, on)) in [(g.w - 53.6, View::Details, v == View::Details), (g.w - 28.8, View::Large, v == View::Large)].into_iter().enumerate() {
            let q = r(x, y, 24.8, 24.8);
            let z = Z::Mode(i as u8);
            if on { g.fill(q, if self.t.dark { 0xFF4D4D4D } else { 0xFFCCE8FF }); } else if self.hot == Some(z) { g.fill(q, if self.t.dark { 0xFF333333 } else { 0xFFE5F3FF }); }
            self.zones.push((q, z));
            // Значки оригинала — картинка 16×16 на светлой плашке; у нажатой кнопки она сдвинута на пиксель.
            let d = if on { 0.8 } else { 0.0 };
            if on { g.stroke(r(q.x + 0.4, q.y + 0.4, 24.0, 24.0), 0.0, if self.t.dark { 0xFF737373 } else { 0xFF99D1FF }, 0.8); }
            let (px, py) = (q.x + 4.0 + d, q.y + 4.0 + d);
            g.round(r(px, py, 16.0, 16.0), 1.6, 0xFFC4C2C3);
            let ln = |g: &mut Gfx, n: f32| g.fill(r(px + 2.4, py + n * 0.8, 11.2, 0.8), 0xFF000000);
            if gl == View::Details { for k in 1..5 { ln(g, k as f32 * 4.0); } }
            else { g.fill(r(px + 2.4, py + 2.4, 11.2, 9.6), 0xFF000000); g.fill(r(px + 3.2, py + 3.2, 9.6, 8.0), 0xFFFFFFFF); ln(g, 16.0); }
        }
    }
    fn side_info(&mut self, g: &mut Gfx, p: &Pal) {
        let a = r(g.w - self.iw, 136.0, self.iw, g.h - 24.8 - 136.0);
        g.fill(a, p.body);
        g.vline(a.x, a.y, a.h, p.line);
        self.zones.push((a, Z::Pane));
        self.zones.push((r(a.x - 3.0, a.y, 6.0, a.h), Z::InfoSplit));
        g.clip(a);
        let v = self.tab().picked();
        let (x, w) = (a.x + 16.0, a.w - 32.0);
        let mut y = a.y + 20.0;
        if v.len() == 1 {
            let e = self.tab().v[v[0]].clone();
            let full = self.tab().full(v[0]);
            let s = (w - 40.0).clamp(48.0, 204.8);
            let q = r(a.x + (a.w - s) / 2.0, y, s, s);
            let k = icons::of(&e, &full, true);
            if !self.icons.draw(g, &k, &full, q, false, 1.0) { let k = icons::plain(&e, &full); self.icons.draw(g, &k, &full, q, false, 1.0); }
            y += s + 16.0;
            y += g.para(e.label(), x, y, w, var(14.0).w(600), p.text) + 12.0;
            g.hline(x, y, w, p.line);
            y += 12.0;
            g.text("Сведения", r(x, y, w, 20.0), var(14.0).w(600), Al::L, p.text);
            y += 28.0;
            let rows = [("Тип", e.ty.to_string()), (if e.dir() { "Вес" } else { "Размер" }, if e.free.is_some() { fsize(e.size) } else { match e.known { Known::Part => format!("{} (ещё считается)", weight(&e)), Known::Deny if e.size > 0 => format!("{} (часть папок закрыта)", weight(&e)), _ => weight(&e) } }), ("Свободно", e.free.map(fsize).unwrap_or_default()), ("Расположение", parent(&full).unwrap_or_default()), ("Дата изменения", fdate(e.mtime)), ("Дата создания", fdate(e.ctime))];
            for (k, s) in rows { if s.is_empty() || full.len() <= 3 && k.starts_with("Дата") { continue; } g.text(k, r(x, y, 104.0, 18.0), var(12.0), Al::L, p.t2); y += g.para(&s, x + 108.0, y + 1.0, (w - 108.0).max(40.0), var(12.0), p.text).max(16.0) + 7.0; }
        } else {
            let t = self.tab();
            let s = if v.is_empty() { t.title.clone() } else { format!("Выбрано элементов: {}", v.len()) };
            let it: Vec<&Entry> = if v.is_empty() { t.v.iter().collect() } else { v.iter().map(|i| &t.v[*i]).collect() };
            let n: u64 = if t.loc == Loc::Pc || t.is_home() { 0 } else { it.iter().map(|e| e.size).sum() };
            let d = it.iter().filter(|e| e.dir()).count();
            let c = format!("Папок: {d}, файлов: {}", it.len() - d);
            let pc = t.loc == Loc::Pc;
            y += g.para(&s, x, y, w, var(14.0).w(600), p.text) + 8.0;
            if !pc { y += g.para(&c, x, y, w, var(12.0), p.t2) + 4.0; }
            if n > 0 { y += g.para(&format!("Вес: {}", fsize(n)), x, y, w, var(12.0), p.t2) + 4.0; }
            if v.is_empty() { g.para("Выделите файл или папку, чтобы увидеть подробности.", x, y + 8.0, w, var(12.0), p.t2); }
        }
        g.unclip();
    }
    pub fn make_tip(&mut self) {
        if self.menu.is_some() || !matches!(self.drag, Drag::No) || self.name.is_some() { return; }
        let (x, y) = self.mouse;
        let s = match (self.hot, self.over) {
            (Some(Z::Nav(i)), _) => ["Назад (Alt + стрелка влево)", "Вперёд (Alt + стрелка вправо)", "Вверх (Alt + стрелка вверх)", "Обновить (F5)"][i as usize].into(),
            (Some(Z::NewTab), _) => "Новая вкладка (Ctrl+T)".into(), (Some(Z::TabX(_)), _) => "Закрыть вкладку (Ctrl+W)".into(),
            (Some(Z::Tab(i)), _) => match &self.tabs[i].loc { Loc::Dir(d) => d.clone(), _ => return },
            (Some(Z::Cmd(c)), _) => match c { CUT => "Вырезать (Ctrl+X)", COPY => "Копировать (Ctrl+C)", PASTE => "Вставить (Ctrl+V)", RENAME => "Переименовать (F2)", SHARE => "Поделиться", DEL => "Удалить (Delete)", MORE => "Подробнее", INFO => "Область сведений (Alt+Shift+P)", NEW => "Создать", SORT => "Параметры сортировки и группировки", VIEW => "Параметры вида", _ => return }.into(),
            (Some(Z::Mode(0)), _) => "Таблица с подробностями о каждом элементе".into(), (Some(Z::Mode(_)), _) => "Крупные значки".into(),
            (Some(Z::Tree(i)), _) => match &self.rows[i].loc { Loc::Dir(d) => d.clone(), _ => return },
            (None, Some(i)) => {
                let lw = { let n = self.tab().v[i].label().to_string(); self.cw.w(&n, 12.0) };
                let t = self.tab();
                let e = &t.v[i];
                if e.free.is_some() || t.is_home() { t.full(i) } else {
                    let mut s = if t.find.is_some() { format!("{}\n", t.full(i)) } else if lw > t.cols[0].1 - 46.0 || t.view != View::Details { format!("{}\n", e.label()) } else { String::new() };
                    if !e.dir() { s += &format!("Тип: {}\n", e.ty); }
                    if e.dir() { match e.known { Known::Done => s += &format!("Вес: {}\n", weight(e)), Known::Part => s += &format!("Вес: {} (ещё считается)\n", weight(e)), Known::Deny => s += &format!("Вес: {}, часть содержимого закрыта для вас\n", fsize(e.size)), Known::No => {} } } else { s += &format!("Размер: {}\n", fsize(e.size)); }
                    s + &format!("Дата изменения: {}", fdate(e.mtime))
                }
            }
            _ => return,
        };
        if s.is_empty() { return; }
        self.tip = Some((x, y, s));
        self.redraw();
    }
}
/// Значок папки: у обычной — общий жёлтый, у особых — свой.
pub fn folder_ic(d: &str) -> Ic {
    use windows::Win32::Storage::FileSystem::GetFileAttributesW;
    if d.len() == 3 { return Ic::Path(d.into()); }
    let a = unsafe { GetFileAttributesW(windows::core::PCWSTR(w(&long(d)).as_ptr())) };
    if a != u32::MAX && a & 5 != 0 { Ic::Path(d.into()) } else { Ic::Folder }
}
