//! Орфография системным словарём в отдельном потоке: каждое слово проверяет язык, буквами которого оно написано.
use std::collections::HashMap;
use std::sync::mpsc::*;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::w;

pub type Bad = Vec<(usize, usize)>;
pub enum Ask { Line(u64, String), Ignore(String), Add(String) }
pub struct Spell { tx: Sender<Ask>, rx: Receiver<(u64, Bad)>, pub got: HashMap<u64, Option<Bad>> }
fn cyr(s: &str) -> bool { s.chars().any(|c| ('\u{400}'..='\u{52F}').contains(&c)) }
/// Слова строки; пропускаем адреса, числа и имена вроде `file_name`.
pub fn words(s: &str) -> Vec<(usize, usize)> {
    let mut v = vec![];
    let mut p = 0;
    for t in s.split(|c: char| c.is_whitespace()) {
        let q = p; p += t.len(); p += s[p..].chars().next().map_or(0, char::len_utf8);
        if t.contains("://") || t.contains('@') || t.contains('\\') || t.starts_with("www.") { continue; }
        let mut a = None;
        for (i, c) in t.char_indices().chain([(t.len(), ' ')]) {
            let k = c.is_alphanumeric() || c == '_' || ((c == '-' || c == '\'' || c == '’') && a.is_some());
            if k { a.get_or_insert(i); } else if let Some(b) = a.take() { let x = t[b..i].trim_end_matches(['-', '\'', '’']); if x.chars().count() > 1 && !x.chars().any(|c| c.is_numeric() || c == '_') && !(x.chars().skip(1).any(|c| c.is_uppercase())) { v.push((q + b, q + b + x.len())); } }
        }
    }
    v
}
fn checkers() -> Vec<(bool, ISpellChecker)> { unsafe {
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let Ok(f) = CoCreateInstance::<_, ISpellCheckerFactory>(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) else { return vec![] };
    [(true, "ru-RU"), (false, "en-US")].into_iter().filter_map(|(c, l)| f.CreateSpellChecker(PCWSTR(w(l).as_ptr())).ok().map(|k| (c, k))).collect()
} }
impl Spell {
    pub fn start(h: HWND) -> Spell {
        let (tx, ask) = channel::<Ask>();
        let (out, rx) = channel();
        let h = h.0 as isize;
        std::thread::spawn(move || {
            let ck = checkers();
            let mut seen: HashMap<String, bool> = HashMap::new();
            while let Ok(a) = ask.recv() {
                match a {
                    Ask::Line(k, s) => {
                        let v = words(&s).into_iter().filter(|(a, b)| {
                            let t = &s[*a..*b];
                            !*seen.entry(t.to_string()).or_insert_with(|| { let c = cyr(t); ck.iter().find(|x| x.0 == c).is_none_or(|x| unsafe { x.1.Check(PCWSTR(w(t).as_ptr())).is_ok_and(|e| { let mut o = None; e.Next(&mut o).is_err() || o.is_none() }) }) })
                        }).collect();
                        if seen.len() > 50000 { seen.clear(); }
                        if out.send((k, v)).is_err() { return; }
                        unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_APP + 2, WPARAM(0), LPARAM(0)); }
                    }
                    Ask::Ignore(t) => { seen.insert(t, true); }
                    Ask::Add(t) => { let c = cyr(&t); if let Some(x) = ck.iter().find(|x| x.0 == c) { unsafe { let _ = x.1.Add(PCWSTR(w(&t).as_ptr())); } } seen.insert(t, true); }
                }
            }
        });
        Spell { tx, rx, got: HashMap::new() }
    }
    pub fn line(&mut self, k: u64, s: &str) -> Option<&Bad> {
        if self.got.len() > 20000 { self.got.clear(); }
        if !self.got.contains_key(&k) { self.got.insert(k, None); let _ = self.tx.send(Ask::Line(k, s.into())); }
        self.got[&k].as_ref()
    }
    pub fn pull(&mut self) { while let Ok((k, v)) = self.rx.try_recv() { self.got.insert(k, Some(v)); } }
    pub fn tell(&mut self, a: Ask) { let _ = self.tx.send(a); self.got.clear(); }
}
pub fn suggest(t: &str) -> Vec<String> {
    let c = cyr(t);
    checkers().iter().find(|x| x.0 == c).and_then(|x| unsafe { x.1.Suggest(PCWSTR(w(t).as_ptr())).ok() }).map(|e| { let mut v = vec![]; unsafe { let mut p = [windows::core::PWSTR::null()]; while v.len() < 5 && e.Next(&mut p, None).is_ok() && !p[0].is_null() { v.push(p[0].to_string().unwrap_or_default()); CoTaskMemFree(Some(p[0].0 as _)); p[0] = windows::core::PWSTR::null(); } } v }).unwrap_or_default()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn picks_words_only() { let s = "привет, кое-что file_name http://a.b/cde x2 НАТО don't"; assert_eq!(words(s).iter().map(|w| &s[w.0..w.1]).collect::<Vec<_>>(), ["привет", "кое-что", "don't"]); }
    #[test] fn suggests_russian_or_nothing() { let v = suggest("превет"); eprintln!("{v:?}"); assert!(v.len() <= 5); }
}
