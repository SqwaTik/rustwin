//! Обновления: список версий лежит в последнем выпуске на GitHub, программы скачиваются по одной
//! и ставятся, только если размер и SHA-256 совпали со списком.
use crate::swap::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::w;

pub const SELF: &str = "RustWin.exe";
/// `RUSTWIN_FEED` подменяет адрес выпуска при проверке самих обновлений.
fn feed() -> String { std::env::var("RUSTWIN_FEED").unwrap_or("https://github.com/SqwaTik/rustwin/releases/latest/download".into()) }
pub fn mine() -> Ver { let mut v = env!("CARGO_PKG_VERSION").split('.').map(|x| x.parse().unwrap_or(0)); [v.next().unwrap_or(0), v.next().unwrap_or(0), v.next().unwrap_or(0)] }
pub fn show(v: Ver) -> String { format!("{}.{}.{}", v[0], v[1], v[2]) }

/// Строка списка версий.
#[derive(Clone, Debug, PartialEq)] pub struct Entry { pub exe: String, pub ver: Ver, pub size: u64, pub sha: String, pub news: String }
pub fn parse(s: &str) -> Option<Vec<Entry>> {
    s.trim_start_matches('\u{FEFF}').lines().filter(|l| !l.trim().is_empty()).map(|l| {
        let mut f = l.trim_end_matches('\r').split('\t');
        let exe = f.next()?.to_string();
        let v: Vec<u16> = f.next()?.split('.').map(|x| x.parse().ok()).collect::<Option<_>>()?;
        let (size, sha) = (f.next()?.parse().ok()?, f.next()?.to_lowercase());
        // Имя становится частью пути: только буквы, цифры и «.exe».
        let name = exe.strip_suffix(".exe")?;
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric()) || sha.len() != 64 || !sha.chars().all(|c| c.is_ascii_hexdigit()) || size > 64 << 20 { return None; }
        Some(Entry { exe, ver: v.try_into().ok()?, size, sha, news: f.next().unwrap_or("").into() })
    }).collect()
}
#[derive(Clone, Debug, PartialEq)] pub enum Src { Net(Entry), Built }
#[derive(Clone, Debug, PartialEq)] pub enum Step { Wait, Load(f32), Put, Done, Fail(String) }
/// Что можно обновить: `idx` — номер в `MODS`, `None` — сама «Ржавчина».
#[derive(Clone, Debug)] pub struct Item { pub idx: Option<usize>, pub from: Ver, pub to: Ver, pub size: u64, pub news: String, pub src: Src, pub on: bool, pub step: Step }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Phase { Idle, Check, Fresh, Found, Work, Done, Failed }
pub struct Upd { pub phase: Phase, pub items: Vec<Item>, pub err: String }
pub type Shared = Arc<Mutex<Upd>>;
pub fn shared() -> Shared { Arc::new(Mutex::new(Upd { phase: Phase::Idle, items: vec![], err: String::new() })) }

/// Сравнивает то, что стоит, со списком и со встроенными программами: берётся самая новая.
pub fn plan(p: &Place, list: &[Entry]) -> Vec<Item> {
    let mut v = vec![];
    for (i, m) in MODS.iter().enumerate() {
        if p.state(m) != State::Rust { continue; }
        let from = p.installed(m).unwrap_or_default();
        let (built, net) = (ver(m.data).unwrap_or_default(), list.iter().find(|e| e.exe == m.exe));
        let it = |to, size, news, src| Item { idx: Some(i), from, to, size, news, src, on: true, step: Step::Wait };
        match net { Some(e) if e.ver > from && e.ver > built => v.push(it(e.ver, e.size, e.news.clone(), Src::Net(e.clone()))), _ if built > from => v.push(it(built, m.data.len() as u64, net.map_or(String::new(), |e| e.news.clone()), Src::Built)), _ => {} }
    }
    if let Some(e) = list.iter().find(|e| e.exe == SELF && e.ver > mine()) { v.push(Item { idx: None, from: mine(), to: e.ver, size: e.size, news: e.news.clone(), src: Src::Net(e.clone()), on: true, step: Step::Wait }); }
    v
}
fn poke(h: usize) { unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_APP + 2, WPARAM(0), LPARAM(0)); } }
pub fn check(s: Shared, h: HWND) {
    { let mut u = s.lock().unwrap(); if matches!(u.phase, Phase::Check | Phase::Work) { return; } u.phase = Phase::Check; }
    let h = h.0 as usize; poke(h);
    std::thread::spawn(move || {
        let list = fetch(&format!("{}/update.txt", feed()), 1 << 20, |_| {}).and_then(|b| String::from_utf8(b).ok().and_then(|s| parse(&s)).ok_or("Список обновлений повреждён".into()));
        let items = plan(&Place::system(), list.as_deref().unwrap_or(&[]));
        { let mut u = s.lock().unwrap(); (u.phase, u.err) = match &list { _ if !items.is_empty() => (Phase::Found, String::new()), Ok(_) => (Phase::Fresh, String::new()), Err(e) => (Phase::Failed, e.clone()) }; u.items = items; }
        poke(h);
    });
}
/// Скачивает отмеченное, потом ставит: программы, которым нужны права, — одним запросом.
pub fn install(s: Shared, h: HWND, elevate: impl Fn(&str) -> u32 + Send + 'static) {
    { let mut u = s.lock().unwrap(); if u.phase == Phase::Work { return; } u.phase = Phase::Work; for i in &mut u.items { if i.on && i.step != Step::Done { i.step = Step::Wait; } } }
    let h = h.0 as usize; poke(h);
    std::thread::spawn(move || {
        let p = Place::system();
        let set = |n: usize, x: Step| { s.lock().unwrap().items[n].step = x; poke(h); };
        let items = s.lock().unwrap().items.clone();
        let mut got: Vec<(usize, Vec<u8>)> = vec![];
        for (n, i) in items.iter().enumerate().filter(|(_, i)| i.on && i.step != Step::Done) {
            let b = match &i.src {
                Src::Built => Ok(MODS[i.idx.unwrap()].data.to_vec()),
                Src::Net(e) => { set(n, Step::Load(0.0)); let mut last = 0.0; fetch(&format!("{}/{}", feed(), e.exe), e.size, |k| { let k = k as f32 / e.size.max(1) as f32; if k - last > 0.01 || k >= 1.0 { last = k; set(n, Step::Load(k)); } }).and_then(|b| good(e, b)) }
            };
            match b { Ok(b) => { set(n, Step::Put); got.push((n, b)); } Err(e) => set(n, Step::Fail(e)) }
        }
        let done = |n: usize, r: Result<(), u32>| set(n, match r { Ok(()) => Step::Done, Err(e) => Step::Fail(crate::why(e)) });
        let admin = |n: usize| items[n].idx.is_some_and(|i| MODS[i].kind == Kind::Ifeo) && p.live;
        let up: Vec<&(usize, Vec<u8>)> = got.iter().filter(|g| admin(g.0)).collect();
        if !up.is_empty() {
            // С правами администратора файл сверяется ещё раз: пока шёл запрос, его могли подменить.
            let dir = p.home.join("update");
            let mut arg = format!("/update \"{}\"", dir.display()); let mut r = std::fs::create_dir_all(&dir).map_err(|_| 5u32);
            for g in &up { let e = MODS[items[g.0].idx.unwrap()].exe; r = r.and_then(|_| std::fs::write(dir.join(e), &g.1).map_err(|e| e.raw_os_error().unwrap_or(31) as u32)); arg += &format!(" {e}={}", sha(&g.1)); }
            let r = r.and_then(|_| match elevate(&arg) { 0 => Ok(()), c => Err(c) });
            for g in &up { done(g.0, r); }
            let _ = std::fs::remove_dir_all(&dir);
        }
        for (n, b) in got.iter().filter(|g| !admin(g.0)) {
            done(*n, match items[*n].idx { Some(i) => p.update(&MODS[i], b), None => std::env::current_exe().and_then(|f| replace(&f, b)).map_err(|e| e.raw_os_error().unwrap_or(31) as u32) });
        }
        { let mut u = s.lock().unwrap(); u.phase = if u.items.iter().any(|i| matches!(i.step, Step::Fail(_))) { Phase::Failed } else { Phase::Done }; }
        poke(h);
    });
}
/// Часть с правами администратора: `/update <папка> <программа>=<sha256> …`
pub fn admin(a: &[String]) -> u32 {
    let p = Place::system(); let Some(d) = a.first().map(PathBuf::from) else { return 87 };
    for x in &a[1..] {
        let Some((e, h)) = x.split_once('=') else { return 87 };
        let Some(m) = MODS.iter().find(|m| m.exe == e && m.kind == Kind::Ifeo) else { return 87 };
        let b = match std::fs::read(d.join(e)) { Ok(b) => b, Err(e) => return e.raw_os_error().unwrap_or(31) as u32 };
        if sha(&b) != h { return ERROR_INVALID_DATA.0; }
        if let Err(c) = p.update(m, &b) { return c; }
    }
    0
}
fn good(e: &Entry, b: Vec<u8>) -> Result<Vec<u8>, String> {
    if b.len() as u64 != e.size || sha(&b) != e.sha { return Err("Файл пришёл повреждённым".into()); }
    if ver(&b) != Some(e.ver) { return Err("Версия файла не совпала со списком".into()); }
    Ok(b)
}
pub fn sha(b: &[u8]) -> String { let mut h = [0u8; 32]; unsafe { let _ = BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, b, &mut h); } h.iter().map(|x| format!("{x:02x}")).collect() }

struct Net(*mut core::ffi::c_void);
impl Drop for Net { fn drop(&mut self) { if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } } } }
/// Скачивает не больше `cap` байт. Только HTTPS; без шифрования разрешён лишь этот же компьютер.
pub fn fetch(url: &str, cap: u64, mut seen: impl FnMut(u64)) -> Result<Vec<u8>, String> {
    let (tls, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://127.0.0.1")) { (Some(r), _) => (true, r.to_string()), (_, Some(r)) => (false, format!("127.0.0.1{r}")), _ => return Err("Неверный адрес".into()) };
    let (host, path) = rest.split_once('/').unwrap_or((&rest, ""));
    let (host, port) = match host.split_once(':') { Some((h, p)) => (h, p.parse().map_err(|_| "Неверный адрес")?), None => (host, if tls { 443 } else { 80 }) };
    if !tls && host != "127.0.0.1" { return Err("Неверный адрес".into()); }
    let bad = |_| -> String { match unsafe { GetLastError().0 } { 12007 => "Нет подключения к интернету".into(), 12002 => "Сервер не отвечает".into(), 12175 => "Не удалось проверить сертификат сервера".into(), 12029 | 12030 => "Не удалось подключиться".into(), c => format!("Ошибка сети {c}") } };
    let nz = |p: *mut core::ffi::c_void| if p.is_null() { Err(bad(())) } else { Ok(Net(p)) };
    unsafe {
        let s = nz(WinHttpOpen(windows::core::w!("RustWin"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        let _ = WinHttpSetTimeouts(s.0, 8000, 8000, 15000, 15000);
        let c = nz(WinHttpConnect(s.0, PCWSTR(w(host).as_ptr()), port, 0))?;
        let q = nz(WinHttpOpenRequest(c.0, windows::core::w!("GET"), PCWSTR(w(&format!("/{path}")).as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), if tls { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) }))?;
        WinHttpSendRequest(q.0, None, None, 0, 0, 0).map_err(|_| bad(()))?;
        WinHttpReceiveResponse(q.0, std::ptr::null_mut()).map_err(|_| bad(()))?;
        let (mut code, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(q.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut code as *mut _ as _), &mut n, std::ptr::null_mut()).map_err(|_| bad(()))?;
        if code != 200 { return Err(if code == 404 { "Выпуск ещё не опубликован".into() } else { format!("Сервер ответил {code}") }); }
        let mut v = vec![]; let mut b = vec![0u8; 65536];
        loop {
            let mut n = 0;
            WinHttpReadData(q.0, b.as_mut_ptr() as _, b.len() as u32, &mut n).map_err(|_| bad(()))?;
            if n == 0 { return Ok(v); }
            v.extend_from_slice(&b[..n as usize]);
            if v.len() as u64 > cap { return Err("Файл больше, чем в списке".into()); }
            seen(v.len() as u64);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    fn serve(files: Vec<(&'static str, Vec<u8>)>, n: usize) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); let a = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || for _ in 0..n {
            let (mut c, _) = l.accept().unwrap(); let mut b = [0u8; 2048]; let k = c.read(&mut b).unwrap(); let q = String::from_utf8_lossy(&b[..k]).to_string(); let path = q.split(' ').nth(1).unwrap().trim_start_matches('/').to_string();
            match files.iter().find(|f| f.0 == path) { Some(f) => { let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", f.1.len()).as_bytes()); let _ = c.write_all(&f.1); } None => { let _ = c.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"); } }
        });
        a
    }
    #[test] fn list_is_strict() {
        let h = "a".repeat(64);
        let v = parse(&format!("\u{FEFF}RustSnip.exe\t1.2.3\t10\t{h}\tБыстрее\r\n\n")).unwrap();
        assert_eq!(v, [Entry { exe: "RustSnip.exe".into(), ver: [1, 2, 3], size: 10, sha: h.clone(), news: "Быстрее".into() }]);
        for s in [format!("..\\a.exe\t1.2.3\t1\t{h}"), format!("a.dll\t1.2.3\t1\t{h}"), format!("a.exe\t1.2\t1\t{h}"), "a.exe\t1.2.3\t1\tff".into(), format!("a.exe\t1.2.3\t999999999\t{h}"), "мусор".into()] { assert_eq!(parse(&s), None, "{s}"); }
    }
    #[test] fn download_and_verify() {
        assert_eq!(sha(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let d: Vec<u8> = (0..300_000u32).map(|i| i as u8).collect(); let a = serve(vec![("a.exe", d.clone())], 3);
        let mut last = 0; assert_eq!(fetch(&format!("{a}/a.exe"), 300_000, |n| last = n).unwrap(), d); assert_eq!(last, 300_000);
        assert!(fetch(&format!("{a}/a.exe"), 1000, |_| {}).unwrap_err().contains("больше")); assert!(fetch(&format!("{a}/no"), 1000, |_| {}).unwrap_err().contains("опубликован"));
        for u in ["http://example.com/x", "file:///c:/x", "http://127.0.0.1.example.com/x"] { assert!(fetch(u, 10, |_| {}).is_err()); }
        let e = |b: &[u8]| Entry { exe: "a.exe".into(), ver: [9, 9, 9], size: b.len() as u64, sha: sha(b), news: String::new() };
        assert!(good(&e(&d), d[1..].to_vec()).is_err()); let mut x = d.clone(); x[5] ^= 1; assert!(good(&e(&d), x).is_err()); assert!(good(&e(&d), d).unwrap_err().contains("Версия"));
    }
    #[test] fn only_what_is_on_and_older() {
        let p = Place::sandbox("U", &std::env::temp_dir().join("rustwin-test-U")); let _ = std::fs::remove_dir_all(p.home.parent().unwrap());
        let m = &MODS[6]; let v = ver(m.data).unwrap(); let up = |e: &str, d: u16| Entry { exe: e.into(), ver: [v[0], v[1], v[2] + d], size: 5, sha: "0".repeat(64), news: "x".into() };
        assert!(plan(&p, &[up(m.exe, 1), up(MODS[7].exe, 1)]).is_empty());
        p.apply(m).unwrap(); assert!(plan(&p, &[up(m.exe, 0)]).is_empty());
        let r = plan(&p, &[up(m.exe, 1), up(MODS[7].exe, 1), Entry { ver: [99, 0, 0], ..up(SELF, 0) }]);
        assert_eq!(r.iter().map(|i| (i.idx, i.to)).collect::<Vec<_>>(), [(Some(6), [v[0], v[1], v[2] + 1]), (None, [99, 0, 0])]);
        // Стоит совсем старая: хватит встроенной, скачивать нечего.
        p.write(m, b"MZ").unwrap(); let r = plan(&p, &[]); assert_eq!((r.len(), &r[0].src, r[0].to), (1, &Src::Built, v));
        p.revert(m).unwrap(); let _ = std::fs::remove_dir_all(p.home.parent().unwrap());
        unsafe { let _ = windows::Win32::System::Registry::RegDeleteTreeW(windows::Win32::System::Registry::HKEY_CURRENT_USER, windows::core::w!(r"Software\RustWin\TestU")); }
    }
}
