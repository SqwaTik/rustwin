//! Тонкая обёртка над реестром.
use crate::{from_w, w};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::*;

pub struct Key(pub HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe { let _ = RegCloseKey(self.0); }
    }
}
impl Key {
    pub fn open(root: HKEY, path: &str) -> Option<Key> { Self::open_sam(root, path, KEY_READ) }
    pub fn open_sam(root: HKEY, path: &str, sam: REG_SAM_FLAGS) -> Option<Key> {
        let mut h = HKEY::default();
        let r = unsafe { RegOpenKeyExW(root, PCWSTR(w(path).as_ptr()), None, sam, &mut h) };
        (r == ERROR_SUCCESS).then_some(Key(h))
    }
    pub fn create(root: HKEY, path: &str, sam: REG_SAM_FLAGS) -> Result<Key, WIN32_ERROR> {
        let mut h = HKEY::default();
        let r = unsafe {
            RegCreateKeyExW(root, PCWSTR(w(path).as_ptr()), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, sam, None, &mut h, None)
        };
        if r == ERROR_SUCCESS { Ok(Key(h)) } else { Err(r) }
    }
    pub fn bytes(&self, name: &str) -> Option<(u32, Vec<u8>)> {
        let n = w(name);
        let (mut ty, mut len) = (REG_VALUE_TYPE::default(), 0u32);
        unsafe {
            if RegQueryValueExW(self.0, PCWSTR(n.as_ptr()), None, Some(&mut ty), None, Some(&mut len)) != ERROR_SUCCESS { return None; }
            let mut b = vec![0u8; len as usize];
            if RegQueryValueExW(self.0, PCWSTR(n.as_ptr()), None, Some(&mut ty), Some(b.as_mut_ptr()), Some(&mut len)) != ERROR_SUCCESS { return None; }
            b.truncate(len as usize);
            Some((ty.0, b))
        }
    }
    pub fn str(&self, name: &str) -> Option<String> {
        let (ty, b) = self.bytes(name)?;
        (ty == 1 || ty == 2).then(|| wide_bytes(&b))
    }
    pub fn u32(&self, name: &str) -> Option<u32> {
        let (_, b) = self.bytes(name)?;
        Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?))
    }
    pub fn set(&self, name: &str, ty: REG_VALUE_TYPE, data: &[u8]) -> Result<(), WIN32_ERROR> {
        let r = unsafe { RegSetValueExW(self.0, PCWSTR(w(name).as_ptr()), None, ty, Some(data)) };
        if r == ERROR_SUCCESS { Ok(()) } else { Err(r) }
    }
    pub fn set_u32(&self, name: &str, v: u32) { let _ = self.set(name, REG_DWORD, &v.to_le_bytes()); }
    pub fn set_str(&self, name: &str, v: &str) -> Result<(), WIN32_ERROR> {
        let b: Vec<u8> = w(v).iter().flat_map(|c| c.to_le_bytes()).collect();
        self.set(name, REG_SZ, &b)
    }
    pub fn delete(&self, name: &str) -> Result<(), WIN32_ERROR> {
        let r = unsafe { RegDeleteValueW(self.0, PCWSTR(w(name).as_ptr())) };
        if r == ERROR_SUCCESS { Ok(()) } else { Err(r) }
    }
    /// Когда ключ меняли в последний раз (FILETIME).
    pub fn modified(&self) -> i64 {
        let mut t = windows::Win32::Foundation::FILETIME::default();
        let r = unsafe { RegQueryInfoKeyW(self.0, None, None, None, None, None, None, None, None, None, None, Some(&mut t)) };
        if r == ERROR_SUCCESS { (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64 } else { 0 }
    }
    pub fn subkeys(&self) -> Vec<String> {
        let mut v = vec![];
        loop {
            let mut b = [0u16; 260];
            let mut n = 260u32;
            let r = unsafe { RegEnumKeyExW(self.0, v.len() as u32, Some(windows::core::PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None) };
            if r != ERROR_SUCCESS { return v; }
            v.push(from_w(&b));
        }
    }
    pub fn values(&self) -> Vec<String> {
        let mut v = vec![];
        loop {
            let mut b = vec![0u16; 16384];
            let mut n = 16384u32;
            let r = unsafe { RegEnumValueW(self.0, v.len() as u32, Some(windows::core::PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None) };
            if r != ERROR_SUCCESS { return v; }
            v.push(from_w(&b));
        }
    }
}
fn wide_bytes(b: &[u8]) -> String {
    let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    from_w(&u)
}
