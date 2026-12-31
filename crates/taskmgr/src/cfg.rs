//! Настройки (HKCU\Software\RustWin\TaskManager) и собственный журнал приложений.
use crate::sys::*;
use std::collections::HashMap;
use std::sync::Arc;
use windows::Win32::System::Registry::*;
use wingfx::reg::Key;

const PATH: &str = r"Software\RustWin\TaskManager";
const HIST: &str = r"Software\RustWin\TaskManager\History";
#[derive(Clone, PartialEq, Debug)]
pub struct Cfg { pub theme: u32, pub start: u32, pub speed: u32, pub top: bool, pub min_use: bool, pub hide_min: bool, pub full_name: bool, pub all_hist: bool, pub ask_eco: bool, pub group: bool, pub kernel: bool, pub logical: bool, pub nav: bool, pub pos: Option<(i32, i32, i32, i32, bool)>, pub cols: [String; 9] }
impl Default for Cfg { fn default() -> Cfg { Cfg { theme: 0, start: 0, speed: 1, top: false, min_use: false, hide_min: false, full_name: false, all_hist: false, ask_eco: true, group: true, kernel: false, logical: false, nav: true, pos: None, cols: Default::default() } } }
impl Cfg {
    pub fn load() -> Cfg {
        let d = Cfg::default();
        let Some(k) = Key::open(HKEY_CURRENT_USER, PATH) else { return d };
        let n = |s: &str, v: u32, max: u32| k.u32(s).map_or(v, |x| x.min(max));
        let b = |s: &str, v: bool| k.u32(s).map_or(v, |x| x != 0);
        let pos = k.str("Pos").and_then(|s| { let v: Vec<i32> = s.split(',').filter_map(|x| x.parse().ok()).collect(); if let [x, y, w, h, m] = v[..] { (w >= 300 && h >= 200).then_some((x, y, w, h, m != 0)) } else { None } });
        Cfg { theme: n("Theme", 0, 2), start: n("StartPage", 0, 6), speed: n("Speed", 1, 3), top: b("Topmost", false), min_use: b("MinimizeOnUse", false), hide_min: b("HideMinimized", false), full_name: b("FullName", false), all_hist: b("AllHistory", false), ask_eco: b("AskEco", true), group: b("Group", true), kernel: b("Kernel", false), logical: b("Logical", false), nav: b("Nav", true), pos, cols: std::array::from_fn(|i| k.str(&format!("Columns{i}")).unwrap_or_default()) }
    }
    pub fn save(&self) {
        let Ok(k) = Key::create(HKEY_CURRENT_USER, PATH, KEY_SET_VALUE) else { return };
        for (n, v) in [("Theme", self.theme), ("StartPage", self.start), ("Speed", self.speed), ("Topmost", self.top as u32), ("MinimizeOnUse", self.min_use as u32), ("HideMinimized", self.hide_min as u32), ("FullName", self.full_name as u32), ("AllHistory", self.all_hist as u32), ("AskEco", self.ask_eco as u32), ("Group", self.group as u32), ("Kernel", self.kernel as u32), ("Logical", self.logical as u32), ("Nav", self.nav as u32)] { k.set_u32(n, v); }
        if let Some(p) = self.pos { let _ = k.set_str("Pos", &format!("{},{},{},{},{}", p.0, p.1, p.2, p.3, p.4 as u8)); }
        for (i, c) in self.cols.iter().enumerate() { if !c.is_empty() { let _ = k.set_str(&format!("Columns{i}"), c); } }
    }
    pub fn period(&self) -> u32 { [500, 1000, 4000, 0][self.speed as usize & 3] }
}

/// Штатный журнал (SRUM) доступен только администратору, поэтому ведём свой — пока программа запущена.
#[derive(Clone)] pub struct Use { pub name: String, pub file: Option<Arc<FileEntry>>, pub path: String, pub cpu: i64, pub net: f64 }
#[derive(Default)] pub struct Usage { pub v: Vec<Use>, idx: HashMap<String, usize>, last: HashMap<(u32, i64), i64>, pub since: String }
pub fn today() -> String { let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }; format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear) }
impl Usage {
    pub fn load() -> Usage {
        let mut u = Usage { since: today(), ..Default::default() };
        if let Some(k) = Key::open(HKEY_CURRENT_USER, HIST) {
            for p in k.values() {
                let Some(s) = k.str(&p) else { continue };
                if p.is_empty() { u.since = s; continue; }
                let mut f = s.splitn(3, '|');
                if let (Some(c), Some(n), Some(name)) = (f.next().and_then(|x| x.parse().ok()), f.next().and_then(|x| x.parse().ok()), f.next()) { u.idx.insert(p.clone(), u.v.len()); u.v.push(Use { name: name.into(), file: None, path: p, cpu: c, net: n }); }
            }
        }
        u
    }
    pub fn add(&mut self, s: &Snap, dt: f64) {
        let mut now = HashMap::with_capacity(s.procs.len());
        for p in &s.procs {
            let Some(f) = &p.st.file else { continue };
            now.insert((p.pid, p.start), p.cpu_time);
            // Время до запуска программы нам неизвестно: считаем только прирост.
            let d = self.last.get(&(p.pid, p.start)).map_or(0, |l| (p.cpu_time - l).max(0));
            let i = match self.idx.get(&f.path) { Some(&i) => i, None => { self.idx.insert(f.path.clone(), self.v.len()); self.v.push(Use { name: String::new(), file: None, path: f.path.clone(), cpu: 0, net: 0.0 }); self.v.len() - 1 } };
            let u = &mut self.v[i];
            u.cpu += d;
            u.net += p.net * dt / 8.0;
            if u.file.is_none() { u.file = Some(f.clone()); }
            if let Some(inf) = f.info.get() { if u.name.is_empty() { u.name = if inf.desc.is_empty() { p.name.to_string() } else { inf.desc.clone() }; } }
        }
        self.last = now;
    }
    pub fn save(&self) {
        let Ok(k) = Key::create(HKEY_CURRENT_USER, HIST, KEY_SET_VALUE) else { return };
        let _ = k.set_str("", &self.since);
        for u in &self.v { if (u.cpu > 0 || u.net > 0.0) && !u.name.is_empty() { let _ = k.set_str(&u.path, &format!("{}|{}|{}", u.cpu, u.net.round(), u.name)); } }
    }
    pub fn clear(&mut self) {
        if let Ok(k) = Key::create(HKEY_CURRENT_USER, HIST, KEY_READ | KEY_SET_VALUE) { for n in k.values() { let _ = k.delete(&n); } }
        self.v.clear(); self.idx.clear(); self.since = today();
    }
}
pub fn packaged(p: &str) -> bool { let p = p.to_lowercase(); p.contains(r"\windowsapps\") || p.contains(r"\systemapps\") || p.ends_with("applicationframehost.exe") }
