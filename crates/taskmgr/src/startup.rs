//! Автозагрузка: Run-ключи, папки и задачи упакованных приложений.
use crate::sys::{FileEntry, FileInfo};
use std::sync::Arc;
use windows::core::{Interface, PCWSTR, PWSTR};
use windows::Win32::Storage::Packaging::Appx::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;
use wingfx::reg::Key;
use wingfx::{from_w, w};

#[derive(Clone)]
pub enum Src { Approved(bool, String, String), Package(String) }
#[derive(Clone)]
pub struct Entry { pub name: String, pub publisher: String, pub cmd: String, pub file: Option<Arc<FileEntry>>, pub on: bool, pub src: Src }

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
fn root(m: bool) -> HKEY { if m { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER } }
/// Чётный первый байт (02, 06) — включено; без записи — тоже включено.
pub fn approved(b: Option<&[u8]>) -> bool { b.and_then(|b| b.first()).is_none_or(|x| x & 1 == 0) }

/// Исполняемый файл из командной строки, в кавычках или без них.
pub fn exe_of(cmd: &str) -> String {
    let c = expand(cmd.trim());
    if let Some(r) = c.strip_prefix('"') { return r.split('"').next().unwrap_or("").to_string(); }
    let mut end = 0;
    for p in c.split_inclusive(' ') {
        end += p.len();
        let t = c[..end].trim_end();
        if std::path::Path::new(t).is_file() { return t.to_string(); }
        if t.to_lowercase().ends_with(".exe") { return t.to_string(); }
    }
    c.split(' ').next().unwrap_or("").to_string()
}
pub fn expand(s: &str) -> String {
    let mut b = [0u16; 2048];
    unsafe { windows::Win32::System::Environment::ExpandEnvironmentStringsW(PCWSTR(w(s).as_ptr()), Some(&mut b)) };
    from_w(&b)
}
fn entry(name: String, cmd: String, on: bool, src: Src) -> Entry {
    let path = exe_of(&cmd);
    let info = crate::fileinfo::load(&path, 32);
    let name = if info.desc.is_empty() { name.trim_end_matches(".lnk").to_string() } else { info.desc.clone() };
    let file = Arc::new(FileEntry::with(path, info));
    Entry { name, publisher: file.info.get().unwrap().company.clone(), cmd, file: Some(file), on, src }
}
pub fn scan() -> Vec<Entry> {
    let mut v = vec![];
    for (m, path, ap) in [(false, r"Software\Microsoft\Windows\CurrentVersion\Run", "Run"), (true, r"Software\Microsoft\Windows\CurrentVersion\Run", "Run"), (true, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", "Run32")] {
        let Some(k) = Key::open(root(m), path) else { continue };
        let a = Key::open(root(m), &format!(r"{APPROVED}\{ap}"));
        for n in k.values() {
            let cmd = k.str(&n).unwrap_or_default();
            if n.is_empty() || cmd.is_empty() { continue; }
            let b = a.as_ref().and_then(|a| a.bytes(&n));
            v.push(entry(n.clone(), cmd, approved(b.as_ref().map(|b| &b.1[..])), Src::Approved(m, format!(r"{APPROVED}\{ap}"), n)));
        }
    }
    for (m, id) in [(false, &FOLDERID_Startup), (true, &FOLDERID_CommonStartup)] {
        let Some(dir) = (unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok().and_then(|p| { let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s }) }) else { continue };
        let a = Key::open(root(m), &format!(r"{APPROVED}\StartupFolder"));
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().into_owned();
            if n.eq_ignore_ascii_case("desktop.ini") { continue; }
            let p = f.path().to_string_lossy().into_owned();
            let cmd = if n.to_lowercase().ends_with(".lnk") { link(&p).unwrap_or(p) } else { p };
            let b = a.as_ref().and_then(|a| a.bytes(&n));
            v.push(entry(n.clone(), format!("\"{cmd}\""), approved(b.as_ref().map(|b| &b.1[..])), Src::Approved(m, format!(r"{APPROVED}\StartupFolder"), n)));
        }
    }
    packages(&mut v);
    v
}
fn link(p: &str) -> Option<String> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(PCWSTR(w(p).as_ptr()), STGM_READ).ok()?;
        let mut b = [0u16; 1024];
        l.GetPath(&mut b, std::ptr::null_mut(), 0).ok()?;
        let s = from_w(&b);
        (!s.is_empty()).then_some(s)
    }
}
fn attr<'a>(tag: &'a str, n: &str) -> &'a str { tag.find(&format!(" {n}=\"")).map_or("", |i| tag[i + n.len() + 3..].split('"').next().unwrap_or("")) }
fn elem<'a>(x: &'a str, n: &str) -> &'a str { x.find(&format!("<{n}>")).map_or("", |i| x[i + n.len() + 2..].split('<').next().unwrap_or("")) }
fn packages(v: &mut Vec<Entry>) {
    const B: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
    let Some(k) = Key::open(HKEY_CURRENT_USER, B) else { return };
    for fam in k.subkeys() {
        let Some(f) = Key::open(HKEY_CURRENT_USER, &format!(r"{B}\{fam}")) else { continue };
        for task in f.subkeys() {
            let kp = format!(r"{B}\{fam}\{task}");
            let Some(st) = Key::open(HKEY_CURRENT_USER, &kp).and_then(|k| k.u32("State")) else { continue };
            let Some((full, dir)) = package_dir(&fam) else { continue };
            let Ok(x) = std::fs::read_to_string(format!(r"{dir}\AppxManifest.xml")) else { continue };
            // Ключ State бывает и у других возможностей, поэтому задача должна быть в манифесте.
            let Some(tag) = x.split('<').find(|t| t.contains("StartupTask ") && attr(t, "TaskId").eq_ignore_ascii_case(&task)) else { continue };
            let res = |s: &str| if s.starts_with("ms-resource:") { resource(&full, s) } else { Some(s.to_string()) }.filter(|s| !s.is_empty());
            let name = res(attr(tag, "DisplayName")).or_else(|| res(elem(&x, "DisplayName"))).unwrap_or(fam.clone());
            let publisher = res(elem(&x, "PublisherDisplayName")).unwrap_or_default();
            let exe = x.split('<').filter(|t| t.contains("startupTask") || t.starts_with("Application ")).map(|t| attr(t, "Executable")).find(|e| !e.is_empty()).unwrap_or("");
            let path = format!(r"{dir}\{}", exe.replace('/', "\\"));
            let info = FileInfo { desc: name.clone(), company: publisher.clone(), icon: crate::fileinfo::file_icon(&path, 32).map(|p| (32, p)) };
            v.push(Entry { name, publisher, cmd: path.clone(), file: Some(Arc::new(FileEntry::with(path, info))), on: matches!(st, 2 | 4), src: Src::Package(kp) });
        }
    }
}
fn package_dir(fam: &str) -> Option<(String, String)> {
    unsafe {
        let f = w(fam);
        let (mut n, mut l) = (0, 0);
        let _ = GetPackagesByPackageFamily(PCWSTR(f.as_ptr()), &mut n, None, &mut l, None);
        if n == 0 { return None; }
        let (mut names, mut buf) = (vec![PWSTR::null(); n as usize], vec![0u16; l as usize]);
        if GetPackagesByPackageFamily(PCWSTR(f.as_ptr()), &mut n, Some(names.as_mut_ptr()), &mut l, Some(PWSTR(buf.as_mut_ptr()))).0 != 0 { return None; }
        let full = names[0].to_string().ok()?;
        let mut p = [0u16; 1024];
        let mut pl = 1024;
        if GetPackagePathByFullName(PCWSTR(w(&full).as_ptr()), &mut pl, Some(PWSTR(p.as_mut_ptr()))).0 != 0 { return None; }
        Some((full, from_w(&p)))
    }
}
fn resource(full: &str, s: &str) -> Option<String> {
    let id = full.split('_').next()?;
    let k = s.trim_start_matches("ms-resource:");
    let tries = if k.starts_with("//") { vec![s.to_string()] } else { vec![format!("ms-resource://{id}/Resources/{}", k.trim_start_matches('/')), format!("ms-resource://{id}/{}", k.trim_start_matches('/'))] };
    tries.iter().find_map(|t| unsafe {
        let mut b = [0u16; 512];
        SHLoadIndirectString(PCWSTR(w(&format!("@{{{full}?{t}}}")).as_ptr()), &mut b, None).ok()?;
        Some(from_w(&b))
    })
}
pub fn toggle(e: &Entry, on: bool) -> Result<(), String> {
    let msg = |c: windows::Win32::Foundation::WIN32_ERROR| windows::core::Error::from(c.to_hresult()).message();
    match &e.src {
        Src::Approved(m, path, val) => {
            let mut b = [0u8; 12];
            b[0] = if on { 2 } else { 3 };
            if !on { let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() }; b[4..8].copy_from_slice(&t.dwLowDateTime.to_le_bytes()); b[8..].copy_from_slice(&t.dwHighDateTime.to_le_bytes()); }
            Key::create(root(*m), path, KEY_SET_VALUE).and_then(|k| k.set(val, REG_BINARY, &b)).map_err(msg)
        }
        Src::Package(p) => { Key::create(HKEY_CURRENT_USER, p, KEY_SET_VALUE).map_err(msg)?.set_u32("State", if on { 2 } else { 1 }); Ok(()) }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn commands() {
        assert_eq!(exe_of(r#""C:\A B\c.exe" -x"#), r"C:\A B\c.exe");
        assert_eq!(exe_of(r"C:\A B\c.exe -x"), r"C:\A B\c.exe");
        assert!(exe_of(r"%windir%\system32\notepad.exe").to_lowercase().starts_with("c:\\"));
    }
    #[test] fn approved_byte() { assert!(approved(None) && approved(Some(&[2])) && approved(Some(&[6])) && !approved(Some(&[3])) && !approved(Some(&[7]))); }
    #[test] fn live_scan() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        for e in scan() { println!("{} | {} | {} | {}", e.name, e.publisher, e.on, matches!(e.src, Src::Package(_))); }
    }
}
