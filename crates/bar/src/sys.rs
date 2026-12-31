//! Звук, сеть, батарея, раскладка и часы.
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{implement, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Win32::Networking::WinSock::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::from_w;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Net { #[default] Off, Wire, Wifi(u32) }
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Sys { /// Громкость 0..1 и «без звука»; `None` — вывода звука нет.
    pub vol: Option<(f32, bool)>, pub dev: String, pub net: Net, pub online: bool }
pub enum Cmd { Refresh, Device, Step(f32) }
pub type Shared = Arc<Mutex<Sys>>;

#[implement(IAudioEndpointVolumeCallback)]
struct OnVol(Sender<Cmd>);
impl IAudioEndpointVolumeCallback_Impl for OnVol_Impl { fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> { let _ = self.0.send(Cmd::Refresh); Ok(()) } }
#[implement(IMMNotificationClient)]
struct OnDev(Sender<Cmd>);
impl IMMNotificationClient_Impl for OnDev_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> { let _ = self.0.send(Cmd::Device); Ok(()) }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> { Ok(()) }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> { Ok(()) }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> windows::core::Result<()> { let _ = self.0.send(Cmd::Device); Ok(()) }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> { Ok(()) }
}
unsafe extern "system" fn hint(c: *const core::ffi::c_void, _: NL_NETWORK_CONNECTIVITY_HINT) { let _ = (*(c as *const Sender<Cmd>)).send(Cmd::Refresh); }

unsafe fn wifi() -> Option<u32> {
    let (mut v, mut h) = (0, HANDLE::default());
    if WlanOpenHandle(2, None, &mut v, &mut h) != 0 { return None; }
    let mut l = std::ptr::null_mut();
    let mut q = None;
    if WlanEnumInterfaces(h, None, &mut l) == 0 {
        for i in std::slice::from_raw_parts((*l).InterfaceInfo.as_ptr(), (*l).dwNumberOfItems as usize) {
            if i.isState != wlan_interface_state_connected { continue; }
            let (mut n, mut p) = (0, std::ptr::null_mut());
            if WlanQueryInterface(h, &i.InterfaceGuid, wlan_intf_opcode_current_connection, None, &mut n, &mut p, None) == 0 {
                q = Some((*(p as *const WLAN_CONNECTION_ATTRIBUTES)).wlanAssociationAttributes.wlanSignalQuality);
                WlanFreeMemory(p);
            }
        }
        WlanFreeMemory(l as _);
    }
    WlanCloseHandle(h, None);
    q
}
/// Показываем настоящий адаптер, а не виртуальный (VPN, WSL).
unsafe fn net() -> (Net, bool) {
    let mut c = NL_NETWORK_CONNECTIVITY_HINT::default();
    let online = GetNetworkConnectivityHint(&mut c) == NO_ERROR && c.ConnectivityLevel.0 >= NetworkConnectivityLevelHintInternetAccess.0;
    let mut t = std::ptr::null_mut();
    if GetIfTable2(&mut t) != NO_ERROR { return (Net::Off, online); }
    let (mut wire, mut air) = (false, false);
    for r in std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize) {
        // Нулевой бит — физическое устройство.
        if r.OperStatus != IfOperStatusUp || r.InterfaceAndOperStatusFlags._bitfield & 1 == 0 { continue; }
        match r.Type { 6 => wire = true, 71 => air = true, _ => {} }
    }
    FreeMibTable(t as _);
    (if wire { Net::Wire } else if air { Net::Wifi(wifi().unwrap_or(100)) } else { Net::Off }, online)
}
/// Поток, который следит за звуком и сетью; окно узнаёт о переменах сообщением.
pub fn start(to: HWND, msg: u32, s: Shared) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let (tx2, to) = (tx.clone(), to.0 as isize);
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: Option<IMMDeviceEnumerator> = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok();
        let cb: IMMNotificationClient = OnDev(tx2.clone()).into();
        if let Some(e) = &en { let _ = e.RegisterEndpointNotificationCallback(&cb); }
        let vcb: IAudioEndpointVolumeCallback = OnVol(tx2.clone()).into();
        // Получатель уведомлений сети живёт до конца программы.
        let keep: &'static Sender<Cmd> = Box::leak(Box::new(tx2.clone()));
        let mut nh = HANDLE::default();
        let _ = NotifyNetworkConnectivityHintChange(Some(hint), Some(keep as *const _ as _), false, &mut nh);
        let mut vol: Option<IAudioEndpointVolume> = None;
        let mut cmd = Cmd::Device;
        loop {
            match cmd {
                Cmd::Device => {
                    if let Some(v) = vol.take() { let _ = v.UnregisterControlChangeNotify(&vcb); }
                    let d = en.as_ref().and_then(|e| e.GetDefaultAudioEndpoint(eRender, eConsole).ok());
                    vol = d.as_ref().and_then(|d| d.Activate(CLSCTX_ALL, None).ok());
                    if let Some(v) = &vol { let _ = v.RegisterControlChangeNotify(&vcb); }
                    let name = d.and_then(|d| d.OpenPropertyStore(STGM_READ).ok()).and_then(|p| p.GetValue(&windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName).ok()).map(|v| v.to_string()).unwrap_or_default();
                    s.lock().unwrap().dev = name;
                }
                Cmd::Step(d) => if let Some(v) = &vol { if let Ok(x) = v.GetMasterVolumeLevelScalar() { let x = ((x * 100.0).round() + d).clamp(0.0, 100.0) / 100.0; let _ = v.SetMasterVolumeLevelScalar(x, std::ptr::null()); if d > 0.0 { let _ = v.SetMute(false, std::ptr::null()); } } },
                Cmd::Refresh => {}
            }
            let v = vol.as_ref().and_then(|v| Some((v.GetMasterVolumeLevelScalar().ok()?, v.GetMute().ok()?.as_bool())));
            let (n, on) = net();
            let new = { let mut g = s.lock().unwrap(); let old = g.clone(); g.vol = v; g.net = n; g.online = on; *g != old || matches!(cmd, Cmd::Device) };
            if new { let _ = PostMessageW(Some(HWND(to as _)), msg, WPARAM(0), LPARAM(0)); }
            // Уровень Wi-Fi о себе не сообщает.
            cmd = match rx.recv_timeout(Duration::from_secs(if matches!(n, Net::Wifi(_)) { 10 } else { 60 })) { Ok(c) => c, Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Cmd::Refresh, Err(_) => return };
        }
    });
    tx
}
/// Заряд 0..100, идёт ли зарядка, экономия заряда; `None` — батареи нет.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bat { pub pct: u8, pub ac: bool, pub saver: bool }
pub fn battery() -> Option<Bat> {
    let mut p = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut p).ok()? };
    if p.BatteryFlag & 128 != 0 || p.BatteryLifePercent > 100 { return None; }
    Some(Bat { pct: p.BatteryLifePercent, ac: p.ACLineStatus == 1, saver: p.SystemStatusFlag == 1 })
}
pub fn vol_glyph(v: Option<(f32, bool)>) -> u32 { match v { None | Some((_, true)) => 0xE74F, Some((v, _)) if v < 0.005 => 0xE992, Some((v, _)) if v < 0.33 => 0xE993, Some((v, _)) if v < 0.66 => 0xE994, _ => 0xE995 } }
pub fn net_glyph(n: Net, online: bool) -> u32 { match n { Net::Off => 0xF384, _ if !online => 0xEB55, Net::Wire => 0xE839, Net::Wifi(q) => match q { 0..=25 => 0xE872, 26..=50 => 0xE873, 51..=75 => 0xE874, _ => 0xE701 } } }

pub fn time(secs: bool) -> String { let mut b = [0u16; 64]; unsafe { GetTimeFormatEx(None, if secs { TIME_FORMAT_FLAGS(0) } else { TIME_NOSECONDS }, None, None, Some(&mut b)); } from_w(&b) }
pub fn date(long: bool) -> String { let mut b = [0u16; 128]; unsafe { GetDateFormatEx(None, if long { DATE_LONGDATE } else { DATE_SHORTDATE }, None, None, Some(&mut b), None); } from_w(&b) }
pub fn weekday() -> String { let mut b = [0u16; 64]; unsafe { GetDateFormatEx(None, ENUM_DATE_FORMATS_FLAGS(0), None, windows::core::w!("dddd"), Some(&mut b), None); } from_w(&b) }

fn locale(hkl: u32, what: u32) -> String { let mut b = [0u16; 128]; unsafe { GetLocaleInfoW(hkl & 0xFFFF, what, Some(&mut b)); } from_w(&b) }
/// «РУС», «ENG»: первые буквы названия языка на нём самом.
pub fn lang_short(hkl: u32) -> String { locale(hkl, LOCALE_SNATIVELANGNAME).chars().take(3).collect::<String>().to_uppercase() }
pub fn lang_long(hkl: u32) -> String { let s = locale(hkl, LOCALE_SLOCALIZEDDISPLAYNAME); let mut c = s.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }
pub fn layouts() -> Vec<u32> { let mut b = [HKL::default(); 32]; let n = unsafe { GetKeyboardLayoutList(Some(&mut b)) }; b[..n.max(0) as usize].iter().map(|h| h.0 as usize as u32).collect() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn glyphs() { assert_eq!([vol_glyph(Some((0.0, false))), vol_glyph(Some((0.2, false))), vol_glyph(Some((1.0, false))), vol_glyph(Some((1.0, true)))], [0xE992, 0xE993, 0xE995, 0xE74F]); assert_eq!(net_glyph(Net::Wifi(90), true), 0xE701); assert_eq!(net_glyph(Net::Wire, false), 0xEB55); }
    #[test] fn languages() { assert_eq!(lang_short(0x0419_0419), "РУС"); assert_eq!(lang_short(0x0409_0409), "ENG"); assert!(lang_long(0x0409).chars().next().unwrap().is_uppercase()); }
}
