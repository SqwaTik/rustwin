//! Чтение и запись: кодировка и концы строк сохраняются такими, какими были в файле.
use std::path::Path;
use windows::Win32::Globalization::*;
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Enc { Utf8, Bom, Le, Be, Ansi }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Eol { Crlf, Lf, Cr }
pub const ENC: [(Enc, &str); 5] = [(Enc::Ansi, "ANSI"), (Enc::Le, "UTF-16 LE"), (Enc::Be, "UTF-16 BE"), (Enc::Utf8, "UTF-8"), (Enc::Bom, "UTF-8 со спецификацией")];
impl Enc { pub fn name(self) -> &'static str { ENC.iter().find(|e| e.0 == self).unwrap().1 } pub fn ix(self) -> usize { ENC.iter().position(|e| e.0 == self).unwrap() } }
impl Eol { pub fn name(self) -> &'static str { match self { Eol::Crlf => "Windows (CRLF)", Eol::Lf => "Unix (LF)", Eol::Cr => "Macintosh (CR)" } } fn s(self) -> &'static str { match self { Eol::Crlf => "\r\n", Eol::Lf => "\n", Eol::Cr => "\r" } } }
pub fn decode(mut b: Vec<u8>) -> (String, Enc, Eol) {
    let u16s = |b: &[u8], be: bool| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect::<Vec<_>>());
    let (s, e) = if b.starts_with(&[0xEF, 0xBB, 0xBF]) { b.drain(..3); (String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()), Enc::Bom) }
        else if b.starts_with(&[0xFF, 0xFE]) { (u16s(&b[2..], false), Enc::Le) }
        else if b.starts_with(&[0xFE, 0xFF]) { (u16s(&b[2..], true), Enc::Be) }
        else if b.len() % 2 == 0 && b.len() >= 4 && b[..b.len().min(512)].chunks_exact(2).filter(|c| c[1] == 0 && c[0] != 0).count() * 4 > b.len().min(512) { (u16s(&b, false), Enc::Le) }
        else { match String::from_utf8(b) { Ok(s) => (s, Enc::Utf8), Err(e) => (ansi(e.as_bytes()), Enc::Ansi) } };
    // Конец строк выбираем по большинству; внутри программы он всегда один знак.
    let (mut crlf, mut cr, mut lf) = (0usize, 0usize, 0usize);
    let y = s.as_bytes();
    let mut i = 0;
    while i < y.len() { match y[i] { b'\r' if y.get(i + 1) == Some(&b'\n') => { crlf += 1; i += 1; } b'\r' => cr += 1, b'\n' => lf += 1, _ => {} } i += 1; }
    let eol = if crlf >= lf && crlf >= cr { Eol::Crlf } else if lf >= cr { Eol::Lf } else { Eol::Cr };
    (norm(s), e, eol)
}
pub fn norm(s: String) -> String { if s.contains('\r') { s.replace("\r\n", "\n").replace('\r', "\n") } else { s } }
fn ansi(b: &[u8]) -> String { unsafe { let n = MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, None); let mut v = vec![0; n as usize]; MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, Some(&mut v)); String::from_utf16_lossy(&v) } }
/// Байты файла; `false`, если в этой кодировке часть знаков пропадёт.
pub fn encode(t: &str, e: Enc, l: Eol) -> (Vec<u8>, bool) {
    let s = if l == Eol::Lf { std::borrow::Cow::Borrowed(t) } else { t.replace('\n', l.s()).into() };
    match e {
        Enc::Utf8 => (s.into_owned().into_bytes(), true),
        Enc::Bom => ([&[0xEF, 0xBB, 0xBF], s.as_bytes()].concat(), true),
        Enc::Le => ([0xFF, 0xFE].into_iter().chain(s.encode_utf16().flat_map(u16::to_le_bytes)).collect(), true),
        Enc::Be => ([0xFE, 0xFF].into_iter().chain(s.encode_utf16().flat_map(u16::to_be_bytes)).collect(), true),
        Enc::Ansi => unsafe {
            let v: Vec<u16> = s.encode_utf16().collect();
            if v.is_empty() { return (vec![], true); }
            let mut bad = windows::core::BOOL(0);
            let n = WideCharToMultiByte(CP_ACP, WC_NO_BEST_FIT_CHARS, &v, None, windows::core::PCSTR::null(), None);
            let mut o = vec![0; n as usize];
            WideCharToMultiByte(CP_ACP, WC_NO_BEST_FIT_CHARS, &v, Some(&mut o), windows::core::PCSTR::null(), Some(&mut bad));
            (o, !bad.as_bool())
        }
    }
}
/// Сначала пишем рядом, потом подменяем: права, владелец и метки файла остаются прежними, а сбой его не испортит.
pub fn write(p: &Path, b: &[u8]) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::io::Write;
    if !p.exists() || b.len() < 4096 { return std::fs::write(p, b); }
    let t = p.with_file_name(format!("{}.rw~", p.file_name().unwrap_or_default().to_string_lossy()));
    let r = std::fs::File::create(&t).and_then(|mut f| { f.write_all(b)?; f.sync_data() }).and_then(|_| unsafe {
        let z = |p: &Path| p.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<u16>>();
        let (a, c) = (z(p), z(&t));
        windows::Win32::Storage::FileSystem::ReplaceFileW(windows::core::PCWSTR(a.as_ptr()), windows::core::PCWSTR(c.as_ptr()), None, windows::Win32::Storage::FileSystem::REPLACE_FILE_FLAGS(0), None, None).map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
    });
    if r.is_err() { let _ = std::fs::remove_file(&t); return std::fs::write(p, b); }
    r
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn every_encoding_round_trips() {
        for e in ENC { for l in [Eol::Crlf, Eol::Lf, Eol::Cr] {
            let t = "Привет, world\nвторая\n"; let (b, ok) = encode(t, e.0, l); assert!(ok); let (s, e2, l2) = decode(b); assert_eq!((s.as_str(), e2, l2), (t, e.0, l));
        } }
        assert!(!encode("日本", Enc::Ansi, Eol::Lf).1); assert_eq!(decode(vec![]), (String::new(), Enc::Utf8, Eol::Crlf));
    }
    #[test] fn replaces_file_whole() { let p = std::env::temp_dir().join("rustwin-np-test.txt"); for n in [10, 9000, 20000, 5] { write(&p, &vec![b'x'; n]).unwrap(); assert_eq!(std::fs::read(&p).unwrap().len(), n); } let _ = std::fs::remove_file(&p); }
}
