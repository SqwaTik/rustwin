//! Вся отрисовка окна.
use crate::cmd::*;
use crate::*;

pub const TITLE: f32 = 51.2;
pub const SIDE_W: f32 = 232.0;
const BAR: f32 = 49.6;
pub const GUT: f32 = 17.0;
const MORE_W: f32 = 38.0;
/// Подписи меню шире этого переносятся на вторую строку.
const NAV_TEXT: f32 = 150.0;
const NAV: [u32; 9] = [0xECAA, 0xE9D9, 0xE81C, 0xEC4A, 0xE716, 0xE8FD, 0xEA86, 0xE713, 0xEA18];
pub fn nav_w(a: &App) -> f32 { if a.cfg.nav { 240.0 } else { 48.0 } }

pub fn paint(a: &mut App, g: &mut Gfx, cx: &Ctx) {
    if a.icons_id != g.id { a.icons_id = g.id; a.icons.clear(); a.app_bmp = a.app_icon.as_ref().and_then(|p| g.bitmap(32, 32, p)); }
    a.hits.clear();
    let t = a.th;
    let tc = if cx.active { t.text } else { t.text_dis };
    if !cx.active { g.fill(r(0.0, 0.0, g.w, g.h), t.solid); }
    if let Some(b) = &a.app_bmp { g.image(b, r(16.0, 17.0, 16.0, 16.0), 1.0); }
    let tw = g.tw("Диспетчер задач", ui(12.0));
    g.text("Диспетчер задач", r(56.0, 0.0, tw + 2.0, TITLE), ui(12.0), Al::L, tc);
    // Поиск: по центру окна, но не поверх заголовка и системных кнопок.
    let left = (56.0 + tw + 24.0).max(if a.cfg.nav { 248.0 } else { 0.0 });
    let sw = 468.0f32.min(g.w - left - 138.0 - 120.0).max(0.0);
    let sx = ((g.w - sw) / 2.0).clamp(left, (g.w - 138.0 - 120.0 - sw).max(left));
    a.search_r = r(sx, 8.0, sw, 32.0);
    if sw > 60.0 { search(a, g, &t); } else { a.search_r = R::default(); }
    caption_buttons(g, &t, cx, TITLE, true);

    let nw = if a.only || a.side_only { 0.0 } else { nav(a, g, &t); nav_w(a) };
    let card = r(nw, TITLE, g.w - nw, g.h - TITLE);
    let big = r(card.x, card.y, card.w + 20.0, card.h + 20.0);
    g.round(big, 8.0, t.layer);
    g.stroke(big, 8.0, if t.dark { 0x19000000 } else { 0x0F000000 }, g.px1());
    let body = if a.only || a.side_only { card } else { command_bar(a, g, &t, r(card.x, card.y, card.w, BAR)); r(card.x, card.y + BAR, card.w, card.h - BAR) };
    match a.page {
        P_PERF => perf_page(a, g, &t, body),
        P_SET => settings(a, g, &t, body),
        P_HIST | P_START | P_NEW => {
            let y = body.y;
            if a.page == P_HIST {
                g.text(&format!("Использование ресурсов с {} (только пока открыт диспетчер задач).", a.usage.since), r(body.x + 16.0, y, body.w - 32.0, 20.0), ui(12.0), Al::L, t.text2);
                let l = "Удалить журнал использования";
                let q = r(body.x + 16.0, y + 20.0, g.tw(l, ui(12.0)), 20.0);
                g.text(l, r(q.x, q.y, q.w + 2.0, q.h), ui(12.0), Al::L, alpha(t.accent, if a.hot == Some(Act::Cmd(HISTCLR)) { 0.8 } else { 1.0 }));
                a.hits.push((q, Act::Cmd(HISTCLR)));
            } else if a.page == P_NEW {
                let s = recent_line(a);
                g.text(&s, r(body.x + 16.0, y, body.w - 32.0, 20.0), ui(12.0), Al::L, t.text2);
            } else {
                let ms = bios();
                let s = if ms > 0 { format!("Длительность последнего запуска BIOS:  {} с", num(ms as f64 / 1000.0, 1)) } else { String::new() };
                g.text(&s, r(body.x + 16.0, y, body.w - 32.0, 20.0), ui(12.0), Al::R, t.text2);
            }
            let d = if a.page == P_HIST { 46.0 } else { 26.0 };
            table(a, g, &t, r(body.x, y + d, body.w, body.h - d));
        }
        _ => table(a, g, &t, body),
    }
    if let Some(mut d) = a.dlg.take() {
        let hot = a.hot;
        d.paint(g, &t, hot, &mut a.hits);
        a.dlg = Some(d);
    }
    // После смены страницы под неподвижной мышью может оказаться другой элемент.
    let h = a.hits.iter().rev().find(|h| h.0.has(a.mouse.0, a.mouse.1)).map(|h| h.1);
    if a.hot.is_some() && h != a.hot { a.hot = h; cx.redraw(); }
}
fn recent_line(a: &App) -> String {
    if let Some((n, of)) = a.scanning { return if of == 0 { "Собираю список программ, служб и драйверов…".into() } else { format!("Проверяю подписи файлов: {n} из {of}…") }; }
    if !a.said.is_empty() { return a.said.clone(); }
    let (bad, win) = a.recent.iter().fold((0, 0), |s, i| (s.0 + !i.why.is_empty() as u32, s.1 + i.windows as u32));
    format!("Подозрительных: {bad}. {}", if a.show_win { "Показаны и компоненты Windows.".into() } else { format!("Компоненты Windows с настоящей подписью скрыты: {win}.") })
}
fn bios() -> u32 {
    static B: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *B.get_or_init(|| wingfx::reg::Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Power").and_then(|k| k.u32("FwPOSTTime")).unwrap_or(0))
}
fn search(a: &mut App, g: &mut Gfx, t: &Theme) {
    let q = a.search_r;
    let f = a.search.focus && a.dlg.is_none();
    let hot = matches!(a.hot, Some(Act::Search));
    g.round(q, 4.0, if f { if t.dark { 0xB31E1E1E } else { 0xFFFFFFFF } } else if hot { t.ctl_hover } else { t.ctl });
    g.stroke(q, 4.0, t.ctl_stroke, g.px1());
    g.clip(r(q.x + 1.0, q.bottom() - if f { 2.0 } else { 1.0 }, q.w - 2.0, 2.0));
    g.round(q, 4.0, if f { t.accent } else { t.ctl_strong });
    g.unclip();
    g.glyph(0xE721, r(q.x + 4.0, q.y, 32.0, 32.0), 12.0, t.text2);
    a.hits.push((q, Act::Search));
    let cl = !a.search.is_empty();
    let area = r(q.x + 38.0, q.y, q.w - 44.0 - if cl { 32.0 } else { 0.0 }, q.h);
    if a.down == Some(Act::Search) && a.grab >= 0.0 { let x = a.grab - 38.0; a.search.click(|s| g.tw(s, ui(14.0)), x, false); a.grab = -1.0; }
    a.search.paint(g, area, ui(14.0), t.text, "Введите имя, издателя или PID для поиска", t.text2, t.accent_base);
    if cl { let b = r(q.right() - 36.0, q.y + 3.0, 32.0, 26.0); if a.hot == Some(Act::Clear) { g.round(b, 4.0, t.hover); } g.glyph(0xE894, b, 10.0, t.text2); a.hits.push((b, Act::Clear)); }
}
fn nav(a: &mut App, g: &mut Gfx, t: &Theme) {
    let nw = nav_w(a);
    let b = r(4.0, TITLE + 5.0, 40.0, 36.0);
    if a.hot == Some(Act::Burger) { g.round(b, 4.0, t.hover); }
    g.glyph(0xE700, b, 16.0, t.text);
    a.hits.push((b, Act::Burger));
    for (n, &i) in ORDER.iter().enumerate() {
        let y = if i == P_SET { g.h - 42.0 } else { TITLE + 45.6 + n as f32 * 40.0 };
        if i != P_SET && y + 36.0 > g.h - 44.0 { continue; }
        let q = r(4.0, y, nw - 8.0, 36.0);
        let (on, hot) = (a.page == i, a.hot == Some(Act::Nav(i)));
        if on || hot { g.round(q, 4.0, if on && !hot { t.hover } else if on { t.press } else { t.hover }); }
        if on { g.round(r(q.x, q.y + 10.0, 3.0, 16.0), 1.5, t.accent); }
        g.glyph(NAV[i], r(q.x, q.y, 40.0, 36.0), 16.0, t.text);
        if a.cfg.nav { let h = g.para_h(PAGES[i], NAV_TEXT, ui(14.0)); g.para(PAGES[i], q.x + 44.0, q.y + (36.0 - h) / 2.0, NAV_TEXT, ui(14.0), t.text); }
        a.hits.push((q, Act::Nav(i)));
    }
}
fn command_bar(a: &mut App, g: &mut Gfx, t: &Theme, b: R) {
    let f = ui(12.0);
    let tw = g.tw(PAGES[a.page], ui(14.0).w(600));
    g.text(PAGES[a.page], r(b.x + 16.0, b.y, tw + 4.0, b.h), ui(14.0).w(600), Al::L, t.text);
    a.over.clear();
    if a.page != P_SET {
        let v = bar(a);
        let ws: Vec<f32> = v.iter().map(|c| g.tw(c.2, f) + 11.0 * 2.0 + 24.0).collect();
        let room = b.w - tw - 16.0 - 24.0 - 12.0;
        // Как в оригинале: действия после черты либо видны все, либо все уходят в «…».
        // На странице производительности «Монитор ресурсов» всегда в «…».
        let mut n = if a.page == P_PERF || a.page == P_NEW { v.len() - 1 } else { v.len() };
        if ws[..n].iter().sum::<f32>() + if n < v.len() { MORE_W } else { 0.0 } + 8.0 > room { n = if a.page == P_NEW { let mut w = MORE_W + 8.0; ws.iter().take_while(|x| { w += *x; w <= room }).count().clamp(1, n) } else { 1 }; }
        let sum: f32 = ws[..n].iter().sum::<f32>() + if v.len() > 1 { 8.0 } else { 0.0 };
        let more = n < v.len();
        let mut x = b.right() - 8.0 - sum - if more { MORE_W } else { 0.0 };
        for (i, &(id, gl, l, on)) in v.iter().enumerate() {
            if i >= n { a.over.push((id, l, on)); continue; }
            if i == 1 { g.vline(x + 4.0, b.y + 9.0, 31.0, t.divider); x += 8.0; }
            let q = r(x, b.y + 7.8, ws[i], 34.0);
            let hot = on && a.hot == Some(Act::Cmd(id));
            if hot { g.round(q, 4.0, if a.down == Some(Act::Cmd(id)) { t.press } else { t.hover }); }
            let c = if on { t.text } else { t.text_dis };
            if id == VIEW { g.text(l, r(q.x + 11.0, q.y, q.w - 40.0, q.h), f, Al::L, c); g.glyph(0xE972, r(q.right() - 28.0, q.y, 20.0, q.h), 10.0, t.text2); }
            else { g.glyph(gl, r(q.x + 11.0, q.y, 16.0, q.h), 16.0, c); g.text(l, r(q.x + 35.0, q.y, q.w - 40.0, q.h), f, Al::L, c); }
            if on { a.hits.push((q, Act::Cmd(id))); }
            x += ws[i];
        }
        if more { if n == 1 { g.vline(x + 4.0, b.y + 9.0, 31.0, t.divider); x += 8.0; } let q = r(x, b.y + 7.8, MORE_W, 34.0); if a.hot == Some(Act::Cmd(MORE)) { g.round(q, 4.0, t.hover); } g.glyph(0xE712, q, 16.0, t.text); a.hits.push((q, Act::Cmd(MORE))); }
    }
    g.hline(b.x + 1.0, b.bottom() - g.px1(), b.w, t.divider);
}
/// Тонкая полоса прокрутки, расширяется под мышью.
fn vbar(a: &mut App, g: &mut Gfx, t: &Theme, tr: R, view: f32, total: f32, pos: f32) {
    if total <= view + 0.5 { return; }
    let len = (tr.h * view / total).max(30.0);
    let y = tr.y + (tr.h - len) * pos / (total - view);
    let wide = a.hot == Some(Act::Bar) || a.down == Some(Act::Bar);
    let bw = if wide { 6.0 } else { 2.0 };
    if wide { g.round(r(tr.right() - 12.0, tr.y, 12.0, tr.h), 6.0, if t.dark { 0xF02C2C2C } else { 0xF0F9F9F9 }); }
    g.round(r(tr.right() - 3.0 - bw, y, bw, len), bw / 2.0, t.ctl_strong);
    a.bar = (tr, y, len);
    a.hits.push((r(tr.right() - 12.0, tr.y, 12.0, tr.h), Act::Bar));
}

pub fn cell(a: &App, row: &Row, c: C) -> String {
    let p = a.page;
    if c == C::Name { return row.name.clone(); }
    if matches!(row.key, Key::Group(_)) { return String::new(); }
    match p {
        P_START => { let e = &a.entries[row.idx]; return match c { C::Publisher => e.publisher.clone(), C::Status => if e.on { "Включено" } else { "Отключено" }.into(), C::Impact => if e.on { "Не измерено" } else { "Нет" }.into(), C::Cmd => e.cmd.clone(), _ => String::new() }; }
        P_NEW => { let i = &a.recent[row.idx]; return match c { C::Added => recent::date(i.added), C::Type => i.kind.text().into(), C::Signer => i.signer(), C::Note => i.note(), C::Status => i.state().into(), C::Path => i.path.clone(), _ => String::new() }; }
        P_HIST => { let u = &a.usage.v[row.idx]; return match c { C::CpuTime => hms((u.cpu / 10_000_000) as u64), C::Net => format!("{} МБ", num(u.net / 1048576.0, 1)), _ => String::new() }; }
        _ => {}
    }
    let Some(s) = &a.snap else { return String::new() };
    if p == P_SVC { let v = &s.svcs[row.svc.unwrap_or(0)]; return match c { C::Pid => if v.pid != 0 { v.pid.to_string() } else { String::new() }, C::Desc => v.display.clone(), C::Status => svc_state(v.state).into(), C::Group => v.group.clone(), _ => String::new() }; }
    if matches!(row.key, Key::Svc(_) | Key::Win(_)) { return String::new(); }
    if p == P_DET { return s.procs.get(row.idx).map_or(String::new(), |q| if c == C::Status && a.snap.as_ref().is_some_and(|s| s.wins.iter().any(|w| w.pid == q.pid && w.hung)) { "Не отвечает".into() } else { proc_cell(q, c) }); }
    match c {
        C::Status => match (row.key, row.st) { (Key::User(_), _) => s.sess.get(row.idx).filter(|x| x.state != 0).map_or(String::new(), |_| "Отключено".into()), (_, St::Suspended) => "Приостановлено".into(), (_, St::Hung) => "Не отвечает".into(), (_, St::Eco) => "Режим эффективности".into(), _ => String::new() },
        C::Cpu => pct1(row.cpu), C::Mem => mb(row.mem), C::Disk => disk(row.disk), C::Net => net(row.net),
        C::Type => ["Приложение", "Фоновый процесс", "Процесс Windows"][row.kind as usize % 3].into(),
        C::Publisher => publisher(&row.file).into(),
        C::Signer => sig(&row.file).map_or(String::new(), recent::signer),
        C::Pid if row.pids.len() > 1 && row.depth == 0 => String::new(),
        c if !matches!(row.key, Key::User(_)) => s.procs.get(row.idx).map_or(String::new(), |q| proc_cell(q, c)),
        _ => String::new(),
    }
}
fn warn(t: &Theme) -> u32 { if t.dark { 0xFFFCE100 } else { 0xFF9D5D00 } }
fn suspicious(r: &Row) -> bool { r.file.as_ref().zip(sig(&r.file)).is_some_and(|(f, s)| !recent::judge(recent::Kind::Process, &f.path, "", s.trust, false).0.is_empty()) }
fn table(a: &mut App, g: &mut Gfx, t: &Theme, b: R) {
    let p = a.page;
    let heavy = p == P_PROC || p == P_USERS;
    let hh = if heavy { 52.0 } else { 32.0 };
    // Полосы прокрутки лежат рядом с таблицей, а не поверх неё.
    let full = b;
    let b = r(b.x, b.y, (b.w - GUT).max(0.0), if a.tabs[p].cols.iter().filter(|c| c.on).map(|c| c.w).sum::<f32>() > b.w - GUT + 0.5 { b.h - GUT } else { b.h });
    let body = r(b.x, b.y + hh, b.w, (b.h - hh).max(0.0));
    a.tabs[p].measure(b.w, body.h);
    let tab = std::mem::take(&mut a.tabs[p]);
    let mut xs = vec![];
    let mut x = b.x - tab.sx;
    for c in &tab.cols { xs.push(x); if c.on { x += c.w; } }

    g.clip(body);
    let mut y = body.y - tab.sy;
    let f = ui(12.0);
    for (i, row) in tab.rows.iter().enumerate() {
        let h = row_h(row);
        if y + h <= body.y { y += h; continue; }
        if y >= body.bottom() { break; }
        let q = r(b.x, y, b.w, h);
        let (sel, hot) = (tab.sel == Some(row.key), matches!(a.hot, Some(Act::Row(j) | Act::Exp(j)) if j == i));
        a.hits.push((q.intersect(&body), Act::Row(i)));
        let grp = matches!(row.key, Key::Group(_));
        let leaf = matches!(row.key, Key::Svc(_) | Key::Win(_));
        for (c, &x) in tab.cols.iter().zip(&xs) {
            if !c.on || x >= b.right() || x + c.w <= b.x { continue; }
            if heavy && matches!(c.c, C::Cpu | C::Mem | C::Disk | C::Net) {
                if !grp { g.fill(r(x, y, c.w, h), heat(if leaf { 0 } else { level(c.c, row) }, t)); }
            }
        }
        if heavy { for (c, &x) in tab.cols.iter().zip(&xs) { if c.on { g.vline(x + c.w - g.px1(), y, h, t.divider); } } }
        if sel { g.fill(q, alpha(t.accent_base, if t.dark { 0.42 } else { 0.22 })); } else if hot { g.fill(q, if t.dark { 0x12FFFFFF } else { 0x20409CE8 }); }
        for (c, &x) in tab.cols.iter().zip(&xs) {
            if !c.on || x >= b.right() || x + c.w <= b.x { continue; }
            if c.c != C::Name {
                if p == P_PROC && c.c == C::Status && !grp && !leaf && suspicious(row) { g.glyph(0xE7BA, r(x + 8.0, y, 16.0, h), 14.0, warn(t)); }
                let s = cell(a, row, c.c);
                if s.is_empty() { continue; }
                let q = r(x + 6.0, y, c.w - 12.0, h);
                if heavy && c.c == C::Status && row.st == St::Eco && !matches!(row.key, Key::User(_)) { g.glyph(0xF1E8, r(x + c.w - 27.0, y, 16.0, h), 16.0, if t.dark { 0xFF6CCB5F } else { 0xFF0F7B0F }); continue; }
                else if heavy && c.c == C::Status && row.st == St::Suspended { g.glyph(0xE769, r(x + c.w - 27.0, y, 16.0, h), 13.0, t.text2); continue; }
                g.text(&s, q, f, if right(c.c, p) { Al::R } else { Al::L }, if p == P_NEW && c.c == C::Note && !a.recent[row.idx].why.is_empty() { warn(t) } else if p == P_DET || p == P_SVC || !matches!(c.c, C::Status | C::Publisher | C::Type) { t.text } else { t.text2 });
                continue;
            }
            g.clip(r(x, y, if grp && p == P_NEW { c.w + 200.0 } else { c.w }, h));
            let mut nx = x + if heavy { 11.6 } else { 6.0 };
            if heavy {
                if let Some(e) = row.exp.filter(|_| !grp) {
                    let q = r(nx, y, 24.0, h);
                    g.glyph(if e { 0xE70D } else { 0xE76C }, q, 10.0, t.text);
                    a.hits.push((q.intersect(&body), Act::Exp(i)));
                }
                nx += 28.0 + row.depth as f32 * 24.0;
            }
            if grp { g.text(&row.name, r(x + 18.0, y, if p == P_NEW { c.w + 178.0 } else { c.w - 22.0 }, h), ui(16.0), Al::L, t.text); g.unclip(); continue; }
            let ic = r(nx, y + (h - 16.0) / 2.0, 16.0, 16.0);
            {
                let bmp = row.file.as_ref().and_then(|f| { let k = Arc::as_ptr(f) as usize; if !a.icons.contains_key(&k) { let i = f.info.get()?; let b = i.icon.as_ref().and_then(|(n, px)| g.bitmap(*n, *n, px)); a.icons.insert(k, b); } a.icons[&k].clone() });
                match bmp { Some(b) if row.glyph != 0xE713 => g.image(&b, ic, 1.0), _ => g.glyph(if row.glyph != 0 { row.glyph } else { 0xECAA }, ic, 14.0, t.text2) }
                nx += if heavy { 20.4 } else { 24.0 };
            }
            g.text(&row.name, r(nx, y, x + c.w - nx - 4.0, h), f, Al::L, t.text);
            g.unclip();
        }
        y += h;
    }
    g.unclip();

    // Заголовок таблицы.
    let hr = r(b.x, b.y, b.w, hh);
    g.clip(hr);
    for (i, (c, &x)) in tab.cols.iter().zip(&xs).enumerate() {
        if !c.on || x >= b.right() || x + c.w <= b.x { continue; }
        let q = r(x, b.y, c.w, hh);
        let num_col = heavy && matches!(c.c, C::Cpu | C::Mem | C::Disk | C::Net);
        if a.hot == Some(Act::Head(i)) { g.fill(q, t.hover); }
        let sorted = tab.sort.filter(|s| s.0 == c.c);
        if let Some((_, d)) = sorted { g.glyph(if d { 0xE70D } else { 0xE70E }, r(x + c.w / 2.0 - 8.0, b.y + if heavy && matches!(c.c, C::Name | C::Status) { 6.0 } else { 1.0 }, 16.0, 9.0), 8.0, t.text2); }
        let al = if right(c.c, p) { Al::R } else { Al::L };
        if num_col {
            let v = a.snap.as_ref().map_or(0.0, |s| match c.c { C::Cpu => s.cpu.total, C::Mem => (s.mem.total - s.mem.avail) as f32 * 100.0 / s.mem.total.max(1) as f32, C::Disk => s.disk_pct, _ => s.net_pct });
            g.text(&format!("{}%", v.round() as i32), r(x + 4.0, b.y + 6.0, c.w - 10.0, 26.0), ui(16.0), Al::R, t.text);
        }
        g.text(table::head(c.c, p), r(x + if al == Al::L { if heavy && c.c == C::Name { 17.0 } else { 6.0 } } else { 4.0 }, b.y + if heavy { 29.4 } else { 8.0 }, c.w - if al == Al::L { 20.0 } else { 10.0 }, 20.0), f, al, t.text2);
        g.vline(x + c.w - g.px1(), b.y, hh, t.divider);
        a.hits.push((q.intersect(&hr), Act::Head(i)));
    }
    for (i, (c, &x)) in tab.cols.iter().zip(&xs).enumerate() { if c.on { a.hits.push((r(x + c.w - 6.0, b.y, 12.0, hh).intersect(&hr), Act::Size(i))); } }
    g.unclip();
    g.hline(b.x + 1.0, hr.bottom() - g.px1(), full.w, t.divider);

    if tab.rows.is_empty() && !a.search.is_empty() {
        let m = b.y + b.h * 0.35;
        g.text("Нет результатов фильтра", r(b.x, m, b.w, 30.0), ui(20.0).w(600), Al::C, t.text);
        g.text("Попробуйте ввести другое имя, другого издателя или другой идентификатор PID для фильтрации.", r(b.x + 20.0, m + 36.0, b.w - 40.0, 20.0), ui(14.0), Al::C, t.text2);
        let q = r(b.x + b.w / 2.0 - 90.0, m + 72.0, 180.0, 32.0);
        button(g, t, q, "Сбросить фильтр", false, true, a.hot == Some(Act::Reset));
        a.hits.push((q, Act::Reset));
    }
    let (vh, th, sy, tw, sx) = (tab.view, tab.total_h, tab.sy, tab.total_w, tab.sx);
    a.tabs[p] = tab;
    vbar(a, g, t, r(body.x, body.y + 8.0, full.w - 3.0, (body.h - 16.0).max(0.0)), vh, th, sy);
    if tw > b.w + 0.5 {
        let tr = r(b.x + GUT, 0.0, b.w - GUT, 0.0);
        let len = (tr.w * b.w / tw).max(30.0);
        let x = tr.x + (tr.w - len) * sx / (tw - b.w);
        let wide = a.hot == Some(Act::HBar) || a.down == Some(Act::HBar);
        let bh = if wide { 6.0 } else { 2.0 };
        g.round(r(x, full.bottom() - 7.0 - bh, len, bh), bh / 2.0, t.ctl_strong);
        a.hbar = (tr, x, len);
        a.hits.push((r(tr.x, full.bottom() - 14.0, tr.w, 12.0), Act::HBar));
    }
}

fn perf_page(a: &mut App, g: &mut Gfx, t: &Theme, b: R) {
    let Some(s) = a.snap.take() else { return };
    let it = perf::items(&s);
    if !it.iter().any(|i| Some(i.k) == a.psel) { a.psel = Some(perf::K::Cpu); }
    let k = a.psel.unwrap();
    let sw = if a.only { 0.0 } else if a.side_only { b.w } else { SIDE_W };
    if sw > 0.0 {
        let q = r(b.x, b.y, sw, b.h);
        a.hits.push((q, Act::Side));
        let total = it.len() as f32 * perf::ITEM_H + 8.0;
        a.pscroll[0] = a.pscroll[0].clamp(0.0, (total - b.h).max(0.0));
        g.clip(q);
        for (i, e) in it.iter().enumerate() {
            let z = r(b.x, b.y + 4.0 + i as f32 * perf::ITEM_H - a.pscroll[0], sw, perf::ITEM_H);
            if z.bottom() < b.y || z.y > b.bottom() { continue; }
            perf::side_item(g, z, e, &a.hist, t, e.k == k, a.hot == Some(Act::Perf(i)));
            a.hits.push((z.intersect(&q), Act::Perf(i)));
        }
        g.unclip();
    }
    if !a.side_only {
        let q = r(b.x + sw, b.y, b.w - sw, b.h);
        g.clip(q);
        let o = perf::Opt { kernel: a.cfg.kernel, logical: a.cfg.logical, paused: a.cfg.speed == 3, only: a.only };
        a.pscroll[1] = a.pscroll[1].clamp(0.0, a.pheights[1]);
        let v = if a.only { q.inset(0.0, 8.0) } else { r(q.x, q.y - a.pscroll[1], q.w, q.h) };
        let (h, area) = perf::detail(g, v, k, &s, a.sh.hw.get(), &a.hist, t, &o);
        g.unclip();
        a.pheights[1] = (h - q.h).max(0.0);
        a.hits.push((area.intersect(&q), Act::Chart));
        if !a.only { vbar(a, g, t, q, q.h, h, a.pscroll[1]); }
    }
    a.snap = Some(s);
}

fn settings(a: &mut App, g: &mut Gfx, t: &Theme, b: R) {
    let w = (b.w - 48.0).min(1000.0);
    let x = b.x + 24.0;
    a.pscroll[2] = a.pscroll[2].clamp(0.0, a.pheights[2]);
    let mut y = b.y + 8.0 - a.pscroll[2];
    let y0 = y;
    g.clip(b);
    let sect = |g: &mut Gfx, y: &mut f32, s: &str| { g.text(s, r(x, *y, w, 36.0), ui(14.0).w(600), Al::L, t.text); *y += 38.0; };
    fn card(g: &mut Gfx, t: &Theme, x: f32, y: f32, w: f32, gl: u32, h: &str, d: &str, extra: f32) {
        let q = r(x, y, w, 68.0 + extra);
        g.round(q, 4.0, t.card);
        g.stroke(q, 4.0, t.card_stroke, g.px1());
        g.glyph(gl, r(x + 16.0, y, 20.0, 68.0), 20.0, t.text);
        let tw = w - 56.0 - if extra > 0.0 { 16.0 } else { 264.0 };
        if d.is_empty() { g.text(h, r(x + 56.0, y, tw, 68.0), ui(14.0), Al::L, t.text); return; }
        let dh = g.para_h(d, tw, ui(12.0)).min(34.0);
        let top = y + (68.0 - 20.0 - dh) / 2.0;
        g.text(h, r(x + 56.0, top, tw, 20.0), ui(14.0), Al::L, t.text);
        g.para(d, x + 56.0, top + 20.0, tw, ui(12.0), t.text2);
        if extra > 0.0 { g.hline(x, y + 68.0, w, t.card_stroke); }
    }
    let mut hits = vec![];
    let hot = a.hot;
    let mut combo = |g: &mut Gfx, y: f32, n: u8, v: &str| {
        let q = r(x + w - 256.0, y + 18.0, 240.0, 32.0);
        g.round(q, 4.0, if hot == Some(Act::Combo(n)) { t.ctl_hover } else { t.ctl });
        g.stroke(q, 4.0, t.ctl_stroke, g.px1());
        g.text(v, r(q.x + 12.0, q.y, q.w - 44.0, 32.0), ui(14.0), Al::L, t.text);
        g.glyph(0xE70D, r(q.right() - 32.0, q.y, 24.0, 32.0), 10.0, t.text2);
        hits.push((q, Act::Combo(n)));
    };
    sect(g, &mut y, "Вид");
    card(g, t, x, y, w, 0xE790, "Тема приложения", "Выберите тему приложения для отображения", 0.0);
    combo(g, y, 0, THEMES[a.cfg.theme as usize]);
    y += 76.0;
    sect(g, &mut y, "Общие");
    card(g, t, x, y, w, 0xEB3B, "Начальная страница по умолчанию", "Укажите, какую страницу отображать при запуске диспетчера задач", 0.0);
    combo(g, y, 1, PAGES[a.cfg.start as usize]);
    y += 72.0;
    card(g, t, x, y, w, 0xEC49, "Скорость обновления в реальном времени", "Выберите частоту обновления отчета об использовании системных ресурсов", 0.0);
    combo(g, y, 2, SPEEDS[a.cfg.speed as usize]);
    y += 72.0;
    let c = a.cfg.clone();
    let mut checks = |g: &mut Gfx, y: f32, v: &[(u32, &str, bool)]| for (i, (id, l, on)) in v.iter().enumerate() {
        let q = r(x + 56.0, y + 72.0 + i as f32 * 36.0, w - 72.0, 32.0);
        checkbox(g, t, q.x, q.y + 6.0, *on, hot == Some(Act::Set(*id)));
        g.text(l, r(q.x + 30.0, q.y, q.w - 30.0, 32.0), ui(14.0), Al::L, t.text);
        let lw = g.tw(l, ui(14.0)) + 36.0;
        hits.push((r(q.x, q.y, lw, 32.0), Act::Set(*id)));
    };
    card(g, t, x, y, w, 0xEE40, "Управление окнами", "Укажите поведение окна диспетчера задач по умолчанию", 116.0);
    checks(g, y, &[(TOP, "Поверх других окон", c.top), (MIN_USE, "Свернуть при использовании", c.min_use), (HIDE_MIN, "Скрывать свернутое", c.hide_min)]);
    y += 188.0;
    card(g, t, x, y, w, 0xE71D, "Другие варианты", "", 116.0);
    checks(g, y, &[(FULLNAME, "Отображать полное имя учетной записи", c.full_name), (ALLHIST, "Показать журнал для всех процессов", c.all_hist), (ASKECO, "Спрашивать перед применением режима эффективности", c.ask_eco)]);
    y += 192.0;
    sect(g, &mut y, "Дополнительно");
    if !elevated() {
        card(g, t, x, y, w, 0xE7EF, "Права администратора", "Нужны для управления системными процессами, службами и учета сети по процессам", 0.0);
        let q = r(x + w - 256.0, y + 18.0, 240.0, 32.0);
        button(g, t, q, "Перезапустить с правами", false, true, hot == Some(Act::Set(ADMIN)));
        hits.push((q, Act::Set(ADMIN)));
        y += 72.0;
    }
    card(g, t, x, y, w, 0xE777, "Сбросить настройки", "", 0.0);
    let q = r(x + w - 256.0, y + 18.0, 240.0, 32.0);
    button(g, t, q, "Восстановить параметры по умолчанию", false, true, hot == Some(Act::Set(RESET_ALL)));
    hits.push((q, Act::Set(RESET_ALL)));
    y += 92.0;
    g.unclip();
    for (q, h) in hits { a.hits.push((q.intersect(&b), h)); }
    let total = y - y0;
    a.pheights[2] = (total - b.h).max(0.0);
    let p = a.pscroll[2];
    vbar(a, g, t, b, b.h, total, p);
}
