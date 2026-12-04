//! Renders the launcher to a PNG without opening a window (used to check the design).

use std::cell::RefCell;
use std::sync::Arc;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

use crate::engine::Engine;
use crate::search::{self, Item, SCOPES, Scope};

use super::gfx::{Fonts, Surface};
use super::icons::Icons;
use super::paint;
use super::theme;
use super::view::{CANVAS_H, CANVAS_W, Capture, Menu, Spring, View, menu_for};

pub struct Options {
    pub out: String,
    pub query: String,
    pub scope: Scope,
    pub selected: usize,
    pub menu: bool,
    pub capture: bool,
    /// draw the text caret (frames of an animation alternate it)
    pub caret: bool,
    pub scale: f32,
    /// draw the panel shown beside Windows search instead of the launcher
    pub side: bool,
}

pub fn scope_from(name: &str) -> Scope {
    SCOPES.iter().find(|s| s.1.to_ascii_lowercase().starts_with(&name.to_ascii_lowercase())).map(|s| s.0).unwrap_or(Scope::All)
}

pub fn render(o: &Options) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let engine: Arc<Engine> = Engine::new();
    if engine.apps().is_empty() {
        let list = crate::platform::apps::enumerate();
        crate::platform::apps::save_cache(&list);
        *engine.apps.write().unwrap() = Arc::new(list);
    }
    let results: RefCell<Vec<Item>> = RefCell::new(Vec::new());
    search::run(&engine, &o.query, o.scope, 0, &|items, _| *results.borrow_mut() = items);

    let mut view = View::new();
    let config = engine.config.read().unwrap().clone();
    view.accent = theme::accent(&config.accent);
    view.pinned = config.keep_open;
    view.hotkey = crate::platform::hotkey::pretty(&config.hotkey);
    if let Some(m) = crate::platform::wm::monitors().iter().find(|m| m.primary) {
        view.screen = ((m.work.right - m.work.left) as f32, (m.work.bottom - m.work.top) as f32);
    }
    view.scope = o.scope;
    view.set_input(&o.query);
    view.caret_on = o.caret;
    view.time = 60.0;
    view.set_results(0, results.into_inner(), true);
    view.status = engine.status_text();
    if o.selected > 0 {
        view.select(o.selected);
    }
    if o.menu
        && let Some(item) = view.selected_item()
    {
        let pinned = engine.pins.lock().unwrap().contains(&item.key);
        view.menu = Some(Menu { entries: menu_for(item, pinned), selected: 1, open: Spring::at(1.0), confirm: false });
    }
    if o.capture {
        view.capture = Some(Capture {
            title: "Shortcut to open Chronos".into(),
            keys: "Ctrl+Alt+Space".into(),
            note: "Press Enter to save, or try another combination".into(),
            removable: false,
        });
    }
    let fonts = Fonts::new().map_err(|e| e.to_string())?;
    if o.side {
        let mut side = View::new();
        side.accent = view.accent;
        side.input = o.query.clone();
        side.set_results(0, super::window::side_items(view.items.clone()), true);
        side.selected = o.selected;
        let (w, h) = paint::SIDE_CANVAS;
        let mut surface = Surface::new(w, h, o.scale).map_err(|e| e.to_string())?;
        let mut icons = Icons::immediate();
        let mut hits = Vec::new();
        for _ in 0..2 {
            if !surface.draw(&fonts, |c| paint::side_panel(c, &side, &mut icons, &mut hits)) {
                return Err("drawing failed".into());
            }
        }
        return write_png(&o.out, &surface);
    }
    let mut surface = Surface::new(CANVAS_W, CANVAS_H, o.scale).map_err(|e| e.to_string())?;
    let mut icons = Icons::immediate();
    for _ in 0..2 {
        view.settle();
        if !surface.draw(&fonts, |c| paint::paint(c, &mut view, &mut icons, true)) {
            return Err("drawing failed".into());
        }
    }
    write_png(&o.out, &surface)
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg());
        }
    }
    !c
}

fn write_png(path: &str, s: &Surface) -> Result<(), String> {
    let (w, h) = (s.w as usize, s.h as usize);
    let px = s.pixels();
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            let p = &px[(y * w + x) * 4..(y * w + x) * 4 + 4];
            // composite over a soft desktop-like backdrop
            let t = (x as f32 / w as f32 + y as f32 / h as f32) / 2.0;
            let bg = [38.0 + 40.0 * t, 52.0 + 18.0 * t, 78.0 + 30.0 * (1.0 - t)];
            let keep = 1.0 - p[3] as f32 / 255.0;
            for (i, src) in [p[2], p[1], p[0]].into_iter().enumerate() {
                raw.push((src as f32 + bg[i] * keep).min(255.0) as u8);
            }
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    };
    let mut head = Vec::new();
    head.extend_from_slice(&(w as u32).to_be_bytes());
    head.extend_from_slice(&(h as u32).to_be_bytes());
    head.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6));
    chunk(b"IEND", &[]);
    std::fs::write(path, out).map_err(|e| e.to_string())
}
