//! Keyboard shortcut text: "ctrl+alt+n" in the settings file, "Ctrl+Alt+N" on screen.

use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN};

fn key_code(name: &str) -> Option<u32> {
    match name {
        "space" => Some(0x20),
        "`" | "tilde" => Some(0xC0),
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => Some(k.to_ascii_uppercase().as_bytes()[0] as u32),
        k if k.starts_with('f') => k[1..].parse::<u32>().ok().filter(|n| (1..=24).contains(n)).map(|n| 0x6F + n),
        _ => None,
    }
}

fn key_name(vk: u32) -> Option<String> {
    match vk {
        0x20 => Some("space".into()),
        0xC0 => Some("`".into()),
        0x30..=0x39 | 0x41..=0x5A => Some(((vk as u8) as char).to_ascii_lowercase().to_string()),
        0x70..=0x87 => Some(format!("f{}", vk - 0x6F)),
        _ => None,
    }
}

pub fn parse(text: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut key = None;
    for part in text.split('+').map(|p| p.trim().to_ascii_lowercase()) {
        match part.as_str() {
            "alt" => mods |= MOD_ALT,
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "win" => mods |= MOD_WIN,
            k if key.is_none() => key = Some(key_code(k)?),
            _ => return None,
        }
    }
    key.map(|k| (mods, k))
}

pub fn pretty(text: &str) -> String {
    text.split('+')
        .map(|p| {
            let mut c = p.trim().chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Builds the text for a pressed combination, or explains why it can't be used.
pub fn compose(ctrl: bool, alt: bool, shift: bool, win: bool, vk: u32) -> Result<String, &'static str> {
    let key = key_name(vk).ok_or("Use a letter, a number, Space or a function key")?;
    let function = (0x70..=0x87).contains(&vk);
    if !(ctrl || alt || win || function) {
        return Err("Add Ctrl, Alt or Win to the combination");
    }
    let mut parts = Vec::new();
    for (on, name) in [(ctrl, "ctrl"), (alt, "alt"), (shift, "shift"), (win, "win")] {
        if on {
            parts.push(name.to_string());
        }
    }
    parts.push(key);
    Ok(parts.join("+"))
}

/// Two spellings of the same combination compare equal.
pub fn same(a: &str, b: &str) -> bool {
    match (parse(a), parse(b)) {
        (Some(x), Some(y)) => x.0.0 == y.0.0 && x.1 == y.1,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let t = compose(true, true, false, false, 'N' as u32).unwrap();
        assert_eq!(t, "ctrl+alt+n");
        assert!(parse(&t).is_some());
        assert_eq!(pretty(&t), "Ctrl+Alt+N");
        assert!(same("Alt+Ctrl+N", &t));
        assert_eq!(compose(false, false, false, false, 0x77).unwrap(), "f8");
    }

    #[test]
    fn rejects_bare_keys() {
        assert!(compose(false, false, true, false, 'A' as u32).is_err());
        assert!(compose(true, false, false, false, 0x0D).is_err());
        assert!(parse("ctrl+a+b").is_none());
        assert!(parse("alt").is_none());
    }
}
