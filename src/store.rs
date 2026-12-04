//! Small persistent state: usage history ("frecency") and clipboard helpers.

use std::collections::HashMap;
use std::fs;

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::core::w;

use crate::util;

/// Remembers what you launch so it ranks higher next time.
#[derive(Default)]
pub struct History {
    items: HashMap<String, (u32, u64)>,
    /// query -> item chosen last time
    learned: HashMap<String, String>,
}

impl History {
    pub fn load() -> History {
        let mut h = History::default();
        for line in fs::read_to_string(util::data_dir().join("history.tsv")).unwrap_or_default().lines() {
            let p: Vec<&str> = line.split('\t').collect();
            match p.as_slice() {
                ["i", key, n, t] => {
                    h.items.insert(key.to_string(), (n.parse().unwrap_or(1), t.parse().unwrap_or(0)));
                }
                ["q", query, key] => {
                    h.learned.insert(query.to_string(), key.to_string());
                }
                _ => {}
            }
        }
        h
    }

    pub fn record(&mut self, query: &str, key: &str) {
        let now = util::now_secs();
        let e = self.items.entry(key.to_string()).or_insert((0, now));
        e.0 += 1;
        e.1 = now;
        let q = query.trim().to_lowercase().replace('\t', " ");
        if !q.is_empty() && q.len() <= 40 {
            self.learned.insert(q, key.to_string());
        }
        if self.items.len() > 600 {
            let mut v: Vec<_> = self.items.iter().map(|(k, v)| (v.1, k.clone())).collect();
            v.sort();
            for (_, k) in v.into_iter().take(150) {
                self.items.remove(&k);
            }
        }
        if self.learned.len() > 600 {
            self.learned.clear();
        }
        let mut text = String::new();
        for (k, (n, t)) in &self.items {
            text.push_str(&format!("i\t{k}\t{n}\t{t}\n"));
        }
        for (q, k) in &self.learned {
            text.push_str(&format!("q\t{q}\t{k}\n"));
        }
        let _ = fs::write(util::data_dir().join("history.tsv"), text);
    }

    pub fn boost(&self, query: &str, key: &str) -> i32 {
        let mut b = 0;
        if let Some(&(n, t)) = self.items.get(key) {
            b += (n.min(20) * 12) as i32 + crate::search::index::recency_bonus(t as u32, util::now_secs() as u32);
        }
        if self.learned.get(&query.trim().to_lowercase()).is_some_and(|k| k == key) {
            b += 400;
        }
        b
    }

    pub fn recent(&self, limit: usize) -> Vec<String> {
        let mut v: Vec<_> = self.items.iter().map(|(k, v)| (v.1, k.clone())).collect();
        v.sort_by(|a, b| b.cmp(a));
        v.into_iter().take(limit).map(|x| x.1).collect()
    }
}

/// Results the user keeps at the top of the home screen.
#[derive(Default)]
pub struct Pins(Vec<String>);

impl Pins {
    pub fn load() -> Pins {
        let text = fs::read_to_string(util::data_dir().join("pins.txt")).unwrap_or_default();
        Pins(text.lines().filter(|l| !l.is_empty()).map(str::to_string).collect())
    }
    pub fn contains(&self, key: &str) -> bool {
        self.0.iter().any(|k| k == key)
    }
    pub fn list(&self) -> Vec<String> {
        self.0.clone()
    }
    /// Returns true when the result is now pinned.
    pub fn toggle(&mut self, key: &str) -> bool {
        let on = !self.contains(key);
        if on {
            self.0.push(key.replace(['\r', '\n'], " "));
        } else {
            self.0.retain(|k| k != key);
        }
        let _ = fs::write(util::data_dir().join("pins.txt"), self.0.join("\n"));
        on
    }
}

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

fn open_clipboard(owner: HWND) -> bool {
    for _ in 0..8 {
        if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    false
}

/// Password managers mark secrets so clipboard tools leave them alone.
fn is_private() -> bool {
    unsafe {
        let skip = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        if skip != 0 && IsClipboardFormatAvailable(skip).is_ok() {
            return true;
        }
        let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if history != 0
            && IsClipboardFormatAvailable(history).is_ok()
            && let Ok(h) = GetClipboardData(history)
        {
            let g = windows::Win32::Foundation::HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u32;
            let denied = !p.is_null() && *p == 0;
            let _ = GlobalUnlock(g);
            return denied;
        }
    }
    false
}

pub fn read_clipboard(owner: HWND) -> Option<String> {
    if !open_clipboard(owner) {
        return None;
    }
    let mut out = None;
    unsafe {
        if !is_private()
            && let Ok(h) = GetClipboardData(CF_UNICODETEXT)
        {
            let g = windows::Win32::Foundation::HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                let max = (GlobalSize(g) / 2).min(20_000);
                let s = std::slice::from_raw_parts(p, max);
                let text = util::from_wide(s);
                if !text.trim().is_empty() {
                    out = Some(text);
                }
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
    }
    out
}

fn put(owner: HWND, format: u32, bytes: &[u8]) -> bool {
    if !open_clipboard(owner) {
        return false;
    }
    let mut ok = false;
    unsafe {
        let _ = EmptyClipboard();
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) {
            let p = GlobalLock(g) as *mut u8;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
                let _ = GlobalUnlock(g);
                ok = SetClipboardData(format, Some(HANDLE(g.0))).is_ok();
            }
        }
        let _ = CloseClipboard();
    }
    ok
}

pub fn write_clipboard(owner: HWND, text: &str) -> bool {
    let bytes: Vec<u8> = util::wide(text).iter().flat_map(|u| u.to_le_bytes()).collect();
    put(owner, CF_UNICODETEXT, &bytes)
}

/// Puts the file itself on the clipboard, so it can be pasted into Explorer or a chat.
pub fn copy_file(owner: HWND, path: &str) -> bool {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&20u32.to_le_bytes()); // DROPFILES.pFiles
    bytes.extend_from_slice(&[0u8; 12]); // pt, fNC
    bytes.extend_from_slice(&1u32.to_le_bytes()); // fWide
    for u in util::wide(path).iter().chain(std::iter::once(&0)) {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    put(owner, CF_HDROP, &bytes)
}
