//! Draws a `View`. All coordinates are device-independent pixels.

use crate::commands::nlp::{self, Step};
use crate::search::{Action, Item, ItemKind, SCOPES, Scope, step_glyph};

use super::gfx::{Canvas, Color, Font, R};
use super::icons::Icons;
use super::theme::*;
use super::view::*;

const M: f32 = MARGIN;

fn panel() -> R {
    R::new(M, M, PANEL_W, PANEL_H)
}

fn hline(c: &Canvas, x: f32, y: f32, w: f32) {
    c.fill(R::new(x, y, w, 1.0), WHITE.a(LINE));
}

/// `full == false` repaints only the search bar (the blinking caret).
pub fn paint(c: &mut Canvas, v: &mut View, icons: &mut Icons, full: bool) {
    // the window rises a few pixels into place as it fades in
    let rise = if v.animate { (1.0 - ease_out((v.time - v.open_at) / 0.18)) * 7.0 } else { 0.0 };
    c.offset(0.0, rise);
    let strip = R::new(M + 1.0, M + 1.0, PANEL_W - 2.0, SEARCH_H - 2.0);
    if !full && v.menu.is_none() && v.capture.is_none() {
        c.push_clip(strip);
        c.fill(strip, SURFACE);
        search_bar(c, v);
        c.pop_clip();
        return;
    }
    c.clear();
    shell(c);
    search_bar(c, v);
    tabs(c, v);
    body(c, v, icons);
    preview(c, v, icons);
    footer(c, v);
    toast(c, v);
    menu(c, v);
    capture(c, v);
}

/// Shadow with a downward offset, as cast by a surface floating above the desktop.
fn shadow(c: &Canvas, r: R, radius: f32, spread: f32, drop: f32, strength: f32) {
    const STEPS: i32 = 12;
    for i in 0..STEPS {
        let t = (i as f32 + 0.5) / STEPS as f32;
        let d = t * spread;
        let a = strength * (1.0 - t).powi(2);
        c.outline(R::new(r.x - d, r.y - d + drop, r.w + 2.0 * d, r.h + 2.0 * d), radius + d, BLACK.a(a), spread / STEPS as f32 + 0.35);
    }
    c.round(R::new(r.x, r.y + drop, r.w, r.h), radius, BLACK.a(strength));
}

fn shell(c: &Canvas) {
    let p = panel();
    shadow(c, p, R_PANEL, 24.0, 6.0, 0.17);
    c.round(p, R_PANEL, SURFACE);
    c.outline(p.inset(0.5), R_PANEL - 0.5, WHITE.a(EDGE), 1.0);
}

fn placeholder(scope: Scope) -> &'static str {
    match scope {
        Scope::All => "Search or type a command",
        Scope::Apps => "Search applications",
        Scope::Files => "Search files and folders",
        Scope::Content => "Search for words inside documents",
        Scope::Commands => "Search commands",
        Scope::Clipboard => "Search clipboard history",
        Scope::Settings => "Search settings",
    }
}

fn search_bar(c: &mut Canvas, v: &mut View) {
    let p = panel();
    c.glyph("E721", Font::Glyph, R::new(p.x + 16.0, p.y + 18.0, 20.0, 20.0), TEXT_3);

    // right-hand controls
    let esc_w = c.fonts.width("Esc", Font::Small) + 14.0;
    let esc = R::new(p.x + PANEL_W - 14.0 - esc_w, p.y + 18.0, esc_w, 20.0);
    keycap(c, esc.x + esc.w, esc.y, "Esc");
    let pin = R::new(esc.x - 38.0, p.y + 14.0, 28.0, 28.0);
    if v.pinned {
        c.round(pin, 6.0, v.accent.a(0.16));
    }
    c.glyph(if v.pinned { "E841" } else { "E718" }, Font::Glyph, pin, if v.pinned { v.accent } else { TEXT_3 });
    v.pin_rect = R::new(pin.x - M, pin.y - M, pin.w, pin.h);
    v.close_rect = R::new(esc.x - M, esc.y - M, esc.w, esc.h);

    let area = R::new(p.x + 48.0, p.y + 16.0, pin.x - p.x - 60.0, 26.0);
    if v.input.is_empty() {
        c.text(placeholder(v.scope), Font::Input, R::new(area.x + 2.0, area.y, area.w, area.h), TEXT_3);
    }
    let before = c.fonts.width(&v.input[..v.caret], Font::Input);
    if before - v.input_scroll > area.w - 12.0 {
        v.input_scroll = before - area.w + 12.0;
    } else if before - v.input_scroll < 0.0 {
        v.input_scroll = before;
    }
    c.push_clip(R::new(area.x - 2.0, area.y - 4.0, area.w + 4.0, area.h + 8.0));
    let x = area.x - v.input_scroll;
    if let Some((a, b)) = v.selection() {
        let x0 = x + c.fonts.width(&v.input[..a], Font::Input);
        let x1 = x + c.fonts.width(&v.input[..b], Font::Input);
        c.round(R::new(x0, area.y, x1 - x0, 25.0), 3.0, v.accent.a(0.32));
    }
    if !v.input.is_empty() {
        c.text(&v.input, Font::Input, R::new(x, area.y, 6000.0, area.h), TEXT);
    }
    if v.caret_on && v.capture.is_none() {
        c.fill(R::new((x + before).round(), area.y + 2.0, 1.5, 21.0), v.accent);
    }
    c.pop_clip();
}

/// One key, right-aligned at `right`. Returns its width.
fn keycap(c: &Canvas, right: f32, y: f32, label: &str) -> f32 {
    let w = (c.fonts.width(label, Font::Small) + 14.0).max(20.0);
    let r = R::new(right - w, y, w, 20.0);
    c.round(r, R_KEY, WHITE.a(KEY_FILL));
    c.outline(r.inset(0.5), R_KEY - 0.5, WHITE.a(LINE), 1.0);
    c.text_center(label, Font::Small, R::new(r.x, r.y - 0.5, r.w, r.h), TEXT_2);
    w
}

/// A combination such as "Ctrl+Alt+N", right-aligned. Returns the total width.
fn keys(c: &Canvas, right: f32, y: f32, combo: &str) -> f32 {
    let mut at = right;
    for part in combo.split('+').filter(|p| !p.is_empty()).rev() {
        at -= keycap(c, at, y, part) + 3.0;
    }
    right - at - 3.0
}

fn tabs(c: &mut Canvas, v: &mut View) {
    let p = panel();
    let mut x = p.x + 8.0;
    let mut rects = Vec::with_capacity(SCOPES.len());
    for (i, (scope, label)) in SCOPES.iter().enumerate() {
        let w = c.fonts.width(label, Font::Label) + 22.0;
        let r = R::new(x, p.y + SEARCH_H - 3.0, w, 38.0);
        let active = *scope == v.scope;
        if active {
            v.tab_x.to = x;
            v.tab_w.to = w;
            if v.tab_rects.is_empty() || !v.animate {
                v.tab_x.snap(x);
                v.tab_w.snap(w);
            }
        }
        if v.hover_tab == Some(i) && !active {
            c.round(R::new(x + 2.0, r.y + 7.0, w - 4.0, 24.0), 6.0, WHITE.a(HOVER));
        }
        let colour = if active {
            TEXT
        } else if v.hover_tab == Some(i) {
            TEXT_2
        } else {
            TEXT_3
        };
        c.text_center(label, Font::Label, R::new(x, r.y + 8.0, w, 20.0), colour);
        rects.push(R::new(r.x - M, r.y - M, r.w, r.h));
        x += w + 2.0;
    }
    hline(c, p.x + 1.0, p.y + BODY_Y - 1.0, PANEL_W - 2.0);
    c.fill(R::new(v.tab_x.x + 11.0, p.y + BODY_Y - 2.0, (v.tab_w.x - 22.0).max(4.0), 2.0), v.accent);
    v.tab_rects = rects;
}

/// Draws a result's picture: a shell icon, a symbol, an emoji or a colour swatch.
fn icon(c: &mut Canvas, icons: &mut Icons, key: &str, r: R, alpha: f32, tint: Color) {
    if let Some(code) = key.strip_prefix("glyph:") {
        c.round(r, 6.0, WHITE.a(0.055 * alpha));
        let font = if r.w > 36.0 {
            Font::GlyphBig
        } else if r.w >= 24.0 {
            Font::Glyph
        } else {
            Font::GlyphSmall
        };
        c.glyph(code, font, r, tint.a(alpha));
        return;
    }
    if let Some(e) = key.strip_prefix("emoji:") {
        c.text_center(e, Font::Emoji, r.inset(-3.0), WHITE.a(alpha));
        return;
    }
    if let Some(hex) = key.strip_prefix("swatch:") {
        if let Ok(rgb) = u32::from_str_radix(hex, 16) {
            let s = r.inset(r.w * 0.06);
            c.round(s, 5.0, Color::hex(rgb, alpha));
            c.outline(s.inset(0.5), 4.5, WHITE.a(0.22 * alpha), 1.0);
        }
        return;
    }
    let slot = super::icons::cache_key(key);
    match icons.get(key) {
        Some(p) => c.image(&slot, p, r, alpha),
        None => {
            c.round(r.inset(r.w * 0.08), 4.0, WHITE.a(0.07 * alpha));
            let code = if key.starts_with("app:") { "E737" } else { "E7C3" };
            c.glyph(code, Font::GlyphSmall, r, TEXT_3.a(alpha));
        }
    }
}

fn body(c: &mut Canvas, v: &mut View, icons: &mut Icons) {
    let p = panel();
    let width = v.list_width();
    let area = R::new(p.x + 1.0, p.y + BODY_Y, width - 2.0, BODY_H);
    c.push_clip(area);
    if v.items.is_empty() {
        if !v.searching && v.shown_generation == v.generation {
            empty(c, v, R::new(p.x, p.y + BODY_Y, width, BODY_H));
        }
        c.pop_clip();
        return;
    }
    let top = p.y + BODY_Y - v.scroll.x;
    // the selection glides between rows
    if v.sel_h.x > 1.0 {
        let r = R::new(p.x + 8.0, top + v.sel_y.x, width - 16.0, v.sel_h.x);
        if v.armed {
            c.round(r, R_ROW, DANGER.a(0.13));
            c.outline(r.inset(0.5), R_ROW - 0.5, DANGER.a(0.55), 1.0);
        } else {
            c.round(r, R_ROW, WHITE.a(SELECTED));
        }
    }
    for i in 0..v.rows.len() {
        let (y, h, header, index) = {
            let r = &v.rows[i];
            (top + r.y, r.h, r.header, r.item)
        };
        if y + h < area.y || y - HEADER_H > area.y + area.h {
            continue;
        }
        let item = v.items[index].clone();
        if let Some(h) = header {
            c.text(h, Font::Label, R::new(p.x + 18.0, y - HEADER_H + 7.0, 400.0, 18.0), TEXT_3);
        }
        if v.hover == Some(index) && index != v.selected {
            c.round(R::new(p.x + 8.0, y, width - 16.0, h), R_ROW, WHITE.a(HOVER));
        }
        let r = R::new(p.x + 8.0, y, width - 16.0, h);
        if View::has_card(&item) {
            card(c, v, icons, &item, index, r);
        } else {
            row(c, v, icons, &item, index, r);
        }
    }
    c.pop_clip();
    if v.content_h > BODY_H {
        let track = BODY_H - 12.0;
        let len = (track * BODY_H / v.content_h).max(28.0);
        let at = (v.scroll.x / (v.content_h - BODY_H)).clamp(0.0, 1.0) * (track - len);
        c.round(R::new(p.x + width - 5.0, p.y + BODY_Y + 6.0 + at, 2.5, len), 1.2, WHITE.a(0.18));
    }
}

fn empty(c: &Canvas, v: &View, r: R) {
    let cy = r.y + 118.0;
    c.glyph("E721", Font::GlyphBig, R::new(r.x, cy - 44.0, r.w, 40.0), TEXT_3);
    let typed: String = v.input.trim().chars().take(40).collect();
    let title = if typed.is_empty() { "Nothing here yet".to_string() } else { format!("No results for “{typed}”") };
    c.text_center(&title, Font::TitleStrong, R::new(r.x + 30.0, cy + 8.0, r.w - 60.0, 22.0), TEXT);
    let tip = match v.scope {
        Scope::Content => "Documents in your user folders are read. Try fewer words.",
        Scope::Files => "Try part of the name, or an extension such as “.pdf”.",
        Scope::Commands => "Try an everyday phrase, such as “open notepad on the left”.",
        Scope::Clipboard => "Only text copied while Chronos is running is listed.",
        Scope::Apps => "Press Tab to search files instead.",
        Scope::All | Scope::Settings => "Check the spelling, or press Tab to search another way.",
    };
    c.text_center(tip, Font::Body, R::new(r.x + 20.0, cy + 34.0, r.w - 40.0, 20.0), TEXT_2);
}

fn switch(c: &Canvas, right: f32, cy: f32, on: bool, accent: Color) -> f32 {
    let r = R::new(right - 32.0, cy - 9.0, 32.0, 18.0);
    if on {
        c.round(r, 9.0, accent);
        c.circle(r.x + r.w - 9.0, cy, 6.0, SURFACE);
    } else {
        c.round(r, 9.0, SUNKEN);
        c.outline(r.inset(0.5), 8.5, TEXT_3.a(0.8), 1.0);
        c.circle(r.x + 9.0, cy, 5.0, TEXT_2);
    }
    32.0
}

/// The right-hand column of a row. Returns the width it used.
fn trailing(c: &Canvas, v: &View, item: &Item, selected: bool, r: R) -> f32 {
    let right = r.x + r.w - 10.0;
    let cy = r.cy();
    if let Some(on) = item.toggle {
        let w = switch(c, right, cy, on, v.accent);
        let state = if on { "On" } else { "Off" };
        let sw = c.text_right(state, Font::Small, right - w - 8.0, cy - 8.0, TEXT_3);
        return w + sw + 8.0;
    }
    let mut used = 0.0;
    if !item.keys.is_empty() {
        used = keys(c, right, cy - 10.0, &item.keys);
    }
    if !item.tag.is_empty() {
        let at = right - used - if used > 0.0 { 8.0 } else { 0.0 };
        let colour = if selected { TEXT_2 } else { TEXT_3 };
        let w = c.text_right(&item.tag, Font::Small, at, cy - 8.0, colour);
        used += w + if used > 0.0 { 8.0 } else { 0.0 };
    }
    used
}

fn row(c: &mut Canvas, v: &View, icons: &mut Icons, item: &Item, index: usize, r: R) {
    let selected = index == v.selected;
    let command = item.kind == ItemKind::Command && item.section == "Command";
    let answer = item.kind == ItemKind::Answer;
    let tall = r.h > 44.0;
    let size = if tall { 28.0 } else { 22.0 };
    let ir = R::new(r.x + 10.0 + (28.0 - size) / 2.0, r.y + (r.h - size) / 2.0, size, size);
    let tint = if item.needs_confirm() {
        DANGER
    } else if command || answer {
        v.accent
    } else {
        TEXT_2
    };
    icon(c, icons, &item.icon, ir, 1.0, tint);

    let used = trailing(c, v, item, selected, r);
    let tx = r.x + 48.0;
    let avail = (r.x + r.w - tx - used - 22.0).max(40.0);
    let armed = selected && v.armed;
    if answer {
        c.text(&item.title, Font::Big, R::new(tx, r.y + 7.0, avail, 32.0), TEXT);
        c.text(&item.subtitle, Font::Body, R::new(tx, r.y + 39.0, avail, 18.0), TEXT_2);
    } else if tall {
        let font = if command { Font::TitleStrong } else { Font::Title };
        c.text_marked(&item.title, font, R::new(tx, r.y + 7.0, avail, 20.0), TEXT, &item.marks, v.accent);
        let sub_r = R::new(tx, r.y + 28.0, avail, 18.0);
        if armed {
            c.text("Press Enter again to confirm", Font::Body, sub_r, DANGER);
        } else if item.kind == ItemKind::Content {
            c.text_marked(&item.subtitle, Font::Body, sub_r, TEXT_2, &item.sub_marks, v.accent);
        } else {
            c.text(&item.subtitle, Font::Body, sub_r, TEXT_2);
        }
    } else {
        let tw = c.width_marked(&item.title, Font::Title, &item.marks);
        let title_w = if item.subtitle.is_empty() { avail } else { tw.min(avail * 0.72) + 2.0 };
        c.text_marked(&item.title, Font::Title, R::new(tx, r.cy() - 10.0, title_w, 20.0), TEXT, &item.marks, v.accent);
        let sx = tx + tw.min(title_w) + 10.0;
        let rest = tx + avail - sx;
        if armed {
            c.text("Press Enter again to confirm", Font::Body, R::new(sx, r.cy() - 8.5, rest.max(180.0), 18.0), DANGER);
        } else if !item.subtitle.is_empty() && rest > 36.0 {
            c.text(&item.subtitle, Font::Body, R::new(sx, r.cy() - 8.5, rest, 18.0), TEXT_3);
        }
    }
}

/// The command card: what will happen on the left, where the windows will land on the right.
fn card(c: &mut Canvas, v: &mut View, icons: &mut Icons, item: &Item, index: usize, r: R) {
    let Action::Run(plan) = &item.action else { return };

    // a miniature of the user's own screen, with its real proportions
    let (sw, sh) = v.screen;
    let k = (232.0 / sw.max(1.0)).min(132.0 / sh.max(1.0));
    let (w, h) = (sw * k, sh * k);
    let screen = R::new(r.x + r.w - w - 16.0, r.y + (r.h - h - 6.0) / 2.0, w, h);
    let left_w = screen.x - r.x - 40.0;

    let mut y = r.y + 16.0;
    for step in plan.steps.iter().take(4) {
        let ir = R::new(r.x + 12.0, y + 1.0, 18.0, 18.0);
        match step {
            Step::Window(win) => icon(c, icons, &win.target.icon_key(), ir, 1.0, TEXT_2),
            Step::Unknown(_) => c.glyph("E7BA", Font::GlyphSmall, ir, WARNING),
            other => c.glyph(step_glyph(other), Font::GlyphSmall, ir, TEXT_2),
        }
        let colour = if matches!(step, Step::Unknown(_)) { WARNING } else { TEXT };
        c.text(&nlp::describe(step), Font::Title, R::new(r.x + 40.0, y, left_w, 20.0), colour);
        y += 24.0;
    }
    if plan.steps.len() > 4 {
        c.text(&format!("{} more steps", plan.steps.len() - 4), Font::Body, R::new(r.x + 40.0, y, left_w, 18.0), TEXT_3);
    }

    // primary action
    let selected = index == v.selected;
    let label = if v.armed && selected { "Confirm" } else { "Run command" };
    let fill = if v.armed && selected {
        DANGER
    } else if selected {
        v.accent
    } else {
        WHITE.a(KEY_FILL)
    };
    let ink = if selected { SURFACE } else { TEXT };
    let lw = c.fonts.width(label, Font::Button);
    let button = R::new(r.x + 12.0, r.y + r.h - 40.0, lw + 44.0, 28.0);
    c.round(button, 6.0, fill);
    c.text(label, Font::Button, R::new(button.x + 12.0, button.y + 6.0, lw + 4.0, 18.0), ink);
    c.glyph("E751", Font::GlyphSmall, R::new(button.x + lw + 20.0, button.y + 8.0, 14.0, 14.0), ink);
    let note = if v.armed && selected {
        Some(("Press Enter again", DANGER))
    } else if plan.needs_confirm() {
        Some(("Asks you to confirm", TEXT_3))
    } else {
        None
    };
    if let Some((text, colour)) = note {
        c.text(text, Font::Small, R::new(button.x + button.w + 10.0, button.y + 6.5, left_w - button.w, 16.0), colour);
    }

    // the screen itself
    let frame = screen.inset(-4.0);
    c.round(R::new(frame.x, frame.y, frame.w, frame.h + 6.0), 8.0, SUNKEN);
    c.outline(R::new(frame.x + 0.5, frame.y + 0.5, frame.w - 1.0, frame.h + 5.0), 7.5, WHITE.a(EDGE), 1.0);
    c.fill(R::new(screen.x, screen.y + screen.h + 3.0, screen.w, 3.0), WHITE.a(0.10));
    c.push_clip(frame);
    for i in 0..v.tiles.len() {
        let t = v.tiles[i].clone();
        let q = |n: usize| t.rect[n].x;
        let tr = R::new(screen.x + q(0) * screen.w, screen.y + q(1) * screen.h, (q(2) * screen.w).max(2.0), (q(3) * screen.h).max(2.0))
            .inset(1.5);
        if tr.w <= 1.0 || tr.h <= 1.0 {
            continue;
        }
        let tone = if t.closing { DANGER } else { v.accent };
        c.round(tr, 4.0, RAISED);
        c.round(tr, 4.0, tone.a(0.10));
        c.outline(tr.inset(0.5), 3.5, tone.a(0.75), 1.0);
        if t.closing {
            if tr.w > 16.0 && tr.h > 16.0 {
                c.glyph("E8BB", Font::GlyphSmall, tr, DANGER);
            }
            continue;
        }
        if tr.w < 22.0 || tr.h < 22.0 {
            continue;
        }
        let s = 20.0f32.min(tr.w - 6.0).min(tr.h - 6.0);
        let dims = format!("{} × {}", (t.goal[2] * sw).round() as i32, (t.goal[3] * sh).round() as i32);
        let named = tr.h > 48.0 && tr.w > 52.0;
        let measured = t.sized && tr.h > 64.0 && tr.w > c.fonts.width(&dims, Font::Micro) + 8.0;
        let block = s + if named { 15.0 } else { 0.0 } + if measured { 13.0 } else { 0.0 };
        let mut at = tr.cy() - block / 2.0;
        if !t.icon.is_empty() {
            icon(c, icons, &t.icon, R::new(tr.cx() - s / 2.0, at, s, s), 1.0, TEXT_2);
        }
        at += s + 2.0;
        if named {
            c.text_center(&t.label, Font::Small, R::new(tr.x + 3.0, at, tr.w - 6.0, 15.0), TEXT);
            at += 14.0;
        }
        if measured {
            c.text_center(&dims, Font::Micro, R::new(tr.x + 2.0, at, tr.w - 4.0, 13.0), TEXT_2);
        }
    }
    c.pop_clip();
}

fn preview(c: &mut Canvas, v: &mut View, icons: &mut Icons) {
    let amount = v.preview.x.clamp(0.0, 1.0);
    if amount < 0.02 {
        return;
    }
    let p = panel();
    let x = p.x + v.list_width();
    let area = R::new(x, p.y + BODY_Y, p.x + p.w - x - 1.0, BODY_H);
    c.push_clip(area);
    c.fill(R::new(x, area.y, 1.0, area.h), WHITE.a(LINE));
    let Some(item) = v.selected_item().cloned() else {
        c.pop_clip();
        return;
    };
    let Some(info) = item.preview.clone() else {
        c.pop_clip();
        return;
    };
    let w = PREVIEW_W - 32.0;
    let left = x + 16.0;
    let mut y = area.y + 14.0;
    let a = amount;
    if info.path.is_empty() {
        let heading = if item.key.starts_with("n:") { "Snippet" } else { "Copied text" };
        c.text(heading, Font::Label, R::new(left, y, w, 18.0), TEXT_3.a(a));
        c.paragraph(&info.excerpt, Font::Body, R::new(left, y + 26.0, w, area.h - 52.0), TEXT.a(a), &[], v.accent);
        c.pop_clip();
        return;
    }
    let ext = crate::util::ext_of(&item.title);
    let picture = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp");
    if picture {
        let frame = R::new(left, y, w, 146.0);
        c.round(frame, 8.0, SUNKEN.a(a));
        icon(c, icons, &format!("thumb:{}", info.path), frame.inset(8.0), a, TEXT_2);
        y += 160.0;
    } else {
        icon(c, icons, &item.icon, R::new(left, y, 40.0, 40.0), a, TEXT_2);
        y += 52.0;
    }
    c.paragraph(&item.title, Font::TitleStrong, R::new(left, y, w, 38.0), TEXT.a(a), &item.marks, v.accent.a(a));
    let lines = if c.fonts.width(&item.title, Font::TitleStrong) > w { 2.0 } else { 1.0 };
    y += 19.0 * lines + 8.0;
    for (label, value) in file_facts(&info.path, info.size, info.mtime) {
        c.text(label, Font::Small, R::new(left, y, 70.0, 16.0), TEXT_3.a(a));
        c.text(&value, Font::Small, R::new(left + 70.0, y, w - 70.0, 16.0), TEXT_2.a(a));
        y += 18.0;
    }
    let folder = crate::util::tilde(info.path.rsplit_once('\\').map(|s| s.0).unwrap_or(&info.path));
    let folder = folder.as_str();
    c.text("Where", Font::Small, R::new(left, y, 70.0, 16.0), TEXT_3.a(a));
    c.paragraph(folder, Font::Small, R::new(left + 70.0, y, w - 70.0, 32.0), TEXT_2.a(a), &[], v.accent);
    y += if c.fonts.width(folder, Font::Small) > w - 70.0 { 34.0 } else { 20.0 };

    let excerpt = if info.excerpt.is_empty() && v.preview_text.0 == info.path { v.preview_text.1.clone() } else { info.excerpt.clone() };
    let rest = area.y + area.h - y - 16.0;
    if !excerpt.is_empty() && rest > 28.0 {
        y += 6.0;
        hline(c, left, y, w);
        let lower = excerpt.to_ascii_lowercase();
        let mut marks = Vec::new();
        for t in info.terms.iter().filter(|t| !t.is_empty()) {
            let t = t.to_ascii_lowercase();
            marks.extend(lower.match_indices(&t).take(12).map(|(i, m)| (i, i + m.len())));
        }
        c.paragraph(&excerpt, Font::Small, R::new(left, y + 9.0, w, rest - 4.0), TEXT_2.a(a), &marks, v.accent.a(a));
    }
    c.pop_clip();
}

fn footer(c: &mut Canvas, v: &View) {
    let p = panel();
    let y = p.y + FOOT_Y;
    c.push_clip(R::new(p.x, y, PANEL_W, FOOT_H));
    c.round(p.inset(1.0), R_PANEL - 1.0, SUNKEN);
    c.pop_clip();
    hline(c, p.x + 1.0, y, PANEL_W - 2.0);

    let item = v.selected_item();
    let (primary, more): (Option<&str>, bool) = match item.map(|i| &i.action) {
        Some(Action::OpenPath { .. }) | Some(Action::OpenApp(_)) => (Some("Open"), true),
        Some(Action::SwitchWindow(_)) => (Some("Switch"), true),
        Some(Action::Run(_)) => (Some("Run"), true),
        Some(Action::Paste(_)) => (Some("Paste"), true),
        Some(Action::Copy(_)) => (Some("Copy"), true),
        Some(Action::Url(_)) => (Some("Open"), true),
        Some(Action::Fill(_)) => (Some("Use"), false),
        Some(Action::Go(_)) => (Some("Show"), false),
        Some(Action::Pref(_)) => (Some(if item.is_some_and(|i| i.toggle.is_some()) { "Turn on or off" } else { "Select" }), false),
        Some(Action::Nothing) | None => (None, false),
    };
    let mut right = p.x + PANEL_W - 10.0;
    let ky = y + 10.0;
    if more {
        right -= keys(c, right, ky, "Ctrl+K") + 7.0;
        right -= c.text_right("Actions", Font::Small, right, y + 11.5, TEXT_2) + 12.0;
        c.fill(R::new(right, y + 12.0, 1.0, 16.0), WHITE.a(EDGE));
        right -= 12.0;
    }
    if let Some(label) = primary {
        right -= keycap(c, right, ky, "Enter") + 7.0;
        right -= c.text_right(label, Font::Label, right, y + 11.5, TEXT) + 14.0;
    } else {
        right -= keycap(c, right, ky, "Tab") + 7.0;
        right -= c.text_right("Next tab", Font::Small, right, y + 11.5, TEXT_2) + 14.0;
    }
    let mut x = p.x + 16.0;
    if v.indexing {
        c.glyph("E895", Font::GlyphSmall, R::new(x, y + 13.0, 14.0, 14.0), v.accent);
        x += 21.0;
    }
    c.text(&v.status, Font::Small, R::new(x, y + 11.5, (right - x).max(0.0), 16.0), TEXT_3);
}

fn menu(c: &mut Canvas, v: &View) {
    let Some(m) = &v.menu else { return };
    let p = panel();
    let t = m.open.x.clamp(0.0, 1.0);
    let base = menu_rect(m.entries.len());
    let r = R::new(p.x + base.x, p.y + base.y + (1.0 - t) * 6.0, base.w, base.h);
    c.round(p.inset(1.0), R_PANEL - 1.0, BLACK.a(0.28 * t));
    shadow(c, r, R_POPOVER, 18.0, 5.0, 0.16 * t);
    c.round(r, R_POPOVER, RAISED.a(t));
    c.outline(r.inset(0.5), R_POPOVER - 0.5, WHITE.a(EDGE * t), 1.0);
    for (i, e) in m.entries.iter().enumerate() {
        let row = R::new(r.x + 5.0, r.y + 6.0 + i as f32 * MENU_ROW, r.w - 10.0, MENU_ROW);
        if i == m.selected {
            c.round(row, 6.0, if e.danger() { DANGER.a(0.15 * t) } else { WHITE.a(0.09 * t) });
        }
        let colour = if e.danger() { DANGER } else { TEXT };
        c.glyph(e.glyph, Font::GlyphSmall, R::new(row.x + 8.0, row.y + 7.0, 14.0, 14.0), if e.danger() { DANGER } else { TEXT_2 }.a(t));
        let confirming = m.confirm && i == m.selected;
        let label = if confirming { "Press Enter again to confirm" } else { e.label };
        c.text(label, Font::Body, R::new(row.x + 32.0, row.y + 5.5, row.w - 40.0, 18.0), colour.a(t));
        if !confirming && !e.keys.is_empty() {
            c.text_right(e.keys, Font::Small, row.x + row.w - 9.0, row.y + 6.0, TEXT_3.a(t));
        }
    }
}

fn capture(c: &mut Canvas, v: &View) {
    let Some(cap) = &v.capture else { return };
    let p = panel();
    c.round(p.inset(1.0), R_PANEL - 1.0, BLACK.a(0.55));
    let r = R::new(p.cx() - 210.0, p.y + 150.0, 420.0, 188.0);
    shadow(c, r, R_POPOVER, 22.0, 6.0, 0.18);
    c.round(r, R_POPOVER, RAISED);
    c.outline(r.inset(0.5), R_POPOVER - 0.5, WHITE.a(EDGE), 1.0);
    c.text_center(&cap.title, Font::TitleStrong, R::new(r.x + 16.0, r.y + 18.0, r.w - 32.0, 20.0), TEXT);
    let slot = R::new(r.x + 20.0, r.y + 52.0, r.w - 40.0, 48.0);
    c.round(slot, 7.0, SUNKEN);
    c.outline(slot.inset(0.5), 6.5, v.accent.a(0.65), 1.0);
    if cap.keys.is_empty() {
        c.text_center("Press the keys you want to use", Font::Body, slot, TEXT_3);
    } else {
        let parts: Vec<&str> = cap.keys.split('+').collect();
        let total: f32 = parts.iter().map(|s| (c.fonts.width(s, Font::Small) + 14.0).max(20.0) + 3.0).sum::<f32>() - 3.0;
        keys(c, slot.cx() + total / 2.0, slot.cy() - 10.0, &cap.keys);
    }
    c.text_center(&cap.note, Font::Small, R::new(r.x + 16.0, r.y + 110.0, r.w - 32.0, 18.0), TEXT_2);
    hline(c, r.x + 1.0, r.y + 144.0, r.w - 2.0);
    let mut right = r.x + r.w - 14.0;
    right -= keycap(c, right, r.y + 156.0, "Esc") + 7.0;
    right -= c.text_right("Cancel", Font::Small, right, r.y + 157.5, TEXT_2) + 16.0;
    if cap.removable {
        right -= keycap(c, right, r.y + 156.0, "Backspace") + 7.0;
        c.text_right("Remove shortcut", Font::Small, right, r.y + 157.5, TEXT_2);
    }
}

fn toast(c: &mut Canvas, v: &View) {
    let Some((text, at)) = &v.toast else { return };
    let p = panel();
    let age = v.time - at;
    let (enter, leave) = if v.animate { (ease_out(age / 0.2), ((age - 2.15) / 0.2).clamp(0.0, 1.0)) } else { (1.0, 0.0) };
    let a = (enter * (1.0 - leave)).clamp(0.0, 1.0);
    let w = (c.fonts.width(text, Font::Body) + 52.0).min(PANEL_W - 80.0);
    let r = R::new(p.cx() - w / 2.0, p.y + FOOT_Y - 44.0 + (1.0 - enter) * 8.0, w, 32.0);
    shadow(c, r, 8.0, 12.0, 3.0, 0.14 * a);
    c.round(r, 8.0, RAISED.a(a));
    c.outline(r.inset(0.5), 7.5, WHITE.a(EDGE * a), 1.0);
    c.glyph("E946", Font::GlyphSmall, R::new(r.x + 12.0, r.y + 9.0, 14.0, 14.0), v.accent.a(a));
    c.text(text, Font::Body, R::new(r.x + 34.0, r.y + 7.5, w - 42.0, 18.0), TEXT.a(a));
}

/// Width of the panel shown beside Windows search, without its shadow margin.
pub const SIDE_W: f32 = 380.0;
/// Room around the side panel for its shadow.
pub const SIDE_M: f32 = 24.0;
pub const SIDE_ROWS: usize = 6;
const SIDE_HEAD: f32 = 40.0;
const SIDE_FOOT: f32 = 34.0;
pub const SIDE_CANVAS: (f32, f32) = (SIDE_W + 2.0 * SIDE_M, 2.0 * SIDE_M + SIDE_HEAD + SIDE_ROWS as f32 * 60.0 + 8.0 + SIDE_FOOT);

fn side_row_h(item: &Item) -> f32 {
    if item.kind == ItemKind::Answer { 60.0 } else { 48.0 }
}

/// The panel beside Windows search: a short list of Chronos results for what is typed there.
/// Fills `hits` with each row's index and rectangle, for the mouse.
pub fn side_panel(c: &mut Canvas, v: &View, icons: &mut Icons, hits: &mut Vec<(usize, R)>) {
    c.clear();
    hits.clear();
    let count = v.items.len().min(SIDE_ROWS);
    let list_h = if count == 0 { 56.0 } else { v.items[..count].iter().map(side_row_h).sum::<f32>() + 8.0 };
    let p = R::new(SIDE_M, SIDE_M, SIDE_W, SIDE_HEAD + list_h + SIDE_FOOT);
    shadow(c, p, R_PANEL, 20.0, 5.0, 0.17);
    c.round(p, R_PANEL, SURFACE);
    c.outline(p.inset(0.5), R_PANEL - 0.5, WHITE.a(EDGE), 1.0);

    c.glyph("E721", Font::GlyphSmall, R::new(p.x + 14.0, p.y + 12.0, 16.0, 16.0), v.accent);
    c.text("Chronos", Font::Label, R::new(p.x + 38.0, p.y + 11.0, 120.0, 18.0), TEXT_2);
    let state = if v.searching && count == 0 { "Searching" } else { "Files, apps and answers" };
    c.text_right(state, Font::Small, p.x + p.w - 14.0, p.y + 12.0, TEXT_3);
    hline(c, p.x + 1.0, p.y + SIDE_HEAD, SIDE_W - 2.0);

    let mut y = p.y + SIDE_HEAD + 4.0;
    if count == 0 {
        let note = if v.searching { "Looking through your files" } else { "Nothing on this PC matches" };
        c.text_center(note, Font::Body, R::new(p.x, y + 16.0, SIDE_W, 20.0), TEXT_3);
    }
    for i in 0..count {
        let item = &v.items[i];
        let r = R::new(p.x + 6.0, y, SIDE_W - 12.0, side_row_h(item));
        if i == v.selected {
            c.round(r, R_ROW, WHITE.a(SELECTED));
        } else if v.hover == Some(i) {
            c.round(r, R_ROW, WHITE.a(HOVER));
        }
        row(c, v, icons, item, i, r);
        hits.push((i, r));
        y += r.h;
    }

    let fy = p.y + p.h - SIDE_FOOT;
    hline(c, p.x + 1.0, fy, SIDE_W - 2.0);
    let x = p.x + p.w - 12.0;
    let w = keys(c, x, fy + 7.0, "Ctrl+Enter");
    c.text_right("open", Font::Small, x - w - 6.0, fy + 9.0, TEXT_3);
    // the same keys, laid out from the left
    let mut at = p.x + 14.0;
    for label in ["Ctrl", "↑", "↓"] {
        let kw = (c.fonts.width(label, Font::Small) + 14.0).max(20.0);
        keycap(c, at + kw, fy + 7.0, label);
        at += kw + 3.0;
    }
    c.text("choose", Font::Small, R::new(at + 3.0, fy + 9.0, 80.0, 16.0), TEXT_3);
}
