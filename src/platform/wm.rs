//! Window management: listing, matching, tiling across monitors.

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, GUID, PWSTR};

use crate::platform::apps::App;
use crate::util;

const PKEY_APP_ID: windows::Win32::Foundation::PROPERTYKEY =
    windows::Win32::Foundation::PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 };

/// A fraction of a monitor's work area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Slot {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Slot {
        Slot { x, y, w, h }
    }
}

#[derive(Clone, Debug)]
pub struct WinInfo {
    pub hwnd: isize,
    pub title: String,
    pub pid: u32,
    pub path: String,
    pub exe: String,
    pub class: String,
    pub app_id: String,
    pub minimized: bool,
}

pub fn handle(h: isize) -> HWND {
    HWND(h as *mut _)
}

pub fn process_path(pid: u32) -> String {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 600];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if ok { String::from_utf16_lossy(&buf[..len as usize]) } else { String::new() }
    }
}

fn app_id_of(hwnd: HWND) -> String {
    unsafe {
        let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd) else { return String::new() };
        let Ok(value) = store.GetValue(&PKEY_APP_ID) else { return String::new() };
        match PropVariantToStringAlloc(&value) {
            Ok(p) => {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                s
            }
            Err(_) => String::new(),
        }
    }
}

unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
    unsafe {
        let list = &mut *(data.0 as *mut Vec<HWND>);
        list.push(hwnd);
    }
    true.into()
}

fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) == 0 {
            return false;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 || ex & WS_EX_NOACTIVATE.0 != 0 {
            return false;
        }
        if GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()) && ex & WS_EX_APPWINDOW.0 == 0 {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        cloaked == 0
    }
}

/// Top-level application windows, front to back.
/// Set by `--render --demo` so pictures made for others never show the windows you have open.
pub static HIDE_WINDOWS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn list() -> Vec<WinInfo> {
    if HIDE_WINDOWS.load(std::sync::atomic::Ordering::Relaxed) {
        return Vec::new();
    }
    let mut handles: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut handles as *mut _ as isize));
    }
    let me = unsafe { GetCurrentProcessId() };
    handles.into_iter().filter(|&h| is_app_window(h)).filter_map(|h| info(h, me)).collect()
}

fn info(hwnd: HWND, skip_pid: u32) -> Option<WinInfo> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == skip_pid {
            return None;
        }
        let mut t = [0u16; 400];
        let n = GetWindowTextW(hwnd, &mut t);
        let title = String::from_utf16_lossy(&t[..n.max(0) as usize]);
        let mut c = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut c);
        let class = String::from_utf16_lossy(&c[..n.max(0) as usize]);
        if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return None;
        }
        let path = process_path(pid);
        let exe = path.rsplit('\\').next().unwrap_or("").to_ascii_lowercase();
        Some(WinInfo { hwnd: hwnd.0 as isize, title, pid, path, exe, class, app_id: app_id_of(hwnd), minimized: IsIconic(hwnd).as_bool() })
    }
}

pub fn info_of(h: isize) -> Option<WinInfo> {
    if h == 0 || !unsafe { IsWindow(Some(handle(h))).as_bool() } {
        return None;
    }
    info(handle(h), unsafe { GetCurrentProcessId() })
}

/// How confidently window `w` belongs to application `app` (0 = not at all).
pub fn belongs(w: &WinInfo, app: &App) -> i32 {
    if !w.app_id.is_empty() && w.app_id.eq_ignore_ascii_case(&app.id) {
        return 100;
    }
    let title = crate::platform::apps::norm(&w.title);
    let exe = app.exe_name();
    let host = matches!(w.exe.as_str(), "applicationframehost.exe" | "explorer.exe");
    if app.key == "file explorer" {
        return if w.class == "CabinetWClass" { 95 } else { 0 };
    }
    // Browser-installed web apps share the browser's executable; only the app id tells them apart.
    let web_app = ["chrome_proxy.exe", "msedge_proxy.exe", "brave_proxy.exe"].iter().any(|p| exe == *p)
        || app.id.starts_with("Chrome._crx_")
        || app.id.starts_with("Brave._crx_");
    if web_app {
        return if title.ends_with(&app.key) || title.starts_with(&app.key) { 70 } else { 0 };
    }
    if !exe.is_empty() && !host && w.exe == exe {
        return 90;
    }
    let stem = w.exe.trim_end_matches(".exe");
    if !host && !stem.is_empty() && (stem == app.key.replace(' ', "") || (app.key.ends_with(&format!(" {stem}")) && stem.len() > 3)) {
        return 80;
    }
    // Store apps: the id is Publisher.Name_hash!Entry and the window is hosted
    if let Some((package, _)) = app.id.split_once('!') {
        let folder = package.split('_').next().unwrap_or(package).to_ascii_lowercase();
        if !folder.is_empty() && w.path.to_ascii_lowercase().contains(&folder) {
            return 85;
        }
    }
    if title == app.key {
        return if host { 75 } else { 60 };
    }
    if title.ends_with(&format!(" {}", app.key)) {
        return 55;
    }
    0
}

/// Windows matching a free-form name, best first.
pub fn find_by_name(name: &str, app: Option<&App>) -> Vec<WinInfo> {
    let q = crate::platform::apps::norm(name);
    let mut hits: Vec<(i32, WinInfo)> = list()
        .into_iter()
        .filter_map(|w| {
            let mut s = app.map(|a| belongs(&w, a)).unwrap_or(0);
            let stem = w.exe.trim_end_matches(".exe");
            if !q.is_empty() && stem == q {
                s = s.max(88);
            }
            if !q.is_empty() && q.len() >= 3 && crate::platform::apps::norm(&w.title).contains(&q) {
                s = s.max(56);
            }
            (s >= 55).then_some((s, w))
        })
        .collect();
    let top = hits.iter().map(|h| h.0).max().unwrap_or(0);
    // a strong program match should not drag in windows that merely mention the name
    if top >= 75 {
        hits.retain(|h| h.0 >= 70);
    }
    hits.sort_by_key(|h| -h.0);
    hits.into_iter().map(|h| h.1).collect()
}

#[derive(Clone, Copy)]
pub struct Monitor {
    pub work: RECT,
    pub primary: bool,
    pub handle: isize,
}

unsafe extern "system" fn collect_monitor(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    unsafe {
        let list = &mut *(data.0 as *mut Vec<Monitor>);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(m, &mut mi).as_bool() {
            list.push(Monitor { work: mi.rcWork, primary: mi.dwFlags & 1 != 0, handle: m.0 as isize });
        }
    }
    true.into()
}

/// Monitors ordered primary first, then left to right.
pub fn monitors() -> Vec<Monitor> {
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect_monitor), LPARAM(&mut list as *mut _ as isize));
    }
    list.sort_by_key(|m| (!m.primary, m.work.left));
    list
}

pub fn monitor_index_of(hwnd: isize) -> usize {
    let m = unsafe { MonitorFromWindow(handle(hwnd), MONITOR_DEFAULTTONEAREST) };
    monitors().iter().position(|x| x.handle == m.0 as isize).unwrap_or(0)
}

pub fn cursor_monitor() -> usize {
    let mut p = POINT::default();
    let m = unsafe {
        let _ = GetCursorPos(&mut p);
        MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST)
    };
    monitors().iter().position(|x| x.handle == m.0 as isize).unwrap_or(0)
}

pub fn target_rect(slot: Slot, work: RECT) -> RECT {
    let (w, h) = ((work.right - work.left) as f32, (work.bottom - work.top) as f32);
    RECT {
        left: work.left + (slot.x * w).round() as i32,
        top: work.top + (slot.y * h).round() as i32,
        right: work.left + ((slot.x + slot.w) * w).round() as i32,
        bottom: work.top + ((slot.y + slot.h) * h).round() as i32,
    }
}

/// Moves a window into a slot, compensating for the invisible resize borders.
/// Returns false when Windows refuses (typically an elevated window).
pub fn place(h: isize, slot: Slot, monitor: usize) -> bool {
    let mons = monitors();
    let Some(m) = mons.get(monitor).or(mons.first()) else { return false };
    let hwnd = handle(h);
    unsafe {
        if IsZoomed(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        let want = target_rect(slot, m.work);
        let mut ok = true;
        // twice: moving to a monitor with different scaling resizes the window once
        for _ in 0..2 {
            let mut outer = RECT::default();
            let mut inner = RECT::default();
            let _ = GetWindowRect(hwnd, &mut outer);
            if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut inner as *mut _ as *mut _, 16).is_err() {
                inner = outer;
            }
            let (l, t) = ((inner.left - outer.left).clamp(0, 40), (inner.top - outer.top).clamp(0, 40));
            let (r, b) = ((outer.right - inner.right).clamp(0, 40), (outer.bottom - inner.bottom).clamp(0, 40));
            ok = SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                want.left - l,
                want.top - t,
                want.right - want.left + l + r,
                want.bottom - want.top + t + b,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            )
            .is_ok();
        }
        // Some apps have a minimum size. Keep them on screen instead of hanging off the edge.
        let got = rect_of(h);
        let over_x = (got.right - m.work.right).max(0).min((got.left - m.work.left).max(0));
        let over_y = (got.bottom - m.work.bottom).max(0).min((got.top - m.work.top).max(0));
        if over_x > 2 || over_y > 2 {
            let mut outer = RECT::default();
            let _ = GetWindowRect(hwnd, &mut outer);
            let _ = SetWindowPos(hwnd, None, outer.left - over_x, outer.top - over_y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        ok
    }
}

pub fn tap_keys(keys: &[VIRTUAL_KEY]) {
    let mk = |vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    };
    let mut inputs: Vec<INPUT> = keys.iter().map(|&k| mk(k, KEYBD_EVENT_FLAGS(0))).collect();
    inputs.extend(keys.iter().rev().map(|&k| mk(k, KEYEVENTF_KEYUP)));
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

pub fn focus(h: isize) -> bool {
    let hwnd = handle(h);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let fg = GetForegroundWindow();
        let me = GetCurrentThreadId();
        let other = if fg.is_invalid() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let attached = other != 0 && other != me && AttachThreadInput(me, other, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let mut ok = SetForegroundWindow(hwnd).as_bool();
        if attached {
            let _ = AttachThreadInput(me, other, false);
        }
        if !ok {
            // a key event lifts the foreground lock
            tap_keys(&[VIRTUAL_KEY(0xE8)]);
            ok = SetForegroundWindow(hwnd).as_bool();
        }
        ok
    }
}

pub fn show(h: isize, cmd: SHOW_WINDOW_CMD) {
    unsafe {
        let _ = ShowWindow(handle(h), cmd);
    }
}

pub fn close(h: isize) {
    unsafe {
        let _ = PostMessageW(Some(handle(h)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

pub fn kill_process(pid: u32) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) else { return false };
        let ok = TerminateProcess(h, 1).is_ok();
        let _ = CloseHandle(h);
        ok
    }
}

pub fn rect_of(h: isize) -> RECT {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(handle(h), DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, 16).is_err() {
            let _ = GetWindowRect(handle(h), &mut r);
        }
    }
    r
}

pub fn is_maximized(h: isize) -> bool {
    unsafe { IsZoomed(handle(h)).as_bool() }
}

/// Saved layouts: one line per window, `path \t id \t title \t monitor \t x \t y \t w \t h \t max`.
pub fn save_workspace(name: &str) -> usize {
    let mons = monitors();
    let mut text = String::new();
    let mut n = 0;
    for w in list().iter().filter(|w| !w.minimized) {
        let mi = monitor_index_of(w.hwnd);
        let Some(m) = mons.get(mi) else { continue };
        let r = rect_of(w.hwnd);
        let (mw, mh) = ((m.work.right - m.work.left) as f32, (m.work.bottom - m.work.top) as f32);
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{}\n",
            w.path,
            w.app_id,
            w.title.replace(['\t', '\n'], " "),
            mi,
            (r.left - m.work.left) as f32 / mw,
            (r.top - m.work.top) as f32 / mh,
            (r.right - r.left) as f32 / mw,
            (r.bottom - r.top) as f32 / mh,
            is_maximized(w.hwnd) as u8,
        ));
        n += 1;
    }
    let _ = std::fs::write(workspace_path(name), text);
    n
}

pub fn workspace_path(name: &str) -> std::path::PathBuf {
    let safe: String = name.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).collect();
    let dir = util::data_dir().join("workspaces");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(format!("{}.tsv", safe.trim().to_lowercase()))
}

pub fn workspace_names() -> Vec<String> {
    std::fs::read_dir(util::data_dir().join("workspaces"))
        .map(|d| {
            d.filter_map(|e| {
                let p = e.ok()?.path();
                let name = p.file_stem()?.to_string_lossy().into_owned();
                // the automatic snapshot for "undo" is not one of your layouts
                (!name.starts_with('_')).then_some(name)
            })
            .collect()
        })
        .unwrap_or_default()
}

pub struct Saved {
    pub path: String,
    pub app_id: String,
    pub title: String,
    pub monitor: usize,
    pub slot: Slot,
    pub maximized: bool,
}

pub fn load_workspace(name: &str) -> Option<Vec<Saved>> {
    let text = std::fs::read_to_string(workspace_path(name)).ok()?;
    Some(
        text.lines()
            .filter_map(|l| {
                let p: Vec<&str> = l.split('\t').collect();
                if p.len() < 9 {
                    return None;
                }
                let f = |i: usize| p[i].parse::<f32>().unwrap_or(0.0);
                Some(Saved {
                    path: p[0].into(),
                    app_id: p[1].into(),
                    title: p[2].into(),
                    monitor: p[3].parse().unwrap_or(0),
                    slot: Slot::new(f(4), f(5), f(6), f(7)),
                    maximized: p[8] == "1",
                })
            })
            .collect(),
    )
}
