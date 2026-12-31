#![windows_subsystem = "windows"]
//! Блокнот на Rust.
mod buf; mod file; mod print; mod spell; mod store; mod view;
use file::*;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;
use store::*;
use view::*;
use windows::core::{w as wl, Interface, BOOL, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::edit::*;
use wingfx::menu::*;
use wingfx::win::*;
use wingfx::*;

const CLASS: &str = "RustWinNotepad";
const STRIP: f32 = 41.6; const BAR: f32 = 32.0; const STAT: f32 = 32.0; const PAD: f32 = 16.0;
#[derive(Clone, Copy, PartialEq, Debug)]
enum Act { Tab(usize), Close(usize), New, Left, Right, Menu(u32), Fmt(u32), Gear, Back, FNext, FPrev, FClose, FMode, FOpts, FEdit, REdit, ROne, RAll, Text, Bar, Thumb, HBar, HThumb, Dlg(u32), DEdit, Go, Set(u32), Zoom }
enum Out { Files(Vec<PathBuf>), Save(PathBuf, Enc), Font(Face), None }
struct Find { rep: bool, f: Edit, r: Edit, on_r: bool }
#[derive(Clone, Copy, PartialEq)] enum Ask { Close(usize), Goto, Msg, Lossy(usize), Changed(usize) }
struct Dlg { ask: Ask, title: String, text: String, ed: Edit, b: Vec<(u32, &'static str)> }
/// Что сделать, когда текущее сохранение или вопрос закончатся.
#[derive(Clone, Copy, PartialEq)] enum After { Nothing, CloseTab(u64) }
struct App {
    h: HWND, t: Theme, set: Set, root: PathBuf, dir: PathBuf, tabs: Vec<Tab>, cur: usize, v: View, sp: Option<spell::Spell>,
    hits: Vec<(R, Act)>, hot: Option<Act>, down: Option<Act>, grab: f32, find: Option<Find>, case: bool, around: bool, dlg: Option<Dlg>, page: bool, pset: print::Page,
    m: Option<Modal>, out: Rc<RefCell<Out>>, what: u32, after: After, pend: f32, clk: anim::Clock, blink: bool, goal: Option<f32>, clicks: (Instant, u32, usize), tx: f32, scale: f32, ed: R, last: String, miss: Vec<String>, tab_x: f32, seen: u64, note: Option<(String, Instant)>, drag: Option<(f32, f32)>,
}
impl App {
    fn new(h: HWND, root: PathBuf, set: Set, fresh: bool, open: Vec<PathBuf>) -> App {
        let dir = root.join(format!("w{:010}", std::process::id()));
        let (tabs, cur, old) = if fresh { (vec![], 0, vec![]) } else { restore(&root, set.resume) };
        fmenu::THEME.store(set.theme as u8, std::sync::atomic::Ordering::Relaxed);
        let t = Theme::new(match set.theme { 1 => false, 2 => true, _ => system_dark() });
        let mut a = App { h, t, sp: set.spell.then(|| spell::Spell::start(h)), set, root, dir, tabs, cur, v: View::new(), hits: vec![], hot: None, down: None, grab: 0.0, find: None, case: false, around: true, dlg: None, page: false, pset: Default::default(), m: None, out: Rc::new(RefCell::new(Out::None)), what: 0, after: After::Nothing, pend: 0.0, clk: Default::default(), blink: true, goal: None, clicks: (Instant::now(), 0, 0), tx: 0.0, scale: 1.25, ed: R::default(), last: String::new(), miss: vec![], tab_x: 0.0, seen: 0, note: None, drag: None };
        for p in open { a.open(&p); }
        if a.tabs.is_empty() { a.tabs.push(Tab::new()); }
        a.cur = a.cur.min(a.tabs.len() - 1);
        // Старые папки убираем только после того, как всё их содержимое записано в новую.
        if keep(&a.dir, &mut a.tabs, a.cur).is_ok() { for d in old { if d != a.dir { let _ = std::fs::remove_dir_all(d); } } }
        unsafe { SetTimer(Some(h), 1, 530, None); SetTimer(Some(h), 3, 5000, None); DragAcceptFiles(h, true); }
        a
    }
    fn tab(&mut self) -> &mut Tab { &mut self.tabs[self.cur] }
    fn open(&mut self, p: &Path) {
        let p = std::path::absolute(p).unwrap_or(p.into());
        if let Some(i) = self.tabs.iter().position(|t| t.path.as_deref().is_some_and(|q| q.as_os_str().eq_ignore_ascii_case(p.as_os_str()))) { self.go(i); return; }
        match Tab::open(&p) {
            Ok(t) => { self.set.used(&p); if self.tabs.len() == 1 && !self.tabs[0].dirty() && self.tabs[0].path.is_none() { self.tabs[0] = t; self.go(0); } else { self.tabs.push(t); self.go(self.tabs.len() - 1); } }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => { let mut t = Tab::new(); t.path = Some(p); t.md = false; self.tabs.push(t); self.go(self.tabs.len() - 1); }
            Err(e) => self.msg("Не удалось открыть файл", &format!("{}\n{e}", p.display())),
        }
    }
    fn msg(&mut self, a: &str, b: &str) { self.dlg = Some(Dlg { ask: Ask::Msg, title: a.into(), text: b.into(), ed: Edit::default(), b: vec![(1, "ОК")] }); }
    fn go(&mut self, i: usize) { self.tab_stop(); self.cur = i; self.pend = 0.0; self.page = false; self.goal = None; self.tab_x = f32::NAN; self.title(); }
    fn tab_stop(&mut self) { if let Some(t) = self.tabs.get_mut(self.cur) { t.stop(); } }
    fn title(&mut self) { let c = self.cur; if self.tabs.is_empty() { return; } let t = &mut self.tabs[c]; let s = format!("{}{} – Блокнот", if t.dirty() { "*" } else { "" }, t.name()); if s != self.last { unsafe { let _ = SetWindowTextW(self.h, PCWSTR(w(&s).as_ptr())); } self.last = s; } }
    fn new_tab(&mut self) { self.tabs.push(Tab::new()); self.go(self.tabs.len() - 1); }
    fn close_tab(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        if t.dirty() && (t.path.is_some() || t.buf.len() > 0) {
            let n = match t.path.clone() { Some(p) => p.to_string_lossy().into_owned(), None => t.name() };
            self.go(i);
            self.dlg = Some(Dlg { ask: Ask::Close(i), title: "Блокнот".into(), text: format!("Вы хотите сохранить изменения в файле {n}?"), ed: Edit::default(), b: vec![(1, "Сохранить"), (2, "Не сохранять"), (0, "Отмена")] });
        } else { self.drop_tab(i); }
    }
    fn drop_tab(&mut self, i: usize) {
        self.tabs.remove(i);
        if self.tabs.is_empty() { self.tabs.push(Tab::new()); self.cur = 0; self.quit(); return; }
        let c = if i < self.cur || self.cur >= self.tabs.len() { self.cur.saturating_sub(1) } else { self.cur };
        self.go(c);
        let _ = keep(&self.dir, &mut self.tabs, self.cur);
    }
    fn quit(&self) { unsafe { let _ = PostMessageW(Some(self.h), WM_CLOSE, WPARAM(0), LPARAM(0)); } }
    /// Последствия правки: курсор виден, заголовок и таймеры обновлены.
    fn touched(&mut self) { self.goal = None; self.blink = true; self.pend = 0.0; self.reveal(); self.title(); unsafe { SetTimer(Some(self.h), 1, 530, None); } }
    fn reveal(&mut self) {
        let t = &mut self.tabs[self.cur];
        t.top = self.v.show(&t.buf, t.top, t.cur);
        if !self.set.wrap { let i = t.buf.at(t.cur); let x = self.v.pos(&t.buf, i, t.cur).0; let w = self.v.w; if x < t.x + 8.0 { t.x = (x - w * 0.2).max(0.0); } else if x > t.x + w - 12.0 { t.x = x - w * 0.8; } } else { t.x = 0.0; }
    }
    fn mv(&mut self, p: usize, ext: bool) { let t = self.tab(); t.stop(); t.cur = p; if !ext { t.anchor = p; } let g = self.goal; self.touched(); self.goal = g; }
    fn vert(&mut self, d: f32, ext: bool) {
        let t = &self.tabs[self.cur];
        let i = t.buf.at(t.cur);
        let (x, y, h) = self.v.pos(&t.buf, i, t.cur);
        let x = *self.goal.get_or_insert(x);
        let page = d.abs() > 1.5;
        let ty = if page { y + h / 2.0 + d } else if d > 0.0 { y + h + 1.0 } else { y - 2.0 };
        let (mut k, mut q) = (i, ty);
        while q < 0.0 && k > 0 { k -= 1; q += self.v.height(&t.buf, k); }
        loop { let h = self.v.height(&t.buf, k); if q < h || k + 1 >= t.buf.chunks() { break; } q -= h; k += 1; }
        let p = if q < 0.0 { 0 } else if k + 1 == t.buf.chunks() && q >= self.v.height(&t.buf, k) { t.buf.len() } else { self.v.hit(&t.buf, k, x, q) };
        if page { let t = &mut self.tabs[self.cur]; t.top = self.v.scroll(&t.buf, t.top, d); }
        self.mv(p, ext);
    }
    fn edge(&mut self, end: bool) -> usize { let t = &self.tabs[self.cur]; let i = t.buf.at(t.cur); let (_, y, h) = self.v.pos(&t.buf, i, t.cur); self.v.hit(&t.buf, i, if end { 1e7 } else { -10.0 }, y + h / 2.0) }
    fn sel_text(&self) -> String { let t = &self.tabs[self.cur]; let (a, b) = t.sel(); t.buf.text(a, b) }
    fn insert(&mut self, s: &str) { let t = self.tab(); let (a, b) = t.sel(); t.edit(a, b, s); self.touched(); }
    fn copy(&self) { let s = self.sel_text(); if !s.is_empty() { clip_set(&s.replace('\n', "\r\n")); } }
    fn search(&mut self, back: bool) -> bool {
        let q = self.find.as_ref().map_or(self.miss.first().cloned().unwrap_or_default(), |f| f.f.text());
        if q.is_empty() { self.open_find(false); return false; }
        self.miss = vec![q.clone()];
        let (case, around) = (self.case, self.around);
        let t = self.tab();
        let (a, b) = t.sel();
        let r = buf::find(t.buf.all(), &q, if back { a } else { b }, back, case, around);
        match r { Some((a, b)) => { t.anchor = a; t.cur = b; self.touched(); true } None => { self.say(&format!("Не удаётся найти «{q}»")); false } }
    }
    fn say(&mut self, s: &str) { self.note = Some((s.into(), Instant::now())); unsafe { SetTimer(Some(self.h), 4, 2600, None); } }
    fn open_find(&mut self, rep: bool) {
        let s = self.sel_text();
        let f = self.find.get_or_insert_with(|| Find { rep, f: Edit::default(), r: Edit::default(), on_r: false });
        f.rep = rep; f.on_r = false; f.f.focus = true; f.r.focus = false;
        if !s.is_empty() && !s.contains('\n') && s.len() < 400 { f.f.set(&s); } else if f.f.is_empty() { if let Some(m) = self.miss.first() { f.f.set(m); } }
        f.f.select_all();
        self.page = false;
    }
    fn replace(&mut self, all: bool) {
        let Some(f) = &self.find else { return };
        let (a, b, c) = (f.f.text(), f.r.text(), self.case);
        if a.is_empty() { return; }
        if all {
            let t = self.tab();
            let (s, n) = buf::replace_all(t.buf.all(), &a, &b, c);
            if n > 0 { let e = t.buf.len(); let top = t.top; t.edit(0, e, &s); t.cur = 0; t.anchor = 0; t.top = Top { i: top.i.min(t.buf.chunks() - 1), y: 0.0 }; self.title(); }
            self.say(&if n == 0 { format!("Не удаётся найти «{a}»") } else { format!("Заменено: {n}") });
        } else {
            let s = self.sel_text();
            if buf::find(&s, &a, 0, false, c, false) == Some((0, s.len())) { self.insert(&b); }
            self.search(false);
        }
    }
    fn save(&mut self, i: usize, as_new: bool) {
        self.go(i);
        let t = &self.tabs[i];
        match t.path.clone() { Some(p) if !as_new => { let e = t.enc; self.write(i, &p, e, false); } _ => self.ask_save() }
    }
    fn write(&mut self, i: usize, p: &Path, e: Enc, lossy: bool) {
        match self.tabs[i].save(p, e, lossy) {
            Ok(true) => { self.set.used(p); self.title(); let _ = keep(&self.dir, &mut self.tabs, self.cur); self.done(); }
            Ok(false) => { self.tabs[i].path = Some(p.into()); self.dlg = Some(Dlg { ask: Ask::Lossy(i), title: "Блокнот".into(), text: "В тексте есть знаки, которых нет в кодировке ANSI: при сохранении они превратятся в вопросительные. Сохранить в UTF-8, чтобы ничего не потерять?".into(), ed: Edit::default(), b: vec![(1, "Сохранить в UTF-8"), (2, "Оставить ANSI"), (0, "Отмена")] }); }
            Err(e) => { self.after = After::Nothing; self.msg("Не удалось сохранить файл", &format!("{}\n{e}", p.display())); }
        }
    }
    fn done(&mut self) { match std::mem::replace(&mut self.after, After::Nothing) { After::CloseTab(id) => if let Some(i) = self.tabs.iter().position(|t| t.id == id) { self.drop_tab(i); }, _ => {} } }
    fn modal_out(&mut self, k: u32, f: impl FnOnce(HWND) -> Out + 'static) { let o = self.out.clone(); self.what = k; self.m = Some(Box::new(move |h| { let r = f(h); *o.borrow_mut() = r; 1 })); }
    fn ask_open(&mut self) {
        self.modal_out(1, |h| unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let Ok(d) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return Out::None };
            let (a, b, c, e) = (w("Текстовые документы (*.txt)"), w("*.txt"), w("Все файлы"), w("*.*"));
            let f = [Common::COMDLG_FILTERSPEC { pszName: PCWSTR(a.as_ptr()), pszSpec: PCWSTR(b.as_ptr()) }, Common::COMDLG_FILTERSPEC { pszName: PCWSTR(c.as_ptr()), pszSpec: PCWSTR(e.as_ptr()) }];
            let _ = d.SetFileTypes(&f);
            let _ = d.SetOptions(d.GetOptions().unwrap_or_default() | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM);
            if d.Show(Some(h)).is_err() { return Out::None; }
            let Ok(r) = d.GetResults() else { return Out::None };
            Out::Files((0..r.GetCount().unwrap_or(0)).filter_map(|i| r.GetItemAt(i).ok().and_then(|i| name_of(&i))).collect())
        });
    }
    fn ask_save(&mut self) {
        let t = self.tab();
        let (e, md) = (t.enc.ix() as u32, t.md);
        let n = match &t.path { Some(_) => t.name(), None => { let s: String = t.name().chars().map(|c| if "\\/:*?\"<>|".contains(c) { ' ' } else { c }).collect(); format!("{}{}", s.trim(), if md { ".md" } else { ".txt" }) } };
        let dir = t.path.as_ref().and_then(|p| p.parent().map(|p| p.to_path_buf()));
        self.modal_out(2, move |h| unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let Ok(d) = CoCreateInstance::<_, IFileSaveDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER) else { return Out::None };
            let s = ["Текстовые документы (*.txt)", "*.txt", "Файлы Markdown (*.md)", "*.md", "Все файлы", "*.*"].map(w);
            let f = [0, 2, 4].map(|i| Common::COMDLG_FILTERSPEC { pszName: PCWSTR(s[i].as_ptr()), pszSpec: PCWSTR(s[i + 1].as_ptr()) });
            let _ = d.SetFileTypes(&f); let _ = d.SetFileTypeIndex(if md { 2 } else { 1 });
            let _ = d.SetDefaultExtension(wl!("txt"));
            let _ = d.SetFileName(PCWSTR(w(&n).as_ptr()));
            if let Some(p) = dir { if let Ok(i) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w(&p.to_string_lossy()).as_ptr()), None) { let _ = d.SetFolder(&i); } }
            let c = d.cast::<IFileDialogCustomize>().ok();
            if let Some(c) = &c { let _ = c.StartVisualGroup(10, wl!("Кодировка:")); let _ = c.AddComboBox(11); for (i, x) in ENC.iter().enumerate() { let _ = c.AddControlItem(11, i as u32, PCWSTR(w(x.1).as_ptr())); } let _ = c.SetSelectedControlItem(11, e); let _ = c.EndVisualGroup(); let _ = c.MakeProminent(10); }
            if d.Show(Some(h)).is_err() { return Out::None; }
            let e = c.and_then(|c| c.GetSelectedControlItem(11).ok()).unwrap_or(e);
            d.GetResult().ok().and_then(|i| name_of(&i)).map_or(Out::None, |p| Out::Save(p, ENC[e as usize].0))
        });
    }
    fn ask_font(&mut self) {
        let f = self.set.face.clone();
        self.modal_out(3, move |h| unsafe {
            use windows::Win32::Graphics::Gdi::*;
            let s = scale(h);
            let mut l = LOGFONTW { lfHeight: -(f.pt * 96.0 / 72.0 * s) as i32, lfWeight: if f.bold { 700 } else { 400 }, lfItalic: f.italic as u8, ..Default::default() };
            for (a, b) in l.lfFaceName.iter_mut().zip(f.family.encode_utf16().take(31)) { *a = b; }
            let mut c = CHOOSEFONTW { lStructSize: size_of::<CHOOSEFONTW>() as u32, hwndOwner: h, lpLogFont: &mut l, Flags: CF_SCREENFONTS | CF_INITTOLOGFONTSTRUCT | CF_NOVERTFONTS | CF_FORCEFONTEXIST, ..Default::default() };
            if ChooseFontW(&mut c).as_bool() { Out::Font(Face { family: from_w(&l.lfFaceName), bold: l.lfWeight >= 600, italic: l.lfItalic != 0, pt: c.iPointSize as f32 / 10.0 }) } else { Out::None }
        });
    }
    fn menu(&mut self, k: u32) {
        let t = &self.tabs[self.cur];
        let (u, _) = t.can();
        let s = t.anchor != t.cur;
        let md = t.md;
        let has = t.buf.len() > 0;
        let v = match k {
            0 => vec![mi(1, "Создать вкладку\tCtrl+N"), mi(2, "Новое окно\tCtrl+Shift+N"), mi(3, "Открыть\tCtrl+O"), sub("Последние", if self.set.recent.is_empty() { vec![mi(0x5FF, "Нет недавних файлов").on(false)] } else { let mut v: Vec<Mi> = self.set.recent.iter().enumerate().map(|(i, r)| mi(0x500 + i as u32, Path::new(r).file_name().map_or(r.clone(), |n| n.to_string_lossy().into_owned()).as_str())).collect(); v.push(sep()); v.push(mi(0x5FE, "Очистить список")); v }), mi(4, "Сохранить\tCtrl+S"), mi(5, "Сохранить как\tCtrl+Shift+S"), mi(6, "Сохранить все\tCtrl+Alt+S"), sep(), mi(7, "Параметры страницы"), mi(8, "Печать\tCtrl+P"), sep(), mi(9, "Закрыть вкладку\tCtrl+W"), mi(10, "Закрыть окно\tCtrl+Shift+W"), mi(11, "Выход")],
            1 => vec![mi(20, "Отменить\tCtrl+Z").on(u), sep(), mi(21, "Вырезать\tCtrl+X").on(s), mi(22, "Копировать\tCtrl+C").on(s), mi(23, "Вставить\tCtrl+V"), mi(24, "Удалить\tDel").on(s), sep(), mi(25, "Поиск через Bing\tCtrl+E").on(s), sep(), mi(26, "Найти\tCtrl+F").on(has), mi(27, "Найти далее\tF3").on(has), mi(28, "Найти ранее\tShift+F3").on(has), mi(29, "Заменить\tCtrl+H").on(has), mi(30, "Перейти\tCtrl+G").on(has), sep(), mi(31, "Выделить все\tCtrl+A"), mi(32, "Время и дата\tF5"), sep(), mi(33, "Шрифт")],
            2 => vec![sub("Масштаб", vec![mi(40, "Увеличить\tCtrl+Плюс"), mi(41, "Уменьшить\tCtrl+Минус"), mi(42, "Восстановить масштаб по умолчанию\tCtrl+0")]), mi(43, "Строка состояния").check(self.set.status), mi(44, "Перенос по словам").check(self.set.wrap), sub("Markdown", vec![mi(45, "Форматированный").radio(md), mi(46, "Синтаксис").radio(!md)])],
            3 => (1..=5).map(|i| mi(0x100 + i, ["Название", "Подзаголовок", "Заголовок", "Подраздел", "Раздел"][i as usize - 1])).chain([sep(), mi(0x100, "Основной текст")]).collect(),
            4 => vec![mi(0x110, "Маркированный список"), mi(0x111, "Нумерованный список")],
            5 => vec![mi(0x118, "Таблица 2 × 2"), mi(0x119, "Таблица 3 × 3"), mi(0x11A, "Таблица 4 × 4")],
            6 => vec![mi(50, "Учитывать регистр").check(self.case), mi(51, "Перенос").check(self.around)],
            _ => {
                let mut v = vec![];
                if let Some((a, b, w)) = self.bad_at() { let _ = (a, b); self.miss.truncate(1); if self.miss.is_empty() { self.miss.push(String::new()); } let g = spell::suggest(&w); if g.is_empty() { v.push(mi(0x6FF, "Нет вариантов").on(false)); } for (i, x) in g.into_iter().enumerate() { v.push(mi(0x600 + i as u32, &x).bold()); self.miss.push(x); } v.push(sep()); v.push(mi(0x610, "Пропускать это слово")); v.push(mi(0x611, "Добавить в словарь")); v.push(sep()); }
                v.extend([mi(20, "Отменить\tCtrl+Z").on(u), sep(), mi(21, "Вырезать\tCtrl+X").on(s), mi(22, "Копировать\tCtrl+C").on(s), mi(23, "Вставить\tCtrl+V"), mi(24, "Удалить\tDel").on(s), mi(31, "Выделить все\tCtrl+A"), sep(), mi(25, "Поиск через Bing\tCtrl+E").on(s)]); v
            }
        };
        self.what = 0;
        let a = self.hits.iter().find(|h| h.1 == match k { 3..=5 => Act::Fmt(k), 6 => Act::FOpts, _ => Act::Menu(k) }).map(|h| h.0);
        let (x, y) = if k == 7 { (self.grab, self.tx) } else { a.map_or((8.0, 80.0), |a| (a.x, a.bottom() + 2.0)) };
        self.m = Some(fmenu::popup(v, x, y, false));
    }
    /// Слово с ошибкой под курсором.
    fn bad_at(&mut self) -> Option<(usize, usize, String)> {
        let t = &self.tabs[self.cur]; let i = t.buf.at(t.cur); let l = self.v.lay(&t.buf, i); let o = t.cur - t.buf.start(i);
        let b = self.sp.as_mut()?.line(l.key, &l.s)?.iter().find(|b| b.0 <= o && o <= b.1)?;
        Some((b.0 + t.buf.start(i), b.1 + t.buf.start(i), l.s[b.0..b.1].to_string()))
    }
    fn zoom(&mut self, d: i32) { self.set.zoom = if d == 0 { 100 } else { (self.set.zoom as i32 + d * 10).clamp(10, 500) as u32 }; }
    fn wrap_sel(&mut self, a: &str, b: &str) {
        let s = self.sel_text(); let t = self.tab(); let (x, y) = t.sel(); t.md = true;
        if s.len() >= a.len() + b.len() && s.starts_with(a) && s.ends_with(b) { let n = s[a.len()..s.len() - b.len()].to_string(); t.edit(x, y, &n); t.anchor = x; }
        else { t.edit(x, y, &format!("{a}{s}{b}")); t.anchor = x + a.len(); t.cur = x + a.len() + s.len(); }
        self.touched();
    }
    fn prefix(&mut self, f: impl Fn(usize, &str) -> String) {
        let t = self.tab(); let (a, b) = t.sel(); t.md = true;
        let (mut i, j) = (t.buf.at(a), t.buf.at(b)); while t.buf.is_soft(i) { i -= 1; }
        let (s, e) = (t.buf.start(i), t.buf.line_end(j));
        let o: Vec<String> = t.buf.text(s, e).split('\n').enumerate().map(|(i, l)| f(i, l)).collect();
        let o = o.join("\n"); t.edit(s, e, &o); if a != b { t.anchor = s; } self.touched();
    }
    fn cmd(&mut self, id: u32) {
        match id {
            1 => self.new_tab(),
            2 => { let _ = std::env::current_exe().and_then(|e| std::process::Command::new(e).arg("/new").spawn()); }
            3 => self.ask_open(), 4 => self.save(self.cur, false), 5 => self.save(self.cur, true),
            6 => for i in 0..self.tabs.len() { if self.tabs[i].dirty() { if self.tabs[i].path.is_some() { self.save(i, false); } else if self.m.is_none() && self.dlg.is_none() { self.save(i, true); } } },
            7 => { let p = Rc::new(RefCell::new(self.pset)); let q = p.clone(); self.what = 0; self.pset = *p.borrow(); let o = self.out.clone(); let _ = o; PSET.with(|x| *x.borrow_mut() = Some(q)); self.m = Some(Box::new(move |h| { let mut k = *p.borrow(); print::setup(h, &mut k); *p.borrow_mut() = k; 0x700 })); }
            8 => { let f = self.set.face.clone(); let p = self.pset; let t = self.tab(); let (n, s) = (t.name(), t.buf.all().to_string()); self.what = 0; self.m = Some(Box::new(move |h| { print::ask(h, &n, &s, &f, &p); 0 })); }
            9 => self.close_tab(self.cur), 10 | 11 => self.quit(),
            20 => if self.tab().undo() { self.touched(); }, 19 => if self.tab().redo() { self.touched(); },
            21 => { self.copy(); if self.tab().anchor != self.tab().cur { self.insert(""); } } 22 => self.copy(),
            23 => if let Some(s) = clip_get() { self.insert(&norm(s)); },
            24 => { let t = self.tab(); let (a, b) = t.sel(); if a == b { let n = t.buf.next(b); t.erase(a, n); } else { t.edit(a, b, ""); } self.touched(); }
            25 => { let s = self.sel_text(); if !s.is_empty() { let u: String = s.trim().bytes().take(1500).map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect(); unsafe { ShellExecuteW(Some(self.h), wl!("open"), PCWSTR(w(&format!("https://www.bing.com/search?q={u}")).as_ptr()), None, None, SW_SHOWNORMAL); } } }
            26 => self.open_find(false), 27 => { self.search(false); } 28 => { self.search(true); } 29 => self.open_find(true),
            30 => { let t = self.tab(); let n = t.buf.place(t.cur).0 + 1; let mut e = Edit::default(); e.set(&n.to_string()); e.select_all(); e.focus = true; self.dlg = Some(Dlg { ask: Ask::Goto, title: "Переход на строку".into(), text: "Номер строки".into(), ed: e, b: vec![(1, "Перейти"), (0, "Отмена")] }); }
            31 => { let t = self.tab(); t.anchor = 0; t.cur = t.buf.len(); t.stop(); }
            32 => { let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }; self.insert(&format!("{}:{:02} {:02}.{:02}.{}", t.wHour, t.wMinute, t.wDay, t.wMonth, t.wYear)); }
            33 => self.page = true,
            40 => self.zoom(1), 41 => self.zoom(-1), 42 => self.zoom(0), 43 => self.set.status ^= true, 44 => { self.set.wrap ^= true; self.tab().x = 0.0; let t = self.tab(); t.top.y = 0.0; } 45 => self.tab().md = true, 46 => self.tab().md = false,
            50 => self.case ^= true, 51 => self.around ^= true,
            0x100..=0x105 => self.prefix(|_, l| { let b = l.trim_start_matches('#').trim_start(); if id == 0x100 { b.into() } else { format!("{} {b}", "#".repeat(id as usize - 0x100)) } }),
            0x110 => self.prefix(|_, l| if let Some(x) = l.strip_prefix("- ") { x.into() } else { format!("- {l}") }),
            0x111 => self.prefix(|i, l| format!("{}. {l}", i + 1)),
            0x112 => self.wrap_sel("**", "**"), 0x113 => self.wrap_sel("*", "*"), 0x114 => self.wrap_sel("~~", "~~"), 0x115 => { let s = self.sel_text(); if s.starts_with("http") { self.wrap_sel("[ссылка](", ")"); } else { self.wrap_sel("[", "](https://)"); } }
            0x118..=0x11A => { let n = id as usize - 0x116; let row = |s: &str| format!("|{}\n", format!(" {s} |").repeat(n)); let s = format!("\n{}{}{}", row("Столбец"), row("---"), row("  ").repeat(n)); self.tab().md = true; self.insert(&s); }
            0x120 => { let s = self.sel_text(); let all = s.is_empty(); let t = self.tab(); let src = if all { t.buf.all().to_string() } else { s }; let o: String = src.split('\n').map(|l| { let mut m: Vec<(usize, usize)> = marks(l).into_iter().filter(|k| k.2 == 0).map(|k| (k.0, k.1)).collect(); m.sort(); let mut o = String::new(); let mut p = 0; for (a, b) in m { o.push_str(&l[p..a]); p = b; } o.push_str(&l[p..]); o.trim_start().to_string() }).collect::<Vec<_>>().join("\n"); let (a, b) = if all { (0, t.buf.len()) } else { t.sel() }; t.edit(a, b, &o); t.md = false; self.touched(); }
            0x500..=0x50F => if let Some(p) = self.set.recent.get(id as usize - 0x500).cloned() { if Path::new(&p).exists() { self.open(Path::new(&p)); } else { self.set.recent.retain(|r| *r != p); self.msg("Файл не найден", &p); } },
            0x5FE => self.set.recent.clear(),
            0x600..=0x60F => if let (Some((a, b, _)), Some(x)) = (self.bad_at(), self.miss.get(id as usize - 0x600 + 1).cloned()) { self.tab().edit(a, b, &x); self.touched(); },
            0x610 | 0x611 => if let (Some((_, _, w)), Some(s)) = (self.bad_at(), &mut self.sp) { s.tell(if id == 0x610 { spell::Ask::Ignore(w) } else { spell::Ask::Add(w) }); },
            0x700 => if let Some(p) = PSET.with(|x| x.borrow_mut().take()) { self.pset = *p.borrow(); },
            _ => {}
        }
        if matches!(id, 40..=44) { self.set.save(&self.root); }
    }
    fn answer(&mut self, b: u32) {
        let Some(d) = self.dlg.take() else { return };
        match (d.ask, b) {
            (Ask::Close(i), 1) => { self.after = After::CloseTab(self.tabs[i].id); self.save(i, false); }
            (Ask::Close(i), 2) => self.drop_tab(i),
            (Ask::Goto, 1) => { let n: usize = d.ed.text().trim().parse().unwrap_or(0); let t = self.tab(); if n == 0 || n > t.buf.lines() { let m = t.buf.lines(); self.dlg = Some(Dlg { text: format!("Номер строки (от 1 до {m})"), ..d }); } else { let p = t.buf.start(t.buf.chunk_of(n - 1)); self.mv(p, false); } }
            (Ask::Lossy(i), 1 | 2) => if let Some(p) = self.tabs[i].path.clone() { self.write(i, &p, if b == 1 { Enc::Utf8 } else { Enc::Ansi }, b == 2); },
            (Ask::Changed(i), 1) => if let Some(Ok(t)) = self.tabs[i].path.as_deref().map(Tab::open) { let o = std::mem::replace(&mut self.tabs[i], t); let t = &mut self.tabs[i]; t.id = o.id; t.md = o.md; t.top.i = o.top.i.min(t.buf.chunks() - 1); let p = t.buf.start(t.top.i); t.cur = p; t.anchor = p; },
            (Ask::Changed(i), _) => self.tabs[i].mark_dirty(),
            _ => self.after = After::Nothing,
        }
    }
    /// Файл могли изменить снаружи, пока окно было неактивно.
    fn check(&mut self) {
        let i = self.cur;
        if self.dlg.is_some() { return; }
        let t = &mut self.tabs[i];
        let (Some(p), Some(was)) = (t.path.clone(), t.time) else { return };
        let now = stamp(&p);
        if now.is_none() || now == Some(was) { return; }
        t.time = now;
        if !t.dirty() { self.dlg = Some(Dlg { ask: Ask::Changed(i), title: String::new(), text: String::new(), ed: Edit::default(), b: vec![] }); self.answer(1); }
        else { self.dlg = Some(Dlg { ask: Ask::Changed(i), title: "Файл изменён другой программой".into(), text: format!("{}\nЗагрузить его заново? Ваши несохранённые правки пропадут.", p.display()), ed: Edit::default(), b: vec![(1, "Загрузить"), (0, "Оставить мои правки")] }); }
    }
    fn act(&mut self, a: Act) {
        match a {
            Act::Tab(_) | Act::Text | Act::Bar | Act::Thumb | Act::HBar | Act::HThumb | Act::DEdit | Act::FEdit | Act::REdit => {}
            Act::Close(i) => self.close_tab(i), Act::New => self.new_tab(),
            Act::Left => self.tab_x = (self.tab_x - 160.0).max(0.0), Act::Right => self.tab_x += 160.0,
            Act::Menu(k) => self.menu(k),
            Act::Fmt(k @ 3..=5) => self.menu(k), Act::Fmt(k) => self.cmd(k),
            Act::Gear => { self.page = true; } Act::Back => self.page = false,
            Act::FNext => { self.search(false); } Act::FPrev => { self.search(true); } Act::FClose => self.find = None, Act::FMode => if let Some(f) = &mut self.find { f.rep ^= true; }, Act::FOpts => self.menu(6),
            Act::ROne => self.replace(false), Act::RAll => self.replace(true),
            Act::Dlg(b) => self.answer(b), Act::Go => self.cmd(30), Act::Zoom => self.cmd(42),
            Act::Set(k) => {
                match k { 0..=2 => { self.set.theme = k; self.retheme(); } 10 => self.ask_font(), 11 => self.cmd(44), 12 => self.set.tabs ^= true, 13 => self.set.resume ^= true, 14 => { self.set.spell ^= true; self.sp = self.set.spell.then(|| spell::Spell::start(self.h)); } _ => {} }
                self.set.save(&self.root);
            }
        }
    }
    fn retheme(&mut self) { fmenu::THEME.store(self.set.theme as u8, std::sync::atomic::Ordering::Relaxed); self.t = Theme::new(match self.set.theme { 1 => false, 2 => true, _ => system_dark() }); win::apply_theme(self.h, self.t.dark); }
    fn drag_text(&mut self, x: f32, y: f32) {
        let e = self.ed; let i = self.cur; let t = &self.tabs[i];
        let p = self.v.point(&t.buf, t.top, x - e.x + t.x, y - e.y);
        let t = &mut self.tabs[i];
        match self.clicks.1 { 2 => { let (a, b) = t.buf.word_at(p.min(t.buf.len())); let o = t.buf.word_at(self.clicks.2); if p < o.0 { t.anchor = o.1; t.cur = a; } else { t.anchor = o.0; t.cur = b.max(o.1); } }
            3 => { let k = t.buf.at(p); let o = t.buf.at(self.clicks.2); if k < o { t.anchor = t.buf.end(o); t.cur = t.buf.start(k); } else { t.anchor = t.buf.start(o); t.cur = t.buf.end(k); } } _ => t.cur = p }
        self.blink = true;
    }
    fn paint_text(&mut self, g: &mut Gfx, a: R, cx: &Ctx) {
        let (t, i) = (self.t, self.cur);
        g.fill(a, if t.dark { 0xFF272727 } else { 0xFFFFFFFF });
        let tw = (a.w - PAD * 2.0).max(40.0);
        self.v.setup(&self.set.face, self.set.zoom, self.set.wrap, tw, (a.h - 17.0).max(20.0), g.scale, self.tabs[i].md);
                // Плавная прокрутка: остаток пути убывает вместе с кадрами.
        let dt = self.clk.tick();
        if self.pend != 0.0 {
            let mut s = self.pend * (1.0 - (-dt * 20.0).exp());
            if self.pend.abs() < 0.6 { s = self.pend; }
            self.pend -= s;
            let t = &mut self.tabs[i]; let o = t.top; t.top = self.v.scroll(&t.buf, t.top, s);
            if t.top == o && s.abs() > 0.05 { self.pend = 0.0; }
            if self.pend != 0.0 { cx.redraw(); }
        }
        let tb = &self.tabs[i];
        if tb.top.i >= tb.buf.chunks() { self.tabs[i].top = self.v.last(&self.tabs[i].buf); }
        let tb = &self.tabs[i];
        // Верхний отступ уезжает вместе с текстом.
        let e = r(a.x + PAD, a.y + 4.0 + if tb.top.i == 0 { (12.8 - tb.top.y).max(0.0) } else { 0.0 }, tw, a.h - 17.0);
        self.ed = e;
        let (sa, sb) = tb.sel();
        let foc = cx.active && self.dlg.is_none() && self.find.as_ref().is_none_or(|f| !f.f.focus && !f.r.focus);
        let sc = if foc { t.accent_base } else { if t.dark { 0xFF4A4A4A } else { 0xFFC8C8C8 } };
        g.clip(a);
        let (mut k, mut y) = (tb.top.i, g.snap(e.y - tb.top.y));
        while y < a.bottom() && k < tb.buf.chunks() {
            let l = self.v.lay(&tb.buf, k);
            let (s, n) = (tb.buf.start(k), tb.buf.end(k));
            let x = e.x - tb.x;
            if sa < sb && sa < n && sb > s {
                for q in self.v.rects(&l, sa.saturating_sub(s), sb - s) { g.fill(r(x + q.x, y + q.y, q.w, q.h), alpha(sc, 0.85)); }
                if sb >= n && n > s + l.s.len() { let (px, py, ph) = self.v.pos(&tb.buf, k, s + l.s.len()); g.fill(r(x + px, y + py, self.v.cw * 0.6, ph), alpha(sc, 0.85)); }
            }
            self.v.draw(g, &l, x, y, t.text);
            if let Some(sp) = self.sp.as_mut().filter(|_| l.s.len() < 3000) {
                if let Some(b) = sp.line(l.key, &l.s) { for &(p, q) in b { if tb.cur > s + p && tb.cur <= s + q && tb.cur == tb.anchor && self.seen == tb.rev { continue; } for z in self.v.rects(&l, p, q) { wave(g, x + z.x, y + z.y + z.h - 2.0, z.w, t.dark); } } }
            }
            if foc && self.blink && tb.cur >= s && (tb.cur < n || (tb.cur == n && k + 1 == tb.buf.chunks())) { let (px, py, ph) = self.v.pos(&tb.buf, k, tb.cur); g.fill(r(g.snap(x + px), y + py, g.px1().max(1.0), ph), t.text); }
            y += self.v.height(&tb.buf, k); k += 1;
        }
        g.unclip();
        self.v.sweep();
        // Полосы прокрутки: тонкие, шире под мышью.
        let tot = self.v.total(&tb.buf);
        if tot > self.v.h + 1.0 {
            let hot = matches!(self.hot, Some(Act::Bar | Act::Thumb)) || self.down == Some(Act::Thumb);
            let tr = r(a.right() - 14.0, a.y + 2.0, 14.0, a.h - 4.0);
            let at = self.v.span(&tb.buf, tb.top.i) + if self.set.wrap { 0.0 } else { tb.top.y };
            let h = (tr.h * self.v.h / tot).max(24.0);
            let last = self.v.last(&tb.buf) == tb.top;
            let ty = if last { tr.bottom() - h } else { tr.y + (tr.h - h) * (at / (tot - self.v.h)).clamp(0.0, 1.0) };
            let bw = if hot { 6.0 } else { 2.0 };
            self.hits.push((tr, Act::Bar)); let th = r(tr.x, ty, 14.0, h); self.hits.push((th, Act::Thumb));
            g.round(r(a.right() - 3.0 - bw, ty, bw, h), bw / 2.0, t.ctl_strong);
        }
        if !self.set.wrap && self.v.widest > tw {
            let hot = matches!(self.hot, Some(Act::HBar | Act::HThumb)) || self.down == Some(Act::HThumb);
            let tr = r(a.x + 2.0, a.bottom() - 12.0, a.w - 18.0, 12.0);
            let full = self.v.widest + 40.0; let w = (tr.w * tw / full).max(24.0); let bw = if hot { 6.0 } else { 2.0 };
            let x = tr.x + (tr.w - w) * (tb.x / (full - tw)).clamp(0.0, 1.0);
            self.hits.push((tr, Act::HBar)); self.hits.push((r(x, tr.y, w, 12.0), Act::HThumb));
            g.round(r(x, a.bottom() - 3.0 - bw, w, bw), bw / 2.0, t.ctl_strong);
        }
    }
    fn btn(&mut self, g: &mut Gfx, a: R, act: Act, sub: bool) -> u32 { let t = self.t; let on = self.hot == Some(act); if on { g.round(a, 4.0, if self.down == Some(act) { t.press } else { t.hover }); } self.hits.push((a, act)); if sub { t.text2 } else { t.text } }
    fn icon(&mut self, g: &mut Gfx, a: R, act: Act, gl: u32, sz: f32) { let c = self.btn(g, a, act, false); g.glyph(gl, a, sz, c); }
    fn paint_tabs(&mut self, g: &mut Gfx) {
        let (t, dk) = (self.t, self.t.dark);
        g.image_icon(15.4, 15.6);
        let n = self.tabs.len();
        let names: Vec<(String, bool)> = self.tabs.iter_mut().map(|t| (t.name(), t.dirty())).collect();
        let ws: Vec<f32> = names.iter().map(|s| (g.tw(&s.0, var(12.0).w(600)) + 52.0).clamp(96.0, 240.0)).collect();
        let room = g.w - 3.0 * 46.0 - 44.0 - 40.0 - 48.0;
        let sum: f32 = ws.iter().sum();
        let k = (room / sum).min(1.0);
        let ws: Vec<f32> = ws.iter().map(|w| (w * k).max(80.0)).collect();
        let sum: f32 = ws.iter().sum();
        let over = sum > room + 1.0;
        let (x0, vis) = if over { (44.0 + 28.0, room - 56.0) } else { (44.0, room) };
        // Активная вкладка всегда видна.
        if self.tab_x.is_nan() || !over { let p: f32 = ws[..self.cur].iter().sum(); self.tab_x = if over { (p + ws[self.cur] - vis).max(0.0) } else { 0.0 }; }
        self.tab_x = self.tab_x.clamp(0.0, (sum - vis).max(0.0));
        let y = 10.4;
        let cv = r(x0, 0.0, vis.min(sum), STRIP);
        g.clip(r(cv.x - if over { 0.0 } else { 6.0 }, 0.0, cv.w + if over { 0.0 } else { 12.0 }, STRIP + 1.0));
        let mut x = x0 - self.tab_x;
        let bar = if dk { 0xFF2C2C2C } else { 0xFFFBFBFB };
        for i in 0..n {
            let a = r(x, y, ws[i], STRIP - y);
            let on = i == self.cur && !self.page || i == self.cur;
            let hv = matches!(self.hot, Some(Act::Tab(j) | Act::Close(j)) if j == i);
            if on { g.round(r(a.x, a.y, a.w, a.h + 10.0), 8.0, bar); } else if hv { g.round(r(a.x + 2.0, a.y, a.w - 4.0, a.h - 4.0), 6.0, t.hover); }
            else if i + 1 != self.cur && i + 1 < n { g.vline(a.right(), a.y + 7.0, 16.0, t.divider); }
            let c = if on { t.text } else { t.text2 };
            let cl = r(a.right() - 32.0, a.y + 3.0, 24.0, 24.0);
            g.clip(r(a.x + 12.0, a.y, a.w - 46.0, a.h));
            g.text(&names[i].0, r(a.x + 12.0, a.y, a.w - 46.0, a.h - 1.0), if on { var(12.0).w(600) } else { var(12.0) }, Al::L, c);
            g.unclip();
            if x + a.w > cv.x && x < cv.right() { self.hits.push((a.intersect(&r(cv.x, 0.0, cv.w, STRIP)), Act::Tab(i))); if cl.right() <= cv.right() + 1.0 { self.hits.push((cl, Act::Close(i))); } }
            if self.hot == Some(Act::Close(i)) { g.round(cl, 4.0, t.hover); g.glyph(0xE711, cl, 10.0, t.text); } else if names[i].1 { g.circle(cl.x + 12.0, cl.y + 12.0, 3.0, c); } else if on || hv { g.glyph(0xE711, cl, 10.0, c); }
            x += ws[i];
        }
        g.unclip();
        if over { self.icon(g, r(44.0, y + 2.0, 24.0, 26.0), Act::Left, 0xEDD9, 8.0); self.icon(g, r(cv.right() + 4.0, y + 2.0, 24.0, 26.0), Act::Right, 0xEDDA, 8.0); }
        let px = if over { cv.right() + 32.0 } else { x + 4.0 };
        self.icon(g, r(px, y + 1.0, 32.0, 26.0), Act::New, 0xE710, 12.0);
    }
    fn paint_bar(&mut self, g: &mut Gfx) {
        let t = self.t;
        let y = STRIP;
        g.fill(r(0.0, y, g.w, BAR), if t.dark { 0xFF2C2C2C } else { 0xFFFBFBFB });
        for (k, s, x, tx) in [(0u32, "Файл", 5.0, 14.4), (1, "Изменить", 65.0, 75.0), (2, "Просмотр", 157.0, 167.2)] { let w = (tx - x) * 2.0 + g.tw(s, var(14.0)); let a = r(x, y, w, BAR - 2.0); let c = self.btn(g, a, Act::Menu(k), false); g.text(s, a, var(14.0), Al::C, c); }
        let c0 = (g.w / 2.0).max(420.0);
        if c0 + 170.0 < g.w - 60.0 {
            let m = y + 14.8;
            for (k, gl, x, d) in [(3u32, 0u32, -147.0, 21.4), (4, 0xE8FD, -89.6, 20.8), (0x112, 0xE8DD, -36.0, 0.0), (0x113, 0xE8DB, -4.0, 0.0), (0x114, 0xEDE0, 28.8, 0.0), (0x115, 0xE71B, 60.8, 0.0), (5, 1, 96.0, 20.0), (0x120, 2, 149.6, 0.0)] {
                let x = c0 + x;
                let a = r(x - 15.0, y + 1.0, if d > 0.0 { d + 26.0 } else { 30.0 }, BAR - 4.0);
                let c = self.btn(g, a, Act::Fmt(k), false);
                match gl {
                    0 => g.text("H1", r(x - 15.0, a.y, 30.0, a.h - 1.0), var(14.0), Al::C, c),
                    1 => { let q = r(g.snap(x - 6.8), g.snap(m - 6.8), 13.6, 13.6); g.stroke(q, 2.5, c, 1.0); g.line(x, q.y, x, q.bottom(), c, 1.0); g.line(q.x, m, q.right(), m, c, 1.0); }
                    2 => { g.text("A", r(x - 9.0, m - 10.0, 12.0, 18.0), var(13.0), Al::L, c); g.text("b", r(x - 0.5, m - 8.0, 10.0, 18.0), var(12.0), Al::L, c); g.line(x - 6.5, m - 6.5, x + 6.5, m + 7.5, c, 1.0); }
                    _ => g.glyph(gl, r(x - 15.0, a.y, 30.0, a.h), 14.0, c),
                }
                if d > 0.0 { g.glyph(0xE70D, r(x + d - 6.0, a.y, 12.0, a.h), 8.0, c); }
            }
        }
        self.icon(g, r(g.w - 45.0, y + 1.0, 32.0, BAR - 4.0), Act::Gear, 0xE713, 16.0);
    }
    fn paint_status(&mut self, g: &mut Gfx) {
        let t = self.t;
        let y = g.h - STAT;
        g.fill(r(0.0, y, g.w, STAT), if t.dark { 0xFF2C2C2C } else { 0xFFF9F9F9 });
        g.hline(0.0, y, g.w, t.divider);
        let line = if t.dark { 0xFF3D3D3D } else { 0xFFE0E0E0 };
        let tb = &self.tabs[self.cur];
        let (l, c) = tb.buf.place(tb.cur);
        let f = var(12.0);
        let sel = if tb.anchor != tb.cur { let (a, b) = tb.sel(); let n = if b - a < 4 << 20 { tb.buf.text(a, b).chars().count() } else { b - a }; format!("{} из {}", num(n), num(tb.buf.chars)) } else { num(tb.buf.chars) };
        let s = [(22.0, format!("Строка {}, столбец {}", num(l + 1), num(c + 1))), (0.0, format!("{sel} {}", plural(tb.buf.chars))), (0.0, if tb.md { "Markdown".into() } else { "Обычный текст".into() })];
        let mut x = 22.0;
        for (i, (_, s)) in s.iter().enumerate() {
            let w = g.tw(s, f);
            let room = g.w - 400.0;
            if x + w > room && i > 0 { break; }
            if i == 0 { let a = r(x - 8.0, y + 3.0, w + 16.0, STAT - 6.0); self.hits.push((a, Act::Go)); }
            g.text(s, r(x, y, w + 4.0, STAT), f, Al::L, t.text2);
            let e = (x + w + 8.0).max([138.4, 346.0, 0.0][i]);
            if i < 2 { g.vline(e, y + 8.0, 16.0, line); }
            x = e + 9.0;
        }
        for (sx, tx, s) in [(380.0, 368.0, format!("{}%", self.set.zoom)), (312.0, 300.0, tb.eol.name().into()), (144.0, 132.0, tb.enc.name().into())] { g.vline(g.w - sx, y + 8.0, 16.0, line); g.text(&s, r(g.w - tx, y, tx, STAT), f, Al::L, t.text2); }
        self.hits.push((r(g.w - 376.0, y + 3.0, 60.0, STAT - 6.0), Act::Zoom));
    }
    fn paint_find(&mut self, g: &mut Gfx, top: f32, cx: &Ctx) {
        let Some(mut f) = self.find.take() else { return };
        let t = self.t;
        let w = (g.w - 40.0).min(560.0);
        let a = r(((g.w - w) / 2.0).round(), top + 6.0, w, if f.rep { 88.0 } else { 48.0 });
        g.shadow(a, 8.0, 12.0, 4.0, 0.28);
        g.round(a, 8.0, t.flyout); g.stroke(a, 8.0, t.card_stroke, g.px1());
        self.hits.push((a, Act::FEdit));
        self.icon(g, r(a.x + 8.0, a.y + 8.0, 28.0, 32.0), Act::FMode, if f.rep { 0xE70E } else { 0xE70D }, 10.0);
        let ew = w - 44.0 - 4.0 * 34.0 - 8.0;
        let field = |s: &mut App, g: &mut Gfx, q: R, e: &mut Edit, h: &str, act: Act| {
            g.round(q, 4.0, if e.focus { if t.dark { 0xFF1F1F1F } else { 0xFFFFFFFF } } else { t.ctl }); g.stroke(q, 4.0, t.ctl_stroke, g.px1());
            if e.focus { g.clip(r(q.x, q.bottom() - 2.0, q.w, 2.0)); g.round(q, 4.0, t.accent); g.unclip(); } else { g.hline(q.x + 3.0, q.bottom() - 1.0, q.w - 6.0, t.ctl_strong); }
            let foc = e.focus; e.focus = foc && cx.active;
            e.paint(g, q.inset(11.0, 0.0), var(14.0), t.text, h, t.text2, t.accent_base); e.focus = foc;
            s.hits.push((q, act));
        };
        field(self, g, r(a.x + 40.0, a.y + 8.0, ew, 32.0), &mut f.f, "Найти", Act::FEdit);
        let mut x = a.x + 40.0 + ew + 4.0;
        for (act, gl) in [(Act::FNext, 0xE74B), (Act::FPrev, 0xE74A), (Act::FOpts, 0xE9E9), (Act::FClose, 0xE711)] { self.icon(g, r(x, a.y + 8.0, 32.0, 32.0), act, gl, if gl == 0xE711 { 12.0 } else { 16.0 }); x += 34.0; }
        if f.rep {
            field(self, g, r(a.x + 40.0, a.y + 46.0, ew - 64.0, 32.0), &mut f.r, "Заменить", Act::REdit);
            for (x, bw, act, s) in [(a.x + 40.0 + ew - 58.0, 88.0, Act::ROne, "Заменить"), (a.x + 40.0 + ew + 36.0, 104.0, Act::RAll, "Заменить все")] { let q = r(x, a.y + 46.0, bw, 32.0); g.round(q, 4.0, if self.hot == Some(act) { t.ctl_hover } else { t.ctl }); g.stroke(q, 4.0, t.ctl_stroke, g.px1()); g.text(s, q, var(14.0), Al::C, t.text); self.hits.push((q, act)); }
        }
        self.find = Some(f);
    }
    fn paint_page(&mut self, g: &mut Gfx, top: f32) {
        let t = self.t;
        g.fill(r(0.0, 0.0, g.w, g.h), if t.dark { 0xFF202020 } else { 0xFFF3F3F3 });
        self.hits.clear();
        self.icon(g, r(8.0, 6.0, 32.0, 32.0), Act::Back, 0xE72B, 14.0);
        g.text("Параметры", r(56.0, top - 26.0, 400.0, 48.0), var(28.0).w(600), Al::L, t.text);
        let w = (g.w - 112.0).min(1000.0);
        let mut y = top + 34.0;
        let row = |s: &mut App, g: &mut Gfx, y: &mut f32, h: f32, gl: u32, a: &str, b: &str| { let q = r(56.0, *y, w, h); g.round(q, 4.0, t.card); g.stroke(q, 4.0, t.card_stroke, g.px1()); g.glyph(gl, r(q.x + 14.0, q.y, 24.0, 64.0), 18.0, t.text); if b.is_empty() { g.text(a, r(q.x + 56.0, q.y, w - 260.0, 64.0), var(14.0), Al::L, t.text); } else { g.text(a, r(q.x + 56.0, q.y + 12.0, w - 260.0, 20.0), var(14.0), Al::L, t.text); g.text(b, r(q.x + 56.0, q.y + 32.0, w - 260.0, 18.0), var(12.0), Al::L, t.text2); } *y += h + 4.0; let _ = s; q };
        let head = |g: &mut Gfx, y: &mut f32, s: &str| { g.text(s, r(56.0, *y + 8.0, 400.0, 24.0), var(14.0).w(600), Al::L, t.text); *y += 38.0; };
        head(g, &mut y, "Внешний вид");
        let q = row(self, g, &mut y, 64.0, 0xE790, "Тема приложения", "");
        for (i, s) in ["Светлая", "Темная", "Системная"].iter().enumerate() { let k = [1, 2, 0][i]; let a = r(q.right() - 330.0 + i as f32 * 106.0, q.y + 16.0, 102.0, 32.0); let on = self.set.theme == k; g.circle(a.x + 12.0, a.y + 16.0, 9.5, if on { t.accent } else { t.ctl_strong }); g.circle(a.x + 12.0, a.y + 16.0, if on { 5.0 } else { 8.5 }, if on { t.on_accent } else { if t.dark { 0xFF262626 } else { 0xFFF9F9F9 } }); g.text(s, r(a.x + 28.0, a.y, 76.0, 32.0), var(14.0), Al::L, t.text); self.hits.push((a, Act::Set(k))); }
        head(g, &mut y, "Форматирование текста");
        let f = self.set.face.clone();
        let q = row(self, g, &mut y, 120.0, 0xE8D2, "Шрифт", &format!("{}{}{}, {} пт", f.family, if f.bold { ", полужирный" } else { "" }, if f.italic { ", курсив" } else { "" }, f.pt));
        let b = r(q.right() - 132.0, q.y + 16.0, 116.0, 32.0); g.round(b, 4.0, if self.hot == Some(Act::Set(10)) { t.ctl_hover } else { t.ctl }); g.stroke(b, 4.0, t.ctl_stroke, g.px1()); g.text("Изменить", b, var(14.0), Al::C, t.text); self.hits.push((b, Act::Set(10)));
        g.clip(r(q.x + 8.0, q.y + 62.0, q.w - 16.0, 52.0)); self.v.setup(&f, 100, false, q.w - 112.0, 50.0, g.scale, false); let bf = buf::Buf::new("Съешь ещё этих мягких французских булок, да выпей чаю 123".into()); let l = self.v.lay(&bf, 0); self.v.draw(g, &l, q.x + 56.0, q.y + 66.0, t.text); g.unclip();
        let sw = |s: &mut App, g: &mut Gfx, q: R, on: bool, k: u32| { let a = r(q.right() - 56.0, q.y + 22.0, 40.0, 20.0); g.text(if on { "Вкл." } else { "Откл." }, r(a.x - 60.0, a.y, 48.0, 20.0), var(14.0), Al::R, t.text); if on { g.round(a, 10.0, t.accent); g.circle(a.x + 30.0, a.y + 10.0, 6.5, t.on_accent); } else { g.stroke(a, 10.0, t.ctl_strong, 1.0); g.circle(a.x + 10.0, a.y + 10.0, 6.0, t.ctl_strong); } s.hits.push((q, Act::Set(k))); };
        let q = row(self, g, &mut y, 64.0, 0xE751, "Перенос по словам", "Подгонять текст под размер окна"); let o = self.set.wrap; sw(self, g, q, o, 11);
        head(g, &mut y, "Открытие Блокнота");
        let q = row(self, g, &mut y, 64.0, 0xE8E5, "Открывать файлы в новой вкладке", "Иначе каждый файл откроется в своём окне"); let o = self.set.tabs; sw(self, g, q, o, 12);
        let q = row(self, g, &mut y, 64.0, 0xE81C, "Продолжать предыдущий сеанс", "Несохранённый текст возвращается в любом случае"); let o = self.set.resume; sw(self, g, q, o, 13);
        head(g, &mut y, "Орфография");
        let q = row(self, g, &mut y, 64.0, 0xF87B, "Проверка орфографии", ""); let o = self.set.spell; sw(self, g, q, o, 14);
    }
    fn paint_dlg(&mut self, g: &mut Gfx) {
        let Some(mut d) = self.dlg.take() else { return };
        let t = self.t;
        g.fill(r(0.0, 0.0, g.w, g.h), 0x4D000000);
        self.hits.clear(); self.hits.push((r(0.0, 0.0, g.w, g.h), Act::DEdit));
        let w = (g.w - 40.0).min(if d.b.len() > 2 { 460.0 } else { 380.0 });
        let th = g.para_h(&d.text, w - 48.0, var(14.0));
        let h = 24.0 + 36.0 + th + if d.ask == Ask::Goto { 44.0 } else { 0.0 } + 24.0 + 80.0;
        let a = r(((g.w - w) / 2.0).round(), ((g.h - h) / 2.0).round(), w, h);
        g.shadow(a, 8.0, 28.0, 10.0, 0.4);
        g.round(a, 8.0, if t.dark { 0xFF202020 } else { 0xFFF3F3F3 });
        g.layer(a, 8.0, 1.0); g.fill(r(a.x, a.y, a.w, h - 80.0), if t.dark { 0xFF2C2C2C } else { 0xFFFFFFFF }); g.end_layer();
        g.stroke(a, 8.0, t.card_stroke, g.px1());
        g.text(&d.title, r(a.x + 24.0, a.y + 20.0, w - 48.0, 28.0), var(20.0).w(600), Al::L, t.text);
        g.para(&d.text, a.x + 24.0, a.y + 60.0, w - 48.0, var(14.0), t.text);
        if d.ask == Ask::Goto { let q = r(a.x + 24.0, a.y + 66.0 + th, w - 48.0, 32.0); g.round(q, 4.0, t.ctl); g.clip(r(q.x, q.bottom() - 2.0, q.w, 2.0)); g.round(q, 4.0, t.accent); g.unclip(); d.ed.focus = true; d.ed.paint(g, q.inset(11.0, 0.0), var(14.0), t.text, "", t.text2, t.accent_base); }
        let n = d.b.len() as f32; let bw = (w - 48.0 - 8.0 * (n - 1.0).max(1.0)) / n.max(2.0);
        for (i, (k, s)) in d.b.iter().enumerate() {
            let q = r(a.right() - 24.0 - (n - i as f32) * (bw + 8.0) + 8.0, a.bottom() - 56.0, bw, 32.0);
            let hot = self.hot == Some(Act::Dlg(*k));
            if i == 0 { g.round(q, 4.0, if hot { alpha(t.accent, 0.9) } else { t.accent }); } else { g.round(q, 4.0, if hot { t.ctl_hover } else { t.ctl }); g.stroke(q, 4.0, t.ctl_stroke, g.px1()); }
            g.text(s, q, var(14.0), Al::C, if i == 0 { t.on_accent } else { t.text });
            self.hits.push((q, Act::Dlg(*k)));
        }
        self.dlg = Some(d);
    }
    fn key(&mut self, k: u32) {
        let (c, s, alt) = (ctrl(), shift(), unsafe { GetKeyState(VK_MENU.0 as i32) < 0 });
        let vk = VIRTUAL_KEY(k as u16);
        if let Some(d) = &mut self.dlg { match vk { VK_RETURN => { let b = d.b[0].0; self.answer(b); } VK_ESCAPE => { let b = if d.b.len() > 1 { 0 } else { 1 }; self.answer(b); } _ => { if d.ask == Ask::Goto { d.ed.key(k); } } } return; }
        if self.page { if vk == VK_ESCAPE || (alt && vk == VK_LEFT) { self.page = false; } if !c { return; } }
        // Команды работают и из поля поиска.
        let id = match (k as u8 as char, c, s, alt) {
            ('N', true, false, false) | ('T', true, false, false) => 1, ('N', true, true, false) => 2, ('O', true, false, false) => 3, ('S', true, false, false) => 4, ('S', true, true, false) => 5, ('S', true, false, true) => 6, ('P', true, false, false) => 8, ('W', true, false, false) => 9, ('W', true, true, false) => 10,
            ('F', true, false, false) => 26, ('H', true, false, false) => 29, ('G', true, false, false) => 30, ('E', true, false, false) => 25,
            ('B', true, false, false) => 0x112, ('I', true, false, false) => 0x113, ('K', true, false, false) => 0x115, _ => match vk { VK_F3 => if s { 28 } else { 27 }, VK_F5 => 32, VK_OEM_PLUS | VK_ADD if c => 40, VK_OEM_MINUS | VK_SUBTRACT if c => 41, VK_NUMPAD0 | VK_0 if c => 42, _ => 0 } };
        if id != 0 { self.page = false; self.cmd(id); return; }
        if alt && !c { match k as u8 { b'F' => self.menu(0), b'E' => self.menu(1), b'V' => self.menu(2), b'Z' => self.cmd(44), _ => {} } return; }
        let n = self.tabs.len();
        if c && vk == VK_TAB { self.go((self.cur + if s { n - 1 } else { 1 }) % n); return; }
        if c && (b'1'..=b'9').contains(&(k as u8)) { let i = (k as u8 - b'1') as usize; self.go(if i == 8 { n - 1 } else { i.min(n - 1) }); return; }
        if let Some(f) = self.find.as_mut().filter(|f| f.f.focus || f.r.focus) {
            match vk { VK_ESCAPE => self.find = None, VK_RETURN => { if f.on_r { self.replace(false); } else { self.search(s); } } VK_TAB => { f.on_r = f.rep && !f.on_r; f.f.focus = !f.on_r; f.r.focus = f.on_r; } _ => { if f.on_r { f.r.key(k); } else { f.f.key(k); } } }
            return;
        }
        let t = &self.tabs[self.cur];
        let (a, b) = t.sel();
        match vk {
            VK_ESCAPE => self.find = None,
            VK_LEFT => { let p = if c { t.buf.word_prev(t.cur) } else if a != b && !s { a } else { t.buf.prev(t.cur) }; self.goal = None; self.mv(p, s); }
            VK_RIGHT => { let p = if c { t.buf.word_next(t.cur) } else if a != b && !s { b } else { t.buf.next(t.cur) }; self.goal = None; self.mv(p, s); }
            VK_UP | VK_DOWN => { let d = if vk == VK_UP { -1.0 } else { 1.0 }; if c { self.pend += d * self.v.lh; } else { self.vert(d, s); } }
            VK_PRIOR | VK_NEXT => { let d = (self.v.h - self.v.lh).max(self.v.lh * 2.0); self.vert(if vk == VK_PRIOR { -d } else { d }, s); }
            VK_HOME => { let p = if c { 0 } else { self.edge(false) }; self.goal = None; self.mv(p, s); }
            VK_END => { let p = if c { t.buf.len() } else { self.edge(true) }; self.goal = None; self.mv(p, s); }
            VK_BACK => { let p = if c { t.buf.word_prev(t.cur) } else { t.buf.prev(t.cur) }; let q = t.cur; let t = self.tab(); if a != b { t.edit(a, b, ""); } else if p != q { t.erase(p, q); } self.seen = self.tab().rev; self.touched(); }
            VK_DELETE if s => self.cmd(21),
            VK_DELETE => { let p = if c { t.buf.word_next(t.cur) } else { t.buf.next(t.cur) }; let q = t.cur; let t = self.tab(); if a != b { t.edit(a, b, ""); } else if p != q { t.erase(q, p); } self.touched(); }
            VK_INSERT if s => self.cmd(23), VK_INSERT if c => self.cmd(22),
            _ if c && !alt => match k as u8 { b'A' => self.cmd(31), b'C' => self.cmd(22), b'X' => self.cmd(21), b'V' => self.cmd(23), b'Z' if s => self.cmd(19), b'Z' => self.cmd(20), b'Y' => self.cmd(19), _ => {} },
            _ => {}
        }
    }
}
thread_local!(static PSET: RefCell<Option<Rc<RefCell<print::Page>>>> = const { RefCell::new(None) });
fn name_of(i: &IShellItem) -> Option<PathBuf> { unsafe { let p = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?; let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s.map(PathBuf::from) } }
fn num(n: usize) -> String { let s = n.to_string(); let mut o = String::new(); for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { o.push('\u{A0}'); } o.push(c); } o }
fn plural(n: usize) -> &'static str { match (n % 10, n % 100) { (1, x) if x != 11 => "символ", (2..=4, x) if !(12..=14).contains(&x) => "символа", _ => "символов" } }
fn wave(g: &Gfx, x: f32, y: f32, w: f32, dark: bool) { let n = (w / 2.0).ceil() as i32; let p: Vec<(f32, f32)> = (0..=n).map(|i| (x + (i as f32 * 2.0).min(w), y + if i % 2 == 0 { 0.0 } else { 2.0 })).collect(); g.poly(&p, if dark { 0xFFFF6B6B } else { 0xFFD13438 }, 1.0, None, false); }
/// Значок в углу окна, нарисованный линиями: листок с голубой шапкой.
trait Icon { fn image_icon(&mut self, x: f32, y: f32); }
impl Icon for Gfx { fn image_icon(&mut self, x: f32, y: f32) { self.round(r(x + 1.0, y + 1.0, 14.0, 15.0), 2.0, 0xFFE9F3FA); self.round(r(x + 1.0, y + 1.0, 14.0, 5.0), 2.0, 0xFF35B2E8); self.fill(r(x + 1.0, y + 4.0, 14.0, 2.0), 0xFF35B2E8); for i in 0..3 { self.fill(r(x + 4.0, y + 8.0 + i as f32 * 2.4, if i == 2 { 5.0 } else { 8.0 }, 1.0), 0xFF7F96A8); } } }
impl win::App for App {
    fn paint(&mut self, g: &mut Gfx, cx: &Ctx) {
        self.hits.clear(); self.scale = g.scale;
        let t = self.t;
        let top = STRIP + BAR;
        if self.page { self.paint_page(g, top); } else {
            g.fill(r(0.0, 0.0, g.w, top), if t.dark { 0xFF202020 } else { 0xFFF0F0F0 });
            let bot = if self.set.status { STAT } else { 0.0 };
            let a = r(0.0, top, g.w, g.h - top - bot);
            self.hits.push((a, Act::Text));
            self.paint_text(g, a, cx);
            self.paint_tabs(g); self.paint_bar(g);
            if self.set.status { self.paint_status(g); }
            self.paint_find(g, top, cx);
        }
        if let Some((s, at)) = &self.note { if at.elapsed().as_millis() < 2500 { let s = s.clone(); let w = g.tw(&s, var(14.0)) + 32.0; let q = r((g.w - w) / 2.0, g.h - 84.0, w, 36.0); g.shadow(q, 6.0, 10.0, 3.0, 0.3); g.round(q, 6.0, t.flyout); g.stroke(q, 6.0, t.card_stroke, g.px1()); g.text(&s, q, var(14.0), Al::C, t.text); } }
        self.paint_dlg(g);
        caption_buttons(g, &t, cx, STRIP, true);
    }
    fn event(&mut self, e: Ev, cx: &Ctx) {
        let at = |s: &App, x, y| s.hits.iter().rev().find(|h| h.0.has(x, y)).map(|h| h.1);
        match e {
            Ev::Move(x, y) => {
                match self.down {
                    Some(Act::Text) => { self.drag = (y < self.ed.y || y > self.ed.bottom()).then_some((x, y)); if self.drag.is_some() { unsafe { SetTimer(Some(self.h), 2, 30, None); } } self.drag_text(x, y); cx.redraw(); }
                    Some(Act::Thumb) => { let a = self.ed; let i = self.cur; let tb = &self.tabs[i]; let tot = self.v.total(&tb.buf); let th = (a.h * self.v.h / tot).max(24.0); let k = ((y - self.grab - a.y) / (a.h - th)).clamp(0.0, 1.0); let p = if k >= 1.0 { self.v.last(&tb.buf) } else { self.v.seek(&tb.buf, k * (tot - self.v.h)) }; self.tabs[i].top = p; cx.redraw(); }
                    Some(Act::HThumb) => { let a = self.ed; let full = self.v.widest + 40.0; let w = (a.w * self.v.w / full).max(24.0); let k = ((x - self.grab - a.x) / (a.w - w)).clamp(0.0, 1.0); let m = full - self.v.w; self.tab().x = k * m; cx.redraw(); }
                    Some(Act::Tab(i)) => { if let Some(Act::Tab(j) | Act::Close(j)) = at(self, x, STRIP - 8.0) { if j != i && (x - self.grab).abs() > 20.0 { self.tabs.swap(i, j); self.cur = j; self.down = Some(Act::Tab(j)); self.grab = x; cx.redraw(); } } }
                    _ => { let h = at(self, x, y); if h != self.hot { self.hot = h; cx.redraw(); } }
                }
            }
            Ev::Leave => { if self.down.is_none() && self.hot.take().is_some() { cx.redraw(); } }
            Ev::Down(x, y, _) => {
                let a = at(self, x, y); self.down = a; cx.capture(true);
                if let Some(f) = &mut self.find { let (p, q) = (a == Some(Act::FEdit), a == Some(Act::REdit)); if a == Some(Act::Text) || p || q { f.f.focus = p; f.r.focus = q; f.on_r = q; } let b = self.hits.iter().rev().find(|h| h.0.has(x, y)).map(|h| h.0); if let (true, Some(b)) = (p || q, b) { let ap = (b.x + 11.0, shift()); let e = if q { &mut f.r } else { &mut f.f }; let dw = &mut self.v; let _ = dw; e.click(|s| measure(s), x - ap.0, ap.1); } }
                match a {
                    Some(Act::Tab(i)) => { self.grab = x; if i != self.cur { self.go(i); } }
                    Some(Act::Text) => {
                        let e = self.ed; let i = self.cur; let t = &self.tabs[i]; let p = self.v.point(&t.buf, t.top, x - e.x + t.x, y - e.y);
                        let n = Instant::now(); let near = (self.tx - x).abs() < 4.0 && (self.grab - y).abs() < 4.0;
                        self.clicks = (n, if near && (n - self.clicks.0).as_millis() < unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u128 { self.clicks.1 % 3 + 1 } else { 1 }, p);
                        self.tx = x; self.grab = y; self.goal = None; self.pend = 0.0;
                        let t = &mut self.tabs[i]; t.stop(); if !shift() { t.anchor = p; } t.cur = p; if self.clicks.1 > 1 { self.drag_text(x, y); }
                        self.blink = true;
                    }
                    Some(Act::Thumb) => self.grab = y - self.hits.iter().find(|h| h.1 == Act::Thumb).unwrap().0.y,
                    Some(Act::HThumb) => self.grab = x - self.hits.iter().find(|h| h.1 == Act::HThumb).unwrap().0.x,
                    Some(Act::Bar) => { let q = self.hits.iter().find(|h| h.1 == Act::Thumb).unwrap().0; self.pend += if y < q.y { -self.v.h } else { self.v.h }; }
                    Some(Act::HBar) => { let q = self.hits.iter().find(|h| h.1 == Act::HThumb).unwrap().0; let w = self.v.w; let m = self.v.widest + 40.0 - w; let t = self.tab(); t.x = (t.x + if x < q.x { -w } else { w }).clamp(0.0, m.max(0.0)); }
                    _ => {}
                }
                cx.redraw();
            }
            Ev::Up(x, y) => { cx.capture(false); self.drag = None; let d = self.down.take(); let h = at(self, x, y); if let Some(a) = d.filter(|d| Some(*d) == h) { self.act(a); } self.hot = h; cx.redraw(); }
            Ev::Middle(x, y) => if let Some(Act::Tab(i) | Act::Close(i)) = at(self, x, y) { self.close_tab(i); cx.redraw(); },
            Ev::RUp(x, y) => match at(self, x, y) {
                Some(Act::Text) => { let e = self.ed; let i = self.cur; let t = &self.tabs[i]; let p = self.v.point(&t.buf, t.top, x - e.x + t.x, y - e.y); let t = &mut self.tabs[i]; let (a, b) = t.sel(); if p < a || p > b || a == b { t.anchor = p; t.cur = p; } self.grab = x; self.tx = y; self.menu(7); cx.redraw(); }
                Some(Act::Tab(i) | Act::Close(i)) => { self.go(i); self.what = 0; self.m = Some(fmenu::popup(vec![mi(9, "Закрыть вкладку\tCtrl+W"), mi(0x800, "Закрыть другие вкладки").on(self.tabs.len() > 1), mi(0x801, "Закрыть вкладки справа").on(i + 1 < self.tabs.len())], x, y, false)); cx.redraw(); }
                _ => {}
            },
            Ev::Wheel(d) => {
                if self.dlg.is_some() || self.page { return; }
                if ctrl() { self.zoom(d.signum() as i32); self.set.save(&self.root); } else if shift() { let m = (self.v.widest + 40.0 - self.v.w).max(0.0); let t = self.tab(); t.x = (t.x - d * 60.0).clamp(0.0, m); }
                else { let mut n = 3u32; unsafe { let _ = SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some(&mut n as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); } self.pend -= d * if n > 100 { self.v.h } else { self.v.lh * n as f32 }; if !anim::enabled() { let i = self.cur; let t = &mut self.tabs[i]; t.top = self.v.scroll(&t.buf, t.top, self.pend); self.pend = 0.0; } }
                cx.redraw();
            }
            Ev::HWheel(d) => { if !self.set.wrap { let m = (self.v.widest + 40.0 - self.v.w).max(0.0); let t = self.tab(); t.x = (t.x + d * 60.0).clamp(0.0, m); cx.redraw(); } }
            Ev::Key(k) => { self.key(k); cx.redraw(); }
            Ev::Char(c) => {
                if let Some(d) = &mut self.dlg { if d.ask == Ask::Goto && c.is_ascii_digit() { d.ed.char(c); cx.redraw(); } return; }
                if self.page || (ctrl() && unsafe { GetKeyState(VK_MENU.0 as i32) >= 0 }) { return; }
                if let Some(f) = self.find.as_mut().filter(|f| f.f.focus || f.r.focus) { if f.on_r { f.r.char(c); } else { f.f.char(c); } cx.redraw(); return; }
                let c = if c == '\r' { '\n' } else { c };
                if c.is_control() && c != '\n' && c != '\t' { return; }
                let mut b = [0; 4]; self.tab().typed(c.encode_utf8(&mut b)); self.seen = self.tab().rev; self.touched(); cx.redraw();
            }
            Ev::Timer(1) => { self.blink ^= true; if cx.active && !self.page { cx.redraw(); } }
            Ev::Timer(2) => match self.drag { Some((x, y)) => { let d = if y < self.ed.y { y - self.ed.y } else { y - self.ed.bottom() }; let i = self.cur; let t = &mut self.tabs[i]; t.top = self.v.scroll(&t.buf, t.top, d.clamp(-90.0, 90.0)); self.drag_text(x, y); cx.redraw(); } None => unsafe { let _ = KillTimer(Some(self.h), 2); } },
            Ev::Timer(3) => { if self.tabs.iter().any(|t| t.kept != t.rev && t.dirty()) { let _ = keep(&self.dir, &mut self.tabs, self.cur); } }
            Ev::Timer(4) => { unsafe { let _ = KillTimer(Some(self.h), 4); } self.note = None; cx.redraw(); }
            Ev::Timer(5) => { unsafe { let _ = KillTimer(Some(self.h), 5); } self.check(); cx.redraw(); }
            Ev::User(2, _, _) => { if let Some(s) = &mut self.sp { s.pull(); } cx.redraw(); }
            Ev::Focus(on) => { self.blink = on; if on { unsafe { SetTimer(Some(self.h), 5, 150, None); } } else { let _ = keep(&self.dir, &mut self.tabs, self.cur); } cx.redraw(); }
            Ev::Theme => { if self.set.theme == 0 { self.retheme(); } cx.redraw(); }
            Ev::Files(v) => { for p in v { self.open(Path::new(&p)); } cx.redraw(); }
            Ev::Data(b) => { for p in String::from_utf8_lossy(&b).split('\n').filter(|s| !s.is_empty()) { if p == "/tab" { self.new_tab(); } else { self.open(Path::new(p)); } } cx.redraw(); }
            Ev::Modal(id) => {
                let o = std::mem::replace(&mut *self.out.borrow_mut(), Out::None);
                match (std::mem::take(&mut self.what), o) {
                    (0, _) => match id { 0x800 | 0x801 => { let keep_id = self.tabs[self.cur].id; let mut i = self.tabs.len(); while i > 0 { i -= 1; let c = self.tabs.iter().position(|t| t.id == keep_id).unwrap_or(0); if i != c && (id == 0x800 || i > c) { self.close_tab(i); if self.dlg.is_some() { break; } } } } _ => self.cmd(id) },
                    (_, Out::Files(v)) => for p in v { self.open(&p); },
                    (_, Out::Save(p, e)) => self.write(self.cur, &p, e, false),
                    (_, Out::Font(f)) => { self.set.face = f; self.set.save(&self.root); }
                    _ => self.after = After::Nothing,
                }
                cx.redraw();
            }
            _ => {}
        }
    }
    fn hit(&self, x: f32, y: f32, w: f32) -> Hit {
        if y >= STRIP { return Hit::Client; }
        let c = caption_hit(x, y, w, STRIP, true);
        if c == Hit::Caption && self.hits.iter().any(|h| h.0.has(x, y) && h.1 != Act::DEdit) { Hit::Client } else { c }
    }
    fn modal(&mut self) -> Option<Modal> { self.m.take() }
    fn theme(&self) -> Theme { self.t }
    fn min_size(&self) -> (f32, f32) { (420.0, 260.0) }
    fn cursor(&self) -> Option<PCWSTR> { Some(if matches!(self.hot, Some(Act::Text | Act::FEdit | Act::REdit)) || self.down == Some(Act::Text) { IDC_IBEAM } else { IDC_ARROW }) }
    fn close(&mut self, cx: &Ctx) -> bool {
        if let Err(e) = keep(&self.dir, &mut self.tabs, self.cur) {
            if self.tabs.iter().any(|t| t.dirty() && t.buf.len() > 0) { self.msg("Не удалось запомнить несохранённый текст", &format!("{e}\nСохраните файлы сами, иначе они пропадут.")); cx.redraw(); return false; }
        }
        unsafe {
            let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if GetWindowPlacement(self.h, &mut p).is_ok() { let r = p.rcNormalPosition; self.set.pos = Some((r.left, r.top, r.right - r.left, r.bottom - r.top, cx.max)); }
        }
        self.set.save(&self.root);
        true
    }
}
/// Ширина текста в поле поиска (Segoe UI Variable, 14).
fn measure(s: &str) -> f32 {
    use windows::Win32::Graphics::DirectWrite::*;
    thread_local!(static F: Option<(IDWriteFactory, IDWriteTextFormat)> = unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED).ok().and_then(|f| f.CreateTextFormat(wl!("Segoe UI Variable Text"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 14.0, wl!("ru-RU")).ok().map(|m| (f, m))) });
    F.with(|f| f.as_ref().and_then(|(f, m)| unsafe { let l = f.CreateTextLayout(&s.encode_utf16().collect::<Vec<_>>(), m, 1e5, 100.0).ok()?; let mut k = DWRITE_TEXT_METRICS::default(); l.GetMetrics(&mut k).ok()?; Some(k.widthIncludingTrailingWhitespace) }).unwrap_or(s.chars().count() as f32 * 7.5))
}
/// Аргументы из сырой командной строки: Блокнот принимает путь с пробелами и без кавычек,
/// а при подмене через IFEO первым идёт путь к настоящему notepad.exe.
fn args(line: &str) -> (Option<char>, Vec<String>) {
    let cut = |s: &str| -> (String, String) { let s = s.trim_start(); if let Some(q) = s.strip_prefix('"') { let (a, b) = q.split_once('"').unwrap_or((q, "")); (a.into(), b.trim().into()) } else { let (a, b) = s.split_once(' ').unwrap_or((s, "")); (a.into(), b.trim().into()) } };
    let (_, mut rest) = cut(line);
    let (a, b) = cut(&rest);
    let n = a.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
    if n == "notepad.exe" || n == "notepad" { rest = b; }
    let mut flag = None;
    loop { let (a, b) = cut(&rest); match a.to_lowercase().as_str() { "/p" => { flag = Some('p'); rest = b; } "/new" => { flag = Some('n'); rest = b; } "/a" | "/w" | "/.setup" => rest = b, _ => break } }
    if rest.is_empty() { return (flag, vec![]); }
    let whole = rest.trim_matches('"').to_string();
    if rest.starts_with('"') && rest.matches('"').count() > 2 { let mut v = vec![]; while !rest.is_empty() { let (a, b) = cut(&rest); if !a.is_empty() { v.push(a); } rest = b; } return (flag, v); }
    // Ни кавычек, ни такого файла: значит, это несколько путей или имя без расширения.
    if !Path::new(&whole).exists() { let t = format!("{whole}.txt"); if Path::new(&whole).extension().is_none() && Path::new(&t).exists() { return (flag, vec![t]); } }
    (flag, vec![whole])
}
fn main() {
    let line = unsafe { windows::Win32::System::Environment::GetCommandLineW().to_string().unwrap_or_default() };
    let (flag, files) = args(&line);
    let files: Vec<PathBuf> = files.iter().map(|f| std::path::absolute(f).unwrap_or(f.into())).collect();
    let root = root();
    let set = Set::load(&root);
    if flag == Some('p') { if let Some(Ok(mut t)) = files.first().map(|f| Tab::open(f)) { let n = t.name(); print::ask(HWND::default(), &n, t.buf.all(), &set.face, &Default::default()); } return; }
    // Свои окна ищем по папке данных: пробный запуск не должен попасть в настоящее окно.
    let class = if std::env::var_os("RUSTWIN_HOME").is_some() { "RustWinNotepadTest" } else { CLASS };
    let old = unsafe { FindWindowW(PCWSTR(w(class).as_ptr()), None) }.ok();
    if let (Some(h), false) = (old, flag == Some('n')) {
        if set.tabs || files.is_empty() {
            let s = if files.is_empty() { "/tab".into() } else { files.iter().map(|f| f.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n") };
            let d = windows::Win32::System::DataExchange::COPYDATASTRUCT { dwData: 1, cbData: s.len() as u32, lpData: s.as_ptr() as _ };
            unsafe {
                let mut p = 0; GetWindowThreadProcessId(h, Some(&mut p)); let _ = AllowSetForegroundWindow(p);
                if SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&d as *const _ as isize), SMTO_ABORTIFHUNG, 3000, None).0 != 0 { if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); } let _ = SetForegroundWindow(h); return; }
            }
        }
    }
    let _ = BOOL(0);
    let pos = set.pos.map(|p| if old.is_some() { (p.0 + 30, p.1 + 30, p.2, p.3, false) } else { p });
    let fresh = old.is_some();
    win::run(Opts { class, title: "Блокнот", size: (1140.0, 740.0), pos, icon: 1, resizable: true, caption_h: STRIP, kind: win::Frame::Normal }, |h| Box::new(App::new(h, root, set, fresh, files)));
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn command_lines() {
        let f = |s: &str| args(s);
        assert_eq!(f(r#""C:\a\RustNotepad.exe""#), (None, vec![]));
        assert_eq!(f(r#""C:\a\RustNotepad.exe" "C:\Windows\System32\notepad.exe" C:\мои файлы\a b.txt"#), (None, vec![r"C:\мои файлы\a b.txt".into()]));
        assert_eq!(f(r#"r.exe C:\Windows\notepad.exe /p "C:\x y.txt""#), (Some('p'), vec![r"C:\x y.txt".into()]));
        assert_eq!(f(r#"r.exe "C:\1.txt" "C:\2.txt""#).1.len(), 2); assert_eq!(f("r.exe /new").0, Some('n'));
    }
    #[test] fn numbers() { assert_eq!((num(2875).as_str(), num(12), num(1234567).as_str()), ("2\u{A0}875", "12".into(), "1\u{A0}234\u{A0}567")); }
}
