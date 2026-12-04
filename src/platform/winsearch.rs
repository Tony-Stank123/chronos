//! Follows the search box of the Windows 11 Start menu and taskbar search, so Chronos can show
//! its own results beside it or take over from it.
//!
//! Nothing here patches or injects into Windows. A WinEvent hook says when the search window
//! comes to the front, and UI Automation (the accessibility interface screen readers use) reads
//! what has been typed. Reading happens on a short-lived thread, only while search is open.

use std::mem::ManuallyDrop;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VariantClear, VariantToStringAlloc};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, HWINEVENTHOOK, IUIAutomation, IUIAutomationElement, SetWinEventHook, TreeScope_Descendants, UIA_AutomationIdPropertyId,
    UIA_ValueValuePropertyId, UnhookWinEvent,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_RWIN, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, EVENT_SYSTEM_FOREGROUND, GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, HHOOK,
    IsWindowVisible, KBDLLHOOKSTRUCT, PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_KEYDOWN, WM_SYSKEYDOWN,
};
use windows::core::BSTR;

use crate::engine::{Bus, Msg};
use crate::platform::wm;

/// Posted to the launcher window: `wparam` is the window that came to the front,
/// `lparam` is 1 when it is Windows search.
pub const WM_FOREGROUND: u32 = 0x8000 + 20;
/// Posted to the launcher window while the side panel is up: `wparam` is the key pressed with Ctrl.
pub const WM_PANEL_KEY: u32 = 0x8000 + 21;

/// How Chronos works with Windows search, as stored in the settings file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// a Chronos panel beside Windows search
    Companion,
    /// Chronos opens instead, from the first letter typed
    Replace,
    Off,
}

impl Mode {
    pub fn parse(s: &str) -> Mode {
        match s.trim().to_ascii_lowercase().as_str() {
            "replace" => Mode::Replace,
            "off" | "false" | "no" => Mode::Off,
            _ => Mode::Companion,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Mode::Companion => "companion",
            Mode::Replace => "replace",
            Mode::Off => "off",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Mode::Companion => "Show alongside",
            Mode::Replace => "Replace",
            Mode::Off => "Off",
        }
    }
    pub fn next(self) -> Mode {
        match self {
            Mode::Companion => Mode::Replace,
            Mode::Replace => Mode::Off,
            Mode::Off => Mode::Companion,
        }
    }
}

static TARGET: AtomicIsize = AtomicIsize::new(0);
static EVENT_HOOK: AtomicIsize = AtomicIsize::new(0);
static KEY_HOOK: AtomicIsize = AtomicIsize::new(0);
/// Each time search opens a new session starts; readers of older sessions stop.
static SESSION: AtomicU64 = AtomicU64::new(0);

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn process_name(hwnd: HWND) -> String {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(handle);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\').next().unwrap_or("").to_ascii_lowercase()
    }
}

/// The window of Windows 11's Start menu search and taskbar search.
pub fn is_search(hwnd: HWND) -> bool {
    !hwnd.is_invalid() && class_of(hwnd) == "Windows.UI.Core.CoreWindow" && process_name(hwnd) == "searchhost.exe"
}

pub fn is_start_or_search(hwnd: HWND) -> bool {
    !hwnd.is_invalid()
        && class_of(hwnd) == "Windows.UI.Core.CoreWindow"
        && matches!(process_name(hwnd).as_str(), "searchhost.exe" | "startmenuexperiencehost.exe")
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, hwnd: HWND, id_object: i32, _: i32, _: u32, _: u32) {
    if id_object != 0 {
        return;
    }
    let target = TARGET.load(Ordering::Relaxed);
    if target != 0 {
        let search = is_search(hwnd) as isize;
        unsafe {
            let _ = PostMessageW(Some(wm::handle(target)), WM_FOREGROUND, WPARAM(hwnd.0 as usize), LPARAM(search));
        }
    }
}

/// Starts or stops watching for Windows search. Call on the launcher's own thread.
pub fn watch(launcher: HWND, on: bool) {
    TARGET.store(launcher.0 as isize, Ordering::Relaxed);
    let current = EVENT_HOOK.load(Ordering::Relaxed);
    unsafe {
        if on && current == 0 {
            let hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(on_foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            EVENT_HOOK.store(hook.0 as isize, Ordering::Relaxed);
        } else if !on && current != 0 {
            let _ = UnhookWinEvent(HWINEVENTHOOK(current as *mut _));
            EVENT_HOOK.store(0, Ordering::Relaxed);
            SESSION.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// A BSTR VARIANT for a UI Automation property condition.
fn string_variant(s: &str) -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        (*v.Anonymous.Anonymous).vt = VT_BSTR;
        (*v.Anonymous.Anonymous).Anonymous.bstrVal = ManuallyDrop::new(BSTR::from(s));
    }
    v
}

fn variant_text(mut v: VARIANT) -> Option<String> {
    unsafe {
        let text = VariantToStringAlloc(&v).ok().map(|p| {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const _));
            s
        });
        let _ = VariantClear(&mut v);
        text
    }
}

struct Reader {
    automation: IUIAutomation,
    window: HWND,
    box_: Option<IUIAutomationElement>,
}

impl Reader {
    fn new(window: HWND) -> Option<Reader> {
        let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()? };
        Some(Reader { automation, window, box_: None })
    }

    fn search_box(&mut self) -> Option<&IUIAutomationElement> {
        if self.box_.is_none() {
            unsafe {
                let root = self.automation.ElementFromHandle(self.window).ok()?;
                let mut id = string_variant("SearchTextBox");
                let condition = self.automation.CreatePropertyCondition(UIA_AutomationIdPropertyId, &id);
                let _ = VariantClear(&mut id);
                self.box_ = root.FindFirst(TreeScope_Descendants, &condition.ok()?).ok();
            }
        }
        self.box_.as_ref()
    }

    fn text(&mut self) -> Option<String> {
        let value = unsafe { self.search_box()?.GetCurrentPropertyValue(UIA_ValueValuePropertyId) };
        match value {
            Ok(v) => variant_text(v),
            Err(_) => {
                // the element went stale; find it again next time
                self.box_ = None;
                None
            }
        }
    }
}

fn frame_of(hwnd: HWND) -> (i32, i32, i32, i32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    (r.left, r.top, r.right, r.bottom)
}

/// Reads the search box until Windows search closes, sending `Msg::SearchText` when the
/// text or the window's position changes and `Msg::SearchClosed` at the end.
pub fn follow(window: HWND, bus: Bus) {
    let session = SESSION.fetch_add(1, Ordering::SeqCst) + 1;
    let raw = window.0 as isize;
    std::thread::spawn(move || {
        let window = wm::handle(raw);
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        if let Some(mut reader) = Reader::new(window) {
            let mut last: Option<(String, (i32, i32, i32, i32))> = None;
            let mut away = 0;
            while SESSION.load(Ordering::SeqCst) == session {
                let front = unsafe { GetForegroundWindow() };
                let open = unsafe { IsWindowVisible(window).as_bool() } && front == window;
                away = if open { 0 } else { away + 1 };
                // a moment away is often just a click on the Chronos panel
                if away > 2 {
                    break;
                }
                if open && let Some(text) = reader.text() {
                    let now = (text, frame_of(window));
                    if last.as_ref() != Some(&now) {
                        bus(Msg::SearchText { session, text: now.0.clone(), frame: now.1 });
                        last = Some(now);
                    }
                }
                std::thread::sleep(Duration::from_millis(70));
            }
        }
        bus(Msg::SearchClosed { session });
        unsafe {
            CoUninitialize();
        }
    });
}

/// Ends the current session, so its reader stops.
pub fn forget() {
    SESSION.fetch_add(1, Ordering::SeqCst);
}

pub fn current_session() -> u64 {
    SESSION.load(Ordering::SeqCst)
}

fn held(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000 != 0 }
}

/// Closes Windows search (and the Start menu behind it), returning what was typed in it last.
/// Keys are only ever sent while one of them is in front, and never while Ctrl or Windows is
/// held, which would turn Esc into a shortcut.
pub fn dismiss(window: HWND) -> Option<String> {
    let last = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let text = Reader::new(window).and_then(|mut r| r.text());
        CoUninitialize();
        text
    };
    let started = Instant::now();
    while (held(VK_CONTROL) || held(VK_LWIN) || held(VK_RWIN)) && started.elapsed() < Duration::from_millis(1500) {
        std::thread::sleep(Duration::from_millis(15));
    }
    for _ in 0..3 {
        let front = unsafe { GetForegroundWindow() };
        if front != window && !is_start_or_search(front) {
            break;
        }
        wm::tap_keys(&[VK_ESCAPE]);
        std::thread::sleep(Duration::from_millis(90));
    }
    last
}

static PANEL: AtomicBool = AtomicBool::new(false);
static HOLDING: AtomicBool = AtomicBool::new(false);
/// keys typed while Windows search hands over to Chronos: (virtual key, Shift held)
static HELD: Mutex<Vec<(u16, bool)>> = Mutex::new(Vec::new());

fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0xA0..=0xA5)
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let down = wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN;
        let injected = info.flags.0 & 0x10 != 0;
        if HOLDING.load(Ordering::Relaxed) && !injected && !is_modifier(info.vkCode) && !held(VK_CONTROL) {
            if down {
                HELD.lock().unwrap().push((info.vkCode as u16, held(VK_SHIFT)));
            }
            return LRESULT(1);
        }
        // 0x0D Enter, 0x26 Up, 0x28 Down
        if down
            && PANEL.load(Ordering::Relaxed)
            && matches!(info.vkCode, 0x0D | 0x26 | 0x28)
            && held(VK_CONTROL)
            && is_search(unsafe { GetForegroundWindow() })
        {
            let target = TARGET.load(Ordering::Relaxed);
            unsafe {
                let _ = PostMessageW(Some(wm::handle(target)), WM_PANEL_KEY, WPARAM(info.vkCode as usize), LPARAM(0));
            }
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// The keyboard hook is installed only while the side panel is up or a handover is under way.
fn sync_hook() {
    let want = PANEL.load(Ordering::Relaxed) || HOLDING.load(Ordering::Relaxed);
    let current = KEY_HOOK.load(Ordering::Relaxed);
    unsafe {
        if want && current == 0 {
            if let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) {
                KEY_HOOK.store(hook.0 as isize, Ordering::Relaxed);
            }
        } else if !want && current != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(current as *mut _));
            KEY_HOOK.store(0, Ordering::Relaxed);
        }
    }
}

/// Lets Ctrl+Up, Ctrl+Down and Ctrl+Enter reach the side panel while you type in Windows search.
pub fn panel_keys(on: bool) {
    PANEL.store(on, Ordering::Relaxed);
    sync_hook();
}

/// While Windows search closes and Chronos opens, keeps what you type from landing in another
/// app. Turning it off returns the keys caught, to be typed again into Chronos.
pub fn hold_typing(on: bool) -> Vec<(u16, bool)> {
    if on {
        HELD.lock().unwrap().clear();
    }
    HOLDING.store(on, Ordering::Relaxed);
    if on {
        sync_hook();
        return Vec::new();
    }
    // the hook belongs to the launcher's thread, so it is removed there
    let target = TARGET.load(Ordering::Relaxed);
    unsafe {
        let _ = PostMessageW(Some(wm::handle(target)), WM_PANEL_KEY, WPARAM(0), LPARAM(0));
    }
    std::mem::take(&mut *HELD.lock().unwrap())
}

/// Removes the keyboard hook when nothing needs it any more. Call on the launcher's thread.
pub fn tidy_hook() {
    sync_hook();
}

/// Types the caught keys into `window`, only if it is in front.
pub fn replay(window: HWND, keys: &[(u16, bool)]) {
    for &(vk, shift) in keys {
        if unsafe { GetForegroundWindow() } != window {
            return;
        }
        if shift {
            wm::tap_keys(&[VK_SHIFT, VIRTUAL_KEY(vk)]);
        } else {
            wm::tap_keys(&[VIRTUAL_KEY(vk)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_round_trip() {
        for m in [Mode::Companion, Mode::Replace, Mode::Off] {
            assert_eq!(Mode::parse(m.id()), m);
        }
        assert_eq!(Mode::parse(""), Mode::Companion);
        assert_eq!(Mode::Off.next(), Mode::Companion);
    }
}
