//! Сетевой трафик по процессам: провайдер Microsoft-Windows-Kernel-Network.
//! Сеанс трассировки доступен только администратору, как и в оригинале.
use std::collections::HashMap;
use std::sync::Mutex;
use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::System::Diagnostics::Etw::*;
use wingfx::w;

static BYTES: Mutex<Option<HashMap<u32, u64>>> = Mutex::new(None);
const PROVIDER: GUID = GUID::from_u128(0x7DD42A49_5329_4832_8DFD_43D979153A88);
const NAME: &str = "RustWinTaskManagerNet";

pub fn take() -> HashMap<u32, u64> { BYTES.lock().unwrap().as_mut().map(std::mem::take).unwrap_or_default() }

unsafe extern "system" fn on_event(e: *mut EVENT_RECORD) {
    let e = &*e;
    // Отправка и приём TCP/UDP для IPv4 и IPv6; первые поля события — PID и размер.
    if matches!(e.EventHeader.EventDescriptor.Id, 10 | 11 | 26 | 27 | 42 | 43 | 58 | 59) && e.UserDataLength >= 8 {
        let p = e.UserData as *const u32;
        let (pid, n) = (p.read_unaligned(), p.add(1).read_unaligned());
        if let Some(m) = BYTES.lock().unwrap().as_mut() { *m.entry(pid).or_default() += n as u64; }
    }
}
fn props() -> Vec<u64> {
    let mut b = vec![0u64; (size_of::<EVENT_TRACE_PROPERTIES>() + 256) / 8 + 1];
    let p = unsafe { &mut *(b.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES) };
    p.Wnode.BufferSize = (b.len() * 8) as u32;
    p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    p.Wnode.ClientContext = 1;
    p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    p.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
    b
}
pub fn stop() {
    if BYTES.lock().unwrap().take().is_none() { return; }
    let mut b = props();
    unsafe { let _ = ControlTraceW(CONTROLTRACE_HANDLE::default(), PCWSTR(w(NAME).as_ptr()), b.as_mut_ptr() as _, EVENT_TRACE_CONTROL_STOP); }
}
pub fn start() {
    std::thread::spawn(|| unsafe {
        let n = w(NAME);
        // Сеанс мог остаться после аварийного завершения.
        let _ = ControlTraceW(CONTROLTRACE_HANDLE::default(), PCWSTR(n.as_ptr()), props().as_mut_ptr() as _, EVENT_TRACE_CONTROL_STOP);
        let mut h = CONTROLTRACE_HANDLE::default();
        if StartTraceW(&mut h, PCWSTR(n.as_ptr()), props().as_mut_ptr() as _).0 != 0 { return; }
        *BYTES.lock().unwrap() = Some(HashMap::new());
        let _ = EnableTraceEx2(h, &PROVIDER, EVENT_CONTROL_CODE_ENABLE_PROVIDER.0, 4, 0x30, 0, 0, None);
        let mut nm = n.clone();
        let mut l = EVENT_TRACE_LOGFILEW { LoggerName: PWSTR(nm.as_mut_ptr()), ..Default::default() };
        l.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        l.Anonymous2.EventRecordCallback = Some(on_event);
        let t = OpenTraceW(&mut l);
        let _ = ProcessTrace(&[t], None, None);
    });
}
