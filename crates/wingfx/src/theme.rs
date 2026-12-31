//! Цвета Fluent (WinUI 2) для светлой и тёмной темы, ARGB.
use crate::reg::Key;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub text: u32, pub text2: u32, pub text3: u32, pub text_dis: u32,
    pub layer: u32, pub card: u32, pub card_stroke: u32, pub divider: u32,
    pub hover: u32, pub press: u32,
    pub ctl: u32, pub ctl_hover: u32, pub ctl_press: u32, pub ctl_stroke: u32, pub ctl_strong: u32,
    pub solid: u32, pub flyout: u32, pub smoke: u32,
    pub accent: u32, pub on_accent: u32, pub accent_base: u32,
}

/// Палитра акцента: light3, light2, light1, base, dark1, dark2, dark3.
pub fn accent_palette() -> [u32; 7] {
    let mut p = [0xFF99EBFF, 0xFF4CC2FF, 0xFF0091F8, 0xFF0078D4, 0xFF0067C0, 0xFF003E92, 0xFF001A68];
    if let Some((_, b)) = Key::open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent").and_then(|k| k.bytes("AccentPalette")) {
        for (i, c) in b.chunks_exact(4).take(7).enumerate() {
            p[i] = 0xFF000000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
        }
    }
    p
}
pub fn system_dark() -> bool {
    if std::env::var_os("RUSTWIN_LIGHT").is_some() { return false; }
    Key::open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.u32("AppsUseLightTheme")).map_or(false, |v| v == 0)
}
impl Theme {
    pub fn new(dark: bool) -> Theme {
        let p = accent_palette();
        if dark {
            Theme { dark, text: 0xFFFFFFFF, text2: 0xC5FFFFFF, text3: 0x87FFFFFF, text_dis: 0x5DFFFFFF,
                layer: 0xFF191919, card: 0x0DFFFFFF, card_stroke: 0x19000000, divider: 0x15FFFFFF,
                hover: 0x0FFFFFFF, press: 0x0AFFFFFF,
                ctl: 0x0FFFFFFF, ctl_hover: 0x15FFFFFF, ctl_press: 0x08FFFFFF, ctl_stroke: 0x18FFFFFF, ctl_strong: 0x8BFFFFFF,
                solid: 0xFF202020, flyout: 0xFF2C2C2C, smoke: 0x4D000000, accent: p[1], on_accent: 0xFF000000, accent_base: p[3] }
        } else {
            Theme { dark, text: 0xE4000000, text2: 0x9E000000, text3: 0x72000000, text_dis: 0x5C000000,
                layer: 0x80FFFFFF, card: 0xB3FFFFFF, card_stroke: 0x0F000000, divider: 0x0F000000,
                hover: 0x09000000, press: 0x06000000,
                ctl: 0xB3FFFFFF, ctl_hover: 0x80F9F9F9, ctl_press: 0x4DF9F9F9, ctl_stroke: 0x29000000, ctl_strong: 0x72000000,
                solid: 0xFFF3F3F3, flyout: 0xFFF9F9F9, smoke: 0x4D000000, accent: p[4], on_accent: 0xFFFFFFFF, accent_base: p[3] }
        }
    }
}
/// Тот же цвет с другой непрозрачностью.
pub fn alpha(c: u32, a: f32) -> u32 { (c & 0xFFFFFF) | ((a.clamp(0.0, 1.0) * 255.0) as u32) << 24 }
