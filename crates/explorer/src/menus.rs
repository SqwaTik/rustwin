//! Меню и команды.
use crate::{art::Art, fly::{self, *}, grid::*, icons::Ic, load, model::*, ops, ui::*};
use std::rc::Rc;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use wingfx::win::*;

pub const NEW: u32 = 1; pub const CUT: u32 = 2; pub const COPY: u32 = 3; pub const PASTE: u32 = 4; pub const RENAME: u32 = 5; pub const SHARE: u32 = 6; pub const DEL: u32 = 7;
pub const SORT: u32 = 8; pub const VIEW: u32 = 9; pub const FILTER: u32 = 10; pub const MORE: u32 = 11; pub const INFO: u32 = 12; pub const PROPS: u32 = 13; pub const NEWDIR: u32 = 14; pub const PATHS: u32 = 15;
const OPEN: u32 = 16; const OPENTAB: u32 = 17; const OPENWIN: u32 = 18; const ZIP: u32 = 19; const FULL: u32 = 20; const TERM: u32 = 21; const UNDO: u32 = 22; const REFRESH: u32 = 23; const ALL: u32 = 24; const NONE: u32 = 25; const INVERT: u32 = 26; const PIN: u32 = 27; const FAV: u32 = 28; const WHERE: u32 = 29; const NEWLINK: u32 = 30; const HID: u32 = 31; const EXTS: u32 = 32; const WINEXP: u32 = 33; const OPENADMIN: u32 = 34;
const ACT: u32 = 1000;
pub type Act = Rc<dyn Fn(&mut Ui)>;
pub struct Open { pub from: Option<Z>, x: i32, y: i32, w: i32, sub: Option<usize>, deep: bool }

impl Ui {
    fn act(&mut self, f: impl Fn(&mut Ui) + 'static) -> u32 { self.acts.push(Rc::new(f)); ACT + self.acts.len() as u32 - 1 }
    /// Открывает меню; `x`, `y` — точка окна в DIP, `up` — насколько поднять, если внизу нет места.
    fn popup(&mut self, top: Vec<It>, items: Vec<It>, x: f32, y: f32, up: f32, from: Option<Z>) {
        self.tip = None;
        let b = Body::new(top, items);
        let (w, h) = b.size(&mut self.cw);
        let s = scale(self.h);
        let (cw, ch) = ((w * s) as i32, (h * s) as i32);
        let (px, py) = self.client_px(x, y);
        let a = work(px, py);
        let x = px.min(a.right - cw).max(a.left);
        let y = if py + ch > a.bottom { let v = py - ch - (up * s) as i32; if v >= a.top { v } else { (a.bottom - ch).max(a.top) } } else { py };
        *self.fly[0].1.borrow_mut() = fly::Shared { body: b, hot: None };
        popup_hide(self.fly[1].0);
        popup_show(self.fly[0].0, x, y, cw, ch, 0, None);
        self.menu = Some(Open { from, x, y, w: cw, sub: None, deep: false });
        self.redraw();
    }
    pub fn close_menu(&mut self) { if self.menu.take().is_some() { self.timer(6, 0); popup_hide(self.fly[1].0); popup_hide(self.fly[0].0); self.redraw(); } }
    fn hot_set(&self, l: usize, v: Option<usize>) { self.fly[l].1.borrow_mut().hot = v; unsafe { let _ = InvalidateRect(Some(self.fly[l].0), None, false); } }
    fn open_sub(&mut self, i: usize, first: bool) {
        let sub = { let mut s = self.fly[0].1.borrow_mut(); let n = s.body.top.len(); let y = s.body.y(i.saturating_sub(n)); let Some(it) = i.checked_sub(n).and_then(|k| s.body.items.get_mut(k)) else { return }; if it.sub.is_empty() || !it.on { return; } (y, it.sub.iter().map(copy).collect::<Vec<_>>()) };
        let Some(m) = &mut self.menu else { return };
        m.deep = first;
        if m.sub == Some(i) { if first { let h = self.fly[1].1.borrow().body.next(None, 1); self.hot_set(1, h); } return; }
        m.sub = Some(i);
        let b = Body::new(vec![], sub.1);
        let (w, h) = b.size(&mut self.cw);
        let s = scale(self.h);
        let (cw, ch) = ((w * s) as i32, (h * s) as i32);
        let a = work(m.x, m.y);
        let x = if m.x + m.w + cw - 4 > a.right { m.x - cw + 4 } else { m.x + m.w - 4 };
        let y = (m.y + (sub.0 * s) as i32 - 4).min(a.bottom - ch).max(a.top);
        let hot = if first { b.next(None, 1) } else { None };
        *self.fly[1].1.borrow_mut() = fly::Shared { body: b, hot };
        popup_show(self.fly[1].0, x, y, cw, ch, 0, None);
        self.hot_set(0, Some(i));
    }
    fn close_sub(&mut self) { if let Some(m) = &mut self.menu { m.sub = None; m.deep = false; } popup_hide(self.fly[1].0); }
    pub fn menu_hot(&mut self, l: usize, i: isize) {
        let Some(m) = &mut self.menu else { return };
        if l == 1 { m.deep = i >= 0; if i >= 0 { self.timer(6, 0); let s = self.menu.as_ref().unwrap().sub; self.hot_set(0, s); } return; }
        if i < 0 { let s = m.sub; if s.is_some() { self.hot_set(0, s); } return; }
        if m.sub != Some(i as usize) { self.timer(6, 220); }
    }
    pub fn menu_open_sub(&mut self) {
        let Some(m) = &self.menu else { return };
        let hot = self.fly[0].1.borrow().hot;
        let Some(i) = hot else { return };
        if m.sub == Some(i) { return; }
        self.close_sub();
        self.open_sub(i, false);
    }
    pub fn menu_pick(&mut self, l: usize, i: isize) {
        if self.menu.is_none() || i < 0 { return; }
        let i = i as usize;
        let id = { let s = self.fly[l].1.borrow(); let Some(it) = s.body.get(i) else { return }; if !it.on || it.is_sep() && it.id == 0 { return; } if it.sub.is_empty() { Some(it.id) } else { None } };
        match id { None => self.open_sub(i, false), Some(id) => { self.close_menu(); self.command(id); } }
    }
    pub fn menu_key(&mut self, k: u32) {
        let Some(m) = &self.menu else { return };
        let l = m.deep as usize;
        let (hot, sub) = (self.fly[l].1.borrow().hot, m.sub.is_some());
        let mv = |s: &Ui, d| { let n = s.fly[l].1.borrow().body.next(hot, d); s.hot_set(l, n); };
        match VIRTUAL_KEY(k as u16) {
            VK_DOWN => mv(self, 1), VK_UP => mv(self, -1),
            VK_RIGHT => if l == 0 { if let Some(i) = hot { let top = self.fly[0].1.borrow().body.top.len(); if i < top { mv(self, 1) } else { self.open_sub(i, true) } } },
            VK_LEFT => if l == 1 { self.close_sub(); } else if hot.is_some_and(|i| i < self.fly[0].1.borrow().body.top.len()) { mv(self, -1) },
            VK_RETURN | VK_SPACE => if let Some(i) = hot { let has = self.fly[l].1.borrow().body.get(i).is_some_and(|x| !x.sub.is_empty()); if has { self.open_sub(i, true) } else { self.menu_pick(l, i as isize) } },
            VK_ESCAPE => if sub { self.close_sub() } else { self.close_menu() },
            VK_MENU | VK_F10 | VK_APPS => self.close_menu(),
            _ => {}
        }
    }
    /// Открытое меню кнопок переезжает на соседнюю кнопку вслед за указателем.
    // ---------- Команды ----------
    pub fn command(&mut self, id: u32) {
        if id >= ACT { if let Some(f) = self.acts.get((id - ACT) as usize).cloned() { f(self); } self.redraw(); return; }
        let v = self.files();
        let dir = self.tab().dir().map(str::to_string);
        let plain = self.tab().find.is_none();
        let real = !self.tab().is_home() && (self.tab().loc != Loc::Pc || !plain);
        match id {
            NEW | SORT | VIEW | MORE => self.button_menu(id),
            CUT | COPY if !v.is_empty() && (id == COPY || real) => { if ops::clip_put(self.h, &v, id == CUT) { if id == CUT { self.mark_cut(v); } else { self.cut = Default::default(); } } }
            PASTE => if let (Some(d), true) = (dir, plain) { ops::paste(self.h, &d); },
            RENAME if real => self.rename(),
            SHARE if !v.is_empty() => ops::invoke(self.h, v, "Windows.ModernShare"),
            DEL => self.delete(false),
            INFO => { self.info = !self.info; self.tm().dirty = true; self.save_u32("Info", self.info as u32); }
            PROPS => { let v = if v.is_empty() { match &self.tab().loc { Loc::Dir(d) => vec![d.clone()], Loc::Pc => { ops::exec(self.h, "ms-settings:about", None, None, None); return; } Loc::Home => return } } else { v }; ops::props(self.h, v); }
            NEWDIR => if let (Some(d), true) = (dir, plain) { ops::new_folder(self.h, &d); },
            NEWLINK => if let Some(d) = dir { ops::new_link(self.h, &d); },
            PATHS => { let v = if v.is_empty() { dir.into_iter().collect() } else { v }; wingfx::edit::clip_set(&v.iter().map(|p| format!("\"{p}\"")).collect::<Vec<_>>().join("\r\n")); }
            OPEN => self.activate(),
            OPENTAB => for p in v { self.new_tab(Loc::Dir(p), false); },
            OPENWIN => for p in v { crate::window(Some(Loc::Dir(p)), vec![]); },
            OPENADMIN => for p in v { ops::exec(self.h, &p, Some("runas"), None, parent(&p)); },
            ZIP => ops::zip(v),
            PIN => ops::invoke(self.h, v, "pintohome"), FAV => ops::invoke(self.h, v, "pintohomefile"),
            WHERE => if let Some(p) = v.first() { if let Some(d) = parent(p) { self.go(Loc::Dir(d)); self.reveal(vec![p.clone()], false); } },
            FULL => { let (x, y) = self.menu_point(); self.full(x, y, true); }
            TERM => { let d = v.into_iter().next().filter(|p| std::path::Path::new(p).is_dir()).or(dir); if let Some(d) = d { let q = if d.ends_with('\\') { format!("{d}.") } else { d.clone() }; ops::exec(self.h, "wt.exe", None, Some(&format!("-d \"{q}\"")), Some(d)); } }
            UNDO => ops::undo(self.h), REFRESH => self.refresh(),
            ALL => self.tm().sel.fill(true), NONE => self.tm().sel.fill(false), INVERT => for s in self.tm().sel.iter_mut() { *s = !*s; },
            HID | EXTS => { if id == HID { self.opt.hidden = !self.opt.hidden; } else { self.opt.exts = !self.opt.exts; } self.opt.save(); let l = self.tab().loc.clone(); if plain && matches!(l, Loc::Dir(_)) { self.go(l); } }
            WINEXP => { let a = dir.map(|d| format!("\"{}\"", if d.len() == 3 { format!("{d}.") } else { d })).unwrap_or_else(|| "shell:MyComputerFolder".into()); ops::exec(self.h, &win_explorer(), None, Some(&a), None); }
            _ => {}
        }
        self.redraw();
    }
    fn menu_point(&self) -> (f32, f32) { let t = self.tab(); match t.cur.filter(|c| t.sel.get(*c) == Some(&true)).and_then(|c| self.rect(c)) { Some(q) => { let a = self.area(); ((q.x + 40.0).clamp(a.x, a.right()), q.bottom().clamp(a.y, a.bottom())) } None => { let a = self.area(); (a.x + 20.0, a.y + 20.0) } } }
    /// Полное меню Windows со всеми пунктами сторонних программ.
    fn full(&mut self, x: f32, y: f32, ext: bool) {
        let v = self.files();
        let d = match (&self.tab().loc, v.first()) { (Loc::Dir(d), _) => d.clone(), (_, Some(p)) => parent(p).unwrap_or_default(), _ => return };
        let (px, py) = self.client_px(x, y);
        load::release(&v);
        self.modal = Some(Box::new(move |h| ops::full_menu(h, &v, &d, px, py, ext)));
    }
    pub fn modal_done(&mut self, v: u32) { match v { ops::M_RENAME => self.rename(), ops::M_OPEN => self.activate(), ops::M_REFRESH => self.refresh(), _ => {} } self.drag = Drag::No; self.redraw(); }
    pub fn context(&mut self, x: f32, y: f32) {
        match self.zone(x, y) {
            Some(Z::Tree(i) | Z::TreeX(i)) => self.tree_menu(i, x, y),
            Some(Z::Tab(i) | Z::TabX(i)) => {
                self.acts.clear();
                let n = self.tabs.len();
                let a = self.act(move |u| u.close_tab(i));
                let b = self.act(move |u| { u.pick_tab(i); while u.tabs.len() > 1 { let k = if u.at == 0 { 1 } else { 0 }; u.close_tab(k); } });
                let c = self.act(move |u| while u.tabs.len() > i + 1 { let k = u.tabs.len() - 1; u.close_tab(k); });
                let d = self.act(move |u| { let l = u.tabs[i].loc.clone(); u.new_tab(l, true); });
                self.popup(vec![], vec![gl(a, 0xE711, "Закрыть вкладку").key("Ctrl+W"), it(b, Pic::No, "Закрыть другие вкладки").on(n > 1), it(c, Pic::No, "Закрыть вкладки справа").on(i + 1 < n), sep(), gl(d, 0xE8C8, "Дублировать вкладку")], x, y, 0.0, None);
            }
            Some(Z::Nav(k)) if k < 2 => {
                self.acts.clear();
                let t = self.tab();
                let v: Vec<(usize, Loc)> = if k == 0 { (0..t.pos).rev().map(|i| (i, t.hist[i].clone())).collect() } else { (t.pos + 1..t.hist.len()).map(|i| (i, t.hist[i].clone())).collect() };
                let v = v.into_iter().take(12).map(|(i, l)| { let (n, p) = named(&l); let d = i as i32 - self.tab().pos as i32; let id = self.act(move |u| u.step(d)); it(id, p, &n) }).collect::<Vec<_>>();
                if !v.is_empty() { self.popup(vec![], v, x, y, 0.0, None); }
            }
            Some(Z::Addr | Z::Crumb(_)) => {
                self.acts.clear();
                let a = self.act(|u| { let d = match &u.tab().loc { Loc::Dir(d) => d.clone(), _ => return }; wingfx::edit::clip_set(&d); });
                let b = self.act(|u| u.edit_addr());
                let on = self.tab().dir().is_some();
                self.popup(vec![], vec![gl(a, 0xE8C8, "Копировать адрес").on(on), gl(b, 0xE70F, "Изменить адрес")], x, y, 0.0, None);
            }
            Some(Z::Head(_) | Z::HeadX(_)) => { let v = self.col_items(); self.popup(vec![], v, x, y, 0.0, None); }
            None if self.area().has(x, y) => if self.tab().npicked() > 0 { self.item_menu(x, y) } else { self.back_menu(x, y) },
            _ => {}
        }
    }
    pub fn key_menu(&mut self, all: bool) {
        let (x, y) = self.menu_point();
        if all { self.full(x, y, true); return; }
        if self.tab().npicked() > 0 { self.item_menu(x, y) } else { self.back_menu(x, y) }
        let n = self.fly[0].1.borrow().body.next(None, 1);
        self.hot_set(0, n);
    }
    fn item_menu(&mut self, x: f32, y: f32) {
        self.acts.clear();
        let v = self.files();
        let t = self.tab();
        let p: Vec<usize> = t.picked();
        let (home, drive, found) = (t.is_home(), t.v[p[0]].free.is_some(), t.find.is_some());
        let one = p.len() == 1;
        let dirs = p.iter().all(|i| t.v[*i].dir() || t.v[*i].free.is_some());
        let any = p.iter().any(|i| t.v[*i].dir());
        let ext = t.v[p[0]].ext().to_lowercase();
        let real = !home && !drive;
        let first = v[0].clone();
        let mut m = vec![gl(OPEN, 0xE8E5, "Открыть").key("ВВОД")];
        if dirs {
            m.push(gl(OPENTAB, 0xE8A7, "Открыть в новой вкладке"));
            m.push(gl(OPENWIN, 0xE78B, "Открыть в новом окне"));
            if one { let pinned = self.pins.iter().any(|q| same(&q.path, &first)); let q = first.clone(); let id = if pinned { self.act(move |u| ops::invoke(u.h, vec![q.clone()], "unpinfromhome")) } else { PIN }; m.push(gl(id, if pinned { 0xE77A } else { 0xE718 }, if pinned { "Открепить от панели быстрого доступа" } else { "Закрепить на панели быстрого доступа" })); }
        } else if one {
            let q = first.clone();
            let mut s: Vec<It> = ops::handlers(&ext).into_iter().take(10).map(|(n, exe)| { let (a, b) = (q.clone(), n.clone()); let id = self.act(move |_| ops::open_with(a.clone(), b.clone())); it(id, Pic::File(Ic::Path(exe.as_str().into()), exe), &n) }).collect();
            if !s.is_empty() { s.push(sep()); }
            let id = self.act(move |u| ops::open_with_dialog(u.h, q.clone()));
            s.push(it(id, Pic::No, "Выбрать другое приложение"));
            if ext != ".exe" { m.push(gl(0, 0xE7AC, "Открыть с помощью").sub(s)); }
            if matches!(&*ext, ".exe" | ".bat" | ".cmd" | ".msi") { m.push(gl(OPENADMIN, 0xE7EF, "Запуск от имени администратора")); }
            m.push(gl(FAV, 0xE734, "Добавить в избранное"));
        }
        if found && one { m.push(gl(WHERE, 0xE838, "Показать в папке")); }
        if !drive { m.push(gl(ZIP, 0xF012, "Сжать в ZIP-файл").on(real)); }
        m.push(gl(PATHS, 0xE8ED, "Копировать как путь").key("Ctrl+Shift+C"));
        m.push(gl(PROPS, 0xE90F, "Свойства").key("Alt+ВВОД"));
        if dirs && one && terminal() { m.push(sep()); m.push(gl(TERM, 0xE756, "Открыть в Терминале")); }
        m.push(sep());
        m.push(gl(FULL, 0xE8A9, "Показать дополнительные параметры").key("Shift+F10"));
        let top = if drive || home { vec![] } else { vec![it(CUT, Pic::Art(Art::Cut), "Вырезать"), it(COPY, Pic::Art(Art::Copy), "Копировать"), it(RENAME, Pic::Art(Art::Rename), "Переименовать"), it(SHARE, Pic::Art(Art::Share), "Поделиться").on(!any), it(DEL, Pic::Art(Art::Delete), "Удалить")] };
        self.popup(top, m, x, y, 0.0, None);
    }
    fn back_menu(&mut self, x: f32, y: f32) {
        self.acts.clear();
        let t = self.tab();
        let real = t.dir().is_some() && t.find.is_none();
        let sorted = t.dir().is_some() || t.find.is_some();
        if t.is_home() { self.popup(vec![], vec![gl(REFRESH, 0xE72C, "Обновить").key("F5")], x, y, 0.0, None); return; }
        let mut m = vec![gl(0, 0xE80A, "Просмотреть").sub(self.view_items(false))];
        if sorted { let (a, b) = (self.sort_items(), self.group_items()); m.push(gl(0, 0xE8CB, "Сортировать").sub(a)); if real { m.push(gl(0, 0xF168, "Группировать").sub(b)); } }
        m.push(gl(REFRESH, 0xE72C, "Обновить").key("F5"));
        if real {
            m.push(sep());
            if let Some(u) = ops::undo_title() { m.push(gl(UNDO, 0xE7A7, u).key("Ctrl+Z")); }
            m.push(it(PASTE, Pic::Art(Art::Paste), "Вставить").key("Ctrl+V").on(ops::can_paste()));
            let n = self.new_items();
            m.push(it(0, Pic::Art(Art::New), "Создать").sub(n));
        }
        m.push(sep());
        m.push(gl(PROPS, 0xE90F, "Свойства").key("Alt+ВВОД"));
        if real { if terminal() { m.push(sep()); m.push(gl(TERM, 0xE756, "Открыть в Терминале")); } m.push(sep()); m.push(gl(FULL, 0xE8A9, "Показать дополнительные параметры").key("Shift+F10")); }
        self.popup(vec![], m, x, y, 0.0, None);
    }
    fn tree_menu(&mut self, i: usize, x: f32, y: f32) {
        self.acts.clear();
        let (l, path, pin) = (self.rows[i].loc.clone(), self.rows[i].node.path.clone(), self.rows[i].node.pin);
        if self.rows[i].sep { return; }
        let (a, b, c) = (l.clone(), l.clone(), l.clone());
        let mut m = vec![{ let id = self.act(move |u| u.go(a.clone())); gl(id, 0xE8E5, "Открыть") }, { let id = self.act(move |u| u.new_tab(b.clone(), false)); gl(id, 0xE8A7, "Открыть в новой вкладке") }, { let id = self.act(move |_| crate::window(Some(c.clone()), vec![])); gl(id, 0xE78B, "Открыть в новом окне") }];
        if let Loc::Dir(d) = l {
            let (p, q, s) = (path.clone(), path.clone(), d);
            let id = self.act(move |u| ops::invoke(u.h, vec![p.clone()], if pin { "unpinfromhome" } else { "pintohome" }));
            m.push(gl(id, if pin { 0xE77A } else { 0xE718 }, if pin { "Открепить от панели быстрого доступа" } else { "Закрепить на панели быстрого доступа" }));
            m.push(sep());
            let id = self.act(move |_| wingfx::edit::clip_set(&format!("\"{q}\""))); m.push(gl(id, 0xE8ED, "Копировать как путь"));
            let id = self.act(move |u| ops::props(u.h, vec![s.clone()])); m.push(gl(id, 0xE90F, "Свойства"));
        }
        self.popup(vec![], m, x, y, 0.0, None);
    }
    fn button_menu(&mut self, id: u32) {
        self.acts.clear();
        let z = Z::Cmd(id);
        let q = self.zone_rect(z);
        let m = match id {
            NEW => self.new_items(),
            SORT => { let mut m = self.sort_items(); if self.tab().find.is_none() { m.push(sep()); let g = self.group_items(); m.push(it(0, Pic::No, "Группировать").sub(g)); } m }
            VIEW => self.view_items(true),
            _ => {
                let t = self.tab();
                let real = t.dir().is_some() && t.find.is_none();
                let sel = t.npicked() > 0 && !t.is_home();
                vec![gl(UNDO, 0xE7A7, ops::undo_title().unwrap_or("Отменить")).key("Ctrl+Z").on(ops::undo_title().is_some()), sep(), gl(PIN, 0xE718, "Закрепить на панели быстрого доступа").on(sel && t.npicked() == 1 && t.picked().iter().all(|i| t.v[*i].dir())), gl(ZIP, 0xF012, "Сжать в ZIP-файл").on(sel && t.loc != Loc::Pc), gl(PATHS, 0xE8ED, "Копировать как путь").key("Ctrl+Shift+C").on(sel || real), sep(),
                    gl(ALL, 0xE8B3, "Выделить все").key("Ctrl+A"), gl(NONE, 0xE8E6, "Снять выделение"), gl(INVERT, 0xE746, "Обратить выделение"), sep(), gl(PROPS, 0xE90F, "Свойства").key("Alt+ВВОД"), sep(), gl(WINEXP, 0xE8A7, "Открыть в проводнике Windows")]
            }
        };
        self.popup(vec![], m, q.x, q.bottom() + 4.0, 0.0, Some(z));
    }
    fn view_items(&mut self, all: bool) -> Vec<It> {
        let c = self.tab().view;
        let mut v: Vec<It> = VIEWS.iter().enumerate().map(|(i, k)| { let k = *k; let id = self.act(move |u| u.set_view(k)); it(id, Pic::Art(Art::V(k)), k.title()).key(["Ctrl+Shift+1", "Ctrl+Shift+2", "Ctrl+Shift+3", "Ctrl+Shift+4", "Ctrl+Shift+5", "Ctrl+Shift+6", "Ctrl+Shift+7", "Ctrl+Shift+8"][i]).dot(k == c) }).collect();
        if all {
            v.push(sep());
            v.push(it(INFO, Pic::Art(Art::Info), "Область сведений").check(self.info));
            v.push(gl(0, 0xE7B3, "Показать").sub(vec![it(EXTS, Pic::No, "Расширения имён файлов").check(self.opt.exts), it(HID, Pic::No, "Скрытые элементы").check(self.opt.hidden)]));
        }
        v
    }
    fn sort_items(&mut self) -> Vec<It> {
        let (s, f) = (self.tab().sort, self.tab().find.as_ref().map(|f| f.rel));
        let rel = f == Some(true);
        let mut v = vec![];
        if f.is_some() { let id = self.act(|u| { if let Some(f) = &mut u.tm().find { f.text.clear(); f.rel = true; } let q = u.finder.text(); u.search(&q); }); v.push(it(id, Pic::No, "По совпадению").dot(rel)); }
        for b in [By::Name, By::Date, By::Type, By::Size, By::Created] { let id = self.act(move |u| u.sort_by_menu(b)); v.push(it(id, Pic::No, if b == By::Size { "Размер (вес папок и файлов)" } else { b.title() }).dot(s.by == b && !rel)); }
        v.push(sep());
        for (d, n) in [(false, "По возрастанию"), (true, "По убыванию")] { let id = self.act(move |u| { let s = u.tab().sort; u.set_sort(Sort { desc: d, ..s }) }); v.push(it(id, Pic::No, n).dot(s.desc == d && !rel)); }
        v
    }
    fn sort_by_menu(&mut self, b: By) { let s = self.tab().sort; if s.by != b || self.tab().find.is_some() { self.set_sort(Sort { by: b, desc: matches!(b, By::Size | By::Date | By::Created), ..s }); } }
    fn group_items(&mut self) -> Vec<It> {
        let s = self.tab().sort;
        let mut v = vec![];
        for b in [None, Some(By::Name), Some(By::Date), Some(By::Type), Some(By::Size), Some(By::Created)] { let id = self.act(move |u| { let s = u.tab().sort; u.set_sort(Sort { group: b, gdesc: matches!(b, Some(By::Date | By::Size | By::Created)), ..s }) }); v.push(it(id, Pic::No, b.map_or("(Нет)", |b| b.title())).dot(s.group == b)); }
        v.push(sep());
        for (d, n) in [(false, "По возрастанию"), (true, "По убыванию")] { let id = self.act(move |u| { let s = u.tab().sort; u.set_sort(Sort { gdesc: d, ..s }) }); v.push(it(id, Pic::No, n).dot(s.gdesc == d).on(s.group.is_some())); }
        v
    }
    fn col_items(&mut self) -> Vec<It> {
        self.acts.clear();
        let has: Vec<By> = self.tab().cols.iter().map(|c| c.0).collect();
        [By::Date, By::Type, By::Size, By::Created].into_iter().map(|b| { let on = has.contains(&b); let id = self.act(move |u| { let t = u.tm(); if on { t.cols.retain(|c| c.0 != b); } else { t.cols.push((b, 144.0)); } t.dirty = true; }); it(id, Pic::No, b.title()).check(on) }).collect()
    }
    fn new_items(&mut self) -> Vec<It> {
        let mut v = vec![it(NEWDIR, Pic::File(Ic::Folder, String::new()), "Папку").key("Ctrl+Shift+N"), gl(NEWLINK, 0xE71B, "Ярлык"), sep()];
        for t in ops::new_list() { let (e, n) = (t.ext.clone(), t.title.clone()); let id = self.act(move |u| if let Some(d) = u.tab().dir().map(str::to_string) { ops::new_file(u.h, &d, &t) }); v.push(it(id, Pic::File(Ic::Ext(e.as_str().into()), format!("x{e}")), &n)); }
        v
    }
    pub fn crumb_menu(&mut self, z: Z) {
        self.acts.clear();
        let q = self.zone_rect(z);
        let mut v = vec![];
        let mut add = |u: &mut Ui, l: Loc, n: String, p: Pic| { let id = u.act(move |u| u.go(l.clone())); v.push(it(id, p, &n)); };
        match z {
            Z::Dots => { let c = self.tab().crumbs.clone(); let shown = self.zones.iter().filter(|x| matches!(x.1, Z::Crumb(_))).count(); for (n, l) in c[..c.len() - shown].iter().rev() { let p = named(l).1; add(self, l.clone(), n.clone(), p); } }
            Z::Root => { for l in [Loc::Home, Loc::Pc] { let (n, p) = named(&l); add(self, l, n, p); } for n in self.pins.clone() { add(self, Loc::Dir(n.path.clone()), n.name, Pic::File(Ic::Path(n.path.as_str().into()), n.path)); } }
            Z::Chev(i) => {
                let l = self.tab().crumbs[i].1.clone();
                let c = match &l { Loc::Pc => self.drives.iter().map(|d| load::Node { name: d.name.to_string(), path: d.full(""), pin: false }).collect(), Loc::Home => self.pins.clone(), Loc::Dir(d) => load::subdirs(d, &self.opt) };
                let many = c.len() > 26;
                let next = self.tab().crumbs.get(i + 1).map(|x| x.0.clone());
                for n in c.into_iter().take(26) { let on = Some(&n.name) == next.as_ref(); let _ = on; let ic = if matches!(l, Loc::Dir(_)) { Ic::Folder } else { Ic::Path(n.path.as_str().into()) }; add(self, Loc::Dir(n.path.clone()), n.name, Pic::File(ic, n.path)); }
                if many { let id = self.act(move |u| u.go(l.clone())); v.push(sep()); v.push(it(id, Pic::No, "Показать все папки")); }
            }
            _ => {}
        }
        if !v.is_empty() { self.popup(vec![], v, q.x, q.bottom() + 6.0, 0.0, Some(z)); }
    }
}
fn copy(i: &It) -> It { It { id: i.id, pic: match &i.pic { Pic::No => Pic::No, Pic::Glyph(g) => Pic::Glyph(*g), Pic::Art(a) => Pic::Art(*a), Pic::File(a, b) => Pic::File(a.clone(), b.clone()) }, text: i.text.clone(), key: i.key, on: i.on, mark: i.mark, sub: vec![] } }
fn named(l: &Loc) -> (String, Pic) { match l { Loc::Home => ("Главная".into(), Pic::File(Ic::Path(HOME.into()), HOME.into())), Loc::Pc => ("Этот компьютер".into(), Pic::File(Ic::Path(PC.into()), PC.into())), Loc::Dir(d) => (display_name(d).unwrap_or_else(|| leaf(d).into()), Pic::File(crate::draw::folder_ic(d), d.clone())) } }
fn work(x: i32, y: i32) -> RECT { unsafe { let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }; let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut m); m.rcWork } }
fn terminal() -> bool { std::env::var("LOCALAPPDATA").is_ok_and(|l| std::fs::symlink_metadata(l + r"\Microsoft\WindowsApps\wt.exe").is_ok()) }
pub fn win_explorer() -> String { std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()) + r"\explorer.exe" }
