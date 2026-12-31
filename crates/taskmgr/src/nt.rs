//! Объявления, которых нет в метаданных `windows`.
use std::ffi::c_void;
use windows::Win32::Foundation::HANDLE;
windows::core::link!("ntdll.dll" "system" fn NtQuerySystemInformation(class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32);
windows::core::link!("gdi32.dll" "system" fn D3DKMTOpenAdapterFromLuid(p: *mut OpenLuid) -> i32);
windows::core::link!("gdi32.dll" "system" fn D3DKMTCloseAdapter(p: *const u32) -> i32);
windows::core::link!("gdi32.dll" "system" fn D3DKMTQueryAdapterInfo(p: *mut AdapterQuery) -> i32);
windows::core::link!("gdi32.dll" "system" fn D3DKMTQueryStatistics(p: *mut QueryStats) -> i32);

/// Системное окно «Выполнить»: у функции есть только порядковый номер.
pub unsafe fn run_dialog(h: windows::Win32::Foundation::HWND, title: &[u16], text: &[u16]) {
    use windows::Win32::System::LibraryLoader::*;
    type F = unsafe extern "system" fn(windows::Win32::Foundation::HWND, *mut c_void, *const u16, *const u16, *const u16, u32) -> i32;
    let Ok(m) = GetModuleHandleW(windows::core::w!("shell32.dll")) else { return };
    if let Some(f) = GetProcAddress(m, windows::core::PCSTR(61 as _)) { std::mem::transmute::<_, F>(f)(h, std::ptr::null_mut(), std::ptr::null(), title.as_ptr(), text.as_ptr(), 0); }
}
#[repr(C)] pub struct OpenLuid { pub lo: u32, pub hi: i32, pub h: u32 }
#[repr(C)] pub struct AdapterQuery { pub h: u32, pub ty: u32, pub p: *mut c_void, pub n: u32 }
/// D3DKMT_QUERYSTATISTICS: результат лежит со смещения 24, номер узла/сегмента — с 800.
#[repr(C, align(8))] pub struct QueryStats { pub ty: u32, pub lo: u32, pub hi: i32, pub _p: u32, pub proc_: HANDLE, pub res: [u64; 97], pub id: u32, pub _e: u32 }
const _: () = assert!(size_of::<QueryStats>() == 808);
impl QueryStats {
    pub fn get(ty: u32, luid: (u32, i32), id: u32) -> Option<QueryStats> {
        let mut q = QueryStats { ty, lo: luid.0, hi: luid.1, _p: 0, proc_: HANDLE::default(), res: [0; 97], id, _e: 0 };
        (unsafe { D3DKMTQueryStatistics(&mut q) } >= 0).then_some(q)
    }
}
