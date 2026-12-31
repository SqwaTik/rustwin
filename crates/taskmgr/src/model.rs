//! Из снимка системы — в строки таблиц: группировка, имена, числа, сортировка.
use crate::sign::{Sig, Trust};
use crate::sys::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key { Group(u8), App(u32), Proc(u32), Win(isize), Svc(u32), User(u32), Item(u32) }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum C { Name, Status, Cpu, Mem, Disk, Net, Type, Publisher, Pid, ProcName, Cmd, Impact, User, Arch, Desc, Group, Session, CpuTime, Ws, Commit, Prio, Handles, Threads, Path, Elevated, Added, Signer, Note }

#[derive(Clone)]
pub struct Row {
    pub key: Key, pub depth: u8, pub exp: Option<bool>, pub name: String, pub file: Option<Arc<FileEntry>>, pub glyph: u32,
    /// Процессы, на которые действует команда; первый — главный.
    pub pids: Vec<u32>,
    pub idx: usize, pub kind: u8, pub cpu: f32, pub mem: u64, pub disk: f64, pub net: f64, pub st: St, pub svc: Option<usize>, pub hwnd: isize,
}
#[derive(Clone, Copy, PartialEq, Default)]
pub enum St { #[default] None, Suspended, Hung, Eco }
impl Row {
    pub fn new(key: Key, name: String) -> Row { Row { key, depth: 0, exp: None, name, file: None, glyph: 0, pids: vec![], idx: usize::MAX, kind: 0, cpu: 0.0, mem: 0, disk: 0.0, net: 0.0, st: St::None, svc: None, hwnd: 0 } }
}

const NB: char = '\u{a0}';
/// Число по-русски: запятая и неразрывные пробелы между тысячами.
pub fn num(v: f64, d: usize) -> String {
    let s = format!("{:.*}", d, v.abs());
    let (i, f) = s.split_once('.').unwrap_or((&s, ""));
    let mut o = String::with_capacity(s.len() + 4);
    if v < 0.0 && s.bytes().any(|b| (b'1'..=b'9').contains(&b)) { o.push('-'); }
    for (n, c) in i.chars().enumerate() {
        if n > 0 && (i.len() - n) % 3 == 0 { o.push(NB); }
        o.push(c);
    }
    if !f.is_empty() { o.push(','); o += f; }
    o
}
pub fn mb(b: u64) -> String { format!("{} МБ", num(b as f64 / 1048576.0, 1)) }
pub fn kb(b: u64) -> String { format!("{} К", num((b / 1024) as f64, 0)) }
pub fn gb(b: u64) -> String { let g = b as f64 / 1073741824.0; if g < 1.0 { format!("{} МБ", num(b as f64 / 1048576.0, 0)) } else { format!("{} ГБ", num(g, 1)) } }
pub fn pct1(v: f32) -> String { if v < 0.05 { "0%".into() } else { format!("{}%", num(v as f64, 1)) } }
pub fn disk(v: f64) -> String { let m = v / 1048576.0; if m < 0.05 { "0 МБ/с".into() } else { format!("{} МБ/с", num(m, 1)) } }
pub fn net(v: f64) -> String { let m = v / 1e6; if m < 0.05 { "0 Мбит/с".into() } else { format!("{} Мбит/с", num(m, 1)) } }
pub fn bytes_s(v: f64) -> String { if v < 1024.0 { format!("{} Б/с", num(v, 0)) } else if v < 1048576.0 { let k = v / 1024.0; format!("{} КБ/с", num(k, if k < 100.0 { 1 } else { 0 })) } else if v < 1073741824.0 { let k = v / 1048576.0; format!("{} МБ/с", num(k, if k < 100.0 { 1 } else { 0 })) } else { format!("{} ГБ/с", num(v / 1073741824.0, 1)) } }
pub fn bits_s(v: f64) -> String { if v < 1e6 { let k = v / 1e3; format!("{} кбит/с", num(k, if k > 0.0 && k < 100.0 { 1 } else { 0 })) } else if v < 1e9 { format!("{} Мбит/с", num(v / 1e6, 1)) } else { format!("{} Гбит/с", num(v / 1e9, 1)) } }
pub fn hms(s: u64) -> String { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }

pub fn svchost_name(group: &str) -> Option<&'static str> {
    Some(match group.to_lowercase().as_str() {
        "axinstsvgroup" => "установщик ActiveX", "bthhfsvcs" | "bthappgroup" => "поддержка Bluetooth", "dcomlaunch" => "модуль запуска процессов DCOM-сервера",
        "defragsvc" => "дефрагментация диска", "imgsvc" => "служба загрузки изображений (WIA)", "localservice" => "локальная служба",
        "localserviceandnoimpersonation" => "локальная служба (без олицетворения)", "localservicenetworkrestricted" => "локальная служба (ограничение сети)",
        "localservicenonetwork" | "localservicenonetworkfirewall" => "локальная служба (без сети)", "localservicepeernet" => "локальная служба (одноранговая сеть)",
        "localsystemnetworkrestricted" => "локальная система (ограничение сети)", "netsvcs" | "localsystem" => "локальная система", "networkservice" => "сетевая служба",
        "networkserviceandnoimpersonation" => "сетевая служба (без олицетворения)", "networkservicenetworkrestricted" => "сетевая служба (ограничение сети)",
        "peerdist" => "BranchCache", "regsvc" => "удаленный реестр", "rpcss" => "удаленный вызов процедур", "sdrsvc" => "программа архивации данных",
        "swprv" => "программный поставщик теневого копирования (Майкрософт)", "wbiosvcgroup" => "биометрическая служба Windows", "wcssvc" => "цветовая система Windows (WCS)",
        "wersvcgroup" => "отчеты об ошибках Windows", "print" => "службы принтера", "gpsvcgroup" => "групповая политика", _ => return None,
    })
}
/// Имена системных процессов: ими любят прикрываться вирусы.
pub fn is_windows(name: &str) -> bool {
    matches!(name.to_lowercase().as_str(), "system" | "registry" | "secure system" | "memory compression" | "smss.exe" | "csrss.exe" | "wininit.exe" | "winlogon.exe" | "services.exe" | "lsass.exe" | "lsaiso.exe" | "svchost.exe" | "dwm.exe" | "fontdrvhost.exe" | "sihost.exe" | "explorer.exe" | "logonui.exe" | "wudfhost.exe" | "taskhostw.exe")
}
/// Программы Windows, которые выполняют чужие команды: сама подпись ни о чём не говорит.
pub fn is_host(name: &str) -> bool {
    matches!(name.to_lowercase().as_str(), "cmd.exe" | "powershell.exe" | "pwsh.exe" | "wscript.exe" | "cscript.exe" | "mshta.exe" | "rundll32.exe" | "regsvr32.exe" | "msbuild.exe" | "installutil.exe" | "bash.exe" | "wsl.exe" | "forfiles.exe")
}
pub fn sig(f: &Option<Arc<FileEntry>>) -> Option<&Sig> { f.as_ref()?.sig.get() }
/// Точно ли процесс от Windows: по подписи файла, а не по имени.
fn from_windows(p: &Proc) -> bool {
    let Some(f) = &p.st.file else { return is_windows(&p.name) }; // без файла бывают только процессы ядра
    match f.sig.get().map(|s| s.trust) {
        Some(Trust::Windows) => !is_host(&p.name),
        None | Some(Trust::Unknown) => is_windows(&p.name) && in_windows(&f.path),
        _ => false,
    }
}
pub fn in_windows(path: &str) -> bool {
    static W: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    path.to_lowercase().starts_with(W.get_or_init(|| format!("{}\\", std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()).to_lowercase())).as_str())
}
pub fn title(p: &Proc) -> String {
    match &*p.name { "Memory Compression" => return "Сжатая память".into(), "Registry" | "System" | "Secure System" => return p.name.to_string(), _ => {} }
    p.st.file.as_ref().and_then(|f| f.info.get()).map(|i| i.desc.clone()).filter(|d| !d.is_empty()).unwrap_or_else(|| p.name.trim_end_matches(".exe").to_string())
}
pub fn publisher(f: &Option<Arc<FileEntry>>) -> &str { f.as_ref().and_then(|f| f.info.get()).map_or("", |i| &i.company) }

fn state(p: &Proc) -> St { if p.suspended { St::Suspended } else if p.eco { St::Eco } else { St::None } }
fn prow(s: &Snap, i: usize, depth: u8, name: String) -> Row {
    let p = &s.procs[i];
    Row { depth, file: p.st.file.clone(), pids: vec![p.pid], idx: i, cpu: p.cpu, mem: p.mem, disk: p.disk, net: p.net, st: state(p), ..Row::new(Key::Proc(p.pid), name) }
}
fn hit(q: &str, r: &Row) -> bool { r.name.to_lowercase().contains(q) || publisher(&r.file).to_lowercase().contains(q) || r.pids.iter().any(|p| p.to_string() == q) }

/// Для каждого процесса — вершина его группы: предок с тем же файлом.
pub fn roots(s: &Snap) -> Vec<usize> {
    let by: HashMap<u32, usize> = s.procs.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
    (0..s.procs.len()).map(|i| {
        let mut r = i;
        for _ in 0..64 {
            let p = &s.procs[r];
            if &*p.name == "svchost.exe" { break; }
            let Some(&q) = by.get(&p.ppid) else { break };
            let o = &s.procs[q];
            let same = match (&o.st.file, &p.st.file) { (Some(a), Some(b)) => Arc::ptr_eq(a, b), _ => false };
            // Окно консоли и WebView2 оригинал показывает внутри запустившей их программы.
            let part = matches!(&*p.name, "conhost.exe" | "msedgewebview2.exe") && !is_windows(&o.name);
            // PID предка мог достаться новому процессу: он не бывает моложе потомка.
            if q == r || !(same || part) || o.start > p.start { break; }
            r = q;
        }
        r
    }).collect()
}

pub fn processes(s: &Snap, exp: &HashSet<Key>, group: bool, q: &str, sort: (C, bool)) -> Vec<Row> {
    let root = roots(s);
    let mut mem: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, &r) in root.iter().enumerate() { if s.procs[i].pid != 0 { mem.entry(r).or_default().push(i); } }
    let mut wins: HashMap<u32, Vec<&Win>> = HashMap::new();
    for w in &s.wins { wins.entry(w.pid).or_default().push(w); }
    let mut svcs: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, v) in s.svcs.iter().enumerate() { if v.pid != 0 { svcs.entry(v.pid).or_default().push(i); } }

    let mut tops: Vec<(Row, Vec<Row>)> = vec![];
    for (r, mut m) in mem {
        m.sort_by_key(|&i| (i != r, s.procs[i].start));
        let p = &s.procs[r];
        let has_win = m.iter().any(|&i| wins.contains_key(&s.procs[i].pid));
        if &*p.name == "ApplicationFrameHost.exe" && !m.is_empty() { wins.remove(&p.pid); }
        let kind = if has_win && &*p.name != "ApplicationFrameHost.exe" { 0 } else if from_windows(p) { 2 } else { 1 };
        let mut t = prow(s, r, 0, title(p));
        (t.key, t.kind) = (Key::App(p.pid), kind);
        t.pids = m.iter().map(|&i| s.procs[i].pid).collect();
        (t.cpu, t.mem, t.disk, t.net) = m.iter().fold((0.0, 0, 0.0, 0.0), |a, &i| { let p = &s.procs[i]; (a.0 + p.cpu, a.1 + p.mem, a.2 + p.disk, a.3 + p.net) });
        t.st = if m.iter().all(|&i| s.procs[i].suspended) { St::Suspended } else if m.iter().any(|&i| s.procs[i].eco) { St::Eco } else { St::None };
        if m.iter().filter_map(|&i| wins.get(&s.procs[i].pid)).flatten().any(|w| w.hung) { t.st = St::Hung; }
        let mut kids = vec![];
        let mut n = m.len();
        if let (1, Some(v)) = (m.len(), svcs.get(&p.pid)) {
            n = v.len();
            if &*p.name == "svchost.exe" {
                let o = &s.svcs[v[0]];
                t.name = if n == 1 { format!("Служба узла: {}", o.display) } else { svchost_name(&o.group).map(|g| format!("Узел службы: {g}")).unwrap_or_else(|| if o.group.to_lowercase().starts_with("unistack") { "Узел служб: группа служб Unistack".into() } else { format!("Служба узла: {}", o.group) }) };
                t.glyph = 0xE713;
            }
            for &i in v { kids.push(Row { depth: 1, svc: Some(i), glyph: 0xE713, pids: vec![p.pid], ..Row::new(Key::Svc(i as u32), s.svcs[i].display.clone()) }); }
        } else if m.len() > 1 {
            for &i in &m {
                let c = &s.procs[i];
                let w = wins.get(&c.pid).filter(|_| kind == 0);
                let mut k = prow(s, i, 1, w.map_or_else(|| title(c), |w| w[0].title.clone()));
                if let Some(w) = w { k.hwnd = w[0].hwnd; }
                kids.push(k);
                for w in w.into_iter().flatten().skip(1) { kids.push(Row { depth: 1, hwnd: w.hwnd, pids: vec![c.pid], glyph: 0xE737, ..Row::new(Key::Win(w.hwnd), w.title.clone()) }); }
            }
        } else if let Some(w) = wins.get(&p.pid).filter(|_| kind == 0) {
            n = w.len();
            for w in w { kids.push(Row { depth: 1, hwnd: w.hwnd, pids: vec![p.pid], glyph: 0xE737, ..Row::new(Key::Win(w.hwnd), w.title.clone()) }); }
        }
        if n > 1 { t.name += &format!(" ({n})"); }
        if !q.is_empty() && !hit(q, &t) && !hit(q, &Row::new(t.key, p.name.to_string())) && !kids.iter().any(|k| hit(q, k)) { continue; }
        if !kids.is_empty() { t.exp = Some(exp.contains(&t.key)); }
        for k in &mut kids { k.kind = kind; }
        sort_rows(&mut kids, s, sort);
        tops.push((t, kids));
    }
    let keys: Vec<Row> = { let mut v: Vec<Row> = tops.iter().map(|t| t.0.clone()).collect(); sort_rows(&mut v, s, sort); v };
    let mut map: HashMap<Key, (Row, Vec<Row>)> = tops.into_iter().map(|t| (t.0.key, t)).collect();
    let mut out = vec![];
    let mut push = |k: &Row, out: &mut Vec<Row>| if let Some((t, kids)) = map.remove(&k.key) { let open = t.exp == Some(true); out.push(t); if open { out.extend(kids); } };
    if !group { for k in &keys { push(k, &mut out); } return out; }
    for (g, n) in ["Приложения", "Фоновые процессы", "Процессы Windows"].iter().enumerate() {
        let c = keys.iter().filter(|k| k.kind == g as u8).count();
        if c == 0 { continue; }
        let open = !exp.contains(&Key::Group(g as u8)); // группы по умолчанию раскрыты
        out.push(Row { exp: Some(open), kind: g as u8, ..Row::new(Key::Group(g as u8), format!("{n} ({c})")) });
        if open { for k in keys.iter().filter(|k| k.kind == g as u8) { push(k, &mut out); } }
    }
    out
}
pub fn users(s: &Snap, exp: &HashSet<Key>, q: &str, sort: (C, bool)) -> Vec<Row> {
    let mut out = vec![];
    for (n, u) in s.sess.iter().enumerate() {
        let mut kids: Vec<Row> = (0..s.procs.len()).filter(|&i| s.procs[i].session == u.id && s.procs[i].pid > 4).map(|i| prow(s, i, 1, title(&s.procs[i]))).filter(|r| q.is_empty() || hit(q, r)).collect();
        let key = Key::User(u.id);
        let mut t = Row { exp: Some(exp.contains(&key)), idx: n, glyph: 0xE77B, ..Row::new(key, format!("{} ({})", u.user, kids.len())) };
        for k in &kids { t.cpu += k.cpu; t.mem += k.mem; t.disk += k.disk; t.net += k.net; }
        sort_rows(&mut kids, s, sort);
        let open = t.exp == Some(true);
        out.push(t);
        if open { out.extend(kids); }
    }
    out
}
pub fn details(s: &Snap, q: &str, sort: (C, bool)) -> Vec<Row> {
    let mut v: Vec<Row> = (0..s.procs.len()).map(|i| prow(s, i, 0, s.procs[i].name.to_string())).filter(|r| q.is_empty() || hit(q, r)).collect();
    sort_rows(&mut v, s, sort);
    v
}
pub fn services(s: &Snap, q: &str, sort: (C, bool)) -> Vec<Row> {
    let mut v: Vec<Row> = s.svcs.iter().enumerate().filter(|(_, x)| q.is_empty() || x.name.to_lowercase().contains(q) || x.display.to_lowercase().contains(q) || x.pid.to_string() == q)
        .map(|(i, x)| Row { svc: Some(i), idx: i, glyph: 0xE713, pids: if x.pid != 0 { vec![x.pid] } else { vec![] }, ..Row::new(Key::Svc(i as u32), x.name.clone()) }).collect();
    sort_rows(&mut v, s, sort);
    v
}
/// Текст ячейки там, где он не зависит от страницы.
pub fn proc_cell(p: &Proc, c: C) -> String {
    match c {
        C::Pid => p.pid.to_string(), C::ProcName => p.name.to_string(), C::Cmd => p.st.cmd.clone(), C::User => p.st.user.clone(),
        C::Status => if p.suspended { "Приостановлено" } else { "Выполняется" }.into(),
        C::Cpu => format!("{:02}", (p.cpu.round() as u32).min(99)), C::Mem => kb(p.mem), C::Arch => if p.pid <= 4 { String::new() } else { p.st.arch.into() },
        C::Desc => if p.pid == 0 { "Процент времени бездействия процессора".into() } else { let t = title(p); if t == p.name.trim_end_matches(".exe") { p.name.to_string() } else { t } },
        C::Session => p.session.to_string(), C::CpuTime => hms((p.cpu_time / 10_000_000) as u64), C::Ws => kb(p.ws), C::Commit => kb(p.commit),
        C::Prio => match p.prio { 0 => "Н/Д", 1..=5 => "Низкий", 6 | 7 => "Ниже среднего", 8 | 9 => "Обычный", 10..=12 => "Выше среднего", 13..=15 => "Высокий", _ => "Реального времени" }.into(),
        C::Handles => num(p.handles as f64, 0), C::Threads => p.threads.to_string(), C::Path => p.st.file.as_ref().map_or(String::new(), |f| f.path.clone()),
        C::Elevated => match p.st.elevated { Some(true) => "Да", Some(false) => "Нет", None => "" }.into(),
        _ => String::new(),
    }
}
/// `true` в `sort.1` — по убыванию.
pub fn sort_rows(v: &mut [Row], s: &Snap, sort: (C, bool)) {
    enum K { N(f64), S(String) }
    let key = |r: &Row| -> K {
        let p = s.procs.get(r.idx).filter(|_| !matches!(r.key, Key::User(_) | Key::Svc(_)));
        let v = r.svc.map(|i| &s.svcs[i]);
        match sort.0 {
            C::Cpu => K::N(r.cpu as f64), C::Mem => K::N(r.mem as f64), C::Disk => K::N(r.disk), C::Net => K::N(r.net),
            C::Pid => K::N(p.map(|p| p.pid).or(v.map(|v| v.pid)).unwrap_or(0) as f64),
            C::Session => K::N(p.map_or(0, |p| p.session) as f64), C::CpuTime => K::N(p.map_or(0, |p| p.cpu_time) as f64), C::Ws => K::N(p.map_or(0, |p| p.ws) as f64), C::Commit => K::N(p.map_or(0, |p| p.commit) as f64),
            C::Prio => K::N(p.map_or(0, |p| p.prio) as f64), C::Handles => K::N(p.map_or(0, |p| p.handles) as f64), C::Threads => K::N(p.map_or(0, |p| p.threads) as f64),
            C::Publisher => K::S(publisher(&r.file).to_lowercase()), C::Name => K::S(r.name.to_lowercase()),
            C::Type => K::N(r.kind as f64),
            C::Desc if v.is_some() => K::S(v.unwrap().display.to_lowercase()), C::Group => K::S(v.map_or(String::new(), |v| v.group.to_lowercase())),
            C::Status if v.is_some() => K::S(svc_state(v.unwrap().state).into()),
            C::Status if !matches!(r.key, Key::Proc(_)) => K::N(r.st as u8 as f64),
            c => K::S(p.map_or(String::new(), |p| proc_cell(p, c)).to_lowercase()),
        }
    };
    let mut k: Vec<(K, Row)> = v.iter().map(|r| (key(r), r.clone())).collect();
    k.sort_by(|a, b| {
        let o = match (&a.0, &b.0) { (K::N(x), K::N(y)) => x.total_cmp(y), (K::S(x), K::S(y)) => x.cmp(y), _ => std::cmp::Ordering::Equal };
        let o = if sort.1 { o.reverse() } else { o };
        o.then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase())).then_with(|| a.1.pids.first().cmp(&b.1.pids.first()))
    });
    for (d, (_, r)) in v.iter_mut().zip(k) { *d = r; }
}
pub fn svc_state(s: u32) -> &'static str { match s { 1 => "Остановлено", 2 => "Запуск", 3 => "Остановка", 4 => "Выполняется", 5 => "Продолжение", 6 => "Приостановка", 7 => "Приостановлено", _ => "" } }

#[cfg(test)]
mod tests {
    use super::*;
    fn p(pid: u32, ppid: u32, start: i64, name: &str, f: &Arc<FileEntry>, cpu: f32) -> Proc {
        Proc { pid, ppid, start, name: name.into(), st: Arc::new(Static { file: Some(f.clone()), ..Default::default() }), cpu, mem: 10, disk: 0.0, net: 0.0, session: 1, threads: 1, handles: 1, cpu_time: 0, ws: 0, commit: 0, prio: 8, suspended: false, eco: false }
    }
    fn file(n: &str) -> Arc<FileEntry> { Arc::new(FileEntry::new(n.into())) }
    fn snap() -> Snap {
        let (a, b, v) = (file("a"), file("b"), file(r"C:\Windows\System32\svchost.exe"));
        let svc = |n: &str, pid| Svc { name: n.into(), display: n.into(), pid, state: 4, group: "LocalService".into(), account: String::new() };
        Snap { procs: vec![p(10, 1, 1, "a.exe", &a, 1.0), p(11, 10, 2, "a.exe", &a, 2.0), p(12, 11, 3, "b.exe", &b, 9.0), p(20, 1, 1, "svchost.exe", &v, 0.0), p(5, 99, 9, "a.exe", &a, 0.5)],
            wins: vec![Win { hwnd: 7, pid: 10, title: "Окно".into(), hung: false }], svcs: Arc::new(vec![svc("x", 20), svc("y", 20)]), ..Default::default() }
    }
    #[test] fn numbers() { assert_eq!(num(1234567.89, 1), "1\u{a0}234\u{a0}567,9"); assert_eq!(num(-0.01, 1), "0,0"); assert_eq!(pct1(0.04), "0%"); assert_eq!(hms(3661), "1:01:01"); }
    #[test] fn grouping() {
        let s = snap();
        let v = processes(&s, &HashSet::new(), true, "", (C::Name, false));
        let n: Vec<&str> = v.iter().map(|r| &*r.name).collect();
        assert_eq!(n, ["Приложения (1)", "a (2)", "Фоновые процессы (2)", "a", "b", "Процессы Windows (1)", "Узел службы: локальная служба (2)"]);
        assert_eq!(v[1].pids, [10, 11]);
        assert_eq!(v[1].cpu, 3.0);
        assert_eq!(v[1].exp, Some(false));
        assert_eq!(v[3].exp, None);
    }
    #[test] fn fake_system_name() {
        let mut s = snap();
        let fake = file(r"C:\Windows\svchost.exe");
        let _ = fake.sig.set(Sig { trust: Trust::Unsigned, ..Default::default() });
        s.procs[3].st = Arc::new(Static { file: Some(fake), ..Default::default() });
        assert!(processes(&s, &HashSet::new(), true, "", (C::Name, false)).iter().all(|r| r.kind != 2));
        let real = file(r"D:\x\b.exe");
        let _ = real.sig.set(Sig { trust: Trust::Windows, ..Default::default() });
        s.procs[2].st = Arc::new(Static { file: Some(real), ..Default::default() });
        assert!(processes(&s, &HashSet::new(), true, "", (C::Name, false)).iter().any(|r| r.kind == 2 && r.name == "b"));
    }
    #[test] fn expand_sort_filter() {
        let s = snap();
        let e = HashSet::from([Key::App(10), Key::Group(1)]);
        let v = processes(&s, &e, true, "", (C::Cpu, true));
        assert_eq!(v[2].pids, [11]); // у дочерних та же сортировка
        assert_eq!(v[3].name, "Окно");
        assert_eq!(v[4].exp, Some(false));
        let f = processes(&s, &HashSet::new(), false, "b", (C::Cpu, true));
        assert_eq!(f.len(), 1);
        assert_eq!(processes(&s, &HashSet::new(), false, "", (C::Cpu, true))[0].name, "b");
    }
}
