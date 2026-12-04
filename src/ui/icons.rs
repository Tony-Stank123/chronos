//! Shell icons and thumbnails, loaded on a background thread and cached as raw pixels.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{self, Sender};

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP, ReleaseDC,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY};

use crate::engine::{Bus, Msg};
use crate::util;

pub struct Pixels {
    pub w: u32,
    pub h: u32,
    /// premultiplied BGRA
    pub data: Vec<u8>,
}

/// Files that share an icon share a cache slot.
pub fn cache_key(key: &str) -> String {
    if let Some(path) = key.strip_prefix("path:") {
        let name = path.rsplit('\\').next().unwrap_or("");
        let ext = util::ext_of(name);
        if !ext.is_empty() && !matches!(ext.as_str(), "exe" | "lnk" | "ico" | "url" | "msc") {
            return format!("ext:{ext}");
        }
    }
    key.to_string()
}

pub fn load(key: &str) -> Option<Pixels> {
    let (name, size, icon_only) = if let Some(id) = key.strip_prefix("app:") {
        (format!("shell:AppsFolder\\{id}"), 48, true)
    } else if let Some(p) = key.strip_prefix("path:") {
        (p.to_string(), 48, true)
    } else if let Some(p) = key.strip_prefix("thumb:") {
        (p.to_string(), 256, false)
    } else {
        return None;
    };
    let wide = util::wide(&name);
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(util::pcw(&wide), None).ok()?;
        let flags = if icon_only { SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK } else { SIIGBF_BIGGERSIZEOK };
        let bitmap = factory.GetImage(SIZE { cx: size, cy: size }, flags).ok()?;
        let out = pixels_of(bitmap);
        let _ = DeleteObject(bitmap.into());
        out
    }
}

unsafe fn pixels_of(bitmap: HBITMAP) -> Option<Pixels> {
    unsafe {
        let mut b = BITMAP::default();
        if GetObjectW(bitmap.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as *mut _)) == 0 {
            return None;
        }
        let (w, h) = (b.bmWidth, b.bmHeight.abs());
        if w <= 0 || h <= 0 || w > 1024 || h > 1024 {
            return None;
        }
        let mut info = BITMAPINFO {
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
        let mut data = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(dc, bitmap, 0, h as u32, Some(data.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if lines == 0 {
            return None;
        }
        if data.chunks_exact(4).all(|p| p[3] == 0) {
            data.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        } else if data.chunks_exact(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]) {
            // straight alpha: premultiply
            for p in data.chunks_exact_mut(4) {
                let a = p[3] as u32;
                for c in 0..3 {
                    p[c] = (p[c] as u32 * a / 255) as u8;
                }
            }
        }
        Some(Pixels { w: w as u32, h: h as u32, data })
    }
}

pub struct Icons {
    cache: HashMap<String, Option<Pixels>>,
    order: VecDeque<String>,
    pending: HashSet<String>,
    requests: Option<Sender<(String, String)>>,
}

impl Icons {
    pub fn new(bus: Bus) -> Icons {
        let (tx, rx) = mpsc::channel::<(String, String)>();
        let _ = std::thread::Builder::new().stack_size(256 * 1024).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            for (slot, source) in rx {
                bus(Msg::Icon { pixels: load(&source), key: slot });
            }
        });
        Icons { cache: HashMap::new(), order: VecDeque::new(), pending: HashSet::new(), requests: Some(tx) }
    }

    /// A cache that loads synchronously (used for offscreen rendering).
    pub fn immediate() -> Icons {
        Icons { cache: HashMap::new(), order: VecDeque::new(), pending: HashSet::new(), requests: None }
    }

    pub fn get(&mut self, key: &str) -> Option<&Pixels> {
        if key.is_empty() || key.starts_with("glyph:") {
            return None;
        }
        let slot = cache_key(key);
        if !self.cache.contains_key(&slot) {
            match &self.requests {
                Some(tx) => {
                    if self.pending.insert(slot.clone()) {
                        let _ = tx.send((slot.clone(), key.to_string()));
                    }
                }
                None => {
                    let p = load(key);
                    self.insert(slot.clone(), p);
                }
            }
        }
        self.cache.get(&slot).and_then(Option::as_ref)
    }

    /// Returns the keys pushed out of the cache.
    pub fn insert(&mut self, key: String, pixels: Option<Pixels>) -> Vec<String> {
        self.pending.remove(&key);
        self.cache.insert(key.clone(), pixels);
        self.order.push_back(key);
        let mut gone = Vec::new();
        while self.order.len() > 120 {
            if let Some(old) = self.order.pop_front() {
                self.cache.remove(&old);
                gone.push(old);
            }
        }
        gone
    }

    /// Drops large thumbnails while the launcher is hidden.
    pub fn shrink(&mut self) {
        self.cache.retain(|k, _| !k.starts_with("thumb:"));
        self.order.retain(|k| !k.starts_with("thumb:"));
    }
}
