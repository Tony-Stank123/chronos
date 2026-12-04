//! A tiny INI-style configuration file (no serialization libraries needed).

use std::fs;
use std::path::PathBuf;

use crate::util;

#[derive(Clone, Debug)]
pub struct Config {
    pub hotkey: String,
    pub content_search: bool,
    pub clipboard_history: bool,
    pub animations: bool,
    pub accent: String,
    /// leave the launcher open when another window is clicked
    pub keep_open: bool,
    /// companion, replace or off: how Chronos works with Windows search
    pub windows_search: String,
    pub reindex_hours: u64,
    pub roots: Vec<PathBuf>,
    pub exclude: Vec<String>,
    /// name -> command, e.g. "morning" -> "open edge on left and notepad on right"
    pub routines: Vec<(String, String)>,
    /// keyword -> URL template with {q}
    pub quicklinks: Vec<(String, String)>,
    /// key combination -> command, "app:<id>" or "path:<path>"
    pub hotkeys: Vec<(String, String)>,
    /// name -> text, with \n for line breaks
    pub snippets: Vec<(String, String)>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            hotkey: "alt+space".into(),
            content_search: true,
            clipboard_history: true,
            animations: true,
            accent: "blue".into(),
            keep_open: false,
            windows_search: "companion".into(),
            reindex_hours: 6,
            roots: Vec::new(),
            exclude: Vec::new(),
            routines: Vec::new(),
            quicklinks: Vec::new(),
            hotkeys: Vec::new(),
            snippets: Vec::new(),
        }
    }
}

const TEMPLATE: &str = "\
# Chronos settings. Most of these can be changed on the Settings tab inside the app.
# After editing this file by hand, run the \"reload settings\" command.

[general]
# alt+space, ctrl+space, ctrl+alt+space, win+shift+space ...
hotkey = alt+space
# blue, teal, amber, rose, graphite or windows
accent = blue
# search words inside documents (docx, pptx, xlsx, pdf, txt, code ...)
content_search = true
# keep the last 40 copied texts in memory (never written to disk)
clipboard_history = true
animations = true
keep_open = false
# companion (results beside Windows search), replace (Chronos opens instead) or off
windows_search = companion
reindex_hours = 6

[roots]
# Folders to index, one per line as  path = D:\\Stuff
# Leave empty to index every fixed drive.

[exclude]
# Folder names to skip entirely, one per line as  name = SomeFolder

[routines]
# Your own commands. Type the name to run it.
# work = open edge on left and notepad on right

[hotkeys]
# Global shortcuts. Easier to set with Ctrl+K on any result.
# ctrl+alt+n = open notepad on right

[snippets]
# Text you paste often. Type the name, press Enter.
# sign = Kind regards,\\nAlex

[quicklinks]
# keyword = url with {q}
# so = https://stackoverflow.com/search?q={q}
";

pub fn path() -> PathBuf {
    util::data_dir().join("config.ini")
}

pub fn load() -> Config {
    let p = path();
    let text = match fs::read_to_string(&p) {
        Ok(t) => t,
        Err(_) => {
            let _ = fs::write(&p, TEMPLATE);
            TEMPLATE.to_string()
        }
    };
    let mut c = parse(&text);
    if let Some(r) = std::env::var_os("CHRONOS_ROOTS") {
        c.roots = r.to_string_lossy().split(';').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
    }
    c
}

pub fn parse(text: &str) -> Config {
    let mut c = Config::default();
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = s.to_ascii_lowercase();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if v.is_empty() {
            continue;
        }
        let on = matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "on");
        match section.as_str() {
            "general" => match k {
                "hotkey" => c.hotkey = v.to_ascii_lowercase(),
                "accent" => c.accent = v.to_ascii_lowercase(),
                "content_search" => c.content_search = on,
                "clipboard_history" => c.clipboard_history = on,
                "animations" => c.animations = on,
                "keep_open" => c.keep_open = on,
                "windows_search" => c.windows_search = v.to_ascii_lowercase(),
                "reindex_hours" => c.reindex_hours = v.parse().unwrap_or(6).max(1),
                _ => {}
            },
            "roots" => c.roots.push(PathBuf::from(v)),
            "exclude" => c.exclude.push(v.to_ascii_lowercase()),
            "routines" => c.routines.push((k.to_lowercase(), v.to_string())),
            "quicklinks" => c.quicklinks.push((k.to_lowercase(), v.to_string())),
            "hotkeys" => c.hotkeys.push((k.to_ascii_lowercase(), v.to_string())),
            "snippets" => c.snippets.push((k.to_lowercase(), v.to_string())),
            _ => {}
        }
    }
    c
}

/// Returns `text` with `key` in `[section]` set to `value`, or removed when `value` is None.
/// Comments and everything else are left as they were.
pub fn edit(text: &str, section: &str, key: &str, value: Option<&str>) -> String {
    let wanted = format!("[{}]", section.to_ascii_lowercase());
    let key = key.trim().replace(['=', '\r', '\n'], "");
    let line = value.map(|v| format!("{key} = {}", v.replace('\r', "").replace('\n', "\\n")));
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut written = false;
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            current = t.to_ascii_lowercase();
        }
        if current == wanted
            && !t.starts_with('#')
            && !t.starts_with(';')
            && let Some((k, _)) = t.split_once('=')
            && k.trim().eq_ignore_ascii_case(&key)
        {
            if let (false, Some(new)) = (written, &line) {
                out.push(new.clone());
                written = true;
            }
            continue;
        }
        out.push(l.to_string());
    }
    if let (false, Some(new)) = (written, line) {
        match out.iter().position(|l| l.trim().eq_ignore_ascii_case(&wanted)) {
            Some(start) => {
                // append after the section's last meaningful line
                let end = out[start + 1..].iter().position(|l| l.trim().starts_with('[')).map(|i| start + 1 + i).unwrap_or(out.len());
                let mut at = end;
                while at > start + 1 && out[at - 1].trim().is_empty() {
                    at -= 1;
                }
                out.insert(at, new);
            }
            None => {
                out.push(String::new());
                out.push(wanted);
                out.push(new);
            }
        }
    }
    out.join("\n") + "\n"
}

pub fn set(section: &str, key: &str, value: Option<&str>) {
    let _ = load(); // make sure the file exists
    let text = fs::read_to_string(path()).unwrap_or_default();
    if let Err(e) = fs::write(path(), edit(&text, section, key, value)) {
        util::log(&format!("could not save settings: {e}"));
    }
}

/// Adds or replaces a routine in the config file.
pub fn save_routine(name: &str, body: Option<&str>) {
    set("routines", &name.trim().to_lowercase(), body);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_parses_to_defaults() {
        let c = parse(TEMPLATE);
        assert_eq!(c.hotkey, "alt+space");
        assert_eq!(c.accent, "blue");
        assert!(c.content_search && c.routines.is_empty() && c.hotkeys.is_empty() && c.snippets.is_empty());
    }

    #[test]
    fn edits_keep_other_lines() {
        let t = edit(TEMPLATE, "general", "accent", Some("teal"));
        assert_eq!(parse(&t).accent, "teal");
        assert!(t.contains("# Your own commands"));
        let t = edit(&t, "hotkeys", "ctrl+alt+n", Some("open notepad"));
        let t = edit(&t, "snippets", "sign", Some("Regards\nAlex"));
        let c = parse(&t);
        assert_eq!(c.hotkeys, vec![("ctrl+alt+n".to_string(), "open notepad".to_string())]);
        assert_eq!(c.snippets[0].1, "Regards\\nAlex");
        assert!(parse(&edit(&t, "hotkeys", "ctrl+alt+n", None)).hotkeys.is_empty());
    }

    #[test]
    fn missing_section_is_created() {
        let c = parse(&edit("[general]\naccent = blue\n", "snippets", "a", Some("b")));
        assert_eq!(c.snippets, vec![("a".to_string(), "b".to_string())]);
    }
}
