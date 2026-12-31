//! Поиск по параметрам Windows: берём тот же каталог, что и приложение «Параметры».
use windows::core::PCWSTR;
use windows::Win32::UI::Shell::SHLoadIndirectString;
use wingfx::w;

#[derive(Clone, Debug, PartialEq)]
pub enum Go { Page(String, String), Control(String) }
#[derive(Clone, Debug, PartialEq)]
pub struct Setting { pub name: String, pub keys: String, pub go: Go, pub glyph: u32 }

fn tag<'a>(s: &'a str, t: &str) -> Option<&'a str> {
    let a = s.find(&format!("<{t}>"))? + t.len() + 2;
    Some(s[a..a + s[a..].find("</")?].trim())
}
fn text(s: &str) -> String {
    if !s.starts_with('@') { return s.into(); }
    let mut b = [0u16; 2048];
    unsafe { if SHLoadIndirectString(PCWSTR(w(s).as_ptr()), &mut b, None).is_err() { return String::new(); } }
    wingfx::from_w(&b).trim().into()
}
fn parse(xml: &str, text: impl Fn(&str) -> String) -> Vec<Setting> {
    let mut v: Vec<Setting> = vec![];
    let mut seen = std::collections::HashSet::new();
    for c in xml.split("<SearchableContent").skip(1) {
        // Пункты для ещё не включённых возможностей и с условиями (сервер, ARM) пропускаем.
        let attr = &c[..c.find('>').unwrap_or(0)];
        if (attr.contains("IncludeWithFeature") && !attr.contains("KeywordsCleanup")) || c.contains("<Condition>") { continue; }
        let Some(page) = tag(c, "PageID") else { continue };
        let go = if page.starts_with("SettingsPage") {
            Go::Page(page.into(), tag(c, "SettingID").or(tag(c, "GroupID")).unwrap_or("").into())
        } else if let Some(d) = tag(c, "DeepLink").filter(|d| d.starts_with("Microsoft.")) {
            if c.contains("<GroupID>") && !c.contains("(filtered)") { continue; }
            Go::Control(d.into())
        } else { continue };
        let name = text(tag(c, "Description").unwrap_or(""));
        if name.is_empty() || !seen.insert(name.to_lowercase()) { continue; }
        let keys = [tag(c, "HighKeywords"), tag(c, "Keywords")].into_iter().flatten().map(&text).collect::<Vec<_>>().join(" ").to_lowercase();
        let glyph = if c.contains("Settings Fluent Icons") { None } else { tag(c, "Glyph").and_then(|g| g.chars().next()) }.map_or(0xE713, |g| g as u32);
        v.push(Setting { name, keys, go, glyph });
    }
    v
}
pub fn load() -> Vec<Setting> {
    let d = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into()) + r"\ImmersiveControlPanel\Settings";
    // Файлов несколько (для разных наборов функций); нужен тот, где страницы записаны по имени.
    let mut f: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.len(), e.path()))).collect();
    f.sort();
    let xml = f.iter().rev().filter_map(|x| std::fs::read_to_string(&x.1).ok()).find(|s| s.contains("<PageID>SettingsPage"));
    xml.map_or(vec![], |x| parse(&x, text))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_catalogue() {
        let x = r#"<PCSettings><SearchableContent><ApplicationInformation><Glyph>A</Glyph></ApplicationInformation><Path><PageID>SettingsPageA</PageID><SettingID>S1</SettingID></Path><Description>Звук</Description><HighKeywords>Динамик</HighKeywords></SearchableContent>
<SearchableContent IncludeWithFeature="X"><PageID>SettingsPageB</PageID><Description>Будущее</Description></SearchableContent>
<SearchableContent><DeepLink>Microsoft.Fonts</DeepLink><PageID>{1}</PageID><Description>Шрифты</Description></SearchableContent>"#;
        let v = parse(x, |s| s.into());
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], Setting { name: "Звук".into(), keys: "динамик".into(), go: Go::Page("SettingsPageA".into(), "S1".into()), glyph: 'A' as u32 });
        assert_eq!(v[1].go, Go::Control("Microsoft.Fonts".into()));
    }
    #[test]
    #[ignore]
    fn show_settings() {
        let t = std::time::Instant::now();
        let v = load();
        println!("{} параметров за {:?}", v.len(), t.elapsed());
        for s in v.iter().filter(|s| s.name.to_lowercase().contains("bluetooth") || s.name.contains("обновлен") || s.name.contains("Темы") || s.name.contains("почта") || s.name.contains("звук")) { println!("{s:?}"); }
    }
}
