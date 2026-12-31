//! Список программ: ярлыки обоих меню «Пуск» и приложения из Магазина.
use crate::store::{ft, Store};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::UI::Shell::*;
use wingfx::reg::Key;
use wingfx::w;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// Путь к ярлыку или идентификатор приложения (AUMID).
    pub id: String,
    pub name: String,
    pub folder: Option<String>,
    pub created: u64,
    pub fresh: bool,
    pub system: bool,
    /// Есть только в поиске (служебные инструменты Windows).
    pub hidden: bool,
    pub cat: usize,
    /// Программа, на которую указывает ярлык.
    pub target: String,
    pub count: u32,
}
impl App {
    pub fn packaged(&self) -> bool { !self.id.contains('\\') }
    /// Имя, понятное оболочке: по нему берётся значок и запускается программа.
    pub fn shell_name(&self) -> String { if self.packaged() { format!("shell:AppsFolder\\{}", self.id) } else { self.id.clone() } }
}

pub const CATS: [&str; 8] = ["Другое", "Креативность", "Музыка", "Производительность", "Развлечения", "Служебные программы и средства", "Специальные возможности", "Средства разработки"];
/// Windows сверяет категории со своим сервером; здесь — по словам в названии и пути.
fn category(name: &str, hint: &str, folder: Option<&str>) -> usize {
    const RULES: &[(usize, &[&str])] = &[
        (6, &["narrator", "magnif", "livecaption", "voiceaccess", "osk.exe", "speech", "accessib"]),
        (7, &["visual studio", "vscode", "code.exe", "git", "python", "node.js", "nodejs", "postman", "chatgpt", "codex", "claude", "cursor", "kiro", "qoder", "unity", "roblox studio", "terminal", "windbg", "debug", "sdk", "windows kits", "mysql", "postg", "xampp", "go programming", "java", "docker", "opencode", "gigacode", "zcode", "ollama", "notepad++", "putty", "termius", "powershell", "deepseek", "cockpit", "windowsterminal", "verifier"]),
        (4, &["game", "steam", "epic", "xbox", "riot", "roblox", "minecraft", "faceit", "football", "fmrte", "fm live", "танков", "lunar", "laby", "crossout", "lesta", "valorant", "league", "xmcl", "rublox", "rave", "counter-strike"]),
        (2, &["music", "музык", "spotify", "zune", "медиаплеер", "fl studio", "fl cloud", "image-line", "media player"]),
        (1, &["paint", "photo", "фото", "figma", "blender", "capcut", "obs", "ножниц", "screensketch", "clipchamp", "camera", "камера", "компас", "nanocad", "gimp", "krita", "adobe"]),
        (3, &["office", "word", "excel", "powerpoint", "outlook", "onenote", "access", "chrome", "браузер", "opera", "edge", "firefox", "notepad", "блокнот", "калькулятор", "onedrive", "sticky", "todo", "clock", "alarms", "copilot", "teams", "skype", "acrobat", "алиса"]),
        (5, &["everything", "winrar", "nanazip", "7-zip", "realtek", "nvidia", "intel", "msi", "rivatuner", "afterburner", "hacker", "informer", "tailscale", "warp", "radmin", "anydesk", "hub", "windowsstore", "sechealth", "windowsbackup", "quickassist", "pantum", "tesseract", "hotkeys", "immersivecontrolpanel", "brave", "начало работы", "pc health", "pchealth", "инструменты", "performance", "administrativetools"]),
    ];
    // Ключ ищем с начала слова: «rave» не должно находиться внутри «brave».
    let s = format!("{name} \u{1}{hint} \u{1}{}", folder.unwrap_or("")).to_lowercase();
    let has = |k: &str| s.match_indices(k).any(|(i, _)| s[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric()));
    RULES.iter().find(|r| r.1.iter().any(|k| has(k))).map_or(0, |r| r.0)
}

/// Буква раздела: «&» — знаки, «#» — цифры.
pub fn letter(name: &str) -> char {
    let c = name.chars().next().unwrap_or('&');
    let u = c.to_uppercase().next().unwrap_or(c);
    if c.is_ascii_digit() { '#' } else if c.is_ascii_alphabetic() || ('А'..='Я').contains(&u) || u == 'Ё' { if u == 'Ё' { 'Е' } else { u } } else { '&' }
}
pub fn order(name: &str) -> (u8, String) {
    let l = letter(name);
    (match l { '&' => 0, '#' => 1, 'A'..='Z' => 2, _ => 3 }, name.to_lowercase().replace('ё', "е"))
}

pub fn known(id: &GUID) -> PathBuf {
    unsafe {
        match SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) {
            Ok(p) => { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s.into() }
            Err(_) => PathBuf::new(),
        }
    }
}
pub fn roots() -> [PathBuf; 2] { [known(&FOLDERID_Programs), known(&FOLDERID_CommonPrograms)] }

/// Название, как его показывает Проводник (с переводом).
pub fn shell_title(path: &Path) -> String {
    let raw = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    unsafe {
        let t = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w(&path.to_string_lossy()).as_ptr()), None).ok()
            .and_then(|i| i.GetDisplayName(SIGDN_NORMALDISPLAY).ok()).map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s });
        let t = t.filter(|t| !t.is_empty()).unwrap_or(raw);
        t.strip_suffix(".lnk").or(t.strip_suffix(".url")).map(str::to_string).unwrap_or(t)
    }
}
pub fn link_target(path: &str) -> Option<String> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(PCWSTR(w(path).as_ptr()), STGM_READ).ok()?;
        let mut b = [0u16; 1024];
        l.GetPath(&mut b, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32).ok()?;
        Some(expand(&wingfx::from_w(&b))).filter(|s| !s.is_empty())
    }
}
/// Подставляет %ПЕРЕМЕННЫЕ%.
pub fn expand(s: &str) -> String {
    if !s.contains('%') { return s.into(); }
    unsafe {
        let mut b = vec![0u16; 4096];
        let n = windows::Win32::System::Environment::ExpandEnvironmentStringsW(PCWSTR(w(s).as_ptr()), Some(&mut b));
        if n == 0 || n as usize > b.len() { s.into() } else { wingfx::from_w(&b) }
    }
}

/// Отпечаток источников: пока не изменился, список пересобирать незачем.
pub fn stamp() -> u64 {
    fn walk(p: &Path, h: &mut u64, depth: u32) {
        let Ok(d) = std::fs::read_dir(p) else { return };
        if let Ok(t) = std::fs::metadata(p).and_then(|m| m.modified()) { *h = h.rotate_left(7) ^ ft(t); }
        if depth == 0 { return; }
        for e in d.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) { walk(&e.path(), h, depth - 1); }
    }
    let mut h = 1;
    for r in roots() { walk(&r, &mut h, 3); }
    let k = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    h ^ Key::open(HKEY_CURRENT_USER, k).map_or(0, |k| k.modified() as u64)
}

fn walk(dir: &Path, folder: Option<&str>, hidden: bool, out: &mut Vec<App>, depth: u32) {
    let Ok(d) = std::fs::read_dir(dir) else { return };
    for e in d.flatten() {
        let (p, Ok(t)) = (e.path(), e.file_type()) else { continue };
        if t.is_dir() {
            if depth == 0 { continue; }
            let n = e.file_name().to_string_lossy().to_lowercase();
            if folder.is_none() && n == "startup" { continue; }
            let hid = hidden || (folder.is_none() && ["administrative tools", "system tools", "accessories", "maintenance", "windows powershell"].contains(&n.as_str()));
            // «Специальные возможности» Windows показывает без папки, отдельной категорией.
            if folder.is_none() && n == "accessibility" { let k = out.len(); walk(&p, None, false, out, 0); for a in &mut out[k..] { a.cat = 6; a.system = true; } continue; }
            let title = folder.map(str::to_string).unwrap_or_else(|| shell_title(&p));
            walk(&p, Some(&title), hid, out, depth - 1);
            continue;
        }
        let ext = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        if !["lnk", "url", "appref-ms", "exe"].contains(&ext.as_str()) { continue; }
        let id = p.to_string_lossy().into_owned();
        let target = if ext == "lnk" { link_target(&id).unwrap_or_default() } else { String::new() };
        let created = e.metadata().and_then(|m| m.created()).map_or(0, ft);
        let name = shell_title(&p);
        let hint = format!("{} {}", p.file_stem().unwrap_or_default().to_string_lossy(), target.rsplit('\\').next().unwrap_or(""));
        out.push(App { cat: category(&name, &hint, folder), name, folder: folder.map(str::to_string), created, hidden, target, id, ..Default::default() });
    }
}

fn packaged(out: &mut Vec<App>) -> windows::core::Result<()> {
    unsafe {
        let f: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let e: IEnumShellItems = f.BindToHandler(None, &BHID_EnumItems)?;
        let pk = known(&FOLDERID_LocalAppData).join("Packages");
        loop {
            let mut v = [const { None }; 32];
            let mut n = 0;
            let _ = e.Next(&mut v, Some(&mut n));
            for i in v.into_iter().flatten() {
                let get = |k| i.GetDisplayName(k).map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }).unwrap_or_default();
                let id = get(SIGDN_PARENTRELATIVEPARSING);
                let Some((family, _)) = id.split_once('!') else { continue };
                if id.contains(['\\', '/']) { continue; }
                let created = std::fs::metadata(pk.join(family)).and_then(|m| m.created()).map_or(0, ft);
                let name = get(SIGDN_NORMALDISPLAY);
                let fl = family.to_lowercase();
                let system = ["microsoftwindows.", "microsoft.windows.", "windows.immersive", "microsoft.sechealthui", "microsoft.xboxgamingoverlay"].iter().any(|p| fl.starts_with(p));
                out.push(App { cat: category(&name, &id, None), name, created, system, id, ..Default::default() });
            }
            if n == 0 { return Ok(()); }
        }
    }
}

/// Число запусков, которое ведёт сама Windows (может быть отключено или пусто).
fn user_assist() -> HashMap<String, u32> {
    let mut m = HashMap::new();
    let base = r"Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist";
    let Some(k) = Key::open(HKEY_CURRENT_USER, base) else { return m };
    for g in k.subkeys() {
        let Some(c) = Key::open(HKEY_CURRENT_USER, &format!(r"{base}\{g}\Count")) else { continue };
        for v in c.values() {
            let Some((_, b)) = c.bytes(&v) else { continue };
            if b.len() < 68 { continue; }
            let n = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
            let s: String = v.chars().map(|c| match c { 'a'..='z' => ((c as u8 - b'a' + 13) % 26 + b'a') as char, 'A'..='Z' => ((c as u8 - b'A' + 13) % 26 + b'A') as char, _ => c }).collect();
            // Пути записаны через идентификатор известной папки: «{…}\Discord.lnk».
            let s = match s.strip_prefix('{').and_then(|x| x.split_once('}')) {
                Some((g, rest)) => match GUID::try_from(g) { Ok(g) => format!("{}{rest}", known(&g).to_string_lossy()), _ => s.clone() },
                None => s,
            };
            if n > 0 { *m.entry(s.to_lowercase()).or_default() += n; }
        }
    }
    m
}

pub fn scan(st: &Store) -> Vec<App> {
    let mut v = vec![];
    for r in roots() { walk(&r, None, false, &mut v, 4); }
    let _ = packaged(&mut v);
    // Папка с одним ярлыком в списке не нужна: показываем сам ярлык.
    let mut n: HashMap<String, u32> = HashMap::new();
    for a in v.iter() { if let Some(f) = &a.folder { *n.entry(f.clone()).or_default() += 1; } }
    let ua = user_assist();
    for a in &mut v { if a.folder.as_ref().is_some_and(|f| n[f] == 1) { a.folder = None; } }
    let mut seen = HashSet::new();
    v.retain(|a| !a.name.is_empty() && seen.insert((a.name.to_lowercase(), if a.target.is_empty() { a.id.to_lowercase() } else { a.target.to_lowercase() })));
    let win_dir = std::env::var("SystemRoot").unwrap_or_default().to_lowercase();
    for a in &mut v {
        let key = a.id.to_lowercase();
        let win = ua.get(&key).copied().unwrap_or(0) + ua.get(&a.target.to_lowercase()).copied().unwrap_or(0);
        a.count = win + st.used.get(&key).map_or(0, |u| u.0);
        a.fresh = a.count == 0 && !a.target.to_lowercase().starts_with(&win_dir) && !(a.target.is_empty() && !a.packaged() && a.folder.is_none()) && !a.hidden && !a.system && !st.pinned(&a.id) && !key.starts_with("microsoft.");
    }
    v.sort_by_cached_key(|a| order(&a.name));
    v
}

// ---- готовый список на диске: первое открытие не ждёт сборки ----
fn cache() -> PathBuf { crate::store::dir().join("apps.txt") }
const CACHE: &str = "rustwin-apps 1";
pub fn dump(v: &[App], stamp: u64) -> String {
    let mut s = format!("{CACHE}\t{stamp}\n");
    for a in v { s += &format!("{}\t{}\t{}\t{}\t{}{}{}\t{}\t{}\t{}\n", a.id, a.name, a.folder.as_deref().unwrap_or(""), a.created, a.fresh as u8, a.system as u8, a.hidden as u8, a.cat, a.target, a.count); }
    s
}
pub fn undump(s: &str) -> Option<(Vec<App>, u64)> {
    let mut l = s.lines();
    let stamp = l.next()?.strip_prefix(CACHE)?.trim().parse().ok()?;
    let v = l.filter_map(|l| { let f: Vec<&str> = l.split('\t').collect(); let [id, name, folder, created, bits, cat, target, count] = f[..] else { return None };
        let b = |i| bits.as_bytes().get(i) == Some(&b'1');
        Some(App { id: id.into(), name: name.into(), folder: Some(folder.to_string()).filter(|f| !f.is_empty()), created: created.parse().ok()?, fresh: b(0), system: b(1), hidden: b(2), cat: cat.parse().ok().filter(|c| *c < CATS.len())?, target: target.into(), count: count.parse().ok()? }) }).collect();
    Some((v, stamp))
}
pub fn load_cache() -> Option<(Vec<App>, u64)> { undump(&std::fs::read_to_string(cache()).ok()?) }
pub fn save_cache(v: &[App], stamp: u64) { let _ = std::fs::create_dir_all(crate::store::dir()); let _ = std::fs::write(cache(), dump(v, stamp)); }

/// Недавно установленные программы, новые первыми.
pub fn recent(v: &[App], now: u64) -> Vec<&App> {
    const DAY: u64 = 864_000_000_000;
    let mut r: Vec<&App> = v.iter().filter(|a| !a.hidden && !a.system && now.saturating_sub(a.created) < 30 * DAY && !uninstaller(&a.name) && (a.packaged() || a.target.to_lowercase().ends_with(".exe"))).collect();
    r.sort_by_key(|a| std::cmp::Reverse(a.created));
    r
}
pub fn uninstaller(n: &str) -> bool { let n = n.to_lowercase(); ["uninstall", "удалить", "деинсталл", "readme"].iter().any(|k| n.starts_with(k)) }

// ---- закреплённое ----
pub fn win_pins_stamp() -> u64 {
    let p = known(&FOLDERID_LocalAppData).join(r"Packages\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\LocalState\start2.bin");
    std::fs::metadata(p).and_then(|m| m.modified()).map_or(0, ft)
}
/// Спрашивает у Windows её закреплённые программы (штатный командлет Export-StartLayout).
pub fn win_pins() -> Option<Vec<String>> {
    use std::os::windows::process::CommandExt;
    let f = crate::store::dir().join("pins.json");
    let _ = std::fs::create_dir_all(crate::store::dir());
    let sys = known(&FOLDERID_System).join(r"WindowsPowerShell\v1.0\powershell.exe");
    let _ = std::process::Command::new(sys).args(["-NoProfile", "-NonInteractive", "-Command", "Export-StartLayout -Path $env:RW_PINS"]).env("RW_PINS", &f)
        .creation_flags(0x0800_0000).status().ok()?;
    let s = std::fs::read_to_string(&f).ok()?;
    let _ = std::fs::remove_file(&f);
    Some(parse_pins(&s)).filter(|v| !v.is_empty())
}
pub fn parse_pins(s: &str) -> Vec<String> {
    let q: Vec<&str> = s.split('"').collect();
    q.windows(3).filter(|x| ["packagedAppId", "desktopAppLink", "desktopAppId"].contains(&x[0]) && x[1].trim() == ":").map(|x| expand(&x[2].replace("\\\\", "\\"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn letters_go_like_in_windows() {
        assert_eq!((letter("µTorrent"), letter("7-Zip"), letter("access"), letter("ёлка"), letter("Проводник")), ('&', '#', 'A', 'Е', 'П'));
        let mut v = vec!["Яндекс", "Access", "Блокнот", "7-Zip", "µTorrent", "access b"];
        v.sort_by_key(|n| order(n));
        assert_eq!(v, ["µTorrent", "7-Zip", "Access", "access b", "Блокнот", "Яндекс"]);
    }
    #[test]
    fn reads_pins() {
        let v = parse_pins(r#"{"pinnedList":[{"packagedAppId":"A_1!App"},{"desktopAppLink":"C:\\x\\y.lnk"}]}"#);
        assert_eq!(v, ["A_1!App", r"C:\x\y.lnk"]);
        assert!(parse_pins("{}").is_empty());
    }
    #[test]
    fn cache_keeps_everything() {
        let v = vec![App { id: "C:\\a.lnk".into(), name: "А б".into(), folder: Some("П".into()), created: 5, fresh: true, cat: 3, target: "C:\\a.exe".into(), count: 2, ..Default::default() }, App { id: "x!A".into(), name: "x".into(), system: true, hidden: true, ..Default::default() }];
        assert_eq!(undump(&dump(&v, 77)), Some((v, 77)));
        assert_eq!(undump("мусор"), None);
    }
    #[test]
    fn sorts_into_sections() {
        for (n, h, c) in [("Brave", "Brave brave.exe", 5), ("AdGuard VPN", "AdGuardVpn.Launcher.exe", 0), ("Blender 5.3", "blender-launcher.exe", 1), ("Roblox Player", "RobloxPlayerBeta.exe", 4), ("Google Chrome", "chrome.exe", 3), ("Терминал", "Microsoft.WindowsTerminal_8we!App", 7), ("Atlas", "AtlasDesktop", 0)] { assert_eq!(CATS[category(n, h, None)], CATS[c], "{n}"); }
    }
    /// Настоящий список этой машины: печатает состав и время сборки.
    #[test]
    #[ignore]
    fn show_scan() {
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let t = std::time::Instant::now();
        let v = scan(&Store::default());
        println!("{} программ за {:?}", v.len(), t.elapsed());
        let t = std::time::Instant::now();
        stamp();
        println!("отпечаток {:?}", t.elapsed());
        for a in &v { println!("{} [{:?}] {} {}{}{} | {}", CATS[a.cat], a.folder, a.name, if a.hidden { "СКРЫТ " } else { "" }, if a.fresh { "новое " } else { "" }, a.count, a.target); }
        for a in recent(&v, crate::store::now()).iter().take(6) { println!("недавно {}", a.name); }
    }
}
