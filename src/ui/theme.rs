//! Design tokens. The look is documented in docs/design.md; change values here, not in drawing code.

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
use windows::core::w;

use super::gfx::Color;

// ---- surfaces and text (cool graphite; every text colour passes 4.5:1 on both surfaces)
pub const SURFACE: Color = Color::hex(0x16181B, 1.0);
pub const RAISED: Color = Color::hex(0x1F2226, 1.0);
pub const SUNKEN: Color = Color::hex(0x101214, 1.0);
pub const TEXT: Color = Color::hex(0xECEEF1, 1.0);
pub const TEXT_2: Color = Color::hex(0xAAB1BA, 1.0);
pub const TEXT_3: Color = Color::hex(0x868E98, 1.0);
pub const WHITE: Color = Color(1.0, 1.0, 1.0, 1.0);
pub const BLACK: Color = Color(0.0, 0.0, 0.0, 1.0);

// ---- fills laid over a surface
pub const HOVER: f32 = 0.040;
pub const SELECTED: f32 = 0.075;
pub const LINE: f32 = 0.075;
pub const EDGE: f32 = 0.120;
pub const KEY_FILL: f32 = 0.060;

// ---- meaning
pub const DANGER: Color = Color::hex(0xFF7A70, 1.0);
pub const WARNING: Color = Color::hex(0xE3AE55, 1.0);

// ---- shape
pub const R_PANEL: f32 = 12.0;
pub const R_ROW: f32 = 7.0;
pub const R_KEY: f32 = 4.0;
pub const R_POPOVER: f32 = 10.0;

/// The accents offered in Settings. "windows" follows the system accent colour.
pub const ACCENTS: [(&str, &str, u32); 6] = [
    ("blue", "Blue", 0x6BA4FF),
    ("teal", "Teal", 0x3FC4B2),
    ("amber", "Amber", 0xE5A94D),
    ("rose", "Rose", 0xF08299),
    ("graphite", "Graphite", 0xC7CDD6),
    ("windows", "Match Windows", 0x6BA4FF),
];

pub fn accent_label(id: &str) -> &'static str {
    ACCENTS.iter().find(|a| a.0 == id).map(|a| a.1).unwrap_or("Blue")
}

pub fn next_accent(id: &str) -> &'static str {
    let i = ACCENTS.iter().position(|a| a.0 == id).unwrap_or(0);
    ACCENTS[(i + 1) % ACCENTS.len()].0
}

pub fn accent(id: &str) -> Color {
    if id == "windows"
        && let Some(c) = system_accent()
    {
        return c;
    }
    Color::hex(ACCENTS.iter().find(|a| a.0 == id).map(|a| a.2).unwrap_or(ACCENTS[0].2), 1.0)
}

fn luminance(c: Color) -> f32 {
    let f = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * f(c.0) + 0.7152 * f(c.1) + 0.0722 * f(c.2)
}

pub fn contrast(a: Color, b: Color) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The Windows accent, lightened until it reads clearly on the dark surface.
fn system_accent() -> Option<Color> {
    let mut v = 0u32;
    let mut size = 4u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\DWM"),
            w!("AccentColor"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as *mut _),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    // stored as 0xAABBGGRR
    let mut c = Color::hex(((v & 0xFF) << 16) | (v & 0xFF00) | ((v >> 16) & 0xFF), 1.0);
    for _ in 0..12 {
        if contrast(c, RAISED) >= 4.5 {
            break;
        }
        c = c.mix(WHITE, 0.14);
    }
    Some(c)
}

/// Respects the Windows "show animations" accessibility setting.
pub fn system_allows_motion() -> bool {
    let mut on = windows::core::BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as *mut _), Default::default());
    }
    on.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_readable_on_both_surfaces() {
        for surface in [SURFACE, RAISED] {
            for text in [TEXT, TEXT_2, TEXT_3, DANGER, WARNING] {
                assert!(contrast(text, surface) >= 4.5, "{}", contrast(text, surface));
            }
            for (_, name, rgb) in ACCENTS {
                assert!(contrast(Color::hex(rgb, 1.0), surface) >= 4.5, "{name}");
            }
        }
    }
}
