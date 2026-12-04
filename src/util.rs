//! Small shared helpers: strings, paths, time, logging, memory-mapped files.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READONLY, UnmapViewOfFile,
};
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::PCWSTR;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn wide_path(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Reads a COM-allocated wide string and frees it.
pub unsafe fn take_pwstr(p: windows::core::PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let s = p.to_string().unwrap_or_default();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

pub fn pcw(v: &[u16]) -> PCWSTR {
    PCWSTR(v.as_ptr())
}

fn env_dir(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(fallback))
}

pub fn user_profile() -> PathBuf {
    env_dir("USERPROFILE", r"C:\Users\Default")
}

/// Shortens paths inside the user's profile to "~\...".
pub fn tilde(path: &str) -> String {
    let home = user_profile().to_string_lossy().into_owned();
    match path.get(..home.len()) {
        Some(head) if head.eq_ignore_ascii_case(&home) && (path.len() == home.len() || path[home.len()..].starts_with('\\')) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_string(),
    }
}

/// Where indexes, history and logs live. `CHRONOS_HOME` overrides it (used for testing).
pub fn data_dir() -> PathBuf {
    let d = match std::env::var_os("CHRONOS_HOME") {
        Some(h) => PathBuf::from(h),
        None => env_dir("LOCALAPPDATA", r"C:\Temp").join("ChronosLauncher"),
    };
    let _ = fs::create_dir_all(&d);
    d
}

pub fn is_sandbox() -> bool {
    std::env::var_os("CHRONOS_HOME").is_some()
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn filetime_to_secs(ft: u64) -> u64 {
    (ft / 10_000_000).saturating_sub(11_644_473_600)
}

pub fn log(msg: &str) {
    let path = data_dir().join("chronos.log");
    if fs::metadata(&path).map(|m| m.len() > 256 * 1024).unwrap_or(false) {
        let _ = fs::remove_file(&path);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{}] {}", now_secs(), msg);
    }
}

pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| log(&format!("PANIC: {info}"))));
}

/// Gives physical memory back to Windows; pages are faulted back in on demand.
pub fn trim_memory() {
    unsafe {
        let _ = EmptyWorkingSet(GetCurrentProcess());
    }
}

pub fn human_size(bytes: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{bytes} B") } else { format!("{v:.1} {}", U[i]) }
}

pub fn human_age(secs: u64) -> String {
    if secs == 0 {
        return String::new();
    }
    let d = now_secs().saturating_sub(secs);
    match d {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", d / 60),
        3600..=86_399 => format!("{} h ago", d / 3600),
        86_400..=2_591_999 => format!("{} d ago", d / 86_400),
        2_592_000..=31_535_999 => format!("{} mo ago", d / 2_592_000),
        _ => format!("{} y ago", d / 31_536_000),
    }
}

pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn ext_of(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= 12 => name[i + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Case-insensitive substring search. `needle` must already be lowercase ASCII.
pub fn find_ascii_ci(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > hay.len() {
        return None;
    }
    let first = needle[0];
    let upper = first.to_ascii_uppercase();
    let limit = hay.len() - needle.len() + 1;
    memchr::memchr2_iter(first, upper, &hay[..limit]).find(|&i| hay[i + 1..i + needle.len()].eq_ignore_ascii_case(&needle[1..]))
}

/// Read-only memory map. Pages are file-backed, so Windows can drop them at any time.
pub struct Mmap {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
    _file: File,
}

unsafe impl Send for Mmap {}
unsafe impl Sync for Mmap {}

impl Mmap {
    pub fn open(path: &Path) -> Option<Mmap> {
        let file = File::open(path).ok()?;
        let len = file.metadata().ok()?.len() as usize;
        if len == 0 {
            return None;
        }
        unsafe {
            let handle = CreateFileMappingW(HANDLE(file.as_raw_handle()), None, PAGE_READONLY, 0, 0, PCWSTR::null()).ok()?;
            let view = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, 0);
            if view.Value.is_null() {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Mmap { handle, view, len, _file: file })
        }
    }

    pub fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.view.Value as *const u8, self.len) }
    }
}

impl Drop for Mmap {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}

pub fn rd_u16(b: &[u8], o: usize) -> u16 {
    b.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).unwrap_or(0)
}
pub fn rd_u32(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap())).unwrap_or(0)
}
pub fn rd_u64(b: &[u8], o: usize) -> u64 {
    b.get(o..o + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap())).unwrap_or(0)
}

/// Newest `<prefix>-<stamp>.idx` in the data directory; older ones are removed when possible.
pub fn latest_index(prefix: &str) -> Option<PathBuf> {
    let mut found: Vec<(u64, PathBuf)> = fs::read_dir(data_dir())
        .ok()?
        .filter_map(|e| {
            let p = e.ok()?.path();
            let name = p.file_name()?.to_str()?;
            let stamp = name.strip_prefix(prefix)?.strip_prefix('-')?.strip_suffix(".idx")?.parse().ok()?;
            Some((stamp, p))
        })
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut it = found.into_iter();
    let newest = it.next()?.1;
    for (_, old) in it {
        let _ = fs::remove_file(old);
    }
    Some(newest)
}
