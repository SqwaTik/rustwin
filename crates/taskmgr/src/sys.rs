//! Сбор системных данных в отдельном потоке. UI получает готовый снимок.
use crate::sign::Sig;
use crate::nt::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::Services::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::reg::Key;
use wingfx::{from_w, w};

pub const W_PERF: u32 = 1;
pub const W_SERVICES: u32 = 2;
pub const W_USERS: u32 = 4;
pub const MSG_SNAP: u32 = 1;

/// Описание исполняемого файла; заполняется один раз фоновым потоком.
#[derive(Default)]
pub struct FileInfo { pub desc: String, pub company: String, pub icon: Option<(u32, Vec<u8>)> }
pub struct FileEntry { pub path: String, pub info: OnceLock<FileInfo>, pub sig: OnceLock<Sig>, asked: AtomicBool }
impl FileEntry {
    pub fn new(path: String) -> FileEntry { FileEntry { path, info: OnceLock::new(), sig: OnceLock::new(), asked: AtomicBool::new(false) } }
    pub fn with(path: String, info: FileInfo) -> FileEntry { FileEntry { info: OnceLock::from(info), ..FileEntry::new(path) } }
}
#[derive(Default)]
pub struct Static { pub file: Option<Arc<FileEntry>>, pub user: String, pub arch: &'static str, pub cmd: String, pub elevated: Option<bool> }

#[derive(Clone)]
pub struct Proc {
    pub pid: u32, pub ppid: u32, pub start: i64, pub name: Arc<str>, pub st: Arc<Static>,
    pub cpu: f32, pub mem: u64, pub disk: f64, pub net: f64,
    pub session: u32, pub threads: u32, pub handles: u32, pub cpu_time: i64, pub ws: u64, pub commit: u64, pub prio: i32,
    pub suspended: bool, pub eco: bool,
}
#[derive(Clone)] pub struct Win { pub hwnd: isize, pub pid: u32, pub title: String, pub hung: bool }
#[derive(Clone, Default)] pub struct Cpu { pub total: f32, pub kernel: f32, pub cores: Vec<(f32, f32)>, pub ghz: f32, pub procs: u32, pub threads: u32, pub handles: u32, pub uptime: u64 }
#[derive(Clone, Default)] pub struct Mem { pub total: u64, pub avail: u64, pub commit: u64, pub limit: u64, pub cached: u64, pub paged: u64, pub nonpaged: u64, pub modified: u64, pub standby: u64, pub free: u64, pub compressed: u64 }
#[derive(Clone, Default)] pub struct Disk { pub n: u32, pub letters: String, pub model: String, pub kind: &'static str, pub cap: u64, pub fmt: u64, pub system: bool, pub pagefile: bool, pub active: f32, pub resp: f32, pub read: f64, pub write: f64 }
#[derive(Clone, Default)] pub struct Net { pub luid: u64, pub alias: String, pub desc: String, pub wifi: bool, pub speed: u64, pub send: f64, pub recv: f64, pub v4: String, pub v6: String, pub dns: String }
#[derive(Clone, Default)] pub struct Gpu { pub luid: (u32, i32), pub name: String, pub util: f32, pub engines: Vec<(String, f32)>, pub ded: u64, pub ded_max: u64, pub shared: u64, pub shared_max: u64, pub temp: f32, pub drv: String, pub drv_date: String, pub loc: String, pub dx: String }
#[derive(Clone)] pub struct Svc { pub name: String, pub display: String, pub pid: u32, pub state: u32, pub group: String, pub account: String }
#[derive(Clone)] pub struct Sess { pub id: u32, pub user: String, pub client: String, pub state: i32 }
#[derive(Clone, Default)] pub struct HwInfo { pub cpu_name: String, pub base_ghz: f32, pub sockets: u32, pub cores: u32, pub logical: u32, pub l1: u64, pub l2: u64, pub l3: u64, pub virt: bool, pub hyperv: bool, pub ram_speed: u32, pub slots: u32, pub slots_used: u32, pub ram_form: &'static str, pub ram_kind: &'static str, pub installed: u64 }

#[derive(Default)]
pub struct Snap {
    pub procs: Vec<Proc>, pub wins: Vec<Win>, pub cpu: Cpu, pub mem: Mem, pub disks: Vec<Disk>, pub nets: Vec<Net>, pub gpus: Vec<Gpu>,
    pub svcs: Arc<Vec<Svc>>, pub sess: Vec<Sess>, pub disk_pct: f32, pub net_pct: f32, pub irq: f32,
    /// Это новый замер, а не дополнение прежнего именами и значками.
    pub fresh: bool,
}

pub struct Shared { pub snap: Mutex<Option<Snap>>, pub want: AtomicU32, pub period: AtomicU32, pub hidden: AtomicBool, pub kick: Condvar, pub lock: Mutex<bool>, pub hw: OnceLock<HwInfo>, pub cost_us: AtomicU32 }
impl Shared {
    pub fn wake(&self) { *self.lock.lock().unwrap() = true; self.kick.notify_one(); }
}

pub fn elevated() -> bool {
    static E: OnceLock<bool> = OnceLock::new();
    *E.get_or_init(|| unsafe { token_elevated(GetCurrentProcess()).unwrap_or(false) })
}
unsafe fn token_elevated(p: HANDLE) -> Option<bool> {
    let mut t = HANDLE::default();
    OpenProcessToken(p, TOKEN_QUERY, &mut t).ok()?;
    let t = Owned(t);
    let (mut e, mut n) = (0u32, 0u32);
    GetTokenInformation(t.0, TokenElevation, Some(&mut e as *mut _ as _), 4, &mut n).ok()?;
    Some(e != 0)
}
pub struct Owned(pub HANDLE);
impl Drop for Owned { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

pub fn start(hwnd: HWND, period: u32) -> Arc<Shared> {
    let s = Arc::new(Shared { snap: Mutex::new(None), want: AtomicU32::new(0), period: AtomicU32::new(period), hidden: AtomicBool::new(false), kick: Condvar::new(), lock: Mutex::new(false), hw: OnceLock::new(), cost_us: AtomicU32::new(0) });
    let (s2, h) = (s.clone(), hwnd.0 as usize);
    std::thread::Builder::new().name("collector".into()).spawn(move || {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        if elevated() { debug_privilege(); crate::etw::start(); }
        let mut c = Collector::new();
        let post = |snap: Snap| {
            *s2.snap.lock().unwrap() = Some(snap);
            unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_APP + MSG_SNAP, WPARAM(0), LPARAM(0)); }
        };
        // Первый снимок без нагрузки показываем сразу, второй — через 250 мс, уже с процентами.
        post(c.sample(&s2));
        let _ = s2.hw.set(hw_info());
        // Подписи проверяет отдельный поток: чтение файлов с диска не должно задерживать снимки.
        let (sig_tx, sig_rx) = std::sync::mpsc::channel::<Arc<FileEntry>>();
        std::thread::spawn(move || {
            crate::sign::low_priority();
            let post = || unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_APP + MSG_SNAP, WPARAM(1), LPARAM(0)); };
            while let Ok(f) = sig_rx.recv() {
                let mut last = Instant::now();
                for f in std::iter::once(f).chain(sig_rx.try_iter()) {
                    // Большие чужие программы читать при каждом запуске незачем: их проверит страница «Недавно добавленное».
                    if !crate::model::in_windows(&f.path) && std::fs::metadata(&f.path).is_ok_and(|m| m.len() > 16 << 20) { continue; }
                    let _ = f.sig.set(crate::sign::verify(&f.path));
                    if last.elapsed() > Duration::from_millis(300) { post(); last = Instant::now(); }
                }
                post();
            }
        });
        let mut first = true;
        loop {
            let per = s2.period.load(Relaxed);
            let g = s2.lock.lock().unwrap();
            let ms = if first { 250 } else { per as u64 };
            let mut g = if ms == 0 { s2.kick.wait_while(g, |k| !*k).unwrap() } else { s2.kick.wait_timeout_while(g, Duration::from_millis(ms), |k| !*k).unwrap().0 };
            *g = false;
            drop(g);
            first = false;
            let t = Instant::now();
            let snap = c.sample(&s2);
            s2.cost_us.store(t.elapsed().as_micros() as u32, Relaxed);
            let fill: Vec<_> = snap.procs.iter().filter_map(|p| p.st.file.clone()).filter(|f| f.info.get().is_none()).collect();
            let sigs: Vec<_> = snap.procs.iter().filter_map(|p| p.st.file.clone()).filter(|f| !f.asked.swap(true, Relaxed)).collect();
            post(snap);
            for f in sigs { let _ = sig_tx.send(f); }
            if !fill.is_empty() {
                let mut n = 0;
                for f in fill {
                    if f.info.get().is_none() {
                        let _ = f.info.set(crate::fileinfo::load(&f.path, c.icon_px));
                        n += 1;
                        if n % 40 == 0 { unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_APP + MSG_SNAP, WPARAM(1), LPARAM(0)); } }
                    }
                }
                unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_APP + MSG_SNAP, WPARAM(1), LPARAM(0)); }
            }
        }
    }).expect("поток сбора");
    s
}
fn debug_privilege() {
    unsafe {
        let mut t = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut t).is_err() { return; }
        let t = Owned(t);
        let mut p = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
        p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if LookupPrivilegeValueW(None, SE_DEBUG_NAME, &mut p.Privileges[0].Luid).is_ok() {
            let _ = AdjustTokenPrivileges(t.0, false, Some(&p), 0, None, None);
        }
    }
}

struct Prev { start: i64, cpu: i64, io: u64, st: Arc<Static>, name: Arc<str>, seen: u32, eco: Option<bool> }
struct Pdh { q: PDH_HQUERY, c: Vec<PDH_HCOUNTER> }
unsafe impl Send for Pdh {}
fn pdh_open() -> Pdh {
    unsafe {
        let mut q = PDH_HQUERY::default();
        PdhOpenQueryW(None, 0, &mut q);
        let c = [r"\Processor Information(_Total)\% Processor Performance", r"\Memory\Modified Page List Bytes", r"\Memory\Standby Cache Normal Priority Bytes", r"\Memory\Standby Cache Reserve Bytes", r"\Memory\Standby Cache Core Bytes", r"\Memory\Free & Zero Page List Bytes"].iter().map(|n| {
            let mut c = PDH_HCOUNTER::default();
            PdhAddEnglishCounterW(q, PCWSTR(w(n).as_ptr()), 0, &mut c);
            c
        }).collect();
        PdhCollectQueryData(q);
        Pdh { q, c }
    }
}
struct Collector {
    pdh_rx: std::sync::mpsc::Receiver<Pdh>,
    buf: Vec<u64>, prev: HashMap<u32, Prev>, files: HashMap<String, Arc<FileEntry>>, tick: u32, last: Instant, cores: Vec<[i64; 5]>, ncpu: usize,
    pdh: Option<Pdh>, disks: Vec<(Disk, DISK_PERFORMANCE)>, nets: HashMap<u64, (u64, u64)>, net_addr: HashMap<u64, (String, String, String)>, gpus: Vec<GpuSrc>, gpu_init: bool,
    svcs: Arc<Vec<Svc>>, svc_cfg: HashMap<String, (String, String)>, icon_px: u32, base_mhz: f32, devs: Vec<(String, String)>,
}
struct GpuSrc { g: Gpu, h: u32, nodes: Vec<(String, u64)>, segs: u32, last: Instant, dx: Option<Arc<OnceLock<String>>> }

impl Collector {
    fn new() -> Collector {
        let mut n = SYSTEM_INFO::default();
        unsafe { GetNativeSystemInfo(&mut n) };
        let base = Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0").and_then(|k| k.u32("~MHz")).unwrap_or(0) as f32;
        let (tx, pdh_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let _ = tx.send(pdh_open()); });
        Collector { pdh_rx, buf: vec![0; 1 << 16], prev: HashMap::new(), files: HashMap::new(), tick: 0, last: Instant::now(), cores: vec![], ncpu: n.dwNumberOfProcessors as usize,
            pdh: None, disks: vec![], nets: HashMap::new(), net_addr: HashMap::new(), gpus: vec![], gpu_init: false, svcs: Arc::new(vec![]), svc_cfg: HashMap::new(), icon_px: 32, base_mhz: base, devs: devices() }
    }

    fn sample(&mut self, sh: &Shared) -> Snap {
        let want = sh.want.load(Relaxed);
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64().max(0.001);
        let first = self.tick == 0;
        self.last = now;
        let mut s = Snap { fresh: true, ..Default::default() };
        let hidden = sh.hidden.load(Relaxed);
        // Свёрнутому окну нужны только графики; службы и окна не опрашиваем.
        if !hidden && (first || self.tick % 5 == 0 || want & W_SERVICES != 0) { self.services(); }
        s.svcs = self.svcs.clone();
        self.procs(&mut s, dt, first);
        if !hidden { s.wins = windows_list(); }
        self.cpu(&mut s, first);
        self.mem(&mut s, first);
        self.disks(&mut s, first);
        self.nets(&mut s, dt, first);
        if !first { self.gpus(&mut s, want & W_PERF != 0); }
        if want & W_USERS != 0 || first { s.sess = sessions(); }
        s.disk_pct = s.disks.iter().map(|d| d.active).fold(0.0, f32::max);
        s.net_pct = s.nets.iter().filter(|n| n.speed > 0).map(|n| (n.send + n.recv) as f32 / n.speed as f32 * 100.0).fold(0.0, f32::max).min(100.0);
        self.tick += 1;
        s
    }

    fn query(&mut self, class: u32) -> bool {
        loop {
            let len = self.buf.len() * 8;
            let mut ret = 0;
            let r = unsafe { NtQuerySystemInformation(class, self.buf.as_mut_ptr() as _, len as u32, &mut ret) };
            if r >= 0 { return true; }
            if r as u32 != 0xC0000004 { return false; }
            self.buf.resize((ret as usize).max(len) / 8 + 8192, 0);
        }
    }

    fn procs(&mut self, s: &mut Snap, dt: f64, first: bool) {
        let full = elevated() && self.query(148);
        if !full && !self.query(5) { return; }
        let buf = std::mem::take(&mut self.buf);
        let base = buf.as_ptr() as *const u8;
        let end = buf.len() * 8;
        let net = crate::etw::take();
        let (mut off, tick) = (0usize, self.tick);
        let cap = dt * 1e7 * self.ncpu as f64;
        unsafe {
            let u = |o: usize| (base.add(o) as *const u32).read_unaligned();
            let q = |o: usize| (base.add(o) as *const u64).read_unaligned();
            loop {
                let p = off;
                let next = u(p) as usize;
                let nthr = u(p + 4) as usize;
                let (pid, ppid) = (q(p + 0x50) as u32, q(p + 0x58) as u32);
                let start = q(p + 0x20) as i64;
                let ct = (q(p + 0x28) + q(p + 0x30)) as i64;
                let tsz = if full { 0x88 } else { 0x50 };
                let mut io = q(p + 0xE8) + q(p + 0xF0);
                let mut sid = None;
                if full {
                    // SYSTEM_PROCESS_INFORMATION_EXTENSION: настоящий дисковый ввод-вывод и SID владельца.
                    let x = p + 0x100 + nthr * tsz;
                    let lim = if next > 0 { p + next } else { end };
                    if x + 0x40 <= lim {
                        io = q(x).wrapping_add(q(x + 8));
                        let so = u(x + 0x34) as usize;
                        if so > 0 && x + so + 12 <= lim { sid = Some(PSID(base.add(x + so) as _)); }
                    }
                }
                let mut susp = nthr > 0 && pid > 4;
                for i in 0..nthr {
                    let t = p + 0x100 + i * tsz;
                    if t + 0x50 > end { break; }
                    if u(t + 0x44) != 5 || u(t + 0x48) != 5 { susp = false; break; }
                }
                let known = self.prev.get(&pid).filter(|v| v.start == start);
                let eco = known.and_then(|v| v.eco);
                let (cpu, disk, st, name) = match known {
                    Some(v) => (((ct - v.cpu) as f64 / cap * 100.0).clamp(0.0, 100.0) as f32, io.saturating_sub(v.io) as f64 / dt, v.st.clone(), v.name.clone()),
                    None => {
                        let (nl, np) = (u(p + 0x38) as u16 as usize / 2, q(p + 0x40) as *const u16);
                        let name: Arc<str> = if pid == 0 { "Бездействие системы".into() } else if np.is_null() { "System".into() } else { String::from_utf16_lossy(std::slice::from_raw_parts(np, nl)).into() };
                        let st = Arc::new(self.static_info(pid, &name, sid));
                        (0.0, 0.0, st, name)
                    }
                };
                self.prev.insert(pid, Prev { start, cpu: ct, io, st: st.clone(), name: name.clone(), seen: tick, eco });
                let suspended = susp;
                s.procs.push(Proc { pid, ppid, start, name, st, cpu: if first { 0.0 } else { cpu }, mem: q(p + 8), disk: if pid == 0 || first { 0.0 } else { disk },
                    net: net.get(&pid).map_or(0.0, |b| *b as f64 * 8.0 / dt), session: u(p + 0x64), threads: nthr as u32, handles: u(p + 0x60), cpu_time: ct, ws: q(p + 0x90), commit: q(p + 0xB8), prio: u(p + 0x48) as i32,
                    suspended, eco: false });
                s.cpu.threads += nthr as u32 * (pid != 0) as u32;
                s.cpu.handles += u(p + 0x60);
                if &*s.procs.last().unwrap().name == "Memory Compression" { s.mem.compressed = q(p + 0x90); }
                if next == 0 { break; }
                off += next;
            }
        }
        self.buf = buf;
        self.prev.retain(|_, v| v.seen == tick);
        // Режим меняется редко: у каждого процесса перепроверяем раз в четыре снимка, вразнобой.
        for p in s.procs.iter_mut().filter(|p| p.prio <= 4 && p.pid > 4) {
            let Some(v) = self.prev.get_mut(&p.pid) else { continue };
            if v.eco.is_none() || (tick + p.pid / 4) % 4 == 0 { v.eco = Some(is_eco(p.pid)); }
            p.eco = v.eco == Some(true);
        }
        s.cpu.procs = s.procs.len() as u32;
    }

    fn static_info(&mut self, pid: u32, name: &str, sid: Option<PSID>) -> Static {
        let mut st = Static { arch: "x64", ..Default::default() };
        if pid == 0 || pid == 4 { st.user = "СИСТЕМА".into(); return st; }
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let h = Owned(h);
                let (mut m, mut nm) = (IMAGE_FILE_MACHINE(0), IMAGE_FILE_MACHINE(0));
                if IsWow64Process2(h.0, &mut m, Some(&mut nm)).is_ok() { st.arch = match (m.0, nm.0) { (0x14c, _) => "x86", (0, 0xAA64) => "ARM64", (0x1C4, _) => "ARM", _ => "x64" }; }
                st.elevated = token_elevated(h.0);
                st.user = token_user(h.0);
                st.cmd = cmdline(h.0);
            }
            if st.user.is_empty() { if let Some(s) = sid { st.user = sid_name(s); } }
        }
        if st.user.is_empty() {
            if let Some(v) = self.svcs.iter().find(|v| v.pid == pid) { st.user = v.account.clone(); }
            else if ["smss.exe", "csrss.exe", "wininit.exe", "services.exe", "lsass.exe", "winlogon.exe", "Registry", "Memory Compression", "Secure System", "LsaIso.exe"].contains(&name) { st.user = "СИСТЕМА".into(); }
        }
        // Путь по PID отдаёт ядро, в том числе для чужих процессов: открывать их не нужно.
        st.file = image_path(pid, &self.devs).map(|path| self.files.entry(path.clone()).or_insert_with(|| Arc::new(FileEntry::new(path))).clone());
        st
    }
    fn services(&mut self) {
        unsafe {
            let Ok(m) = OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE) else { return };
            let (mut need, mut n, mut res) = (0, 0, 0);
            let _ = EnumServicesStatusExW(m, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, None, &mut need, &mut n, Some(&mut res), None);
            let mut b = vec![0u64; need as usize / 8 + 1024];
            let bytes = std::slice::from_raw_parts_mut(b.as_mut_ptr() as *mut u8, b.len() * 8);
            res = 0;
            if EnumServicesStatusExW(m, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, Some(bytes), &mut need, &mut n, Some(&mut res), None).is_ok() {
                let v = std::slice::from_raw_parts(b.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, n as usize);
                let out = v.iter().map(|e| {
                    let name = e.lpServiceName.to_string().unwrap_or_default();
                    let (group, account) = self.svc_cfg.entry(name.clone()).or_insert_with(|| svc_config(&name)).clone();
                    Svc { display: e.lpDisplayName.to_string().unwrap_or_default(), pid: e.ServiceStatusProcess.dwProcessId, state: e.ServiceStatusProcess.dwCurrentState.0, name, group, account }
                }).collect();
                self.svcs = Arc::new(out);
            }
            let _ = CloseServiceHandle(m);
        }
    }

    fn cpu(&mut self, s: &mut Snap, first: bool) {
        // SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION: idle, kernel, user, dpc, irq, счётчик.
        let mut b = vec![[0i64; 6]; self.ncpu];
        if unsafe { NtQuerySystemInformation(8, b.as_mut_ptr() as _, (self.ncpu * 48) as u32, std::ptr::null_mut()) } < 0 { return; }
        let cur: Vec<[i64; 5]> = b.iter().map(|c| [c[0], c[1], c[2], c[3], c[4]]).collect();
        if !first && self.cores.len() == cur.len() {
            let (mut busy, mut kern, mut all, mut irq) = (0i64, 0i64, 0i64, 0i64);
            for (a, b) in cur.iter().zip(&self.cores) {
                let d: Vec<i64> = (0..5).map(|i| a[i] - b[i]).collect();
                let tot = (d[1] + d[2]).max(1);
                let (bz, kr) = ((tot - d[0]).max(0), (d[1] - d[0]).max(0));
                s.cpu.cores.push(((bz as f32 / tot as f32 * 100.0).min(100.0), (kr as f32 / tot as f32 * 100.0).min(100.0)));
                busy += bz; kern += kr; all += tot; irq += d[3] + d[4];
            }
            let f = 100.0 / all.max(1) as f32;
            s.cpu.total = (busy as f32 * f).min(100.0);
            s.cpu.kernel = (kern as f32 * f).min(100.0);
            s.irq = irq as f32 * f;
        } else { s.cpu.cores = vec![(0.0, 0.0); self.ncpu]; }
        self.cores = cur;
        s.cpu.uptime = unsafe { GetTickCount64() } / 1000;
    }

    fn mem(&mut self, s: &mut Snap, first: bool) {
        let mut p = PERFORMANCE_INFORMATION::default();
        unsafe { let _ = GetPerformanceInfo(&mut p, size_of::<PERFORMANCE_INFORMATION>() as u32); }
        let k = p.PageSize as u64;
        let m = &mut s.mem;
        (m.total, m.avail, m.commit, m.limit, m.paged, m.nonpaged) = (p.PhysicalTotal as u64 * k, p.PhysicalAvailable as u64 * k, p.CommitTotal as u64 * k, p.CommitLimit as u64 * k, p.KernelPaged as u64 * k, p.KernelNonpaged as u64 * k);
        s.cpu.ghz = self.base_mhz / 1000.0;
        if first { return; }
        // Открытие PDH занимает до секунды, поэтому идёт в стороне от первого замера.
        if self.pdh.is_none() { self.pdh = self.pdh_rx.try_recv().ok(); }
        let Some(d) = self.pdh.as_ref() else { m.cached = m.avail; return };
        unsafe {
            PdhCollectQueryData(d.q);
            let v = |i: usize| { let mut o = PDH_FMT_COUNTERVALUE::default(); if PdhGetFormattedCounterValue(d.c[i], PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000), None, &mut o) == 0 { o.Anonymous.doubleValue } else { 0.0 } };
            if v(0) > 0.0 { s.cpu.ghz = self.base_mhz * v(0) as f32 / 100_000.0; }
            m.modified = v(1) as u64;
            m.standby = (v(2) + v(3) + v(4)) as u64;
            m.free = v(5) as u64;
            m.cached = m.modified + m.standby;
        }
    }

    fn disks(&mut self, s: &mut Snap, first: bool) {
        if first || self.tick % 15 == 0 {
            let old = std::mem::take(&mut self.disks);
            for d in disk_list() {
                let perf = old.iter().find(|o| o.0.n == d.n).map(|o| o.1).unwrap_or_else(|| disk_perf(d.n).unwrap_or_default());
                self.disks.push((d, perf));
            }
        }
        for (d, last) in &mut self.disks {
            if let Some(p) = disk_perf(d.n) {
                let t = (p.QueryTime - last.QueryTime) as f64;
                if t > 0.0 {
                    let sec = t / 1e7;
                    d.active = (100.0 - (p.IdleTime - last.IdleTime) as f64 / t * 100.0).clamp(0.0, 100.0) as f32;
                    let ops = p.ReadCount.wrapping_sub(last.ReadCount) as f64 + p.WriteCount.wrapping_sub(last.WriteCount) as f64;
                    d.resp = if ops > 0.0 { ((p.ReadTime - last.ReadTime + p.WriteTime - last.WriteTime) as f64 / ops / 1e4) as f32 } else { 0.0 };
                    d.read = (p.BytesRead - last.BytesRead) as f64 / sec;
                    d.write = (p.BytesWritten - last.BytesWritten) as f64 / sec;
                }
                *last = p;
            }
            s.disks.push(d.clone());
        }
    }

    fn nets(&mut self, s: &mut Snap, dt: f64, first: bool) {
        if first || self.tick % 10 == 0 { self.net_addr = net_addrs(); }
        unsafe {
            let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut t).0 != 0 { return; }
            for i in std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize) {
                let flags = i.InterfaceAndOperStatusFlags._bitfield;
                if !matches!(i.Type, 6 | 71) || i.OperStatus.0 != 1 || flags & 2 != 0 { continue; }
                let luid = i.InterfaceLuid.Value;
                let (ps, pr) = self.nets.insert(luid, (i.OutOctets, i.InOctets)).unwrap_or((i.OutOctets, i.InOctets));
                let a = self.net_addr.get(&luid).cloned().unwrap_or_default();
                s.nets.push(Net { luid, alias: from_w(&i.Alias), desc: from_w(&i.Description), wifi: i.Type == 71, speed: i.ReceiveLinkSpeed.max(i.TransmitLinkSpeed), send: i.OutOctets.saturating_sub(ps) as f64 * 8.0 / dt, recv: i.InOctets.saturating_sub(pr) as f64 * 8.0 / dt, v4: a.0, v6: a.1, dns: a.2 });
            }
            FreeMibTable(t as _);
        }
    }

    fn gpus(&mut self, s: &mut Snap, detail: bool) {
        if !std::mem::replace(&mut self.gpu_init, true) { self.gpus = gpu_list(); }
        for g in &mut self.gpus {
            let now = Instant::now();
            let dt = now.duration_since(g.last).as_secs_f64().max(0.001);
            g.last = now;
            let mut eng: Vec<(String, f32)> = vec![];
            for (i, (name, last)) in g.nodes.iter_mut().enumerate() {
                let Some(q) = QueryStats::get(5, g.g.luid, i as u32) else { continue };
                let rt = q.res[0];
                let u = if *last == 0 { 0.0 } else { (rt.saturating_sub(*last) as f64 / 1e7 / dt * 100.0).min(100.0) as f32 };
                *last = rt;
                match eng.iter_mut().find(|e| e.0 == *name) { Some(e) => e.1 = e.1.max(u), None => eng.push((name.clone(), u)) }
            }
            g.g.util = eng.iter().map(|e| e.1).fold(0.0, f32::max);
            g.g.engines = eng;
            (g.g.ded, g.g.shared) = (0, 0);
            for i in 0..g.segs {
                if let Some(q) = QueryStats::get(3, g.g.luid, i) {
                    if q.res[5] as u32 != 0 { g.g.shared += q.res[2]; } else { g.g.ded += q.res[2]; }
                }
            }
            if detail {
                let mut p = [0u8; 64];
                let mut a = AdapterQuery { h: g.h, ty: 62, p: p.as_mut_ptr() as _, n: 64 };
                if unsafe { D3DKMTQueryAdapterInfo(&mut a) } >= 0 { g.g.temp = u32::from_le_bytes(p[56..60].try_into().unwrap()) as f32 / 10.0; }
                if g.g.dx.is_empty() {
                    // Создание устройства D3D12 будит дискретную видеокарту: один раз и в своём потоке.
                    let luid = g.g.luid;
                    let c = g.dx.get_or_insert_with(|| { let c = Arc::new(OnceLock::new()); let k = c.clone(); std::thread::spawn(move || { let _ = k.set(dx_level(luid)); }); c });
                    if let Some(v) = c.get() { g.g.dx = v.clone(); }
                }
            }
            s.gpus.push(g.g.clone());
        }
    }
}

fn image_path(pid: u32, devs: &[(String, String)]) -> Option<String> {
    let mut b = [0u16; 1024];
    #[repr(C)] struct Q { pid: usize, len: u16, max: u16, _p: u32, buf: *mut u16 }
    let mut q = Q { pid: pid as usize, len: 0, max: 2046, _p: 0, buf: b.as_mut_ptr() };
    if unsafe { NtQuerySystemInformation(88, &mut q as *mut _ as _, 24, std::ptr::null_mut()) } < 0 || q.len == 0 { return None; }
    let nt = String::from_utf16_lossy(&b[..q.len as usize / 2]);
    devs.iter().find_map(|(d, l)| nt.strip_prefix(d.as_str()).filter(|r| r.starts_with('\\')).map(|r| format!("{l}{r}")))
}
/// `\Device\HarddiskVolumeN` → буква диска.
fn devices() -> Vec<(String, String)> {
    let m = unsafe { GetLogicalDrives() };
    (0..26).filter(|i| m >> i & 1 == 1).filter_map(|i| {
        let l = format!("{}:", (b'A' + i as u8) as char);
        let mut b = [0u16; 512];
        (unsafe { QueryDosDeviceW(PCWSTR(w(&l).as_ptr()), Some(&mut b)) } > 0).then(|| (from_w(&b), l))
    }).collect()
}
fn is_eco(pid: u32) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let h = Owned(h);
        let mut p = PROCESS_POWER_THROTTLING_STATE { Version: 1, ..Default::default() };
        GetProcessInformation(h.0, ProcessPowerThrottling, &mut p as *mut _ as _, size_of_val(&p) as u32).is_ok() && p.StateMask & 1 != 0 && GetPriorityClass(h.0) == IDLE_PRIORITY_CLASS.0
    }
}
unsafe fn token_user(p: HANDLE) -> String {
    let mut t = HANDLE::default();
    if OpenProcessToken(p, TOKEN_QUERY, &mut t).is_err() { return String::new(); }
    let t = Owned(t);
    let mut b = [0u64; 32];
    let mut n = 0;
    if GetTokenInformation(t.0, TokenUser, Some(b.as_mut_ptr() as _), 256, &mut n).is_err() { return String::new(); }
    sid_name((*(b.as_ptr() as *const TOKEN_USER)).User.Sid)
}
/// Имена учётных записей запрашиваются у LSA один раз на SID.
fn sid_name(sid: PSID) -> String {
    static C: Mutex<Option<HashMap<Vec<u8>, String>>> = Mutex::new(None);
    unsafe {
        let len = GetLengthSid(sid) as usize;
        let key = std::slice::from_raw_parts(sid.0 as *const u8, len.min(68)).to_vec();
        let mut c = C.lock().unwrap();
        c.get_or_insert_default().entry(key).or_insert_with(|| {
            let (mut n, mut d) = ([0u16; 256], [0u16; 256]);
            let (mut nl, mut dl, mut u) = (256, 256, SID_NAME_USE::default());
            if LookupAccountSidW(None, sid, Some(PWSTR(n.as_mut_ptr())), &mut nl, Some(PWSTR(d.as_mut_ptr())), &mut dl, &mut u).is_ok() { from_w(&n) } else { String::new() }
        }).clone()
    }
}
unsafe fn cmdline(h: HANDLE) -> String {
    windows::core::link!("ntdll.dll" "system" fn NtQueryInformationProcess(h: HANDLE, c: u32, p: *mut core::ffi::c_void, n: u32, r: *mut u32) -> i32);
    let mut b = vec![0u64; 1024];
    let mut n = 0;
    let mut r = NtQueryInformationProcess(h, 60, b.as_mut_ptr() as _, 8192, &mut n);
    if r < 0 && n > 8192 && n < 1 << 20 { b.resize(n as usize / 8 + 1, 0); r = NtQueryInformationProcess(h, 60, b.as_mut_ptr() as _, (b.len() * 8) as u32, &mut n); }
    if r < 0 { return String::new(); }
    let (l, p) = (b[0] as u16 as usize / 2, b[1] as *const u16);
    if p.is_null() { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(p, l)) }
}
fn svc_config(name: &str) -> (String, String) {
    let Some(k) = Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, &format!(r"SYSTEM\CurrentControlSet\Services\{name}")) else { return Default::default() };
    let img = k.str("ImagePath").unwrap_or_default();
    let mut it = img.split_whitespace();
    let group = it.by_ref().find(|x| x.eq_ignore_ascii_case("-k")).and_then(|_| it.next()).unwrap_or("").to_string();
    let a = k.str("ObjectName").unwrap_or_default();
    let l = a.to_lowercase();
    (group, if l.ends_with("localservice") { "LOCAL SERVICE".into() } else if l.ends_with("networkservice") { "NETWORK SERVICE".into() } else if l == "localsystem" { "СИСТЕМА".into() } else { a.rsplit('\\').next().unwrap_or("").into() })
}

extern "system" fn enum_win(h: HWND, l: LPARAM) -> BOOL {
    unsafe {
        let v = &mut *(l.0 as *mut Vec<Win>);
        if !IsWindowVisible(h).as_bool() || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) { return true.into(); }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0 { return true.into(); }
        let mut cl = 0u32;
        let _ = windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(h, windows::Win32::Graphics::Dwm::DWMWA_CLOAKED, &mut cl as *mut _ as _, 4);
        if cl & 2 != 0 { return true.into(); } // скрыто оболочкой: приостановленные UWP
        let mut b = [0u16; 512];
        // InternalGetWindowText читает заголовок из ядра и не ждёт зависшее окно.
        if InternalGetWindowText(h, &mut b) == 0 { return true.into(); }
        let mut c = [0u16; 64];
        GetClassNameW(h, &mut c);
        let c = from_w(&c);
        if c == "Progman" { return true.into(); }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if c == "ApplicationFrameWindow" {
            if let Ok(k) = FindWindowExW(Some(h), None, windows::core::w!("Windows.UI.Core.CoreWindow"), None) { GetWindowThreadProcessId(k, Some(&mut pid)); }
        }
        v.push(Win { hwnd: h.0 as isize, pid, title: from_w(&b), hung: IsHungAppWindow(h).as_bool() });
    }
    true.into()
}
fn windows_list() -> Vec<Win> {
    let mut v: Vec<Win> = vec![];
    unsafe { let _ = EnumWindows(Some(enum_win), LPARAM(&mut v as *mut _ as isize)); }
    v
}

fn open_dev(path: &str) -> Option<Owned> {
    unsafe { CreateFileW(PCWSTR(w(path).as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok().map(Owned) }
}
fn ioctl<T: Default>(h: &Owned, code: u32) -> Option<T> {
    let (mut o, mut n) = (T::default(), 0);
    unsafe { DeviceIoControl(h.0, code, None, 0, Some(&mut o as *mut _ as _), size_of::<T>() as u32, Some(&mut n), None).ok()?; }
    Some(o)
}
fn disk_perf(n: u32) -> Option<DISK_PERFORMANCE> { ioctl(&open_dev(&format!(r"\\.\PhysicalDrive{n}"))?, IOCTL_DISK_PERFORMANCE) }
fn disk_list() -> Vec<Disk> {
    let mut vol: Vec<(u32, String, u64)> = vec![];
    let m = unsafe { GetLogicalDrives() };
    for l in (0..26u8).filter(|i| m >> i & 1 == 1).map(|i| (b'A' + i) as char) {
        if unsafe { GetDriveTypeW(PCWSTR(w(&format!("{l}:\\")).as_ptr())) } == 4 { continue; }
        let Some(h) = open_dev(&format!(r"\\.\{l}:")) else { continue };
        if let Some(e) = ioctl::<VOLUME_DISK_EXTENTS>(&h, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS) {
            let mut t = 0u64;
            unsafe { let _ = GetDiskFreeSpaceExW(PCWSTR(w(&format!("{l}:\\")).as_ptr()), None, Some(&mut t), None); }
            vol.push((e.Extents[0].DiskNumber, format!("{l}:"), t));
        }
    }
    let sysd = std::env::var("SystemDrive").unwrap_or("C:".into());
    let pf = Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management").and_then(|k| k.bytes("ExistingPageFiles")).map(|b| String::from_utf16_lossy(&b.1.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())).unwrap_or_default().to_uppercase();
    let mut out = vec![];
    for n in 0..16 {
        let Some(h) = open_dev(&format!(r"\\.\PhysicalDrive{n}")) else { continue };
        let mine: Vec<_> = vol.iter().filter(|v| v.0 == n).collect();
        let mut d = Disk { n, letters: mine.iter().map(|v| v.1.as_str()).collect::<Vec<_>>().join(" "), fmt: mine.iter().map(|v| v.2).sum(), system: mine.iter().any(|v| v.1.eq_ignore_ascii_case(&sysd)), pagefile: mine.iter().any(|v| pf.contains(&v.1)), kind: "HDD", ..Default::default() };
        let Some(g) = ioctl::<DISK_GEOMETRY_EX>(&h, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX) else { continue };
        d.cap = g.DiskSize as u64;
        unsafe {
            let prop = |id| STORAGE_PROPERTY_QUERY { PropertyId: id, QueryType: PropertyStandardQuery, ..Default::default() };
            let mut b = [0u64; 128];
            let mut r = 0;
            let q = prop(StorageDeviceProperty);
            if DeviceIoControl(h.0, IOCTL_STORAGE_QUERY_PROPERTY, Some(&q as *const _ as _), size_of_val(&q) as u32, Some(b.as_mut_ptr() as _), 1024, Some(&mut r), None).is_ok() {
                let e = &*(b.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR);
                let s = |o: u32| if o == 0 || o >= 1024 { String::new() } else { std::ffi::CStr::from_ptr((b.as_ptr() as *const i8).add(o as usize)).to_string_lossy().trim().to_string() };
                d.model = format!("{} {}", s(e.VendorIdOffset), s(e.ProductIdOffset)).trim().to_string();
                if e.BusType.0 == 7 { d.kind = "USB"; } else if e.RemovableMedia { d.kind = "Сменный"; }
                let nvme = e.BusType.0 == 17;
                let q = prop(StorageDeviceSeekPenaltyProperty);
                let mut sp = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
                if d.kind == "HDD" && DeviceIoControl(h.0, IOCTL_STORAGE_QUERY_PROPERTY, Some(&q as *const _ as _), size_of_val(&q) as u32, Some(&mut sp as *mut _ as _), size_of_val(&sp) as u32, Some(&mut r), None).is_ok() && !sp.IncursSeekPenalty { d.kind = if nvme { "SSD (NVMe)" } else { "SSD" }; }
            }
        }
        out.push(d);
    }
    out
}

fn net_addrs() -> HashMap<u64, (String, String, String)> {
    use windows::Win32::Networking::WinSock::*;
    let mut out: HashMap<u64, (String, String, String)> = HashMap::new();
    unsafe {
        let mut n = 32768u32;
        let mut b = vec![0u64; n as usize / 8];
        let f = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        if GetAdaptersAddresses(AF_UNSPEC.0 as u32, f, None, Some(b.as_mut_ptr() as _), &mut n) != 0 {
            b.resize(n as usize / 8 + 1, 0);
            if GetAdaptersAddresses(AF_UNSPEC.0 as u32, f, None, Some(b.as_mut_ptr() as _), &mut n) != 0 { return out; }
        }
        let mut a = b.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while let Some(x) = a.as_ref() {
            let e = out.entry(x.Luid.Value).or_default();
            e.2 = x.DnsSuffix.to_string().unwrap_or_default();
            let mut u = x.FirstUnicastAddress;
            while let Some(y) = u.as_ref() {
                if let Some(sa) = y.Address.lpSockaddr.as_ref() {
                    if sa.sa_family == AF_INET && e.0.is_empty() { e.0 = std::net::Ipv4Addr::from((*(y.Address.lpSockaddr as *const SOCKADDR_IN)).sin_addr.S_un.S_addr.to_ne_bytes()).to_string(); }
                    if sa.sa_family == AF_INET6 && e.1.is_empty() { let q = &*(y.Address.lpSockaddr as *const SOCKADDR_IN6); e.1 = std::net::Ipv6Addr::from(q.sin6_addr.u.Byte).to_string(); if e.1.starts_with("fe80") { let z = q.Anonymous.sin6_scope_id; e.1 += &format!("%{z}"); } }
                }
                u = y.Next;
            }
            a = x.Next;
        }
    }
    out
}

fn gpu_list() -> Vec<GpuSrc> {
    let mut v: Vec<GpuSrc> = vec![];
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return v };
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            i += 1;
            let Ok(d) = a.GetDesc1() else { continue };
            let luid = (d.AdapterLuid.LowPart, d.AdapterLuid.HighPart);
            if d.Flags & 2 != 0 || v.iter().any(|g| g.g.luid == luid) { continue; }
            let mut o = OpenLuid { lo: luid.0, hi: luid.1, h: 0 };
            if D3DKMTOpenAdapterFromLuid(&mut o) < 0 { continue; }
            let Some(q) = QueryStats::get(0, luid, 0) else { let _ = D3DKMTCloseAdapter(&o.h); continue };
            let (segs, nodes) = (q.res[0] as u32, (q.res[0] >> 32) as u32);
            let mut g = Gpu { luid, name: from_w(&d.Description), ded_max: d.DedicatedVideoMemory as u64, shared_max: d.SharedSystemMemory as u64, ..Default::default() };
            let names = (0..nodes.min(64)).map(|n| {
                let mut b = [0u8; 80];
                b[..4].copy_from_slice(&n.to_le_bytes());
                let mut q = AdapterQuery { h: o.h, ty: 25, p: b.as_mut_ptr() as _, n: 78 };
                if D3DKMTQueryAdapterInfo(&mut q) < 0 { return (format!("Engine {n}"), 0); }
                let ty = u32::from_le_bytes(b[4..8].try_into().unwrap());
                let fr: Vec<u16> = b[8..72].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                (match ty { 1 => "3D".into(), 2 => "Video Decode".into(), 3 => "Video Encode".into(), 4 => "Video Processing".into(), 5 => "Scene Assembly".into(), 6 => "Copy".into(), 7 => "Overlay".into(), 8 => "Security".into(), _ => { let s = from_w(&fr); if s.is_empty() { format!("Engine {n}") } else { s } } }, 0)
            }).collect();
            let mut ad = [0u32; 3];
            let mut q = AdapterQuery { h: o.h, ty: 6, p: ad.as_mut_ptr() as _, n: 12 };
            if D3DKMTQueryAdapterInfo(&mut q) >= 0 { g.loc = format!("PCI-шина {}, устройство {}, функция {}", ad[0], ad[1], ad[2]); }
            const C: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
            for n in 0..12 {
                let Some(k) = Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, &format!(r"{C}\{n:04}")) else { continue };
                if k.str("DriverDesc").as_deref() == Some(&g.name) {
                    g.drv = k.str("DriverVersion").unwrap_or_default();
                    let p: Vec<String> = k.str("DriverDate").unwrap_or_default().split('-').map(|s| format!("{s:0>2}")).collect();
                    if p.len() == 3 { g.drv_date = format!("{}.{}.{}", p[1], p[0], p[2]); }
                }
            }
            v.push(GpuSrc { g, h: o.h, nodes: names, segs, last: Instant::now(), dx: None });
        }
    }
    v
}
fn dx_level(luid: (u32, i32)) -> String {
    use windows::Win32::Graphics::Direct3D::*;
    use windows::Win32::Graphics::Direct3D12::*;
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory4>() else { return String::new() };
        let Ok(a) = f.EnumAdapterByLuid::<IDXGIAdapter>(LUID { LowPart: luid.0, HighPart: luid.1 }) else { return String::new() };
        for (l, n) in [(D3D_FEATURE_LEVEL_12_2, "12.2"), (D3D_FEATURE_LEVEL_12_1, "12.1"), (D3D_FEATURE_LEVEL_12_0, "12.0"), (D3D_FEATURE_LEVEL_11_1, "11.1"), (D3D_FEATURE_LEVEL_11_0, "11.0")] {
            if D3D12CreateDevice(&a, l, std::ptr::null_mut::<Option<ID3D12Device>>()).is_ok() { return format!("12 (FL {n})"); }
        }
    }
    String::new()
}

fn sessions() -> Vec<Sess> {
    unsafe {
        let (mut p, mut n) = (std::ptr::null_mut(), 0);
        if WTSEnumerateSessionsW(None, 0, 1, &mut p, &mut n).is_err() { return vec![]; }
        let q = |id: u32, c| { let (mut b, mut l) = (PWSTR::null(), 0); if WTSQuerySessionInformationW(None, id, c, &mut b, &mut l).is_err() { return String::new(); } let s = b.to_string().unwrap_or_default(); WTSFreeMemory(b.0 as _); s };
        let v = std::slice::from_raw_parts(p, n as usize).iter().filter_map(|s| { let user = q(s.SessionId, WTSUserName); (!user.is_empty()).then(|| Sess { id: s.SessionId, user, client: q(s.SessionId, WTSClientName), state: s.State.0 }) }).collect();
        WTSFreeMemory(p as _);
        v
    }
}

fn hw_info() -> HwInfo {
    let mut h = HwInfo::default();
    if let Some(k) = Key::open(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0") {
        h.cpu_name = k.str("ProcessorNameString").unwrap_or_default().trim().to_string();
        h.base_ghz = k.u32("~MHz").unwrap_or(0) as f32 / 1000.0;
    }
    unsafe {
        let mut n = 0;
        let _ = GetLogicalProcessorInformationEx(RelationAll, None, &mut n);
        let mut b = vec![0u64; n as usize / 8 + 1];
        let p = b.as_mut_ptr() as *mut u8;
        if GetLogicalProcessorInformationEx(RelationAll, Some(p as _), &mut n).is_ok() {
            let mut o = 0;
            while o < n as usize {
                let e = &*(p.add(o) as *const SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX);
                match e.Relationship.0 {
                    0 => h.cores += 1,
                    3 => h.sockets += 1,
                    2 => { let c = e.Anonymous.Cache; let s = c.CacheSize as u64; match c.Level { 1 => h.l1 += s, 2 => h.l2 += s, 3 => h.l3 += s, _ => {} } }
                    4 => h.logical = (0..e.Anonymous.Group.ActiveGroupCount as usize).map(|i| (*e.Anonymous.Group.GroupInfo.as_ptr().add(i)).ActiveProcessorCount as u32).sum(),
                    _ => {}
                }
                o += e.Size as usize;
            }
        }
        let c = std::arch::x86_64::__cpuid(1);
        h.hyperv = c.ecx >> 31 & 1 == 1;
        h.virt = h.hyperv || IsProcessorFeaturePresent(PROCESSOR_FEATURE_ID(21)).as_bool();
        let mut kb = 0;
        if GetPhysicallyInstalledSystemMemory(&mut kb).is_ok() { h.installed = kb * 1024; }
        // SMBIOS, тип 17: модули памяти.
        let sig = FIRMWARE_TABLE_PROVIDER(0x52534D42);
        let len = GetSystemFirmwareTable(sig, 0, None);
        let mut t = vec![0u8; len as usize];
        GetSystemFirmwareTable(sig, 0, Some(&mut t));
        let mut i = 8;
        while i + 4 <= t.len() {
            let (ty, l) = (t[i], t[i + 1] as usize);
            if l < 4 || i + l > t.len() { break; }
            if ty == 17 && l >= 0x17 {
                let g = |o: usize| u16::from_le_bytes([t[i + o], t[i + o + 1]]) as u32;
                h.slots += 1;
                if g(0x0C) != 0 {
                    h.slots_used += 1;
                    h.ram_form = match t[i + 0x0E] { 9 => "DIMM", 0x0D => "SODIMM", 0x0B => "Ряд микросхем", 5 => "Микросхема", 0x10 => "Die", _ => "Другое" };
                    h.ram_kind = match t[i + 0x12] { 0x18 => "DDR3", 0x1A => "DDR4", 0x1D => "LPDDR3", 0x1E => "LPDDR4", 0x22 => "DDR5", 0x23 => "LPDDR5", _ => "" };
                    h.ram_speed = if l >= 0x22 && g(0x20) != 0 { g(0x20) } else { g(0x15) };
                }
            }
            i += l;
            while i + 1 < t.len() && (t[i] != 0 || t[i + 1] != 0) { i += 1; }
            i += 2;
        }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Живой замер на текущей машине: значения должны быть правдоподобны.
    #[test]
    fn live_sample() {
        let sh = Shared { snap: Mutex::new(None), want: AtomicU32::new(7), period: AtomicU32::new(1000), hidden: AtomicBool::new(false), kick: Condvar::new(), lock: Mutex::new(false), hw: OnceLock::new(), cost_us: AtomicU32::new(0) };
        let mut c = Collector::new();
        let mut last = None;
        for i in 0..4 {
            let t = Instant::now();
            last = Some(c.sample(&sh));
            println!("замер {i}: {:?}", t.elapsed());
            std::thread::sleep(Duration::from_millis(700));
        }
        let s = last.unwrap();
        println!("ЦП {:.1}% ядро {:.1}% {:.2} ГГц; процессов {} потоков {} дескр. {}", s.cpu.total, s.cpu.kernel, s.cpu.ghz, s.cpu.procs, s.cpu.threads, s.cpu.handles);
        println!("память {} из {} МБ, кэш {} изм {} сжато {}", (s.mem.total - s.mem.avail) >> 20, s.mem.total >> 20, s.mem.cached >> 20, s.mem.modified >> 20, s.mem.compressed >> 20);
        for d in &s.disks { println!("диск {} [{}] {} {} {} ГБ акт {:.1}% {:.0}/{:.0} сист {} подк {}", d.n, d.letters, d.model, d.kind, d.cap >> 30, d.active, d.read, d.write, d.system, d.pagefile); }
        for n in &s.nets { println!("сеть {} {} {} {:.0}/{:.0}", n.alias, n.desc, n.speed, n.send, n.recv); }
        for g in &s.gpus { println!("gpu {} {:.1}% {:?} выд {}/{} общ {}/{} t{} {} {} {} {}", g.name, g.util, g.engines, g.ded >> 20, g.ded_max >> 20, g.shared >> 20, g.shared_max >> 20, g.temp, g.drv, g.drv_date, g.loc, g.dx); }
        let h = hw_info();
        println!("{} {} сокет {} ядер {} лог {} L1 {}K L2 {}K L3 {}K вирт {} озу {} {} {} {}/{}", h.cpu_name, h.base_ghz, h.sockets, h.cores, h.logical, h.l1 >> 10, h.l2 >> 10, h.l3 >> 10, h.virt, h.ram_speed, h.ram_kind, h.ram_form, h.slots_used, h.slots);
        println!("служб {} сеансов {} окон {:?}", s.svcs.len(), s.sess.len(), s.wins.iter().map(|w| w.title.len()).collect::<Vec<_>>());
        let sum: f32 = s.procs.iter().filter(|p| p.pid != 0).map(|p| p.cpu).sum();
        println!("сумма ЦП по процессам {sum:.1}; без пути {} без имени польз. {} приостан. {} эко {}", s.procs.iter().filter(|p| p.st.file.is_none()).count(), s.procs.iter().filter(|p| p.st.user.is_empty()).count(), s.procs.iter().filter(|p| p.suspended).count(), s.procs.iter().filter(|p| p.eco).count());
        assert!(s.cpu.total <= 100.0 && sum <= 101.0 && s.procs.len() > 20);
        assert_eq!(s.cpu.cores.len(), h.logical as usize);
        assert!(s.procs.iter().any(|p| p.pid == std::process::id()));
        let me = s.procs.iter().find(|p| p.pid == std::process::id()).unwrap();
        assert!(!me.st.user.is_empty() && me.st.file.is_some() && !me.st.cmd.is_empty());
    }
}
