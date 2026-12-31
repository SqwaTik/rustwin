//! Таблица: колонки, сортировка, прокрутка, выделение. Одна на все страницы.
use crate::model::*;
use std::collections::HashSet;
use wingfx::*;

#[derive(Clone, Copy, PartialEq, Debug)] pub struct Col { pub c: C, pub w: f32, pub on: bool }
const fn c(c: C, w: f32) -> Col { Col { c, w, on: true } }
const fn o(c: C, w: f32) -> Col { Col { c, w, on: false } }
#[derive(Default)]
pub struct Table { pub cols: Vec<Col>, pub sort: Option<(C, bool)>, pub sx: f32, pub sy: f32, pub sel: Option<Key>, pub rows: Vec<Row>, pub exp: HashSet<Key>, pub view: f32, pub total_h: f32, pub total_w: f32 }

pub fn defaults(page: usize) -> Vec<Col> {
    use C::*;
    match page {
        0 => vec![c(Name, 234.0), o(Type, 150.0), c(Status, 120.0), o(Publisher, 150.0), o(Pid, 70.0), o(ProcName, 200.0), o(Cmd, 260.0), c(Cpu, 73.0), c(Mem, 73.0), c(Disk, 73.0), c(Net, 73.0), o(Signer, 170.0)],
        2 => vec![c(Name, 260.0), c(CpuTime, 107.0), c(Net, 107.0)],
        3 => vec![c(Name, 215.0), c(Publisher, 150.0), c(Status, 100.0), c(Impact, 130.0), o(Cmd, 300.0)],
        4 => vec![c(Name, 235.0), o(Pid, 70.0), c(Status, 120.0), c(Cpu, 73.0), c(Mem, 73.0), c(Disk, 73.0), c(Net, 73.0)],
        5 => vec![c(Name, 150.0), c(Pid, 80.0), c(Status, 100.0), c(User, 110.0), c(Cpu, 40.0), c(Mem, 100.0), c(Arch, 80.0), c(Desc, 220.0), o(Session, 70.0), o(CpuTime, 80.0), o(Ws, 100.0), o(Commit, 100.0), o(Prio, 110.0), o(Handles, 90.0), o(Threads, 70.0), o(Path, 300.0), o(Cmd, 300.0), o(Elevated, 100.0)],
        6 => vec![c(Name, 170.0), c(Pid, 80.0), c(Desc, 270.0), c(Status, 100.0), c(Group, 150.0)],
        8 => vec![c(Name, 200.0), c(Added, 112.0), c(Note, 260.0), c(Type, 140.0), c(Signer, 170.0), c(Status, 90.0), c(Path, 420.0)],
        _ => vec![],
    }
}
pub fn head(c: C, page: usize) -> &'static str {
    use C::*;
    match c {
        Name => if page == 4 { "Пользователь" } else { "Имя" }, Status => "Состояние", Cpu => "ЦП", Mem => if page == 5 { "Память (активный частный рабочий набор)" } else { "Память" }, Disk => "Диск", Net => "Сеть", Type => "Тип", Publisher => "Издатель",
        Pid => "ИД процесса", ProcName => "Имя процесса", Cmd => "Командная строка", Impact => "Влияние на запуск", User => "Имя пользователя", Arch => "Архитектура", Desc => "Описание", Group => "Группа",
        Session => "ИД сеанса", CpuTime => "Время ЦП", Ws => "Рабочий набор (память)", Commit => "Выделенная память", Prio => "Базовый приоритет", Handles => "Дескрипторы", Threads => "Потоки", Path => if page == 8 { "Файл" } else { "Путь к образу" }, Added => "Добавлено", Signer => "Кем подписано", Note => "На что обратить внимание", Elevated => "С повышенными правами",
    }
}
pub fn right(c: C, page: usize) -> bool { matches!(c, C::Cpu | C::Mem | C::Disk | C::Net | C::CpuTime | C::Ws | C::Commit | C::Handles | C::Threads | C::Session) || (page == 0 && c == C::Pid) }
/// Первая сортировка по числам — от большего к меньшему.
pub fn desc_first(c: C) -> bool { matches!(c, C::Cpu | C::Mem | C::Disk | C::Net | C::CpuTime | C::Ws | C::Commit | C::Handles | C::Threads | C::Added) }

pub fn row_h(r: &Row) -> f32 { if matches!(r.key, Key::Group(_)) { 40.0 } else { 28.0 } }
impl Table {
    pub fn new(page: usize) -> Table { Table { cols: defaults(page), ..Default::default() } }
    pub fn measure(&mut self, view_w: f32, view_h: f32) {
        self.view = view_h;
        self.total_h = self.rows.iter().map(row_h).sum();
        self.total_w = self.cols.iter().filter(|c| c.on).map(|c| c.w).sum();
        self.sy = self.sy.clamp(0.0, (self.total_h - view_h).max(0.0));
        self.sx = self.sx.clamp(0.0, (self.total_w - view_w).max(0.0));
    }
    pub fn sel_idx(&self) -> Option<usize> { let k = self.sel?; self.rows.iter().position(|r| r.key == k) }
    pub fn sel_row(&self) -> Option<&Row> { self.sel_idx().map(|i| &self.rows[i]) }
    pub fn reveal(&mut self, i: usize) {
        let y: f32 = self.rows[..i].iter().map(row_h).sum();
        let h = row_h(&self.rows[i]);
        if y < self.sy { self.sy = y; } else if y + h > self.sy + self.view { self.sy = y + h - self.view; }
    }
    pub fn save(&self) -> String { self.cols.iter().map(|c| format!("{:?}:{}:{}", c.c, c.w.round(), c.on as u8)).collect::<Vec<_>>().join(";") }
    /// Ширины и видимость из строки реестра; незнакомые колонки пропускаем.
    pub fn load(&mut self, s: &str) {
        for p in s.split(';') {
            let v: Vec<&str> = p.split(':').collect();
            if let [n, wd, on] = v[..] { if let (Some(c), Ok(wd)) = (self.cols.iter_mut().find(|c| format!("{:?}", c.c) == n), wd.parse::<f32>()) { c.w = wd.clamp(40.0, 1200.0); c.on = on == "1" || c.c == C::Name; } }
        }
    }
}
/// Уровень «нагрева» 0..5. Первый порог (1 % ЦП, 1 % памяти) и первые два цвета сняты с оригинала, остальные подобраны.
pub fn level(c: C, r: &Row) -> usize {
    let (v, t): (f64, [f64; 5]) = match c {
        C::Cpu => (r.cpu as f64, [1.0, 20.0, 40.0, 60.0, 80.0]),
        C::Mem => (r.mem as f64 / 1048576.0, [160.0, 1600.0, 3200.0, 4800.0, 6400.0]),
        C::Disk => (r.disk / 1048576.0, [1.0, 15.0, 60.0, 200.0, 500.0]),
        C::Net => (r.net / 1e6, [1.0, 15.0, 60.0, 200.0, 500.0]),
        _ => return 0,
    };
    t.iter().filter(|&&x| v >= x).count()
}
pub fn heat(l: usize, t: &Theme) -> u32 {
    if t.dark { [0xFF10243D, 0xFF06336C, 0xFF00488F, 0xFF005BAE, 0xFF006CC8, 0xFF0078D7][l] } else { [0xFFE5F1FB, 0xFFC2E0F7, 0xFF99CCF1, 0xFF6BB5EA, 0xFF409FE3, 0xFF2490DF][l] }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn cols_roundtrip() {
        let mut t = Table::new(0);
        t.cols[0].w = 300.0; t.cols[3].on = true;
        let s = t.save();
        let mut u = Table::new(0);
        u.load(&s); u.load("мусор;Name:abc:0;Нет:1:1");
        assert_eq!(u.cols, t.cols);
    }
}
