//! The file-name index: a flat binary file that is memory-mapped and scanned in place.
//!
//! Layout: 32-byte header, `count` 20-byte entries, then one blob with every name.
//! Parents always precede children, and a path is rebuilt by walking parent links,
//! so a million files cost ~45 MB on disk and almost nothing in private memory.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

use windows::Win32::Storage::FileSystem::{
    FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, GetDriveTypeW,
    GetLogicalDrives, WIN32_FIND_DATAW,
};

use crate::config::Config;
use crate::util::{self, Mmap, rd_u16, rd_u32, rd_u64};

const MAGIC: &[u8; 8] = b"CHRNAM01";
const HEADER: usize = 32;
const REC: usize = 20;
const NO_PARENT: u32 = u32::MAX;

pub const F_DIR: u16 = 1;
pub const F_HIDDEN: u16 = 2;
pub const F_NOISY: u16 = 4;
pub const F_USER: u16 = 8;

#[derive(Clone, Copy)]
pub struct Entry {
    pub name_off: u32,
    pub parent: u32,
    pub mtime: u32,
    pub size_kb: u32,
    pub name_len: u16,
    pub flags: u16,
}

/// A document the content indexer should read.
pub struct Candidate {
    pub path: String,
    pub mtime: u32,
    pub size: u64,
    pub priority: u8,
}

pub fn fixed_drives() -> Vec<PathBuf> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .filter(|root| {
            let w = util::wide(root);
            // 3 = DRIVE_FIXED
            unsafe { GetDriveTypeW(util::pcw(&w)) == 3 }
        })
        .map(PathBuf::from)
        .collect()
}

const NOISY_DIRS: &[&str] = &[
    "appdata",
    "node_modules",
    ".git",
    ".cargo",
    ".rustup",
    ".nuget",
    ".gradle",
    "site-packages",
    "__pycache__",
    "venv",
    ".venv",
    "target",
    "steamapps",
    ".cache",
    "cache",
    "temp",
    "tmp",
    ".vscode",
    ".next",
    "programdata",
    ".npm",
    ".m2",
    "vendor",
    "obj",
];
const TOP_NOISY: &[&str] =
    &["windows", "program files", "program files (x86)", "recovery", "perflogs", "$windows.~ws", "windows.old", "msys64"];
const SKIP_DIRS: &[&str] = &["$recycle.bin", "system volume information", "winsxs", "$windows.~bt"];

struct Job {
    path: String,
    parent: u32,
    flags: u16,
    depth: u16,
}

#[derive(Default)]
struct Shared {
    entries: Vec<Entry>,
    names: Vec<u8>,
    candidates: Vec<Candidate>,
}

impl Shared {
    fn push(&mut self, name: &str, parent: u32, mtime: u32, size: u64, flags: u16) -> u32 {
        let len = name.len().min(u16::MAX as usize);
        let e = Entry {
            name_off: self.names.len() as u32,
            parent,
            mtime,
            size_kb: size.div_ceil(1024).min(u32::MAX as u64) as u32,
            name_len: len as u16,
            flags,
        };
        self.names.extend_from_slice(&name.as_bytes()[..len]);
        self.entries.push(e);
        (self.entries.len() - 1) as u32
    }
}

struct Found {
    name: String,
    attrs: u32,
    tag: u32,
    mtime: u32,
    size: u64,
}

fn list_dir(path: &str, out: &mut Vec<Found>) {
    out.clear();
    let mut pattern: Vec<u16> = Vec::with_capacity(path.len() + 8);
    if path.len() > 240 && !path.starts_with(r"\\") {
        pattern.extend(r"\\?\".encode_utf16());
    }
    pattern.extend(path.trim_end_matches('\\').encode_utf16());
    pattern.extend(r"\*".encode_utf16());
    pattern.push(0);
    unsafe {
        let mut data = WIN32_FIND_DATAW::default();
        let Ok(handle) = FindFirstFileExW(
            util::pcw(&pattern),
            FindExInfoBasic,
            &mut data as *mut _ as *mut _,
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        ) else {
            return;
        };
        loop {
            let name = util::from_wide(&data.cFileName);
            if name != "." && name != ".." {
                let ft = ((data.ftLastWriteTime.dwHighDateTime as u64) << 32) | data.ftLastWriteTime.dwLowDateTime as u64;
                out.push(Found {
                    name,
                    attrs: data.dwFileAttributes,
                    tag: data.dwReserved0,
                    mtime: util::filetime_to_secs(ft).min(u32::MAX as u64) as u32,
                    size: ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64,
                });
            }
            if FindNextFileW(handle, &mut data).is_err() {
                break;
            }
        }
        let _ = FindClose(handle);
    }
}

/// Walks every root in parallel, returning the serialized index data and content candidates.
pub fn build(cfg: &Config, progress: impl Fn(usize) + Sync) -> (Vec<Candidate>, PathBuf, usize) {
    let roots = if cfg.roots.is_empty() { fixed_drives() } else { cfg.roots.clone() };
    let profile = util::user_profile().to_string_lossy().to_lowercase();
    let shared = Mutex::new(Shared::default());
    let mut jobs = Vec::new();
    {
        let mut s = shared.lock().unwrap();
        for r in &roots {
            let text = r.to_string_lossy().trim_end_matches('\\').to_string();
            let explicit = !cfg.roots.is_empty();
            let idx = s.push(&text, NO_PARENT, 0, 0, F_DIR);
            jobs.push(Job { path: text, parent: idx, flags: if explicit { F_USER } else { 0 }, depth: 0 });
        }
    }
    let queue = Mutex::new((jobs, 0usize)); // (pending jobs, busy workers)
    let cv = Condvar::new();
    let total = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 6);

    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut found = Vec::new();
                loop {
                    let job = {
                        let mut q = queue.lock().unwrap();
                        loop {
                            if let Some(j) = q.0.pop() {
                                q.1 += 1;
                                break Some(j);
                            }
                            if q.1 == 0 {
                                break None;
                            }
                            q = cv.wait(q).unwrap();
                        }
                    };
                    let Some(job) = job else {
                        cv.notify_all();
                        return;
                    };
                    list_dir(&job.path, &mut found);
                    let mut next = Vec::new();
                    {
                        let mut s = shared.lock().unwrap();
                        for f in &found {
                            let lower = f.name.to_lowercase();
                            let is_dir = f.attrs & 0x10 != 0;
                            let mut flags = job.flags & (F_NOISY | F_HIDDEN | F_USER);
                            if f.attrs & 0x2 != 0 || f.attrs & 0x4 != 0 || f.name.starts_with('.') {
                                flags |= F_HIDDEN;
                            }
                            if is_dir {
                                flags |= F_DIR;
                                if NOISY_DIRS.contains(&lower.as_str()) || (job.depth == 0 && TOP_NOISY.contains(&lower.as_str())) {
                                    flags |= F_NOISY;
                                }
                                if job.depth == 0 && !TOP_NOISY.contains(&lower.as_str()) && lower != "users" {
                                    flags |= F_USER;
                                }
                            }
                            if flags & F_NOISY != 0 {
                                flags &= !F_USER;
                            }
                            let child_path = format!("{}\\{}", job.path, f.name);
                            if is_dir && child_path.to_lowercase() == profile {
                                flags |= F_USER;
                            }
                            let idx = s.push(&f.name, job.parent, f.mtime, if is_dir { 0 } else { f.size }, flags);
                            if is_dir {
                                // Name-surrogate reparse points (junctions, symlinks) would create loops.
                                let surrogate = f.attrs & 0x400 != 0 && f.tag & 0x2000_0000 != 0;
                                if !surrogate && !SKIP_DIRS.contains(&lower.as_str()) && !cfg.exclude.contains(&lower) {
                                    next.push(Job { path: child_path, parent: idx, flags, depth: job.depth.saturating_add(1) });
                                }
                            } else if cfg.content_search
                                && flags & (F_NOISY | F_HIDDEN) == 0
                                && flags & F_USER != 0
                                // never pull cloud-only placeholders down just to index them
                                && f.attrs & (0x1000 | 0x0040_0000 | 0x0004_0000) == 0
                                && let Some(priority) = crate::search::extract::priority(&lower, f.size)
                            {
                                s.candidates.push(Candidate { path: child_path, mtime: f.mtime, size: f.size, priority });
                            }
                        }
                    }
                    let before = total.fetch_add(found.len(), Ordering::Relaxed);
                    if before / 50_000 != (before + found.len()) / 50_000 {
                        progress(before + found.len());
                    }
                    let mut q = queue.lock().unwrap();
                    q.0.append(&mut next);
                    q.1 -= 1;
                    cv.notify_all();
                }
            });
        }
    });

    let s = shared.into_inner().unwrap();
    let count = s.entries.len();
    let stamp = util::now_secs() * 1000 + (std::process::id() % 1000) as u64;
    let final_path = util::data_dir().join(format!("names-{stamp}.idx"));
    let tmp = final_path.with_extension("tmp");
    let written = (|| -> std::io::Result<()> {
        let mut w = BufWriter::with_capacity(1 << 20, fs::File::create(&tmp)?);
        w.write_all(MAGIC)?;
        w.write_all(&(count as u32).to_le_bytes())?;
        w.write_all(&(s.names.len() as u32).to_le_bytes())?;
        w.write_all(&util::now_secs().to_le_bytes())?;
        w.write_all(&[0u8; 8])?;
        for e in &s.entries {
            w.write_all(&e.name_off.to_le_bytes())?;
            w.write_all(&e.parent.to_le_bytes())?;
            w.write_all(&e.mtime.to_le_bytes())?;
            w.write_all(&e.size_kb.to_le_bytes())?;
            w.write_all(&e.name_len.to_le_bytes())?;
            w.write_all(&e.flags.to_le_bytes())?;
        }
        w.write_all(&s.names)?;
        w.flush()?;
        drop(w);
        fs::rename(&tmp, &final_path)
    })();
    if let Err(e) = written {
        util::log(&format!("name index write failed: {e}"));
    }
    (s.candidates, final_path, count)
}

pub struct NameIndex {
    map: Mmap,
    pub count: usize,
    pub built: u64,
    names_at: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Folder,
    File,
    Image,
    Video,
    Audio,
    Document,
    Code,
    Archive,
    App,
}

impl Kind {
    pub fn from_word(w: &str) -> Option<Kind> {
        Some(match w {
            "folder" | "folders" | "dir" => Kind::Folder,
            "file" | "files" => Kind::File,
            "image" | "images" | "photo" | "photos" | "picture" | "pictures" | "screenshots" => Kind::Image,
            "video" | "videos" | "movie" | "movies" => Kind::Video,
            "audio" | "music" | "song" | "songs" => Kind::Audio,
            "doc" | "docs" | "document" | "documents" => Kind::Document,
            "code" => Kind::Code,
            "zip" | "archive" | "archives" => Kind::Archive,
            "app" | "apps" | "exe" => Kind::App,
            _ => return None,
        })
    }
    pub fn exts(self) -> &'static [&'static str] {
        match self {
            Kind::Image => &["png", "jpg", "jpeg", "gif", "bmp", "webp", "heic", "svg", "tif", "tiff", "ico"],
            Kind::Video => &["mp4", "mkv", "avi", "mov", "wmv", "webm", "m4v", "flv"],
            Kind::Audio => &["mp3", "wav", "flac", "aac", "ogg", "m4a", "wma", "opus"],
            Kind::Document => &["pdf", "docx", "doc", "pptx", "ppt", "xlsx", "xls", "odt", "ods", "odp", "txt", "md", "rtf", "csv"],
            Kind::Code => &[
                "rs", "py", "js", "ts", "tsx", "jsx", "java", "c", "cpp", "h", "hpp", "cs", "go", "html", "css", "json", "yml", "yaml",
                "toml", "sh", "ps1", "bat", "sql", "php", "rb", "kt", "swift",
            ],
            Kind::Archive => &["zip", "rar", "7z", "tar", "gz", "xz", "iso"],
            Kind::App => &["exe", "msi", "lnk", "appx", "msix"],
            Kind::Folder | Kind::File => &[],
        }
    }
}

#[derive(Default, Clone, Debug)]
pub struct Query {
    pub tokens: Vec<String>,
    pub exts: Vec<String>,
    pub kind: Option<Kind>,
    pub after: u32,
    pub min_size_kb: u32,
}

impl Query {
    pub fn parse(text: &str) -> Query {
        let mut q = Query::default();
        let now = util::now_secs() as u32;
        let lower = text.to_lowercase();
        let words: Vec<&str> = lower.split_whitespace().collect();
        let window = |w: &str| -> Option<u32> {
            Some(match w {
                "today" => now.saturating_sub(86_400),
                "yesterday" => now.saturating_sub(2 * 86_400),
                "week" => now.saturating_sub(7 * 86_400),
                "month" => now.saturating_sub(31 * 86_400),
                "year" => now.saturating_sub(366 * 86_400),
                "recent" => now.saturating_sub(14 * 86_400),
                _ => return None,
            })
        };
        // Natural phrasing such as "pdfs from today" or "images this week".
        let has_time = words.len() > 1
            && words.iter().enumerate().any(|(i, w)| {
                matches!(*w, "today" | "yesterday" | "recent")
                    || (matches!(*w, "week" | "month" | "year") && i > 0 && matches!(words[i - 1], "this" | "last" | "past"))
            });
        let mut natural_kind = false;
        for w in &words {
            if let Some(v) = w.strip_prefix("ext:") {
                q.exts.push(v.trim_start_matches('.').to_string());
            } else if let Some(v) = w.strip_prefix("kind:").or_else(|| w.strip_prefix("type:")) {
                match Kind::from_word(v) {
                    Some(k) => q.kind = Some(k),
                    None => q.exts.push(v.to_string()),
                }
            } else if let Some(v) = w.strip_prefix("modified:") {
                q.after = window(v).unwrap_or(0);
            } else if let Some(v) = w.strip_prefix("size:>") {
                let (num, mult) = if let Some(n) = v.strip_suffix("gb") {
                    (n, 1024.0 * 1024.0)
                } else if let Some(n) = v.strip_suffix("mb") {
                    (n, 1024.0)
                } else {
                    (v.trim_end_matches("kb"), 1.0)
                };
                q.min_size_kb = (num.parse::<f64>().unwrap_or(0.0) * mult) as u32;
            } else if w.len() >= 3 && w.len() <= 6 && w.starts_with('.') && words.len() > 1 {
                q.exts.push(w[1..].to_string());
            } else if has_time && window(w).is_some() {
                q.after = window(w).unwrap();
            } else if has_time && matches!(*w, "from" | "this" | "last" | "past" | "modified" | "my" | "all") {
            } else if has_time && matches!(*w, "pdf" | "pdfs" | "docx" | "xlsx" | "pptx" | "txt") {
                q.exts.push(w.trim_end_matches('s').to_string());
                natural_kind = true;
            } else if has_time && !natural_kind && Kind::from_word(w).is_some() {
                q.kind = Kind::from_word(w);
                natural_kind = true;
            } else {
                q.tokens.push(w.to_string());
            }
        }
        q
    }

    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty() && !self.has_filters()
    }

    pub fn has_filters(&self) -> bool {
        !self.exts.is_empty() || self.kind.is_some() || self.after > 0 || self.min_size_kb > 0
    }

    pub fn accepts(&self, name: &[u8], is_dir: bool, mtime: u32, size_kb: u32) -> bool {
        if self.after > 0 && mtime < self.after {
            return false;
        }
        if self.min_size_kb > 0 && size_kb < self.min_size_kb {
            return false;
        }
        let has_ext = |e: &str| {
            name.len() > e.len() + 1
                && name[name.len() - e.len() - 1] == b'.'
                && name[name.len() - e.len()..].eq_ignore_ascii_case(e.as_bytes())
        };
        if !self.exts.is_empty() && (is_dir || !self.exts.iter().any(|e| has_ext(e))) {
            return false;
        }
        match self.kind {
            None => true,
            Some(Kind::Folder) => is_dir,
            Some(Kind::File) => !is_dir,
            Some(k) => !is_dir && k.exts().iter().any(|e| has_ext(e)),
        }
    }
}

fn find_token(name: &[u8], token: &str) -> Option<usize> {
    if token.is_ascii() {
        util::find_ascii_ci(name, token.as_bytes())
    } else {
        let lower = String::from_utf8_lossy(name).to_lowercase();
        lower.find(token).map(|i| i.min(name.len().saturating_sub(1)))
    }
}

fn is_word_start(name: &[u8], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let (p, c) = (name[i - 1], name.get(i).copied().unwrap_or(0));
    !p.is_ascii_alphanumeric() && p < 128 || (p.is_ascii_lowercase() && c.is_ascii_uppercase())
}

/// Subsequence match ("chrsrc" finds "chronos_search.rs"), rejecting scattered hits.
pub fn fuzzy(name: &[u8], pattern: &[u8]) -> Option<i32> {
    if pattern.len() < 3 || pattern.len() > name.len() {
        return None;
    }
    let mut p = 0;
    let (mut first, mut last, mut starts, mut runs) = (0usize, 0usize, 0i32, 0i32);
    for (i, &c) in name.iter().enumerate() {
        if c.to_ascii_lowercase() == pattern[p] {
            if p == 0 {
                first = i;
            } else if i == last + 1 {
                runs += 1;
            }
            if is_word_start(name, i) {
                starts += 1;
            }
            last = i;
            p += 1;
            if p == pattern.len() {
                break;
            }
        }
    }
    if p < pattern.len() || !is_word_start(name, first) {
        return None;
    }
    let span = last - first + 1;
    if span > pattern.len() * 3 || (starts + runs) * 2 < pattern.len() as i32 {
        return None;
    }
    Some(60 + starts * 28 + runs * 14 - (span - pattern.len()) as i32 * 6)
}

/// Scores one name against the query. `in_ancestor` is asked about tokens the name lacks.
pub fn score_name(name: &[u8], q: &Query, joined: &str, in_ancestor: impl Fn(&str) -> bool) -> Option<i32> {
    if q.tokens.is_empty() {
        return Some(0);
    }
    let mut hits = [None; 8];
    let mut any = false;
    let n = q.tokens.len().min(8);
    for i in 0..n {
        hits[i] = find_token(name, &q.tokens[i]);
        any |= hits[i].is_some();
    }
    let mut score;
    if any {
        let primary = (0..n).filter(|&i| hits[i].is_some()).max_by_key(|&i| q.tokens[i].len())?;
        let (at, tok) = (hits[primary]?, q.tokens[primary].as_bytes());
        let stem = match name.iter().rposition(|&c| c == b'.') {
            Some(d) if d > 0 => d,
            _ => name.len(),
        };
        score = if at == 0 && tok.len() == name.len() {
            1000
        } else if at == 0 && tok.len() == stem {
            940
        } else if at == 0 {
            700
        } else if is_word_start(name, at) {
            520
        } else {
            300
        };
        score += (tok.len() as i32 * 60 / name.len().max(1) as i32).min(60);
        for i in 0..n {
            if i == primary {
                continue;
            }
            if hits[i].is_some() {
                score += 170;
            } else if in_ancestor(&q.tokens[i]) {
                score += 60;
            } else {
                return None;
            }
        }
        // The whole phrase appearing verbatim beats scattered words.
        if n > 1 && joined.is_ascii() && util::find_ascii_ci(name, joined.as_bytes()).is_some() {
            score += 200;
        }
    } else {
        score = fuzzy(name, joined.replace(' ', "").as_bytes())?;
    }
    Some(score - (name.len() as i32 / 4).min(60))
}

pub fn recency_bonus(mtime: u32, now: u32) -> i32 {
    match now.saturating_sub(mtime) {
        0..=86_400 => 90,
        86_401..=604_800 => 60,
        604_801..=2_592_000 => 35,
        2_592_001..=15_552_000 => 12,
        _ => 0,
    }
}

impl NameIndex {
    pub fn open(path: &Path) -> Option<NameIndex> {
        let map = Mmap::open(path)?;
        let b = map.bytes();
        if b.len() < HEADER || &b[..8] != MAGIC {
            return None;
        }
        let count = rd_u32(b, 8) as usize;
        let names_len = rd_u32(b, 12) as usize;
        let built = rd_u64(b, 16);
        let names_at = HEADER + count * REC;
        if names_at + names_len != b.len() {
            return None;
        }
        Some(NameIndex { map, count, built, names_at })
    }

    #[inline]
    pub fn entry(&self, i: u32) -> Entry {
        let b = self.map.bytes();
        let r = &b[HEADER + i as usize * REC..HEADER + (i as usize + 1) * REC];
        Entry {
            name_off: rd_u32(r, 0),
            parent: rd_u32(r, 4),
            mtime: rd_u32(r, 8),
            size_kb: rd_u32(r, 12),
            name_len: rd_u16(r, 16),
            flags: rd_u16(r, 18),
        }
    }

    #[inline]
    pub fn name(&self, e: &Entry) -> &[u8] {
        let s = self.names_at + e.name_off as usize;
        self.map.bytes().get(s..s + e.name_len as usize).unwrap_or(b"")
    }

    pub fn path_of(&self, i: u32) -> String {
        let mut parts = Vec::new();
        let mut cur = i;
        while cur != NO_PARENT && (cur as usize) < self.count && parts.len() < 128 {
            let e = self.entry(cur);
            parts.push(String::from_utf8_lossy(self.name(&e)).into_owned());
            cur = e.parent;
        }
        parts.reverse();
        if parts.len() == 1 && parts[0].ends_with(':') {
            return format!("{}\\", parts[0]);
        }
        parts.join("\\")
    }

    fn ancestor_contains(&self, mut cur: u32, token: &str) -> bool {
        let mut hops = 0;
        while cur != NO_PARENT && (cur as usize) < self.count && hops < 24 {
            let e = self.entry(cur);
            if find_token(self.name(&e), token).is_some() {
                return true;
            }
            cur = e.parent;
            hops += 1;
        }
        false
    }

    /// Scans the whole index on a few threads and returns the best `limit` entries.
    pub fn search(&self, q: &Query, limit: usize, generation: &AtomicU64, mine: u64) -> Vec<(i32, u32)> {
        if q.is_empty() || self.count == 0 {
            return Vec::new();
        }
        let joined = q.tokens.join(" ");
        let now = util::now_secs() as u32;
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 4);
        let threads = if self.count < 40_000 { 1 } else { threads };
        let chunk = self.count.div_ceil(threads);
        let work = |from: usize, to: usize| {
            let mut heap: BinaryHeap<Reverse<(i32, u32)>> = BinaryHeap::with_capacity(limit + 1);
            for i in from..to {
                if i & 0x3FFF == 0 && generation.load(Ordering::Relaxed) != mine {
                    break;
                }
                let e = self.entry(i as u32);
                if e.parent == NO_PARENT {
                    continue;
                }
                let name = self.name(&e);
                let is_dir = e.flags & F_DIR != 0;
                if !q.accepts(name, is_dir, e.mtime, e.size_kb) {
                    continue;
                }
                let Some(mut score) = score_name(name, q, &joined, |t| self.ancestor_contains(e.parent, t)) else {
                    continue;
                };
                if e.flags & F_USER != 0 {
                    score += 130;
                }
                if e.flags & F_NOISY != 0 {
                    score -= 260;
                }
                if e.flags & F_HIDDEN != 0 {
                    score -= 90;
                }
                if is_dir {
                    score += 25;
                } else if Kind::Document
                    .exts()
                    .iter()
                    .any(|x| name.len() > x.len() && name[name.len() - x.len()..].eq_ignore_ascii_case(x.as_bytes()))
                {
                    score += 45;
                }
                score += recency_bonus(e.mtime, now);
                if q.tokens.is_empty() {
                    score += (e.mtime / 3600) as i32 / 16;
                }
                if heap.len() < limit {
                    heap.push(Reverse((score, i as u32)));
                } else if heap.peek().is_some_and(|Reverse(m)| score > m.0) {
                    heap.pop();
                    heap.push(Reverse((score, i as u32)));
                }
            }
            heap.into_iter().map(|r| r.0).collect::<Vec<_>>()
        };
        let mut all: Vec<(i32, u32)> = if threads == 1 {
            work(0, self.count)
        } else {
            std::thread::scope(|s| {
                let handles: Vec<_> = (0..threads)
                    .map(|t| {
                        let work = &work;
                        std::thread::Builder::new()
                            .stack_size(128 * 1024)
                            .spawn_scoped(s, move || work(t * chunk, ((t + 1) * chunk).min(self.count)))
                            .expect("search thread")
                    })
                    .collect();
                handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
            })
        };
        all.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        all.truncate(limit);
        all
    }
}
