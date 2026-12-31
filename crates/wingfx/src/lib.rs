//! Общее ядро: Direct2D-рендер поверх DirectComposition и окно с собственным заголовком.
pub mod anim;
pub mod crop;
pub mod edit;
pub mod fmenu;
pub mod gfx;
pub mod hotkey;
pub mod icons;
pub mod img;
pub mod ink;
pub mod menu;
pub mod reg;
pub mod theme;
pub mod sysui;
pub mod ui;
pub mod win;
pub use gfx::*;
pub use theme::*;

/// Строка в UTF-16 с нулём на конце.
pub fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
/// UTF-16 до первого нуля.
pub fn from_w(s: &[u16]) -> String {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..n])
}
