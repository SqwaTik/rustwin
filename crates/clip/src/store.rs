//! История: что скопировано, что закреплено. Закреплённое лежит на диске, остальное — только в памяти.
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::DataExchange::*;
use wingfx::img::{self, Img};
use wingfx::w;

pub const LIMIT: usize = 25;
const TEXT_MAX: usize = 4 << 20;
const PNG_MAX: usize = 24 << 20;
/// Метка на том, что положили в буфер мы сами: в историю второй раз не попадёт.
const MARK: &str = "RustWinClipboard";
pub const TEXT: &str = "text";
pub const PNG: &str = "png";
const EXTRA: [&str; 2] = ["HTML Format", "Rich Text Format"];

#[derive(Clone, Default)] pub struct Item { pub id: u32, pub data: Vec<(String, Vec<u8>)>, pub pin: bool, pub thumb: Option<Img>, pub size: (u32, u32) }
impl PartialEq for Item { fn eq(&self, o: &Item) -> bool { let k = if self.get(TEXT).is_some() { TEXT } else { PNG }; self.get(k).is_some() && self.get(k) == o.get(k) } }
impl Item {
    pub fn get(&self, k: &str) -> Option<&[u8]> { self.data.iter().find(|d| d.0 == k).map(|d| &d.1[..]) }
    pub fn text(&self) -> Option<&str> { std::str::from_utf8(self.get(TEXT)?).ok() }
    pub fn of_text(s: &str) -> Item { Item { data: vec![(TEXT.into(), s.into())], ..Default::default() } }
    pub fn of_png(b: Vec<u8>) -> Option<Item> { let mut i = Item { data: vec![(PNG.into(), b)], ..Default::default() }; i.preview()?; Some(i) }
    /// Маленькая копия картинки для списка.
    fn preview(&mut self) -> Option<()> { let b = self.get(PNG)?; let size = b.get(16..24).map(|d| (u32::from_be_bytes(d[..4].try_into().unwrap()), u32::from_be_bytes(d[4..].try_into().unwrap())))?; let t = img::from_mem(b, Some((560, 260))).ok()?; self.thumb = Some(t); self.size = size; Some(()) }
    /// Кладёт запись в буфер обмена. `plain` — только текст, без оформления.
    pub fn put(&self, h: Option<HWND>, plain: bool) -> bool {
        unsafe {
            let png = self.get(PNG); let full = png.and_then(|b| img::from_mem(b, None).ok());
            if let Some(i) = full { if !i.to_clipboard(h) || !img::open_clip(h) { return false; } } else {
                let Some(s) = self.text() else { return false }; if !img::open_clip(h) { return false; } let _ = EmptyClipboard();
                img::put(13, &w(s).iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<_>>());
                if !plain { for k in EXTRA { if let Some(b) = self.get(k) { img::put(fmt(k), b); } } }
            }
            img::put(fmt(MARK), &[1]); let _ = CloseClipboard(); true
        }
    }
}
fn fmt(s: &str) -> u32 { unsafe { RegisterClipboardFormatW(PCWSTR(w(s).as_ptr())) } }
/// Что сейчас в буфере обмена. Пароли и всё, что программа просила не запоминать, пропускаем.
pub fn read(h: Option<HWND>) -> Option<Item> {
    unsafe {
        let has = |f: u32| IsClipboardFormatAvailable(f).is_ok();
        if has(fmt(MARK)) || has(fmt("ExcludeClipboardContentFromMonitorProcessing")) || has(fmt("Clipboard Viewer Ignore")) || !(has(13) || has(8) || has(img::png_format())) { return None; }
        if !img::open_clip(h) { return None; }
        let no = has(fmt("CanIncludeInClipboardHistory")) && img::get(fmt("CanIncludeInClipboardHistory")).is_some_and(|b| b.iter().take(4).all(|x| *x == 0));
        let (mut it, mut dib, mut png) = (None, None, None);
        if !no {
            if has(13) {
                let b = img::get(13).unwrap_or_default(); let v: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|c| *c != 0).collect(); let s = String::from_utf16_lossy(&v);
                if !s.trim().is_empty() && s.len() <= TEXT_MAX { let mut i = Item::of_text(&s); for k in EXTRA { if has(fmt(k)) { if let Some(b) = img::get(fmt(k)).filter(|b| b.len() <= 1 << 20) { i.data.push((k.into(), b)); } } } it = Some(i); }
            } else { png = has(img::png_format()).then(|| img::get(img::png_format())).flatten(); if png.is_none() { dib = img::get(8); } }
        }
        let _ = CloseClipboard();
        // Сжимаем уже после того, как отдали буфер другим программам.
        it.or_else(|| { let b = match png { Some(b) => b, None => img::from_dib(&dib?)?.png().ok()? }; (b.len() <= PNG_MAX).then(|| Item::of_png(b)).flatten() })
    }
}
#[derive(Default)] pub struct Store { pub items: Vec<Item>, next: u32, file: PathBuf }
impl Store {
    pub fn open(dir: &Path) -> Store { let mut s = Store { file: dir.join("pins.bin"), ..Default::default() }; if let Ok(b) = std::fs::read(&s.file) { for i in unpack(&b) { s.next += 1; s.items.push(Item { id: s.next, ..i }); } } s }
    /// Новая запись наверх; такая же старая убирается, её закрепление остаётся.
    pub fn add(&mut self, mut i: Item) {
        if let Some(p) = self.items.iter().position(|x| *x == i) { let o = self.items.remove(p); i.pin = o.pin; i.id = o.id; } else { self.next += 1; i.id = self.next; }
        self.items.insert(0, i);
        while self.items.iter().filter(|i| !i.pin).count() > LIMIT { let p = self.items.iter().rposition(|i| !i.pin).unwrap(); self.items.remove(p); }
    }
    pub fn remove(&mut self, id: u32) { let p = self.items.iter().any(|i| i.id == id && i.pin); self.items.retain(|i| i.id != id); if p { self.save(); } }
    pub fn pin(&mut self, id: u32) { if let Some(i) = self.items.iter_mut().find(|i| i.id == id) { i.pin = !i.pin; } self.save(); }
    /// «Очистить все» закреплённого не трогает.
    pub fn clear(&mut self) { self.items.retain(|i| i.pin); }
    fn save(&self) {
        let v: Vec<_> = self.items.iter().filter(|i| i.pin).collect();
        if v.is_empty() { let _ = std::fs::remove_file(&self.file); return; }
        if let Some(d) = self.file.parent() { let _ = std::fs::create_dir_all(d); }
        let t = self.file.with_extension("new"); if std::fs::write(&t, pack(&v)).is_ok() { let _ = std::fs::rename(&t, &self.file); }
    }
}
fn pack(v: &[&Item]) -> Vec<u8> {
    let mut o = b"RWC1".to_vec(); let n = |x: usize, o: &mut Vec<u8>| o.extend((x as u32).to_le_bytes());
    n(v.len(), &mut o); for i in v { n(i.data.len(), &mut o); for (k, b) in &i.data { n(k.len(), &mut o); o.extend(k.bytes()); n(b.len(), &mut o); o.extend(b); } } o
}
fn unpack(b: &[u8]) -> Vec<Item> {
    let mut p = 4usize; let mut out = vec![]; if !b.starts_with(b"RWC1") { return out; }
    let mut take = |n: usize| { let s = b.get(p..p.checked_add(n)?)?; p += n; Some(s) }; let num = |s: &[u8]| u32::from_le_bytes(s.try_into().unwrap()) as usize;
    let mut go = || -> Option<()> { for _ in 0..num(take(4)?) { let mut i = Item { pin: true, ..Default::default() }; for _ in 0..num(take(4)?) { let n = num(take(4)?); let k = String::from_utf8(take(n)?.to_vec()).ok()?; let n = num(take(4)?); i.data.push((k, take(n)?.to_vec())); } if i.text().is_some() || i.preview().is_some() { out.push(i); } } Some(()) };
    go(); out
}
#[cfg(test)]
mod tests {
    use super::*;
    fn t(s: &str) -> Item { Item::of_text(s) }
    #[test] fn order_limit_pins() {
        let d = std::env::temp_dir().join("rustwin-clip-test"); let _ = std::fs::remove_file(d.join("pins.bin")); let mut s = Store::open(&d);
        s.add(t("пин")); let id = s.items[0].id; s.pin(id); for i in 0..40 { s.add(t(&format!("{i}"))); }
        assert_eq!(s.items.len(), LIMIT + 1); assert_eq!(s.items[0].text(), Some("39")); assert!(s.items.last().unwrap().pin);
        s.add(t("пин")); assert_eq!((s.items[0].id, s.items[0].pin, s.items.len()), (id, true, LIMIT + 1));
        s.clear(); assert_eq!(s.items.len(), 1); let mut z = Store::open(&d); assert_eq!((z.items.len(), z.items[0].text(), z.items[0].pin), (1, Some("пин"), true));
        let id = z.items[0].id; z.pin(id); assert!(!d.join("pins.bin").exists()); let _ = std::fs::remove_dir(&d);
    }
    #[test] fn damaged_file() { let a = Item::of_text("абв"); let b = pack(&[&a, &a]); assert_eq!(unpack(&b).len(), 2); for n in 0..b.len() { assert!(unpack(&b[..n]).len() < 2); } assert!(unpack(b"RWC1\xff\xff\xff\xff\xff\xff\xff\xff").is_empty()); }
    /// Настоящий буфер обмена, но в отдельной оконной станции: буфер человека за компьютером не затрагивается.
    #[test] fn real_clipboard_isolated() {
        use windows::Win32::System::StationsAndDesktops::*;
        unsafe {
            let ws = CreateWindowStationW(PCWSTR::null(), 0, 0x37F, None).unwrap(); let old = GetProcessWindowStation().unwrap();
            SetProcessWindowStation(ws).unwrap();
            let r = std::thread::spawn(|| {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
                let raw = |v: &[(u32, Vec<u8>)]| { assert!(img::open_clip(None)); let _ = EmptyClipboard(); for (f, b) in v { assert!(img::put(*f, b)); } let _ = CloseClipboard(); };
                let u = |s: &str| w(s).iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>();
                raw(&[(13, u("привет")), (fmt("HTML Format"), b"<b>x</b>".to_vec())]); let a = read(None).unwrap(); assert_eq!((a.text(), a.data.len()), (Some("привет"), 2));
                raw(&[(13, u("секрет")), (fmt("ExcludeClipboardContentFromMonitorProcessing"), vec![0])]); assert!(read(None).is_none());
                raw(&[(13, u("секрет")), (fmt("CanIncludeInClipboardHistory"), vec![0; 4])]); assert!(read(None).is_none());
                raw(&[(13, u("можно")), (fmt("CanIncludeInClipboardHistory"), vec![1, 0, 0, 0])]); assert!(read(None).is_some());
                assert!(a.put(None, false)); assert!(read(None).is_none()); assert!(img::open_clip(None)); assert!(img::get(fmt("HTML Format")).unwrap().starts_with(b"<b>x</b>")); let _ = CloseClipboard();
                assert!(a.put(None, true)); assert!(IsClipboardFormatAvailable(fmt("HTML Format")).is_err());
                let i = Img { w: 3, h: 2, px: [10, 20, 30, 255].repeat(6) }; assert!(i.to_clipboard(None)); let p = read(None).unwrap(); assert_eq!(p.size, (3, 2)); assert!(img::from_mem(p.get(PNG).unwrap(), None).unwrap() == i);
            }).join();
            let _ = SetProcessWindowStation(old); let _ = CloseWindowStation(ws); r.unwrap();
        }
    }
}
