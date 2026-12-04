//! Direct2D software rendering into a 32-bit DIB that backs a layered window.
//! No GPU device is created, which keeps the process small.

use std::collections::HashMap;

use windows::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GdiFlush, HBITMAP, HDC, HGDIOBJ, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{PCWSTR, w};
use windows_numerics::{Matrix3x2, Vector2};

use super::icons::Pixels;

#[derive(Clone, Copy)]
pub struct Color(pub f32, pub f32, pub f32, pub f32);

impl Color {
    pub const fn hex(rgb: u32, a: f32) -> Color {
        Color(((rgb >> 16) & 0xFF) as f32 / 255.0, ((rgb >> 8) & 0xFF) as f32 / 255.0, (rgb & 0xFF) as f32 / 255.0, a)
    }
    pub fn a(self, a: f32) -> Color {
        Color(self.0, self.1, self.2, a)
    }
    pub fn mix(self, o: Color, t: f32) -> Color {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Color(l(self.0, o.0), l(self.1, o.1), l(self.2, o.2), l(self.3, o.3))
    }
    fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0, g: self.1, b: self.2, a: self.3 }
    }
}

#[derive(Clone, Copy, Default)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> R {
        R { x, y, w, h }
    }
    pub fn inset(self, d: f32) -> R {
        R::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn cx(self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(self) -> f32 {
        self.y + self.h / 2.0
    }
    fn d2d(self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w.max(0.0), bottom: self.y + self.h.max(0.0) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Font {
    Input,
    Title,
    TitleStrong,
    Body,
    Small,
    Label,
    Button,
    Micro,
    Big,
    Emoji,
    Glyph,
    GlyphBig,
    GlyphSmall,
}

pub struct Fonts {
    pub dwrite: IDWriteFactory,
    formats: HashMap<Font, IDWriteTextFormat>,
}

impl Fonts {
    pub fn new() -> windows::core::Result<Fonts> {
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let mut has_fluent = false;
        unsafe {
            let mut set = None;
            if dwrite.GetSystemFontCollection(&mut set, false).is_ok()
                && let Some(c) = set
            {
                let (mut i, mut found) = (0u32, windows::core::BOOL(0));
                if c.FindFamilyName(w!("Segoe Fluent Icons"), &mut i, &mut found).is_ok() {
                    has_fluent = found.as_bool();
                }
            }
        }
        let icons: PCWSTR = if has_fluent { w!("Segoe Fluent Icons") } else { w!("Segoe MDL2 Assets") };
        let display: PCWSTR = w!("Segoe UI Variable Display");
        let text: PCWSTR = w!("Segoe UI Variable Text");
        let mut formats = HashMap::new();
        // one family, a compact scale: weight and tone carry the hierarchy
        let table = [
            (Font::Input, display, 18.0, DWRITE_FONT_WEIGHT_NORMAL, false),
            (Font::Title, text, 13.5, DWRITE_FONT_WEIGHT_NORMAL, false),
            (Font::TitleStrong, text, 13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false),
            (Font::Body, text, 12.0, DWRITE_FONT_WEIGHT_NORMAL, false),
            (Font::Small, text, 11.5, DWRITE_FONT_WEIGHT_NORMAL, false),
            (Font::Label, text, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false),
            (Font::Button, text, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false),
            (Font::Micro, text, 10.0, DWRITE_FONT_WEIGHT_NORMAL, false),
            (Font::Big, display, 22.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false),
            (Font::Emoji, w!("Segoe UI Emoji"), 17.0, DWRITE_FONT_WEIGHT_NORMAL, true),
            (Font::Glyph, icons, 15.0, DWRITE_FONT_WEIGHT_NORMAL, true),
            (Font::GlyphBig, icons, 28.0, DWRITE_FONT_WEIGHT_NORMAL, true),
            (Font::GlyphSmall, icons, 12.0, DWRITE_FONT_WEIGHT_NORMAL, true),
        ];
        for (key, family, size, weight, centred) in table {
            let f = unsafe {
                dwrite.CreateTextFormat(family, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?
            };
            unsafe {
                if centred {
                    f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                    f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                }
            }
            formats.insert(key, f);
        }
        Ok(Fonts { dwrite, formats })
    }

    pub fn layout(&self, text: &str, font: Font, w: f32, h: f32, wrap: bool) -> Option<IDWriteTextLayout> {
        let u: Vec<u16> = text.encode_utf16().collect();
        let format = self.formats.get(&font)?;
        unsafe {
            let layout = self.dwrite.CreateTextLayout(&u, format, w.max(1.0), h.max(1.0)).ok()?;
            if wrap {
                let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            } else {
                let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            }
            if !matches!(font, Font::Glyph | Font::GlyphBig | Font::GlyphSmall | Font::Emoji) {
                let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(format) {
                    let _ = layout.SetTrimming(&trim, &sign);
                }
            }
            Some(layout)
        }
    }

    pub fn width(&self, text: &str, font: Font) -> f32 {
        let Some(l) = self.layout(text, font, 4000.0, 100.0, false) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
        }
        m.widthIncludingTrailingWhitespace
    }
}

/// An offscreen premultiplied BGRA canvas.
pub struct Surface {
    pub dc: HDC,
    dib: HBITMAP,
    old: HGDIOBJ,
    pub bits: *mut u8,
    pub w: i32,
    pub h: i32,
    pub scale: f32,
    _factory: ID2D1Factory,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    bitmaps: HashMap<String, ID2D1Bitmap>,
}

impl Surface {
    pub fn new(w_dip: f32, h_dip: f32, scale: f32) -> windows::core::Result<Surface> {
        let w = (w_dip * scale).ceil() as i32;
        let h = (h_dip * scale).ceil() as i32;
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = factory.CreateDCRenderTarget(&props)?;
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let dib = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old = SelectObject(dc, dib.into());
            rt.BindDC(dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&Color(1.0, 1.0, 1.0, 1.0).d2d(), None)?;
            Ok(Surface { dc, dib, old, bits: bits as *mut u8, w, h, scale, _factory: factory, rt, brush, bitmaps: HashMap::new() })
        }
    }

    pub fn draw(&mut self, fonts: &Fonts, f: impl FnOnce(&mut Canvas)) -> bool {
        unsafe {
            self.rt.BeginDraw();
            {
                let mut c = Canvas { s: self, fonts };
                f(&mut c);
            }
            let ok = self.rt.EndDraw(None, None).is_ok();
            let _ = GdiFlush();
            ok
        }
    }

    pub fn forget_bitmap(&mut self, key: &str) {
        self.bitmaps.remove(key);
    }

    pub fn present(&self, hwnd: HWND, x: i32, y: i32, alpha: f32) {
        let position = POINT { x, y };
        let size = SIZE { cx: self.w, cy: self.h };
        let source = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (alpha.clamp(0.0, 1.0) * 255.0) as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&position),
                Some(&size),
                Some(self.dc),
                Some(&source),
                Default::default(),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    pub fn pixels(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize) }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.dib.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub struct Canvas<'a> {
    s: &'a mut Surface,
    pub fonts: &'a Fonts,
}

impl Canvas<'_> {
    fn brush(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.s.brush.SetColor(&c.d2d()) };
        &self.s.brush
    }

    pub fn clear(&self) {
        unsafe { self.s.rt.Clear(Some(&Color(0.0, 0.0, 0.0, 0.0).d2d())) };
    }

    pub fn push_clip(&self, r: R) {
        unsafe { self.s.rt.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) };
    }

    pub fn pop_clip(&self) {
        unsafe { self.s.rt.PopAxisAlignedClip() };
    }

    /// Moves everything drawn afterwards.
    pub fn offset(&self, x: f32, y: f32) {
        let m = Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: x, M32: y };
        unsafe { self.s.rt.SetTransform(&m) };
    }

    pub fn fill(&self, r: R, c: Color) {
        unsafe { self.s.rt.FillRectangle(&r.d2d(), self.brush(c)) };
    }

    pub fn round(&self, r: R, radius: f32, c: Color) {
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.s.rt.FillRoundedRectangle(&rr, self.brush(c)) };
    }

    pub fn outline(&self, r: R, radius: f32, c: Color, width: f32) {
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.s.rt.DrawRoundedRectangle(&rr, self.brush(c), width, None) };
    }

    pub fn circle(&self, x: f32, y: f32, radius: f32, c: Color) {
        let e = D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: radius, radiusY: radius };
        unsafe { self.s.rt.FillEllipse(&e, self.brush(c)) };
    }

    pub fn text(&self, s: &str, font: Font, r: R, c: Color) {
        if let Some(l) = self.fonts.layout(s, font, r.w, r.h, false) {
            self.draw_layout(&l, r.x, r.y, c);
        }
    }

    pub fn paragraph(&self, s: &str, font: Font, r: R, c: Color, marks: &[(usize, usize)], mark: Color) {
        if let Some(l) = self.fonts.layout(s, font, r.w, r.h, true) {
            self.mark(&l, s, marks, mark);
            self.push_clip(r);
            self.draw_layout(&l, r.x, r.y, c);
            self.pop_clip();
        }
    }

    pub fn text_right(&self, s: &str, font: Font, right: f32, y: f32, c: Color) -> f32 {
        let w = self.fonts.width(s, font);
        self.text(s, font, R::new(right - w - 1.0, y, w + 4.0, 22.0), c);
        w
    }

    pub fn text_center(&self, s: &str, font: Font, r: R, c: Color) {
        if let Some(l) = self.fonts.layout(s, font, r.w, r.h, false) {
            unsafe {
                let _ = l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            }
            self.draw_layout(&l, r.x, r.y, c);
        }
    }

    fn mark(&self, l: &IDWriteTextLayout, s: &str, marks: &[(usize, usize)], colour: Color) {
        if marks.is_empty() {
            return;
        }
        let Ok(brush) = (unsafe { self.s.rt.CreateSolidColorBrush(&colour.d2d(), None) }) else { return };
        for &(a, b) in marks {
            let (Some(head), Some(mid)) = (s.get(..a), s.get(a..b)) else { continue };
            let range = DWRITE_TEXT_RANGE { startPosition: head.encode_utf16().count() as u32, length: mid.encode_utf16().count() as u32 };
            unsafe {
                let _ = l.SetDrawingEffect(&brush, range);
                let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range);
            }
        }
    }

    /// Width of a line once its highlighted ranges are set in bold.
    pub fn width_marked(&self, s: &str, font: Font, marks: &[(usize, usize)]) -> f32 {
        let Some(l) = self.fonts.layout(s, font, 4000.0, 100.0, false) else { return 0.0 };
        self.mark(&l, s, marks, Color(1.0, 1.0, 1.0, 1.0));
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
        }
        m.widthIncludingTrailingWhitespace
    }

    /// Single line with highlighted byte ranges.
    pub fn text_marked(&self, s: &str, font: Font, r: R, c: Color, marks: &[(usize, usize)], mark: Color) {
        if let Some(l) = self.fonts.layout(s, font, r.w, r.h, false) {
            self.mark(&l, s, marks, mark);
            self.draw_layout(&l, r.x, r.y, c);
        }
    }

    fn draw_layout(&self, l: &IDWriteTextLayout, x: f32, y: f32, c: Color) {
        unsafe {
            self.s.rt.DrawTextLayout(Vector2 { X: x, Y: y }, l, self.brush(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        }
    }

    pub fn glyph(&self, code: &str, font: Font, r: R, c: Color) {
        let ch = u32::from_str_radix(code, 16).ok().and_then(char::from_u32).unwrap_or('•');
        let mut b = [0u8; 4];
        if let Some(l) = self.fonts.layout(ch.encode_utf8(&mut b), font, r.w, r.h, false) {
            self.draw_layout(&l, r.x, r.y, c);
        }
    }

    pub fn image(&mut self, key: &str, pixels: &Pixels, r: R, opacity: f32) {
        if !self.s.bitmaps.contains_key(key) {
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let made = unsafe {
                self.s.rt.CreateBitmap(
                    D2D_SIZE_U { width: pixels.w, height: pixels.h },
                    Some(pixels.data.as_ptr() as *const _),
                    pixels.w * 4,
                    &props,
                )
            };
            let Ok(b) = made else { return };
            if self.s.bitmaps.len() > 160 {
                self.s.bitmaps.clear();
            }
            self.s.bitmaps.insert(key.to_string(), b);
        }
        let Some(b) = self.s.bitmaps.get(key) else { return };
        // fit inside the box, keeping proportions
        let k = (r.w / pixels.w as f32).min(r.h / pixels.h as f32);
        let (w, h) = (pixels.w as f32 * k, pixels.h as f32 * k);
        let dest = R::new(r.cx() - w / 2.0, r.cy() - h / 2.0, w, h).d2d();
        unsafe { self.s.rt.DrawBitmap(b, Some(&dest), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) };
    }
}
