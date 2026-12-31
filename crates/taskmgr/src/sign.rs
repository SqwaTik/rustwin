//! Кем подписан файл: встроенная подпись или каталог Windows. Всё локально, без обращения в сеть.
use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::AsRawHandle;
use std::sync::{Mutex, OnceLock};
use windows::core::{w as wz, GUID, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Security::Cryptography::Catalog::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::Security::WinTrust::*;
use wingfx::{from_w, w};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Trust {
    /// Настоящий файл из состава Windows.
    Windows,
    Signed,
    /// Подпись есть, но цепочка не проверяется: чужой корень, просрочена, отозвана.
    Untrusted,
    /// Файл изменён после подписания.
    Broken,
    Unsigned,
    #[default] Unknown,
}
#[derive(Clone, Default, Debug)]
pub struct Sig { pub trust: Trust, pub signer: String, /** FILETIME создания файла */ pub created: i64, pub size: u64 }

const NONE: [u32; 4] = [0x800B0100, 0x800B0003, 0x800B0001, 0x800B0002]; // нет подписи либо формат без подписей
const BAD_DIGEST: u32 = 0x80096010;
type Cache = Mutex<HashMap<String, (u64, u64, Sig)>>;
fn cache() -> &'static Cache { static C: OnceLock<Cache> = OnceLock::new(); C.get_or_init(Default::default) }

/// Имя издателя Windows. Сертификаты для чужих драйверов и антивирусов сюда не входят.
fn windows_name(n: &str) -> bool { n.starts_with("Microsoft Windows") && !n.contains("Hardware Compatibility") && !n.contains("Early Launch") && !n.contains("Third Party") }

pub fn verify(path: &str) -> Sig {
    let Ok(f) = std::fs::File::open(path) else {
        // Заблокированный файл прочитать нельзя, но дату показать можно.
        let m = std::fs::metadata(path).ok();
        return Sig { created: m.as_ref().map_or(0, |m| m.creation_time() as i64), size: m.map_or(0, |m| m.len()), ..Default::default() };
    };
    let Ok(m) = f.metadata() else { return Sig::default() };
    let key = path.to_lowercase();
    if let Some(c) = cache().lock().unwrap().get(&key) { if c.0 == m.len() && c.1 == m.last_write_time() { return c.2.clone(); } }
    let (mut trust, mut signer) = if m.is_dir() { (Trust::Unknown, String::new()) } else { unsafe { check(path, HANDLE(f.as_raw_handle())) } };
    if trust == Trust::Unsigned && packaged(&key) { (trust, signer) = (Trust::Signed, "Пакет приложения".into()); }
    let s = Sig { trust, signer, created: m.creation_time() as i64, size: m.len() };
    cache().lock().unwrap().insert(key, (m.len(), m.last_write_time(), s.clone()));
    s
}
/// Содержимое пакетов подписано целиком, а папку WindowsApps защищает система.
fn packaged(low: &str) -> bool {
    static P: OnceLock<String> = OnceLock::new();
    low.starts_with(P.get_or_init(|| format!("{}\\windowsapps\\", std::env::var("ProgramW6432").or_else(|_| std::env::var("ProgramFiles")).unwrap_or_default()).to_lowercase()))
}
unsafe fn check(path: &str, h: HANDLE) -> (Trust, String) {
    let p = w(path);
    let mut fi = WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(p.as_ptr()), hFile: h, ..Default::default() };
    let e = trust(WTD_CHOICE_FILE, WINTRUST_DATA_0 { pFile: &mut fi });
    if matches!(e.0, Trust::Windows | Trust::Signed | Trust::Broken) { return e; }
    for alg in [wz!("SHA256"), wz!("SHA1")] { if let Some(c) = catalog(&p, h, alg) { return c; } }
    e
}
unsafe fn trust(choice: WINTRUST_DATA_UNION_CHOICE, u: WINTRUST_DATA_0) -> (Trust, String) {
    let mut d = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32, dwUIChoice: WTD_UI_NONE, fdwRevocationChecks: WTD_REVOKE_NONE, dwUnionChoice: choice, Anonymous: u,
        dwStateAction: WTD_STATEACTION_VERIFY, dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE, ..Default::default()
    };
    let mut act = GUID::from_u128(0x00aac56b_cd44_11d0_8cc2_00c04fc295ee); // WINTRUST_ACTION_GENERIC_VERIFY_V2
    let none = HWND(-1isize as _);
    let r = WinVerifyTrust(none, &mut act, &mut d as *mut _ as _) as u32;
    let (mut name, mut ms) = (String::new(), false);
    let pd = WTHelperProvDataFromStateData(d.hWVTStateData);
    if !pd.is_null() {
        let sg = WTHelperGetProvSignerFromChain(pd, 0, false, 0);
        if !sg.is_null() && (*sg).csCertChain > 0 && !(*sg).pasCertChain.is_null() {
            let mut b = [0u16; 256];
            CertGetNameStringW((*(*sg).pasCertChain).pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut b));
            name = from_w(&b);
            ms = !(*sg).pChainContext.is_null() && ms_root((*sg).pChainContext);
        }
    }
    d.dwStateAction = WTD_STATEACTION_CLOSE;
    WinVerifyTrust(none, &mut act, &mut d as *mut _ as _);
    let t = match r {
        0 if ms && windows_name(&name) => Trust::Windows,
        0 => Trust::Signed,
        BAD_DIGEST => Trust::Broken,
        r if NONE.contains(&r) => Trust::Unsigned,
        _ => Trust::Untrusted,
    };
    (t, name)
}
/// Имя в сертификате может написать кто угодно, поэтому корень должен быть Microsoft.
unsafe fn ms_root(ch: *const CERT_CHAIN_CONTEXT) -> bool {
    [0u32, 0x20000].iter().any(|&fl| {
        let para = CERT_CHAIN_POLICY_PARA { cbSize: size_of::<CERT_CHAIN_POLICY_PARA>() as u32, dwFlags: CERT_CHAIN_POLICY_FLAGS(fl), ..Default::default() };
        let mut st = CERT_CHAIN_POLICY_STATUS { cbSize: size_of::<CERT_CHAIN_POLICY_STATUS>() as u32, ..Default::default() };
        CertVerifyCertificateChainPolicy(PCSTR(CERT_CHAIN_POLICY_MICROSOFT_ROOT.0), ch, &para, &mut st).as_bool() && st.dwError == 0
    })
}
unsafe fn catalog(p: &[u16], h: HANDLE, alg: PCWSTR) -> Option<(Trust, String)> {
    let mut adm = 0isize;
    CryptCATAdminAcquireContext2(&mut adm, None, alg, None, None).ok()?;
    let r = (|| {
        let mut n = 64u32;
        let mut hash = [0u8; 64];
        CryptCATAdminCalcHashFromFileHandle2(adm, h, &mut n, Some(hash.as_mut_ptr()), None).ok()?;
        let hash = &mut hash[..n as usize];
        let tag = w(&hash.iter().map(|b| format!("{b:02X}")).collect::<String>());
        let mut prev = 0isize;
        let mut best = None;
        loop {
            let c = CryptCATAdminEnumCatalogFromHash(adm, hash, None, Some(&mut prev));
            if c == 0 { break; }
            prev = c;
            let mut ci = CATALOG_INFO { cbStruct: size_of::<CATALOG_INFO>() as u32, ..Default::default() };
            if CryptCATCatalogInfoFromContext(c, &mut ci, 0).is_err() { continue; }
            // Каталоги большие, а файлов в каждом много: подпись самого каталога проверяем один раз.
            static CATS: Mutex<Option<HashMap<[u16; 260], (Trust, String)>>> = Mutex::new(None);
            let seen = CATS.lock().unwrap().as_ref().and_then(|m| m.get(&ci.wszCatalogFile).cloned());
            let mut wi = WINTRUST_CATALOG_INFO {
                cbStruct: size_of::<WINTRUST_CATALOG_INFO>() as u32, pcwszCatalogFilePath: PCWSTR(ci.wszCatalogFile.as_ptr()), pcwszMemberTag: PCWSTR(tag.as_ptr()), pcwszMemberFilePath: PCWSTR(p.as_ptr()),
                hMemberFile: h, pbCalculatedFileHash: hash.as_mut_ptr(), cbCalculatedFileHash: n, hCatAdmin: adm, ..Default::default()
            };
            let t = seen.unwrap_or_else(|| trust(WTD_CHOICE_CATALOG, WINTRUST_DATA_0 { pCatalog: &mut wi }));
            if matches!(t.0, Trust::Windows | Trust::Signed) { CATS.lock().unwrap().get_or_insert_default().insert(ci.wszCatalogFile, t.clone()); }
            // Один файл бывает сразу в нескольких каталогах: подпись Windows важнее прочих.
            if t.0 == Trust::Windows { best = Some(t); break; }
            if best.is_none() && t.0 == Trust::Signed { best = Some(t); }
        }
        if best.as_ref().is_some_and(|b| b.0 == Trust::Windows) && prev != 0 { let _ = CryptCATAdminReleaseCatalogContext(adm, prev, 0); }
        best
    })();
    let _ = CryptCATAdminReleaseContext(adm, 0);
    r
}
/// SHA-256 содержимого строчными буквами.
pub fn sha256(path: &str) -> Option<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = BCRYPT_HASH_HANDLE::default();
    unsafe {
        BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, None, None, 0).ok().ok()?;
        let mut b = vec![0u8; 1 << 18];
        let ok = loop {
            match f.read(&mut b) { Ok(0) => break true, Ok(n) => if BCryptHashData(h, &b[..n], 0).is_err() { break false; }, Err(_) => break false }
        };
        let mut o = [0u8; 32];
        let ok = ok && BCryptFinishHash(h, &mut o, 0).is_ok();
        let _ = BCryptDestroyHash(h);
        ok.then(|| o.iter().map(|b| format!("{b:02x}")).collect())
    }
}
/// Вызвать в начале фонового потока: проверка не должна мешать остальным.
pub fn low_priority() { unsafe { use windows::Win32::System::Threading::*; let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn names() {
        assert!(windows_name("Microsoft Windows") && windows_name("Microsoft Windows Publisher"));
        assert!(!windows_name("Microsoft Windows Hardware Compatibility Publisher") && !windows_name("Microsoft Corporation") && !windows_name("Microsoft"));
    }
    #[test] fn live() {
        let sys = std::env::var("SystemRoot").unwrap();
        for f in ["explorer.exe", r"System32\svchost.exe", r"System32\notepad.exe", r"System32\drivers\ntfs.sys", r"System32\lsass.exe"] {
            let t = std::time::Instant::now();
            let s = verify(&format!(r"{sys}\{f}"));
            println!("{f}: {:?} «{}» {:?}", s.trust, s.signer, t.elapsed());
            assert_eq!(s.trust, Trust::Windows, "{f}");
        }
        let me = std::env::current_exe().unwrap();
        assert_eq!(verify(me.to_str().unwrap()).trust, Trust::Unsigned);
        // Настоящий файл Windows с изменённым байтом — уже не Windows.
        let t = std::env::temp_dir().join("rwt_sign_test.exe");
        let mut b = std::fs::read(format!(r"{sys}\explorer.exe")).unwrap();
        let n = b.len() / 3; b[n] ^= 1;
        std::fs::write(&t, &b).unwrap();
        let s = verify(t.to_str().unwrap());
        std::fs::remove_file(&t).unwrap();
        println!("подделка: {:?} «{}»", s.trust, s.signer);
        assert!(matches!(s.trust, Trust::Broken | Trust::Unsigned));
        std::fs::write(&t, b"abc").unwrap();
        assert_eq!(sha256(t.to_str().unwrap()).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        std::fs::remove_file(&t).unwrap();
    }
}
