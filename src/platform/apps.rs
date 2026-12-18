//! Installed applications (everything in the Start menu, including Store apps) and
//! forgiving name matching: "vs code", "calc", "word" or "chrm" all find the right app.

use std::fs;

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2, KF_FLAG_DEFAULT, SHGetKnownFolderItem,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, Interface, PCWSTR, w};

use crate::util;

const PKEY_LINK_TARGET: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xB9B4B3FC_2B51_4A42_B5D8_324146AFCF25), pid: 2 };

#[derive(Clone, Debug)]
pub struct App {
    pub name: String,
    /// AppsFolder identifier; `shell:AppsFolder\<id>` launches it
    pub id: String,
    /// executable path when the shortcut points at a classic program
    pub target: String,
    pub key: String,
}

impl App {
    pub fn new(name: String, id: String, target: String) -> App {
        let key = norm(&name);
        App { name, id, target, key }
    }

    pub fn exe_name(&self) -> String {
        let t = if self.target.to_ascii_lowercase().ends_with(".exe") {
            &self.target
        } else if self.id.to_ascii_lowercase().ends_with(".exe") {
            &self.id
        } else {
            return String::new();
        };
        t.rsplit('\\').next().unwrap_or("").to_ascii_lowercase()
    }

    pub fn launch(&self) -> bool {
        shell_open(&format!("shell:AppsFolder\\{}", self.id), None)
    }

    pub fn icon_key(&self) -> String {
        format!("app:{}", self.id)
    }
}

pub fn shell_open(target: &str, args: Option<&str>) -> bool {
    let t = util::wide(target);
    let a = args.map(util::wide);
    unsafe {
        let r = ShellExecuteW(
            None,
            w!("open"),
            util::pcw(&t),
            a.as_ref().map(|v| util::pcw(v)).unwrap_or(PCWSTR::null()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        r.0 as isize > 32
    }
}

fn junk(name: &str) -> bool {
    let n = name.to_lowercase();
    // real apps whose names look like help files
    if n == "get help" || n == "tips" {
        return false;
    }
    ["uninstall", "readme", "read me", "release notes", "documentation", "license", " website", " help", "manual"]
        .iter()
        .any(|j| n.contains(j))
}

/// Reads shell:AppsFolder. Requires COM on the calling thread.
pub fn enumerate() -> Vec<App> {
    let mut out = Vec::new();
    unsafe {
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else {
            return out;
        };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        loop {
            let mut one = [None];
            let mut got = 0;
            if items.Next(&mut one, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(item) = one[0].take() else { break };
            let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).map(|p| util::take_pwstr(p)).unwrap_or_default();
            let id = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).map(|p| util::take_pwstr(p)).unwrap_or_default();
            if name.is_empty() || id.is_empty() || junk(&name) || id.starts_with("http") {
                continue;
            }
            let target =
                item.cast::<IShellItem2>().and_then(|i| i.GetString(&PKEY_LINK_TARGET)).map(|p| util::take_pwstr(p)).unwrap_or_default();
            out.push(App::new(name, id, target));
        }
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out.dedup_by(|a, b| a.name == b.name && a.id == b.id);
    out
}

pub fn save_cache(apps: &[App]) {
    let text: String = apps.iter().map(|a| format!("{}\t{}\t{}\n", a.name, a.id, a.target)).collect();
    let _ = fs::write(util::data_dir().join("apps.tsv"), text);
}

pub fn load_cache() -> Vec<App> {
    fs::read_to_string(util::data_dir().join("apps.tsv"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut p = l.split('\t');
            Some(App::new(p.next()?.to_string(), p.next()?.to_string(), p.next().unwrap_or("").to_string()))
        })
        .collect()
}

pub fn norm(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_alphanumeric() || c == '+' || c == '#' {
            out.extend(c.to_lowercase());
        } else if !out.ends_with(' ') && !out.is_empty() {
            out.push(' ');
        }
    }
    out.trim_end().to_string()
}

fn synonyms(q: &str) -> &'static [&'static str] {
    match q {
        "vs code" | "vscode" | "code" | "vs" => &["visual studio code"],
        "explorer" | "files" | "file manager" | "my computer" | "this pc" => &["file explorer"],
        "setting" | "windows settings" | "system settings" => &["settings"],
        "calc" => &["calculator"],
        "cmd" | "console" | "command line" => &["command prompt"],
        "terminal" | "shell" => &["terminal", "windows powershell"],
        "powershell" => &["windows powershell", "powershell"],
        "word" => &["word"],
        "ppt" | "powerpoint" => &["powerpoint"],
        "excel" | "sheets" => &["excel"],
        "chrome" => &["google chrome"],
        "edge" => &["microsoft edge"],
        "brave" => &["brave"],
        "store" => &["microsoft store"],
        "insta" => &["instagram"],
        "yt music" => &["youtube music"],
        "snip" | "snipping" => &["snipping tool"],
        "vlc" => &["vlc media player"],
        "obs" => &["obs studio"],
        "whats app" => &["whatsapp"],
        "task man" | "taskmgr" => &["task manager"],
        "mail" => &["outlook", "mail"],
        _ => &[],
    }
}

/// 0..=100 similarity between a spoken name and an app name (both normalized).
pub fn similarity(q: &str, name: &str) -> i32 {
    if q.is_empty() {
        return 0;
    }
    if q == name {
        return 100;
    }
    let compact_q = q.replace(' ', "");
    let compact_n = name.replace(' ', "");
    if compact_q == compact_n {
        return 98;
    }
    let extra = (name.len() as i32 - q.len() as i32).clamp(0, 40) / 4;
    if name.starts_with(q) {
        return if name.as_bytes().get(q.len()) == Some(&b' ') { 90 - extra } else { 86 - extra };
    }
    let words: Vec<&str> = name.split(' ').collect();
    // every query word starts some word of the name, in order
    let mut wi = 0;
    let ordered = q.split(' ').all(|qw| {
        while wi < words.len() {
            wi += 1;
            if words[wi - 1].starts_with(qw) {
                return true;
            }
        }
        false
    });
    if ordered {
        return 80 - extra;
    }
    if compact_n.starts_with(&compact_q) {
        return 78 - extra;
    }
    let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
    if compact_q.len() >= 2 && initials == compact_q {
        return 72;
    }
    if q.len() >= 3 && name.contains(q) {
        return 62 - extra;
    }
    if compact_q.len() >= 3 && compact_n.starts_with(compact_q.get(..1).unwrap_or("")) {
        let mut chars = compact_q.chars().peekable();
        for c in compact_n.chars() {
            if chars.peek() == Some(&c) {
                chars.next();
            }
        }
        if chars.peek().is_none() && compact_n.len() <= compact_q.len() * 3 {
            return 45 - extra;
        }
    }
    // one typo in a single-word name ("discrod", "spotfy")
    if compact_q.len() >= 5 && words.iter().any(|w| one_edit(&compact_q, w)) {
        return 58 - extra;
    }
    0
}

fn one_edit(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len().abs_diff(b.len()) > 1 || a == b {
        return false;
    }
    let p = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let rest = |s: &[u8], n: usize| s.get(n..).unwrap_or(b"").to_vec();
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Equal => {
            rest(a, p + 1) == rest(b, p + 1)
                || (p + 1 < a.len() && a[p] == b[p + 1] && a[p + 1] == b[p] && rest(a, p + 2) == rest(b, p + 2))
        }
        std::cmp::Ordering::Less => rest(a, p) == rest(b, p + 1),
        std::cmp::Ordering::Greater => rest(a, p + 1) == rest(b, p),
    }
}

pub fn find<'a>(apps: &'a [App], phrase: &str) -> Option<(&'a App, i32)> {
    let q = norm(phrase);
    let alts = synonyms(&q);
    let mut best: Option<(&App, i32)> = None;
    for a in apps {
        let mut s = similarity(&q, &a.key);
        for alt in alts {
            s = s.max(similarity(alt, &a.key) - 1);
        }
        if s > 0 && best.is_none_or(|(b, bs)| s > bs || (s == bs && a.key.len() < b.key.len())) {
            best = Some((a, s));
        }
    }
    best
}
