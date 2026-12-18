//! Carries out parsed commands: launching, tiling, system controls, timers.

use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender};
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_D, VK_LWIN, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK};
use windows::Win32::UI::Shell::SHEmptyRecycleBinW;
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::{PCWSTR, w};

use crate::commands::nlp::{self, Layout, Place, Plan, Screen, Step, Sys, Target, Verb, WindowStep};
use crate::engine::{Bus, Engine, Msg};
use crate::platform::apps::{self, App, shell_open};
use crate::platform::wm::{self, Slot, WinInfo};
use crate::{config, util};

const NO_WINDOW: u32 = 0x0800_0000;
const BROWSERS: &[&str] = &["chrome.exe", "brave.exe", "msedge.exe", "firefox.exe", "opera.exe", "vivaldi.exe", "zen.exe", "arc.exe"];

#[derive(Clone)]
pub struct Run {
    pub engine: Arc<Engine>,
    pub bus: Bus,
    /// window that was focused before the launcher opened
    pub previous: isize,
    /// monitor the launcher was on
    pub monitor: usize,
}

/// Runs a plan on a background thread, after giving the launcher time to animate away.
pub fn spawn(run: Run, plan: Plan, delay: Duration) {
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        std::thread::sleep(delay);
        // remember where everything was, so "undo" can put it back
        let moves_windows = plan.steps.iter().any(|s| {
            matches!(s, Step::Window(_) | Step::TileAll | Step::Swap(..) | Step::MinimizeAll(_) | Step::RestoreAll)
                || matches!(s, Step::LoadWorkspace(n) if n != nlp::UNDO)
        });
        if moves_windows {
            wm::save_workspace(nlp::UNDO);
        }
        execute(&run, &plan);
    });
}

fn notify(run: &Run, title: &str, body: impl Into<String>) {
    (run.bus)(Msg::Notify { title: title.into(), body: body.into() });
}

enum Matcher {
    App(App),
    Folder(String),
    Title(String),
    Browser(String),
    Exe(String),
}

impl Matcher {
    fn score(&self, w: &WinInfo) -> i32 {
        match self {
            Matcher::App(a) => wm::belongs(w, a),
            Matcher::Folder(name) => {
                if w.class == "CabinetWClass" {
                    if w.title.to_lowercase().starts_with(&name.to_lowercase()) { 95 } else { 40 }
                } else {
                    0
                }
            }
            Matcher::Title(t) => {
                if !t.is_empty() && w.title.to_lowercase().contains(&t.to_lowercase()) {
                    80
                } else {
                    0
                }
            }
            Matcher::Browser(exe) => {
                if &w.exe == exe {
                    80
                } else {
                    0
                }
            }
            Matcher::Exe(p) => {
                if w.path.eq_ignore_ascii_case(p) {
                    85
                } else {
                    0
                }
            }
        }
    }
}

struct Pending {
    name: String,
    matcher: Matcher,
    before: Vec<isize>,
    place: Place,
    monitor: usize,
    new_window: bool,
    window: Option<isize>,
    placed_at: Option<Instant>,
    done: bool,
}

pub fn execute(run: &Run, plan: &Plan) {
    let mut pending: Vec<Pending> = Vec::new();
    let mut ready: Vec<isize> = Vec::new(); // windows to raise, in command order
    let mut used: Vec<isize> = Vec::new();
    for step in &plan.steps {
        match step {
            Step::Window(w) => window_step(run, w, &mut pending, &mut ready, &mut used),
            other => simple_step(run, other),
        }
    }
    wait_and_place(run, &mut pending, &mut ready, &mut used);
    // raise them all, leaving the first one named in front
    for &h in ready.iter().rev() {
        wm::focus(h);
    }
}

fn monitor_for(run: &Run, screen: Screen, window: Option<isize>) -> usize {
    let count = wm::monitors().len().max(1);
    match screen {
        Screen::Current => run.monitor.min(count - 1),
        Screen::Index(i) => i.min(count - 1),
        Screen::Next => {
            let from = window.map(wm::monitor_index_of).unwrap_or(run.monitor);
            (from + 1) % count
        }
    }
}

fn apply(h: isize, place: Place, monitor: usize) -> bool {
    match place {
        Place::At(slot) => wm::place(h, slot, monitor),
        Place::Max => {
            if wm::monitor_index_of(h) != monitor {
                wm::place(h, nlp::CENTER, monitor);
            }
            wm::show(h, SW_MAXIMIZE);
            true
        }
        Place::Min => {
            wm::show(h, SW_MINIMIZE);
            true
        }
        Place::Keep => true,
    }
}

/// Moves an existing window; `Keep` with another screen keeps its relative position.
fn move_existing(run: &Run, h: isize, step: &WindowStep, ready: &mut Vec<isize>) {
    let monitor = monitor_for(run, step.screen, Some(h));
    let ok = if step.place == Place::Keep && step.screen != Screen::Current {
        let was_max = wm::is_maximized(h);
        if was_max {
            wm::show(h, SW_RESTORE);
        }
        let mons = wm::monitors();
        let from = mons[wm::monitor_index_of(h).min(mons.len() - 1)].work;
        let r = wm::rect_of(h);
        let (fw, fh) = ((from.right - from.left) as f32, (from.bottom - from.top) as f32);
        let slot = Slot::new(
            (r.left - from.left) as f32 / fw,
            (r.top - from.top) as f32 / fh,
            (r.right - r.left) as f32 / fw,
            (r.bottom - r.top) as f32 / fh,
        );
        let ok = wm::place(h, slot, monitor);
        if was_max {
            wm::show(h, SW_MAXIMIZE);
        }
        ok
    } else {
        apply(h, step.place, monitor)
    };
    if !ok {
        notify(run, "Couldn't move that window", "It may belong to a program running as administrator.");
    }
    if step.place != Place::Min {
        ready.push(h);
    }
}

fn existing_windows(run: &Run, target: &Target) -> Vec<WinInfo> {
    match target {
        Target::Active => wm::info_of(run.previous).into_iter().collect(),
        Target::App(a) => wm::find_by_name(&a.name, Some(a)),
        Target::Window(n) => wm::find_by_name(n, None),
        Target::Folder { name, .. } => {
            let m = Matcher::Folder(name.clone());
            wm::list().into_iter().filter(|w| m.score(w) >= 90).collect()
        }
        Target::File { name, .. } => wm::find_by_name(name.rsplit_once('.').map(|s| s.0).unwrap_or(name), None),
        Target::Url { name, url } => {
            if url.starts_with("ms-settings:") {
                wm::list().into_iter().filter(|w| w.title == "Settings").collect()
            } else {
                wm::find_by_name(name, None)
            }
        }
    }
}

fn running_pids(exe: &str) -> Vec<u32> {
    let mut ids = vec![0u32; 2048];
    let mut got = 0u32;
    unsafe {
        if EnumProcesses(ids.as_mut_ptr(), (ids.len() * 4) as u32, &mut got).is_err() {
            return Vec::new();
        }
    }
    ids.truncate(got as usize / 4);
    ids.into_iter()
        .filter(|&p| p > 4 && p != std::process::id())
        .filter(|&p| wm::process_path(p).rsplit('\\').next().unwrap_or("").eq_ignore_ascii_case(exe))
        .collect()
}

fn window_step(run: &Run, step: &WindowStep, pending: &mut Vec<Pending>, ready: &mut Vec<isize>, used: &mut Vec<isize>) {
    let name = step.target.name();
    match step.verb {
        Verb::Close | Verb::Kill | Verb::Minimize | Verb::Restore | Verb::Maximize | Verb::Focus => {
            let found = existing_windows(run, &step.target);
            if step.verb == Verb::Kill {
                let mut pids: Vec<u32> = found.iter().map(|w| w.pid).collect();
                if let Target::App(a) = &step.target
                    && !a.exe_name().is_empty()
                {
                    pids.extend(running_pids(&a.exe_name()));
                }
                if let Target::Window(n) = &step.target {
                    pids.extend(running_pids(&format!("{n}.exe")));
                }
                pids.sort_unstable();
                pids.dedup();
                // never take down the shell
                pids.retain(|&p| !wm::process_path(p).to_ascii_lowercase().ends_with("\\explorer.exe"));
                if pids.is_empty() {
                    notify(run, "Nothing to quit", format!("{name} isn't running."));
                }
                for p in pids {
                    wm::kill_process(p);
                }
                return;
            }
            if found.is_empty() {
                if matches!(step.verb, Verb::Focus | Verb::Maximize) && !matches!(step.target, Target::Window(_) | Target::Active) {
                    open(run, step, pending, ready, used);
                } else {
                    notify(run, "Window not found", format!("{name} has no open window."));
                }
                return;
            }
            match step.verb {
                Verb::Close => found.iter().for_each(|w| wm::close(w.hwnd)),
                Verb::Minimize => found.iter().for_each(|w| wm::show(w.hwnd, SW_MINIMIZE)),
                Verb::Restore => {
                    for w in &found {
                        wm::show(w.hwnd, SW_RESTORE);
                        ready.push(w.hwnd);
                    }
                }
                _ => move_existing(run, found[0].hwnd, step, ready),
            }
        }
        Verb::Open | Verb::Arrange => {
            // reuse a running window unless the user asked for a fresh one
            // opening a link or a document always makes a new tab or window
            let opens_new = matches!(step.target, Target::Url { .. } | Target::File { .. }) && step.verb == Verb::Open;
            let reuse = !step.new_window && !opens_new;
            if (reuse || step.target.name() == "this window")
                && let Some(w) = existing_windows(run, &step.target).into_iter().find(|w| !used.contains(&w.hwnd))
            {
                used.push(w.hwnd);
                move_existing(run, w.hwnd, step, ready);
                return;
            }
            if matches!(step.target, Target::Active | Target::Window(_)) {
                notify(run, "Window not found", format!("Couldn't find {name}."));
                return;
            }
            open(run, step, pending, ready, used);
        }
    }
}

fn private_flag(exe: &str) -> &'static str {
    match exe {
        "msedge.exe" => "--inprivate",
        "firefox.exe" | "zen.exe" => "-private-window",
        "opera.exe" => "--private",
        _ => "--incognito",
    }
}

fn reg_string(root: HKEY, key: &str, value: &str) -> Option<String> {
    let k = util::wide(key);
    let v = util::wide(value);
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    unsafe {
        let r = RegGetValueW(
            root,
            util::pcw(&k),
            if value.is_empty() { PCWSTR::null() } else { util::pcw(&v) },
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        );
        (r.0 == 0).then(|| util::from_wide(&buf))
    }
}

pub fn default_browser() -> Option<String> {
    let id = reg_string(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice", "ProgId")?;
    let cmd = reg_string(HKEY_CLASSES_ROOT, &format!(r"{id}\shell\open\command"), "")?;
    let exe = match cmd.strip_prefix('"') {
        Some(r) => r.split('"').next()?.to_string(),
        None => cmd.split(' ').next()?.to_string(),
    };
    exe.to_ascii_lowercase().ends_with(".exe").then_some(exe)
}

fn quote(arg: &str) -> String {
    format!("\"{}\"", arg.replace('"', ""))
}

fn open(run: &Run, step: &WindowStep, pending: &mut Vec<Pending>, ready: &mut Vec<isize>, used: &mut Vec<isize>) {
    let before: Vec<isize> = wm::list().iter().map(|w| w.hwnd).collect();
    let name = step.target.name();
    let (ok, matcher) = match &step.target {
        Target::App(a) => {
            let exe = a.exe_name();
            let browser = BROWSERS.contains(&exe.as_str());
            let direct = !a.target.is_empty() && a.target.to_ascii_lowercase().ends_with(".exe");
            let ok = if direct && (step.argument.is_some() || step.private || step.new_window) {
                let mut args = Vec::new();
                if browser {
                    args.push("--new-window".to_string());
                    if step.private {
                        args.push(private_flag(&exe).to_string());
                    }
                }
                if let Some(x) = &step.argument {
                    args.push(quote(x));
                }
                shell_open(&a.target, Some(&args.join(" ")))
            } else {
                if step.argument.is_some() {
                    notify(run, "Opened without the link", format!("{name} doesn't accept one."));
                }
                a.launch()
            };
            (ok, Matcher::App(a.clone()))
        }
        Target::Folder { path, name } => (shell_open(path, None), Matcher::Folder(name.clone())),
        Target::File { path, name } => {
            let stem = name.rsplit_once('.').map(|s| s.0).unwrap_or(name);
            (shell_open(path, None), Matcher::Title(stem.to_string()))
        }
        Target::Url { url, name } => {
            if url.starts_with("ms-settings:") {
                (shell_open(url, None), Matcher::Title("Settings".into()))
            } else if url.starts_with("shell:") {
                (shell_open(url, None), Matcher::Title(name.clone()))
            } else {
                match default_browser() {
                    // a separate window is what makes a web page tileable
                    Some(exe) if step.place != Place::Keep => {
                        let leaf = exe.rsplit('\\').next().unwrap_or("").to_ascii_lowercase();
                        let args = format!("--new-window {}", quote(url));
                        (shell_open(&exe, Some(&args)), Matcher::Browser(leaf))
                    }
                    _ => (shell_open(url, None), Matcher::Title(name.clone())),
                }
            }
        }
        Target::Active | Target::Window(_) => return,
    };
    if !ok {
        notify(run, "Couldn't open it", format!("Windows refused to launch {name}."));
        return;
    }
    if step.place == Place::Keep && step.screen == Screen::Current {
        let _ = (ready, used);
        return;
    }
    pending.push(Pending {
        name,
        matcher,
        before,
        place: step.place,
        monitor: monitor_for(run, step.screen, None),
        new_window: step.new_window,
        window: None,
        placed_at: None,
        done: false,
    });
}

fn wait_and_place(run: &Run, pending: &mut [Pending], ready: &mut Vec<isize>, used: &mut Vec<isize>) {
    if pending.is_empty() {
        return;
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) && pending.iter().any(|p| !p.done) {
        std::thread::sleep(Duration::from_millis(100));
        let windows = wm::list();
        let unplaced = pending.iter().filter(|p| p.window.is_none()).count();
        for p in pending.iter_mut().filter(|p| !p.done) {
            if let Some(h) = p.window {
                // apps often restore their own saved position just after appearing
                if p.placed_at.is_some_and(|t| t.elapsed() > Duration::from_millis(700)) {
                    if !windows.iter().any(|w| w.hwnd == h) {
                        // it was only a splash screen
                        p.window = None;
                        used.retain(|&u| u != h);
                        ready.retain(|&u| u != h);
                        continue;
                    }
                    if let Place::At(slot) = p.place {
                        let mons = wm::monitors();
                        if let Some(m) = mons.get(p.monitor) {
                            let want = wm::target_rect(slot, m.work);
                            let got = wm::rect_of(h);
                            if (want.left - got.left).abs() > 24 || (want.top - got.top).abs() > 24 {
                                wm::place(h, slot, p.monitor);
                            }
                        }
                    }
                    p.done = true;
                }
                continue;
            }
            let free = |w: &&WinInfo| !used.contains(&w.hwnd);
            let best = |fresh: bool| {
                windows
                    .iter()
                    .filter(free)
                    .filter(|w| !fresh || !p.before.contains(&w.hwnd))
                    .map(|w| (p.matcher.score(w), w))
                    .filter(|(s, _)| *s >= 55)
                    .max_by_key(|(s, _)| *s)
                    .map(|(_, w)| w.hwnd)
            };
            let mut found = best(true);
            let waited = start.elapsed();
            // single-instance apps just reuse the window they already had
            if found.is_none() && !p.new_window && waited > Duration::from_millis(2500) {
                found = best(false);
            }
            // last resort: the only new window that appeared while we waited for one app
            if found.is_none() && unplaced == 1 && waited > Duration::from_millis(5000) {
                let mut fresh = windows.iter().filter(free).filter(|w| !p.before.contains(&w.hwnd) && !w.minimized);
                if let (Some(w), None) = (fresh.next(), fresh.next()) {
                    found = Some(w.hwnd);
                }
            }
            if let Some(h) = found {
                std::thread::sleep(Duration::from_millis(120));
                if !apply(h, p.place, p.monitor) {
                    notify(run, "Couldn't move the window", format!("{} may be running as administrator.", p.name));
                }
                p.window = Some(h);
                p.placed_at = Some(Instant::now());
                used.push(h);
                if p.place != Place::Min {
                    ready.push(h);
                }
            }
        }
    }
    let lost: Vec<&str> = pending.iter().filter(|p| p.window.is_none()).map(|p| p.name.as_str()).collect();
    if !lost.is_empty() {
        notify(run, "Opened, but couldn't tile", format!("No window appeared for {}.", lost.join(", ")));
    }
}

fn simple_step(run: &Run, step: &Step) {
    match step {
        Step::Window(_) => {}
        Step::Swap(a, b) => {
            let pick = |t: &Target| existing_windows(run, t).into_iter().next();
            let pair = match (a, b) {
                (Some(a), Some(b)) => pick(a).zip(pick(b)),
                _ => {
                    let mut it = wm::list().into_iter().filter(|w| !w.minimized);
                    it.next().zip(it.next())
                }
            };
            let Some((a, b)) = pair else {
                notify(run, "Nothing to swap", "Two open windows are needed.");
                return;
            };
            let mons = wm::monitors();
            let slot_of = |h: isize| {
                let mi = wm::monitor_index_of(h);
                let m = mons[mi.min(mons.len() - 1)].work;
                let r = wm::rect_of(h);
                let (w, ht) = ((m.right - m.left) as f32, (m.bottom - m.top) as f32);
                (
                    Slot::new(
                        (r.left - m.left) as f32 / w,
                        (r.top - m.top) as f32 / ht,
                        (r.right - r.left) as f32 / w,
                        (r.bottom - r.top) as f32 / ht,
                    ),
                    mi,
                    wm::is_maximized(h),
                )
            };
            let (sa, sb) = (slot_of(a.hwnd), slot_of(b.hwnd));
            for (h, (slot, mi, max)) in [(a.hwnd, sb), (b.hwnd, sa)] {
                wm::place(h, slot, mi);
                if max {
                    wm::show(h, SW_MAXIMIZE);
                }
            }
            wm::focus(b.hwnd);
            wm::focus(a.hwnd);
        }
        Step::CloseAll(except) | Step::MinimizeAll(except) => {
            let keep: Vec<isize> = except.iter().flat_map(|t| existing_windows(run, t)).map(|w| w.hwnd).collect();
            let closing = matches!(step, Step::CloseAll(_));
            for w in wm::list() {
                if keep.contains(&w.hwnd) {
                    continue;
                }
                if closing {
                    wm::close(w.hwnd);
                } else if !w.minimized {
                    wm::show(w.hwnd, SW_MINIMIZE);
                }
            }
            for &h in keep.iter().rev() {
                wm::focus(h);
            }
        }
        Step::RestoreAll => {
            for w in wm::list().iter().rev().filter(|w| w.minimized) {
                wm::show(w.hwnd, SW_RESTORE);
            }
        }
        Step::ShowDesktop => wm::tap_keys(&[VK_LWIN, VK_D]),
        Step::TileAll => {
            let windows: Vec<WinInfo> =
                wm::list().into_iter().filter(|w| !w.minimized && wm::monitor_index_of(w.hwnd) == run.monitor).take(9).collect();
            if windows.is_empty() {
                notify(run, "Nothing to tile", "There are no open windows on this screen.");
            }
            let layout = if windows.len() <= 3 { Layout::Split } else { Layout::Grid };
            for (w, slot) in windows.iter().zip(nlp::grid(windows.len(), layout)) {
                wm::place(w.hwnd, slot, run.monitor);
            }
            for w in windows.iter().rev() {
                wm::focus(w.hwnd);
            }
        }
        Step::Sys(s) => system(run, s),
        Step::Web { url, place, .. } => {
            if *place == Place::Keep {
                shell_open(url, None);
            } else {
                let step = WindowStep {
                    verb: Verb::Open,
                    target: Target::Url { name: "web search".into(), url: url.clone() },
                    place: *place,
                    screen: Screen::Current,
                    new_window: true,
                    private: false,
                    argument: None,
                };
                let (mut p, mut r, mut u) = (Vec::new(), Vec::new(), Vec::new());
                open(run, &step, &mut p, &mut r, &mut u);
                wait_and_place(run, &mut p, &mut r, &mut u);
                r.iter().for_each(|&h| {
                    wm::focus(h);
                });
            }
        }
        Step::Timer { secs, message } => {
            let body = if message.is_empty() { format!("{} are up.", nlp::human_duration(*secs)) } else { message.clone() };
            notify(run, "Timer set", format!("I'll remind you in {}.", nlp::human_duration(*secs)));
            let (bus, secs) = (run.bus.clone(), *secs);
            std::thread::spawn(move || {
                sleep_wall(secs);
                bus(Msg::Notify { title: "⏰ Reminder".into(), body });
            });
        }
        Step::Later { secs, command } => {
            notify(run, "Scheduled", format!("“{command}” runs in {}.", nlp::human_duration(*secs)));
            let (bus, secs, command) = (run.bus.clone(), *secs, command.clone());
            std::thread::spawn(move || {
                sleep_wall(secs);
                bus(Msg::RunCommand(command));
            });
        }
        Step::Note(text) => {
            let path = notes_path();
            let stamp = date_string(true);
            let r = std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| writeln!(f, "- [{stamp}] {text}"));
            match r {
                Ok(()) => notify(run, "Note saved", text.clone()),
                Err(e) => notify(run, "Couldn't save the note", e.to_string()),
            }
        }
        Step::SaveWorkspace(n) => {
            let count = wm::save_workspace(n);
            notify(run, "Layout saved", format!("{count} windows saved as “{n}”. Type “{n} layout” to bring them back."));
        }
        Step::LoadWorkspace(n) => load_workspace(run, n),
        Step::DeleteWorkspace(n) => {
            let ok = std::fs::remove_file(wm::workspace_path(n)).is_ok();
            notify(run, if ok { "Layout deleted" } else { "No such layout" }, n.clone());
        }
        Step::SetRoutine { name, body } => {
            config::save_routine(name, body.as_deref());
            (run.bus)(Msg::Reload);
            match body {
                Some(b) => notify(run, "Command created", format!("Type “{name}” to run: {b}")),
                None => notify(run, "Command removed", name.clone()),
            }
        }
        Step::Unknown(n) => notify(run, "I couldn't find that", format!("No app, folder or file matches “{n}”.")),
    }
}

/// Sleeps by wall clock, so a laptop that was suspended still fires on time.
fn sleep_wall(secs: u64) {
    let due = util::now_secs() + secs;
    while util::now_secs() < due {
        let left = due - util::now_secs();
        std::thread::sleep(Duration::from_secs(left.clamp(1, 20)));
    }
}

fn load_workspace(run: &Run, name: &str) {
    let Some(saved) = wm::load_workspace(name) else {
        if name == nlp::UNDO {
            notify(run, "Nothing to undo", "Undo puts windows back after a command that moved them.");
        } else {
            notify(run, "No such layout", name.to_string());
        }
        return;
    };
    let apps = run.engine.apps();
    let mut used: Vec<isize> = Vec::new();
    let mut ready = Vec::new();
    let mut pending = Vec::new();
    for s in &saved {
        let place = if s.maximized { Place::Max } else { Place::At(s.slot) };
        let windows = wm::list();
        let same = |w: &&WinInfo| {
            !used.contains(&w.hwnd) && if !s.app_id.is_empty() { w.app_id == s.app_id } else { w.path.eq_ignore_ascii_case(&s.path) }
        };
        let hit = windows.iter().filter(same).find(|w| w.title == s.title).or_else(|| windows.iter().find(same));
        if let Some(w) = hit {
            used.push(w.hwnd);
            apply(w.hwnd, place, s.monitor);
            ready.push(w.hwnd);
            continue;
        }
        let hosted = s.path.to_ascii_lowercase().ends_with("applicationframehost.exe");
        let explorer = s.path.to_ascii_lowercase().ends_with("\\explorer.exe");
        let app = apps
            .iter()
            .find(|a| (!s.app_id.is_empty() && a.id == s.app_id) || (!hosted && !explorer && a.target.eq_ignore_ascii_case(&s.path)))
            .or_else(|| if hosted { apps::find(&apps, &s.title).filter(|x| x.1 >= 90).map(|x| x.0) } else { None });
        let (ok, matcher) = match app {
            Some(a) => (a.launch(), Matcher::App(a.clone())),
            None if !explorer && !hosted => (shell_open(&s.path, None), Matcher::Exe(s.path.clone())),
            None => continue,
        };
        if ok {
            pending.push(Pending {
                name: s.title.clone(),
                matcher,
                before: windows.iter().map(|w| w.hwnd).collect(),
                place,
                monitor: s.monitor,
                new_window: false,
                window: None,
                placed_at: None,
                done: false,
            });
        }
    }
    wait_and_place(run, &mut pending, &mut ready, &mut used);
    for &h in ready.iter().rev() {
        wm::focus(h);
    }
}

pub fn notes_path() -> std::path::PathBuf {
    if util::is_sandbox() {
        return util::data_dir().join("Chronos Notes.md");
    }
    let docs = util::user_profile().join("Documents");
    let docs = if docs.exists() { docs } else { util::user_profile().join("OneDrive").join("Documents") };
    docs.join("Chronos Notes.md")
}

pub fn date_string(with_time: bool) -> String {
    let t = unsafe { GetLocalTime() };
    if with_time {
        format!("{:04}-{:02}-{:02} {:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
    } else {
        format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
    }
}

fn random_bytes(n: usize) -> Option<Vec<u8>> {
    let mut b = vec![0u8; n];
    unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok().ok()? };
    Some(b)
}

pub fn uuid() -> Option<String> {
    let mut b = random_bytes(16)?;
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Some(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

pub fn password(len: usize) -> Option<String> {
    const SET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%^&*-_=+?";
    let limit = 256 - 256 % SET.len();
    let mut out = String::new();
    while out.len() < len {
        for b in random_bytes(len * 2)? {
            if (b as usize) < limit && out.len() < len {
                out.push(SET[b as usize % SET.len()] as char);
            }
        }
    }
    Some(out)
}

fn with_volume(f: impl FnOnce(&IAudioEndpointVolume) -> windows::core::Result<()>) -> bool {
    unsafe {
        let run = || -> windows::core::Result<()> {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = e.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let v: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            f(&v)
        };
        run().is_ok()
    }
}

fn set_dark(dark: Option<bool>) -> bool {
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let current_light = {
        let mut v = 0u32;
        let mut size = 4u32;
        unsafe {
            let _ = RegGetValueW(
                HKEY_CURRENT_USER,
                key,
                w!("AppsUseLightTheme"),
                windows::Win32::System::Registry::RRF_RT_REG_DWORD,
                None,
                Some(&mut v as *mut _ as *mut _),
                Some(&mut size),
            );
        }
        v == 1
    };
    let dark = dark.unwrap_or(current_light);
    let light: u32 = (!dark) as u32;
    unsafe {
        for name in [w!("AppsUseLightTheme"), w!("SystemUsesLightTheme")] {
            if RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_DWORD.0, Some(&light as *const _ as *const _), 4).0 != 0 {
                return false;
            }
        }
        let what = w!("ImmersiveColorSet");
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(what.0 as isize), SMTO_ABORTIFHUNG, 200, None);
    }
    dark
}

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");

pub fn startup_enabled() -> bool {
    if util::is_sandbox() {
        return util::data_dir().join("startup.flag").exists();
    }
    reg_string(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Run", "ChronosLauncher").is_some()
}

pub fn set_startup(on: bool) -> bool {
    match std::env::current_exe() {
        Ok(exe) => set_startup_to(&exe, on),
        Err(_) => false,
    }
}

pub fn set_startup_to(exe: &std::path::Path, on: bool) -> bool {
    if util::is_sandbox() {
        // test runs must never change what starts with Windows
        let flag = util::data_dir().join("startup.flag");
        return if on { std::fs::write(flag, "").is_ok() } else { std::fs::remove_file(flag).is_ok() };
    }
    unsafe {
        if on {
            let value = util::wide(&format!("\"{}\" --background", exe.display()));
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                w!("ChronosLauncher"),
                REG_SZ.0,
                Some(value.as_ptr() as *const _),
                (value.len() * 2) as u32,
            )
            .0 == 0
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("ChronosLauncher")).0 == 0
        }
    }
}

fn hidden(program: &str, args: &[&str]) -> bool {
    Command::new(program).args(args).creation_flags(NO_WINDOW).spawn().is_ok()
}

fn brightness(expr: &str) -> bool {
    let script = format!(
        "$c=(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction Stop | Select-Object -First 1).CurrentBrightness; \
         $v=[Math]::Max(0,[Math]::Min(100,{expr})); \
         Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods | Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{Timeout=[uint32]1;Brightness=[byte]$v}} | Out-Null"
    );
    Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

fn system(run: &Run, s: &Sys) {
    let copy = |text: Option<String>, note: &str| match text {
        Some(t) => (run.bus)(Msg::Copy { text: t, note: note.to_string() }),
        None => notify(run, "Couldn't do that", note.to_string()),
    };
    match s {
        Sys::VolumeSet(v) => {
            let v = *v as f32 / 100.0;
            if !with_volume(|a| unsafe {
                a.SetMute(false, std::ptr::null())?;
                a.SetMasterVolumeLevelScalar(v, std::ptr::null())
            }) {
                notify(run, "No audio device", "Couldn't change the volume.");
            }
        }
        Sys::VolumeStep(d) => {
            let d = *d as f32 / 100.0;
            with_volume(|a| unsafe {
                let now = a.GetMasterVolumeLevelScalar()?;
                a.SetMute(false, std::ptr::null())?;
                a.SetMasterVolumeLevelScalar((now + d).clamp(0.0, 1.0), std::ptr::null())
            });
        }
        Sys::Mute(m) => {
            let m = *m;
            with_volume(|a| unsafe { a.SetMute(m, std::ptr::null()) });
        }
        Sys::PlayPause => wm::tap_keys(&[VK_MEDIA_PLAY_PAUSE]),
        Sys::NextTrack => wm::tap_keys(&[VK_MEDIA_NEXT_TRACK]),
        Sys::PrevTrack => wm::tap_keys(&[VK_MEDIA_PREV_TRACK]),
        Sys::BrightnessSet(v) => {
            if !brightness(&v.to_string()) {
                notify(run, "Brightness unavailable", "This display doesn't allow software control.");
            }
        }
        Sys::BrightnessStep(d) => {
            if !brightness(&format!("$c + ({d})")) {
                notify(run, "Brightness unavailable", "This display doesn't allow software control.");
            }
        }
        Sys::Lock => unsafe {
            let _ = LockWorkStation();
        },
        Sys::Sleep => unsafe {
            let _ = SetSuspendState(false, false, false);
        },
        Sys::Shutdown => {
            hidden("shutdown", &["/s", "/t", "0"]);
        }
        Sys::Restart => {
            hidden("shutdown", &["/r", "/t", "0"]);
        }
        Sys::SignOut => {
            hidden("shutdown", &["/l"]);
        }
        Sys::EmptyBin => unsafe {
            // the launcher already asked for confirmation
            let ok = SHEmptyRecycleBinW(None, PCWSTR::null(), 1 | 2).is_ok();
            notify(run, "Recycle Bin", if ok { "Emptied." } else { "It was already empty." });
        },
        Sys::Theme(d) => {
            set_dark(*d);
        }
        Sys::Screenshot => {
            shell_open("ms-screenclip:", None);
        }
        Sys::CopyIp => {
            // connecting a UDP socket picks the outgoing interface without sending anything
            let ip = std::net::UdpSocket::bind("0.0.0.0:0")
                .and_then(|s| s.connect("192.0.2.1:9").and_then(|_| s.local_addr()))
                .ok()
                .map(|a| a.ip().to_string());
            copy(ip, "Local IP address copied");
        }
        Sys::CopyUuid => copy(uuid(), "UUID copied"),
        Sys::CopyPassword(n) => copy(password(*n), "New password copied"),
        Sys::CopyDate => copy(Some(date_string(false)), "Date copied"),
        Sys::ClearClipboard => (run.bus)(Msg::ClearClipboard),
        Sys::Reindex => (run.bus)(Msg::Reindex),
        Sys::ReloadConfig => {
            (run.bus)(Msg::Reload);
            notify(run, "Chronos", "Settings reloaded.");
        }
        Sys::OpenConfig => {
            let _ = config::load();
            shell_open("notepad.exe", Some(&quote(&config::path().to_string_lossy())));
        }
        Sys::OpenNotes => {
            let p = notes_path();
            if !p.exists() {
                let _ = std::fs::write(&p, "# Chronos notes\n\n");
            }
            shell_open("notepad.exe", Some(&quote(&p.to_string_lossy())));
        }
        Sys::Startup(on) => {
            let ok = set_startup(*on);
            let body = match (*on, ok) {
                (true, true) => "Chronos will start when you sign in.",
                (false, true) => "Chronos will no longer start automatically.",
                (false, false) => "It wasn't set to start automatically.",
                (true, false) => "Windows didn't allow that.",
            };
            notify(run, "Startup", body);
        }
        Sys::QuitChronos => (run.bus)(Msg::Quit),
    }
}
