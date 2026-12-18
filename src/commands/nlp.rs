//! Plain-English command parser: "open settings on right and brave on the left",
//! "close everything except code", "in 10 minutes open spotify" ... Entirely offline.

use crate::platform::apps::{self, App};
use crate::platform::wm::Slot;

pub const LEFT: Slot = Slot::new(0.0, 0.0, 0.5, 1.0);
pub const RIGHT: Slot = Slot::new(0.5, 0.0, 0.5, 1.0);
pub const TOP: Slot = Slot::new(0.0, 0.0, 1.0, 0.5);
pub const BOTTOM: Slot = Slot::new(0.0, 0.5, 1.0, 0.5);
pub const TOP_LEFT: Slot = Slot::new(0.0, 0.0, 0.5, 0.5);
pub const TOP_RIGHT: Slot = Slot::new(0.5, 0.0, 0.5, 0.5);
pub const BOTTOM_LEFT: Slot = Slot::new(0.0, 0.5, 0.5, 0.5);
pub const BOTTOM_RIGHT: Slot = Slot::new(0.5, 0.5, 0.5, 0.5);
pub const CENTER: Slot = Slot::new(0.18, 0.1, 0.64, 0.8);
const THIRD: f32 = 1.0 / 3.0;

#[derive(Clone, Debug)]
pub enum Target {
    App(App),
    Folder {
        name: String,
        path: String,
    },
    File {
        name: String,
        path: String,
    },
    Url {
        name: String,
        url: String,
    },
    /// whatever window was in front when the launcher opened
    Active,
    /// match an already-open window by title or program
    Window(String),
}

impl Target {
    pub fn name(&self) -> String {
        match self {
            Target::App(a) => a.name.clone(),
            Target::Folder { name, .. } | Target::File { name, .. } | Target::Url { name, .. } => name.clone(),
            Target::Active => "this window".into(),
            Target::Window(n) => n.clone(),
        }
    }
    pub fn icon_key(&self) -> String {
        match self {
            Target::App(a) => a.icon_key(),
            Target::Folder { path, .. } | Target::File { path, .. } => format!("path:{path}"),
            Target::Url { url, .. } if url.starts_with("ms-settings:") => "glyph:E713".into(),
            Target::Url { .. } => "glyph:E774".into(),
            _ => "glyph:E737".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Keep,
    At(Slot),
    Max,
    Min,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verb {
    Open,
    /// reposition an existing window, opening the app only if it is not running
    Arrange,
    Close,
    Kill,
    Minimize,
    Maximize,
    Restore,
    Focus,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Screen {
    Current,
    Index(usize),
    Next,
}

#[derive(Clone, Debug)]
pub struct WindowStep {
    pub verb: Verb,
    pub target: Target,
    pub place: Place,
    pub screen: Screen,
    pub new_window: bool,
    pub private: bool,
    /// open this link/file inside the target app
    pub argument: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Sys {
    VolumeSet(u32),
    VolumeStep(i32),
    Mute(bool),
    PlayPause,
    NextTrack,
    PrevTrack,
    BrightnessSet(u32),
    BrightnessStep(i32),
    Lock,
    Sleep,
    Shutdown,
    Restart,
    SignOut,
    EmptyBin,
    Theme(Option<bool>),
    Screenshot,
    CopyIp,
    CopyUuid,
    CopyPassword(usize),
    CopyDate,
    ClearClipboard,
    Reindex,
    ReloadConfig,
    OpenConfig,
    OpenNotes,
    Startup(bool),
    QuitChronos,
}

#[derive(Clone, Debug)]
pub enum Step {
    Window(WindowStep),
    Swap(Option<Target>, Option<Target>),
    CloseAll(Vec<Target>),
    MinimizeAll(Vec<Target>),
    RestoreAll,
    ShowDesktop,
    TileAll,
    Sys(Sys),
    Web { label: String, url: String, place: Place },
    Timer { secs: u64, message: String },
    Later { secs: u64, command: String },
    Note(String),
    SaveWorkspace(String),
    LoadWorkspace(String),
    DeleteWorkspace(String),
    SetRoutine { name: String, body: Option<String> },
    Unknown(String),
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub steps: Vec<Step>,
}

impl Plan {
    pub fn needs_confirm(&self) -> bool {
        self.steps.iter().any(|s| match s {
            Step::Sys(x) => matches!(x, Sys::Shutdown | Sys::Restart | Sys::SignOut | Sys::EmptyBin | Sys::Sleep),
            Step::CloseAll(_) => true,
            Step::Window(w) => w.verb == Verb::Kill,
            // "shutdown in 10 minutes" deserves the same second Enter as "shut down"
            Step::Later { command, .. } => {
                matches!(
                    system(&command.to_ascii_lowercase()),
                    Some(Sys::Shutdown | Sys::Restart | Sys::SignOut | Sys::EmptyBin | Sys::Sleep)
                )
            }
            _ => false,
        })
    }

    pub fn title(&self) -> String {
        let parts: Vec<String> = self.steps.iter().map(describe).collect();
        parts.join("  ·  ")
    }
}

pub fn slot_name(s: Slot) -> String {
    let known: &[(Slot, &str)] = &[
        (LEFT, "left half"),
        (RIGHT, "right half"),
        (TOP, "top half"),
        (BOTTOM, "bottom half"),
        (TOP_LEFT, "top left"),
        (TOP_RIGHT, "top right"),
        (BOTTOM_LEFT, "bottom left"),
        (BOTTOM_RIGHT, "bottom right"),
        (CENTER, "centre"),
        (Slot::new(0.0, 0.0, THIRD, 1.0), "left third"),
        (Slot::new(THIRD, 0.0, THIRD, 1.0), "middle third"),
        (Slot::new(2.0 * THIRD, 0.0, THIRD, 1.0), "right third"),
        (Slot::new(0.0, 0.0, 2.0 * THIRD, 1.0), "left two thirds"),
        (Slot::new(THIRD, 0.0, 2.0 * THIRD, 1.0), "right two thirds"),
    ];
    for (k, n) in known {
        if (k.x - s.x).abs() < 0.01 && (k.y - s.y).abs() < 0.01 && (k.w - s.w).abs() < 0.01 && (k.h - s.h).abs() < 0.01 {
            return n.to_string();
        }
    }
    if (s.h - 0.5).abs() < 0.01 && s.w < 0.99 {
        let v = if s.y < 0.01 { "top" } else { "bottom" };
        let side = if s.x < 0.01 { "left" } else { "right" };
        return format!("{v} {side} {:.0}%", s.w * 100.0);
    }
    let side = if s.x < 0.01 && s.w < 0.99 {
        "left"
    } else if s.x + s.w > 0.99 && s.w < 0.99 {
        "right"
    } else {
        "column"
    };
    format!("{side} {:.0}%", s.w * 100.0)
}

fn place_name(p: Place) -> String {
    match p {
        Place::Keep => String::new(),
        Place::At(s) => format!(" → {}", slot_name(s)),
        Place::Max => " → full screen".into(),
        Place::Min => " → minimised".into(),
    }
}

pub fn human_duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    let mut v = Vec::new();
    if h > 0 {
        v.push(format!("{h} h"));
    }
    if m > 0 {
        v.push(format!("{m} min"));
    }
    if s > 0 || v.is_empty() {
        v.push(format!("{s} s"));
    }
    v.join(" ")
}

pub fn describe(step: &Step) -> String {
    match step {
        Step::Window(w) => {
            let verb = match w.verb {
                Verb::Open => "Open",
                Verb::Arrange => "Move",
                Verb::Close => "Close",
                Verb::Kill => "Force quit",
                Verb::Minimize => "Minimise",
                Verb::Maximize => "Maximise",
                Verb::Restore => "Restore",
                Verb::Focus => "Switch to",
            };
            let screen = match w.screen {
                Screen::Current => String::new(),
                Screen::Index(i) => format!(" on screen {}", i + 1),
                Screen::Next => " on the other screen".into(),
            };
            let extra = match (&w.argument, w.private) {
                (Some(a), _) => format!(" with {a}"),
                (None, true) => " (private)".into(),
                _ => String::new(),
            };
            format!("{verb} {}{extra}{}{screen}", w.target.name(), place_name(w.place))
        }
        Step::Swap(a, b) => match (a, b) {
            (Some(a), Some(b)) => format!("Swap {} and {}", a.name(), b.name()),
            _ => "Swap the two front windows".into(),
        },
        Step::CloseAll(x) | Step::MinimizeAll(x) => {
            let verb = if matches!(step, Step::CloseAll(_)) { "Close" } else { "Minimise" };
            if x.is_empty() {
                format!("{verb} all windows")
            } else {
                format!("{verb} everything except {}", x.iter().map(Target::name).collect::<Vec<_>>().join(", "))
            }
        }
        Step::RestoreAll => "Restore all windows".into(),
        Step::ShowDesktop => "Show the desktop".into(),
        Step::TileAll => "Tile all open windows".into(),
        Step::Sys(s) => match s {
            Sys::VolumeSet(v) => format!("Set volume to {v}%"),
            Sys::VolumeStep(d) => {
                if *d > 0 {
                    "Volume up".into()
                } else {
                    "Volume down".into()
                }
            }
            Sys::Mute(true) => "Mute sound".into(),
            Sys::Mute(false) => "Unmute sound".into(),
            Sys::PlayPause => "Play / pause media".into(),
            Sys::NextTrack => "Next track".into(),
            Sys::PrevTrack => "Previous track".into(),
            Sys::BrightnessSet(v) => format!("Set brightness to {v}%"),
            Sys::BrightnessStep(d) => {
                if *d > 0 {
                    "Brightness up".into()
                } else {
                    "Brightness down".into()
                }
            }
            Sys::Lock => "Lock this PC".into(),
            Sys::Sleep => "Put the PC to sleep".into(),
            Sys::Shutdown => "Shut down".into(),
            Sys::Restart => "Restart".into(),
            Sys::SignOut => "Sign out".into(),
            Sys::EmptyBin => "Empty the Recycle Bin".into(),
            Sys::Theme(Some(true)) => "Switch to dark mode".into(),
            Sys::Theme(Some(false)) => "Switch to light mode".into(),
            Sys::Theme(None) => "Toggle dark / light mode".into(),
            Sys::Screenshot => "Take a screenshot".into(),
            Sys::CopyIp => "Copy local IP address".into(),
            Sys::CopyUuid => "Copy a new UUID".into(),
            Sys::CopyPassword(n) => format!("Copy a random {n}-character password"),
            Sys::CopyDate => "Copy today's date".into(),
            Sys::ClearClipboard => "Clear clipboard history".into(),
            Sys::Reindex => "Rebuild the search index".into(),
            Sys::ReloadConfig => "Reload Chronos settings".into(),
            Sys::OpenConfig => "Edit Chronos settings".into(),
            Sys::OpenNotes => "Open my notes".into(),
            Sys::Startup(true) => "Start Chronos with Windows".into(),
            Sys::Startup(false) => "Stop starting Chronos with Windows".into(),
            Sys::QuitChronos => "Quit Chronos".into(),
        },
        Step::Web { label, place, .. } => format!("{label}{}", place_name(*place)),
        Step::Timer { secs, message } => {
            if message.is_empty() {
                format!("Timer for {}", human_duration(*secs))
            } else {
                format!("Remind me in {}: {message}", human_duration(*secs))
            }
        }
        Step::Later { secs, command } => format!("In {}: {command}", human_duration(*secs)),
        Step::Note(t) => format!("Save note: {t}"),
        Step::SaveWorkspace(n) => format!("Save current layout as “{n}”"),
        Step::LoadWorkspace(n) if n == UNDO => "Put the windows back where they were".into(),
        Step::LoadWorkspace(n) => format!("Restore layout “{n}”"),
        Step::DeleteWorkspace(n) => format!("Delete layout “{n}”"),
        Step::SetRoutine { name, body: Some(b) } => format!("Create command “{name}” = {b}"),
        Step::SetRoutine { name, body: None } => format!("Delete command “{name}”"),
        Step::Unknown(t) => format!("Couldn't find “{t}”"),
    }
}

pub struct Context<'a> {
    pub apps: &'a [App],
    pub routines: &'a [(String, String)],
    pub quicklinks: &'a [(String, String)],
    pub workspaces: Vec<String>,
    pub profile: String,
    /// best file or folder for a spoken name: (path, is_dir)
    pub find_file: &'a dyn Fn(&str) -> Option<(String, bool)>,
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

const SITES: &[(&str, &str)] = &[
    ("youtube", "https://www.youtube.com"),
    ("youtube music", "https://music.youtube.com"),
    ("gmail", "https://mail.google.com"),
    ("google", "https://www.google.com"),
    ("github", "https://github.com"),
    ("reddit", "https://www.reddit.com"),
    ("twitter", "https://x.com"),
    ("x", "https://x.com"),
    ("linkedin", "https://www.linkedin.com"),
    ("instagram", "https://www.instagram.com"),
    ("whatsapp", "https://web.whatsapp.com"),
    ("netflix", "https://www.netflix.com"),
    ("prime video", "https://www.primevideo.com"),
    ("amazon", "https://www.amazon.com"),
    ("wikipedia", "https://www.wikipedia.org"),
    ("chatgpt", "https://chatgpt.com"),
    ("claude", "https://claude.ai"),
    ("gemini", "https://gemini.google.com"),
    ("drive", "https://drive.google.com"),
    ("google drive", "https://drive.google.com"),
    ("google docs", "https://docs.google.com"),
    ("calendar", "https://calendar.google.com"),
    ("maps", "https://maps.google.com"),
    ("stack overflow", "https://stackoverflow.com"),
    ("leetcode", "https://leetcode.com"),
    ("spotify", "https://open.spotify.com"),
    ("discord", "https://discord.com/app"),
    ("twitch", "https://www.twitch.tv"),
    ("canva", "https://www.canva.com"),
    ("figma", "https://www.figma.com"),
    ("notion", "https://www.notion.so"),
];

const SEARCHES: &[(&str, &str, &str)] = &[
    ("search google for ", "Google", "https://www.google.com/search?q={q}"),
    ("search on google for ", "Google", "https://www.google.com/search?q={q}"),
    ("google search ", "Google", "https://www.google.com/search?q={q}"),
    ("google ", "Google", "https://www.google.com/search?q={q}"),
    ("search youtube for ", "YouTube", "https://www.youtube.com/results?search_query={q}"),
    ("youtube search ", "YouTube", "https://www.youtube.com/results?search_query={q}"),
    ("youtube ", "YouTube", "https://www.youtube.com/results?search_query={q}"),
    ("yt ", "YouTube", "https://www.youtube.com/results?search_query={q}"),
    ("search github for ", "GitHub", "https://github.com/search?q={q}"),
    ("github ", "GitHub", "https://github.com/search?q={q}"),
    ("wikipedia ", "Wikipedia", "https://en.wikipedia.org/w/index.php?search={q}"),
    ("wiki ", "Wikipedia", "https://en.wikipedia.org/w/index.php?search={q}"),
    ("search amazon for ", "Amazon", "https://www.amazon.com/s?k={q}"),
    ("amazon ", "Amazon", "https://www.amazon.com/s?k={q}"),
    ("maps ", "Maps", "https://www.google.com/maps/search/{q}"),
    ("directions to ", "Maps", "https://www.google.com/maps/dir//{q}"),
    ("reddit ", "Reddit", "https://www.reddit.com/search/?q={q}"),
    ("stackoverflow ", "Stack Overflow", "https://stackoverflow.com/search?q={q}"),
    ("bing ", "Bing", "https://www.bing.com/search?q={q}"),
    ("search the web for ", "Google", "https://www.google.com/search?q={q}"),
    ("search for ", "Google", "https://www.google.com/search?q={q}"),
    ("define ", "Dictionary", "https://www.google.com/search?q=define+{q}"),
    ("translate ", "Translate", "https://translate.google.com/?sl=auto&text={q}"),
];

const SETTINGS_PAGES: &[(&str, &str)] = &[
    ("wifi", "ms-settings:network-wifi"),
    ("wi fi", "ms-settings:network-wifi"),
    ("network", "ms-settings:network"),
    ("bluetooth", "ms-settings:bluetooth"),
    ("display", "ms-settings:display"),
    ("sound", "ms-settings:sound"),
    ("audio", "ms-settings:sound"),
    ("volume", "ms-settings:sound"),
    ("apps", "ms-settings:appsfeatures"),
    ("startup", "ms-settings:startupapps"),
    ("startup apps", "ms-settings:startupapps"),
    ("default apps", "ms-settings:defaultapps"),
    ("battery", "ms-settings:batterysaver"),
    ("power", "ms-settings:powersleep"),
    ("update", "ms-settings:windowsupdate"),
    ("windows update", "ms-settings:windowsupdate"),
    ("personalization", "ms-settings:personalization"),
    ("background", "ms-settings:personalization-background"),
    ("wallpaper", "ms-settings:personalization-background"),
    ("theme", "ms-settings:themes"),
    ("storage", "ms-settings:storagesense"),
    ("notification", "ms-settings:notifications"),
    ("notifications", "ms-settings:notifications"),
    ("mouse", "ms-settings:mousetouchpad"),
    ("touchpad", "ms-settings:devices-touchpad"),
    ("keyboard", "ms-settings:typing"),
    ("privacy", "ms-settings:privacy"),
    ("account", "ms-settings:yourinfo"),
    ("accounts", "ms-settings:yourinfo"),
    ("time", "ms-settings:dateandtime"),
    ("date", "ms-settings:dateandtime"),
    ("language", "ms-settings:regionlanguage"),
    ("about", "ms-settings:about"),
    ("vpn", "ms-settings:network-vpn"),
    ("night light", "ms-settings:nightlight"),
    ("printer", "ms-settings:printers"),
    ("hotspot", "ms-settings:network-mobilehotspot"),
    ("focus", "ms-settings:quiethours"),
    ("gaming", "ms-settings:gaming-gamebar"),
];

/// The layout saved automatically before each command that moves windows, for "undo".
pub const UNDO: &str = "_undo";

pub fn settings_pages() -> impl Iterator<Item = (&'static str, &'static str)> {
    SETTINGS_PAGES.iter().copied()
}

fn words(s: &str) -> Vec<&str> {
    s.split_whitespace().collect()
}

fn number(w: &str) -> Option<f64> {
    if let Ok(v) = w.parse() {
        return Some(v);
    }
    let names = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];
    if let Some(i) = names.iter().position(|n| *n == w) {
        return Some(i as f64);
    }
    Some(match w {
        "a" | "an" => 1.0,
        "fifteen" => 15.0,
        "twenty" => 20.0,
        "thirty" => 30.0,
        "forty" => 40.0,
        "fifty" => 50.0,
        "sixty" => 60.0,
        "ninety" => 90.0,
        "half" => 0.5,
        _ => return None,
    })
}

fn unit(w: &str) -> Option<f64> {
    Some(match w {
        "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
        "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
        _ => return None,
    })
}

/// Reads a duration starting at `w[0]`: "5 minutes", "1h30m", "half an hour".
fn duration_at(w: &[&str]) -> Option<(u64, usize)> {
    let mut total = 0.0;
    let mut i = 0;
    while i < w.len() {
        let t = w[i];
        // compact form: 90s, 5m, 1h30m
        if t.starts_with(|c: char| c.is_ascii_digit()) && t.ends_with(|c: char| c.is_ascii_alphabetic()) {
            let mut num = String::new();
            let mut un = String::new();
            let mut sum = 0.0;
            let mut ok = true;
            for c in t.chars().chain(std::iter::once('0')) {
                if c.is_ascii_digit() || c == '.' {
                    if !un.is_empty() {
                        match unit(&un) {
                            Some(u) => sum += num.parse::<f64>().unwrap_or(0.0) * u,
                            None => ok = false,
                        }
                        num.clear();
                        un.clear();
                    }
                    num.push(c);
                } else {
                    un.push(c);
                }
            }
            if ok && sum > 0.0 {
                total += sum;
                i += 1;
                continue;
            }
        }
        if t == "half" && w.get(i + 1) == Some(&"an") && w.get(i + 2).and_then(|u| unit(u)).is_some() {
            total += 0.5 * unit(w[i + 2]).unwrap();
            i += 3;
            continue;
        }
        if let (Some(n), Some(u)) = (number(t), w.get(i + 1).and_then(|u| unit(u))) {
            total += n * u;
            i += 2;
            continue;
        }
        if t == "and" && total > 0.0 && w.get(i + 1).and_then(|n| number(n)).is_some() && w.get(i + 2).and_then(|u| unit(u)).is_some() {
            i += 1;
            continue;
        }
        break;
    }
    (1.0..=7.0 * 86_400.0).contains(&total).then_some((total as u64, i))
}

fn strip_politeness(s: &str) -> &str {
    let mut s = s.trim().trim_end_matches(['.', '!', '?']).trim();
    loop {
        let low = s.to_ascii_lowercase();
        let mut cut = None;
        for p in [
            "please ",
            "pls ",
            "can you ",
            "could you ",
            "would you ",
            "hey chronos ",
            "chronos ",
            "i want you to ",
            "i want to ",
            "i wanna ",
            "i need to ",
            "i'd like to ",
            "i would like to ",
            "go ahead and ",
            "help me ",
            "quickly ",
            "hey ",
            "let's ",
            "lets ",
            "kindly ",
            "just ",
            "now ",
            "ok ",
            "okay ",
            "also ",
        ] {
            if low.starts_with(p) {
                cut = Some(p.len());
                break;
            }
        }
        if let Some(n) = cut {
            s = s[n..].trim_start();
            continue;
        }
        let mut tail = None;
        for p in [" please", " pls", " for me", " thanks", " right now"] {
            if low.ends_with(p) {
                tail = Some(p.len());
                break;
            }
        }
        match tail {
            Some(n) => s = s[..s.len() - n].trim_end(),
            None => return s,
        }
    }
}

pub fn parse(input: &str, cx: &Context) -> Option<Plan> {
    parse_depth(input, cx, 0)
}

fn parse_depth(input: &str, cx: &Context, depth: u8) -> Option<Plan> {
    let raw = strip_politeness(input);
    if raw.is_empty() || depth > 3 {
        return None;
    }
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let low = collapsed.to_ascii_lowercase();
    // a question is answered by search, not carried out ("how much disk space is left")
    let first = low.split_whitespace().next().unwrap_or("");
    if matches!(first, "what" | "what's" | "whats" | "how" | "why" | "when" | "where" | "who" | "which" | "is" | "are" | "does" | "do") {
        return None;
    }

    // user-defined routines
    let routine_name = low.strip_prefix("run ").unwrap_or(&low);
    let routine_name = routine_name.strip_suffix(" routine").unwrap_or(routine_name);
    if let Some((_, body)) = cx.routines.iter().find(|(n, _)| n == routine_name) {
        return parse_depth(body, cx, depth + 1);
    }

    if let Some(step) = whole_line(&collapsed, &low, cx) {
        return Some(Plan { steps: vec![step] });
    }

    // "then" and ";" separate independent sentences
    let mut steps = Vec::new();
    let mut inherited: Option<Verb> = None;
    let marked = low.replace(" and then ", ";").replace(", then ", ";").replace(" then ", ";").replace(" after that ", ";");
    let mut offset = 0;
    for segment in marked.split(';') {
        // recover the original spelling of this segment
        let original = match low[offset..].find(segment.trim()) {
            Some(i) => {
                let a = offset + i;
                let b = a + segment.trim().len();
                offset = b;
                &collapsed[a..b]
            }
            None => segment,
        };
        let segment = strip_politeness(segment);
        if segment.is_empty() {
            continue;
        }
        if let Some(s) = whole_line(strip_politeness(original), segment, cx) {
            steps.push(s);
            continue;
        }
        let part = parse_segment(segment, cx, &mut inherited)?;
        steps.extend(part);
    }
    if steps.is_empty() || steps.iter().all(|s| matches!(s, Step::Unknown(_))) {
        return None;
    }
    Some(Plan { steps })
}

/// Commands whose free text must not be split on "and".
fn whole_line(raw: &str, low: &str, cx: &Context) -> Option<Step> {
    let w = words(low);
    if w.is_empty() {
        return None;
    }
    let tail = |prefix: &str| -> Option<&str> { low.strip_prefix(prefix).map(|_| raw[prefix.len()..].trim()).filter(|t| !t.is_empty()) };

    // routines
    for p in ["create routine ", "add routine ", "new routine ", "create command ", "create alias ", "alias ", "routine "] {
        if let Some(rest) = tail(p) {
            for sep in [" = ", ": ", " as ", "=", " to do "] {
                if let Some((n, b)) = rest.split_once(sep)
                    && !n.trim().is_empty()
                    && !b.trim().is_empty()
                {
                    return Some(Step::SetRoutine { name: n.trim().to_lowercase(), body: Some(b.trim().to_string()) });
                }
            }
        }
    }
    for p in ["delete routine ", "remove routine ", "delete command ", "delete alias "] {
        if let Some(rest) = tail(p) {
            return Some(Step::SetRoutine { name: rest.to_lowercase(), body: None });
        }
    }

    // workspaces
    for p in [
        "save workspace as ",
        "save layout as ",
        "save this layout as ",
        "save this workspace as ",
        "save current layout as ",
        "save workspace ",
        "save layout ",
        "remember this layout as ",
    ] {
        if let Some(n) = tail(p) {
            return Some(Step::SaveWorkspace(n.to_lowercase()));
        }
    }
    for p in ["delete workspace ", "delete layout ", "remove workspace ", "remove layout "] {
        if let Some(n) = tail(p) {
            return Some(Step::DeleteWorkspace(n.to_lowercase()));
        }
    }
    for p in [
        "load workspace ",
        "load layout ",
        "open workspace ",
        "open layout ",
        "restore workspace ",
        "restore layout ",
        "apply layout ",
        "workspace ",
    ] {
        if let Some(n) = tail(p) {
            let n = n.to_lowercase();
            if cx.workspaces.contains(&n) {
                return Some(Step::LoadWorkspace(n));
            }
        }
    }
    for n in &cx.workspaces {
        let hit = ["load ", "open ", "restore ", "switch to ", ""]
            .iter()
            .any(|p| low == format!("{p}{n} workspace") || low == format!("{p}{n} layout"));
        if hit {
            return Some(Step::LoadWorkspace(n.clone()));
        }
    }

    // notes
    for p in ["note: ", "note that ", "add note ", "take a note ", "new note ", "jot down ", "jot ", "note "] {
        if let Some(t) = tail(p) {
            return Some(Step::Note(t.to_string()));
        }
    }

    // timers and reminders
    if let Some(s) = timer(raw, low) {
        return Some(s);
    }

    // "wifi settings" on its own
    if let Some(page) = low.strip_suffix(" settings").or_else(|| low.strip_suffix(" setting"))
        && SETTINGS_PAGES.iter().any(|(n, _)| *n == page)
        && let Target::Url { name, url } = resolve(low, cx, false)
    {
        return Some(Step::Window(WindowStep {
            verb: Verb::Open,
            target: Target::Url { name, url },
            place: Place::Keep,
            screen: Screen::Current,
            new_window: false,
            private: false,
            argument: None,
        }));
    }

    // "look up the weather on google", "search lofi on youtube", "find cats on reddit"
    for lead in ["look up ", "lookup ", "search for ", "search ", "find ", "look for "] {
        let Some(rest) = tail(lead) else { continue };
        let rest_low = rest.to_ascii_lowercase();
        for (prefix, name, template) in SEARCHES {
            let engine = prefix.trim_end();
            if engine.contains(' ') {
                continue;
            }
            for glue in [" on ", " in ", " using ", " with "] {
                if let Some(q) = rest_low.strip_suffix(&format!("{glue}{engine}")).map(|q| &rest[..q.len()])
                    && !q.trim().is_empty()
                {
                    let q = q.trim();
                    return Some(Step::Web {
                        label: format!("Search {name} for “{q}”"),
                        url: template.replace("{q}", &url_encode(q)),
                        place: Place::Keep,
                    });
                }
            }
        }
    }

    // web searches
    let whole_app = apps::find(cx.apps, low).is_some_and(|(_, s)| s >= 90);
    if !whole_app {
        for (keyword, template) in cx.quicklinks {
            if let Some(q) = tail(&format!("{keyword} ")) {
                return Some(Step::Web {
                    label: format!("{keyword}: {q}"),
                    url: template.replace("{q}", &url_encode(q)),
                    place: Place::Keep,
                });
            }
        }
        for (prefix, name, template) in SEARCHES {
            let Some(mut q) = tail(prefix) else { continue };
            // "youtube on the right" is a window command, not a search
            let mut rest = words(&low[prefix.len()..]).iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let place = take_place(&mut rest);
            if rest.is_empty() || rest.iter().all(|r| FILLER.contains(&r.as_str())) {
                continue;
            }
            // "google chrome and notepad side by side" is about apps
            if *prefix == "google " && apps::find(cx.apps, &format!("google {}", rest[0])).is_some_and(|(_, s)| s >= 90) {
                continue;
            }
            let mut place_final = Place::Keep;
            if place != Place::Keep
                && let Some(i) = [" on the ", " on ", " to the "].iter().filter_map(|m| q.to_ascii_lowercase().rfind(m)).max()
            {
                q = q[..i].trim();
                place_final = place;
            }
            return Some(Step::Web {
                label: format!("Search {name} for “{q}”"),
                url: template.replace("{q}", &url_encode(q)),
                place: place_final,
            });
        }
    }

    // window-wide commands, which may carry an "except a and b" list
    let (head, except) =
        match [" except for ", " except ", " but not ", " apart from ", " other than ", " but "].iter().find_map(|m| low.split_once(m)) {
            Some((h, e)) => (h, Some(e)),
            None => (low, None),
        };
    let exceptions = || -> Vec<Target> {
        except
            .map(|e| {
                e.replace(" and ", ",")
                    .replace('&', ",")
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| resolve(s, cx, true))
                    .collect()
            })
            .unwrap_or_default()
    };
    let head_owned = format!(" {head} ").replace(" my ", " ").replace(" the ", " ").replace(" all of ", " all ").replace(" of ", " ");
    let head = head_owned.trim();
    match head {
        "undo"
        | "undo that"
        | "undo it"
        | "undo last"
        | "undo last command"
        | "put it back"
        | "put them back"
        | "put everything back"
        | "put back"
        | "put windows back"
        | "revert"
        | "go back"
        | "change it back"
        | "undo layout"
        | "previous layout" => {
            return Some(Step::LoadWorkspace(UNDO.into()));
        }
        "close all" | "close everything" | "close all windows" | "close all apps" | "quit all apps" | "quit everything" => {
            return Some(Step::CloseAll(exceptions()));
        }
        "minimize all"
        | "minimize windows"
        | "minimise windows"
        | "hide windows"
        | "minimise all"
        | "minimize everything"
        | "minimise everything"
        | "minimize all windows"
        | "hide all"
        | "hide everything"
        | "hide all windows"
        | "clear the screen"
        | "clear my screen" => {
            return Some(Step::MinimizeAll(exceptions()));
        }
        "show desktop" | "show the desktop" | "go to desktop" | "show me desktop" | "desktop" => return Some(Step::ShowDesktop),
        "restore all" | "restore everything" | "restore all windows" | "unminimize all" | "bring everything back" => {
            return Some(Step::RestoreAll);
        }
        "tile all"
        | "tile all windows"
        | "tile windows"
        | "arrange all"
        | "arrange windows"
        | "tile everything"
        | "arrange all windows"
        | "organize windows"
        | "organise windows"
        | "tile"
        | "tile them"
        | "arrange them"
        | "sort windows"
        | "organize my windows"
        | "tidy up"
        | "tidy windows" => {
            return Some(Step::TileAll);
        }
        _ => {}
    }
    for p in
        ["focus mode on ", "focus mode with ", "focus mode ", "zen mode ", "only show ", "minimize all but ", "minimize everything but "]
    {
        if let Some(rest) = low.strip_prefix(p) {
            let keep = rest.replace(" and ", ",").split(',').map(|s| resolve(s.trim(), cx, true)).collect();
            return Some(Step::MinimizeAll(keep));
        }
    }
    if w[0] == "swap" {
        if low == "swap" || low == "swap windows" || low == "swap them" || low == "swap sides" || low == "swap screens" {
            return Some(Step::Swap(None, None));
        }
        let rest = low[4..].trim();
        if let Some((a, b)) = [" and ", " with ", " & ", ", "].iter().find_map(|m| rest.split_once(m)) {
            return Some(Step::Swap(Some(resolve(a, cx, true)), Some(resolve(b, cx, true))));
        }
    }
    system(low).map(Step::Sys)
}

fn timer(raw: &str, low: &str) -> Option<Step> {
    let w = words(low);
    let orig = words(raw);
    let text = |a: usize, b: usize| orig.get(a..b).map(|s| s.join(" ")).unwrap_or_default();
    let skip = |i: &mut usize, list: &[&str]| {
        while w.get(*i).is_some_and(|x| list.contains(x)) {
            *i += 1;
        }
    };
    // "remind me in 5 minutes to X" / "remind me to X in 5 minutes"
    if low.starts_with("remind me ") || low.starts_with("reminder ") {
        let start = if w[0] == "remind" { 2 } else { 1 };
        for i in start..w.len() {
            let d = if w[i] == "in" || w[i] == "after" { duration_at(&w[i + 1..]) } else { None };
            if let Some((secs, used)) = d {
                let mut after = i + 1 + used;
                skip(&mut after, &["to", "that", "about"]);
                let mut a = start;
                skip(&mut a, &["to", "that", "about"]);
                let message = if a < i { text(a, i) } else { text(after, w.len()) };
                return Some(Step::Timer { secs, message });
            }
        }
        return None;
    }
    // a focus session in the pomodoro style
    if matches!(low, "pomodoro" | "start pomodoro" | "start a pomodoro" | "focus timer" | "start focus timer") {
        return Some(Step::Timer { secs: 25 * 60, message: "Focus session done. Take a five minute break.".into() });
    }
    // "set a timer for 10 minutes", "timer 5m tea"
    let mut i = 0;
    skip(&mut i, &["set", "start", "create", "a", "an", "new"]);
    if matches!(w.get(i), Some(&"timer") | Some(&"countdown")) {
        i += 1;
        skip(&mut i, &["for", "of"]);
        if let Some((secs, used)) = duration_at(&w[i..]).or_else(|| w.get(i).and_then(|n| n.parse::<u64>().ok()).map(|m| (m * 60, 1))) {
            let mut rest = i + used;
            skip(&mut rest, &["for", "to", "called", "named"]);
            return Some(Step::Timer { secs, message: text(rest, w.len()) });
        }
    }
    // "10 minute timer"
    if w.last() == Some(&"timer")
        && w.len() >= 2
        && let Some((secs, used)) = duration_at(&w[..w.len() - 1])
        && used == w.len() - 1
    {
        return Some(Step::Timer { secs, message: String::new() });
    }
    // "in 10 minutes open spotify" / "open spotify in 10 minutes"
    if (w[0] == "in" || w[0] == "after")
        && let Some((secs, used)) = duration_at(&w[1..])
    {
        let from = 1 + used;
        if from < w.len() {
            if w[from] == "remind" {
                let mut m = from + 1;
                skip(&mut m, &["me", "to", "that", "about"]);
                return Some(Step::Timer { secs, message: text(m, w.len()) });
            }
            return Some(Step::Later { secs, command: text(from, w.len()) });
        }
    }
    for i in 1..w.len() {
        if (w[i] == "in" || w[i] == "after")
            && (verb_of(&w[..1]).is_some() || system(&w[..i].join(" ")).is_some())
            && let Some((secs, used)) = duration_at(&w[i + 1..])
            && i + 1 + used == w.len()
        {
            return Some(Step::Later { secs, command: text(0, i) });
        }
    }
    None
}

fn system(low: &str) -> Option<Sys> {
    let cleaned: Vec<&str> =
        words(low).into_iter().filter(|w| !matches!(*w, "the" | "my" | "please" | "to" | "a" | "this" | "turn" | "set" | "make")).collect();
    let s = cleaned.join(" ");
    let s = s.trim_end_matches('%');
    // "turn on dark mode", "switch off the sound", "disable dark mode", "dark mode off"
    let on_off = [("on ", true), ("off ", false), ("enable ", true), ("disable ", false), ("activate ", true), ("deactivate ", false)]
        .iter()
        .find_map(|(p, v)| s.strip_prefix(p).map(|r| (r, *v)))
        .or_else(|| s.strip_suffix(" on").map(|r| (r, true)))
        .or_else(|| s.strip_suffix(" off").map(|r| (r, false)));
    if let Some((what, on)) = on_off {
        match what.trim() {
            "dark mode" | "dark theme" | "night mode" => return Some(Sys::Theme(Some(on))),
            "light mode" | "light theme" => return Some(Sys::Theme(Some(!on))),
            "sound" | "volume" | "audio" | "speakers" | "speaker" => return Some(Sys::Mute(!on)),
            "mute" => return Some(Sys::Mute(on)),
            "start with windows" | "startup" | "run at startup" => return Some(Sys::Startup(on)),
            _ => {}
        }
    }
    let last_num = cleaned.last().and_then(|w| w.trim_end_matches('%').parse::<u32>().ok()).map(|n| n.min(100));
    for p in ["volume", "sound", "sound volume", "volume at"] {
        if s.strip_prefix(p).is_some_and(|r| r.trim().parse::<u32>().is_ok()) {
            return last_num.map(Sys::VolumeSet);
        }
    }
    if s.starts_with("brightness") && last_num.is_some() && cleaned.len() <= 3 {
        return last_num.map(Sys::BrightnessSet);
    }
    let pc = |base: &str| -> bool {
        s == base || ["pc", "computer", "laptop", "screen", "system", "machine", "windows"].iter().any(|n| s == format!("{base} {n}"))
    };
    Some(match s {
        "volume up" | "up volume" | "louder" | "increase volume" | "raise volume" | "it up" | "volume higher" | "more volume"
        | "sound up" | "up sound" | "louder please" => Sys::VolumeStep(10),
        "volume down" | "down volume" | "quieter" | "decrease volume" | "lower volume" | "softer" | "it down" | "volume lower"
        | "less volume" | "sound down" | "down sound" => Sys::VolumeStep(-10),
        "max volume" | "volume max" | "full volume" => Sys::VolumeSet(100),
        "mute" | "mute volume" | "mute sound" | "silence" | "mute audio" => Sys::Mute(true),
        "unmute" | "unmute volume" | "unmute sound" | "unmute audio" => Sys::Mute(false),
        "play" | "pause" | "play pause" | "pause music" | "play music" | "resume music" | "pause song" | "pause video" => Sys::PlayPause,
        "next song" | "next track" | "skip song" | "skip track" | "skip" | "skip this song" | "next" | "skip this track" => Sys::NextTrack,
        "previous song" | "previous track" | "last song" | "prev song" | "prev track" | "go back song" | "back song" | "last track"
        | "previous" | "song before" => Sys::PrevTrack,
        "brightness up"
        | "increase brightness"
        | "brighter"
        | "raise brightness"
        | "screen brighter"
        | "brighter screen"
        | "increase screen brightness"
        | "screen brightness up" => Sys::BrightnessStep(15),
        "brightness down"
        | "decrease brightness"
        | "dimmer"
        | "lower brightness"
        | "dim screen"
        | "dim"
        | "screen dimmer"
        | "dimmer screen"
        | "screen darker"
        | "darker screen"
        | "darker"
        | "screen brightness down" => Sys::BrightnessStep(-15),
        "max brightness" | "full brightness" => Sys::BrightnessSet(100),
        "go sleep" | "put pc sleep" | "put laptop sleep" | "put computer sleep" => Sys::Sleep,
        "empty recycle bin" | "empty trash" | "empty bin" | "clear recycle bin" => Sys::EmptyBin,
        "dark mode" | "dark mode on" | "enable dark mode" | "switch dark mode" | "dark theme" => Sys::Theme(Some(true)),
        "light mode" | "light mode on" | "enable light mode" | "switch light mode" | "light theme" | "dark mode off" => {
            Sys::Theme(Some(false))
        }
        "toggle theme" | "toggle dark mode" | "switch theme" => Sys::Theme(None),
        "screenshot" | "take screenshot" | "capture screen" | "screen capture" => Sys::Screenshot,
        "ip" | "ip address" | "copy ip" | "what is ip" | "show ip" | "what's ip" | "copy ip address" | "what is ip address"
        | "what's ip address" | "whats ip" | "show ip address" => Sys::CopyIp,
        "uuid" | "guid" | "generate uuid" | "new uuid" | "copy uuid" => Sys::CopyUuid,
        "generate password" | "new password" | "random password" => Sys::CopyPassword(20),
        "copy date" | "copy today's date" | "copy todays date" => Sys::CopyDate,
        "clear clipboard" | "clear clipboard history" => Sys::ClearClipboard,
        "reindex" | "rebuild index" | "refresh index" | "index files" => Sys::Reindex,
        "reload settings" | "reload config" => Sys::ReloadConfig,
        "edit chronos settings" | "chronos config" | "edit settings file" | "open settings file" => Sys::OpenConfig,
        "open notes" | "notes file" | "my notes" | "show notes" => Sys::OpenNotes,
        "start with windows" | "enable startup" | "launch at startup" | "run at startup" => Sys::Startup(true),
        "disable startup" | "don't start with windows" | "remove startup" => Sys::Startup(false),
        "quit chronos" | "exit chronos" | "close chronos" => Sys::QuitChronos,
        _ => {
            if let Some(n) = s.strip_prefix("generate password ").and_then(|n| n.parse::<usize>().ok()) {
                Sys::CopyPassword(n.clamp(6, 128))
            } else if pc("lock") {
                Sys::Lock
            } else if pc("sleep") {
                Sys::Sleep
            } else if pc("shutdown") || pc("shut down") || pc("power off") {
                Sys::Shutdown
            } else if pc("restart") || pc("reboot") {
                Sys::Restart
            } else if pc("sign out") || pc("log out") || pc("logout") || pc("log off") {
                Sys::SignOut
            } else {
                return None;
            }
        }
    })
}

fn verb_of(w: &[&str]) -> Option<(Verb, usize)> {
    let two = if w.len() >= 2 { format!("{} {}", w[0], w[1]) } else { String::new() };
    match two.as_str() {
        "bring up" | "fire up" | "pull up" | "boot up" | "open up" => return Some((Verb::Open, 2)),
        "switch to" | "go to" | "jump to" | "focus on" => return Some((Verb::Focus, 2)),
        "force quit" | "force close" | "end task" => return Some((Verb::Kill, 2)),
        "full screen" if w.len() > 2 => return Some((Verb::Maximize, 2)),
        _ => {}
    }
    Some((
        match *w.first()? {
            "open" | "launch" | "start" | "run" | "show" | "load" | "use" | "get" => Verb::Open,
            "move" | "snap" | "put" | "place" | "send" | "throw" | "drag" | "dock" | "pin" | "keep" | "make" | "set" => Verb::Arrange,
            "close" | "quit" | "exit" => Verb::Close,
            "kill" | "terminate" => Verb::Kill,
            "minimize" | "minimise" | "hide" => Verb::Minimize,
            "maximize" | "maximise" | "fullscreen" => Verb::Maximize,
            "restore" | "unminimize" => Verb::Restore,
            "focus" | "switch" => Verb::Focus,
            _ => return None,
        },
        1,
    ))
}

const FILLER: &[&str] = &[
    "the",
    "a",
    "an",
    "my",
    "on",
    "to",
    "at",
    "in",
    "of",
    "side",
    "half",
    "screen",
    "part",
    "section",
    "corner",
    "and",
    "app",
    "application",
    "program",
    "window",
    "up",
    "it's",
    "its",
    "onto",
    "into",
    "me",
];

/// Finds and removes a position phrase ("on the left", "top right corner", "left two thirds").
fn take_place(w: &mut Vec<String>) -> Place {
    let joined = format!(" {} ", w.join(" "));
    let mut text = joined
        .replace(" top-left ", " top left ")
        .replace(" top-right ", " top right ")
        .replace(" bottom-left ", " bottom left ")
        .replace(" bottom-right ", " bottom right ")
        .replace(" upper ", " top ")
        .replace(" lower ", " bottom ")
        .replace(" rhs ", " right ")
        .replace(" lhs ", " left ")
        .replace(" 2/3 ", " two thirds ")
        .replace(" 1/3 ", " third ")
        .replace(" two-thirds ", " two thirds ");

    let table: &[(&str, Place)] = &[
        (" left two thirds ", Place::At(Slot::new(0.0, 0.0, 2.0 * THIRD, 1.0))),
        (" right two thirds ", Place::At(Slot::new(THIRD, 0.0, 2.0 * THIRD, 1.0))),
        (" two thirds left ", Place::At(Slot::new(0.0, 0.0, 2.0 * THIRD, 1.0))),
        (" two thirds right ", Place::At(Slot::new(THIRD, 0.0, 2.0 * THIRD, 1.0))),
        (" left third ", Place::At(Slot::new(0.0, 0.0, THIRD, 1.0))),
        (" right third ", Place::At(Slot::new(2.0 * THIRD, 0.0, THIRD, 1.0))),
        (" middle third ", Place::At(Slot::new(THIRD, 0.0, THIRD, 1.0))),
        (" center third ", Place::At(Slot::new(THIRD, 0.0, THIRD, 1.0))),
        (" top left ", Place::At(TOP_LEFT)),
        (" left top ", Place::At(TOP_LEFT)),
        (" top right ", Place::At(TOP_RIGHT)),
        (" right top ", Place::At(TOP_RIGHT)),
        (" bottom left ", Place::At(BOTTOM_LEFT)),
        (" left bottom ", Place::At(BOTTOM_LEFT)),
        (" bottom right ", Place::At(BOTTOM_RIGHT)),
        (" right bottom ", Place::At(BOTTOM_RIGHT)),
        (" full screen ", Place::Max),
        (" fullscreen ", Place::Max),
        (" full-screen ", Place::Max),
        (" maximized ", Place::Max),
        (" maximised ", Place::Max),
        (" minimized ", Place::Min),
        (" minimised ", Place::Min),
        (" in the background ", Place::Min),
        (" centered ", Place::At(CENTER)),
        (" centred ", Place::At(CENTER)),
        (" center ", Place::At(CENTER)),
        (" centre ", Place::At(CENTER)),
        (" middle ", Place::At(CENTER)),
        (" left ", Place::At(LEFT)),
        (" right ", Place::At(RIGHT)),
        (" top ", Place::At(TOP)),
        (" bottom ", Place::At(BOTTOM)),
    ];
    let mut found = Place::Keep;
    for (pat, place) in table {
        if let Some(i) = text.find(pat) {
            found = *place;
            text.replace_range(i..i + pat.len(), " § ");
            break;
        }
    }
    if found == Place::Keep {
        return found;
    }
    // "bottom left two thirds": a vertical word narrows a side placement
    if let Place::At(s) = found
        && s.h > 0.99
        && s.w < 0.99
    {
        for (word, y) in [(" top § ", 0.0), (" bottom § ", 0.5)] {
            if text.contains(word) {
                text = text.replacen(word, " § ", 1);
                found = Place::At(Slot::new(s.x, y, s.w, 0.5));
                break;
            }
        }
    }
    let mut out: Vec<String> = text.split_whitespace().map(str::to_string).collect();
    let at = out.iter().position(|x| x == "§").unwrap_or(0);

    // "70% left" / "left 30 percent"
    let mut percent = None;
    for i in 0..out.len() {
        let v = if let Some(n) = out[i].strip_suffix('%') {
            n.parse::<f32>().ok()
        } else if out.get(i + 1).is_some_and(|n| n == "percent") {
            out[i].parse::<f32>().ok()
        } else {
            None
        };
        if let Some(v) = v.filter(|v| (10.0..=90.0).contains(v)) {
            percent = Some(v / 100.0);
            if out.get(i + 1).is_some_and(|n| n == "percent") {
                out.remove(i + 1);
            }
            out.remove(i);
            break;
        }
    }
    if let (Some(p), Place::At(s)) = (percent, found) {
        found = Place::At(if s == LEFT {
            Slot::new(0.0, 0.0, p, 1.0)
        } else if s == RIGHT {
            Slot::new(1.0 - p, 0.0, p, 1.0)
        } else if s == TOP {
            Slot::new(0.0, 0.0, 1.0, p)
        } else if s == BOTTOM {
            Slot::new(0.0, 1.0 - p, 1.0, p)
        } else {
            s
        });
    }

    // drop the marker and the glue words around it
    let at = out.iter().position(|x| x == "§").unwrap_or(at.min(out.len()));
    if at < out.len() {
        out.remove(at);
        while at < out.len() && matches!(out[at].as_str(), "side" | "half" | "screen" | "part" | "corner" | "of" | "section") {
            out.remove(at);
        }
        let mut i = at;
        while i > 0 && matches!(out[i - 1].as_str(), "on" | "the" | "to" | "at" | "in" | "a" | "its" | "onto" | "as") {
            out.remove(i - 1);
            i -= 1;
        }
    }
    *w = out;
    found
}

fn take_screen(w: &mut Vec<String>) -> Screen {
    let mut result = Screen::Current;
    let mut i = 0;
    while i < w.len() {
        if matches!(w[i].as_str(), "monitor" | "screen" | "display") {
            let before = i.checked_sub(1).map(|j| w[j].as_str()).unwrap_or("");
            let after = w.get(i + 1).and_then(|n| n.parse::<usize>().ok());
            let screen = match before {
                "first" | "1st" | "primary" | "main" => Some(Screen::Index(0)),
                "second" | "2nd" | "secondary" | "external" => Some(Screen::Index(1)),
                "third" | "3rd" => Some(Screen::Index(2)),
                "other" | "next" | "another" => Some(Screen::Next),
                _ => None,
            };
            let (s, from, to) = match (screen, after) {
                (Some(s), _) => (Some(s), i - 1, i + 1),
                (None, Some(n)) if n >= 1 => (Some(Screen::Index(n - 1)), i, i + 2),
                _ => (None, 0, 0),
            };
            if let Some(s) = s {
                let mut from = from;
                while from > 0 && matches!(w[from - 1].as_str(), "on" | "the" | "to" | "my") {
                    from -= 1;
                }
                w.drain(from..to);
                result = s;
                i = from;
                continue;
            }
        }
        i += 1;
    }
    result
}

fn looks_like_url(s: &str) -> bool {
    if s.contains(' ') {
        return false;
    }
    if s.starts_with("http://") || s.starts_with("https://") || s.starts_with("www.") {
        return true;
    }
    let host = s.split('/').next().unwrap_or("");
    match host.rsplit_once('.') {
        Some((a, tld)) => {
            !a.is_empty()
                && ["com", "org", "net", "io", "dev", "ai", "app", "in", "co", "edu", "gov", "tv", "me", "gg", "xyz", "so"].contains(&tld)
        }
        None => false,
    }
}

fn as_url(s: &str) -> Option<(String, String)> {
    if looks_like_url(s) {
        let url = if s.starts_with("http") { s.to_string() } else { format!("https://{s}") };
        return Some((s.to_string(), url));
    }
    SITES.iter().find(|(n, _)| *n == s).map(|(n, u)| {
        let mut name = n.to_string();
        if let Some(f) = name.get_mut(..1) {
            f.make_ascii_uppercase();
        }
        (name, u.to_string())
    })
}

/// Turns a spoken name into something we can open or act on.
fn resolve(phrase: &str, cx: &Context, window_op: bool) -> Target {
    let p = phrase.trim().trim_matches(['"', '\'']);
    let p = p.strip_prefix("the ").unwrap_or(p).strip_prefix("my ").unwrap_or(p.strip_prefix("the ").unwrap_or(p));
    if matches!(p, "this" | "it" | "this window" | "current window" | "current" | "active window" | "that" | "window" | "") {
        return Target::Active;
    }
    if looks_like_url(p) {
        let (name, url) = as_url(p).unwrap();
        return Target::Url { name, url };
    }
    let folder = |name: &str, sub: &str| {
        let direct = format!("{}\\{sub}", cx.profile);
        let cloud = format!("{}\\OneDrive\\{sub}", cx.profile);
        let path = if std::path::Path::new(&direct).exists() || sub.is_empty() { direct } else { cloud };
        Target::Folder { name: name.to_string(), path }
    };
    let bare = p.strip_suffix(" folder").unwrap_or(p);
    match bare {
        "downloads" | "download" => return folder("Downloads", "Downloads"),
        "documents" => return folder("Documents", "Documents"),
        "desktop" => return folder("Desktop", "Desktop"),
        "pictures" => return folder("Pictures", "Pictures"),
        "videos" => return folder("Videos", "Videos"),
        "music folder" => return folder("Music", "Music"),
        "home" | "home folder" | "user folder" => return folder("Home", ""),
        "recycle bin" | "trash" => {
            return Target::Url { name: "Recycle Bin".into(), url: "shell:RecycleBinFolder".into() };
        }
        _ => {}
    }
    if bare.len() == 7 && bare.ends_with(" drive") && bare.as_bytes()[0].is_ascii_alphabetic() {
        let d = bare[..1].to_uppercase();
        return Target::Folder { name: format!("{d}: drive"), path: format!("{d}:\\") };
    }
    // "wifi settings", "bluetooth settings"
    if let Some(page) = p.strip_suffix(" settings").or_else(|| p.strip_suffix(" setting"))
        && let Some((_, uri)) = SETTINGS_PAGES.iter().find(|(n, _)| *n == page)
    {
        let mut name = page.to_string();
        if let Some(f) = name.get_mut(..1) {
            f.make_ascii_uppercase();
        }
        return Target::Url { name: format!("{name} settings"), url: uri.to_string() };
    }
    let app = apps::find(cx.apps, p);
    if let Some((a, s)) = app
        && s >= 58
    {
        return Target::App(a.clone());
    }
    // "notepad take", "me file explorer": an app name with extra words around it
    if let Some(a) = app_within(cx.apps, p) {
        return Target::App(a.clone());
    }
    if window_op {
        return Target::Window(p.to_string());
    }
    if let Some((name, url)) = as_url(p) {
        return Target::Url { name, url };
    }
    if let Some((a, s)) = app
        && s >= 45
    {
        return Target::App(a.clone());
    }
    if p.len() >= 3
        && let Some((path, dir)) = (cx.find_file)(bare)
        && names_all(&path, bare)
    {
        let name = path.rsplit('\\').find(|s| !s.is_empty()).unwrap_or(&path).to_string();
        return if dir { Target::Folder { name, path } } else { Target::File { name, path } };
    }
    Target::Window(p.to_string())
}

/// Words too general to name an app on their own.
const GENERIC: &[&str] = &[
    "screen",
    "window",
    "windows",
    "music",
    "sound",
    "volume",
    "brightness",
    "mode",
    "dark",
    "light",
    "file",
    "files",
    "folder",
    "app",
    "apps",
    "new",
    "the",
    "this",
    "that",
    "take",
    "half",
    "side",
    "song",
    "video",
    "game",
    "games",
    "web",
    "page",
];

/// The best-known app named by part of `phrase`, for phrases with extra words around the name.
fn app_within<'a>(list: &'a [App], phrase: &str) -> Option<&'a App> {
    let w: Vec<&str> = phrase.split_whitespace().collect();
    for len in (1..w.len()).rev() {
        let mut best: Option<(&App, i32)> = None;
        for start in 0..=w.len() - len {
            let span = &w[start..start + len];
            if span.iter().all(|x| FILLER.contains(x) || GENERIC.contains(x)) {
                continue;
            }
            if len == 1 && (span[0].len() < 4 || GENERIC.contains(&span[0])) {
                continue;
            }
            if let Some((a, s)) = apps::find(list, &span.join(" "))
                && s >= 85
                && best.is_none_or(|b| s > b.1)
            {
                best = Some((a, s));
            }
        }
        if let Some((a, _)) = best {
            return Some(a);
        }
    }
    None
}

/// Whether a file's name contains every meaningful word that was typed, so a loose
/// phrase such as "the screen brighter" never opens an unrelated file.
fn names_all(path: &str, typed: &str) -> bool {
    let name = apps::norm(path.trim_end_matches('\\').rsplit('\\').next().unwrap_or(path));
    apps::norm(typed).split_whitespace().filter(|w| !FILLER.contains(w)).all(|w| name.contains(w))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Layout {
    None,
    Split,
    Grid,
    Rows,
}

fn parse_segment(segment: &str, cx: &Context, inherited: &mut Option<Verb>) -> Option<Vec<Step>> {
    let mut text = format!(" {segment} ");
    let mut layout = Layout::None;
    for (pat, l) in [
        (" side by side ", Layout::Split),
        (" side-by-side ", Layout::Split),
        (" split screen ", Layout::Split),
        (" split-screen ", Layout::Split),
        (" splitscreen ", Layout::Split),
        (" in split view ", Layout::Split),
        (" in a split ", Layout::Split),
        (" in a grid ", Layout::Grid),
        (" in grid ", Layout::Grid),
        (" as a grid ", Layout::Grid),
        (" in columns ", Layout::Split),
        (" in thirds ", Layout::Split),
        (" in quarters ", Layout::Grid),
        (" stacked ", Layout::Rows),
        (" in rows ", Layout::Rows),
        (" top and bottom ", Layout::Rows),
        (" left and right ", Layout::Split),
    ] {
        if text.contains(pat) {
            text = text.replace(pat, " ");
            layout = l;
        }
    }
    for p in [" split ", " tile ", " grid ", " arrange "] {
        if text.starts_with(p) {
            text = text.replacen(p, " ", 1);
            if layout == Layout::None {
                layout = if p == " grid " { Layout::Grid } else { Layout::Split };
            }
        }
    }
    for p in [" next to ", " beside ", " alongside ", " | "] {
        if text.contains(p) {
            text = text.replace(p, ",");
            if layout == Layout::None {
                layout = Layout::Split;
            }
        }
    }
    if layout != Layout::None {
        text = text.replace(" with ", ",").replace(" vs ", ",").replace(" and ", ",");
    }
    // a name that itself contains "and" stays whole when it is a known app
    let text = text.replace(" and ", ",").replace(" & ", ",").replace(" + ", ",").replace(" also ", ",").replace(" plus ", ",");

    let text = split_after_places(&text);

    let mut windows: Vec<(WindowStep, bool)> = Vec::new(); // (step, had explicit verb)
    let mut others: Vec<(usize, Step)> = Vec::new();
    let mut any_verb = false;
    for clause in text.split(',') {
        let clause = strip_politeness(clause);
        if clause.is_empty() {
            continue;
        }
        if let Some(s) = system(clause) {
            others.push((windows.len(), Step::Sys(s)));
            any_verb = true;
            continue;
        }
        if let Some(s) = whole_line(clause, clause, cx) {
            others.push((windows.len(), s));
            any_verb = true;
            continue;
        }
        let mut w: Vec<String> = words(clause).iter().map(|s| s.to_string()).collect();
        while w.first().is_some_and(|x| matches!(x.as_str(), "and" | "then" | "also")) {
            w.remove(0);
        }
        // the verb may follow a position: "on the left open brave"
        let mut verb = None;
        for i in 0..w.len() {
            let refs: Vec<&str> = w[i..].iter().map(String::as_str).collect();
            if let Some((v, n)) = verb_of(&refs) {
                let leading = i == 0
                    || w[..i].iter().all(|x| FILLER.contains(&x.as_str()) || matches!(x.as_str(), "left" | "right" | "top" | "bottom"));
                if leading {
                    verb = Some(v);
                    w.drain(i..i + n);
                    break;
                }
            }
        }
        let explicit = verb.is_some();
        any_verb |= explicit;
        let mut verb = verb.or(*inherited).unwrap_or(Verb::Open);
        *inherited = Some(verb);

        let mut private = false;
        let before = w.len();
        w.retain(|x| !matches!(x.as_str(), "incognito" | "private" | "inprivate"));
        private |= w.len() != before;
        let mut new_window = private;
        if let Some(i) = w.windows(2).position(|p| p[0] == "new" && matches!(p[1].as_str(), "window" | "instance" | "tab")) {
            w.drain(i..i + 2);
            new_window = true;
            while w.last().is_some_and(|x| matches!(x.as_str(), "in" | "a" | "with")) {
                w.pop();
            }
            if w.first().is_some_and(|x| x == "a") {
                w.remove(0);
            }
        }
        let screen = take_screen(&mut w);

        // keep a real app name intact even if it contains a position word
        let bare: Vec<&str> = w.iter().map(String::as_str).filter(|x| !FILLER.contains(x)).collect();
        let exact = apps::find(cx.apps, &bare.join(" ")).is_some_and(|(_, s)| s >= 98);
        let mut place = if exact { Place::Keep } else { take_place(&mut w) };
        // "to the left" applied twice, e.g. "left side of the screen"
        while w.first().is_some_and(|x| FILLER.contains(&x.as_str()) && x != "a") || w.first().is_some_and(|x| x == "a") {
            w.remove(0);
        }
        while w.last().is_some_and(|x| FILLER.contains(&x.as_str())) {
            w.pop();
        }

        if verb == Verb::Arrange && place == Place::Keep && screen == Screen::Current && layout == Layout::None {
            // "make brave bigger"
            if w.last().is_some_and(|x| matches!(x.as_str(), "big" | "bigger" | "large")) {
                w.pop();
                place = Place::Max;
            } else if w.last().is_some_and(|x| matches!(x.as_str(), "small" | "smaller")) {
                w.pop();
                place = Place::At(CENTER);
            }
        }
        if verb == Verb::Maximize {
            place = Place::Max;
        }

        // "brave with youtube.com" / "youtube in brave"
        let mut phrase = w.join(" ");
        let mut argument = None;
        if let Some((app, arg)) = phrase.split_once(" with ").or_else(|| phrase.split_once(" on "))
            && let Some((_, url)) = as_url(arg.trim())
        {
            argument = Some(url);
            phrase = app.to_string();
        }
        if argument.is_none()
            && let Some((what, browser)) = phrase.rsplit_once(" in ").or_else(|| phrase.rsplit_once(" using "))
        {
            let known = apps::find(cx.apps, browser).is_some_and(|(_, s)| s >= 75);
            if known {
                let arg = as_url(what).map(|(_, u)| u).or_else(|| (cx.find_file)(what).map(|f| f.0));
                if let Some(a) = arg {
                    argument = Some(a);
                    phrase = browser.to_string();
                }
            }
        }

        let window_op = matches!(verb, Verb::Close | Verb::Kill | Verb::Minimize | Verb::Restore);
        let target = if phrase.is_empty() { Target::Active } else { resolve(&phrase, cx, window_op) };
        if matches!(target, Target::Active) {
            if verb == Verb::Open && place != Place::Keep {
                verb = Verb::Arrange;
            }
            if verb == Verb::Open && argument.is_none() {
                return None;
            }
        }
        if matches!(target, Target::Url { .. }) && verb == Verb::Focus {
            verb = Verb::Open;
        }
        if let Target::Window(n) = &target
            && matches!(verb, Verb::Open)
        {
            others.push((windows.len(), Step::Unknown(n.clone())));
            continue;
        }
        new_window |= argument.is_some();
        windows.push((WindowStep { verb, target, place, screen, new_window, private, argument }, explicit));
    }

    let positioned = windows.iter().any(|(w, _)| w.place != Place::Keep || w.screen != Screen::Current);
    if !any_verb && !positioned && layout == Layout::None {
        return None;
    }
    // a lone unverbed phrase needs a clear target to count as a command
    if !any_verb
        && layout == Layout::None
        && windows.len() == 1
        && !matches!(windows[0].0.target, Target::App(_) | Target::Active | Target::Folder { .. } | Target::Url { .. })
    {
        return None;
    }

    arrange(&mut windows, layout);

    // opening the same app twice needs a second window
    let mut seen: Vec<String> = Vec::new();
    for (w, _) in windows.iter_mut() {
        let key = w.target.name();
        if seen.contains(&key) && matches!(w.verb, Verb::Open | Verb::Arrange) {
            w.new_window = true;
        }
        seen.push(key);
    }

    let mut steps: Vec<Step> = windows.into_iter().map(|(w, _)| Step::Window(w)).collect();
    for (offset, (at, s)) in others.into_iter().enumerate() {
        steps.insert((at + offset).min(steps.len()), s);
    }
    Some(steps)
}

/// "discord left spotify right" → "discord left, spotify right": a position word followed by a
/// new name ends the clause, but only once the clause already names something.
fn split_after_places(text: &str) -> String {
    const PLACES: &[&str] = &["left", "right", "top", "bottom", "fullscreen", "maximized", "maximised", "centre", "center", "middle"];
    const CONTINUES: &[&str] = &[
        "left", "right", "top", "bottom", "half", "side", "third", "thirds", "two", "corner", "of", "screen", "part", "section", "and",
        "monitor", "display", "on", "with", "using", "in", "at", "for", "to", "the", "a", "then", "also", "plus", "&", "+",
    ];
    let spaced = text.replace(',', " , ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    let mut out: Vec<String> = Vec::with_capacity(tokens.len() + 2);
    let mut named = false;
    for (i, t) in tokens.iter().enumerate() {
        let t = *t;
        out.push(t.to_string());
        if t == "," {
            named = false;
        } else if PLACES.contains(&t) {
            if named
                && let Some(next) = tokens.get(i + 1)
                && *next != ","
                && !CONTINUES.contains(next)
            {
                out.push(",".into());
                named = false;
            }
        } else if !FILLER.contains(&t) && verb_of(&[t]).is_none() {
            named = true;
        }
    }
    format!(" {} ", out.join(" "))
}

/// Fills in the positions the user left implicit.
fn arrange(windows: &mut Vec<(WindowStep, bool)>, layout: Layout) {
    let movable = |w: &WindowStep| matches!(w.verb, Verb::Open | Verb::Arrange | Verb::Focus);
    let idx: Vec<usize> = (0..windows.len()).filter(|&i| movable(&windows[i].0)).collect();
    let taken: Vec<Slot> = idx
        .iter()
        .filter_map(|&i| match windows[i].0.place {
            Place::At(s) => Some(s),
            _ => None,
        })
        .collect();
    let free: Vec<usize> = idx.iter().copied().filter(|&i| windows[i].0.place == Place::Keep).collect();

    if layout != Layout::None && idx.len() == 1 && taken.is_empty() {
        // "split with brave": put it next to what you were looking at
        let (w, _) = &mut windows[idx[0]];
        w.place = Place::At(if layout == Layout::Rows { BOTTOM } else { RIGHT });
        let screen = w.screen;
        let other = WindowStep {
            verb: Verb::Arrange,
            target: Target::Active,
            place: Place::At(if layout == Layout::Rows { TOP } else { LEFT }),
            screen,
            new_window: false,
            private: false,
            argument: None,
        };
        windows.insert(idx[0], (other, true));
        return;
    }
    if free.is_empty() {
        return;
    }
    if taken.is_empty() {
        if layout == Layout::None {
            return;
        }
        for (slot, &i) in grid(free.len(), layout).into_iter().zip(&free) {
            windows[i].0.place = Place::At(slot);
        }
        return;
    }
    if idx.len() < 2 {
        return;
    }
    let remaining = remainder(&taken);
    if remaining.is_empty() {
        return;
    }
    let slots: Vec<Slot> = if remaining.len() >= free.len() {
        if free.len() == 1 && remaining.len() > 1 { vec![merge(&remaining)] } else { remaining }
    } else {
        // split the last free area among the leftover windows
        let mut r = remaining;
        let area = r.pop().unwrap();
        let k = free.len() - r.len();
        for n in 0..k {
            let f = 1.0 / k as f32;
            r.push(if area.h >= area.w {
                Slot::new(area.x, area.y + area.h * f * n as f32, area.w, area.h * f)
            } else {
                Slot::new(area.x + area.w * f * n as f32, area.y, area.w * f, area.h)
            });
        }
        r
    };
    for (slot, &i) in slots.into_iter().zip(&free) {
        windows[i].0.place = Place::At(slot);
    }
}

pub fn grid(n: usize, l: Layout) -> Vec<Slot> {
    if n == 0 {
        return Vec::new();
    }
    if l == Layout::Rows {
        let f = 1.0 / n as f32;
        return (0..n).map(|i| Slot::new(0.0, f * i as f32, 1.0, f)).collect();
    }
    if n == 1 {
        return vec![Slot::new(0.0, 0.0, 1.0, 1.0)];
    }
    if l == Layout::Split && n <= 3 {
        let f = 1.0 / n as f32;
        return (0..n).map(|i| Slot::new(f * i as f32, 0.0, f, 1.0)).collect();
    }
    let cols = (n as f32).sqrt().ceil() as usize;
    let rows = n.div_ceil(cols);
    (0..n)
        .map(|i| {
            let r = i / cols;
            let in_row = if r == rows - 1 { n - r * cols } else { cols };
            let w = 1.0 / in_row as f32;
            Slot::new(w * (i % cols) as f32, r as f32 / rows as f32, w, 1.0 / rows as f32)
        })
        .collect()
}

/// The areas of the screen not covered by `taken`.
fn remainder(taken: &[Slot]) -> Vec<Slot> {
    let covered = |x: f32, y: f32| taken.iter().any(|s| x > s.x && x < s.x + s.w && y > s.y && y < s.y + s.h);
    let mut xs = vec![0.0f32, 1.0];
    let mut ys = vec![0.0f32, 1.0];
    for s in taken {
        xs.extend([s.x, s.x + s.w]);
        ys.extend([s.y, s.y + s.h]);
    }
    for v in [&mut xs, &mut ys] {
        v.sort_by(f32::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    }
    // free cells, merged vertically per column, then equal neighbours horizontally
    let mut cols: Vec<Slot> = Vec::new();
    for xw in xs.windows(2) {
        let mut run: Option<(f32, f32)> = None;
        for yw in ys.windows(2) {
            if !covered((xw[0] + xw[1]) / 2.0, (yw[0] + yw[1]) / 2.0) {
                run = Some(match run {
                    Some((a, _)) => (a, yw[1]),
                    None => (yw[0], yw[1]),
                });
            } else if let Some((a, b)) = run.take() {
                cols.push(Slot::new(xw[0], a, xw[1] - xw[0], b - a));
            }
        }
        if let Some((a, b)) = run {
            cols.push(Slot::new(xw[0], a, xw[1] - xw[0], b - a));
        }
    }
    cols
}

fn merge(parts: &[Slot]) -> Slot {
    // join neighbours of equal height, otherwise take the biggest area
    let mut v = parts.to_vec();
    let mut i = 0;
    while i + 1 < v.len() {
        let (a, b) = (v[i], v[i + 1]);
        if (a.y - b.y).abs() < 0.01 && (a.h - b.h).abs() < 0.01 && (a.x + a.w - b.x).abs() < 0.01 {
            v[i].w += b.w;
            v.remove(i + 1);
        } else {
            i += 1;
        }
    }
    v.into_iter().max_by(|a, b| (a.w * a.h).total_cmp(&(b.w * b.h))).unwrap_or(parts[0])
}

#[cfg(test)]
mod phrase_tests {
    use super::split_after_places;

    #[test]
    fn splits_only_after_a_named_position() {
        assert_eq!(
            split_after_places(" discord left spotify right ").split_whitespace().collect::<Vec<_>>(),
            ["discord", "left", ",", "spotify", "right"]
        );
        // already separated: unchanged apart from spacing
        assert!(!split_after_places(" notepad top right,paint bottom right ").contains("top ,"));
        // a position before the name stays with it
        assert!(!split_after_places(" left notepad ").contains(','));
        assert!(!split_after_places(" put discord on the left side of the screen ").contains(','));
    }
}
