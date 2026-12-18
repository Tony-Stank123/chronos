//! Turns whatever was typed into a ranked list of results.

pub mod content;
pub mod extract;
pub mod index;
pub mod indexer;

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::commands::nlp::{self, Plan, Step, Target};
use crate::engine::Engine;
use crate::platform::apps::{self, App};
use crate::{commands::actions, commands::calc, commands::extras, platform::hotkey, platform::install, platform::wm, store, ui, util};
use index::{Kind, Query};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    All,
    Apps,
    Files,
    Content,
    Commands,
    Clipboard,
    Settings,
}

pub const SCOPES: [(Scope, &str); 7] = [
    (Scope::All, "All"),
    (Scope::Apps, "Apps"),
    (Scope::Files, "Files"),
    (Scope::Content, "Inside files"),
    (Scope::Commands, "Commands"),
    (Scope::Clipboard, "Clipboard"),
    (Scope::Settings, "Settings"),
];

#[derive(Clone, Debug)]
pub enum Action {
    Run(Plan),
    OpenApp(App),
    OpenPath {
        path: String,
        dir: bool,
    },
    Url(String),
    Copy(String),
    Paste(String),
    /// put text into the search box
    Fill(String),
    /// show another tab
    Go(Scope),
    Pref(Pref),
    SwitchWindow(isize),
    Nothing,
}

/// Something that changes Chronos itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Pref {
    LaunchKey,
    EditShortcut(String),
    Startup,
    KeepOpen,
    Accent,
    WindowsSearch,
    Animations,
    ContentSearch,
    ClipboardHistory,
    ResetPosition,
    DesktopShortcut,
    Install,
    Reindex,
    ConfigFile,
    Help,
    Quit,
    SaveSnippet { name: String, text: String },
}

#[derive(Clone, Debug)]
pub struct Preview {
    pub path: String,
    pub size: Option<u64>,
    pub mtime: u32,
    pub excerpt: String,
    pub terms: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Command,
    Answer,
    App,
    File,
    Content,
    Window,
    Clip,
    Hint,
    Setting,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub section: &'static str,
    pub kind: ItemKind,
    pub title: String,
    pub subtitle: String,
    pub tag: String,
    pub icon: String,
    pub action: Action,
    /// byte ranges of the title to highlight
    pub marks: Vec<(usize, usize)>,
    /// highlighted ranges inside the subtitle (content matches)
    pub sub_marks: Vec<(usize, usize)>,
    pub preview: Option<Preview>,
    pub key: String,
    pub score: i32,
    /// shown as an on/off switch
    pub toggle: Option<bool>,
    /// a keyboard combination shown as keys
    pub keys: String,
}

impl Item {
    pub fn new(section: &'static str, kind: ItemKind, title: impl Into<String>, action: Action) -> Item {
        Item {
            section,
            kind,
            title: title.into(),
            subtitle: String::new(),
            tag: String::new(),
            icon: String::new(),
            action,
            marks: Vec::new(),
            sub_marks: Vec::new(),
            preview: None,
            key: String::new(),
            score: 0,
            toggle: None,
            keys: String::new(),
        }
    }
    pub fn keys(mut self, s: impl Into<String>) -> Item {
        self.keys = s.into();
        self
    }
    pub fn toggle(mut self, on: bool) -> Item {
        self.toggle = Some(on);
        self
    }
    /// Whether the result can be kept at the top of the home screen.
    pub fn pinnable(&self) -> bool {
        ["a:", "f:", "c:"].iter().any(|p| self.key.starts_with(p))
    }
    /// What a global shortcut assigned to this result would run.
    pub fn shortcut_target(&self) -> Option<String> {
        match &self.action {
            Action::OpenApp(a) => Some(format!("app:{}", a.id)),
            Action::OpenPath { path, .. } => Some(format!("path:{path}")),
            Action::Run(_) => self.key.strip_prefix("c:").map(str::to_string),
            _ => None,
        }
    }
    pub fn sub(mut self, s: impl Into<String>) -> Item {
        self.subtitle = s.into();
        self
    }
    pub fn tag(mut self, s: impl Into<String>) -> Item {
        self.tag = s.into();
        self
    }
    pub fn icon(mut self, s: impl Into<String>) -> Item {
        self.icon = s.into();
        self
    }
    pub fn key(mut self, s: impl Into<String>) -> Item {
        self.key = s.into();
        self
    }
    pub fn needs_confirm(&self) -> bool {
        matches!(&self.action, Action::Run(p) if p.needs_confirm())
    }
}

fn marks(title: &str, tokens: &[String]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for t in tokens {
        if t.is_empty() {
            continue;
        }
        let found = if t.is_ascii() { util::find_ascii_ci(title.as_bytes(), t.as_bytes()) } else { None };
        if let Some(i) = found
            && title.is_char_boundary(i)
            && title.is_char_boundary(i + t.len())
        {
            out.push((i, i + t.len()));
        }
    }
    if out.is_empty() && tokens.len() == 1 && tokens[0].is_ascii() {
        // light up the letters a fuzzy match used
        let mut want = tokens[0].bytes();
        let mut next = want.next();
        for (i, c) in title.bytes().enumerate() {
            if next == Some(c.to_ascii_lowercase()) {
                out.push((i, i + 1));
                next = want.next();
            }
        }
        if next.is_some() {
            out.clear();
        }
    }
    out
}

fn ext_label(path: &str, dir: bool) -> String {
    if dir {
        return "Folder".into();
    }
    let e = util::ext_of(path.rsplit('\\').next().unwrap_or(""));
    if e.is_empty() { "File".into() } else { e.to_uppercase() }
}

fn short_parent(path: &str) -> String {
    util::tilde(path.rsplit_once('\\').map(|p| p.0).unwrap_or(path))
}

pub fn file_item(section: &'static str, path: &str, dir: bool, size: Option<u64>, mtime: u32, tokens: &[String]) -> Item {
    let name = path.trim_end_matches('\\').rsplit('\\').next().unwrap_or(path).to_string();
    let mut it = Item::new(section, ItemKind::File, name.clone(), Action::OpenPath { path: path.to_string(), dir })
        .sub(short_parent(path))
        .tag(ext_label(path, dir))
        .icon(format!("path:{path}"))
        .key(format!("f:{path}"));
    it.marks = marks(&name, tokens);
    it.preview = Some(Preview { path: path.to_string(), size, mtime, excerpt: String::new(), terms: tokens.to_vec() });
    it
}

fn app_item(section: &'static str, app: &App, tokens: &[String]) -> Item {
    let mut it = Item::new(section, ItemKind::App, app.name.clone(), Action::OpenApp(app.clone()))
        .sub(if app.target.is_empty() { "Application".to_string() } else { short_parent(&app.target) })
        .tag("App")
        .icon(app.icon_key())
        .key(format!("a:{}", app.id));
    it.marks = marks(&app.name, tokens);
    it
}

fn plan_item(plan: Plan, text: &str) -> Item {
    let unknown = plan.steps.iter().filter(|s| matches!(s, Step::Unknown(_))).count();
    let sub = if plan.needs_confirm() {
        "Press Enter twice to confirm".to_string()
    } else if unknown > 0 {
        "Some parts weren't recognised and will be skipped".to_string()
    } else {
        "Press Enter to run".to_string()
    };
    let icon = match plan.steps.first() {
        Some(Step::Window(w)) => w.target.icon_key(),
        Some(s) => format!("glyph:{}", step_glyph(s)),
        None => "glyph:E945".into(),
    };
    Item::new("Command", ItemKind::Command, plan.title(), Action::Run(plan))
        .sub(sub)
        .tag("Run")
        .icon(icon)
        .key(format!("c:{}", text.trim().to_lowercase()))
}

pub fn step_glyph(step: &Step) -> &'static str {
    use crate::commands::nlp::Sys::*;
    match step {
        Step::Sys(s) => match s {
            VolumeSet(_) | VolumeStep(_) | Mute(false) => "E767",
            Mute(true) => "E74F",
            PlayPause => "E768",
            NextTrack => "E893",
            PrevTrack => "E892",
            BrightnessSet(_) | BrightnessStep(_) => "E706",
            Lock => "E72E",
            Sleep => "E708",
            Shutdown | SignOut => "E7E8",
            Restart => "E777",
            EmptyBin => "E74D",
            Theme(_) => "E793",
            Screenshot => "E722",
            CopyIp => "E968",
            CopyUuid | CopyDate => "E8C8",
            CopyPassword(_) => "E8D7",
            ClearClipboard => "E77F",
            Reindex => "E72C",
            ReloadConfig | OpenConfig => "E713",
            OpenNotes => "E70B",
            Startup(_) => "E7E8",
            QuitChronos => "E8BB",
        },
        Step::Web { .. } => "E774",
        Step::Timer { .. } | Step::Later { .. } => "E823",
        Step::Note(_) => "E70B",
        Step::SaveWorkspace(_) | Step::LoadWorkspace(_) | Step::DeleteWorkspace(_) => "E8A9",
        Step::SetRoutine { .. } => "E945",
        Step::CloseAll(_) => "E8BB",
        Step::MinimizeAll(_) => "E921",
        Step::ShowDesktop => "E7F4",
        Step::RestoreAll => "E923",
        Step::TileAll | Step::Swap(..) => "E8A9",
        Step::Unknown(_) => "E897",
        Step::Window(_) => "E737",
    }
}

/// (title, text typed into the box, glyph)
pub const CATALOGUE: &[(&str, &str, &str)] = &[
    ("Split two apps side by side", "open settings on right and notepad on left", "E90D"),
    ("Arrange three apps in columns", "open notepad, calculator and settings side by side", "E8A9"),
    ("Four apps in a grid", "open notepad, calculator, paint and settings in a grid", "E8A9"),
    ("Snap the current window left", "snap this to the left", "E90C"),
    ("Two thirds + one third", "put edge on left two thirds and notepad", "E8A9"),
    ("Open a website on one side", "open youtube on right and notepad on left", "E774"),
    ("Send a window to another monitor", "move this to the other monitor", "E7F4"),
    ("Tile all open windows", "tile all windows", "E8A9"),
    ("Swap the two front windows", "swap windows", "E8AB"),
    ("Close everything except…", "close everything except ", "E8BB"),
    ("Focus mode (minimise the rest)", "focus mode on ", "E7B3"),
    ("Minimise all windows", "minimize all", "E921"),
    ("Restore all windows", "restore all", "E923"),
    ("Show desktop", "show desktop", "E7F4"),
    ("Save this window layout", "save layout as work", "E74E"),
    ("Create your own command", "create command work = open edge on left and notepad on right", "E945"),
    ("Set a timer", "set a timer for 10 minutes", "E823"),
    ("Reminder", "remind me in 20 minutes to stretch", "E823"),
    ("Run something later", "in 5 minutes open notepad", "E823"),
    ("Quick note", "note ", "E70B"),
    ("Open my notes", "open notes", "E70B"),
    ("Search Google", "google ", "E774"),
    ("Search YouTube", "youtube ", "E774"),
    ("Set volume", "volume 40", "E767"),
    ("Mute sound", "mute", "E74F"),
    ("Play / pause music", "play pause", "E768"),
    ("Next track", "next song", "E893"),
    ("Set brightness", "brightness 60", "E706"),
    ("Toggle dark / light mode", "toggle dark mode", "E793"),
    ("Take a screenshot", "screenshot", "E722"),
    ("Lock PC", "lock", "E72E"),
    ("Sleep", "sleep", "E708"),
    ("Restart", "restart", "E777"),
    ("Shut down", "shutdown", "E7E8"),
    ("Empty Recycle Bin", "empty recycle bin", "E74D"),
    ("Copy IP address", "ip address", "E968"),
    ("Generate password", "generate password", "E8D7"),
    ("Generate UUID", "uuid", "E8C8"),
    ("Force quit an app", "kill ", "E8BB"),
    ("Calculator", "18% of 2450", "E8EF"),
    ("Unit conversion", "10 km to miles", "E8EF"),
    ("Find recent documents", "pdfs from this week", "E8A5"),
    ("Rebuild search index", "reindex", "E72C"),
    ("Edit the settings file", "edit settings file", "E713"),
    ("Start Chronos with Windows", "start with windows", "E7E8"),
    ("Quit Chronos", "quit chronos", "E8BB"),
    ("Focus session (25 minutes)", "pomodoro", "E823"),
    ("Find an emoji", "emoji rocket", "E76E"),
    ("Convert a colour", "#4f8cff", "E790"),
    ("Convert number bases", "255 in hex", "E8EF"),
    ("Count the days to a date", "days until christmas", "E787"),
    ("Battery, memory and disk space", "disk space", "E950"),
    ("Save a text snippet", "snippet sign = Kind regards", "E74E"),
    ("Keyboard shortcuts", "?", "E765"),
];

fn catalogue_item(section: &'static str, title: &str, text: &str, glyph: &str) -> Item {
    Item::new(section, ItemKind::Hint, title, Action::Fill(text.to_string()))
        .sub(text.trim().to_string())
        .tag("Try")
        .icon(format!("glyph:{glyph}"))
        .key(format!("h:{title}"))
}

fn commands_list(engine: &Engine, filter: &str, limit: usize) -> Vec<Item> {
    let words: Vec<String> = filter.to_lowercase().split_whitespace().map(str::to_string).collect();
    let matches = |s: &str| {
        let s = s.to_lowercase();
        words.iter().all(|w| s.split(|c: char| !c.is_alphanumeric()).any(|p| p.starts_with(w.as_str())))
    };
    let mut out = Vec::new();
    for (name, body) in engine.config.read().unwrap().routines.iter() {
        if matches(&format!("{name} {body}"))
            && let Some(plan) = engine.parse(name)
        {
            let mut it = plan_item(plan, name);
            it.section = "My commands";
            it.title = name.clone();
            it.subtitle = body.clone();
            it.icon = "glyph:E945".into();
            out.push(it);
        }
    }
    for name in wm::workspace_names() {
        if matches(&format!("{name} layout workspace restore")) {
            let plan = Plan { steps: vec![Step::LoadWorkspace(name.clone())] };
            let mut it = plan_item(plan, &name);
            it.section = "My layouts";
            it.title = format!("{name} layout");
            it.subtitle = "Restore saved window layout".into();
            out.push(it);
        }
    }
    for (title, text, glyph) in CATALOGUE {
        if out.len() >= limit {
            break;
        }
        if matches(&format!("{title} {text}")) {
            out.push(catalogue_item("Commands", title, text, glyph));
        }
    }
    out.truncate(limit);
    out
}

fn settings_items(tokens: &[String], limit: usize) -> Vec<Item> {
    let joined = tokens.join(" ");
    if joined.len() < 3 {
        return Vec::new();
    }
    let page = joined.trim_end_matches(" settings").trim_end_matches(" setting");
    let mut seen = HashSet::new();
    nlp::settings_pages()
        .filter(|(n, uri)| n.starts_with(page) && seen.insert(*uri))
        .take(limit)
        .map(|(n, uri)| {
            let mut title = n.to_string();
            if let Some(f) = title.get_mut(..1) {
                f.make_ascii_uppercase();
            }
            Item::new("Settings", ItemKind::App, format!("{title} settings"), Action::Url(uri.to_string()))
                .sub("Windows Settings")
                .tag("Settings")
                .icon("glyph:E713")
                .key(format!("s:{uri}"))
        })
        .collect()
}

fn app_matches(engine: &Engine, text: &str, q: &Query, limit: usize) -> Vec<Item> {
    let needle = apps::norm(text);
    if needle.is_empty() {
        return Vec::new();
    }
    let history = engine.history.lock().unwrap();
    let mut scored: Vec<(i32, App)> = engine
        .apps()
        .iter()
        .filter_map(|a| {
            let s = apps::find(std::slice::from_ref(a), &needle).map(|x| x.1).unwrap_or(0);
            if s < 42 {
                return None;
            }
            Some((s * 10 + history.boost(text, &format!("a:{}", a.id)) / 2, a.clone()))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.key.len().cmp(&b.1.key.len())));
    scored
        .into_iter()
        .take(limit)
        .map(|(s, a)| {
            let mut it = app_item("Applications", &a, &q.tokens);
            it.score = s;
            it
        })
        .collect()
}

fn file_matches(engine: &Engine, text: &str, q: &Query, limit: usize, generation: u64) -> Vec<Item> {
    let mut found: Vec<(i32, String, bool, Option<u64>, u32)> = Vec::new();
    if let Some(ix) = engine.names() {
        for (score, i) in ix.search(q, limit * 2 + 10, &engine.generation, generation) {
            let e = ix.entry(i);
            let dir = e.flags & index::F_DIR != 0;
            found.push((score, ix.path_of(i), dir, (!dir).then_some(e.size_kb as u64 * 1024), e.mtime));
        }
    }
    // files that appeared after the index was built
    {
        let joined = q.tokens.join(" ");
        let delta = engine.delta.lock().unwrap();
        for (path, dir) in delta.iter() {
            let name = path.rsplit('\\').next().unwrap_or("");
            if !q.accepts(name.as_bytes(), *dir, util::now_secs() as u32, u32::MAX) {
                continue;
            }
            let lower = path.to_lowercase();
            if let Some(s) = index::score_name(name.as_bytes(), q, &joined, |t| lower.contains(t)) {
                found.push((s + 190, path.clone(), *dir, None, 0));
            }
        }
    }
    {
        let history = engine.history.lock().unwrap();
        for f in found.iter_mut() {
            f.0 += history.boost(text, &format!("f:{}", f.1));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (score, path, dir, size, mtime) in found {
        if out.len() >= limit {
            break;
        }
        if !seen.insert(path.to_lowercase()) {
            continue;
        }
        // deleted since indexing
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        let size = size.or((!dir).then_some(meta.len()));
        let mtime = if mtime == 0 { util::now_secs() as u32 } else { mtime };
        let mut it = file_item("Files & folders", &path, dir, size, mtime, &q.tokens);
        it.score = score;
        out.push(it);
    }
    out
}

fn content_matches(engine: &Engine, text: &str, q: &Query, limit: usize) -> Vec<Item> {
    let Some(ix) = engine.content() else { return Vec::new() };
    // a quoted phrase must stay quoted for the content search
    let body = if text.trim_start().starts_with('"') { text.trim().to_string() } else { q.tokens.join(" ") };
    let mut exts = q.exts.clone();
    if let Some(k) = q.kind {
        exts.extend(k.exts().iter().map(|s| s.to_string()));
    }
    ix.search(&body, &exts, q.after, limit)
        .into_iter()
        .map(|h| {
            let mut it = file_item("Inside files", &h.path, false, Some(h.size), h.mtime, &q.tokens);
            it.kind = ItemKind::Content;
            it.subtitle = h.snippet;
            it.sub_marks = h.marks;
            it.score = h.score;
            if let Some(p) = it.preview.as_mut() {
                p.excerpt = h.excerpt;
                p.terms = q.tokens.iter().map(|t| t.trim_matches('"').to_string()).collect();
            }
            if h.matches > 1 {
                it.tag = format!("{} · {}×", it.tag, h.matches);
            }
            it
        })
        .collect()
}

fn clip_items(engine: &Engine, filter: &str, limit: usize) -> Vec<Item> {
    let f = filter.to_lowercase();
    engine
        .clips
        .lock()
        .unwrap()
        .iter()
        .filter(|c| f.is_empty() || c.to_lowercase().contains(&f))
        .take(limit)
        .enumerate()
        .map(|(i, c)| {
            let line: String = c.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
            let mut it = Item::new("Clipboard", ItemKind::Clip, line, Action::Paste(c.clone()))
                .sub(format!("{} characters · Enter pastes", c.chars().count()))
                .tag("Text")
                .icon("glyph:E77F")
                .key(format!("v:{i}"));
            it.preview =
                Some(Preview { path: String::new(), size: None, mtime: 0, excerpt: c.chars().take(900).collect(), terms: Vec::new() });
            it
        })
        .collect()
}

fn windows_search_help(mode: &str) -> &'static str {
    use crate::platform::winsearch::Mode;
    match Mode::parse(mode) {
        Mode::Companion => "Chronos results beside the Start menu search. Ctrl + Enter opens the first",
        Mode::Replace => "Typing in Start menu search opens Chronos instead",
        Mode::Off => "Start menu search is left alone. Press Enter to change",
    }
}

fn pref_item(section: &'static str, title: &str, sub: &str, glyph: &str, pref: Pref) -> Item {
    Item::new(section, ItemKind::Setting, title, Action::Pref(pref)).sub(sub).icon(format!("glyph:{glyph}")).key(format!("p:{title}"))
}

fn target_name(engine: &Engine, target: &str) -> (String, String) {
    if let Some(id) = target.strip_prefix("app:") {
        let apps = engine.apps();
        match apps.iter().find(|a| a.id == id) {
            Some(a) => (a.name.clone(), a.icon_key()),
            None => ("An app that is no longer installed".into(), "glyph:E7BA".into()),
        }
    } else if let Some(p) = target.strip_prefix("path:") {
        (p.trim_end_matches('\\').rsplit('\\').next().unwrap_or(p).to_string(), format!("path:{p}"))
    } else {
        (target.to_string(), "glyph:E945".into())
    }
}

/// Everything on the Settings tab, in display order.
pub fn settings_tab(engine: &Engine) -> Vec<Item> {
    let cfg = engine.config.read().unwrap().clone();
    let mut out = vec![
        pref_item("General", "Shortcut to open Chronos", "Press Enter to record a new one", "E765", Pref::LaunchKey)
            .keys(hotkey::pretty(&cfg.hotkey)),
        pref_item("General", "Start with Windows", "Waits quietly in the tray", "E7E8", Pref::Startup).toggle(actions::startup_enabled()),
        pref_item("General", "Keep the window open", "Stays on screen when you click elsewhere", "E718", Pref::KeepOpen)
            .toggle(cfg.keep_open),
        pref_item("General", "Windows search", windows_search_help(&cfg.windows_search), "E721", Pref::WindowsSearch)
            .tag(crate::platform::winsearch::Mode::parse(&cfg.windows_search).label()),
        pref_item("Appearance", "Accent colour", "Press Enter for the next one", "E790", Pref::Accent)
            .tag(ui::theme::accent_label(&cfg.accent)),
        pref_item("Appearance", "Animations", "Off also follows the Windows animation setting", "E916", Pref::Animations)
            .toggle(cfg.animations),
        pref_item("Appearance", "Move the window back to the centre", "Drag the window anywhere to move it", "E7C4", Pref::ResetPosition),
        pref_item("Search and privacy", "Search inside documents", "Word, PowerPoint, Excel, PDF and text", "E8A5", Pref::ContentSearch)
            .toggle(cfg.content_search),
        pref_item("Search and privacy", "Clipboard history", "Kept in memory only, never written to disk", "E77F", Pref::ClipboardHistory)
            .toggle(cfg.clipboard_history),
        pref_item("Search and privacy", "Rebuild the search index", &engine.status_text(), "E72C", Pref::Reindex),
    ];
    if let Some(accent) = out.iter_mut().find(|i| matches!(i.action, Action::Pref(Pref::Accent))) {
        accent.icon = format!("swatch:{}", hex(ui::theme::accent(&cfg.accent)));
    }
    for (combo, target) in &cfg.hotkeys {
        let (name, icon) = target_name(engine, target);
        out.push(
            Item::new("Your shortcuts", ItemKind::Setting, name, Action::Pref(Pref::EditShortcut(target.clone())))
                .sub("Works from anywhere")
                .icon(icon)
                .keys(hotkey::pretty(combo))
                .key(format!("k:{target}")),
        );
    }
    if install::should_offer() {
        out.push(pref_item(
            "Chronos",
            "Install on this PC",
            "Adds Chronos to the Start menu. No administrator rights needed",
            "E896",
            Pref::Install,
        ));
    } else if !install::running_installed() && install::installed() {
        out.push(pref_item("Chronos", "Update the installed copy", "Replace it with the version running now", "E896", Pref::Install));
    }
    out.push(pref_item("Chronos", "Add a desktop shortcut", "Double-click it to open Chronos", "E7F4", Pref::DesktopShortcut));
    out.push(pref_item("Chronos", "Keyboard shortcuts", "Everything you can do from the keyboard", "E897", Pref::Help));
    out.push(pref_item(
        "Chronos",
        "Edit the settings file",
        "Folders to index, your commands, snippets and web shortcuts",
        "E713",
        Pref::ConfigFile,
    ));
    out.push(pref_item("Chronos", "Quit Chronos", concat!("Version ", env!("CARGO_PKG_VERSION")), "E8BB", Pref::Quit));
    out
}

fn hex(c: ui::gfx::Color) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    format!("{:06X}", b(c.0) << 16 | b(c.1) << 8 | b(c.2))
}

fn matching_words(item: &Item, words: &[String]) -> bool {
    let text = format!("{} {} {}", item.section, item.title, item.subtitle).to_lowercase();
    words.iter().all(|w| text.split(|c: char| !c.is_alphanumeric()).any(|p| p.starts_with(w.as_str())))
}

/// Settings whose title matches what was typed on the main tab.
fn prefs_matching(engine: &Engine, text: &str, limit: usize) -> Vec<Item> {
    let words: Vec<String> = text.to_lowercase().split_whitespace().map(str::to_string).collect();
    if text.trim().len() < 4 {
        return Vec::new();
    }
    settings_tab(engine)
        .into_iter()
        .filter(|i| !matches!(i.action, Action::Pref(Pref::EditShortcut(_) | Pref::Quit)))
        .filter(|i| {
            let title = i.title.to_lowercase();
            words.iter().all(|w| title.split(|c: char| !c.is_alphanumeric()).any(|p| p.starts_with(w.as_str())))
        })
        .take(limit)
        .map(|mut i| {
            i.section = "Chronos settings";
            i
        })
        .collect()
}

fn help_items(engine: &Engine) -> Vec<Item> {
    let launch = hotkey::pretty(&engine.config.read().unwrap().hotkey);
    let row = |section: &'static str, title: &str, keys: &str, glyph: &str| {
        Item::new(section, ItemKind::Setting, title, Action::Nothing).keys(keys).icon(format!("glyph:{glyph}")).key(format!("?:{title}"))
    };
    vec![
        row("Anywhere in Windows", "Open or hide Chronos", &launch, "E765"),
        row("Results", "Run the selected result", "Enter", "E768"),
        row("Results", "Show every action for a result", "Ctrl+K", "E712"),
        row("Results", "Pin or unpin a result", "Ctrl+D", "E718"),
        row("Results", "Show a file in its folder", "Ctrl+Enter", "E838"),
        row("Results", "Copy a file", "Ctrl+C", "E8C8"),
        row("Results", "Copy a file's path", "Ctrl+Shift+C", "E71B"),
        row("Results", "Open on one half of the screen", "Alt+← →", "E8A9"),
        row("Results", "Open by position", "Ctrl+1–9", "E8EF"),
        row("Window", "Next tab", "Tab", "E7C3"),
        row("Window", "Keep the window open", "Ctrl+Shift+P", "E718"),
        row("Window", "Move the window", "Drag", "E7C2"),
        row("Window", "Move it back to the centre", "Double-click top", "E7C4"),
        row("Window", "Clear, go back or close", "Esc", "E711"),
    ]
}

fn snippet_item(name: &str, body: &str) -> Item {
    let text = body.replace("\\n", "\n");
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    let mut it = Item::new("Snippets", ItemKind::Clip, name, Action::Paste(text.clone()))
        .sub(line)
        .tag("Snippet")
        .icon("glyph:E70B")
        .key(format!("n:{name}"));
    it.preview = Some(Preview { path: String::new(), size: None, mtime: 0, excerpt: text.chars().take(900).collect(), terms: Vec::new() });
    it
}

fn snippet_matches(engine: &Engine, filter: &str, limit: usize) -> Vec<Item> {
    let f = filter.trim().to_lowercase();
    engine
        .config
        .read()
        .unwrap()
        .snippets
        .iter()
        .filter(|(n, _)| f.is_empty() || n.starts_with(&f) || (f.len() >= 3 && n.contains(&f)))
        .take(limit)
        .map(|(n, b)| snippet_item(n, b))
        .collect()
}

/// "snippet sign = Kind regards" creates one; with copied text held, a name is enough.
fn snippet_command(engine: &Engine, text: &str) -> Option<Vec<Item>> {
    let rest = ["snippet ", "save snippet ", "new snippet ", "add snippet "]
        .iter()
        .find_map(|p| text.get(..p.len()).filter(|h| h.eq_ignore_ascii_case(p)).map(|_| &text[p.len()..]))?;
    let (name, body) = match rest.split_once('=') {
        Some((n, b)) => (n.trim().to_lowercase(), Some(b.trim().to_string())),
        None => (rest.trim().to_lowercase(), engine.held.lock().unwrap().clone()),
    };
    let mut out = Vec::new();
    match body {
        Some(body) if !name.is_empty() && !body.is_empty() => {
            let shown: String = body.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
            out.push(pref_item("Snippets", &format!("Save snippet “{name}”"), &shown, "E74E", Pref::SaveSnippet { name, text: body }));
        }
        _ => out.push(
            Item::new("Snippets", ItemKind::Hint, "Type a name, then = and the text", Action::Nothing)
                .sub("snippet sign = Kind regards")
                .icon("glyph:E70B"),
        ),
    }
    out.extend(snippet_matches(engine, "", 8));
    Some(out)
}

fn emoji_items(text: &str) -> Option<Vec<Item>> {
    let lower = text.to_lowercase();
    let query = lower
        .strip_prefix("emoji")
        .filter(|r| r.is_empty() || r.starts_with(' '))
        .or_else(|| lower.strip_prefix(':').filter(|r| r.len() >= 2))?;
    Some(
        extras::emoji(query.trim(), 60)
            .into_iter()
            .map(|(c, names)| {
                let mut title = names.to_string();
                if let Some(f) = title.get_mut(..1) {
                    f.make_ascii_uppercase();
                }
                Item::new("Emoji", ItemKind::Clip, title, Action::Paste(c.to_string()))
                    .tag("Paste")
                    .icon(format!("emoji:{c}"))
                    .key(format!("e:{c}"))
            })
            .collect(),
    )
}

fn answer_item(a: calc::Answer, icon: &str) -> Item {
    Item::new("Answer", ItemKind::Answer, a.value.clone(), Action::Copy(a.value)).sub(a.detail).tag("Copy").icon(icon.to_string())
}

/// Calculations, conversions and facts that can be answered without searching.
fn answers(text: &str) -> Vec<Item> {
    let direct = direct_answers(text);
    if !direct.is_empty() {
        return direct;
    }
    // the same, asked as a question
    match extras::question(text) {
        Some(short) if short != text.trim().to_ascii_lowercase() => direct_answers(&short),
        _ => Vec::new(),
    }
}

fn direct_answers(text: &str) -> Vec<Item> {
    if let Some(rgb) = extras::parse_colour(text) {
        return extras::colour_formats(rgb)
            .into_iter()
            .map(|(value, name)| answer_item(calc::Answer { value, detail: name.to_string() }, &format!("swatch:{rgb:06X}")))
            .collect();
    }
    if let Some(a) = calc::answer(text).or_else(|| extras::base(text)) {
        return vec![answer_item(a, "glyph:E8EF")];
    }
    if let Some(a) = extras::date(text) {
        return vec![answer_item(a, "glyph:E787")];
    }
    extras::system(text).into_iter().map(|a| answer_item(a, "glyph:E950")).collect()
}

/// A pinned or recently used result, rebuilt from its key.
fn item_for_key(engine: &Arc<Engine>, section: &'static str, key: &str) -> Option<Item> {
    if let Some(id) = key.strip_prefix("a:") {
        return engine.apps().iter().find(|a| a.id == id).map(|a| app_item(section, a, &[]));
    }
    if let Some(p) = key.strip_prefix("f:") {
        let m = std::fs::metadata(p).ok()?;
        let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as u32).unwrap_or(0);
        return Some(file_item(section, p, m.is_dir(), m.is_file().then_some(m.len()), mtime, &[]));
    }
    let text = key.strip_prefix("c:")?;
    let mut it = plan_item(engine.parse(text)?, text);
    it.section = section;
    it.kind = ItemKind::App;
    it.subtitle = String::new();
    it.tag = "Command".into();
    Some(it)
}

fn recent_items(engine: &Arc<Engine>, limit: usize) -> Vec<Item> {
    let keys = engine.history.lock().unwrap().recent(30);
    let pinned = engine.pins.lock().unwrap().list();
    keys.iter()
        .filter(|k| !pinned.contains(k) && (k.starts_with("a:") || k.starts_with("f:")))
        .filter_map(|k| item_for_key(engine, "Recent", k))
        .take(limit)
        .collect()
}

fn home(engine: &Arc<Engine>, scope: Scope, generation: u64) -> Vec<Item> {
    match scope {
        Scope::All => {
            let mut out = Vec::new();
            if install::should_offer() {
                out.push(pref_item(
                    "Get started",
                    "Install Chronos on this PC",
                    "Adds it to the Start menu and starts it with Windows. No administrator rights needed",
                    "E896",
                    Pref::Install,
                ));
            }
            let pinned = engine.pins.lock().unwrap().list();
            out.extend(pinned.iter().filter_map(|k| item_for_key(engine, "Pinned", k)));
            out.extend(recent_items(engine, 4));
            let pick = [
                "Split two apps side by side",
                "Tile all open windows",
                "Set a timer",
                "Find recent documents",
                "Create your own command",
                "Keyboard shortcuts",
            ];
            for title in pick {
                if let Some((t, x, g)) = CATALOGUE.iter().find(|c| c.0 == title) {
                    out.push(catalogue_item("Things to try", t, x, g));
                }
            }
            out
        }
        Scope::Apps => {
            let mut out = recent_items(engine, 20);
            out.retain(|i| i.kind == ItemKind::App);
            out.truncate(5);
            out.extend(engine.apps().iter().take(300).map(|a| app_item("All applications", a, &[])));
            out
        }
        Scope::Files => {
            let q = Query { after: (util::now_secs() as u32).saturating_sub(3 * 86_400), kind: Some(Kind::Document), ..Default::default() };
            let mut out = file_matches(engine, "", &q, 40, generation);
            out.iter_mut().for_each(|i| i.section = "Changed in the last 3 days");
            out
        }
        Scope::Content => vec![
            Item::new("Inside files", ItemKind::Hint, "Type words that appear inside a document", Action::Nothing)
                .sub("Use \"quotes\" for an exact phrase")
                .icon("glyph:E8A5"),
        ],
        Scope::Commands => {
            let mut out = commands_list(engine, "", 100);
            let at = out.iter().position(|i| i.section == "Commands").unwrap_or(out.len());
            let snippets = snippet_matches(engine, "", 40);
            out.splice(at..at, snippets);
            out
        }
        Scope::Clipboard => {
            let out = clip_items(engine, "", 40);
            if out.is_empty() {
                vec![
                    Item::new("Clipboard", ItemKind::Hint, "Nothing copied yet", Action::Nothing)
                        .sub("Text you copy while Chronos runs appears here")
                        .icon("glyph:E77F"),
                ]
            } else {
                out
            }
        }
        Scope::Settings => settings_tab(engine),
    }
}

/// Shows assigned shortcuts next to the results they open.
fn decorate(engine: &Engine, items: &mut [Item]) {
    let hotkeys = engine.config.read().unwrap().hotkeys.clone();
    if hotkeys.is_empty() {
        return;
    }
    for it in items.iter_mut().filter(|i| i.keys.is_empty()) {
        if let Some(target) = it.shortcut_target()
            && let Some((combo, _)) = hotkeys.iter().find(|(_, t)| t.eq_ignore_ascii_case(&target))
        {
            it.keys = hotkey::pretty(combo);
        }
    }
}

/// Searches in stages, calling `emit` as soon as each stage has something to show.
pub fn run(engine: &Arc<Engine>, text: &str, scope: Scope, generation: u64, emit: &dyn Fn(Vec<Item>, bool)) {
    let emit = &|mut items: Vec<Item>, done: bool| {
        decorate(engine, &mut items);
        emit(items, done);
    };
    let stale = || engine.generation.load(Ordering::Relaxed) != generation;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        emit(home(engine, scope, generation), true);
        return;
    }
    if matches!(scope, Scope::All | Scope::Commands | Scope::Settings) {
        if matches!(trimmed.to_lowercase().as_str(), "?" | "help" | "shortcuts" | "keyboard shortcuts") {
            emit(help_items(engine), true);
            return;
        }
        if let Some(items) = snippet_command(engine, trimmed) {
            emit(items, true);
            return;
        }
        if let Some(items) = emoji_items(trimmed) {
            emit(items, true);
            return;
        }
    }
    let q = Query::parse(trimmed.trim_matches('"'));
    match scope {
        Scope::Settings => {
            let words: Vec<String> = trimmed.to_lowercase().split_whitespace().map(str::to_string).collect();
            let mut v = settings_tab(engine);
            v.retain(|i| matching_words(i, &words));
            emit(v, true);
        }
        Scope::Apps => {
            let mut v = app_matches(engine, trimmed, &q, 40);
            v.extend(settings_items(&q.tokens, 10));
            emit(v, true);
        }
        Scope::Files => emit(file_matches(engine, trimmed, &q, 100, generation), true),
        Scope::Content => emit(content_matches(engine, trimmed, &q, 40), true),
        Scope::Clipboard => emit(clip_items(engine, trimmed, 40), true),
        Scope::Commands => {
            let mut v = Vec::new();
            if let Some(p) = engine.parse(trimmed) {
                v.push(plan_item(p, trimmed));
            }
            v.extend(snippet_matches(engine, trimmed, 20));
            v.extend(commands_list(engine, trimmed, 40));
            emit(v, true);
        }
        Scope::All => {
            if matches!(trimmed.to_lowercase().as_str(), "settings chronos" | "chronos settings" | "preferences" | "chronos preferences") {
                let open = Item::new("Chronos", ItemKind::Setting, "Open Chronos settings", Action::Go(Scope::Settings)).icon("glyph:E713");
                emit(vec![open], true);
                return;
            }
            let mut head = Vec::new();
            let plan = engine.parse(trimmed);
            let commanded = plan.is_some();
            // a verb command means the user is giving an order, not looking for a file
            let order = plan.as_ref().is_some_and(|p| {
                p.steps.len() > 1
                    || !matches!(p.steps.first(), Some(Step::Window(w)) if matches!(w.target, Target::File { .. } | Target::Folder { .. }))
            });
            if let Some(p) = plan {
                head.push(plan_item(p, trimmed));
            }
            head.extend(answers(trimmed));
            head.extend(snippet_matches(engine, trimmed, 4));
            if q.is_empty() {
                emit(head, true);
                return;
            }
            let mut apps = if q.has_filters() { Vec::new() } else { app_matches(engine, trimmed, &q, 5) };
            let mut windows: Vec<Item> = Vec::new();
            if !commanded && trimmed.len() >= 3 {
                let needle = trimmed.to_lowercase();
                windows = wm::list()
                    .into_iter()
                    .filter(|w| w.title.to_lowercase().contains(&needle) || w.exe.trim_end_matches(".exe") == needle)
                    .take(3)
                    .map(|w| {
                        let mut it = Item::new("Open windows", ItemKind::Window, w.title.clone(), Action::SwitchWindow(w.hwnd))
                            .sub(w.exe.clone())
                            .tag("Switch")
                            .icon(format!("path:{}", w.path));
                        it.marks = marks(&w.title, &q.tokens);
                        it
                    })
                    .collect();
            }
            let mut settings = if commanded { Vec::new() } else { settings_items(&q.tokens, 3) };
            if !commanded {
                settings.extend(prefs_matching(engine, trimmed, 3));
            }
            let commands = if commanded || trimmed.len() < 3 { Vec::new() } else { commands_list(engine, trimmed, 3) };

            let assemble = |apps: &[Item], files: &[Item], content: &[Item], done: bool| {
                let mut out = head.clone();
                out.extend_from_slice(apps);
                out.extend_from_slice(&windows);
                out.extend_from_slice(&settings);
                out.extend_from_slice(files);
                out.extend_from_slice(content);
                out.extend_from_slice(&commands);
                if done {
                    out.push(
                        Item::new(
                            "Web",
                            ItemKind::Hint,
                            format!("Search the web for “{trimmed}”"),
                            Action::Url(format!("https://www.google.com/search?q={}", nlp::url_encode(trimmed))),
                        )
                        .icon("glyph:E774")
                        .tag("Web"),
                    );
                }
                out
            };
            if !apps.is_empty() || commanded {
                emit(assemble(&apps, &[], &[], false), false);
            }
            let file_limit = if commanded { 4 } else { 8 };
            let mut files = file_matches(engine, trimmed, &q, file_limit, generation);
            if stale() {
                return;
            }
            // promote whichever single result clearly wins
            if head.is_empty() {
                let app_score = apps.first().map(|a| a.score).unwrap_or(0);
                let file_score = files.first().map(|f| f.score).unwrap_or(0);
                if file_score > 1050 && app_score < 850 {
                    let mut top = files.remove(0);
                    top.section = "Top hit";
                    apps.insert(0, top);
                } else if app_score >= 600 {
                    apps[0].section = "Top hit";
                }
            }
            let want_content = trimmed.len() >= 3 && engine.config.read().unwrap().content_search && !(order && commanded);
            emit(assemble(&apps, &files, &[], !want_content), !want_content);
            if !want_content || stale() {
                return;
            }
            let known: HashSet<String> = files.iter().map(|f| f.key.clone()).collect();
            let mut content = content_matches(engine, trimmed, &q, 8);
            content.retain(|c| !known.contains(&c.key) || !c.sub_marks.is_empty());
            content.truncate(6);
            if !stale() {
                emit(assemble(&apps, &files, &content, true), true);
            }
        }
    }
}

/// Files and applications a result refers to, used by the actions menu.
pub fn path_of(item: &Item) -> Option<String> {
    match &item.action {
        Action::OpenPath { path, .. } => Some(path.clone()),
        Action::OpenApp(a) if Path::new(&a.target).exists() => Some(a.target.clone()),
        _ => None,
    }
}

pub fn clipboard_push(engine: &Engine, owner: windows::Win32::Foundation::HWND) {
    if !engine.config.read().unwrap().clipboard_history {
        return;
    }
    if let Some(text) = store::read_clipboard(owner) {
        let mut clips = engine.clips.lock().unwrap();
        clips.retain(|c| c != &text);
        clips.push_front(text);
        clips.truncate(40);
    }
}
