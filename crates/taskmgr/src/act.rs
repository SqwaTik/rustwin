//! Действия над процессами, службами и сеансами.
use crate::sys::Owned;
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::Services::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::w;

pub type Res = Result<(), String>;
fn e(x: windows::core::Error) -> String { x.message().trim().trim_end_matches('.').to_string() + "." }
fn open(pid: u32, a: PROCESS_ACCESS_RIGHTS) -> Result<Owned, String> { unsafe { OpenProcess(a, false, pid).map(Owned).map_err(e) } }

pub fn kill(pid: u32) -> Res { let h = open(pid, PROCESS_TERMINATE)?; unsafe { TerminateProcess(h.0, 1).map_err(e) } }
pub fn is_critical(pid: u32) -> bool {
    if pid <= 4 { return true; }
    let mut b = BOOL(0);
    open(pid, PROCESS_QUERY_LIMITED_INFORMATION).is_ok_and(|h| unsafe { IsProcessCritical(h.0, &mut b).is_ok() } && b.as_bool())
}
pub const PRIO: [(u32, &str); 6] = [(0x100, "Реального времени"), (0x80, "Высокий"), (0x8000, "Выше среднего"), (0x20, "Обычный"), (0x4000, "Ниже среднего"), (0x40, "Низкий")];
pub fn prio(pid: u32) -> u32 { open(pid, PROCESS_QUERY_LIMITED_INFORMATION).map_or(0, |h| unsafe { GetPriorityClass(h.0) }) }
pub fn set_prio(pid: u32, c: u32) -> Res { let h = open(pid, PROCESS_SET_INFORMATION)?; unsafe { SetPriorityClass(h.0, PROCESS_CREATION_FLAGS(c)).map_err(e) } }
pub fn set_eco(pid: u32, on: bool) -> Res {
    let h = open(pid, PROCESS_SET_INFORMATION)?;
    let p = PROCESS_POWER_THROTTLING_STATE { Version: 1, ControlMask: 1, StateMask: on as u32 };
    unsafe {
        SetProcessInformation(h.0, ProcessPowerThrottling, &p as *const _ as _, size_of_val(&p) as u32).map_err(e)?;
        SetPriorityClass(h.0, if on { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }).map_err(e)
    }
}
pub fn affinity(pid: u32) -> Result<(usize, usize), String> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (mut a, mut b) = (0, 0);
    unsafe { GetProcessAffinityMask(h.0, &mut a, &mut b).map_err(e)? };
    Ok((a, b))
}
pub fn set_affinity(pid: u32, m: usize) -> Res { let h = open(pid, PROCESS_SET_INFORMATION)?; unsafe { SetProcessAffinityMask(h.0, m).map_err(e) } }

/// Полный дамп памяти в %TEMP%, как в оригинале.
pub fn dump(pid: u32, name: &str) -> Result<String, String> {
    let h = open(pid, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_DUP_HANDLE)?;
    let base = name.trim_end_matches(".exe");
    let dir = std::env::temp_dir();
    let path = (0..1000).map(|i| dir.join(if i == 0 { format!("{base}.DMP") } else { format!("{base} ({i}).DMP") })).find(|p| !p.exists()).ok_or("Нет свободного имени файла.")?;
    let ps = path.to_string_lossy().into_owned();
    unsafe {
        let f = Owned(CreateFileW(PCWSTR(w(&ps).as_ptr()), GENERIC_WRITE.0, FILE_SHARE_NONE, None, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, None).map_err(e)?);
        let r = MiniDumpWriteDump(h.0, pid, f.0, MiniDumpWithFullMemory | MiniDumpWithHandleData | MiniDumpWithUnloadedModules | MiniDumpWithFullMemoryInfo | MiniDumpWithThreadInfo, None, None, None);
        drop(f);
        if let Err(x) = r { let _ = std::fs::remove_file(&path); return Err(e(x)); }
    }
    Ok(ps)
}
pub fn shell(verb: &str, file: &str, args: &str) -> Res {
    let (v, f, a) = (w(verb), w(file), w(args));
    let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI, lpVerb: PCWSTR(v.as_ptr()), lpFile: PCWSTR(f.as_ptr()), lpParameters: PCWSTR(a.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default() };
    unsafe { ShellExecuteExW(&mut i).map_err(e) }
}
pub fn locate(path: &str) -> Res { shell("open", "explorer.exe", &format!("/select,\"{path}\"")) }
pub fn web(q: &str) -> Res {
    let enc: String = q.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    shell("open", &format!("https://www.bing.com/search?q={enc}"), "")
}
pub fn relaunch_admin(args: &str) -> Res { shell("runas", &std::env::current_exe().map_err(|x| x.to_string())?.to_string_lossy(), &format!("/restart {args}")) }
/// Защитник бывает вырезан из системы целиком.
pub fn defender_exe() -> Option<std::path::PathBuf> {
    let dir = wingfx::reg::Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows Defender").and_then(|k| k.str("InstallLocation")).filter(|d| !d.is_empty()).unwrap_or(r"C:\Program Files\Windows Defender".into());
    Some(std::path::Path::new(&dir).join("MpCmdRun.exe")).filter(|p| p.is_file())
}
/// Проверка файла Защитником без лечения: только ответ, чисто или нет.
pub fn defender(path: &str) -> Result<bool, String> {
    use std::os::windows::process::CommandExt;
    let exe = defender_exe().ok_or("На этом компьютере нет Защитника Windows.")?;
    let o = std::process::Command::new(exe).args(["-Scan", "-ScanType", "3", "-File", path, "-DisableRemediation"]).creation_flags(0x0800_0000).output().map_err(|_| "Не удалось запустить Защитник Windows.".to_string())?;
    let t = String::from_utf8_lossy(&o.stdout);
    match o.status.code() {
        Some(0) if t.contains("no threats") => Ok(true),
        Some(2) if t.contains("threat") && !t.contains("failed") => Ok(false),
        c => Err(format!("Защитник Windows не смог проверить файл (код {}). Возможно, он выключен или работает другой антивирус.", c.unwrap_or(-1))),
    }
}


#[derive(Clone, Copy, PartialEq)] pub enum SvcOp { Start, Stop, Restart }
pub fn service(name: &str, op: SvcOp) -> Res {
    unsafe {
        let m = OpenSCManagerW(None, None, SC_MANAGER_CONNECT).map_err(e)?;
        let s = OpenServiceW(m, PCWSTR(w(name).as_ptr()), SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS);
        let r = s.map_err(e).and_then(|s| {
            let r = (|| {
                if op != SvcOp::Start {
                    let mut st = SERVICE_STATUS::default();
                    ControlService(s, SERVICE_CONTROL_STOP, &mut st).map_err(e)?;
                    for _ in 0..100 {
                        if QueryServiceStatus(s, &mut st).is_err() || st.dwCurrentState == SERVICE_STOPPED { break; }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                }
                if op != SvcOp::Stop { StartServiceW(s, None).map_err(e)?; }
                Ok(())
            })();
            let _ = CloseServiceHandle(s);
            r
        });
        let _ = CloseServiceHandle(m);
        r
    }
}
pub fn session(id: u32, logoff: bool) -> Res { unsafe { if logoff { WTSLogoffSession(None, id, false) } else { WTSDisconnectSession(None, id, false) }.map_err(e) } }
pub fn switch_to(h: isize) { unsafe { let h = HWND(h as _); if IsIconic(h).as_bool() { let _ = ShowWindowAsync(h, SW_RESTORE); } let _ = SetForegroundWindow(h); } }
