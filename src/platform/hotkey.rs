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

// ---------------------------------------------------------------------------------------------
// Backup for the launch shortcut.
//
// Many games (and some other full-screen apps) ask Windows not to deliver other programs'
// shortcuts while they are in front, so RegisterHotKey never fires there. A low-level keyboard
// hook still sees the keys. It runs on its own thread so a busy launcher never delays typing,
// and it only reports the combination: the launcher acts on it if the normal shortcut didn't
// arrive. Keys are never stored or swallowed.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, KBDLLHOOKSTRUCT, MSG, PostMessageW, SetWindowsHookExW, TranslateMessage, WH_KEYBOARD_LL,
    WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

static BACKUP_TARGET: AtomicIsize = AtomicIsize::new(0);
static BACKUP_MSG: AtomicU32 = AtomicU32::new(0);
/// modifier bits (MOD_ALT 1, MOD_CONTROL 2, MOD_SHIFT 4, MOD_WIN 8) << 16 | virtual key; 0 for none
static BACKUP_COMBO: AtomicU32 = AtomicU32::new(0);
static BACKUP_DOWN: AtomicBool = AtomicBool::new(false);
static BACKUP_STARTED: AtomicBool = AtomicBool::new(false);

fn pressed(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 }
}

unsafe extern "system" fn backup_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let combo = BACKUP_COMBO.load(Ordering::Relaxed);
        let msg = wparam.0 as u32;
        if combo != 0 && info.vkCode == combo & 0xFFFF {
            if msg == WM_KEYUP || msg == WM_SYSKEYUP {
                BACKUP_DOWN.store(false, Ordering::Relaxed);
            } else if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && !BACKUP_DOWN.swap(true, Ordering::Relaxed) {
                let mods = combo >> 16;
                let held = (pressed(VK_MENU.0) as u32)
                    | (pressed(VK_CONTROL.0) as u32) << 1
                    | (pressed(VK_SHIFT.0) as u32) << 2
                    | ((pressed(VK_LWIN.0) || pressed(VK_RWIN.0)) as u32) << 3;
                if held == mods {
                    let target = BACKUP_TARGET.load(Ordering::Relaxed);
                    unsafe {
                        let _ = PostMessageW(
                            Some(windows::Win32::Foundation::HWND(target as *mut _)),
                            BACKUP_MSG.load(Ordering::Relaxed),
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Watches for `combo` (as written in the settings file) and posts `msg` to `target` when it is
/// pressed. Call again to change the combination; `None` stops reporting.
pub fn backup(target: isize, msg: u32, combo: Option<&str>) {
    let packed = combo.and_then(parse).map(|(mods, vk)| (mods.0 & 0xF) << 16 | vk).unwrap_or(0);
    BACKUP_TARGET.store(target, Ordering::Relaxed);
    BACKUP_MSG.store(msg, Ordering::Relaxed);
    BACKUP_COMBO.store(packed, Ordering::Relaxed);
    if packed != 0 && !BACKUP_STARTED.swap(true, Ordering::SeqCst) {
        std::thread::spawn(|| unsafe {
            let Ok(_hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(backup_proc), None, 0) else {
                BACKUP_STARTED.store(false, Ordering::SeqCst);
                return;
            };
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
    }
}
