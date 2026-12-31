//! Сопоставление запроса с программами, параметрами и файлами.
use crate::apps::App;
use crate::files::File;
use crate::settings::Setting;

#[derive(Clone, Debug, PartialEq)]
pub enum What { App(usize), Set(usize), File(File), Cmd(String) }
#[derive(Clone, Debug, PartialEq)]
pub struct Found { pub what: What, pub title: String, pub sub: String, pub score: i32 }
#[derive(Clone, Default, Debug)]
pub struct Results { pub best: Option<Found>, pub groups: Vec<(&'static str, Vec<Found>)> }
impl Results {
    pub fn flat(&self) -> Vec<&Found> { self.best.iter().chain(self.groups.iter().flat_map(|g| g.1.iter())).collect() }
}
pub const TABS: [&str; 6] = ["Все", "Приложения", "Документы", "Параметры", "Папки", "Фотографии"];

fn words(s: &str) -> impl Iterator<Item = &str> { s.split(|c: char| !c.is_alphanumeric()).filter(|x| !x.is_empty()) }
/// Насколько имя подходит запросу (оба в нижнем регистре); 0 — не подходит.
pub fn score(name: &str, q: &str) -> i32 {
    if q.is_empty() || name.is_empty() { return 0; }
    if name == q { return 100; }
    if name.starts_with(q) { return 90; }
    let w: Vec<&str> = words(name).collect();
    if name.match_indices(q).any(|(i, _)| name[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric())) { return 78; }
    let t: Vec<&str> = words(q).collect();
    if t.len() > 1 && t.iter().all(|t| w.iter().any(|w| w.starts_with(t))) { return 68; }
    let ini: String = w.iter().filter_map(|w| w.chars().next()).collect();
    if q.chars().count() > 1 && ini.starts_with(q) { return 60; }
    if q.chars().count() > 2 && name.contains(q) { return 42; }
    0
}
/// Тот же текст, набранный в другой раскладке: «зфште» → «paint».
pub fn relayout(q: &str) -> Option<String> {
    const EN: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`";
    const RU: &str = "йцукенгшщзхъфывапролджэячсмитьбюё";
    let map = |a: &str, b: &str| q.chars().map(|c| if c.is_ascii_digit() || c == ' ' { Some(c) } else { a.chars().position(|x| x == c).and_then(|i| b.chars().nth(i)) }).collect::<Option<String>>();
    map(RU, EN).or_else(|| map(EN, RU)).filter(|r| r != q)
}
/// Имя исполняемого файла или идентификатор — чтобы «calc» находил «Калькулятор».
fn alias(a: &App) -> String {
    let t = a.target.rsplit('\\').next().unwrap_or("");
    let s = if a.packaged() { let f = a.id.split(['_', '!']).next().unwrap_or(""); f.rsplit('.').next().unwrap_or("").trim_start_matches("Windows") } else if t.is_empty() { a.id.rsplit('\\').next().unwrap_or("") } else { t };
    s.rsplit_once('.').map_or(s, |x| x.0).to_lowercase()
}
/// Ярлык справки, сайта или файла, а не программы.
fn paper(a: &App) -> bool {
    let t = if a.target.is_empty() { &a.id } else { &a.target };
    a.target.starts_with("http") || t.rsplit_once('.').is_some_and(|x| ["txt", "htm", "html", "chm", "pdf", "rtf", "doc", "docx", "url", "md", "hlp"].contains(&x.1.to_lowercase().as_str()))
}
fn app_score(a: &App, name: &str, q: &str) -> i32 {
    let s = score(name, q).max(match score(&alias(a), q) { 0..=59 => 0, x => x - 6 });
    if s == 0 { return 0; }
    s * 10 + (a.count.min(40) as i32) - if crate::apps::uninstaller(&a.name) || paper(a) { 300 } else { 0 } - if a.folder.is_some() { 15 } else { 0 } - if a.hidden { 5 } else { 0 }
}
fn set_score(s: &Setting, q: &str) -> i32 {
    match score(&s.name.to_lowercase(), q) {
        0 => { let k = s.keys.split(';').map(|k| score(k.trim(), q)).max().unwrap_or(0); if k >= 68 { k * 5 } else { 0 } }
        // Название параметра длинное, поэтому при равном совпадении программа важнее.
        x => x * 8 - (s.name.chars().count() as i32).min(60),
    }
}
fn photo(f: &File) -> bool { f.name.rsplit_once('.').is_some_and(|x| ["png", "jpg", "jpeg", "gif", "bmp", "webp", "heic", "tif", "tiff"].contains(&x.1.to_lowercase().as_str())) }

pub fn build(q: &str, tab: u8, apps: &[App], sets: &[Setting], files: &[File], cmd: Option<&str>) -> Results {
    let q = q.trim().to_lowercase();
    if q.is_empty() { return Results::default(); }
    let alt = relayout(&q);
    let all = |f: &dyn Fn(&str) -> i32| match f(&q) { 0 => alt.as_deref().map_or(0, |a| f(a) - 40).max(0), x => x };
    let mut a: Vec<Found> = if matches!(tab, 0 | 1) { apps.iter().enumerate().filter_map(|(i, p)| {
        let n = p.name.to_lowercase();
        let s = all(&|q| app_score(p, &n, q));
        (s > 0).then(|| Found { what: What::App(i), title: p.name.clone(), sub: if paper(p) { "Документ" } else if p.system || p.hidden { "Система" } else { "Приложение" }.into(), score: s })
    }).collect() } else { vec![] };
    let mut s: Vec<Found> = if matches!(tab, 0 | 3) { sets.iter().enumerate().filter_map(|(i, p)| {
        let s = all(&|q| set_score(p, q));
        (s > 0).then(|| Found { what: What::Set(i), title: p.name.clone(), sub: if matches!(p.go, crate::settings::Go::Control(_)) { "Панель управления" } else { "Параметры системы" }.into(), score: s })
    }).collect() } else { vec![] };
    let file = |keep: &dyn Fn(&File) -> bool| -> Vec<Found> { files.iter().filter(|f| keep(f)).map(|f| {
        let dir = f.path.rsplit_once('\\').map_or("", |x| x.0);
        Found { what: What::File(f.clone()), title: f.name.clone(), sub: if f.dir { "Папка с файлами".into() } else { format!("в {dir}") }, score: score(&f.name.to_lowercase(), &q) * 6 }
    }).collect() };
    let mut d = if matches!(tab, 0 | 4) { file(&|f| f.dir) } else { vec![] };
    let mut f = if matches!(tab, 0 | 2) { file(&|f| !f.dir && (tab == 0 || !photo(f))) } else { vec![] };
    let mut p = if tab == 5 { file(&photo) } else { vec![] };
    for v in [&mut a, &mut s, &mut d, &mut f, &mut p] { v.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.chars().count().cmp(&b.title.chars().count()))); }
    let mut r = Results::default();
    let run = cmd.filter(|_| tab <= 1).map(|c| Found { what: What::Cmd(c.into()), title: c.into(), sub: "Выполнить команду".into(), score: 985 });
    // Команду показываем, только если такой программы нет в списке.
    let run = run.filter(|_| a.first().is_none_or(|x| x.score < 930));
    if let Some(run) = run { a.insert(0, run); }
    let best = [&a, &s, &d, &f, &p].into_iter().enumerate().filter_map(|(i, v)| Some((v.first()?.score, std::cmp::Reverse(i)))).max();
    if let Some((_, i)) = best { let v = [&mut a, &mut s, &mut d, &mut f, &mut p]; r.best = Some(v.into_iter().nth(i.0).unwrap().remove(0)); }
    for (n, mut v, few) in [("Приложения", a, 4), ("Параметры", s, 4), ("Папки", d, 3), ("Документы", f, 4), ("Фотографии", p, 4)] {
        v.truncate(if tab == 0 { few } else { 40 });
        if !v.is_empty() { r.groups.push((n, v)); }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Go;
    fn app(n: &str, id: &str, t: &str) -> App { App { name: n.into(), id: id.into(), target: t.into(), ..Default::default() } }
    fn list() -> Vec<App> {
        vec![app("Калькулятор", "Microsoft.WindowsCalculator_8we!App", ""), app("Visual Studio Code", r"C:\a.lnk", r"C:\p\Code.exe"), app("Paint", "Microsoft.Paint_8we!App", ""), app("Google Chrome", r"C:\c.lnk", r"C:\g\chrome.exe"), app("Uninstall Paint", r"C:\u.lnk", ""), app("Редактор реестра", r"C:\r.lnk", r"C:\Windows\regedit.exe")]
    }
    fn best(q: &str) -> String { build(q, 0, &list(), &[], &[], None).best.map_or("—".into(), |b| b.title) }
    #[test]
    fn finds_what_a_person_means() {
        for (q, n) in [("каль", "Калькулятор"), ("calc", "Калькулятор"), ("vsc", "Visual Studio Code"), ("code", "Visual Studio Code"), ("paint", "Paint"), ("зфште", "Paint"), ("chrome", "Google Chrome"), ("goo chr", "Google Chrome"), ("regedit", "Редактор реестра"), ("реестр", "Редактор реестра"), ("ывафыва", "—"), ("  ", "—")] {
            assert_eq!(best(q), n, "{q}");
        }
    }
    #[test]
    fn programs_beat_their_manuals() {
        let v = [app("Git FAQs", r"C:\f.lnk", r"C:\g\faq.html"), app("Git Bash", r"C:\b.lnk", r"C:\g\git-bash.exe")];
        let r = build("git", 0, &v, &[], &[], None);
        assert_eq!(r.best.unwrap().title, "Git Bash");
        assert_eq!(r.groups[0].1[0].sub, "Документ");
    }
    #[test]
    fn groups_and_tabs() {
        let s = [Setting { name: "Параметры звука".into(), keys: "громкость;динамик".into(), go: Go::Page("a".into(), "".into()), glyph: 0 }];
        let f = [File { name: "paint".into(), path: r"C:\w\paint".into(), dir: true }, File { name: "paint 1.png".into(), path: r"C:\w\paint 1.png".into(), dir: false }];
        let r = build("громк", 0, &list(), &s, &[], None);
        assert_eq!(r.best.unwrap().what, What::Set(0));
        let r = build("paint", 0, &list(), &s, &f, Some("mspaint"));
        assert_eq!(r.best.as_ref().unwrap().what, What::App(2));
        assert_eq!(r.groups.iter().map(|g| g.0).collect::<Vec<_>>(), ["Приложения", "Папки", "Документы"]);
        assert_eq!(build("paint", 5, &list(), &s, &f, None).best.unwrap().title, "paint 1.png");
        assert_eq!(build("ipconfig", 0, &list(), &s, &[], Some("ipconfig")).best.unwrap().what, What::Cmd("ipconfig".into()));
    }
}
