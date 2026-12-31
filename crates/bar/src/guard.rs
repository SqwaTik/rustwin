//! Страховка: отдельный процесс, который вернёт панель Windows, если наша исчезнет или зависнет.
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use crate::tray::original;

pub fn spawn() -> Option<Child> { Command::new(std::env::current_exe().ok()?).args(["/guard", &std::process::id().to_string()]).creation_flags(CREATE_NO_WINDOW.0).spawn().ok() }
pub fn show_original() { if let Some(h) = original() { unsafe { let _ = ShowWindowAsync(h, SW_SHOWNA); let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS); } } }
pub fn hide_original() -> bool { original().is_some_and(|h| unsafe { IsWindowVisible(h).as_bool() && { let _ = ShowWindowAsync(h, SW_HIDE); true } }) }
pub fn watch(pid: u32) {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) else { return show_original() };
        let mut hung = 0;
        while WaitForSingleObject(p, 5000) == WAIT_TIMEOUT {
            let h = FindWindowW(crate::class(), None).unwrap_or_default();
            hung = if !h.is_invalid() && IsHungAppWindow(h).as_bool() { hung + 1 } else { 0 };
            if hung >= 2 { let _ = TerminateProcess(p, 1); }
        }
        // Проводник Windows мог как раз перезапускаться: ждём, пока его панель появится.
        for _ in 0..40 { if let Some(h) = original() { show_original(); Sleep(200); if IsWindowVisible(h).as_bool() { return; } } Sleep(500); }
    }
}
