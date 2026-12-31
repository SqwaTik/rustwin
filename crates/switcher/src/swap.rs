//! Подмена программ. Диспетчер задач — через «Image File Execution Options», «Пуск» — автозапуском,
//! Проводник — командой «открыть» для папок в ветке пользователя. Системные файлы не изменяются,
//! возврат — удаление своих параметров.
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::reg::Key;
use wingfx::w;

/// Как включается замена: подмена программы самой Windows, своя программа, которая живёт в фоне,
/// команда «открыть» для папок (подменять explorer.exe нельзя: он же рисует рабочий стол)
/// или обычная программа для файлов, которую пользователь выбирает «по умолчанию».
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Kind { Ifeo, Auto, Shell, Files }
/// `target` — имя подменяемой программы или класс окна нашей; `args` — для автозапуска, `demo` — для «Посмотреть».
pub struct Mod { pub name: &'static str, pub hint: &'static str, pub glyph: u32, pub kind: Kind, pub target: &'static str, pub exe: &'static str, pub args: &'static str, pub demo: &'static str, pub ext: &'static [&'static str], pub data: &'static [u8] }
macro_rules! exe { ($n:literal) => { include_bytes!(concat!("../../../dist/", $n)) } }
/// Имя нашего файла не должно совпадать с оригиналом, иначе подмена зациклится на себе.
pub const MODS: &[Mod] = &[
    Mod { name: "Диспетчер задач", hint: "Ctrl + Shift + Esc и меню кнопки «Пуск»", glyph: 0xE9D9, kind: Kind::Ifeo, target: "taskmgr.exe", exe: "RustTaskManager.exe", args: "", demo: "", ext: &[], data: exe!("RustTaskManager.exe") },
    Mod { name: "Пуск, поиск и «Выполнить»", hint: "Win, кнопка «Пуск», Win + S, Win + R", glyph: 0xE721, kind: Kind::Auto, target: "RustWinStart", exe: "RustStart.exe", args: "", demo: "/try", ext: &[], data: exe!("RustStart.exe") },
    Mod { name: "Панель задач", hint: "Кнопки программ, значки у часов, часы", glyph: 0xE90E, kind: Kind::Auto, target: "RustWinBar", exe: "RustBar.exe", args: "/run", demo: "/try", ext: &[], data: exe!("RustBar.exe") },
    Mod { name: "Проводник", hint: "Папки, диски и Win + E", glyph: 0xEC50, kind: Kind::Shell, target: "RustWinExplorer", exe: "RustExplorer.exe", args: "", demo: "", ext: &[], data: exe!("RustExplorer.exe") },
    Mod { name: "Блокнот", hint: "Команда notepad и текстовые файлы", glyph: 0xE70B, kind: Kind::Ifeo, target: "notepad.exe", exe: "RustNotepad.exe", args: "", demo: "/new", ext: &[".txt", ".log", ".ini", ".md"], data: exe!("RustNotepad.exe") },
    Mod { name: "Фотографии", hint: "PNG, JPG, GIF, WebP, BMP и другие картинки", glyph: 0xEB9F, kind: Kind::Files, target: "RustWinPhotos", exe: "RustPhotos.exe", args: "", demo: "", ext: &[".png", ".jpg", ".jpeg", ".gif", ".bmp", ".webp", ".tif", ".tiff"], data: exe!("RustPhotos.exe") },
    Mod { name: "Снимки экрана", hint: "Win + Shift + S", glyph: 0xE8C6, kind: Kind::Auto, target: "RustWinSnip", exe: "RustSnip.exe", args: "/run", demo: "/snip", ext: &[], data: exe!("RustSnip.exe") },
    Mod { name: "Буфер обмена", hint: "История скопированного, Win + V", glyph: 0xF0E3, kind: Kind::Auto, target: "RustWinClip", exe: "RustClip.exe", args: "/run", demo: "/try", ext: &[], data: exe!("RustClip.exe") },
];
/// Версия из ресурсов программы.
pub type Ver = [u16; 3];
pub fn ver(b: &[u8]) -> Option<Ver> {
    let i = b.windows(8).position(|w| w == [0xBD, 0x04, 0xEF, 0xFE, 0, 0, 1, 0])?;
    let g = |o: usize| b.get(i + o..i + o + 2).map(|x| u16::from_le_bytes([x[0], x[1]]));
    Some([g(10)?, g(8)?, g(14)?])
}
/// Что открывает наш Проводник: раздел, действие и чем его вызывать.
const SHELL: &[(&str, &str, &str)] = &[
    ("Directory", "open", "\"%1\""), ("Drive", "open", "\"%1\""),
    // Кнопка на панели задач и Win + E.
    (r"CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}", "opennewwindow", ""),
    // «Этот компьютер» на рабочем столе.
    (r"CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}", "open", "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"),
];
#[derive(Clone, PartialEq, Debug)] pub enum State { Windows, Rust, Other(String), Broken }

/// Где лежат настройки и программы. В тестах — безопасная ветка пользователя и временная папка.
pub struct Place { pub root: HKEY, pub ifeo: String, pub own: String, pub dir: PathBuf, pub run: String, pub allow: String, pub home: PathBuf, pub classes: String, pub prev: String, pub caps: String, pub reg: String, pub live: bool }
impl Place {
    /// Program Files: обычная программа не сможет подменить файл, который запускает система.
    pub fn system() -> Place { if let Some(h) = std::env::var_os("RUSTWIN_HOME") { return Place::sandbox("Ui", Path::new(&h)); } Place { root: HKEY_LOCAL_MACHINE, ifeo: r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options".into(), own: r"SOFTWARE\RustWin\Previous".into(), dir: Path::new(&std::env::var("ProgramFiles").unwrap_or(r"C:\Program Files".into())).join("RustWin"),
        run: r"Software\Microsoft\Windows\CurrentVersion\Run".into(), allow: r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run".into(), home: home(), classes: r"Software\Classes".into(), prev: r"Software\RustWin\Previous".into(), caps: r"Software\RustWin\Capabilities".into(), reg: r"Software\RegisteredApplications".into(), live: true } }
    /// Песочница: свои ветка реестра и папка, настоящие настройки не затрагиваются.
    pub fn sandbox(n: &str, d: &Path) -> Place { let k = |s: &str| format!(r"Software\RustWin\Test{n}\{s}"); Place { root: HKEY_CURRENT_USER, ifeo: k("Ifeo"), own: k("Prev"), dir: d.join("pf"), run: k("Run"), allow: k("Allow"), home: d.join("home"), classes: k("Classes"), prev: k("Saved"), caps: k("Capabilities"), reg: k("Registered"), live: false } }
    pub fn file(&self, m: &Mod) -> PathBuf { if m.kind != Kind::Ifeo { &self.home } else { &self.dir }.join(m.exe) }
    fn key(&self, m: &Mod) -> String { format!(r"{}\{}", self.ifeo, m.target) }
    fn command(&self, m: &Mod) -> String { format!("\"{}\" {}", self.file(m).display(), m.args).trim().into() }
    fn prog(m: &Mod) -> String { m.exe.replace("Rust", "RustWin.").replace(".exe", "") }
    /// Записывает программу в список тех, кого можно выбрать «по умолчанию». Сам выбор Windows доверяет только пользователю.
    pub fn assoc(&self, m: &Mod) -> Result<(), u32> {
        if m.ext.is_empty() { return Ok(()); }
        let (id, f) = (Self::prog(m), self.file(m));
        let set = |k: String, n: &str, v: &str| Key::create(HKEY_CURRENT_USER, &k, KEY_SET_VALUE).and_then(|k| k.set_str(n, v)).map_err(code);
        let c = format!(r"{}\{id}", self.classes);
        set(c.clone(), "", if m.kind == Kind::Files { "Изображение" } else { "Текстовый документ" })?;
        set(format!(r"{c}\DefaultIcon"), "", &format!("\"{}\",0", f.display()))?;
        set(format!(r"{c}\shell\open\command"), "", &format!("\"{}\" \"%1\"", f.display()))?;
        let k = format!(r"{}\{id}", self.caps);
        set(k.clone(), "ApplicationName", &format!("{} на Rust", m.name))?;
        set(k.clone(), "ApplicationDescription", m.hint)?;
        for e in m.ext { set(format!(r"{k}\FileAssociations"), e, &id)?; set(format!(r"{}\{e}\OpenWithProgids", self.classes), &id, "")?; }
        set(self.reg.clone(), &id, &k)?;
        self.told();
        Ok(())
    }
    pub fn unassoc(&self, m: &Mod) {
        if m.ext.is_empty() { return; }
        let id = Self::prog(m);
        if let Some(k) = Key::open_sam(HKEY_CURRENT_USER, &self.reg, KEY_SET_VALUE) { let _ = k.delete(&id); }
        for k in [format!(r"{}\{id}", self.classes), format!(r"{}\{id}", self.caps)] { unsafe { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(w(&k).as_ptr())); } }
        for e in m.ext { let k = format!(r"{}\{e}\OpenWithProgids", self.classes); if let Some(k) = Key::open_sam(HKEY_CURRENT_USER, &k, KEY_SET_VALUE) { let _ = k.delete(&id); } self.tidy(&k); }
        self.tidy(&self.caps);
        self.told();
    }
    fn listed(&self, m: &Mod) -> bool { Key::open(HKEY_CURRENT_USER, &self.reg).and_then(|k| k.str(&Self::prog(m))).is_some() }
    /// Открываются ли файлы нашей программой: это решает пользователь в «Параметрах».
    pub fn is_default(&self, m: &Mod) -> bool {
        use windows::Win32::UI::Shell::*;
        let Some(e) = m.ext.first() else { return true };
        let (mut b, mut n) = ([0u16; 600], 600u32);
        unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_EXECUTABLE, PCWSTR(w(e).as_ptr()), PCWSTR::null(), Some(windows::core::PWSTR(b.as_mut_ptr())), &mut n).is_ok() && String::from_utf16_lossy(&b[..n.saturating_sub(1) as usize]).eq_ignore_ascii_case(&self.file(m).to_string_lossy()) }
    }
    /// Страница «Параметров», где эту программу можно выбрать «по умолчанию».
    pub fn choose(&self, m: &Mod) -> String { format!("ms-settings:defaultapps?registeredAppUser={}", Self::prog(m)) }
    /// Какая версия стоит сейчас.
    pub fn installed(&self, m: &Mod) -> Option<Ver> { std::fs::read(self.file(m)).ok().and_then(|b| ver(&b)) }
    /// Удаляет файлы программ, которые при выключении ещё работали.
    pub fn sweep(&self) {
        let _ = std::fs::remove_dir_all(self.home.join("try"));
        for m in MODS { let f = self.file(m); let _ = std::fs::remove_file(f.with_extension("old")); if m.kind != Kind::Ifeo && self.state(m) == State::Windows { let _ = std::fs::remove_file(f); } }
        let _ = std::fs::remove_dir(&self.home);
    }
    /// Все параметры, которые включают наш Проводник: раздел, имя, значение.
    fn wants(&self, m: &Mod) -> Vec<(String, &'static str, String)> {
        SHELL.iter().flat_map(|(c, verb, arg)| {
            let k = format!(r"{}\{c}\shell", self.classes);
            // Пустой DelegateExecute перекрывает системный: иначе Windows откроет папку сама.
            let mut v = vec![(format!(r"{k}\{verb}\command"), "", format!("{} {arg}", self.command(m)).trim().to_string()), (format!(r"{k}\{verb}\command"), "DelegateExecute", String::new())];
            if *verb == "open" { v.push((k, "", "open".into())); }
            v
        }).collect()
    }
    fn shell_state(&self, m: &Mod) -> State {
        let v = self.wants(m);
        let get = |k: &str, n: &str| Key::open(HKEY_CURRENT_USER, k).and_then(|k| k.str(n));
        let n = v.iter().filter(|(k, n, x)| get(k, n).as_ref() == Some(x)).count();
        if n == v.len() && self.file(m).is_file() { return State::Rust; }
        // Есть хоть одна наша команда — включено не полностью.
        if v.iter().any(|(k, n, x)| n.is_empty() && x != "open" && get(k, n).as_ref() == Some(x)) { return State::Broken; }
        // Другой файловый менеджер: его действие по умолчанию для папок.
        let k = format!(r"{}\Directory\shell", self.classes);
        match get(&k, "").filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none")) { Some(d) => State::Other(get(&format!(r"{k}\{d}\command"), "").unwrap_or(d)), None => State::Windows }
    }
    fn shell_apply(&self, m: &Mod) -> Result<(), u32> {
        self.put(m)?;
        let own = Key::create(HKEY_CURRENT_USER, &self.prev, KEY_READ | KEY_SET_VALUE).map_err(code)?;
        for (k, n, x) in self.wants(m) {
            let k2 = Key::create(HKEY_CURRENT_USER, &k, KEY_READ | KEY_SET_VALUE).map_err(code)?;
            // Чужое значение запоминаем как есть, чтобы вернуть.
            if let Some((ty, b)) = k2.bytes(n) { if k2.str(n).as_ref() != Some(&x) { own.set(&format!("{k}|{n}"), REG_VALUE_TYPE(ty), &b).map_err(code)?; } }
            k2.set_str(n, &x).map_err(code)?;
        }
        self.tidy(&self.prev);
        self.told();
        Ok(())
    }
    fn shell_revert(&self, m: &Mod) -> Result<(), u32> {
        let own = Key::open_sam(HKEY_CURRENT_USER, &self.prev, KEY_READ | KEY_SET_VALUE);
        let mut r = Ok(());
        for (k, n, x) in self.wants(m) {
            let Some(k2) = Key::open_sam(HKEY_CURRENT_USER, &k, KEY_READ | KEY_SET_VALUE) else { continue };
            // Если значение после нас поменяла другая программа, оно уже не наше.
            if k2.str(n).as_ref() == Some(&x) {
                let id = format!("{k}|{n}");
                let e = match own.as_ref().and_then(|o| o.bytes(&id)) { Some((ty, b)) => k2.set(n, REG_VALUE_TYPE(ty), &b), None => k2.delete(n) };
                if let Err(e) = e { r = Err(e.0); }
                if let Some(o) = &own { let _ = o.delete(&id); }
            }
            drop(k2);
            self.tidy(&k);
        }
        drop(own);
        self.tidy(&self.prev);
        self.told();
        r?;
        if self.live { close(m, &self.file(m))?; }
        for e in ["exe", "old"] { let _ = std::fs::remove_file(self.file(m).with_extension(e)); }
        for f in std::fs::read_dir(&self.home).into_iter().flatten().flatten() { let n = f.file_name().to_string_lossy().to_lowercase(); if n.starts_with("index-") && (n.ends_with(".bin") || n.ends_with(".tmp")) { let _ = std::fs::remove_file(f.path()); } }
        if self.live { unsafe { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(w(r"Software\RustWin\Explorer").as_ptr())); } }
        let _ = std::fs::remove_dir(&self.home);
        Ok(())
    }
    /// Убирает пустые разделы снизу вверх; разделы с чужими параметрами остаются.
    fn tidy(&self, k: &str) {
        let mut k = k;
        while k.contains('\\') && !k.eq_ignore_ascii_case(&self.classes) {
            let Some(h) = Key::open(HKEY_CURRENT_USER, k) else { return };
            if !h.values().is_empty() || !h.subkeys().is_empty() { return; }
            drop(h);
            unsafe { if RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(w(k).as_ptr())) != ERROR_SUCCESS { return; } }
            let Some((up, _)) = k.rsplit_once('\\') else { return };
            k = up;
        }
    }
    /// Рабочий стол должен перечитать, чем открывать папки.
    fn told(&self) { if self.live { unsafe { windows::Win32::UI::Shell::SHChangeNotify(windows::Win32::UI::Shell::SHCNE_ASSOCCHANGED, windows::Win32::UI::Shell::SHCNF_IDLIST, None, None); } } }
    pub fn state(&self, m: &Mod) -> State {
        if m.kind == Kind::Files { return if !self.listed(m) { State::Windows } else if self.file(m).is_file() { State::Rust } else { State::Broken }; }
        if m.kind == Kind::Shell { return self.shell_state(m); }
        if m.kind == Kind::Auto {
            let Some(s) = Key::open(HKEY_CURRENT_USER, &self.run).and_then(|k| k.str(m.target)) else { return State::Windows };
            // Нечётный первый байт — автозапуск выключен в диспетчере задач.
            let off = Key::open(HKEY_CURRENT_USER, &self.allow).and_then(|k| k.bytes(m.target)).is_some_and(|b| b.1.first().is_some_and(|x| x & 1 == 1));
            return if !off && s == self.command(m) && self.file(m).is_file() && (!self.live || window(m).is_some()) { State::Rust } else { State::Broken };
        }
        let k = Key::open(self.root, &self.key(m));
        // С включённым фильтром Windows смотрит только во вложенные разделы и до подмены не доходит.
        let filter = k.as_ref().and_then(|k| k.u32("UseFilter")).unwrap_or(0) != 0;
        match k.and_then(|k| k.str("Debugger")).filter(|s| !s.is_empty()) {
            None => State::Windows,
            Some(s) if s.eq_ignore_ascii_case(&self.command(m)) => if !filter && self.dir.join(m.exe).is_file() { State::Rust } else { State::Broken },
            Some(s) => State::Other(s),
        }
    }
    /// Кладёт встроенную программу на место; более новую, пришедшую с обновлением, не трогает.
    pub fn put(&self, m: &Mod) -> Result<PathBuf, u32> {
        let have = std::fs::read(self.file(m)).ok();
        if have.as_deref() == Some(m.data) || have.as_deref().and_then(ver) > ver(m.data) { return Ok(self.file(m)); }
        self.write(m, m.data)
    }
    pub fn write(&self, m: &Mod, data: &[u8]) -> Result<PathBuf, u32> {
        let f = self.file(m);
        std::fs::create_dir_all(f.parent().unwrap()).map_err(io)?;
        replace(&f, data).map_err(io)?;
        Ok(f)
    }
    /// Ставит новую версию поверх старой; фоновую программу перезапускает.
    pub fn update(&self, m: &Mod, data: &[u8]) -> Result<(), u32> {
        let run = self.live && m.kind == Kind::Auto && window(m).is_some();
        if run { quit(m)?; }
        let r = self.write(m, data).map(|_| ());
        if run { start(m, &self.file(m))?; }
        r
    }
    /// Для `Kind::Ifeo` это часть, которой нужны права администратора; файлы закрепляет отдельно `assoc`.
    pub fn apply(&self, m: &Mod) -> Result<(), u32> {
        match m.kind {
            Kind::Shell => self.shell_apply(m),
            Kind::Files => { self.put(m)?; self.assoc(m) }
            Kind::Auto => {
                if self.live { quit(m)?; }
                let f = self.put(m)?;
                Key::create(HKEY_CURRENT_USER, &self.run, KEY_SET_VALUE).and_then(|k| k.set_str(m.target, &self.command(m))).map_err(code)?;
                if let Some(k) = Key::open_sam(HKEY_CURRENT_USER, &self.allow, KEY_SET_VALUE) { let _ = k.delete(m.target); }
                if self.live { start(m, &f) } else { Ok(()) }
            }
            Kind::Ifeo => {
                self.put(m)?;
                let own = |n: &str, v: &str| Key::create(self.root, &self.own, KEY_SET_VALUE).and_then(|k| k.set_str(n, v)).map_err(code);
                // Чужую подмену (например, Process Hacker) запоминаем, чтобы потом вернуть.
                if let State::Other(s) = self.state(m) { own(m.target, &s)?; }
                let k = Key::create(self.root, &self.key(m), KEY_READ | KEY_SET_VALUE).map_err(code)?;
                // У Блокнота Windows держит здесь фильтр, который уводит в версию из Store.
                if let Some(v) = k.u32("UseFilter").filter(|v| *v != 0) { own(&format!("{}|UseFilter", m.target), &v.to_string())?; k.set(FILTER, REG_DWORD, &0u32.to_le_bytes()).map_err(code)?; }
                k.set_str("Debugger", &self.command(m)).map_err(code)
            }
        }
    }
    pub fn revert(&self, m: &Mod) -> Result<(), u32> {
        if !matches!(self.state(m), State::Rust | State::Broken) { return Ok(()); }
        match m.kind {
            Kind::Shell => return self.shell_revert(m),
            Kind::Files => self.unassoc(m),
            Kind::Auto => {
                // Сначала убираем автозапуск: даже если программа не закроется, после входа вернётся Windows.
                Key::open_sam(HKEY_CURRENT_USER, &self.run, KEY_READ | KEY_SET_VALUE).ok_or(5u32)?.delete(m.target).map_err(code)?;
                if let Some(k) = Key::open_sam(HKEY_CURRENT_USER, &self.allow, KEY_SET_VALUE) { let _ = k.delete(m.target); }
                if self.live { quit(m)?; }
                if m.target == "RustWinStart" { let _ = std::fs::remove_file(self.home.join("apps.txt")); }
            }
            Kind::Ifeo => {
                let k = Key::open_sam(self.root, &self.key(m), KEY_READ | KEY_SET_VALUE).ok_or(5u32)?;
                let own = Key::open_sam(self.root, &self.own, KEY_READ | KEY_SET_VALUE);
                let take = |n: &str| own.as_ref().and_then(|o| { let v = o.str(n); if v.is_some() { let _ = o.delete(n); } v });
                match take(m.target) { Some(p) => k.set_str("Debugger", &p), None => k.delete("Debugger") }.map_err(code)?;
                if let Some(v) = take(&format!("{}|UseFilter", m.target)).and_then(|v| v.parse::<u32>().ok()) { k.set(FILTER, REG_DWORD, &v.to_le_bytes()).map_err(code)?; }
                // Раздел с чужими параметрами (приоритет и т. п.) не трогаем.
                let drop_if_empty = |k: Key, p: &str| { if k.values().is_empty() && k.subkeys().is_empty() { drop(k); unsafe { let _ = RegDeleteKeyW(self.root, PCWSTR(w(p).as_ptr())); } } };
                drop_if_empty(k, &self.key(m));
                if let Some(o) = own { drop_if_empty(o, &self.own); }
            }
        }
        // Сторож панели задач закрывается чуть позже самой панели, поэтому файл освобождается не сразу.
        for e in ["exe", "old"] { let f = self.file(m).with_extension(e); for _ in 0..30 { if !f.exists() || std::fs::remove_file(&f).is_ok() || !self.live { break; } std::thread::sleep(std::time::Duration::from_millis(100)); } }
        let _ = std::fs::remove_dir(self.file(m).parent().unwrap());
        Ok(())
    }
}
const FILTER: &str = "UseFilter";
fn io(e: std::io::Error) -> u32 { e.raw_os_error().unwrap_or(31) as u32 }
/// Работающую программу перезаписать нельзя, но можно переименовать. Если запись сорвётся, старая вернётся на место.
pub fn replace(f: &Path, data: &[u8]) -> std::io::Result<()> {
    let (new, mut old) = (f.with_extension("new"), f.with_extension("old"));
    std::fs::write(&new, data)?;
    if f.exists() {
        // Прошлая копия может ещё работать — тогда берём другое имя.
        let mut n = 1; while old.exists() && std::fs::remove_file(&old).is_err() { n += 1; old = f.with_extension(format!("old{n}")); }
        std::fs::rename(f, &old)?;
    }
    if let Err(e) = std::fs::rename(&new, f) { let _ = std::fs::rename(&old, f); let _ = std::fs::remove_file(&new); return Err(e); }
    let _ = std::fs::remove_file(&old);
    Ok(())
}
fn code(e: WIN32_ERROR) -> u32 { e.0 }
pub fn home() -> PathBuf { PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("RustWin") }
fn window(m: &Mod) -> Option<HWND> { unsafe { FindWindowW(PCWSTR(w(m.target).as_ptr()), None).ok() } }
/// Просит фоновую программу выйти и ждёт, пока она освободит файл и клавиши.
fn quit(m: &Mod) -> Result<(), u32> {
    unsafe {
        let Some(h) = window(m) else { return Ok(()) };
        let mut p = 0;
        GetWindowThreadProcessId(h, Some(&mut p));
        let t = OpenProcess(PROCESS_SYNCHRONIZE, false, p);
        let _ = PostMessageW(Some(h), WM_APP + 0x13, WPARAM(0), LPARAM(0));
        let Ok(t) = t else { return Err(5) };
        let r = WaitForSingleObject(t, 5000);
        let _ = CloseHandle(t);
        if r == WAIT_OBJECT_0 { Ok(()) } else { Err(ERROR_BUSY.0) }
    }
}
/// Закрывает окна нашего Проводника и ждёт, пока он сохранит индекс и освободит файл.
fn close(_: &Mod, f: &Path) -> Result<(), u32> {
    let find = || unsafe { FindWindowW(windows::core::w!("RustWinExplorer"), None).ok() };
    let Some(h) = find() else { return Ok(()) };
    unsafe {
        let mut p = 0;
        GetWindowThreadProcessId(h, Some(&mut p));
        let t = OpenProcess(PROCESS_SYNCHRONIZE, false, p).map_err(|_| 5u32)?;
        let _ = std::process::Command::new(f).arg("/quit").spawn();
        let r = WaitForSingleObject(t, 10000);
        let _ = CloseHandle(t);
        if r == WAIT_OBJECT_0 { Ok(()) } else { Err(ERROR_BUSY.0) }
    }
}
/// Запускает фоновую программу с обычными правами: всё, что откроют из неё, унаследует их же.
fn start(m: &Mod, f: &Path) -> Result<(), u32> {
    let admin = unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() };
    if !admin || !as_user(f, m.args) { std::process::Command::new(f).args(m.args.split_whitespace()).spawn().map_err(io)?; }
    for _ in 0..100 { if window(m).is_some() { return Ok(()); } std::thread::sleep(std::time::Duration::from_millis(50)); }
    Err(ERROR_TIMEOUT.0)
}
/// Запуск с правами рабочего стола, когда «Ржавчину» открыли от имени администратора.
fn as_user(f: &Path, args: &str) -> bool {
    use windows::Win32::Security::*;
    unsafe {
        let mut p = 0; GetWindowThreadProcessId(GetShellWindow(), Some(&mut p));
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p) else { return false };
        let (mut t, mut d) = (HANDLE::default(), HANDLE::default());
        let ok = OpenProcessToken(h, TOKEN_DUPLICATE, &mut t).is_ok() && DuplicateTokenEx(t, TOKEN_ALL_ACCESS, None, SecurityImpersonation, TokenPrimary, &mut d).is_ok() && {
            let mut c = w(&format!("\"{}\" {args}", f.display()));
            let (s, mut i) = (STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() }, PROCESS_INFORMATION::default());
            let ok = CreateProcessWithTokenW(d, CREATE_PROCESS_LOGON_FLAGS(0), PCWSTR::null(), Some(windows::core::PWSTR(c.as_mut_ptr())), PROCESS_CREATION_FLAGS(0), None, PCWSTR::null(), &s, &mut i).is_ok();
            if ok { let _ = CloseHandle(i.hProcess); let _ = CloseHandle(i.hThread); }
            ok
        };
        for x in [h, t, d] { if !x.is_invalid() { let _ = CloseHandle(x); } }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn place(n: &str) -> Place { Place::sandbox(n, &std::env::temp_dir().join(format!("rustwin-test-{n}"))) }
    fn clean(p: &Place, n: &str) { unsafe { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(w(&format!(r"Software\RustWin\Test{n}")).as_ptr())); } for d in [&p.dir, &p.home] { let _ = std::fs::remove_dir_all(d); } }
    #[test] fn apply_and_revert_leave_no_trace() {
        let p = place("A"); clean(&p, "A"); let m = &MODS[0];
        assert_eq!(p.state(m), State::Windows);
        p.apply(m).unwrap(); assert_eq!(p.state(m), State::Rust);
        assert_eq!(std::fs::read(p.dir.join(m.exe)).unwrap(), m.data);
        p.apply(m).unwrap(); assert_eq!(p.state(m), State::Rust);
        p.revert(m).unwrap(); assert_eq!(p.state(m), State::Windows);
        assert!(Key::open(p.root, &p.key(m)).is_none() && !p.dir.exists());
        p.revert(m).unwrap(); clean(&p, "A");
    }
    #[test] fn foreign_settings_survive() {
        let p = place("B"); clean(&p, "B"); let m = &MODS[0];
        let k = Key::create(p.root, &p.key(m), KEY_READ | KEY_SET_VALUE).unwrap();
        k.set_u32("Other", 7); k.set_str("Debugger", r"C:\hacker.exe").unwrap();
        p.revert(m).unwrap(); assert_eq!(p.state(m), State::Other(r"C:\hacker.exe".into()));
        p.apply(m).unwrap(); assert_eq!(p.state(m), State::Rust);
        p.apply(m).unwrap(); p.revert(m).unwrap();
        assert_eq!(p.state(m), State::Other(r"C:\hacker.exe".into())); assert_eq!(k.u32("Other"), Some(7));
        clean(&p, "B");
    }
    #[test] fn missing_file_is_reported_and_reverted() {
        let p = place("C"); clean(&p, "C"); let m = &MODS[0];
        p.apply(m).unwrap(); std::fs::remove_file(p.dir.join(m.exe)).unwrap();
        assert_eq!(p.state(m), State::Broken); p.revert(m).unwrap(); assert_eq!(p.state(m), State::Windows);
        clean(&p, "C");
    }
    #[test] fn autostart_and_back() {
        let p = place("D"); clean(&p, "D"); let m = MODS.iter().find(|m| m.kind == Kind::Auto).unwrap();
        let run = Key::create(p.root, &p.run, KEY_READ | KEY_SET_VALUE).unwrap();
        let allow = Key::create(p.root, &p.allow, KEY_READ | KEY_SET_VALUE).unwrap();
        run.set_str("Other", "x").unwrap();
        assert_eq!(p.state(m), State::Windows);
        p.apply(m).unwrap(); assert_eq!(p.state(m), State::Rust);
        assert_eq!(std::fs::read(p.home.join(m.exe)).unwrap(), m.data);
        // Выключили в автозагрузке: видно, что замена не сработает, и повторное включение это чинит.
        allow.set(m.target, REG_BINARY, &[3, 0, 0, 0]).unwrap(); assert_eq!(p.state(m), State::Broken);
        p.apply(m).unwrap(); assert_eq!(p.state(m), State::Rust);
        std::fs::write(p.home.join("start.txt"), "pin").unwrap(); std::fs::write(p.home.join("apps.txt"), "x").unwrap();
        p.revert(m).unwrap(); assert_eq!(p.state(m), State::Windows);
        assert_eq!(run.values(), ["Other"]); assert!(allow.values().is_empty());
        // Закреплённое пользователем остаётся, всё прочее убрано.
        assert_eq!(std::fs::read_dir(&p.home).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>(), ["start.txt"]);
        clean(&p, "D");
    }
    fn dump(root: &str) -> Vec<String> {
        let k = Key::open(HKEY_CURRENT_USER, root).unwrap();
        let mut v: Vec<String> = k.values().iter().map(|n| format!("{root}|{n}={:?}", k.bytes(n).unwrap())).collect();
        for s in k.subkeys() { v.push(format!("{root}\\{s}")); v.extend(dump(&format!("{root}\\{s}"))); }
        v.sort(); v
    }
    #[test] fn folders_and_back() {
        let p = place("F"); clean(&p, "F"); let m = MODS.iter().find(|m| m.kind == Kind::Shell).unwrap();
        // У пользователя уже есть чужие пункты меню и другой файловый менеджер.
        let put = |k: &str, n: &str, v: &str| Key::create(p.root, &format!(r"{}\{k}", p.classes), KEY_READ | KEY_SET_VALUE).unwrap().set_str(n, v).unwrap();
        put(r"Directory\shell\Codex\command", "", "codex.exe"); put(r"Drive\shell\Z", "Icon", "z.ico");
        assert_eq!(p.state(m), State::Windows);
        let before = dump(&p.classes);
        p.apply(m).unwrap(); assert_eq!(p.state(m), State::Rust);
        p.apply(m).unwrap(); assert_eq!(p.state(m), State::Rust);
        std::fs::write(p.home.join("index-C.bin"), "x").unwrap(); std::fs::write(p.home.join("start.txt"), "pin").unwrap();
        p.revert(m).unwrap(); assert_eq!(p.state(m), State::Windows); assert_eq!(dump(&p.classes), before);
        assert!(Key::open(p.root, &p.prev).is_none());
        assert_eq!(std::fs::read_dir(&p.home).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>(), ["start.txt"]);
        // Чужой файловый менеджер запоминается и возвращается точно таким же.
        put(r"Directory\shell", "", "openinfiles"); put(r"Directory\shell\openinfiles\command", "", "files.exe"); put(r"Drive\shell\open\command", "", "old.exe");
        let before = dump(&p.classes);
        assert_eq!(p.state(m), State::Other("files.exe".into()));
        p.apply(m).unwrap(); p.apply(m).unwrap(); assert_eq!(p.state(m), State::Rust);
        std::fs::remove_file(p.home.join(m.exe)).unwrap(); assert_eq!(p.state(m), State::Broken);
        p.revert(m).unwrap(); assert_eq!(dump(&p.classes), before);
        clean(&p, "F");
    }
    /// По-настоящему запускает и закрывает «Пуск» (на пару секунд), автозапуск — в тестовой ветке.
    #[test] #[ignore] fn live_start_and_quit() {
        let mut p = place("E"); clean(&p, "E"); p.live = true; let m = MODS.iter().find(|m| m.kind == Kind::Auto).unwrap();
        assert!(window(m).is_none(), "«Пуск» на Rust уже работает");
        p.apply(m).unwrap(); assert_eq!(p.state(m), State::Rust);
        p.apply(m).unwrap(); assert_eq!(p.state(m), State::Rust);
        quit(m).unwrap(); assert_eq!(p.state(m), State::Broken);
        p.apply(m).unwrap(); p.revert(m).unwrap();
        assert_eq!(p.state(m), State::Windows); assert!(window(m).is_none() && !p.home.exists());
        clean(&p, "E");
    }
    /// Блокнот: фильтр Windows и открытие файлов возвращаются точно такими, какими были.
    #[test] fn notepad_and_back() {
        let p = place("G"); clean(&p, "G"); let m = MODS.iter().find(|m| m.target == "notepad.exe").unwrap();
        let k = Key::create(p.root, &p.key(m), KEY_READ | KEY_SET_VALUE).unwrap(); k.set_u32("UseFilter", 1);
        Key::create(p.root, &format!(r"{}\0", p.key(m)), KEY_SET_VALUE).unwrap().set_str("FilterFullPath", r"C:\Windows\System32\notepad.exe").unwrap();
        Key::create(p.root, &format!(r"{}\.txt\OpenWithProgids", p.classes), KEY_SET_VALUE).unwrap().set_str("other", "").unwrap();
        Key::create(p.root, &p.reg, KEY_SET_VALUE).unwrap().set_str("other", "x").unwrap();
        let before = dump(r"Software\RustWin\TestG");
        p.apply(m).unwrap(); p.assoc(m).unwrap(); assert_eq!((p.state(m), k.u32("UseFilter")), (State::Rust, Some(0)));
        p.apply(m).unwrap(); p.assoc(m).unwrap(); assert_eq!(p.state(m), State::Rust);
        // Обновление Windows вернуло фильтр: видно, что подмена не работает, и повторное включение чинит.
        k.set_u32("UseFilter", 1); assert_eq!(p.state(m), State::Broken); p.apply(m).unwrap(); assert_eq!(p.state(m), State::Rust);
        p.unassoc(m); p.revert(m).unwrap(); assert_eq!(p.state(m), State::Windows);
        assert_eq!(dump(r"Software\RustWin\TestG"), before);
        clean(&p, "G");
    }
    #[test] fn photos_and_back() {
        let p = place("H"); clean(&p, "H"); let m = MODS.iter().find(|m| m.kind == Kind::Files).unwrap();
        Key::create(p.root, &format!(r"{}\.png", p.classes), KEY_SET_VALUE).unwrap().set_str("", "png").unwrap();
        Key::create(p.root, &p.reg, KEY_SET_VALUE).unwrap().set_str("other", "x").unwrap();
        let before = dump(r"Software\RustWin\TestH");
        p.apply(m).unwrap(); assert_eq!(p.state(m), State::Rust); assert!(!p.is_default(m));
        std::fs::remove_file(p.file(m)).unwrap(); assert_eq!(p.state(m), State::Broken); p.apply(m).unwrap();
        p.revert(m).unwrap(); assert_eq!(p.state(m), State::Windows); assert_eq!(dump(r"Software\RustWin\TestH"), before); assert!(!p.home.exists());
        clean(&p, "H");
    }
    #[test] fn newer_version_is_kept() {
        let p = place("I"); clean(&p, "I"); let m = &MODS[1]; let v = ver(m.data).unwrap();
        let i = m.data.windows(8).position(|w| w == [0xBD, 0x04, 0xEF, 0xFE, 0, 0, 1, 0]).unwrap();
        let mk = |x: u16| { let mut d = m.data.to_vec(); d[i + 10..i + 12].copy_from_slice(&x.to_le_bytes()); d };
        p.apply(m).unwrap(); assert_eq!(p.installed(m), Some(v));
        p.update(m, &mk(v[0] + 1)).unwrap(); assert_eq!(p.installed(m), Some([v[0] + 1, v[1], v[2]]));
        p.apply(m).unwrap(); assert_eq!(p.installed(m), Some([v[0] + 1, v[1], v[2]]));
        p.write(m, b"MZ broken").unwrap(); p.apply(m).unwrap(); assert_eq!(p.installed(m), Some(v));
        assert!(!p.file(m).with_extension("old").exists() && !p.file(m).with_extension("new").exists());
        clean(&p, "I");
    }
    #[test] fn never_replaces_itself() { for m in MODS { assert!(!m.exe.eq_ignore_ascii_case(m.target) && m.data.starts_with(b"MZ")); } }
}
