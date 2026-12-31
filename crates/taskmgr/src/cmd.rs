//! Команды: панель, контекстные меню, списки настроек, ответы на вопросы.
use crate::*;
use wingfx::menu::{mi, popup, sep, sub, Mi};

macro_rules! ids { ($s:expr; $($n:ident)*) => { ids!(@ $s, $($n)*); }; (@ $s:expr, $n:ident $($r:ident)*) => { pub const $n: u32 = $s; ids!(@ $s + 1, $($r)*); }; (@ $s:expr,) => {}; }
ids!(100; RUN END ECO TREE AFFIN DUMP LOC WEB PROPS GOTO_SVC GOTO_DET GOTO_PROC DEBUG RESTART VIEW GROUP EXPALL COLLALL COPY RESMON ENABLE DISABLE SVC_START SVC_STOP SVC_RESTART SVC_OPEN SVC_WEB USR_OFF USR_LOGOFF USR_MANAGE COLS KERN OVERALL LOGICAL HISTCLR ADMIN SWITCH TOGGLE MORE SUMMARY RESET_ALL MIN_USE HIDE_MIN TOP FULLNAME ALLHIST ASKECO SELECTCOLS DEL UNDO INFO RESCAN SHOWWIN VTOTAL DEFEND GOTO_NEW);
pub const PRIO0: u32 = 300; // +0..5
pub const THEME0: u32 = 320;
pub const START0: u32 = 330;
pub const SPEED0: u32 = 340;
pub const GOPERF0: u32 = 400;
pub const COL0: u32 = 500;

pub const THEMES: [&str; 3] = ["Использовать параметры системы", "Светлый", "Темный"];
pub const PAGES: [&str; 9] = ["Процессы", "Производительность", "Журнал приложений", "Автозагрузка приложений", "Пользователи", "Сведения", "Службы", "Параметры", "Недавно добавленное"];
pub const SPEEDS: [&str; 4] = ["Высокая", "Обычный", "Низкая", "Приостановлено"];

/// Кнопки панели текущей страницы: (команда, значок, подпись, доступна).
pub fn bar(a: &App) -> Vec<(u32, u32, &'static str, bool)> {
    let r = a.tabs[a.page].sel_row();
    let pr = r.is_some_and(|r| !r.pids.is_empty() && r.svc.is_none());
    let mut v = vec![(RUN, 0xEFDA, "Запустить новую задачу", true)];
    if a.page == P_NEW { return vec![(DEL, 0xE74D, "Удалить", item(a).is_some()), (UNDO, 0xE7A7, "Вернуть удалённое", true), (RESCAN, 0xE72C, "Обновить", a.scanning.is_none()), (SHOWWIN, 0, if a.show_win { "Скрыть компоненты Windows" } else { "Показать компоненты Windows" }, true)]; }
    match a.page {
        P_PROC => {
            v.push(if is_explorer(a) { (RESTART, 0xE777, "Перезапустить", pr) } else { (END, 0xE733, "Завершить задачу", pr) });
            v.push((ECO, 0xF1E8, "Режим эффективности", pr && r.is_some_and(|r| r.kind < 2 && r.depth > 0 || r.pids.len() == 1 && r.kind < 2)));
            v.push((VIEW, 0, "Вид", true));
        }
        P_PERF => { v.push((COPY, 0xE8C8, "Копировать", true)); v.push((RESMON, 0xEC48, "Монитор ресурсов", true)); }
        P_START => { let e = r.map(|r| &a.entries[r.idx]); v.push((ENABLE, 0xF78C, "Включить", e.is_some_and(|e| !e.on))); v.push((DISABLE, 0xE733, "Отключить", e.is_some_and(|e| e.on))); v.push((PROPS, 0xE90F, "Свойства", e.is_some_and(|e| e.file.is_some()))); }
        P_USERS => { let u = matches!(r.map(|r| r.key), Some(Key::User(_))); if pr { v.push((END, 0xE733, "Завершить задачу", true)); } else { v.push((USR_OFF, 0xF69B, "Отключить", u)); } v.push((USR_MANAGE, 0xE716, "Управление учетными записями пользователей", true)); }
        P_DET => { v.push(if is_explorer(a) { (RESTART, 0xE777, "Перезапустить", pr) } else { (END, 0xF140, "Завершить задачу", pr) }); }
        P_SVC => { let s = r.and_then(|r| r.svc).and_then(|i| a.snap.as_ref()?.svcs.get(i)).map_or(0, |s| s.state); v.push((SVC_START, 0xE768, "Запуск", s == 1)); v.push((SVC_STOP, 0xE71A, "Стоп", s == 4)); v.push((SVC_RESTART, 0xE777, "Перезапуск", s == 4)); v.push((SVC_OPEN, 0xE7C5, "Открыть службы", true)); }
        _ => {}
    }
    v
}
fn item(a: &App) -> Option<&recent::Item> { if a.page != P_NEW { return None; } a.tabs[P_NEW].sel_row().and_then(|r| a.recent.get(r.idx)) }
fn is_explorer(a: &App) -> bool { a.tabs[a.page].sel_row().and_then(|r| r.file.as_ref()).is_some_and(|f| f.path.to_lowercase().ends_with(r"windows\explorer.exe")) }

impl App {
    fn pids(&self) -> Vec<u32> { self.tabs[self.page].sel_row().map_or(vec![], |r| r.pids.clone()) }
    fn sel_name(&self) -> String { self.tabs[self.page].sel_row().map_or(String::new(), |r| r.name.clone()) }
    fn sel_path(&self) -> Option<String> {
        let r = self.tabs[self.page].sel_row()?;
        if self.page == P_NEW { return self.recent.get(r.idx).filter(|i| !i.missing).map(|i| i.path.clone()); }
        if self.page == P_START { return self.entries[r.idx].file.as_ref().map(|f| f.path.clone()); }
        r.file.as_ref().map(|f| f.path.clone()).or_else(|| { let p = *r.pids.first()?; self.snap.as_ref()?.procs.iter().find(|q| q.pid == p)?.st.file.as_ref().map(|f| f.path.clone()) })
    }
    fn proc_name(&self, pid: u32) -> String { self.snap.as_ref().and_then(|s| s.procs.iter().find(|p| p.pid == pid)).map_or(String::new(), |p| p.name.to_string()) }
    fn fail(&mut self, title: &str, e: String) { self.dlg = Some(failure(title, e)); }
    fn done(&mut self, title: &str, r: act::Res) { match r { Ok(()) => self.sh.wake(), Err(e) => self.fail(title, e) } }
    pub fn combo(&mut self, n: u8) {
        let (l, base, cur): (&[&str], u32, u32) = match n { 0 => (&THEMES, THEME0, self.cfg.theme), 1 => (&PAGES[..7], START0, self.cfg.start), _ => (&SPEEDS, SPEED0, self.cfg.speed) };
        if let Some(h) = self.hits.iter().find(|h| h.1 == Act::Combo(n)) { let q = h.0; self.modal = Some(popup(l.iter().enumerate().map(|(i, t)| mi(base + i as u32, t).radio(i as u32 == cur)).collect(), q.x, q.bottom() + 2.0, false)); }
    }
    fn anchor(&self, c: u32) -> (f32, f32) { self.hits.iter().find(|h| h.1 == Act::Cmd(c)).map_or(self.mouse, |h| (h.0.right(), h.0.bottom())) }
    pub fn context(&mut self, x: f32, y: f32) {
        if self.dlg.is_some() { return; }
        let hit = self.hits.iter().rev().find(|h| h.0.has(x, y)).map(|h| h.1);
        let m = match hit {
            Some(Act::Row(_) | Act::Exp(_)) => self.row_menu(),
            Some(Act::Head(_) | Act::Size(_)) => {
                let t = &self.tabs[self.page];
                if self.page == P_DET { vec![mi(SELECTCOLS, "Выбрать столбцы")] } else {
                    let mut v: Vec<Mi> = t.cols.iter().enumerate().map(|(i, c)| mi(COL0 + i as u32, table::head(c.c, self.page)).check(c.on).on(c.c != C::Name)).collect();
                    v.push(sep()); v.push(mi(SELECTCOLS, "Выбрать столбцы")); v
                }
            }
            Some(Act::Chart | Act::Side | Act::Perf(_)) => {
                let mut v = vec![];
                if self.psel.is_none_or(|k| k == perf::K::Cpu) && hit == Some(Act::Chart) {
                    v.push(sub("Изменить график на", vec![mi(OVERALL, "Общее использование").radio(!self.cfg.logical), mi(LOGICAL, "Логические процессоры").radio(self.cfg.logical)]));
                    v.push(mi(KERN, "Показать время ядра").check(self.cfg.kernel)); v.push(sep());
                }
                v.push(mi(SUMMARY, "Представление сводки графика").check(self.only));
                if let Some(s) = &self.snap { v.push(sub("Вид", perf::items(s).iter().enumerate().map(|(i, t)| mi(GOPERF0 + i as u32, &t.name).radio(Some(t.k) == self.psel || self.psel.is_none() && i == 0)).collect())); }
                v.push(sep()); v.push(mi(COPY, "Копировать"));
                v
            }
            _ => return,
        };
        if !m.is_empty() { self.modal = Some(popup(m, x, y, false)); }
    }
    fn row_menu(&self) -> Vec<Mi> {
        let t = &self.tabs[self.page];
        let Some(r) = t.sel_row() else { return vec![] };
        let path = self.sel_path().is_some();
        let tog = |v: &mut Vec<Mi>| if let Some(e) = r.exp { v.push(mi(TOGGLE, if e { "Свернуть" } else { "Развернуть" }).bold()); };
        let mut v = vec![];
        match (self.page, r.key) {
            (_, Key::Group(_)) => { tog(&mut v); v.push(mi(EXPALL, "Развернуть все")); v.push(mi(COLLALL, "Свернуть все")); }
            (P_SVC, _) | (_, Key::Svc(_)) => {
                let s = self.snap.as_ref().and_then(|s| s.svcs.get(r.svc?)).map_or((0, 0), |s| (s.state, s.pid));
                v = vec![mi(SVC_START, "Запустить").on(s.0 == 1), mi(SVC_STOP, "Остановить").on(s.0 == 4), mi(SVC_RESTART, "Перезапустить").on(s.0 == 4), sep(), mi(SVC_OPEN, "Открыть службы"), mi(SVC_WEB, "Поиск в Интернете"), mi(GOTO_DET, "Подробно").on(s.1 != 0)];
            }
            (P_START, _) => { let e = &self.entries[r.idx]; v = vec![mi(if e.on { DISABLE } else { ENABLE }, if e.on { "Отключить" } else { "Включить" }), sep(), mi(LOC, "Открыть расположение файла").on(path), mi(WEB, "Поиск в Интернете"), mi(PROPS, "Свойства").on(path)]; }
            (P_NEW, _) => v = vec![mi(INFO, "Подробнее").bold(), mi(DEL, "Удалить"), sep(), mi(DEFEND, "Проверить Защитником Windows").on(path && act::defender_exe().is_some()), mi(VTOTAL, "Проверить на VirusTotal").on(path), mi(WEB, "Поиск в Интернете"), sep(), mi(LOC, "Открыть расположение файла").on(path), mi(PROPS, "Свойства").on(path), mi(COPY, "Копировать")],
            (P_HIST, _) => v = vec![mi(WEB, "Поиск в Интернете"), mi(LOC, "Открыть расположение файла").on(path), mi(PROPS, "Свойства").on(path)],
            (_, Key::User(_)) => { tog(&mut v); v.extend([sep(), mi(USR_OFF, "Отключить"), mi(USR_LOGOFF, "Выйти"), sep(), mi(USR_MANAGE, "Управление учетными записями пользователей")]); }
            (_, Key::Win(_)) => v = vec![mi(SWITCH, "Переключиться").bold(), sep(), mi(END, "Снять задачу"), mi(GOTO_DET, "Подробно")],
            _ => {
                let one = r.pids.len() == 1;
                let sys = r.pids.first().is_some_and(|&p| p <= 4);
                tog(&mut v);
                if r.hwnd != 0 { v.push(mi(SWITCH, "Переключиться")); }
                v.push(if is_explorer(self) { mi(RESTART, "Перезапустить") } else { mi(END, "Снять задачу").on(!sys) });
                if self.page == P_DET || r.depth == 0 { v.push(mi(TREE, "Завершить дерево процессов").on(!sys)); }
                v.push(sep());
                v.push(mi(ECO, "Режим эффективности").check(r.st == St::Eco).on(!sys && one && r.kind < 2));
                if one {
                    let c = act::prio(r.pids[0]);
                    v.push(sub("Задать приоритет", act::PRIO.iter().enumerate().map(|(i, p)| mi(PRIO0 + i as u32, p.1).radio(p.0 == c)).collect()));
                    v.push(mi(AFFIN, "Задать сходство").on(!sys));
                }
                v.push(sep());
                if one { v.push(mi(DEBUG, "Отладка").on(!sys)); v.push(mi(DUMP, "Создать файл дампа памяти").on(!sys)); v.push(sep()); }
                v.push(mi(LOC, "Открыть расположение файла").on(path)); v.push(mi(WEB, "Поиск в Интернете")); v.push(mi(PROPS, "Свойства").on(path));
                if self.page == P_DET { v.push(mi(GOTO_PROC, "Перейти к процессам")); v.push(mi(GOTO_SVC, "Перейти к службам")); } else { v.push(mi(GOTO_DET, "Подробно")); }
                v.push(mi(GOTO_NEW, "Проверить и удалить").on(path && r.kind < 2));
            }
        }
        v
    }
    fn kill_all(&mut self, pids: &[u32]) {
        let mut err = None;
        for &p in pids { if let Err(e) = act::kill(p) { if err.is_none() { err = Some(e); } } }
        // Дочерние процессы могли уйти вместе с главным — это не ошибка.
        let alive = pids.iter().any(|&p| p > 4 && self.snap.as_ref().is_some_and(|s| s.procs.iter().any(|q| q.pid == p)) && act::prio(p) != 0);
        match err { Some(e) if alive => self.fail("Не удалось завершить процесс", format!("Не удалось завершить операцию.\n\n{e}")), _ => self.sh.wake() }
        self.used();
    }
    fn tree(&self, root: u32) -> Vec<u32> {
        let Some(s) = &self.snap else { return vec![] };
        let mut v = vec![root];
        let mut i = 0;
        while i < v.len() {
            let st = s.procs.iter().find(|p| p.pid == v[i]).map_or(0, |p| p.start);
            for p in &s.procs { if p.ppid == v[i] && p.start >= st && p.pid > 4 && !v.contains(&p.pid) { v.push(p.pid); } }
            i += 1;
        }
        v
    }
    fn svc(&mut self, op: act::SvcOp) {
        let Some(s) = self.tabs[self.page].sel_row().and_then(|r| r.svc).and_then(|i| self.snap.as_ref()?.svcs.get(i)) else { return };
        let n = s.name.clone();
        self.job(move || match act::service(&n, op) { Ok(()) => Done::Refresh, Err(e) => Done::Say(failure(&format!("Служба «{n}»"), e)) });
    }
    /// Перейти на другую страницу к строке процесса.
    fn goto(&mut self, page: usize) {
        let Some(pid) = self.pids().first().copied() else { return };
        self.search.set("");
        self.go(page);
        let key = match page {
            P_DET => Some(Key::Proc(pid)),
            P_SVC => self.snap.as_ref().and_then(|s| s.svcs.iter().position(|v| v.pid == pid)).map(|i| Key::Svc(i as u32)),
            _ => { let s = self.snap.as_ref().unwrap(); let rt = roots(s); s.procs.iter().position(|p| p.pid == pid).map(|i| Key::App(s.procs[rt[i]].pid)) }
        };
        let t = self.tab();
        t.sel = key;
        if let Some(i) = t.sel_idx() { t.reveal(i); }
    }
    pub fn command(&mut self, c: u32) {
        let pid = self.pids().first().copied().unwrap_or(0);
        match c {
            RUN => self.modal = Some(Box::new(|h| unsafe {
                let t = w("Создание задачи");
                let x = w("Введите имя программы, папки, документа или ресурса Интернета, которые требуется открыть.");
                nt::run_dialog(h, &t, &x);
                0
            })),
            END => {
                let v = self.pids();
                if v.is_empty() || self.tabs[self.page].sel_row().is_some_and(|r| r.svc.is_some() && self.page == P_SVC) { return; }
                if let Some(&p) = v.iter().find(|&&p| act::is_critical(p)) {
                    let mut d = Dlg::new(Kind::Kill(v.clone()), &format!("Вы хотите завершить системный процесс \"{}\"?", self.proc_name(p)), "Завершение этого процесса приведет к нестабильной работе Windows или завершению ее работы, что может вызвать потерю несохраненных данных. Вы действительно хотите продолжить?", "Завершить работу");
                    d.check = Some(("Не сохранять данные и завершить работу.".into(), false));
                    d.need_check = true;
                    self.dlg = Some(d);
                } else { self.kill_all(&v); }
            }
            TREE => { let mut v = vec![]; for p in self.pids() { for q in self.tree(p) { if !v.contains(&q) { v.push(q); } } } if !v.is_empty() { self.dlg = Some(Dlg::new(Kind::KillTree(v), &format!("Вы хотите завершить дерево процессов {}?", self.proc_name(pid)), "Если с этим деревом процессов связаны открытые программы или системные процессы, они будут закрыты и все несохраненные данные будут потеряны.", "Завершить дерево процессов")); } }
            RESTART => {
                for p in self.pids() { let _ = act::kill(p); }
                self.job(|| {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    unsafe { if FindWindowW(windows::core::w!("Shell_TrayWnd"), None).is_err() { let _ = std::process::Command::new("explorer.exe").spawn(); } }
                    Done::Refresh
                });
            }
            ECO => {
                let on = self.tabs[self.page].sel_row().is_some_and(|r| r.st != St::Eco);
                let v = self.pids();
                if on && self.cfg.ask_eco { let mut d = Dlg::new(Kind::Eco(v, on), &format!("Включить режим эффективности для \"{}\"?", self.sel_name()), "Режим эффективности снизит приоритет процесса и повысит энергоэффективность, но может привести к нестабильности некоторых процессов. Продолжить?", "Включить режим эффективности"); d.check = Some(("Больше не спрашивать".into(), false)); self.dlg = Some(d); }
                else { self.eco(&v, on); }
            }
            PRIO0..=305 => { let p = act::PRIO[(c - PRIO0) as usize]; self.dlg = Some(Dlg::new(Kind::Prio(self.pids(), p.0), &format!("Вы хотите изменить приоритет \"{}\"?", self.proc_name(pid)), "Изменение приоритета некоторых процессов может привести к нестабильности системы.", "Изменить приоритет")); }
            AFFIN => match act::affinity(pid) {
                Ok((m, s)) => {
                    let mut d = Dlg::new(Kind::Affin(pid), "Соответствие процессоров", &format!("Каким процессорам разрешено выполнять \"{}\"?", self.proc_name(pid)), "ОК");
                    let cpus: Vec<usize> = (0..usize::BITS as usize).filter(|i| s >> i & 1 != 0).collect();
                    d.items.push(("<Все процессоры>".into(), m == s));
                    d.items.extend(cpus.iter().map(|i| (format!("ЦП {i}"), m >> i & 1 != 0)));
                    self.dlg = Some(d);
                }
                Err(e) => self.fail("Не удается получить доступ или задать сходство процесса", e),
            },
            DUMP => {
                let n = self.proc_name(pid);
                let mut d = Dlg::msg("Сбор дампа памяти процесса", "Подождите, пока процесс записывается в файл…");
                d.kind = Kind::Busy; d.btns.clear();
                self.dlg = Some(d);
                self.job(move || Done::Say(match act::dump(pid, &n) {
                    Ok(p) => Dlg { btns: vec![("Открыть расположение файла".into(), B_OK), ("Скопировать путь".into(), B_COPY), ("Закрыть".into(), B_CANCEL)], ..Dlg::new(Kind::Dump(p.clone()), "Файл успешно создан.", &format!("Файл расположен в папке {p}"), "") },
                    Err(e) => failure("Не удалось создать файл дампа памяти", e),
                }));
            }
            DEBUG => {
                let k = wingfx::reg::Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\AeDebug").and_then(|k| k.str("Debugger")).filter(|d| !d.is_empty());
                match k { Some(d) => { let exe = startup::exe_of(&d); let r = act::shell("open", &exe, &format!("-p {pid}")); self.done("Не удается подключить отладчик", r); } None => self.fail("Не удается подключить отладчик", "В системе не установлен отладчик.".into()) }
            }
            LOC => if let Some(p) = self.sel_path() { let r = act::locate(&p); self.done("Не удается открыть папку", r); self.used(); },
            WEB => { let mut q = self.sel_name(); if self.page != P_START { if let Some(p) = self.sel_path() { q = format!("{} {q}", p.rsplit('\\').next().unwrap_or("")); } } let _ = act::web(q.trim()); self.used(); }
            SVC_WEB => if let Some(n) = self.tabs[self.page].sel_row().and_then(|r| r.svc).and_then(|i| self.snap.as_ref()?.svcs.get(i)).map(|s| format!("{} {}", s.name, s.display)) { let _ = act::web(&n); },
            PROPS => if let Some(p) = self.sel_path() { let r = act::shell("properties", &p, ""); self.done("Свойства недоступны", r); },
            GOTO_NEW => if let Some(p) = self.sel_path() { self.search.set(""); self.pick = Some((0, p)); if !self.recent.iter().any(|i| Some(&i.path) == self.pick.as_ref().map(|p| &p.1)) { self.recent_ok = false; } self.go(P_NEW); },
            DEL => self.ask_remove(),
            INFO => if let Some(i) = item(self) {
                let mut s = format!("{}, {}\n", i.kind.text(), i.state().to_lowercase());
                for (a, b) in [("Файл", i.path.clone()), ("Команда", if i.cmd.trim_matches('"') == i.path { String::new() } else { i.cmd.clone() }), ("Кем подписано", i.signer()), ("Добавлено", recent::date(i.added)), ("Имя в системе", match &i.origin { recent::Origin::Service { name, .. } => name.clone(), recent::Origin::Task(t) => t.clone(), _ => String::new() })] { if !b.is_empty() { s += &format!("\n{a}: {}", b.chars().take(400).collect::<String>()); } }
                if !i.why.is_empty() { s += &format!("\n\nПоказалось подозрительным: {}. Это повод проверить, а не приговор.", i.why.join("; ")); } else if !i.notes.is_empty() { s += &format!("\n\nОбратите внимание: {}.", i.notes.join("; ")); }
                self.dlg = Some(Dlg { btns: vec![("Удалить".into(), B_OK), ("Закрыть".into(), B_CANCEL)], ..Dlg::new(Kind::Info, &i.name, &s, "") });
            },
            UNDO => {
                let v = quar::list();
                if v.is_empty() { self.dlg = Some(Dlg::msg("Возвращать нечего", "Здесь появится всё, что вы удалите на этой странице.")); return; }
                let mut d = Dlg::new(Kind::Restore(v.clone()), "Вернуть удалённое", "Отметьте, что вернуть на место.", "Вернуть");
                d.btns.insert(1, ("Стереть навсегда".into(), B_PURGE));
                d.items = v.iter().map(|p| (p.text(), v.len() == 1)).collect();
                self.dlg = Some(d);
            }
            RESCAN => { self.said.clear(); self.scan_recent(); }
            SHOWWIN => { self.show_win = !self.show_win; self.rebuild(); }
            // Уходит только контрольная сумма файла, сам файл остаётся на компьютере.
            VTOTAL => if let Some(p) = self.sel_path() { self.job(move || match sign::sha256(&p).ok_or("Файл не читается.".to_string()).and_then(|h| act::shell("open", &format!("https://www.virustotal.com/gui/file/{h}"), "")) { Ok(()) => Done::Refresh, Err(e) => Done::Say(failure("VirusTotal", e)) }); },
            DEFEND => if let Some(p) = self.sel_path() {
                self.busy("Проверка Защитником Windows", &p);
                self.job(move || Done::Say(match act::defender(&p) {
                    Ok(true) => Dlg::msg("Угроз не найдено", &format!("{p}\n\nЗащитник Windows ничего не нашёл. Совсем новые вирусы он может ещё не знать.")),
                    Ok(false) => Dlg::msg("Найдена угроза", &format!("{p}\n\nЗащитник Windows считает файл опасным. Он не тронут — уберите его кнопкой «Удалить».")),
                    Err(e) => Dlg::msg("Проверка не удалась", &e),
                }));
            },
            GOTO_DET => self.goto(P_DET), GOTO_SVC => self.goto(P_SVC), GOTO_PROC => self.goto(P_PROC),
            SWITCH => if let Some(r) = self.tabs[self.page].sel_row() { act::switch_to(r.hwnd); self.used(); },
            TOGGLE => if let Some(i) = self.tabs[self.page].sel_idx() { self.toggle(i); },
            VIEW => { let (x, y) = self.anchor(VIEW); self.modal = Some(popup(vec![mi(GROUP, "Группировать по типу").check(self.cfg.group), sep(), mi(EXPALL, "Развернуть все"), mi(COLLALL, "Свернуть все")], x, y + 4.0, true)); }
            MORE => { let (x, y) = self.anchor(MORE); let v = self.over.iter().map(|o| if o.0 == VIEW { sub("Вид", vec![mi(GROUP, "Группировать по типу").check(self.cfg.group), sep(), mi(EXPALL, "Развернуть все"), mi(COLLALL, "Свернуть все")]) } else { mi(o.0, o.1).on(o.2) }).collect(); self.modal = Some(popup(v, x, y + 4.0, true)); }
            GROUP => { self.cfg.group = !self.cfg.group; self.persist(); self.rebuild(); }
            EXPALL => { let k: Vec<Key> = self.snap.as_ref().map_or(vec![], |s| s.procs.iter().map(|p| Key::App(p.pid)).collect()); let t = self.tab(); t.exp.retain(|k| !matches!(k, Key::Group(_))); t.exp.extend(k); self.rebuild(); }
            COLLALL => { self.tab().exp.clear(); self.rebuild(); }
            COPY => {
                let t = if self.page == P_PERF { self.snap.as_ref().map(|s| perf::copy(self.psel.unwrap_or(perf::K::Cpu), s, self.sh.hw.get())) } else { let t = &self.tabs[self.page]; t.sel_row().map(|r| t.cols.iter().filter(|c| c.on).map(|c| view::cell(self, r, c.c)).collect::<Vec<_>>().join("\t")) };
                if let Some(t) = t { wingfx::edit::clip_set(&t); }
            }
            RESMON => { let r = act::shell("open", "resmon.exe", ""); self.done("Монитор ресурсов", r); }
            ENABLE | DISABLE => if let Some(e) = self.tabs[P_START].sel_row().map(|r| self.entries[r.idx].clone()) { let r = startup::toggle(&e, c == ENABLE); match r { Ok(()) => self.scan_startup(), Err(x) => self.fail("Не удалось изменить автозагрузку", x) } },
            SVC_START => self.svc(act::SvcOp::Start), SVC_STOP => self.svc(act::SvcOp::Stop), SVC_RESTART => self.svc(act::SvcOp::Restart),
            SVC_OPEN => { let r = act::shell("open", "services.msc", ""); self.done("Службы", r); }
            USR_OFF => if let Some(Key::User(id)) = self.tabs[self.page].sel { let r = act::session(id, false); self.done("Не удалось отключить пользователя", r); },
            USR_LOGOFF => if let Some(Key::User(id)) = self.tabs[self.page].sel { self.dlg = Some(Dlg::new(Kind::LogOff(id), "Вы хотите выполнить выход пользователя из системы?", "Несохраненные данные пользователя могут быть потеряны.", "Выйти из системы")); },
            USR_MANAGE => { let r = act::shell("open", "netplwiz.exe", ""); self.done("Учетные записи", r); }
            SELECTCOLS | COLS => { let p = self.page; let mut d = Dlg::new(Kind::Cols(p), "Выбор столбцов", "Выберите столбцы, которые будут отображаться в таблице.", "ОК"); d.items = self.tabs[p].cols.iter().map(|c| (table::head(c.c, p).into(), c.on)).collect(); self.dlg = Some(d); }
            COL0..=599 => { let t = self.tab(); if let Some(q) = t.cols.get_mut((c - COL0) as usize) { q.on = !q.on; } self.persist(); }
            KERN => { self.cfg.kernel = !self.cfg.kernel; self.persist(); }
            OVERALL | LOGICAL => { self.cfg.logical = c == LOGICAL; self.persist(); }
            SUMMARY => self.only = !self.only,
            GOPERF0..=499 => if let Some(k) = self.snap.as_ref().and_then(|s| perf::items(s).get((c - GOPERF0) as usize).map(|i| i.k)) { self.psel = Some(k); },
            HISTCLR => { self.usage.clear(); self.rebuild(); }
            THEME0..=322 => { self.cfg.theme = c - THEME0; self.retheme(); win::apply_theme(self.hwnd, self.th.dark); self.persist(); }
            START0..=336 => { self.cfg.start = c - START0; self.persist(); }
            SPEED0..=343 => { self.cfg.speed = c - SPEED0; self.sh.period.store(self.cfg.period(), Relaxed); self.sh.wake(); self.persist(); }
            TOP => { self.cfg.top = !self.cfg.top; self.topmost(); self.persist(); }
            MIN_USE => { self.cfg.min_use = !self.cfg.min_use; self.persist(); }
            HIDE_MIN => { self.cfg.hide_min = !self.cfg.hide_min; self.persist(); }
            FULLNAME => { self.cfg.full_name = !self.cfg.full_name; self.persist(); }
            ALLHIST => { self.cfg.all_hist = !self.cfg.all_hist; self.persist(); }
            ASKECO => { self.cfg.ask_eco = !self.cfg.ask_eco; self.persist(); }
            RESET_ALL => self.dlg = Some(Dlg::new(Kind::Reset, "Восстановить все параметры по умолчанию?", "Это действие приведет к сбросу всех параметров до значений по умолчанию. Продолжить?", "Сбросить")),
            ADMIN => self.admin(),
            _ => {}
        }
    }
    fn eco(&mut self, v: &[u32], on: bool) { let r = v.iter().map(|&p| act::set_eco(p, on)).fold(Ok(()), |a, b| a.and(b)); self.done("Не удалось включить режим эффективности", r); }
    fn admin(&mut self) { let a = if self.page == P_NEW { item(self).map_or("/new".into(), |i| format!("/new /sel={}", i.id())) } else { String::new() }; match act::relaunch_admin(&a) { Ok(()) => unsafe { let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }, Err(e) => self.dlg = Some(Dlg::msg("Запуск от имени администратора", &e)) } }
    fn busy(&mut self, t: &str, s: &str) { let mut d = Dlg::msg(t, s); d.kind = Kind::Busy; d.btns.clear(); self.dlg = Some(d); }
    fn ask_remove(&mut self) {
        let Some(i) = item(self).cloned() else { return };
        if let recent::Origin::Uninstall(c, m) = &i.origin {
            self.dlg = Some(Dlg::new(Kind::Uninst(c.clone(), *m), &format!("Удалить «{}»?", i.name), "Откроется собственная программа удаления. Вернуть отсюда потом не получится — только установить заново.", "Удалить"));
            return;
        }
        let procs: Vec<(u32, String)> = self.snap.as_ref().map_or(vec![], |s| s.procs.iter().filter_map(|p| Some((p.pid, p.st.file.as_ref()?.path.clone()))).collect());
        let v = match quar::plan(&i, &self.recent, &procs) { Ok(v) => v, Err(e) => { self.dlg = Some(Dlg::msg(&format!("«{}» не удаляется", i.name), &e)); return; } };
        let title = format!("Удалить «{}»?", i.name);
        if !elevated() && v.iter().any(|s| s.2 && s.0.admin()) {
            self.dlg = Some(Dlg { btns: vec![("От имени администратора".into(), B_ADMIN), ("Отмена".into(), B_CANCEL)], ..Dlg::new(Kind::Msg, &title, "Для этого нужны права администратора. Диспетчер задач перезапустится с ними и откроет эту же строку — нажмите «Удалить» ещё раз.", "") });
            return;
        }
        let mut s = "Отмеченное будет убрано. Передумаете — «Вернуть удалённое».".to_string();
        if i.kind == recent::Kind::Process && i.sig.trust == sign::Trust::Signed { s += " Похоже, это часть установленной программы: чище удалить её целиком, найдя в этом же списке."; }
        let mut d = Dlg::new(Kind::Remove(i.name.clone(), v.iter().map(|x| x.0.clone()).collect()), &title, &s, "Удалить");
        d.items = v.into_iter().map(|x| (x.1, x.2)).collect();
        self.dlg = Some(d);
    }
    pub fn dlg_item(&mut self, i: usize) {
        let Some(d) = &mut self.dlg else { return };
        match d.kind {
            Kind::Affin(_) => { d.items[i].1 = !d.items[i].1; if i == 0 { let v = d.items[0].1; for x in &mut d.items { x.1 = v; } } else { d.items[0].1 = d.items[1..].iter().all(|x| x.1); } }
            Kind::Cols(p) if self.tabs[p].cols[i].c == C::Name => {}
            _ => d.items[i].1 = !d.items[i].1,
        }
    }
    pub fn dlg_done(&mut self, b: u32) {
        let Some(d) = self.dlg.take() else { return };
        match b { B_CANCEL => return, B_ADMIN => return self.admin(), B_PURGE => {
            if let Kind::Restore(v) = d.kind {
                let v: Vec<_> = v.into_iter().zip(&d.items).filter(|x| x.1 .1).map(|x| x.0).collect();
                let l: Vec<String> = v.iter().map(|p| p.title.clone()).collect();
                let mut q = Dlg::new(Kind::Purge(v), "Стереть навсегда?", &format!("{}\n\nВернуть это будет уже нельзя.", l.join("\n")), "Стереть");
                q.btns.reverse();
                self.dlg = Some(q);
            }
            return;
        } B_COPY => { if let Kind::Dump(p) = &d.kind { wingfx::edit::clip_set(p); } return; } _ => {} }
        let ck = d.check.as_ref().is_some_and(|c| c.1);
        match d.kind {
            Kind::Kill(v) | Kind::KillTree(v) => self.kill_all(&v),
            Kind::Eco(v, on) => { if ck { self.cfg.ask_eco = false; self.persist(); } self.eco(&v, on); }
            Kind::Prio(v, c) => { let r = v.iter().map(|&p| act::set_prio(p, c)).fold(Ok(()), |a, b| a.and(b)); self.done("Не удается изменить приоритет", r); }
            Kind::Affin(p) => {
                let Ok((_, s)) = act::affinity(p) else { return };
                let m = (0..usize::BITS as usize).filter(|i| s >> i & 1 != 0).zip(&d.items[1..]).filter(|x| x.1 .1).fold(0usize, |a, x| a | 1 << x.0);
                let r = act::set_affinity(p, m);
                self.done("Не удается задать сходство процесса", r);
            }
            Kind::Cols(p) => { for (c, i) in self.tabs[p].cols.iter_mut().zip(&d.items) { c.on = i.1; } self.persist(); }
            Kind::Reset => {
                let pos = self.cfg.pos;
                self.cfg = Cfg { pos, ..Default::default() };
                for p in 0..9 { self.tabs[p].cols = defaults(p); }
                self.retheme(); win::apply_theme(self.hwnd, self.th.dark); self.topmost();
                self.sh.period.store(self.cfg.period(), Relaxed); self.sh.wake(); self.persist();
            }
            Kind::Info => self.ask_remove(),
            Kind::Remove(n, v) => {
                let v: Vec<quar::Step> = v.into_iter().zip(&d.items).filter(|x| x.1 .1).map(|x| x.0).collect();
                self.busy("Удаление", &n);
                self.job(move || { let r = quar::remove(&quar::base(), &n, v); Done::Removed(n, r) });
            }
            Kind::Uninst(c, machine) => {
                // Команду из раздела пользователя могла подменить любая его программа: с правами администратора её не запускаем.
                let r = if elevated() && !machine { act::shell("open", "ms-settings:appsfeatures", "") } else { let (x, a) = split(&c); act::shell("open", &x, &a) };
                self.done("Не удалось начать удаление", r);
            }
            Kind::Restore(v) => {
                let v: Vec<_> = v.into_iter().zip(&d.items).filter(|x| x.1 .1).map(|x| x.0).collect();
                self.busy("Возвращаю на место", "");
                self.job(move || { let mut r = quar::Report::default(); for p in &v { let x = quar::restore(p); r.done += x.done; r.errs.extend(x.errs); } Done::Restored(r) });
            }
            Kind::Purge(v) => { let e: Vec<String> = v.iter().filter_map(|p| quar::purge(p).err().map(|e| format!("«{}»: {e}", p.title))).collect(); if !e.is_empty() { self.fail("Стёрто не всё", e.join("\n")); } }
            Kind::Dump(p) => { let _ = act::locate(&p); }
            Kind::LogOff(id) => { let r = act::session(id, true); self.done("Не удалось выполнить выход", r); }
            _ => {}
        }
    }
}
/// Команда удаления: программа и её параметры.
fn split(c: &str) -> (String, String) {
    let c = startup::expand(c.trim());
    let x = startup::exe_of(&c);
    let a = if c.starts_with('"') { c.get(x.len() + 2..) } else { c.get(x.len()..) }.unwrap_or("").trim().to_string();
    (x, a)
}
pub fn failure(title: &str, e: String) -> Dlg {
    let mut d = Dlg::msg(title, &e);
    if !elevated() { d.btns.insert(0, ("От имени администратора".into(), B_ADMIN)); }
    d
}
