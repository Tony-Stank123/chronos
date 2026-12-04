//! Visual state of the launcher: text editing, selection, layout and animation values.
//! Contains no window handles, so it can also be rendered offscreen.

use crate::commands::nlp::{self, Place, Plan, Step, Target, Verb};
use crate::platform::wm;
use crate::search::{Action, Item, ItemKind, SCOPES, Scope};
use crate::util;

use super::gfx::{Color, R};
use super::theme;

pub const PANEL_W: f32 = 760.0;
pub const PANEL_H: f32 = 500.0;
pub const MARGIN: f32 = 32.0;
pub const CANVAS_W: f32 = PANEL_W + 2.0 * MARGIN;
pub const CANVAS_H: f32 = PANEL_H + 2.0 * MARGIN;
pub const SEARCH_H: f32 = 56.0;
pub const BODY_Y: f32 = 94.0;
pub const FOOT_H: f32 = 40.0;
pub const FOOT_Y: f32 = PANEL_H - FOOT_H;
pub const BODY_H: f32 = FOOT_Y - BODY_Y;
pub const PREVIEW_W: f32 = 280.0;
pub const HEADER_H: f32 = 28.0;
pub const CARD_H: f32 = 164.0;
pub const MENU_W: f32 = 272.0;
pub const MENU_ROW: f32 = 28.0;

/// Where the actions menu sits, in panel coordinates.
pub fn menu_rect(entries: usize) -> R {
    let h = entries as f32 * MENU_ROW + 12.0;
    R::new(PANEL_W - MENU_W - 10.0, FOOT_Y - h - 8.0, MENU_W, h)
}

/// Critically damped spring: reaches its target quickly and never overshoots.
#[derive(Clone, Copy, Default)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
    pub to: f32,
}

impl Spring {
    pub fn at(x: f32) -> Spring {
        Spring { x, v: 0.0, to: x }
    }
    pub fn snap(&mut self, x: f32) {
        *self = Spring::at(x);
    }
    pub fn finish(&mut self) {
        self.x = self.to;
        self.v = 0.0;
    }
    pub fn step(&mut self, dt: f32, stiffness: f32) -> bool {
        if self.settled() {
            self.finish();
            return false;
        }
        let damping = 2.0 * stiffness.sqrt();
        // small sub-steps keep it stable after a long frame
        let n = (dt / 0.004).ceil().clamp(1.0, 16.0);
        let h = dt.min(0.064) / n;
        for _ in 0..n as u32 {
            self.v += ((self.to - self.x) * stiffness - self.v * damping) * h;
            self.x += self.v * h;
        }
        true
    }
    pub fn settled(&self) -> bool {
        (self.to - self.x).abs() < 0.002 * self.to.abs().max(1.0) && self.v.abs() < 0.05 * self.to.abs().max(1.0)
    }
}

pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(4)
}

/// One window in the miniature screen of a command preview.
#[derive(Clone)]
pub struct Tile {
    pub rect: [Spring; 4],
    pub goal: [f32; 4],
    pub label: String,
    pub icon: String,
    pub closing: bool,
    /// the window will really end up this size, so it is worth printing
    pub sized: bool,
}

pub struct Row {
    pub item: usize,
    pub y: f32,
    pub h: f32,
    pub header: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    Open,
    Reveal,
    CopyPath,
    CopyFile,
    CopyName,
    OpenWith,
    Terminal,
    SnapLeft,
    SnapRight,
    SnapMax,
    NewWindow,
    Admin,
    Delete,
    Properties,
    Kill,
    Close,
    Minimize,
    CopyText,
    RemoveClip,
    SaveCommand,
    Pin,
    Shortcut,
    RemoveShortcut,
    SaveSnippet,
    DeleteSnippet,
}

pub struct MenuEntry {
    pub label: &'static str,
    pub glyph: &'static str,
    pub keys: &'static str,
    pub op: Op,
}

impl MenuEntry {
    pub fn danger(&self) -> bool {
        matches!(self.op, Op::Delete | Op::Kill | Op::Close | Op::RemoveClip | Op::DeleteSnippet | Op::RemoveShortcut)
    }
}

pub struct Menu {
    pub entries: Vec<MenuEntry>,
    pub selected: usize,
    pub open: Spring,
    pub confirm: bool,
}

/// The "press a shortcut" dialog.
pub struct Capture {
    pub title: String,
    /// the combination pressed so far, or the current one
    pub keys: String,
    pub note: String,
    pub removable: bool,
}

fn entry(label: &'static str, glyph: &'static str, keys: &'static str, op: Op) -> MenuEntry {
    MenuEntry { label, glyph, keys, op }
}

pub fn menu_for(item: &Item, pinned: bool) -> Vec<MenuEntry> {
    let mut v = match &item.action {
        Action::OpenPath { dir, .. } => {
            let mut v = vec![
                entry("Open", "E8E5", "Enter", Op::Open),
                entry("Show in folder", "E838", "Ctrl+Enter", Op::Reveal),
                entry("Open on left half", "E90C", "Alt+←", Op::SnapLeft),
                entry("Open on right half", "E90D", "Alt+→", Op::SnapRight),
                entry("Copy file", "E8C8", "Ctrl+C", Op::CopyFile),
                entry("Copy path", "E71B", "Ctrl+Shift+C", Op::CopyPath),
                entry("Copy name", "E8AC", "", Op::CopyName),
                entry("Open terminal here", "E756", "", Op::Terminal),
            ];
            if !dir {
                v.push(entry("Open with…", "E7AC", "", Op::OpenWith));
            }
            v.push(entry("Properties", "E946", "", Op::Properties));
            v
        }
        Action::OpenApp(a) => {
            let mut v = vec![
                entry("Open", "E8E5", "Enter", Op::Open),
                entry("Open on left half", "E90C", "Alt+←", Op::SnapLeft),
                entry("Open on right half", "E90D", "Alt+→", Op::SnapRight),
                entry("Open full screen", "E922", "Alt+↑", Op::SnapMax),
                entry("Open a new window", "E78B", "", Op::NewWindow),
                entry("Run as administrator", "E7EF", "", Op::Admin),
            ];
            if std::path::Path::new(&a.target).exists() {
                v.push(entry("Show file location", "E838", "Ctrl+Enter", Op::Reveal));
                v.push(entry("Copy path", "E71B", "Ctrl+Shift+C", Op::CopyPath));
            }
            v
        }
        Action::SwitchWindow(_) => vec![
            entry("Switch to window", "E8E5", "Enter", Op::Open),
            entry("Snap to left half", "E90C", "Alt+←", Op::SnapLeft),
            entry("Snap to right half", "E90D", "Alt+→", Op::SnapRight),
            entry("Maximise", "E922", "Alt+↑", Op::SnapMax),
            entry("Minimise", "E921", "", Op::Minimize),
            entry("Close window", "E8BB", "", Op::Close),
        ],
        Action::Paste(_) => {
            let mut v = vec![entry("Paste", "E77F", "Enter", Op::Open), entry("Copy", "E8C8", "Ctrl+C", Op::CopyText)];
            if item.key.starts_with("v:") {
                v.push(entry("Save as snippet", "E74E", "", Op::SaveSnippet));
                v.push(entry("Remove from history", "E74D", "", Op::RemoveClip));
            } else if item.key.starts_with("n:") {
                v.push(entry("Delete snippet", "E74D", "", Op::DeleteSnippet));
            }
            v
        }
        Action::Run(_) => vec![entry("Run", "E768", "Enter", Op::Open), entry("Save as my own command", "E74E", "", Op::SaveCommand)],
        Action::Url(_) | Action::Copy(_) => vec![entry("Open", "E8E5", "Enter", Op::Open), entry("Copy", "E8C8", "Ctrl+C", Op::CopyText)],
        Action::Pref(crate::search::Pref::EditShortcut(_)) => {
            vec![entry("Change shortcut", "E765", "Enter", Op::Open), entry("Remove shortcut", "E74D", "", Op::RemoveShortcut)]
        }
        Action::Pref(_) | Action::Go(_) | Action::Fill(_) | Action::Nothing => Vec::new(),
    };
    if item.shortcut_target().is_some() {
        v.push(entry("Assign a keyboard shortcut…", "E765", "", Op::Shortcut));
    }
    if item.pinnable() {
        let label = if pinned { "Unpin" } else { "Pin to the top" };
        v.push(entry(label, if pinned { "E77A" } else { "E718" }, "Ctrl+D", Op::Pin));
    }
    // destructive entries sit last
    match &item.action {
        Action::OpenPath { .. } => v.push(entry("Move to Recycle Bin", "E74D", "", Op::Delete)),
        Action::OpenApp(_) => v.push(entry("Force quit", "E8BB", "", Op::Kill)),
        _ => {}
    }
    v
}

pub struct View {
    pub input: String,
    pub caret: usize,
    pub anchor: Option<usize>,
    pub input_scroll: f32,
    pub caret_on: bool,
    pub scope: Scope,
    pub items: Vec<Item>,
    pub rows: Vec<Row>,
    pub content_h: f32,
    pub selected: usize,
    pub moved: bool,
    pub hover: Option<usize>,
    pub hover_tab: Option<usize>,
    pub generation: u64,
    pub shown_generation: u64,
    pub searching: bool,
    pub scroll: Spring,
    pub sel_y: Spring,
    pub sel_h: Spring,
    pub tab_x: Spring,
    pub tab_w: Spring,
    pub preview: Spring,
    pub time: f32,
    pub open_at: f32,
    pub armed: bool,
    pub tiles: Vec<Tile>,
    pub tile_key: String,
    pub toast: Option<(String, f32)>,
    pub menu: Option<Menu>,
    pub capture: Option<Capture>,
    pub status: String,
    pub indexing: bool,
    /// the launch shortcut, e.g. "Alt+Space"
    pub hotkey: String,
    pub animate: bool,
    pub accent: Color,
    pub pinned: bool,
    /// work area of the screen commands will act on, in pixels
    pub screen: (f32, f32),
    pub preview_text: (String, String),
    /// hit boxes in panel coordinates, filled in while painting
    pub tab_rects: Vec<R>,
    pub pin_rect: R,
    pub close_rect: R,
    /// result to select again after the next search
    pub keep_key: Option<String>,
}

impl View {
    pub fn new() -> View {
        View {
            input: String::new(),
            caret: 0,
            anchor: None,
            input_scroll: 0.0,
            caret_on: true,
            scope: Scope::All,
            items: Vec::new(),
            rows: Vec::new(),
            content_h: 0.0,
            selected: 0,
            moved: false,
            hover: None,
            hover_tab: None,
            generation: 0,
            shown_generation: 0,
            searching: false,
            scroll: Spring::default(),
            sel_y: Spring::default(),
            sel_h: Spring::at(0.0),
            tab_x: Spring::default(),
            tab_w: Spring::at(40.0),
            preview: Spring::default(),
            time: 0.0,
            open_at: 0.0,
            armed: false,
            tiles: Vec::new(),
            tile_key: String::new(),
            toast: None,
            menu: None,
            capture: None,
            status: String::new(),
            indexing: false,
            hotkey: "Alt+Space".into(),
            animate: true,
            accent: theme::accent("blue"),
            pinned: false,
            screen: (1920.0, 1032.0),
            preview_text: (String::new(), String::new()),
            tab_rects: Vec::new(),
            pin_rect: R::default(),
            close_rect: R::default(),
            keep_key: None,
        }
    }

    pub fn selected_item(&self) -> Option<&Item> {
        self.items.get(self.selected)
    }

    pub fn has_card(item: &Item) -> bool {
        match &item.action {
            Action::Run(p) if item.kind == ItemKind::Command && item.section == "Command" => p.steps.iter().any(|s| {
                matches!(
                    s,
                    Step::Window(_)
                        | Step::TileAll
                        | Step::Swap(..)
                        | Step::MinimizeAll(_)
                        | Step::CloseAll(_)
                        | Step::RestoreAll
                        | Step::LoadWorkspace(_)
                        | Step::SaveWorkspace(_)
                ) || matches!(s, Step::Web { place, .. } if *place != Place::Keep)
            }),
            _ => false,
        }
    }

    fn row_height(item: &Item) -> f32 {
        if Self::has_card(item) {
            return CARD_H;
        }
        match item.kind {
            ItemKind::Command if item.section == "Command" => 52.0,
            ItemKind::Answer => 64.0,
            ItemKind::Content => 52.0,
            _ => 40.0,
        }
    }

    pub fn relayout(&mut self) {
        self.rows.clear();
        let mut y = 4.0;
        let mut last = "";
        for (i, it) in self.items.iter().enumerate() {
            let header = (it.section != last).then_some(it.section);
            last = it.section;
            if header.is_some() {
                y += HEADER_H;
            }
            let h = Self::row_height(it);
            self.rows.push(Row { item: i, y, h, header });
            y += h + 1.0;
        }
        self.content_h = y + 6.0;
    }

    pub fn set_results(&mut self, generation: u64, items: Vec<Item>, done: bool) {
        if generation != self.generation {
            return;
        }
        let fresh_query = self.shown_generation != generation;
        let mut keep = (!fresh_query && self.moved).then(|| self.selected_item().map(|i| i.key.clone())).flatten();
        if let Some(wanted) = self.keep_key.clone() {
            if items.iter().any(|i| i.key == wanted) {
                keep = Some(wanted);
                self.moved = true;
            }
            if done {
                self.keep_key = None;
            }
        }
        let restored = keep.is_some() && fresh_query;
        self.items = items;
        self.shown_generation = generation;
        self.searching = !done;
        self.relayout();
        self.selected = keep.and_then(|k| self.items.iter().position(|i| i.key == k)).unwrap_or(0);
        if fresh_query {
            if !restored {
                self.scroll.snap(0.0);
                self.moved = false;
            }
            self.armed = false;
        }
        self.hover = None;
        self.menu = None;
        self.follow(fresh_query);
    }

    /// Moves the highlight and scroll position to the selected row.
    pub fn follow(&mut self, jump: bool) {
        let Some(row) = self.rows.get(self.selected) else {
            self.sel_h.snap(0.0);
            self.preview.snap(0.0);
            self.tiles.clear();
            self.tile_key.clear();
            return;
        };
        let (y, h, header) = (row.y, row.h, row.header.is_some());
        if self.sel_h.x < 1.0 || jump {
            self.sel_y.snap(y);
            self.sel_h.snap(h);
        } else {
            self.sel_y.to = y;
            self.sel_h.to = h;
        }
        let top = if header { y - HEADER_H } else { y };
        let max = (self.content_h - BODY_H).max(0.0);
        if top < self.scroll.to {
            self.scroll.to = top.max(0.0);
        } else if y + h + 6.0 > self.scroll.to + BODY_H {
            self.scroll.to = (y + h + 6.0 - BODY_H).min(max);
        }
        if self.selected == 0 {
            self.scroll.to = 0.0;
        }
        self.scroll.to = self.scroll.to.min(max);
        let item = &self.items[self.selected];
        let wants = item.preview.is_some() && self.scope != Scope::Commands;
        self.preview.to = if wants { 1.0 } else { 0.0 };
        if jump && self.items.first().is_some_and(Self::has_card) && self.selected == 0 {
            self.preview.snap(0.0);
        }
        self.update_tiles();
        self.update_preview_text();
    }

    fn update_preview_text(&mut self) {
        let Some(p) = self.selected_item().and_then(|i| i.preview.clone()) else { return };
        if !p.excerpt.is_empty() || p.path.is_empty() || self.preview_text.0 == p.path {
            return;
        }
        let name = p.path.rsplit('\\').next().unwrap_or("").to_lowercase();
        let text = if std::path::Path::new(&p.path).is_dir() {
            std::fs::read_dir(&p.path)
                .map(|d| {
                    let mut names: Vec<(bool, String)> = d
                        .take(40)
                        .filter_map(|e| {
                            let e = e.ok()?;
                            let dir = e.path().is_dir();
                            let n = e.file_name().to_string_lossy().into_owned();
                            Some((!dir, if dir { format!("{n}\\") } else { n }))
                        })
                        .collect();
                    names.sort();
                    names.into_iter().take(14).map(|n| n.1).collect::<Vec<_>>().join("\n")
                })
                .unwrap_or_default()
        } else if matches!(crate::search::extract::priority(&name, 100), Some(1 | 2)) {
            let mut buf = Vec::new();
            if let Ok(f) = std::fs::File::open(&p.path) {
                use std::io::Read;
                let _ = f.take(1400).read_to_end(&mut buf);
            }
            if buf.contains(&0) { String::new() } else { String::from_utf8_lossy(&buf).replace('\t', "  ").replace('\r', "") }
        } else {
            String::new()
        };
        self.preview_text = (p.path, text);
    }

    pub fn select(&mut self, i: usize) {
        if i < self.items.len() && i != self.selected {
            self.selected = i;
            self.armed = false;
            self.follow(false);
        }
        self.moved = true;
    }

    pub fn step_selection(&mut self, delta: i32) {
        let n = self.items.len() as i32;
        if n == 0 {
            return;
        }
        let next = self.selected as i32 + delta;
        let next = if delta.abs() == 1 { next.rem_euclid(n) } else { next.clamp(0, n - 1) };
        self.select(next as usize);
    }

    pub fn wheel(&mut self, notches: f32) {
        let max = (self.content_h - BODY_H).max(0.0);
        self.scroll.to = (self.scroll.to - notches * 82.0).clamp(0.0, max);
    }

    pub fn list_width(&self) -> f32 {
        PANEL_W - PREVIEW_W * self.preview.x.clamp(0.0, 1.0)
    }

    /// Which row is under a point given in panel coordinates.
    pub fn row_at(&self, x: f32, y: f32) -> Option<usize> {
        if x < 8.0 || x > self.list_width() - 8.0 || !(BODY_Y..=BODY_Y + BODY_H).contains(&y) {
            return None;
        }
        let local = y - BODY_Y + self.scroll.x;
        self.rows.iter().position(|r| local >= r.y && local < r.y + r.h)
    }

    // ------------------------------------------------------------ text editing

    pub fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        (a != self.caret).then(|| (a.min(self.caret), a.max(self.caret)))
    }

    pub fn delete_selection(&mut self) -> bool {
        if let Some((a, b)) = self.selection() {
            self.input.replace_range(a..b, "");
            self.caret = a;
            self.anchor = None;
            true
        } else {
            self.anchor = None;
            false
        }
    }

    pub fn insert(&mut self, s: &str) {
        self.delete_selection();
        let clean: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let room = 400usize.saturating_sub(self.input.len());
        let clean: String = clean.chars().take(room).collect();
        self.input.insert_str(self.caret, &clean);
        self.caret += clean.len();
        self.caret_on = true;
    }

    pub fn set_input(&mut self, s: &str) {
        self.input = s.to_string();
        self.caret = self.input.len();
        self.anchor = None;
        self.input_scroll = 0.0;
        self.caret_on = true;
    }

    fn prev_boundary(&self, word: bool) -> usize {
        let before = &self.input[..self.caret];
        if word {
            let t = before.trim_end();
            t.rfind(' ').map(|i| i + 1).unwrap_or(0)
        } else {
            before.char_indices().next_back().map(|c| c.0).unwrap_or(0)
        }
    }

    fn next_boundary(&self, word: bool) -> usize {
        let after = &self.input[self.caret..];
        if word {
            let skip = after.len() - after.trim_start().len();
            self.caret + skip + after[skip..].find(' ').unwrap_or(after.len() - skip)
        } else {
            self.caret + after.chars().next().map(char::len_utf8).unwrap_or(0)
        }
    }

    pub fn move_caret(&mut self, forward: bool, word: bool, extend: bool) {
        self.caret_on = true;
        if extend {
            self.anchor.get_or_insert(self.caret);
        } else if let Some((a, b)) = self.selection() {
            self.caret = if forward { b } else { a };
            self.anchor = None;
            return;
        } else {
            self.anchor = None;
        }
        self.caret = if forward { self.next_boundary(word) } else { self.prev_boundary(word) };
    }

    pub fn home_end(&mut self, end: bool, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.caret);
        } else {
            self.anchor = None;
        }
        self.caret = if end { self.input.len() } else { 0 };
    }

    /// Returns true when the text changed.
    pub fn erase(&mut self, forward: bool, word: bool) -> bool {
        self.caret_on = true;
        if self.delete_selection() {
            return true;
        }
        let (a, b) = if forward { (self.caret, self.next_boundary(word)) } else { (self.prev_boundary(word), self.caret) };
        if a == b {
            return false;
        }
        self.input.replace_range(a..b, "");
        self.caret = a;
        true
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.caret = self.input.len();
    }

    pub fn cycle_scope(&mut self, back: bool) {
        let i = SCOPES.iter().position(|s| s.0 == self.scope).unwrap_or(0);
        let n = SCOPES.len();
        self.scope = SCOPES[(i + if back { n - 1 } else { 1 }) % n].0;
    }

    // ------------------------------------------------------------ command preview

    fn update_tiles(&mut self) {
        let Some(item) = self.selected_item().or(self.items.first()) else { return };
        let card = if Self::has_card(item) { item } else { self.items.first().filter(|i| Self::has_card(i)).unwrap_or(item) };
        let Action::Run(plan) = &card.action else {
            return;
        };
        if !Self::has_card(card) {
            return;
        }
        let plan = plan.clone();
        let key = format!("{:?}", plan.title());
        if key == self.tile_key {
            return;
        }
        self.tile_key = key;
        let specs = tiles_for(&plan);
        // windows already in the picture glide to their new place
        let old = std::mem::take(&mut self.tiles);
        self.tiles = specs
            .into_iter()
            .map(|s| {
                let kept = old.iter().find(|t| t.label == s.label && !s.label.is_empty()).map(|t| t.rect);
                let rect = kept.unwrap_or_else(|| {
                    // new windows grow from the middle of their destination
                    let g = s.goal;
                    let from = [g[0] + g[2] * 0.12, g[1] + g[3] * 0.12, g[2] * 0.76, g[3] * 0.76];
                    [Spring::at(from[0]), Spring::at(from[1]), Spring::at(from[2]), Spring::at(from[3])]
                });
                let mut t = Tile { rect, goal: s.goal, label: s.label, icon: s.icon, closing: s.closing, sized: s.sized };
                for k in 0..4 {
                    t.rect[k].to = t.goal[k];
                }
                t
            })
            .collect();
        if !self.animate {
            for t in &mut self.tiles {
                t.rect.iter_mut().for_each(Spring::finish);
            }
        }
    }

    fn springs(&mut self) -> [&mut Spring; 6] {
        [&mut self.scroll, &mut self.sel_y, &mut self.sel_h, &mut self.tab_x, &mut self.tab_w, &mut self.preview]
    }

    /// Finishes all motion instantly (offscreen rendering).
    pub fn settle(&mut self) {
        self.time = 60.0;
        self.open_at = 0.0;
        self.springs().into_iter().for_each(Spring::finish);
        for t in &mut self.tiles {
            t.rect.iter_mut().for_each(Spring::finish);
        }
        if let Some(m) = &mut self.menu {
            m.open.finish();
        }
    }

    pub fn flash(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), self.time));
    }

    /// Advances animations. Returns true while something is still moving.
    pub fn tick(&mut self, dt: f32) -> bool {
        self.time += dt;
        let mut moving = false;
        if self.animate {
            moving |= self.scroll.step(dt, 420.0);
            moving |= self.sel_y.step(dt, 1400.0);
            moving |= self.sel_h.step(dt, 1400.0);
            moving |= self.tab_x.step(dt, 700.0);
            moving |= self.tab_w.step(dt, 700.0);
            moving |= self.preview.step(dt, 520.0);
            if let Some(m) = &mut self.menu {
                moving |= m.open.step(dt, 900.0);
            }
            for t in &mut self.tiles {
                for s in &mut t.rect {
                    moving |= s.step(dt, 240.0);
                }
            }
            moving |= self.time - self.open_at < 0.2;
        } else {
            self.settle_in_place();
        }
        if let Some((_, at)) = self.toast {
            moving = true;
            if self.time - at > 2.4 {
                self.toast = None;
            }
        }
        moving
    }

    fn settle_in_place(&mut self) {
        self.springs().into_iter().for_each(Spring::finish);
        for t in &mut self.tiles {
            t.rect.iter_mut().for_each(Spring::finish);
        }
        if let Some(m) = &mut self.menu {
            m.open.finish();
        }
    }
}

struct TileSpec {
    goal: [f32; 4],
    label: String,
    icon: String,
    closing: bool,
    sized: bool,
}

fn spec(goal: [f32; 4], label: impl Into<String>, icon: impl Into<String>) -> TileSpec {
    TileSpec { goal, label: label.into(), icon: icon.into(), closing: false, sized: true }
}

fn tiles_for(plan: &Plan) -> Vec<TileSpec> {
    let mut out: Vec<TileSpec> = Vec::new();
    let rect = |s: wm::Slot| [s.x, s.y, s.w, s.h];
    let mut loose = 0;
    for step in &plan.steps {
        match step {
            Step::Window(w) => {
                let closing = matches!(w.verb, Verb::Close | Verb::Kill);
                let mut sized = false;
                let goal = match (w.place, w.verb) {
                    (_, Verb::Close | Verb::Kill) => {
                        loose += 1;
                        [0.06 + 0.2 * loose as f32, 0.27, 0.34, 0.42]
                    }
                    (Place::At(s), _) => {
                        sized = true;
                        rect(s)
                    }
                    (Place::Max, _) => {
                        sized = true;
                        [0.0, 0.0, 1.0, 1.0]
                    }
                    (Place::Min, _) | (_, Verb::Minimize) => {
                        loose += 1;
                        [0.14 * loose as f32, 0.88, 0.13, 0.12]
                    }
                    _ => {
                        loose += 1;
                        let o = (loose - 1) as f32 * 0.07;
                        [0.2 + o, 0.14 + o, 0.58, 0.64]
                    }
                };
                let label = match &w.target {
                    Target::Active => "This window".to_string(),
                    t => t.name(),
                };
                out.push(TileSpec { goal, label, icon: w.target.icon_key(), closing, sized });
            }
            Step::Web { place: Place::At(s), .. } => out.push(spec(rect(*s), "Web", "glyph:E774")),
            Step::Swap(a, b) => {
                let name = |t: &Option<Target>, d: &str| t.as_ref().map(Target::name).unwrap_or_else(|| d.to_string());
                let icon = |t: &Option<Target>| t.as_ref().map(Target::icon_key).unwrap_or_default();
                out.push(spec(rect(nlp::RIGHT), name(a, "Front"), icon(a)));
                out.push(spec(rect(nlp::LEFT), name(b, "Behind"), icon(b)));
            }
            Step::TileAll | Step::RestoreAll => {
                let windows: Vec<_> = wm::list().into_iter().take(6).collect();
                let slots = nlp::grid(windows.len(), nlp::Layout::Grid);
                for (w, s) in windows.iter().zip(slots) {
                    out.push(spec(rect(s), w.exe.trim_end_matches(".exe"), format!("path:{}", w.path)));
                }
            }
            Step::MinimizeAll(keep) | Step::CloseAll(keep) => {
                let closing = matches!(step, Step::CloseAll(_));
                for (i, t) in keep.iter().enumerate() {
                    let mut s = nlp::grid(keep.len(), nlp::Layout::Split)[i];
                    s.h = if closing { 0.54 } else { 0.82 };
                    out.push(TileSpec { sized: false, ..spec(rect(s), t.name(), t.icon_key()) });
                }
                for i in 0..3 {
                    let goal = if closing {
                        [0.09 + 0.29 * i as f32, if keep.is_empty() { 0.3 } else { 0.62 }, 0.24, 0.3]
                    } else {
                        [0.2 + 0.22 * i as f32, 0.89, 0.17, 0.11]
                    };
                    out.push(TileSpec { closing, sized: false, ..spec(goal, "", "") });
                }
            }
            Step::LoadWorkspace(name) => {
                for s in wm::load_workspace(name).unwrap_or_default().iter().take(6) {
                    let r = if s.maximized { [0.0, 0.0, 1.0, 1.0] } else { rect(s.slot) };
                    let label = s.path.rsplit('\\').next().unwrap_or("").trim_end_matches(".exe").to_string();
                    out.push(spec(r, label, format!("path:{}", s.path)));
                }
            }
            Step::SaveWorkspace(_) => {
                let mons = wm::monitors();
                for w in wm::list().iter().filter(|w| !w.minimized).take(5) {
                    let Some(m) = mons.get(wm::monitor_index_of(w.hwnd)) else { continue };
                    let r = wm::rect_of(w.hwnd);
                    let (mw, mh) = ((m.work.right - m.work.left) as f32, (m.work.bottom - m.work.top) as f32);
                    let goal = [
                        ((r.left - m.work.left) as f32 / mw).clamp(0.0, 0.9),
                        ((r.top - m.work.top) as f32 / mh).clamp(0.0, 0.9),
                        ((r.right - r.left) as f32 / mw).clamp(0.1, 1.0),
                        ((r.bottom - r.top) as f32 / mh).clamp(0.1, 1.0),
                    ];
                    out.insert(0, spec(goal, w.exe.trim_end_matches(".exe"), format!("path:{}", w.path)));
                }
            }
            _ => {}
        }
    }
    out.truncate(8);
    out
}

/// Label and value pairs shown under a file preview.
pub fn file_facts(path: &str, size: Option<u64>, mtime: u32) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let name = path.rsplit('\\').next().unwrap_or("");
    let ext = util::ext_of(name);
    if !ext.is_empty() && size.is_some() {
        out.push(("Type", ext.to_uppercase()));
    } else if size.is_none() {
        out.push(("Type", "Folder".to_string()));
    }
    if let Some(s) = size {
        out.push(("Size", util::human_size(s)));
    }
    if mtime > 0 {
        out.push(("Modified", util::human_age(mtime as u64)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_never_overshoots() {
        let mut s = Spring::at(0.0);
        s.to = 100.0;
        for _ in 0..200 {
            s.step(0.016, 900.0);
            assert!(s.x <= 100.5, "{}", s.x);
        }
        assert!(s.settled());
    }
}
