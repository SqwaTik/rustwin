//! Что запоминает программа: закреплённое, число запусков, вид списка. Обычный текстовый файл.
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Store {
    pub pins: Vec<String>,
    /// Закреплённое менял сам пользователь — список Windows больше не подтягиваем.
    pub own_pins: bool,
    /// Время изменения списка закреплённого Windows, с которого снята копия.
    pub pins_stamp: u64,
    pub used: HashMap<String, (u32, u64)>,
}
pub fn dir() -> PathBuf { PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("RustWin") }
fn file() -> PathBuf { dir().join("start.txt") }

impl Store {
    pub fn load() -> Store { Self::parse(&std::fs::read_to_string(file()).unwrap_or_default()) }
    pub fn save(&self) {
        let _ = std::fs::create_dir_all(dir());
        let t = dir().join("start.tmp");
        if std::fs::write(&t, self.dump()).is_ok() { let _ = std::fs::rename(t, file()); }
    }
    pub fn parse(s: &str) -> Store {
        let mut r = Store::default();
        for l in s.lines() {
            let v: Vec<&str> = l.splitn(4, '\t').collect();
            match v[..] {
                ["pin", id] => r.pins.push(id.into()),
                ["own"] => r.own_pins = true,
                ["stamp", n] => r.pins_stamp = n.parse().unwrap_or(0),
                ["use", n, t, id] => { r.used.insert(id.into(), (n.parse().unwrap_or(0), t.parse().unwrap_or(0))); }
                _ => {}
            }
        }
        r
    }
    pub fn dump(&self) -> String {
        let mut s = format!("stamp\t{}\n", self.pins_stamp);
        if self.own_pins { s += "own\n"; }
        for p in &self.pins { s += &format!("pin\t{p}\n"); }
        let mut u: Vec<_> = self.used.iter().collect();
        u.sort();
        for (k, (n, t)) in u { s += &format!("use\t{n}\t{t}\t{k}\n"); }
        s
    }
    pub fn launched(&mut self, id: &str) {
        let e = self.used.entry(id.to_lowercase()).or_default();
        *e = (e.0 + 1, now());
        self.save();
    }
    pub fn pinned(&self, id: &str) -> bool { self.pins.iter().any(|p| p.eq_ignore_ascii_case(id)) }
    pub fn pin(&mut self, id: &str, on: bool) {
        self.pins.retain(|p| !p.eq_ignore_ascii_case(id));
        if on { self.pins.push(id.into()); }
        self.own_pins = true;
        self.save();
    }
    pub fn pin_first(&mut self, id: &str) {
        self.pins.retain(|p| !p.eq_ignore_ascii_case(id));
        self.pins.insert(0, id.into());
        self.own_pins = true;
        self.save();
    }
}
/// Время в единицах FILETIME.
pub fn now() -> u64 { ft(std::time::SystemTime::now()) }
pub fn ft(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100 + 116_444_736_000_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn survives_a_round_trip() {
        let mut s = Store { pins: vec!["A!App".into(), r"C:\x y\z.lnk".into()], own_pins: true, pins_stamp: 7, ..Default::default() };
        s.used.insert("a!app".into(), (3, 99));
        assert_eq!(Store::parse(&s.dump()), s);
        assert_eq!(Store::parse("мусор\nuse\tx\npin"), Store::default());
    }
}
