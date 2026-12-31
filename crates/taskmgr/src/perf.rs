//! Страница «Производительность»: история замеров и графики.
use crate::model::*;
use crate::sys::*;
use std::collections::{HashMap, VecDeque};
use wingfx::*;

const N: usize = 61; // 60 секундных интервалов
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum K { Cpu, Mem, Disk(u32), Net(u64), Gpu(u32, i32) }
type Q = VecDeque<f32>;
#[derive(Default)]
pub struct Hist { m: HashMap<(K, u16), Q>, pub ticks: u32 }
static NONE: Q = VecDeque::new();
impl Hist {
    fn push(&mut self, k: K, s: u16, v: f32) { let q = self.m.entry((k, s)).or_default(); if q.len() == N { q.pop_front(); } q.push_back(v); }
    fn get(&self, k: K, s: u16) -> &Q { self.m.get(&(k, s)).unwrap_or(&NONE) }
    pub fn add(&mut self, s: &Snap) {
        self.ticks = self.ticks.wrapping_add(1);
        self.push(K::Cpu, 0, s.cpu.total);
        self.push(K::Cpu, 1, s.cpu.kernel);
        for (i, c) in s.cpu.cores.iter().enumerate() { self.push(K::Cpu, 10 + i as u16, c.0); self.push(K::Cpu, 1000 + i as u16, c.1); }
        self.push(K::Mem, 0, pct(s.mem.total - s.mem.avail.min(s.mem.total), s.mem.total));
        for d in &s.disks { let k = K::Disk(d.n); self.push(k, 0, d.active); self.push(k, 1, d.read as f32); self.push(k, 2, d.write as f32); }
        for n in &s.nets { self.push(K::Net(n.luid), 0, n.send as f32); self.push(K::Net(n.luid), 1, n.recv as f32); }
        for g in &s.gpus {
            let k = K::Gpu(g.luid.0, g.luid.1);
            self.push(k, 0, g.util);
            for (i, e) in g.engines.iter().enumerate() { self.push(k, 10 + i as u16, e.1); }
            self.push(k, 1, pct(g.ded, g.ded_max));
            self.push(k, 2, pct(g.shared, g.shared_max));
        }
    }
}
fn pct(a: u64, b: u64) -> f32 { if b == 0 { 0.0 } else { (a as f64 * 100.0 / b as f64) as f32 } }
pub fn color(k: K, dark: bool) -> u32 {
    let i = match k { K::Cpu => 0, K::Mem => 1, K::Disk(_) => 2, K::Net(_) => 3, K::Gpu(..) => 4 };
    if dark { [0xFF31B0CD, 0xFF768DF1, 0xFF218B8B, 0xFFEF8CCB, 0xFFA083C9][i] } else { [0xFF0078D4, 0xFF4F6BED, 0xFF0E7878, 0xFFE43BA6, 0xFF8764B8][i] }
}
/// Ближайшая «круглая» граница шкалы скорости.
pub fn ceil_scale(v: f32, base: f32) -> f32 {
    let mut s = base;
    loop { for m in [1.0, 2.0, 5.0] { if v <= s * m { return s * m; } } s *= 10.0; if s > 1e15 { return s; } }
}
struct Ser<'a> { q: &'a Q, fill: bool, dash: bool }
struct Ch { tick: u32, grid: bool }
fn chart(g: &mut Gfx, a: R, ser: &[Ser], max: f32, c: u32, t: &Theme, o: Ch) {
    let a = r(g.snap(a.x), g.snap(a.y), g.snap(a.w), g.snap(a.h));
    g.fill(a, if t.dark { 0x08FFFFFF } else { 0x99FFFFFF });
    g.clip(a);
    if o.grid {
        let gc = alpha(c, if t.dark { 0.22 } else { 0.2 });
        let (sx, rows) = (a.w / 20.0, if a.h < 90.0 { 4 } else { 10 });
        for i in 1..rows { g.hline(a.x, a.y + a.h * i as f32 / rows as f32, a.w, gc); }
        let off = (o.tick % 3) as f32 / 3.0 * sx;
        for i in 0..=20 { g.vline(a.x + i as f32 * sx - off, a.y, a.h, gc); }
    }
    let step = a.w / (N - 1) as f32;
    for s in ser {
        let n = s.q.len();
        let p: Vec<(f32, f32)> = s.q.iter().enumerate().map(|(i, v)| (a.right() - (n - 1 - i) as f32 * step, a.bottom() - (v / max.max(1e-6)).clamp(0.0, 1.0) * (a.h - 1.0) - 0.5)).collect();
        g.poly(&p, c, if o.grid { 1.2 } else { 1.0 }, s.fill.then_some((a.bottom(), alpha(c, if t.dark { 0.3 } else { 0.18 }))), s.dash);
    }
    g.unclip();
    g.stroke(a, 0.0, c, g.px1());
}
fn one(q: &Q) -> [Ser<'_>; 1] { [Ser { q, fill: true, dash: false }] }

pub struct Item { pub k: K, pub name: String, pub l1: String, pub l2: String }
pub fn items(s: &Snap) -> Vec<Item> {
    let p = |v: f32| format!("{}%", v.round() as i32);
    let mut v = vec![
        Item { k: K::Cpu, name: "ЦП".into(), l1: format!("{} {} ГГц", p(s.cpu.total), num(s.cpu.ghz as f64, 2)), l2: String::new() },
        Item { k: K::Mem, name: "Память".into(), l1: format!("{}/{} ГБ ({})", num(gib(s.mem.total - s.mem.avail), 1), num(gib(s.mem.total), 1), p(pct(s.mem.total - s.mem.avail, s.mem.total))), l2: String::new() }];
    for d in &s.disks { v.push(Item { k: K::Disk(d.n), name: disk_name(d), l1: d.kind.into(), l2: p(d.active) }); }
    for n in &s.nets {
        let m = n.send.max(n.recv);
        let (dv, u) = if m < 1e6 { (1e3, "кбит/с") } else if m < 1e9 { (1e6, "Мбит/с") } else { (1e9, "Гбит/с") };
        let f = |x: f64| num(x / dv, if x == 0.0 || (dv == 1e3 && x >= 1e5) { 0 } else { 1 });
        v.push(Item { k: K::Net(n.luid), name: n.alias.clone(), l1: n.desc.clone(), l2: format!("О: {} П: {} {u}", f(n.send), f(n.recv)) });
    }
    for (i, g) in s.gpus.iter().enumerate() { v.push(Item { k: K::Gpu(g.luid.0, g.luid.1), name: format!("Графический процессор {i}"), l1: g.name.clone(), l2: if g.temp > 0.0 { format!("{} ({} °C)", p(g.util), g.temp.round() as i32) } else { p(g.util) } }); }
    v
}
fn gib(b: u64) -> f64 { b as f64 / 1073741824.0 }
fn disk_name(d: &Disk) -> String { if d.letters.is_empty() { format!("Диск {}", d.n) } else { format!("Диск {} ({})", d.n, d.letters) } }
pub const ITEM_H: f32 = 66.0;
pub fn side_item(g: &mut Gfx, a: R, it: &Item, h: &Hist, t: &Theme, sel: bool, hot: bool) {
    let b = r(a.x + 4.0, a.y + 1.0, a.w - 8.0, a.h - 2.0);
    if sel || hot { g.round(b, 4.0, if sel { alpha(t.text, 0.075) } else { t.hover }); }
    if sel { g.round(r(b.x, a.y + a.h / 2.0 - 8.0, 3.0, 16.0), 1.5, t.accent); }
    let c = r(a.x + 16.0, a.y + 10.0, 60.0, 45.0);
    let col = color(it.k, t.dark);
    match it.k {
        K::Net(_) => { let (s, v) = (h.get(it.k, 0), h.get(it.k, 1)); let m = net_scale(h, it.k); chart(g, c, &[Ser { q: v, fill: true, dash: false }, Ser { q: s, fill: false, dash: true }], m, col, t, Ch { tick: 0, grid: false }); }
        k => chart(g, c, &one(h.get(k, 0)), 100.0, col, t, Ch { tick: 0, grid: false }),
    }
    let x = c.right() + 10.0;
    let w = a.right() - x - 8.0;
    let n = 1 + !it.l1.is_empty() as usize + !it.l2.is_empty() as usize;
    let y = a.y + (a.h - (20.0 + (n - 1) as f32 * 16.0)) / 2.0;
    g.text(&it.name, r(x, y, w, 20.0), ui(14.0), Al::L, t.text);
    let mut yy = y + 19.0;
    for l in [&it.l1, &it.l2] { if !l.is_empty() { g.text(l, r(x, yy, w, 16.0), ui(12.0), Al::L, t.text2); yy += 16.0; } }
}
fn net_scale(h: &Hist, k: K) -> f32 { ceil_scale(h.get(k, 0).iter().chain(h.get(k, 1)).fold(0.0, |a: f32, &b| a.max(b)), 1e5) }

pub struct Opt { pub kernel: bool, pub logical: bool, pub paused: bool, pub only: bool }
struct D { label: &'static str, val: String, mark: u8 }
fn d(label: &'static str, val: String) -> D { D { label, val, mark: 0 } }

/// Рисует выбранный ресурс и возвращает (высоту содержимого, прямоугольник графиков).
pub fn detail(g: &mut Gfx, a: R, k: K, s: &Snap, hw: Option<&HwInfo>, h: &Hist, t: &Theme, o: &Opt) -> (f32, R) {
    let col = color(k, t.dark);
    let dflt = HwInfo::default();
    let hw = hw.unwrap_or(&dflt);
    let yes = |b: bool| if b { "Да" } else { "Нет" }.to_string();
    let (mut title, mut name) = (String::new(), String::new());
    let mut dy: Vec<Vec<D>> = vec![];
    let mut st: Vec<(&str, String)> = vec![];
    match k {
        K::Cpu => {
            (title, name) = ("ЦП".into(), hw.cpu_name.clone());
            let u = s.cpu.uptime;
            dy.push(vec![d("Использование", format!("{}%", s.cpu.total.round() as i32)), d("Скорость", format!("{} ГГц", num(s.cpu.ghz as f64, 2)))]);
            dy.push(vec![d("Процессы", s.cpu.procs.to_string()), d("Потоки", s.cpu.threads.to_string()), d("Дескрипторы", s.cpu.handles.to_string())]);
            dy.push(vec![d("Время работы", format!("{}:{:02}:{:02}:{:02}", u / 86400, u / 3600 % 24, u / 60 % 60, u % 60))]);
            let c = |b: u64| if b >= 1 << 20 { format!("{} МБ", num(b as f64 / 1048576.0, 1)) } else { format!("{} КБ", b / 1024) };
            st = vec![("Базовая скорость:", format!("{} ГГц", num(hw.base_ghz as f64, 2))), ("Сокетов:", hw.sockets.to_string()), ("Ядра:", hw.cores.to_string()), ("Логических процессоров:", hw.logical.to_string()), ("Виртуализация:", if hw.virt { "Включено" } else { "Отключено" }.into()), ("Кэш L1:", c(hw.l1)), ("Кэш L2:", c(hw.l2)), ("Кэш L3:", c(hw.l3))];
        }
        K::Mem => {
            (title, name) = ("Память".into(), format!("{} ГБ {}", num(gib(hw.installed), if hw.installed % (1 << 30) == 0 { 0 } else { 1 }), hw.ram_kind));
            let m = &s.mem;
            dy.push(vec![d("Используется (сжатая)", format!("{} ГБ ({})", num(gib(m.total - m.avail), 1), gb(m.compressed))), d("Доступно", gb(m.avail))]);
            dy.push(vec![d("Выделено", format!("{}/{} ГБ", num(gib(m.commit), 1), num(gib(m.limit), 1))), d("Кэшировано", gb(m.cached))]);
            dy.push(vec![d("Выгружаемый пул", gb(m.paged)), d("Невыгружаемый пул", gb(m.nonpaged))]);
            if hw.ram_speed > 0 { st.push(("Скорость:", format!("{} МГц", num(hw.ram_speed as f64, 0)))); }
            if hw.slots > 0 { st.push(("Использовано гнезд:", format!("{} из {}", hw.slots_used, hw.slots))); st.push(("Форм-фактор:", hw.ram_form.into())); }
            st.push(("Зарезервировано аппаратно:", format!("{} МБ", num(hw.installed.saturating_sub(m.total) as f64 / 1048576.0, 0))));
        }
        K::Disk(n) => if let Some(x) = s.disks.iter().find(|x| x.n == n) {
            (title, name) = (disk_name(x), x.model.clone());
            dy.push(vec![d("Активное время", format!("{}%", x.active.round() as i32)), d("Среднее время ответа", format!("{} мс", if x.resp < 0.05 { "0".into() } else { num(x.resp as f64, 1) }))]);
            dy.push(vec![D { label: "Скорость чтения", val: bytes_s(x.read), mark: 1 }, D { label: "Скорость записи", val: bytes_s(x.write), mark: 2 }]);
            st = vec![("Емкость:", format!("{} ГБ", num(gib(x.cap), 0))), ("Формат:", format!("{} ГБ", num(gib(x.fmt), 0))), ("Системный диск:", yes(x.system)), ("Файл подкачки:", yes(x.pagefile)), ("Тип:", x.kind.into())];
        },
        K::Net(l) => if let Some(x) = s.nets.iter().find(|x| x.luid == l) {
            (title, name) = (if x.wifi { "Wi-Fi" } else { "Ethernet" }.into(), x.desc.clone());
            dy.push(vec![D { label: "Отправка", val: bits_s(x.send), mark: 2 }]);
            dy.push(vec![D { label: "Получение", val: bits_s(x.recv), mark: 1 }]);
            st.push(("Адаптер:", x.alias.clone()));
            if !x.dns.is_empty() { st.push(("DNS-имя:", x.dns.clone())); }
            st.push(("Тип подключения:", if x.wifi { "Wi-Fi" } else { "Ethernet" }.into()));
            if x.speed > 0 { st.push(("Скорость линии", bits_s(x.speed as f64))); }
            st.push(("IPv4-адрес:", x.v4.clone()));
            st.push(("IPv6-адрес:", x.v6.clone()));
        },
        K::Gpu(lo, hi) => if let Some((i, x)) = s.gpus.iter().enumerate().find(|x| x.1.luid == (lo, hi)) {
            (title, name) = (format!("Графический процессор {i}"), x.name.clone());
            let m = |a: u64, b: u64| format!("{}/{} ГБ", num(gib(a), 1), num(gib(b), 1));
            dy.push(vec![d("Использование", format!("{}%", x.util.round() as i32)), d("Оперативная память графического процессора", m(x.ded + x.shared, x.ded_max + x.shared_max))]);
            let mut v = vec![];
            if x.ded_max > 0 { v.push(d("Выделенная память графического процессора", m(x.ded, x.ded_max))); }
            v.push(d("Общая память графического процессора", m(x.shared, x.shared_max)));
            dy.push(v);
            if x.temp > 0.0 { dy.push(vec![d("Температура GPU", format!("{} °C", x.temp.round() as i32))]); }
            st = vec![("Версия драйвера:", x.drv.clone()), ("Дата разработки:", x.drv_date.clone()), ("Версия DirectX:", x.dx.clone()), ("Физическое расположение:", x.loc.clone())];
        },
    }
    st.retain(|x| !x.1.is_empty());
    let (x, w) = (a.x + 20.0, a.w - 40.0);
    let mut y = a.y;
    if !o.only {
        let tw = g.tw(&title, ui(28.0)).min(w * 0.7);
        g.text(&title, r(x, y + 4.0, tw + 2.0, 44.0), ui(28.0), Al::L, t.text);
        g.text(&name, r(x + tw + 16.0, y + 12.0, w - tw - 16.0, 32.0), ui(16.0), Al::R, t.text);
        y += 52.0;
    }
    // Раскладка чисел известна заранее: графикам достаётся остаток высоты.
    let lf = ui(12.0);
    let vf = ui(20.0);
    let stat_h = if o.only { 0.0 } else { (dy.len() as f32 * 50.0).max(st.len() as f32 * 20.0) + 12.0 };
    let stw = { let mut m = 0.0f32; for (l, v) in &st { m = m.max(g.tw(l, lf) + 14.0 + g.tw(v, lf)); } m };
    let mut cw: Vec<f32> = vec![];
    for row in &dy { for (i, c) in row.iter().enumerate() { let q = g.tw(c.label, lf).max(g.tw(&c.val, vf)) + if c.mark > 0 { 34.0 } else { 20.0 }; if i < cw.len() { cw[i] = cw[i].max(q); } else { cw.push(q); } } }
    let dyn_w: f32 = cw.iter().sum();
    let below = !o.only && dyn_w + stw + 8.0 > w;
    let stat_h = if below { dy.len() as f32 * 50.0 + st.len() as f32 * 20.0 + 20.0 } else { stat_h };
    let area = r(x, y, w, (a.bottom() - y - stat_h - 8.0).max(230.0));
    let paused = |s: &str| if o.paused { format!("{s} (приостановлено)") } else { s.to_string() };
    let cap = |g: &mut Gfx, x: f32, y: f32, w: f32, l: &str, rr: &str| { g.text(l, r(x, y, w, 18.0), lf, Al::L, t.text2); g.text(rr, r(x, y, w, 18.0), lf, Al::R, t.text2); };
    let gr = Ch { tick: h.ticks, grid: true };
    match k {
        K::Cpu if o.logical => {
            cap(g, x, area.y, w, &paused("% использования более 60 секунд"), "100%");
            let n = s.cpu.cores.len().max(1);
            let nc = (1..=n).find(|c| c * c >= n).unwrap_or(1).max(if n >= 8 { 4 } else { 1 });
            let nr = n.div_ceil(nc);
            let (cw, chh) = ((w - 6.0 * (nc - 1) as f32) / nc as f32, (area.h - 20.0 - 6.0 * (nr - 1) as f32) / nr as f32);
            for i in 0..n {
                let q = r(x + (i % nc) as f32 * (cw + 6.0), area.y + 20.0 + (i / nc) as f32 * (chh + 6.0), cw, chh);
                let mut v = vec![Ser { q: h.get(K::Cpu, 10 + i as u16), fill: true, dash: false }];
                if o.kernel { v.push(Ser { q: h.get(K::Cpu, 1000 + i as u16), fill: true, dash: false }); }
                chart(g, q, &v, 100.0, col, t, Ch { tick: h.ticks, grid: true });
            }
        }
        K::Cpu => {
            cap(g, x, area.y, w, &paused("% использования более 60 секунд"), "100%");
            let mut v = vec![Ser { q: h.get(k, 0), fill: true, dash: false }];
            if o.kernel { v.push(Ser { q: h.get(k, 1), fill: true, dash: false }); }
            chart(g, r(x, area.y + 20.0, w, area.h - 40.0), &v, 100.0, col, t, gr);
            cap(g, x, area.bottom() - 18.0, w, "60 секунд", "0");
        }
        K::Mem => {
            cap(g, x, area.y, w, &paused("Использование памяти"), &format!("{} ГБ", num(gib(s.mem.total), 1)));
            let bar = 52.0;
            chart(g, r(x, area.y + 20.0, w, area.h - 40.0 - bar - 26.0), &one(h.get(k, 0)), 100.0, col, t, gr);
            cap(g, x, area.bottom() - 18.0 - bar - 24.0, w, "60 секунд", "0");
            let b = r(x, area.bottom() - bar, w, bar);
            cap(g, x, b.y - 20.0, w, "Структура памяти", "");
            let tot = s.mem.total.max(1) as f32;
            let used = s.mem.total.saturating_sub(s.mem.modified + s.mem.standby + s.mem.free);
            let mut px = b.x;
            for (v, al) in [(used, 0.35), (s.mem.modified, 0.6), (s.mem.standby, 0.12), (s.mem.free, 0.0)] {
                let ww = b.w * v as f32 / tot;
                g.fill(r(px, b.y, ww, b.h).intersect(&b), alpha(col, al));
                px += ww;
                if px < b.right() - 1.0 { g.vline(px, b.y, b.h, col); }
            }
            g.stroke(b, 0.0, col, g.px1());
        }
        K::Disk(_) => {
            cap(g, x, area.y, w, &paused("Активное время"), "100%");
            let h2 = ((area.h - 82.0) * 0.32).max(50.0);
            let h1 = area.h - 82.0 - h2;
            chart(g, r(x, area.y + 20.0, w, h1), &one(h.get(k, 0)), 100.0, col, t, gr);
            cap(g, x, area.y + 22.0 + h1, w, "60 секунд", "0");
            let (a1, a2) = (h.get(k, 1), h.get(k, 2));
            let m = ceil_disk(a1.iter().chain(a2).fold(0.0, |a: f32, &b| a.max(b)));
            let y2 = area.y + 42.0 + h1;
            cap(g, x, y2, w, "Скорость обмена данными с диском", &bytes_s(m as f64).replace(",0", ""));
            chart(g, r(x, y2 + 20.0, w, h2), &[Ser { q: a1, fill: true, dash: false }, Ser { q: a2, fill: false, dash: true }], m, col, t, Ch { tick: h.ticks, grid: true });
            cap(g, x, area.bottom() - 18.0, w, "60 секунд", "0");
        }
        K::Net(_) => {
            let m = net_scale(h, k);
            cap(g, x, area.y, w, &paused("Пропускная способность"), &bits_s(m as f64).replace(",0", ""));
            chart(g, r(x, area.y + 20.0, w, area.h - 40.0), &[Ser { q: h.get(k, 1), fill: true, dash: false }, Ser { q: h.get(k, 0), fill: false, dash: true }], m, col, t, gr);
            cap(g, x, area.bottom() - 18.0, w, "60 секунд", "0");
        }
        K::Gpu(lo, hi) => if let Some(q) = s.gpus.iter().find(|q| q.luid == (lo, hi)) {
            let mem: Vec<(u16, &str, u64)> = [(1, "Использование выделенной памяти графического процессора", q.ded_max), (2, "Использование общей памяти графического процессора", q.shared_max)].into_iter().filter(|m| m.2 > 0).collect();
            let n = q.engines.len().min(4);
            let mut eng: Vec<usize> = (0..n).collect();
            if let Some(v) = ["Объемный (3D)", "Копировать", "Кодирование видео", "Декодирование видео"].iter().map(|w| q.engines.iter().position(|e| e.0.starts_with(w))).collect::<Option<Vec<_>>>() { eng = v; }
            let er = n.div_ceil(2).max(1) as f32;
            let mh = ((area.h * 0.16).max(36.0)).min(70.0);
            let eh = ((area.h - mem.len() as f32 * (mh + 22.0)) / er - 24.0).max(40.0);
            let cw = (w - 8.0) / 2.0;
            for (j, &i) in eng.iter().enumerate() {
                let (px, py) = (x + (j % 2) as f32 * (cw + 8.0), area.y + (j / 2) as f32 * (eh + 24.0));
                cap(g, px, py, cw, &q.engines[i].0, &format!("{}%", q.engines[i].1.round() as i32));
                chart(g, r(px, py + 20.0, cw, eh), &one(h.get(k, 10 + i as u16)), 100.0, col, t, Ch { tick: h.ticks, grid: true });
            }
            let mut py = area.y + er * (eh + 24.0);
            for (sub, l, mx) in mem {
                cap(g, x, py, w, l, &format!("{} ГБ", num(gib(mx), 1)));
                chart(g, r(x, py + 20.0, w, mh), &one(h.get(k, sub)), 100.0, col, t, Ch { tick: h.ticks, grid: true });
                py += mh + 22.0;
            }
        },
    }
    if o.only { return (a.h, area); }
    let mut yy = area.bottom() + 8.0;
    let top = yy;
    for row in &dy {
        let mut px = x;
        for (i, c) in row.iter().enumerate() {
            let mut tx = px;
            if c.mark > 0 {
                if c.mark == 1 { g.fill(r(px, yy + 4.0, 2.0, 38.0), col); } else { for q in 0..6 { g.fill(r(px, yy + 4.0 + q as f32 * 6.6, 2.0, 4.0), col); } }
                tx += 10.0;
            }
            g.text(c.label, r(tx, yy, cw[i] + 40.0, 18.0), lf, Al::L, t.text2);
            g.text(&c.val, r(tx, yy + 17.0, cw[i] + 40.0, 28.0), vf, Al::L, t.text);
            px += cw[i];
        }
        yy += 50.0;
    }
    let (sx, mut sy) = if below { (x, yy + 4.0) } else { (x + dyn_w + 4.0, top) };
    let lw = { let mut m = 0.0f32; for (l, _) in &st { m = m.max(g.tw(l, lf)); } m + 14.0 };
    for (l, v) in &st {
        g.text(l, r(sx, sy, lw, 18.0), lf, Al::L, t.text2);
        g.text(v, r(sx + lw, sy, a.right() - 12.0 - sx - lw, 18.0), lf, Al::L, t.text);
        sy += 20.0;
    }
    (yy.max(sy) + 8.0 - a.y, area)
}
fn ceil_disk(v: f32) -> f32 { let mut s = 102400.0; loop { for m in [1.0, 5.0] { if v <= s * m { return s * m; } } s *= 10.0; if (s - 1024000.0f32).abs() < 1.0 { s = 1048576.0; } if s > 1e15 { return s; } } }

/// Текст команды «Копировать» для выбранного ресурса.
pub fn copy(k: K, s: &Snap, hw: Option<&HwInfo>) -> String {
    let mut o = String::new();
    if let Some(i) = items(s).into_iter().find(|i| i.k == k) { o = format!("{}\r\n\r\n", i.name); for l in [i.l1, i.l2] { if !l.is_empty() { o += &format!("\t{l}\r\n"); } } }
    if let (K::Cpu, Some(h)) = (k, hw) { o += &format!("\t{}\r\n\tБазовая скорость:\t{} ГГц\r\n\tСокетов:\t{}\r\n\tЯдра:\t{}\r\n\tЛогических процессоров:\t{}\r\n\tПроцессы\t{}\r\n\tПотоки\t{}\r\n", h.cpu_name, num(h.base_ghz as f64, 2), h.sockets, h.cores, h.logical, s.cpu.procs, s.cpu.threads); }
    if let K::Disk(n) = k { if let Some(d) = s.disks.iter().find(|d| d.n == n) { o += &format!("\t{}\r\n\tСкорость чтения\t{}\r\n\tСкорость записи\t{}\r\n", d.model, bytes_s(d.read), bytes_s(d.write)); } }
    if let K::Net(n) = k { if let Some(d) = s.nets.iter().find(|d| d.luid == n) { o += &format!("\tIPv4-адрес:\t{}\r\n\tIPv6-адрес:\t{}\r\n", d.v4, d.v6); } }
    o
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn scales() { assert_eq!(ceil_scale(3e5, 1e5), 5e5); assert_eq!(ceil_scale(0.0, 1e5), 1e5); assert_eq!(ceil_disk(600000.0), 1048576.0); assert_eq!(ceil_disk(0.0), 102400.0); }
    #[test] fn ring() { let mut h = Hist::default(); for i in 0..100 { h.push(K::Cpu, 0, i as f32); } assert_eq!(h.get(K::Cpu, 0).len(), N); assert_eq!(*h.get(K::Cpu, 0).back().unwrap(), 99.0); }
}
