//! The resident process: hotkey, tray icon, the layered launcher window and its input.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::MonitorFromPoint;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::AddClipboardFormatListener;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{
    ILCreateFromPathW, ILFree, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, SHFILEOPSTRUCTW, SHFileOperationW, SHOpenFolderAndSelectItems, Shell_NotifyIconW,
    ShellExecuteExW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::commands::actions::{self, Run};
use crate::commands::nlp::{self, Place, Plan, Screen, Step, Target, Verb, WindowStep};
use crate::engine::{Bus, Engine, Msg};
use crate::platform::apps::shell_open;
use crate::platform::winsearch::{self, Mode};
use crate::search::{self, Action, Item, ItemKind, Pref, Scope};
use crate::{config, platform::hotkey, platform::install, platform::wm, store, util};

use super::gfx::{Fonts, Surface};
use super::icons::Icons;
use super::paint;
use super::theme;
use super::view::*;

pub const WM_MESSAGES: u32 = WM_APP + 1;
pub const WM_TOGGLE: u32 = WM_APP + 2;
pub const WM_SHOWUP: u32 = WM_APP + 3;
pub const WM_QUITAPP: u32 = WM_APP + 4;
const WM_TRAY: u32 = WM_APP + 5;
const WM_SETTINGS: u32 = WM_APP + 6;
/// the launch shortcut, seen by the backup keyboard watcher
const WM_BACKUP_KEY: u32 = WM_APP + 8;
/// the launcher was shown but Windows didn't give it the keyboard
const WM_FOCUS_CHECK: u32 = WM_APP + 9;
const WM_MOUSELEAVE_: u32 = 0x02A3;

const T_FRAME: usize = 1;
const T_TRIM: usize = 2;
const T_UPKEEP: usize = 3;
/// follows the focused window while a pinned launcher sits in the background
const T_FOCUS: usize = 4;
/// waits briefly for the real shortcut before trusting the backup watcher
const T_BACKUP: usize = 5;

const BLINK_MS: u32 = 530;
const MAIN_HOTKEY: i32 = 1;
const PROBE_HOTKEY: i32 = 2;
const CUSTOM_HOTKEYS: i32 = 100;

/// A mouse button held down on the panel: either a click or the start of a drag.
struct Press {
    cursor: POINT,
    origin: (i32, i32),
    at: (f32, f32),
    dragging: bool,
}

enum CaptureFor {
    Launch,
    Target(String),
}

pub fn class_name() -> Vec<u16> {
    util::wide(if util::is_sandbox() { "ChronosLauncherSandbox" } else { "ChronosLauncher" })
}

/// Work that sends messages synchronously, so it must run while the state is not borrowed.
enum Task {
    Reveal,
    Conceal,
    TrayMenu,
    Properties(String),
    Destroy,
}

struct Win {
    hwnd: HWND,
    engine: Arc<Engine>,
    bus: Bus,
    inbox: Receiver<Msg>,
    view: View,
    icons: Icons,
    fonts: Fonts,
    surface: Option<Surface>,
    searches: Sender<(String, Scope, u64)>,
    visible: bool,
    closing_at: Option<f32>,
    hide_at: Option<f32>,
    frame_ms: u32,
    need_full: bool,
    last_frame: Instant,
    last_input: Instant,
    hidden_since: Instant,
    pos: (i32, i32),
    monitor: usize,
    pending_enter: bool,
    surrogate: u16,
    mouse: (i32, i32),
    taskbar_created: u32,
    apps_refreshed: Instant,
    indexed_at: Instant,
    welcome: bool,
    focused: bool,
    press: Option<Press>,
    header_click: Option<Instant>,
    /// where the user left the window, as a fraction of the free space on screen
    placement: Option<(f32, f32)>,
    /// targets of the global shortcuts, indexed by hotkey id
    custom: Vec<String>,
    capturing: Option<CaptureFor>,
    combo: Option<String>,
    /// when the launch shortcut last arrived the normal way
    last_hotkey: Instant,
    /// when the backup watcher last opened or closed the launcher
    last_backup: Instant,
    /// how many times the launcher has asked for the keyboard since it was shown
    focus_tries: u32,
    side: Side,
    /// results for what is typed in Windows search
    side_view: View,
}

/// What to do once Windows search has closed.
enum After {
    Open(Box<Item>),
    Takeover(String),
}

/// The panel shown beside Windows search.
struct Side {
    hwnd: HWND,
    surface: Option<Surface>,
    mode: Mode,
    /// the reader session being shown, 0 for none
    session: u64,
    search: HWND,
    text: String,
    frame: (i32, i32, i32, i32),
    shown: bool,
    pos: (i32, i32),
    hits: Vec<(usize, super::gfx::R)>,
    after: Option<After>,
}

thread_local! {
    static STATE: RefCell<Option<Win>> = const { RefCell::new(None) };
}

fn try_register(hwnd: HWND, id: i32, combo: &str) -> bool {
    hotkey::parse(combo).is_some_and(|(mods, key)| unsafe { RegisterHotKey(Some(hwnd), id, mods, key) }.is_ok())
}

fn unregister(hwnd: HWND, id: i32) {
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), id);
    }
}

/// Registers the configured shortcut, falling back when another app already owns it.
/// Returns the combination that was registered.
fn register_launch_key(hwnd: HWND, wanted: &str) -> Option<String> {
    [wanted, "alt+space", "ctrl+alt+space", "ctrl+shift+space", "win+shift+space"]
        .into_iter()
        .find(|c| try_register(hwnd, MAIN_HOTKEY, c))
        .map(str::to_string)
}

fn placement_file() -> std::path::PathBuf {
    util::data_dir().join("window.txt")
}

fn load_placement() -> Option<(f32, f32)> {
    let text = std::fs::read_to_string(placement_file()).ok()?;
    let mut it = text.split_whitespace().filter_map(|v| v.parse::<f32>().ok());
    Some((it.next()?.clamp(0.0, 1.0), it.next()?.clamp(0.0, 1.0)))
}

/// The range the top-left corner may take so the panel (not its shadow) stays on screen.
fn travel(work: RECT, w: i32, h: i32, margin: i32) -> (i32, i32, i32, i32) {
    let (min_x, min_y) = (work.left - margin, work.top - margin);
    (min_x, min_y, (work.right - w + margin).max(min_x), (work.bottom - h + margin).max(min_y))
}

fn position(placement: Option<(f32, f32)>, work: RECT, w: i32, h: i32, margin: i32) -> (i32, i32) {
    let (x0, y0, x1, y1) = travel(work, w, h, margin);
    match placement {
        Some((fx, fy)) => (x0 + (fx * (x1 - x0) as f32).round() as i32, y0 + (fy * (y1 - y0) as f32).round() as i32),
        None => {
            let (ww, wh) = (work.right - work.left, work.bottom - work.top);
            (work.left + (ww - w) / 2, work.top + ((wh - h) as f32 * 0.34) as i32)
        }
    }
}

fn copy_into(dst: &mut [u16], s: &str) {
    let n = dst.len() - 1;
    let mut i = 0;
    for u in s.encode_utf16().take(n) {
        dst[i] = u;
        i += 1;
    }
    dst[i] = 0;
}

fn tray(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

fn tray_tip(hwnd: HWND, hotkey: &str) {
    let mut n = tray(hwnd);
    n.uFlags = NIF_TIP;
    copy_into(&mut n.szTip, &format!("Chronos  ({hotkey})"));
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
    }
}

fn add_tray(hwnd: HWND, hotkey: &str) {
    unsafe {
        let module = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        let icon = LoadImageW(
            Some(module),
            PCWSTR(std::ptr::without_provenance(1)),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        )
        .map(|h| HICON(h.0))
        .or_else(|_| LoadIconW(None, IDI_APPLICATION))
        .unwrap_or_default();
        let mut n = tray(hwnd);
        n.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        n.uCallbackMessage = WM_TRAY;
        n.hIcon = icon;
        copy_into(&mut n.szTip, &format!("Chronos  ({hotkey})"));
        let _ = Shell_NotifyIconW(NIM_ADD, &n);
    }
}

fn balloon(hwnd: HWND, title: &str, body: &str) {
    let mut n = tray(hwnd);
    n.uFlags = NIF_INFO;
    n.dwInfoFlags = NIIF_INFO;
    copy_into(&mut n.szInfoTitle, title);
    copy_into(&mut n.szInfo, body);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
    }
}

fn key_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

/// Runs blocking shell work away from the UI thread.
fn background(delay: u64, f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        std::thread::sleep(Duration::from_millis(delay));
        f();
        // some shell handlers finish asynchronously on the calling thread
        std::thread::sleep(Duration::from_millis(1500));
    });
}

fn reveal(path: String) {
    background(60, move || unsafe {
        let w = util::wide(&path);
        let id = ILCreateFromPathW(util::pcw(&w));
        if !id.is_null() {
            let _ = SHOpenFolderAndSelectItems(id, None, 0);
            ILFree(Some(id));
        }
    });
}

fn recycle(path: &str) -> bool {
    let mut from = util::wide(path);
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: 3, // FO_DELETE
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: 0x40 | 0x10 | 0x400, // allow undo, no confirmation, no error UI
        ..Default::default()
    };
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}

impl Win {
    fn invalidate(&mut self) {
        self.need_full = true;
        self.animate(15);
    }

    fn animate(&mut self, ms: u32) {
        if self.visible && self.frame_ms != ms {
            if self.frame_ms == 0 {
                self.last_frame = Instant::now();
            }
            self.frame_ms = ms;
            unsafe {
                SetTimer(Some(self.hwnd), T_FRAME, ms, None);
            }
        }
    }

    fn requery(&mut self) {
        let generation = self.engine.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.view.generation = generation;
        self.view.searching = true;
        self.view.armed = false;
        self.view.menu = None;
        let _ = self.searches.send((self.view.input.clone(), self.view.scope, generation));
        self.invalidate();
    }

    fn edited(&mut self) {
        self.pending_enter = false;
        self.requery();
    }

    fn margin_px(&self) -> i32 {
        self.surface.as_ref().map(|s| (MARGIN * s.scale).round() as i32).unwrap_or(MARGIN as i32)
    }

    fn apply_appearance(&mut self) {
        let cfg = self.engine.config.read().unwrap().clone();
        self.view.accent = theme::accent(&cfg.accent);
        self.view.animate = cfg.animations && theme::system_allows_motion();
        self.view.pinned = cfg.keep_open;
    }

    fn show(&mut self, tasks: &mut Vec<Task>) {
        self.side_hide();
        if self.visible && self.closing_at.is_none() {
            self.focused = true;
            self.invalidate();
            tasks.push(Task::Reveal);
            return;
        }
        unsafe {
            let front = GetForegroundWindow();
            if front != self.hwnd && !front.is_invalid() {
                self.engine.previous.store(front.0 as u64, Ordering::SeqCst);
            }
        }
        self.monitor = wm::cursor_monitor();
        let monitors = wm::monitors();
        let Some(m) = monitors.get(self.monitor).or(monitors.first()) else { return };
        let (ww, wh) = ((m.work.right - m.work.left) as f32, (m.work.bottom - m.work.top) as f32);
        let mut dpi = (96u32, 96u32);
        unsafe {
            let handle = MonitorFromPoint(POINT { x: m.work.left + 5, y: m.work.top + 5 }, Default::default());
            let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
        }
        let scale = (dpi.0 as f32 / 96.0).min(ww / CANVAS_W).min(wh / CANVAS_H);
        if self.surface.as_ref().is_none_or(|s| (s.scale - scale).abs() > 0.001) {
            self.surface = Surface::new(CANVAS_W, CANVAS_H, scale).map_err(|e| util::log(&format!("surface: {e}"))).ok();
        }
        let margin = self.margin_px();
        let Some(s) = &self.surface else { return };
        self.pos = position(self.placement, m.work, s.w, s.h, margin);
        self.view.screen = (ww, wh);
        // settings is somewhere you visit, not somewhere you should land next time
        if self.hidden_since.elapsed() > Duration::from_secs(60) || self.view.scope == Scope::Settings {
            self.view.set_input("");
            self.view.scope = Scope::All;
            self.view.items.clear();
            self.view.rows.clear();
            self.view.preview.snap(0.0);
            self.view.tile_key.clear();
            self.view.tiles.clear();
        } else {
            self.view.select_all();
        }
        self.visible = true;
        self.focused = true;
        self.focus_tries = 0;
        self.closing_at = None;
        self.hide_at = None;
        self.apply_appearance();
        self.view.open_at = self.view.time;
        self.view.caret_on = true;
        self.view.tab_rects.clear();
        self.view.hover = None;
        self.view.hover_tab = None;
        self.view.status = self.engine.status_text();
        self.view.indexing = self.engine.indexing.load(Ordering::Relaxed);
        self.last_input = Instant::now();
        self.frame_ms = 0;
        if self.welcome {
            self.welcome = false;
            self.view.flash(format!("Press {} to open Chronos from anywhere", self.view.hotkey));
        }
        if self.apps_refreshed.elapsed() > Duration::from_secs(300) {
            self.apps_refreshed = Instant::now();
            self.engine.refresh_apps(self.bus.clone());
        }
        self.requery();
        self.frame();
        tasks.push(Task::Reveal);
    }

    fn hide(&mut self) {
        if self.visible && self.closing_at.is_none() {
            if self.capturing.is_some() {
                self.end_capture();
            }
            self.closing_at = Some(self.view.time);
            self.view.menu = None;
            self.pending_enter = false;
            self.invalidate();
        }
    }

    fn finish_hide(&mut self, tasks: &mut Vec<Task>) {
        self.visible = false;
        self.closing_at = None;
        self.hide_at = None;
        self.press = None;
        self.hidden_since = Instant::now();
        self.frame_ms = 0;
        self.surface = None;
        self.icons.shrink();
        self.view.toast = None;
        self.view.armed = false;
        // stop any search still running
        self.engine.generation.fetch_add(1, Ordering::SeqCst);
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_FRAME);
            let _ = KillTimer(Some(self.hwnd), T_FOCUS);
            SetTimer(Some(self.hwnd), T_TRIM, 900, None);
        }
        tasks.push(Task::Conceal);
    }

    fn frame(&mut self) {
        if !self.visible {
            return;
        }
        let dt = self.last_frame.elapsed().as_secs_f32().min(0.05);
        // a wake-up from the slow timer with nothing else to do is a caret blink
        let blink_wake = self.frame_ms == BLINK_MS && !self.need_full;
        self.last_frame = Instant::now();
        let moving = self.view.tick(dt);
        let idle = self.last_input.elapsed() > Duration::from_secs(14);
        let blink_only = blink_wake && !moving && self.closing_at.is_none();
        self.view.caret_on = if !self.focused {
            false
        } else if blink_only && !idle {
            !self.view.caret_on
        } else {
            true
        };
        self.need_full = false;
        let mut alpha = if self.view.animate { ease_out((self.view.time - self.view.open_at) / 0.12) } else { 1.0 };
        if let Some(at) = self.closing_at {
            alpha = if self.view.animate { 1.0 - ((self.view.time - at) / 0.09).clamp(0.0, 1.0) } else { 0.0 };
        }
        let (view, icons, fonts) = (&mut self.view, &mut self.icons, &self.fonts);
        if let Some(s) = &mut self.surface {
            if !s.draw(fonts, |c| paint::paint(c, view, icons, !blink_only)) {
                self.surface = None;
                return;
            }
            s.present(self.hwnd, self.pos.0, self.pos.1, alpha);
        }
        if moving || self.closing_at.is_some() || self.hide_at.is_some() {
            self.animate(15);
        } else if self.focused && !idle {
            self.animate(BLINK_MS);
        } else {
            // nothing left to animate: stop waking up entirely
            self.frame_ms = 0;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_FRAME);
            }
        }
    }

    // ------------------------------------------------------------ settings

    fn register_all(&mut self) {
        let cfg = self.engine.config.read().unwrap().clone();
        unregister(self.hwnd, MAIN_HOTKEY);
        for i in 0..self.custom.len() {
            unregister(self.hwnd, CUSTOM_HOTKEYS + i as i32);
        }
        let main = register_launch_key(self.hwnd, &cfg.hotkey);
        hotkey::backup(self.hwnd.0 as isize, WM_BACKUP_KEY, main.as_deref());
        self.view.hotkey = main.map(|c| hotkey::pretty(&c)).unwrap_or_else(|| "tray icon".into());
        self.custom = cfg
            .hotkeys
            .iter()
            .enumerate()
            .map(|(i, (combo, target))| {
                if !try_register(self.hwnd, CUSTOM_HOTKEYS + i as i32, combo) {
                    util::log(&format!("shortcut {combo} is not available"));
                }
                target.clone()
            })
            .collect();
        tray_tip(self.hwnd, &self.view.hotkey);
    }

    fn reload(&mut self) {
        let cfg = config::load();
        if !cfg.clipboard_history {
            self.engine.clips.lock().unwrap().clear();
        }
        *self.engine.config.write().unwrap() = cfg;
        self.apply_appearance();
        self.register_all();
        self.sync_search_mode();
    }

    /// Reload and refresh the list, keeping `key` selected.
    fn changed(&mut self, key: &str) {
        self.reload();
        self.view.keep_key = Some(key.to_string());
        self.requery();
    }

    fn set_flag(&mut self, name: &str, on: bool) {
        config::set("general", name, Some(if on { "true" } else { "false" }));
    }

    fn toggle_keep_open(&mut self) {
        let on = !self.view.pinned;
        self.set_flag("keep_open", on);
        self.reload();
        self.view.flash(if on { "Stays open until you press Esc" } else { "Closes when you click elsewhere" });
        self.invalidate();
    }

    fn reset_position(&mut self) {
        self.placement = None;
        let _ = std::fs::remove_file(placement_file());
        let monitors = wm::monitors();
        if let (Some(m), Some(s)) = (monitors.get(self.monitor).or(monitors.first()), &self.surface) {
            self.pos = position(None, m.work, s.w, s.h, self.margin_px());
        }
        self.view.flash("Window centred");
        self.invalidate();
    }

    fn save_position(&mut self) {
        let margin = self.margin_px();
        let Some(s) = &self.surface else { return };
        let (w, h) = (s.w, s.h);
        let centre = (self.pos.0 + w / 2, self.pos.1 + h / 2);
        let monitors = wm::monitors();
        let at = monitors
            .iter()
            .position(|m| centre.0 >= m.work.left && centre.0 < m.work.right && centre.1 >= m.work.top && centre.1 < m.work.bottom)
            .unwrap_or(self.monitor.min(monitors.len().saturating_sub(1)));
        let Some(m) = monitors.get(at) else { return };
        self.monitor = at;
        self.view.screen = ((m.work.right - m.work.left) as f32, (m.work.bottom - m.work.top) as f32);
        let (x0, y0, x1, y1) = travel(m.work, w, h, margin);
        self.pos = (self.pos.0.clamp(x0, x1), self.pos.1.clamp(y0, y1));
        let fraction = |v: i32, lo: i32, hi: i32| if hi > lo { (v - lo) as f32 / (hi - lo) as f32 } else { 0.5 };
        let f = (fraction(self.pos.0, x0, x1), fraction(self.pos.1, y0, y1));
        self.placement = Some(f);
        let _ = std::fs::write(placement_file(), format!("{:.4} {:.4}", f.0, f.1));
    }

    fn start_capture(&mut self, what: CaptureFor, name: &str) {
        let cfg = self.engine.config.read().unwrap().clone();
        let (title, current, removable) = match &what {
            CaptureFor::Launch => ("Shortcut to open Chronos".to_string(), hotkey::pretty(&cfg.hotkey), false),
            CaptureFor::Target(t) => {
                let current = cfg.hotkeys.iter().find(|(_, x)| x.eq_ignore_ascii_case(t)).map(|(c, _)| hotkey::pretty(c));
                let short: String = name.chars().take(36).collect();
                (format!("Shortcut for {short}"), current.clone().unwrap_or_default(), current.is_some())
            }
        };
        // release our own shortcuts so pressing them reaches this window
        unregister(self.hwnd, MAIN_HOTKEY);
        for i in 0..self.custom.len() {
            unregister(self.hwnd, CUSTOM_HOTKEYS + i as i32);
        }
        self.combo = None;
        self.capturing = Some(what);
        self.view.menu = None;
        self.view.capture = Some(Capture { title, keys: current, note: "Hold Ctrl, Alt or Win and press another key".into(), removable });
        self.invalidate();
    }

    fn end_capture(&mut self) {
        self.capturing = None;
        self.combo = None;
        self.view.capture = None;
        self.register_all();
        self.invalidate();
    }

    /// Why a combination can't be assigned, if it can't.
    fn taken(&self, combo: &str) -> Option<String> {
        let cfg = self.engine.config.read().unwrap().clone();
        let target = match &self.capturing {
            Some(CaptureFor::Target(t)) => Some(t.clone()),
            _ => None,
        };
        if target.is_some() && hotkey::same(combo, &cfg.hotkey) {
            return Some("That already opens Chronos".into());
        }
        if cfg.hotkeys.iter().any(|(c, t)| hotkey::same(c, combo) && target.as_deref() != Some(t.as_str())) {
            return Some("You already use that for another shortcut".into());
        }
        if !try_register(self.hwnd, PROBE_HOTKEY, combo) {
            return Some("Windows or another app is using that".into());
        }
        unregister(self.hwnd, PROBE_HOTKEY);
        None
    }

    fn capture_key(&mut self, vk: VIRTUAL_KEY) {
        if matches!(
            vk,
            VK_CONTROL | VK_SHIFT | VK_MENU | VK_LWIN | VK_RWIN | VK_LCONTROL | VK_RCONTROL | VK_LSHIFT | VK_RSHIFT | VK_LMENU | VK_RMENU
        ) {
            return;
        }
        let (ctrl, alt, shift) = (key_down(VK_CONTROL), key_down(VK_MENU), key_down(VK_SHIFT));
        let win = key_down(VK_LWIN) || key_down(VK_RWIN);
        let bare = !(ctrl || alt || shift || win);
        if bare && vk == VK_ESCAPE {
            self.end_capture();
            return;
        }
        if bare && vk == VK_BACK && self.view.capture.as_ref().is_some_and(|c| c.removable) {
            if let Some(CaptureFor::Target(t)) = self.capturing.take() {
                self.remove_shortcut(&t);
                self.end_capture();
                self.view.flash("Shortcut removed");
                self.requery();
            }
            return;
        }
        if bare && vk == VK_RETURN {
            if let Some(combo) = self.combo.take() {
                let key = self.view.selected_item().map(|i| i.key.clone()).unwrap_or_default();
                match self.capturing.take() {
                    Some(CaptureFor::Launch) => config::set("general", "hotkey", Some(&combo)),
                    Some(CaptureFor::Target(t)) => {
                        self.remove_shortcut(&t);
                        config::set("hotkeys", &combo, Some(&t));
                    }
                    None => {}
                }
                self.view.capture = None;
                self.changed(&key);
                self.view.flash(format!("Shortcut saved: {}", hotkey::pretty(&combo)));
            }
            return;
        }
        let (combo, keys, note) = match hotkey::compose(ctrl, alt, shift, win, vk.0 as u32) {
            Ok(c) => match self.taken(&c) {
                Some(why) => (None, hotkey::pretty(&c), why),
                None => (Some(c.clone()), hotkey::pretty(&c), "Press Enter to save, or try another combination".to_string()),
            },
            Err(why) => (None, String::new(), why.to_string()),
        };
        self.combo = combo;
        if let Some(c) = &mut self.view.capture {
            c.keys = keys;
            c.note = note;
        }
        self.invalidate();
    }

    fn remove_shortcut(&mut self, target: &str) {
        for (combo, t) in &config::load().hotkeys {
            if t.eq_ignore_ascii_case(target) {
                config::set("hotkeys", combo, None);
            }
        }
        *self.engine.config.write().unwrap() = config::load();
    }

    /// A global shortcut for an app, file or command was pressed.
    fn run_shortcut(&mut self, index: usize, tasks: &mut Vec<Task>) {
        let Some(target) = self.custom.get(index).cloned() else { return };
        unsafe {
            let front = GetForegroundWindow();
            if front != self.hwnd && !front.is_invalid() {
                self.engine.previous.store(front.0 as u64, Ordering::SeqCst);
            }
        }
        self.monitor = wm::cursor_monitor();
        if let Some(id) = target.strip_prefix("app:") {
            match self.engine.apps().iter().find(|a| a.id == id) {
                Some(a) => {
                    let plan = open_plan(Target::App(a.clone()), Place::Keep, false);
                    self.launch_plan(plan, 0);
                }
                None => balloon(self.hwnd, "Shortcut can't run", "That app is no longer installed."),
            }
        } else if let Some(path) = target.strip_prefix("path:") {
            unsafe {
                let _ = AllowSetForegroundWindow(u32::MAX);
            }
            let path = path.to_string();
            background(0, move || {
                shell_open(&path, None);
            });
        } else {
            match self.engine.parse(&target) {
                Some(plan) if !plan.needs_confirm() => self.launch_plan(plan, 0),
                _ => {
                    // let the user see and confirm it
                    self.show(tasks);
                    self.view.set_input(&target);
                    self.view.scope = Scope::All;
                    self.edited();
                }
            }
        }
    }

    fn pref(&mut self, pref: Pref, item: &Item, tasks: &mut Vec<Task>) {
        let cfg = self.engine.config.read().unwrap().clone();
        match pref {
            Pref::LaunchKey => return self.start_capture(CaptureFor::Launch, ""),
            Pref::EditShortcut(t) => return self.start_capture(CaptureFor::Target(t), &item.title),
            Pref::Startup => {
                if !actions::set_startup(!actions::startup_enabled()) {
                    self.view.flash("Windows didn't allow that");
                }
            }
            Pref::KeepOpen => self.toggle_keep_open(),
            Pref::Accent => config::set("general", "accent", Some(theme::next_accent(&cfg.accent))),
            Pref::WindowsSearch => config::set("general", "windows_search", Some(winsearch::Mode::parse(&cfg.windows_search).next().id())),
            Pref::Animations => self.set_flag("animations", !cfg.animations),
            Pref::ContentSearch => self.set_flag("content_search", !cfg.content_search),
            Pref::ClipboardHistory => self.set_flag("clipboard_history", !cfg.clipboard_history),
            Pref::ResetPosition => self.reset_position(),
            Pref::DesktopShortcut => match install::desktop_shortcut() {
                Ok(()) => self.view.flash("Shortcut added to your desktop"),
                Err(e) => self.view.flash(e),
            },
            Pref::Install => match install::install() {
                Ok(()) if install::running_installed() => self.view.flash("Chronos is installed"),
                Ok(()) => match std::process::Command::new(install::exe()).arg("--relaunch").spawn() {
                    Ok(_) => tasks.push(Task::Destroy),
                    Err(e) => self.view.flash(format!("Installed, but couldn't restart: {e}")),
                },
                Err(e) => self.view.flash(e),
            },
            Pref::Reindex => {
                (self.bus)(Msg::Reindex);
                self.view.flash("Rebuilding the index");
            }
            Pref::ConfigFile => {
                let path = config::path();
                unsafe {
                    let _ = AllowSetForegroundWindow(u32::MAX);
                }
                background(20, move || {
                    shell_open("notepad.exe", Some(&format!("\"{}\"", path.display())));
                });
                return self.hide();
            }
            Pref::Help => {
                self.view.scope = Scope::All;
                self.view.set_input("?");
                return self.edited();
            }
            Pref::Quit => return tasks.push(Task::Destroy),
            Pref::SaveSnippet { name, text } => {
                config::set("snippets", &name, Some(&text));
                *self.engine.held.lock().unwrap() = None;
                self.reload();
                self.view.set_input(&name);
                self.view.flash(format!("Saved. Type \u{201c}{name}\u{201d} to paste it"));
                return self.edited();
            }
        }
        self.changed(&item.key);
    }

    fn run_context(&self) -> Run {
        Run {
            engine: self.engine.clone(),
            bus: self.bus.clone(),
            previous: self.engine.previous.load(Ordering::SeqCst) as isize,
            monitor: self.monitor,
        }
    }

    fn remember(&self, item: &Item) {
        if item.pinnable() || item.key.starts_with("s:") {
            self.engine.history.lock().unwrap().record(&self.view.input, &item.key);
        }
    }

    fn launch_plan(&mut self, plan: Plan, delay: u64) {
        unsafe {
            let _ = AllowSetForegroundWindow(u32::MAX);
        }
        actions::spawn(self.run_context(), plan, Duration::from_millis(delay));
    }

    fn activate(&mut self, tasks: &mut Vec<Task>) {
        let Some(item) = self.view.selected_item().cloned() else { return };
        match &item.action {
            Action::Run(plan) => {
                if plan.needs_confirm() && !self.view.armed {
                    self.view.armed = true;
                    self.invalidate();
                    return;
                }
                self.remember(&item);
                self.view.armed = false;
                let stays_open = matches!(
                    plan.steps.as_slice(),
                    [Step::Sys(nlp::Sys::VolumeStep(_) | nlp::Sys::BrightnessStep(_) | nlp::Sys::NextTrack)]
                );
                if stays_open {
                    // handy to repeat, so keep the launcher up
                    self.view.flash(plan.title());
                    self.launch_plan(plan.clone(), 0);
                    self.invalidate();
                } else {
                    self.launch_plan(plan.clone(), 130);
                    self.hide();
                }
            }
            Action::OpenApp(app) => {
                self.remember(&item);
                self.launch_plan(open_plan(Target::App(app.clone()), Place::Keep, false), 40);
                self.hide();
            }
            Action::OpenPath { path, .. } => {
                if !std::path::Path::new(path).exists() {
                    self.view.flash("That file no longer exists");
                    self.requery();
                    return;
                }
                self.remember(&item);
                unsafe {
                    let _ = AllowSetForegroundWindow(u32::MAX);
                }
                let path = path.clone();
                background(20, move || {
                    shell_open(&path, None);
                });
                self.hide();
            }
            Action::Url(url) => {
                self.remember(&item);
                unsafe {
                    let _ = AllowSetForegroundWindow(u32::MAX);
                }
                let url = url.clone();
                background(20, move || {
                    shell_open(&url, None);
                });
                self.hide();
            }
            Action::Copy(text) => {
                store::write_clipboard(self.hwnd, text);
                self.view.flash("Copied to the clipboard");
                self.hide_at = Some(self.view.time + 0.7);
                self.invalidate();
            }
            Action::Paste(text) => {
                store::write_clipboard(self.hwnd, text);
                let previous = self.engine.previous.load(Ordering::SeqCst) as isize;
                self.hide();
                background(220, move || {
                    if wm::focus(previous) {
                        std::thread::sleep(Duration::from_millis(90));
                        wm::tap_keys(&[VK_CONTROL, VK_V]);
                    }
                });
            }
            Action::Fill(text) => {
                self.view.set_input(text);
                self.view.scope = Scope::All;
                self.edited();
            }
            Action::Go(scope) => {
                self.view.set_input("");
                self.view.scope = *scope;
                self.edited();
            }
            Action::Pref(p) => self.pref(p.clone(), &item, tasks),
            Action::SwitchWindow(h) => {
                let h = *h;
                unsafe {
                    let _ = AllowSetForegroundWindow(u32::MAX);
                }
                self.hide();
                background(60, move || {
                    wm::focus(h);
                });
            }
            Action::Nothing => {}
        }
    }

    fn open_menu(&mut self) {
        let Some(item) = self.view.selected_item() else { return };
        let pinned = self.engine.pins.lock().unwrap().contains(&item.key);
        let entries = menu_for(item, pinned);
        if entries.is_empty() {
            return;
        }
        let mut open = Spring::at(0.0);
        open.to = 1.0;
        self.view.menu = Some(Menu { entries, selected: 0, open, confirm: false });
        self.invalidate();
    }

    fn snap(&mut self, op: Op) {
        let Some(item) = self.view.selected_item().cloned() else { return };
        let place = match op {
            Op::SnapLeft => Place::At(nlp::LEFT),
            Op::SnapRight => Place::At(nlp::RIGHT),
            Op::SnapMax => Place::Max,
            _ => Place::Keep,
        };
        let target = match &item.action {
            Action::OpenApp(a) => Target::App(a.clone()),
            Action::OpenPath { path, dir } => {
                let name = item.title.clone();
                if *dir { Target::Folder { name, path: path.clone() } } else { Target::File { name, path: path.clone() } }
            }
            Action::SwitchWindow(h) => {
                let (h, monitor) = (*h, self.monitor);
                self.hide();
                background(150, move || {
                    match place {
                        Place::At(s) => {
                            wm::place(h, s, monitor);
                        }
                        Place::Max => wm::show(h, SW_MAXIMIZE),
                        _ => {}
                    }
                    wm::focus(h);
                });
                return;
            }
            _ => return,
        };
        self.remember(&item);
        self.launch_plan(open_plan(target, place, op == Op::NewWindow), 140);
        self.hide();
    }

    fn operate(&mut self, op: Op, confirmed: bool, tasks: &mut Vec<Task>) {
        let Some(item) = self.view.selected_item().cloned() else { return };
        if matches!(op, Op::Delete | Op::Kill) && !confirmed {
            if let Some(m) = &mut self.view.menu {
                m.confirm = true;
            }
            self.invalidate();
            return;
        }
        self.view.menu = None;
        let path = search::path_of(&item);
        match op {
            Op::Open => self.activate(tasks),
            Op::Reveal => {
                if let Some(p) = path {
                    reveal(p);
                    self.hide();
                }
            }
            Op::CopyPath | Op::CopyName | Op::CopyText | Op::CopyFile => {
                let ok = match (op, &item.action) {
                    (Op::CopyPath, _) => path.is_some_and(|p| store::write_clipboard(self.hwnd, &p)),
                    (Op::CopyFile, _) => path.is_some_and(|p| store::copy_file(self.hwnd, &p)),
                    (Op::CopyText, Action::Paste(t) | Action::Copy(t) | Action::Url(t)) => store::write_clipboard(self.hwnd, t),
                    _ => store::write_clipboard(self.hwnd, &item.title),
                };
                self.view.flash(if ok { "Copied to the clipboard" } else { "Couldn't copy" });
            }
            Op::OpenWith => {
                if let Some(p) = path {
                    background(40, move || {
                        shell_open("rundll32.exe", Some(&format!("shell32.dll,OpenAs_RunDLL {p}")));
                    });
                    self.hide();
                }
            }
            Op::Terminal => {
                if let Some(p) = path {
                    let dir = if std::path::Path::new(&p).is_dir() { p } else { p.rsplit_once('\\').map(|x| x.0.to_string()).unwrap_or(p) };
                    background(40, move || {
                        let dir = dir.trim_end_matches('\\').to_string();
                        if !shell_open("wt.exe", Some(&format!("-d \"{dir}\\.\""))) {
                            let quoted = dir.replace('\'', "''");
                            shell_open("powershell.exe", Some(&format!("-NoExit -Command Set-Location -LiteralPath '{quoted}'")));
                        }
                    });
                    self.hide();
                }
            }
            Op::SnapLeft | Op::SnapRight | Op::SnapMax | Op::NewWindow => self.snap(op),
            Op::Admin => {
                if let Action::OpenApp(a) = &item.action {
                    let target =
                        if std::path::Path::new(&a.target).exists() { a.target.clone() } else { format!("shell:AppsFolder\\{}", a.id) };
                    self.hide();
                    background(60, move || unsafe {
                        let t = util::wide(&target);
                        ShellExecuteW(None, w!("runas"), util::pcw(&t), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
                    });
                }
            }
            Op::Delete => {
                if let Some(p) = path {
                    let bus = self.bus.clone();
                    background(10, move || {
                        let ok = recycle(&p);
                        bus(Msg::Notify { title: if ok { "Moved to Recycle Bin".into() } else { "Couldn't delete".into() }, body: p });
                        bus(Msg::IndexChanged);
                    });
                }
            }
            Op::Properties => {
                if let Some(p) = path {
                    self.hide();
                    tasks.push(Task::Properties(p));
                }
            }
            Op::Kill => {
                if let Action::OpenApp(a) = &item.action {
                    let step = WindowStep {
                        verb: Verb::Kill,
                        target: Target::App(a.clone()),
                        place: Place::Keep,
                        screen: Screen::Current,
                        new_window: false,
                        private: false,
                        argument: None,
                    };
                    self.launch_plan(Plan { steps: vec![Step::Window(step)] }, 0);
                    self.view.flash(format!("Quitting {}", a.name));
                }
            }
            Op::Close | Op::Minimize => {
                if let Action::SwitchWindow(h) = item.action {
                    if op == Op::Close {
                        wm::close(h);
                    } else {
                        wm::show(h, SW_MINIMIZE);
                    }
                    self.hide();
                }
            }
            Op::RemoveClip => {
                if let Action::Paste(t) = &item.action {
                    self.engine.clips.lock().unwrap().retain(|c| c != t);
                    self.requery();
                }
            }
            Op::Pin => {
                if item.pinnable() {
                    let on = self.engine.pins.lock().unwrap().toggle(&item.key);
                    self.view.flash(if on { "Pinned to the top" } else { "Unpinned" });
                    self.view.keep_key = Some(item.key.clone());
                    self.requery();
                }
            }
            Op::Shortcut => {
                if let Some(t) = item.shortcut_target() {
                    self.start_capture(CaptureFor::Target(t), &item.title);
                }
            }
            Op::RemoveShortcut => {
                if let Action::Pref(Pref::EditShortcut(t)) = &item.action {
                    self.remove_shortcut(t);
                    self.reload();
                    self.view.flash("Shortcut removed");
                    self.requery();
                }
            }
            Op::SaveSnippet => {
                if let Action::Paste(t) = &item.action {
                    *self.engine.held.lock().unwrap() = Some(t.replace('\r', "").replace('\n', "\\n"));
                    self.view.scope = Scope::All;
                    self.view.set_input("snippet ");
                    self.view.flash("Type a name, then press Enter");
                    return self.edited();
                }
            }
            Op::DeleteSnippet => {
                if let Some(name) = item.key.strip_prefix("n:") {
                    config::set("snippets", name, None);
                    self.reload();
                    self.view.flash("Snippet deleted");
                    self.requery();
                }
            }
            Op::SaveCommand => {
                let body = self.view.input.clone();
                self.view.set_input(&format!("create command name = {body}"));
                let at = "create command ".len();
                self.view.anchor = Some(at);
                self.view.caret = at + "name".len();
                self.view.flash("Type a name, then press Enter");
                self.edited();
                return;
            }
        }
        self.invalidate();
    }

    fn keyboard(&mut self, vk: VIRTUAL_KEY, alt: bool, tasks: &mut Vec<Task>) -> bool {
        self.last_input = Instant::now();
        if self.capturing.is_some() {
            self.capture_key(vk);
            return true;
        }
        let ctrl = key_down(VK_CONTROL) && !key_down(VK_RMENU);
        let shift = key_down(VK_SHIFT);
        if let Some(m) = &mut self.view.menu {
            let n = m.entries.len();
            match vk {
                VK_UP => {
                    m.selected = (m.selected + n - 1) % n;
                    m.confirm = false;
                }
                VK_DOWN | VK_TAB => {
                    m.selected = (m.selected + 1) % n;
                    m.confirm = false;
                }
                VK_RETURN => {
                    let (op, confirmed) = (m.entries[m.selected].op, m.confirm);
                    self.operate(op, confirmed, tasks);
                    return true;
                }
                VK_ESCAPE => self.view.menu = None,
                VK_K if ctrl => self.view.menu = None,
                _ => return true,
            }
            self.invalidate();
            return true;
        }
        if alt {
            match vk {
                VK_LEFT => self.snap(Op::SnapLeft),
                VK_RIGHT => self.snap(Op::SnapRight),
                VK_UP => self.snap(Op::SnapMax),
                _ => return false,
            }
            return true;
        }
        match vk {
            VK_ESCAPE => {
                if self.view.armed {
                    self.view.armed = false;
                } else if !self.view.input.is_empty() {
                    self.view.set_input("");
                    self.edited();
                } else if self.view.scope != Scope::All {
                    self.view.scope = Scope::All;
                    self.edited();
                } else {
                    self.hide();
                }
            }
            VK_UP => self.view.step_selection(-1),
            VK_DOWN => self.view.step_selection(1),
            VK_P if ctrl && shift => self.toggle_keep_open(),
            VK_P if ctrl => self.view.step_selection(-1),
            VK_D if ctrl => self.operate(Op::Pin, false, tasks),
            VK_OEM_COMMA if ctrl => {
                self.view.set_input("");
                self.view.scope = Scope::Settings;
                self.edited();
            }
            VK_N if ctrl => self.view.step_selection(1),
            VK_PRIOR => self.view.step_selection(-6),
            VK_NEXT => self.view.step_selection(6),
            VK_RETURN => {
                if self.view.shown_generation != self.view.generation {
                    // typed faster than the search: run as soon as results arrive
                    self.pending_enter = true;
                } else if ctrl {
                    self.operate(Op::Reveal, false, tasks);
                } else {
                    self.activate(tasks);
                }
            }
            VK_TAB => {
                self.view.cycle_scope(shift);
                self.edited();
            }
            VK_LEFT => self.view.move_caret(false, ctrl, shift),
            VK_RIGHT => self.view.move_caret(true, ctrl, shift),
            VK_HOME => self.view.home_end(false, shift),
            VK_END => self.view.home_end(true, shift),
            VK_BACK => {
                if self.view.input.is_empty() && self.view.scope != Scope::All {
                    self.view.scope = Scope::All;
                    self.edited();
                } else if self.view.erase(false, ctrl) {
                    self.edited();
                }
            }
            VK_DELETE => {
                if self.view.erase(true, ctrl) {
                    self.edited();
                }
            }
            VK_A if ctrl => self.view.select_all(),
            VK_K if ctrl => self.open_menu(),
            VK_C if ctrl => {
                if let Some((a, b)) = self.view.selection() {
                    store::write_clipboard(self.hwnd, &self.view.input[a..b]);
                } else {
                    match self.view.selected_item().map(|i| i.action.clone()) {
                        Some(Action::OpenPath { .. }) => self.operate(if shift { Op::CopyPath } else { Op::CopyFile }, false, tasks),
                        Some(Action::OpenApp(_)) => self.operate(Op::CopyPath, false, tasks),
                        Some(Action::Paste(_) | Action::Copy(_) | Action::Url(_)) => self.operate(Op::CopyText, false, tasks),
                        _ => {}
                    }
                }
            }
            VK_X if ctrl => {
                if let Some((a, b)) = self.view.selection() {
                    store::write_clipboard(self.hwnd, &self.view.input[a..b]);
                    self.view.delete_selection();
                    self.edited();
                }
            }
            VK_V if ctrl => {
                if let Some(t) = store::read_clipboard(self.hwnd) {
                    self.view.insert(t.trim());
                    self.edited();
                }
            }
            k if ctrl && (0x31..=0x39).contains(&k.0) => {
                let n = (k.0 - 0x31) as usize;
                if n < self.view.items.len() {
                    self.view.select(n);
                    self.activate(tasks);
                }
            }
            _ => return false,
        }
        self.invalidate();
        true
    }

    fn typed(&mut self, unit: u16) {
        if self.view.menu.is_some() || self.capturing.is_some() {
            return;
        }
        if (0xD800..0xDC00).contains(&unit) {
            self.surrogate = unit;
            return;
        }
        let units = if (0xDC00..0xE000).contains(&unit) { vec![self.surrogate, unit] } else { vec![unit] };
        self.surrogate = 0;
        if unit < 32 || unit == 127 {
            return;
        }
        self.last_input = Instant::now();
        self.view.insert(&String::from_utf16_lossy(&units));
        self.edited();
    }

    fn local(&self, lparam: LPARAM) -> (f32, f32) {
        let x = (lparam.0 & 0xFFFF) as i16 as f32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        let k = self.surface.as_ref().map(|s| s.scale).unwrap_or(1.0);
        (x / k - MARGIN, y / k - MARGIN)
    }

    fn menu_row(&self, x: f32, y: f32) -> Option<usize> {
        let m = self.view.menu.as_ref()?;
        let r = menu_rect(m.entries.len());
        if x < r.x || x > r.x + r.w || y < r.y + 6.0 || y >= r.y + r.h - 6.0 {
            return None;
        }
        Some((((y - r.y - 6.0) / MENU_ROW) as usize).min(m.entries.len() - 1))
    }

    fn click(&mut self, x: f32, y: f32, right: bool, tasks: &mut Vec<Task>) {
        self.last_input = Instant::now();
        let outside = x < 0.0 || y < 0.0 || x > PANEL_W || y > PANEL_H;
        if self.capturing.is_some() {
            if outside {
                self.end_capture();
            }
            return;
        }
        if self.view.menu.is_some() {
            match self.menu_row(x, y) {
                Some(i) => {
                    let m = self.view.menu.as_mut().unwrap();
                    let confirmed = m.confirm && m.selected == i;
                    m.selected = i;
                    let op = m.entries[i].op;
                    self.operate(op, confirmed, tasks);
                }
                None => {
                    self.view.menu = None;
                    self.invalidate();
                }
            }
            return;
        }
        if outside {
            self.hide();
            return;
        }
        if self.view.pin_rect.contains(x, y) {
            self.toggle_keep_open();
            return;
        }
        if self.view.close_rect.contains(x, y) {
            self.hide();
            return;
        }
        if let Some(i) = self.view.tab_rects.iter().position(|r| r.contains(x, y)) {
            self.view.scope = search::SCOPES[i].0;
            self.edited();
            return;
        }
        if y < SEARCH_H {
            // a double-click on the top of the window puts it back in the middle
            let quick = Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
            if self.header_click.take().is_some_and(|t| t.elapsed() < quick) {
                self.reset_position();
            } else {
                self.header_click = Some(Instant::now());
            }
            return;
        }
        if let Some(row) = self.view.row_at(x, y) {
            self.view.select(row);
            if right {
                self.open_menu();
            } else {
                self.activate(tasks);
            }
            self.invalidate();
        }
    }

    fn mouse_down(&mut self, lparam: LPARAM) {
        let (x, y) = self.local(lparam);
        if x < 0.0 || y < 0.0 || x > PANEL_W || y > PANEL_H || self.view.menu.is_some() || self.capturing.is_some() {
            return;
        }
        let mut cursor = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut cursor);
            SetCapture(self.hwnd);
        }
        self.press = Some(Press { cursor, origin: self.pos, at: (x, y), dragging: false });
    }

    /// Moves the window with the mouse. Returns true while a drag is in progress.
    fn drag(&mut self) -> bool {
        let Some(p) = &mut self.press else { return false };
        let mut now = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut now);
        }
        let (dx, dy) = (now.x - p.cursor.x, now.y - p.cursor.y);
        if !p.dragging && dx.abs() < 5 && dy.abs() < 5 {
            return false;
        }
        let started = !p.dragging;
        p.dragging = true;
        self.pos = (p.origin.0 + dx, p.origin.1 + dy);
        self.last_input = Instant::now();
        if started {
            self.view.hover = None;
            self.header_click = None;
            self.view.open_at = self.view.time - 1.0;
            self.need_full = true;
            self.frame();
        } else if let Some(s) = &self.surface {
            s.present(self.hwnd, self.pos.0, self.pos.1, 1.0);
        }
        true
    }

    fn mouse_up(&mut self, lparam: LPARAM, tasks: &mut Vec<Task>) {
        let press = self.press.take();
        if press.is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        match press {
            Some(p) if p.dragging => {
                self.save_position();
                self.invalidate();
            }
            Some(p) => self.click(p.at.0, p.at.1, false, tasks),
            None => {
                let (x, y) = self.local(lparam);
                self.click(x, y, false, tasks);
            }
        }
    }

    fn drain(&mut self, tasks: &mut Vec<Task>) {
        while let Ok(msg) = self.inbox.try_recv() {
            match msg {
                Msg::Results { generation, items, done } => {
                    if self.side.session != 0 && generation == self.side_view.generation {
                        self.side_results(generation, items, done);
                        continue;
                    }
                    if !self.visible || generation != self.view.generation {
                        continue;
                    }
                    self.view.set_results(generation, items, done);
                    if self.pending_enter && (done || self.view.items.first().is_some_and(|i| i.kind == ItemKind::Command)) {
                        self.pending_enter = false;
                        self.activate(tasks);
                    }
                    self.invalidate();
                }
                Msg::Notify { title, body } => {
                    if self.visible && self.closing_at.is_none() && self.hide_at.is_none() {
                        self.view.flash(title);
                        self.invalidate();
                    } else {
                        balloon(self.hwnd, &title, &body);
                    }
                }
                Msg::Copy { text, note } => {
                    if store::write_clipboard(self.hwnd, &text) {
                        balloon(self.hwnd, &note, "It's on your clipboard.");
                    }
                }
                Msg::Icon { key, pixels } => {
                    for old in self.icons.insert(key, pixels) {
                        if let Some(s) = &mut self.surface {
                            s.forget_bitmap(&old);
                        }
                        if let Some(s) = &mut self.side.surface {
                            s.forget_bitmap(&old);
                        }
                    }
                    if self.visible {
                        self.invalidate();
                    } else if self.side.shown {
                        self.side_frame();
                    } else {
                        util::trim_memory();
                    }
                }
                Msg::IndexChanged => {
                    let was = self.view.indexing;
                    self.view.indexing = self.engine.indexing.load(Ordering::Relaxed);
                    self.view.status = self.engine.status_text();
                    if self.visible {
                        if was && !self.view.indexing {
                            self.view.flash("Index is up to date");
                            self.requery();
                        } else if self.view.items.is_empty() {
                            self.requery();
                        }
                        self.invalidate();
                    } else if was && !self.view.indexing {
                        unsafe {
                            SetTimer(Some(self.hwnd), T_TRIM, 900, None);
                        }
                    }
                }
                Msg::RunCommand(text) => {
                    if let Some(plan) = self.engine.parse(&text) {
                        self.monitor = wm::cursor_monitor();
                        actions::spawn(self.run_context(), plan, Duration::ZERO);
                    }
                }
                Msg::Reindex => {
                    self.indexed_at = Instant::now();
                    self.engine.reindex(self.bus.clone());
                    self.view.indexing = true;
                }
                Msg::Reload => {
                    self.reload();
                    if self.visible {
                        self.invalidate();
                    }
                }
                Msg::ClearClipboard => {
                    self.engine.clips.lock().unwrap().clear();
                    balloon(self.hwnd, "Clipboard history cleared", "");
                }
                Msg::SearchText { session, text, frame } => self.search_text(session, text, frame),
                Msg::SearchClosed { session } => {
                    if session == self.side.session {
                        self.side.session = 0;
                        self.side_hide();
                    }
                }
                Msg::SearchDismissed(last) => self.after_search(last, tasks),
                Msg::Quit => tasks.push(Task::Destroy),
            }
        }
    }

    fn upkeep(&mut self) {
        let stale = self.engine.needs_reindex();
        let churn = self.engine.changes.load(Ordering::Relaxed) > 40 && self.indexed_at.elapsed() > Duration::from_secs(45 * 60);
        if (stale || churn) && !self.visible && self.indexed_at.elapsed() > Duration::from_secs(10 * 60) {
            self.indexed_at = Instant::now();
            self.engine.reindex(self.bus.clone());
        }
        if !self.visible {
            util::trim_memory();
        }
    }

    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM, tasks: &mut Vec<Task>) -> Option<LRESULT> {
        match msg {
            WM_MESSAGES => self.drain(tasks),
            WM_HOTKEY if wparam.0 as i32 >= CUSTOM_HOTKEYS => self.run_shortcut((wparam.0 as i32 - CUSTOM_HOTKEYS) as usize, tasks),
            WM_HOTKEY | WM_TOGGLE => {
                if msg == WM_HOTKEY {
                    self.last_hotkey = Instant::now();
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), T_BACKUP);
                    }
                    // the backup watcher already handled this press
                    if self.last_backup.elapsed() < Duration::from_millis(600) {
                        return Some(LRESULT(0));
                    }
                }
                self.launch_key(msg == WM_TOGGLE, tasks);
            }
            WM_BACKUP_KEY => {
                // the real shortcut normally follows within a few milliseconds; wait for it
                if self.capturing.is_none() && self.last_hotkey.elapsed() > Duration::from_millis(400) {
                    unsafe {
                        SetTimer(Some(self.hwnd), T_BACKUP, 150, None);
                    }
                }
            }
            WM_FOCUS_CHECK => self.focus_check(tasks),
            WM_SHOWUP => self.show(tasks),
            WM_SETTINGS => {
                self.show(tasks);
                self.view.set_input("");
                self.view.scope = Scope::Settings;
                self.edited();
            }
            WM_QUITAPP => tasks.push(Task::Destroy),
            winsearch::WM_FOREGROUND => self.foreground(HWND(wparam.0 as *mut _), lparam.0 == 1),
            winsearch::WM_PANEL_KEY => self.side_key(wparam.0 as u32, tasks),
            WM_TIMER => match wparam.0 {
                T_FRAME => {
                    if self.closing_at.is_some_and(|at| self.view.time - at > 0.09 || !self.view.animate) {
                        self.finish_hide(tasks);
                    } else {
                        if self.hide_at.is_some_and(|at| self.view.time >= at) {
                            self.hide_at = None;
                            self.hide();
                        }
                        self.frame();
                    }
                }
                T_TRIM => {
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), T_TRIM);
                    }
                    if !self.visible {
                        self.view.items = Vec::new();
                        self.view.rows = Vec::new();
                        self.view.preview_text = Default::default();
                        util::trim_memory();
                    }
                }
                T_FOCUS => {
                    let front = unsafe { GetForegroundWindow() };
                    if front != self.hwnd && !front.is_invalid() {
                        self.engine.previous.store(front.0 as u64, Ordering::SeqCst);
                    }
                }
                T_BACKUP => {
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), T_BACKUP);
                    }
                    if self.last_hotkey.elapsed() > Duration::from_millis(400) {
                        util::log("launch shortcut arrived through the backup watcher");
                        self.last_backup = Instant::now();
                        self.launch_key(false, tasks);
                    }
                }
                T_UPKEEP => self.upkeep(),
                _ => {}
            },
            WM_KEYDOWN => {
                if self.keyboard(VIRTUAL_KEY(wparam.0 as u16), false, tasks) {
                    return Some(LRESULT(0));
                }
                return None;
            }
            WM_SYSKEYDOWN => {
                if self.keyboard(VIRTUAL_KEY(wparam.0 as u16), true, tasks) {
                    return Some(LRESULT(0));
                }
                return None;
            }
            WM_SYSCHAR => {}
            WM_CHAR => self.typed(wparam.0 as u16),
            WM_MOUSEMOVE => {
                if self.drag() {
                    return Some(LRESULT(0));
                }
                let raw = ((lparam.0 & 0xFFFF) as i16 as i32, ((lparam.0 >> 16) & 0xFFFF) as i16 as i32);
                if raw != self.mouse {
                    self.mouse = raw;
                    let (x, y) = self.local(lparam);
                    if let Some(i) = self.menu_row(x, y) {
                        let m = self.view.menu.as_mut().unwrap();
                        if m.selected != i {
                            m.selected = i;
                            m.confirm = false;
                            self.invalidate();
                        }
                    } else {
                        let over = self.view.row_at(x, y);
                        let tab = self.view.tab_rects.iter().position(|r| r.contains(x, y));
                        if over != self.view.hover || tab != self.view.hover_tab {
                            self.view.hover = over;
                            self.view.hover_tab = tab;
                            self.last_input = Instant::now();
                            self.invalidate();
                        }
                    }
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut track);
                    }
                }
            }
            WM_MOUSELEAVE_ => {
                let row = self.view.hover.take();
                let tab = self.view.hover_tab.take();
                if row.is_some() || tab.is_some() {
                    self.invalidate();
                }
            }
            WM_LBUTTONDOWN => self.mouse_down(lparam),
            WM_LBUTTONUP => self.mouse_up(lparam, tasks),
            WM_RBUTTONUP => {
                let (x, y) = self.local(lparam);
                self.click(x, y, true, tasks);
            }
            WM_CAPTURECHANGED => self.press = None,
            WM_MOUSEWHEEL => {
                self.last_input = Instant::now();
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
                if self.view.menu.is_none() && self.capturing.is_none() {
                    self.view.wheel(delta);
                    self.invalidate();
                }
            }
            WM_ACTIVATE => {
                if !self.visible {
                } else if wparam.0 & 0xFFFF == 0 {
                    self.focused = false;
                    if self.capturing.is_some() {
                        self.end_capture();
                    }
                    if self.view.pinned {
                        unsafe {
                            SetTimer(Some(self.hwnd), T_FOCUS, 400, None);
                        }
                        self.invalidate();
                    } else {
                        self.hide();
                    }
                } else {
                    self.focused = true;
                    self.last_input = Instant::now();
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), T_FOCUS);
                    }
                    self.invalidate();
                }
            }
            WM_DISPLAYCHANGE => self.hide(),
            WM_CLIPBOARDUPDATE => search::clipboard_push(&self.engine, self.hwnd),
            WM_TRAY => match (lparam.0 & 0xFFFF) as u32 {
                WM_LBUTTONUP => self.show(tasks),
                WM_RBUTTONUP | WM_CONTEXTMENU => tasks.push(Task::TrayMenu),
                _ => {}
            },
            WM_CLOSE => self.hide(),
            m if m == self.taskbar_created && m != 0 => add_tray(self.hwnd, &self.view.hotkey),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

fn open_plan(target: Target, place: Place, new_window: bool) -> Plan {
    let step = WindowStep { verb: Verb::Open, target, place, screen: Screen::Current, new_window, private: false, argument: None };
    Plan { steps: vec![Step::Window(step)] }
}

fn tray_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let startup = if actions::startup_enabled() { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Open Chronos"));
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("Settings"));
        let _ = AppendMenuW(menu, MF_STRING | startup, 4, w!("Start with Windows"));
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("Rebuild search index"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, 5, w!("Quit"));
        let _ = SetMenuDefaultItem(menu, 1, 0);
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None);
        let _ = DestroyMenu(menu);
        match choice.0 {
            1 => {
                let _ = PostMessageW(Some(hwnd), WM_SHOWUP, WPARAM(0), LPARAM(0));
            }
            2 => send(Msg::Reindex),
            3 => {
                let _ = PostMessageW(Some(hwnd), WM_SETTINGS, WPARAM(0), LPARAM(0));
            }
            4 => {
                actions::set_startup(!actions::startup_enabled());
            }
            5 => {
                let _ = DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

fn send(msg: Msg) {
    let bus = STATE.with(|s| s.borrow().as_ref().map(|w| w.bus.clone()));
    if let Some(bus) = bus {
        bus(msg);
    }
}

fn perform(hwnd: HWND, task: Task) {
    unsafe {
        match task {
            Task::Reveal => {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
                if GetForegroundWindow() != hwnd {
                    wm::focus(hwnd.0 as isize);
                }
                let _ = SetFocus(Some(hwnd));
                if GetForegroundWindow() != hwnd {
                    let _ = PostMessageW(Some(hwnd), WM_FOCUS_CHECK, WPARAM(0), LPARAM(0));
                }
            }
            Task::Conceal => {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            Task::TrayMenu => tray_menu(hwnd),
            Task::Properties(path) => {
                let file = util::wide(&path);
                let mut info = SHELLEXECUTEINFOW {
                    cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                    fMask: SEE_MASK_INVOKEIDLIST,
                    lpVerb: w!("properties"),
                    lpFile: util::pcw(&file),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                let _ = ShellExecuteExW(&mut info);
            }
            Task::Destroy => {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        winsearch::panel_keys(false);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &tray(hwnd));
            PostQuitMessage(0);
        }
        return LRESULT(0);
    }
    let mut tasks = Vec::new();
    let handled = STATE.with(|s| match s.try_borrow_mut() {
        Ok(mut guard) => guard.as_mut().and_then(|w| w.handle(msg, wparam, lparam, &mut tasks)),
        Err(_) => None,
    });
    for t in tasks {
        perform(hwnd, t);
    }
    match handled {
        Some(r) => r,
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Sends a message to an already running instance. Returns false if there is none.
pub fn signal(msg: u32) -> bool {
    let class = class_name();
    unsafe {
        match FindWindowW(util::pcw(&class), PCWSTR::null()) {
            Ok(h) => {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0)).is_ok()
            }
            Err(_) => false,
        }
    }
}

fn find_running() -> Option<HWND> {
    let class = class_name();
    unsafe { FindWindowW(util::pcw(&class), PCWSTR::null()).ok() }
}

/// Asks a running instance to quit and waits for it to go.
pub fn stop_running() {
    if !signal(WM_QUITAPP) {
        return;
    }
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(100));
        if find_running().is_none() {
            break;
        }
    }
    // the process outlives its window by a moment
    std::thread::sleep(Duration::from_millis(600));
}

/// Started by the copy being replaced: wait for it to exit, then take over.
pub fn relaunch() {
    for _ in 0..60 {
        let class = class_name();
        let free = unsafe {
            match CreateMutexW(None, false, util::pcw(&class)) {
                Ok(h) => {
                    let free = GetLastError() != ERROR_ALREADY_EXISTS;
                    let _ = CloseHandle(h);
                    free
                }
                Err(_) => false,
            }
        };
        if free {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    run(false);
}

pub fn run(background_start: bool) {
    unsafe {
        let mutex_name = class_name();
        let _mutex = CreateMutexW(None, false, util::pcw(&mutex_name));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if !background_start {
                signal(WM_SHOWUP);
            }
            return;
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let first_run = util::latest_index("names").is_none();
        let engine = Engine::new();

        let instance = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        let class = class_name();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: util::pcw(&class),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            util::pcw(&class),
            w!("Chronos"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        ) else {
            util::log("could not create the window");
            return;
        };

        let side_class = util::wide(if util::is_sandbox() { "ChronosSidePanelSandbox" } else { "ChronosSidePanel" });
        let side_wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(side_proc),
            hInstance: instance,
            lpszClassName: util::pcw(&side_class),
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&side_wc);
        let side_hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            util::pcw(&side_class),
            w!("Chronos results"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
        .unwrap_or_default();

        let (tx, inbox) = mpsc::channel::<Msg>();
        let target = hwnd.0 as isize;
        let bus: Bus = Arc::new(move |m| {
            if tx.send(m).is_ok() {
                let _ = PostMessageW(Some(wm::handle(target)), WM_MESSAGES, WPARAM(0), LPARAM(0));
            }
        });

        let (search_tx, search_rx) = mpsc::channel::<(String, Scope, u64)>();
        {
            let (engine, bus) = (engine.clone(), bus.clone());
            std::thread::spawn(move || {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                while let Ok(mut job) = search_rx.recv() {
                    while let Ok(newer) = search_rx.try_recv() {
                        job = newer;
                    }
                    let (text, scope, generation) = job;
                    if engine.generation.load(Ordering::SeqCst) != generation {
                        continue;
                    }
                    search::run(&engine, &text, scope, generation, &|items, done| bus(Msg::Results { generation, items, done }));
                }
            });
        }

        let Ok(fonts) = Fonts::new() else {
            util::log("DirectWrite is unavailable");
            return;
        };
        let _ = AddClipboardFormatListener(hwnd);
        SetTimer(Some(hwnd), T_UPKEEP, 5 * 60 * 1000, None);

        let mut state = Win {
            hwnd,
            engine: engine.clone(),
            bus: bus.clone(),
            inbox,
            view: View::new(),
            icons: Icons::new(bus.clone()),
            fonts,
            surface: None,
            searches: search_tx,
            visible: false,
            closing_at: None,
            hide_at: None,
            frame_ms: 0,
            need_full: true,
            last_frame: Instant::now(),
            last_input: Instant::now(),
            hidden_since: Instant::now(),
            pos: (0, 0),
            monitor: 0,
            pending_enter: false,
            surrogate: 0,
            mouse: (0, 0),
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            apps_refreshed: Instant::now(),
            indexed_at: Instant::now(),
            welcome: first_run,
            focused: false,
            press: None,
            header_click: None,
            placement: load_placement(),
            custom: Vec::new(),
            capturing: None,
            combo: None,
            last_hotkey: Instant::now() - Duration::from_secs(5),
            last_backup: Instant::now() - Duration::from_secs(5),
            focus_tries: 0,
            side: Side {
                hwnd: side_hwnd,
                surface: None,
                mode: Mode::Off,
                session: 0,
                search: HWND::default(),
                text: String::new(),
                frame: (0, 0, 0, 0),
                shown: false,
                pos: (0, 0),
                hits: Vec::new(),
                after: None,
            },
            side_view: View::new(),
        };
        state.apply_appearance();
        add_tray(hwnd, "starting");
        state.register_all();
        state.sync_search_mode();
        let hotkey_label = state.view.hotkey.clone();
        let registered = hotkey_label != "tray icon";
        util::log(&format!("hotkey: {hotkey_label}"));
        STATE.with(|s| *s.borrow_mut() = Some(state));

        engine.refresh_apps(bus.clone());
        engine.watch();
        if engine.needs_reindex() {
            engine.reindex(bus.clone());
        }
        if !background_start {
            let _ = PostMessageW(Some(hwnd), WM_SHOWUP, WPARAM(0), LPARAM(0));
        } else {
            SetTimer(Some(hwnd), T_TRIM, 4000, None);
        }
        if !registered {
            balloon(hwnd, "Chronos is running", "No hotkey was free. Click the tray icon to open it.");
        } else if first_run {
            balloon(hwnd, "Chronos is running", &format!("Press {hotkey_label} to search or give a command."));
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        STATE.with(|s| *s.borrow_mut() = None);
    }
}

/// Whether Chronos can carry out a result from the side panel without opening its own window.
fn opens_directly(item: &Item) -> bool {
    match &item.action {
        Action::Run(plan) => !plan.needs_confirm(),
        Action::OpenApp(_) | Action::OpenPath { .. } | Action::Url(_) | Action::Copy(_) | Action::Paste(_) => true,
        Action::SwitchWindow(_) => true,
        _ => false,
    }
}

/// The results worth showing beside Windows search: things to open, not tips or settings,
/// and a file found by both name and contents only once.
pub(super) fn side_items(items: Vec<Item>) -> Vec<Item> {
    let mut paths = std::collections::HashSet::new();
    items
        .into_iter()
        .filter(|i| !matches!(i.action, Action::Fill(_) | Action::Go(_) | Action::Pref(_) | Action::Nothing))
        .filter(|i| match &i.action {
            Action::OpenPath { path, .. } => paths.insert(path.to_ascii_lowercase()),
            _ => true,
        })
        .take(paint::SIDE_ROWS)
        .collect()
}

impl Win {
    /// Starts or stops following Windows search to match the settings.
    fn sync_search_mode(&mut self) {
        let mode = Mode::parse(&self.engine.config.read().unwrap().windows_search);
        if mode == self.side.mode {
            return;
        }
        self.side.mode = mode;
        winsearch::watch(self.hwnd, mode != Mode::Off);
        if mode != Mode::Companion {
            self.side_hide();
        }
    }

    /// Another window came to the front.
    fn foreground(&mut self, hwnd: HWND, search: bool) {
        if self.side.mode == Mode::Off {
            return;
        }
        if search {
            if self.side.session == 0 || self.side.search != hwnd {
                self.side.search = hwnd;
                self.side.text.clear();
                self.side.after = None;
                winsearch::follow(hwnd, self.bus.clone());
                self.side.session = winsearch::current_session();
            }
        } else if hwnd != self.hwnd && hwnd != self.side.hwnd && !self.visible && !winsearch::is_start_or_search(hwnd) {
            // the app to paste into if a result is used from Windows search
            self.engine.previous.store(hwnd.0 as u64, Ordering::SeqCst);
        }
    }

    fn search_text(&mut self, session: u64, text: String, frame: (i32, i32, i32, i32)) {
        if session != self.side.session || self.side.after.is_some() {
            return;
        }
        let typed = text.trim().to_string();
        match self.side.mode {
            Mode::Off => {}
            Mode::Replace => {
                if !typed.is_empty() {
                    self.close_search(After::Takeover(text));
                }
            }
            Mode::Companion => {
                self.side.frame = frame;
                if typed.is_empty() {
                    self.side.text.clear();
                    self.side_hide();
                    return;
                }
                if typed != self.side.text {
                    self.side.text = typed;
                    let generation = self.engine.generation.fetch_add(1, Ordering::SeqCst) + 1;
                    self.side_view.generation = generation;
                    self.side_view.searching = true;
                    self.side_view.input = self.side.text.clone();
                    let _ = self.searches.send((self.side.text.clone(), Scope::All, generation));
                }
                self.side_show();
            }
        }
    }

    fn side_results(&mut self, generation: u64, items: Vec<Item>, done: bool) {
        let keep = self.side_view.selected_item().map(|i| i.key.clone());
        let items = side_items(items);
        self.side_view.set_results(generation, items, done);
        self.side_view.searching = !done;
        // keep the same result chosen while more arrive
        self.side_view.selected = keep.and_then(|k| self.side_view.items.iter().position(|i| i.key == k)).unwrap_or(0);
        if self.side.shown {
            self.side_frame();
        }
    }

    /// Puts the panel beside the search window, on whichever side has room.
    fn side_place(&mut self) -> bool {
        let (l, t, r, b) = self.side.frame;
        let monitors = wm::monitors();
        let (cx, cy) = ((l + r) / 2, (t + b) / 2);
        let inside = |m: &&wm::Monitor| cx >= m.work.left && cx < m.work.right && cy >= m.work.top && cy < m.work.bottom;
        let Some(m) = monitors.iter().find(inside).or(monitors.first()) else { return false };
        let mut dpi = (96u32, 96u32);
        unsafe {
            let handle = MonitorFromPoint(POINT { x: cx, y: cy }, Default::default());
            let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
        }
        let scale = dpi.0 as f32 / 96.0;
        if self.side.surface.as_ref().is_none_or(|s| (s.scale - scale).abs() > 0.001) {
            let (w, h) = paint::SIDE_CANVAS;
            self.side.surface = Surface::new(w, h, scale).map_err(|e| util::log(&format!("side surface: {e}"))).ok();
        }
        let margin = (paint::SIDE_M * scale).round() as i32;
        let gap = (8.0 * scale).round() as i32;
        let panel = (paint::SIDE_W * scale).round() as i32;
        let x = if l - gap - panel >= m.work.left {
            l - gap - panel
        } else if r + gap + panel <= m.work.right {
            r + gap
        } else {
            m.work.left + gap
        };
        self.side.pos = (x - margin, t.max(m.work.top) - margin);
        true
    }

    fn side_frame(&mut self) {
        let (view, icons, fonts, hits) = (&self.side_view, &mut self.icons, &self.fonts, &mut self.side.hits);
        if let Some(s) = &mut self.side.surface {
            if !s.draw(fonts, |c| paint::side_panel(c, view, icons, hits)) {
                self.side.surface = None;
                return;
            }
            s.present(self.side.hwnd, self.side.pos.0, self.side.pos.1, 1.0);
        }
    }

    fn side_show(&mut self) {
        if self.visible || !self.side_place() {
            return;
        }
        self.side_view.accent = self.view.accent;
        self.side_frame();
        if !self.side.shown {
            self.side.shown = true;
            winsearch::panel_keys(true);
            unsafe {
                let _ =
                    SetWindowPos(self.side.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
    }

    fn side_hide(&mut self) {
        if !self.side.shown {
            return;
        }
        self.side.shown = false;
        self.side.surface = None;
        self.side.hits.clear();
        self.side_view.hover = None;
        winsearch::panel_keys(false);
        unsafe {
            let _ = ShowWindow(self.side.hwnd, SW_HIDE);
        }
        unsafe {
            SetTimer(Some(self.hwnd), T_TRIM, 900, None);
        }
    }

    /// Closes Windows search on a background thread, then carries on with `after`.
    fn close_search(&mut self, after: After) {
        if matches!(after, After::Takeover(_)) {
            winsearch::hold_typing(true);
        }
        self.side.after = Some(after);
        self.side_hide();
        winsearch::forget();
        self.side.session = 0;
        let search = self.side.search.0 as isize;
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            let last = winsearch::dismiss(wm::handle(search));
            bus(Msg::SearchDismissed(last));
        });
    }

    fn after_search(&mut self, last: Option<String>, tasks: &mut Vec<Task>) {
        match self.side.after.take() {
            Some(After::Takeover(text)) => {
                // letters typed while Windows search was closing are in the last reading
                let text = last.filter(|l| l.trim().len() > text.trim().len()).unwrap_or(text);
                self.show(tasks);
                self.view.scope = Scope::All;
                self.view.set_input(&text);
                self.edited();
                let main = self.hwnd.0 as isize;
                std::thread::spawn(move || {
                    // once the launcher has the focus, type what was caught on the way
                    for _ in 0..20 {
                        if unsafe { GetForegroundWindow() } == wm::handle(main) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    let keys = winsearch::hold_typing(false);
                    winsearch::replay(wm::handle(main), &keys);
                });
            }
            Some(After::Open(item)) => {
                // run it exactly as the launcher would, without showing the launcher
                self.view.set_input(&self.side.text.clone());
                self.view.items = vec![*item];
                self.view.selected = 0;
                self.view.armed = false;
                self.activate(tasks);
            }
            None => {}
        }
    }

    fn side_open(&mut self, index: usize) {
        let Some(item) = self.side_view.items.get(index).cloned() else { return };
        let after = if opens_directly(&item) { After::Open(Box::new(item)) } else { After::Takeover(self.side.text.clone()) };
        self.close_search(after);
    }

    /// Ctrl+Up, Ctrl+Down or Ctrl+Enter pressed in Windows search.
    fn side_key(&mut self, vk: u32, _tasks: &mut Vec<Task>) {
        if vk == 0 {
            winsearch::tidy_hook();
            return;
        }
        if !self.side.shown {
            return;
        }
        let count = self.side_view.items.len();
        match vk {
            0x26 if count > 0 => self.side_view.selected = (self.side_view.selected + count - 1) % count,
            0x28 if count > 0 => self.side_view.selected = (self.side_view.selected + 1) % count,
            0x0D => {
                if count == 0 {
                    // nothing to open: carry the search over to Chronos
                    self.close_search(After::Takeover(self.side.text.clone()));
                } else {
                    self.side_open(self.side_view.selected);
                }
                return;
            }
            _ => return,
        }
        self.side_frame();
    }

    fn side_hit(&self, lparam: LPARAM) -> Option<usize> {
        let scale = self.side.surface.as_ref()?.scale;
        let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
        self.side.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(i, _)| *i)
    }

    fn side_event(&mut self, msg: u32, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            // act on press: Windows search may close as soon as it sees a click elsewhere
            WM_LBUTTONDOWN => {
                if let Some(i) = self.side_hit(lparam) {
                    self.side_view.selected = i;
                    self.side_open(i);
                }
            }
            WM_MOUSEMOVE => {
                let over = self.side_hit(lparam);
                if over != self.side_view.hover {
                    self.side_view.hover = over;
                    self.side_frame();
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.side.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut track);
                    }
                }
            }
            WM_MOUSELEAVE_ => {
                if self.side_view.hover.take().is_some() {
                    self.side_frame();
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

unsafe extern "system" fn side_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        // clicking the panel must not take the focus away from Windows search
        return LRESULT(MA_NOACTIVATE as isize);
    }
    let mut tasks = Vec::new();
    let (handled, main) = STATE.with(|s| match s.try_borrow_mut() {
        Ok(mut guard) => match guard.as_mut() {
            Some(w) => (w.side_event(msg, lparam), Some(w.hwnd)),
            None => (None, None),
        },
        Err(_) => (None, None),
    });
    if let Some(main) = main {
        for t in tasks.drain(..) {
            perform(main, t);
        }
    }
    match handled {
        Some(r) => r,
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

impl Win {
    /// The launch shortcut: open, bring forward, or close.
    fn launch_key(&mut self, toggle: bool, tasks: &mut Vec<Task>) {
        // a pinned window left in the background is brought forward, not closed
        let front = unsafe { GetForegroundWindow() } == self.hwnd;
        if self.visible && self.closing_at.is_none() && (front || toggle) {
            self.hide();
        } else {
            self.show(tasks);
        }
    }

    /// Shown, but Windows kept the keyboard with the app in front: try harder, then say so.
    fn focus_check(&mut self, tasks: &mut Vec<Task>) {
        if !self.visible || self.closing_at.is_some() || unsafe { GetForegroundWindow() } == self.hwnd {
            return;
        }
        self.focus_tries += 1;
        if self.focus_tries <= 2 {
            unsafe {
                // an unassigned key counts as fresh input, which lifts the foreground lock
                // without reaching the app in front
                wm::tap_keys(&[VIRTUAL_KEY(0xE8)]);
                #[allow(deprecated)]
                SwitchToThisWindow(self.hwnd, true);
            }
            tasks.push(Task::Reveal);
        } else if self.focus_tries == 3 {
            util::log("the app in front kept the keyboard");
            self.view.flash("Click here to type: the app in front is keeping the keyboard");
            self.invalidate();
        }
    }
}
