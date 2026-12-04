//! Full-text index: stored document text plus a sorted term dictionary with
//! delta-coded postings. Everything is memory-mapped; a query touches only a few pages.

use std::collections::HashMap;
use std::fs;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use crate::search::extract;
use crate::search::index::Candidate;
use crate::util::{self, Mmap, rd_u16, rd_u32, rd_u64};

const MAGIC: &[u8; 8] = b"CHRTXT01";
const HEADER: usize = 64;
const DOC: usize = 40;
const TERM: usize = 20;
const MAX_DOCS: usize = 40_000;
const MAX_TEXT_TOTAL: u64 = 400 << 20;

pub fn tokenize(text: &str, mut f: impl FnMut(&str)) {
    let mut word = String::new();
    for c in text.chars().chain(std::iter::once(' ')) {
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        } else if !word.is_empty() {
            let digits_only = word.bytes().all(|b| b.is_ascii_digit());
            if word.len() >= 2 && word.len() <= 32 && !(digits_only && word.len() > 12) {
                f(&word);
            }
            word.clear();
        }
    }
}

struct Posting {
    last: u32,
    df: u32,
    bytes: Vec<u8>,
}

fn put_varint(v: &mut Vec<u8>, mut n: u32) {
    while n >= 0x80 {
        v.push(n as u8 | 0x80);
        n >>= 7;
    }
    v.push(n as u8);
}

fn get_varint(b: &[u8], p: &mut usize) -> u32 {
    let (mut n, mut shift) = (0u32, 0);
    while *p < b.len() && shift < 32 {
        let c = b[*p];
        *p += 1;
        n |= ((c & 0x7F) as u32) << shift;
        if c < 0x80 {
            break;
        }
        shift += 7;
    }
    n
}

struct DocMeta {
    path_off: u32,
    path_len: u32,
    text_off: u64,
    text_len: u32,
    mtime: u32,
    size: u64,
    words: u32,
}

/// Builds a new index, reusing the stored text of files that have not changed.
pub fn build(mut candidates: Vec<Candidate>, previous: Option<ContentIndex>, progress: impl Fn(usize, usize)) -> Option<PathBuf> {
    candidates.sort_by(|a, b| b.priority.cmp(&a.priority).then(b.mtime.cmp(&a.mtime)));
    candidates.truncate(MAX_DOCS);
    let total = candidates.len();

    let reuse: HashMap<&str, u32> = previous.as_ref().map(|p| (0..p.docs as u32).map(|i| (p.doc(i).path, i)).collect()).unwrap_or_default();

    let dir = util::data_dir();
    let text_tmp = dir.join(format!("text-{}.tmp", std::process::id()));
    let mut text_out = BufWriter::with_capacity(1 << 18, fs::File::create(&text_tmp).ok()?);
    let mut text_at = 0u64;
    let mut docs: Vec<DocMeta> = Vec::new();
    let mut paths: Vec<u8> = Vec::new();
    let mut terms: HashMap<Box<str>, Posting> = HashMap::new();
    let mut counts: HashMap<String, u32> = HashMap::new();
    let mut done = 0usize;

    let mut add = |c: &Candidate, text: &str| {
        if text.is_empty() || text_at >= MAX_TEXT_TOTAL {
            return;
        }
        let id = docs.len() as u32;
        counts.clear();
        let mut words = 0u32;
        // the file name is searchable together with the body
        let name = c.path.rsplit('\\').next().unwrap_or("");
        for part in [name, text] {
            tokenize(part, |w| {
                words += 1;
                match counts.get_mut(w) {
                    Some(n) => *n += 1,
                    None => {
                        counts.insert(w.to_string(), 1);
                    }
                }
            });
        }
        for (w, &tf) in &counts {
            let p = match terms.get_mut(w.as_str()) {
                Some(p) => p,
                None => terms.entry(w.as_str().into()).or_insert(Posting { last: 0, df: 0, bytes: Vec::new() }),
            };
            put_varint(&mut p.bytes, id - p.last);
            put_varint(&mut p.bytes, tf.min(10_000));
            p.last = id;
            p.df += 1;
        }
        if text_out.write_all(text.as_bytes()).is_err() {
            return;
        }
        docs.push(DocMeta {
            path_off: paths.len() as u32,
            path_len: c.path.len() as u32,
            text_off: text_at,
            text_len: text.len() as u32,
            mtime: c.mtime,
            size: c.size,
            words,
        });
        paths.extend_from_slice(c.path.as_bytes());
        text_at += text.len() as u64;
    };

    // Unchanged files come straight from the previous index.
    let mut fresh: Vec<&Candidate> = Vec::new();
    for c in &candidates {
        match (previous.as_ref(), reuse.get(c.path.as_str())) {
            (Some(p), Some(&i)) if p.doc(i).mtime == c.mtime && p.doc(i).size == c.size => {
                add(c, p.doc(i).text);
                done += 1;
            }
            _ => fresh.push(c),
        }
    }
    progress(done, total);

    // Everything else is extracted on a few threads.
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map(|n| n.get() / 3).unwrap_or(2).clamp(2, 4);
    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel::<(usize, String)>(32);
        for _ in 0..threads {
            let (tx, next, fresh) = (tx.clone(), &next, &fresh);
            scope.spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(c) = fresh.get(i) else { break };
                    let text = extract::extract(&c.path, extract::text_cap(c.priority)).unwrap_or_default();
                    if tx.send((i, text)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (i, text) in rx {
            add(fresh[i], &text);
            done += 1;
            if done.is_multiple_of(250) || done == total {
                progress(done, total);
            }
        }
    });
    drop(reuse);
    drop(previous);
    text_out.flush().ok()?;
    drop(text_out);

    let mut sorted: Vec<(Box<str>, Posting)> = terms.into_iter().collect();
    sorted.sort_unstable_by(|a, b| a.0.cmp(&b.0));

    let docs_at = HEADER;
    let paths_at = docs_at + docs.len() * DOC;
    let terms_at = paths_at + paths.len();
    let strings_at = terms_at + sorted.len() * TERM;
    let strings_len: usize = sorted.iter().map(|t| t.0.len()).sum();
    let posts_at = strings_at + strings_len;
    let posts_len: usize = sorted.iter().map(|t| t.1.bytes.len()).sum();
    let text_start = posts_at + posts_len;

    let stamp = util::now_secs() * 1000 + (std::process::id() % 1000) as u64;
    let final_path = dir.join(format!("content-{stamp}.idx"));
    let tmp = final_path.with_extension("tmp");
    let written = (|| -> std::io::Result<()> {
        let mut w = BufWriter::with_capacity(1 << 20, fs::File::create(&tmp)?);
        w.write_all(MAGIC)?;
        for v in [docs.len(), sorted.len(), paths_at, terms_at, strings_at, posts_at, text_start] {
            w.write_all(&(v as u64).to_le_bytes())?;
        }
        for d in &docs {
            w.write_all(&d.path_off.to_le_bytes())?;
            w.write_all(&d.path_len.to_le_bytes())?;
            w.write_all(&d.text_off.to_le_bytes())?;
            w.write_all(&d.text_len.to_le_bytes())?;
            w.write_all(&d.mtime.to_le_bytes())?;
            w.write_all(&d.size.to_le_bytes())?;
            w.write_all(&d.words.to_le_bytes())?;
            w.write_all(&[0u8; 4])?;
        }
        w.write_all(&paths)?;
        let (mut s_off, mut p_off) = (0u64, 0u64);
        for (t, p) in &sorted {
            w.write_all(&(s_off as u32).to_le_bytes())?;
            w.write_all(&(t.len() as u16).to_le_bytes())?;
            w.write_all(&[0u8; 2])?;
            w.write_all(&p.df.to_le_bytes())?;
            w.write_all(&p_off.to_le_bytes())?;
            s_off += t.len() as u64;
            p_off += p.bytes.len() as u64;
        }
        for (t, _) in &sorted {
            w.write_all(t.as_bytes())?;
        }
        for (_, p) in &sorted {
            w.write_all(&p.bytes)?;
        }
        let mut src = fs::File::open(&text_tmp)?;
        src.seek(SeekFrom::Start(0))?;
        let mut buf = vec![0u8; 1 << 18];
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            w.write_all(&buf[..n])?;
        }
        w.flush()?;
        drop(w);
        fs::rename(&tmp, &final_path)
    })();
    let _ = fs::remove_file(&text_tmp);
    match written {
        Ok(()) => Some(final_path),
        Err(e) => {
            util::log(&format!("content index write failed: {e}"));
            None
        }
    }
}

pub struct Doc<'a> {
    pub path: &'a str,
    pub text: &'a str,
    pub mtime: u32,
    pub size: u64,
    pub words: u32,
}

pub struct ContentHit {
    pub path: String,
    pub mtime: u32,
    pub size: u64,
    pub score: i32,
    pub snippet: String,
    /// byte ranges inside `snippet` to highlight
    pub marks: Vec<(usize, usize)>,
    /// longer excerpt for the preview pane
    pub excerpt: String,
    pub matches: u32,
}

pub struct ContentIndex {
    map: Mmap,
    pub docs: usize,
    terms: usize,
    paths_at: usize,
    terms_at: usize,
    strings_at: usize,
    posts_at: usize,
    text_at: usize,
}

impl ContentIndex {
    pub fn open(path: &Path) -> Option<ContentIndex> {
        let map = Mmap::open(path)?;
        let b = map.bytes();
        if b.len() < HEADER || &b[..8] != MAGIC {
            return None;
        }
        let f = |i: usize| rd_u64(b, 8 + i * 8) as usize;
        let idx =
            ContentIndex { docs: f(0), terms: f(1), paths_at: f(2), terms_at: f(3), strings_at: f(4), posts_at: f(5), text_at: f(6), map };
        (idx.text_at <= idx.map.bytes().len()).then_some(idx)
    }

    pub fn doc(&self, i: u32) -> Doc<'_> {
        let b = self.map.bytes();
        let o = HEADER + i as usize * DOC;
        let path_at = self.paths_at + rd_u32(b, o) as usize;
        let path_len = rd_u32(b, o + 4) as usize;
        let text_at = self.text_at + rd_u64(b, o + 8) as usize;
        let text_len = rd_u32(b, o + 16) as usize;
        let s = |a: usize, n: usize| b.get(a..a + n).and_then(|x| std::str::from_utf8(x).ok()).unwrap_or("");
        Doc {
            path: s(path_at, path_len),
            text: s(text_at, text_len),
            mtime: rd_u32(b, o + 20),
            size: rd_u64(b, o + 24),
            words: rd_u32(b, o + 32),
        }
    }

    fn term(&self, i: usize) -> (&[u8], u32, usize) {
        let b = self.map.bytes();
        let o = self.terms_at + i * TERM;
        let s = self.strings_at + rd_u32(b, o) as usize;
        let n = rd_u16(b, o + 4) as usize;
        (b.get(s..s + n).unwrap_or(b""), rd_u32(b, o + 8), self.posts_at + rd_u64(b, o + 12) as usize)
    }

    /// doc id -> weight for every term starting with `prefix`
    fn matches(&self, prefix: &str) -> HashMap<u32, f32> {
        let p = prefix.as_bytes();
        let (mut lo, mut hi) = (0, self.terms);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.term(mid).0 < p {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let b = self.map.bytes();
        let mut out: HashMap<u32, f32> = HashMap::new();
        let mut i = lo;
        let mut expanded = 0;
        while i < self.terms && expanded < 120 {
            let (t, df, mut at) = self.term(i);
            if !t.starts_with(p) {
                break;
            }
            let exact = t.len() == p.len();
            let idf = ((self.docs as f32 + 1.0) / (df as f32 + 0.5)).ln().max(0.1);
            let boost = if exact { 1.6 } else { 1.0 };
            let mut id = 0u32;
            for _ in 0..df {
                id += get_varint(b, &mut at);
                let tf = get_varint(b, &mut at) as f32;
                if (id as usize) < self.docs {
                    let w = idf * boost * (tf / (tf + 1.5));
                    let e = out.entry(id).or_insert(0.0);
                    *e = e.max(w);
                }
            }
            i += 1;
            expanded += 1;
        }
        out
    }

    pub fn search(&self, text: &str, exts: &[String], after: u32, limit: usize) -> Vec<ContentHit> {
        let trimmed = text.trim();
        let phrase = trimmed.len() > 2 && trimmed.starts_with('"');
        let mut words = Vec::new();
        tokenize(trimmed, |w| words.push(w.to_string()));
        words.truncate(8);
        if words.is_empty() {
            return Vec::new();
        }
        let mut sets: Vec<HashMap<u32, f32>> = words.iter().map(|w| self.matches(w)).collect();
        sets.sort_by_key(|s| s.len());
        let first = sets.remove(0);
        let now = util::now_secs() as u32;
        let mut scored: Vec<(f32, u32)> = first
            .into_iter()
            .filter_map(|(id, mut w)| {
                for s in &sets {
                    w += *s.get(&id)?;
                }
                let d = self.doc(id);
                if after > 0 && d.mtime < after {
                    return None;
                }
                if !exts.is_empty() && !exts.iter().any(|e| d.path.to_ascii_lowercase().ends_with(&format!(".{e}"))) {
                    return None;
                }
                let length_norm = 1.0 / (1.0 + (d.words as f32 / 4000.0).ln_1p() * 0.25);
                let mut score = w * 100.0 * length_norm + crate::search::index::recency_bonus(d.mtime, now) as f32;
                if extract::priority(&d.path.rsplit('\\').next().unwrap_or("").to_ascii_lowercase(), 100) == Some(3) {
                    score += 60.0;
                }
                Some((score, id))
            })
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        scored.truncate(if phrase { 400 } else { limit * 3 });

        let needle = words.join(" ");
        let mut hits = Vec::new();
        for (score, id) in scored {
            let d = self.doc(id);
            if !Path::new(d.path).exists() {
                continue;
            }
            let full = lowercase_same_len(d.text);
            let exact = if words.len() > 1 { full.find(&needle) } else { None };
            if phrase && words.len() > 1 && exact.is_none() {
                continue;
            }
            let at = exact.or_else(|| words.iter().rev().find_map(|w| find_word(&full, w))).unwrap_or(0);
            let (snippet, marks) = snippet(d.text, at, &words, 34, 110);
            let (excerpt, _) = snippet_range(d.text, at, 160, 520);
            let matches = words.iter().map(|w| memchr::memmem::find_iter(full.as_bytes(), w).take(999).count() as u32).sum();
            hits.push(ContentHit {
                path: d.path.to_string(),
                mtime: d.mtime,
                size: d.size,
                score: score as i32 + if exact.is_some() { 150 } else { 0 },
                snippet,
                marks,
                excerpt,
                matches,
            });
            if hits.len() >= limit {
                break;
            }
        }
        hits.sort_by(|a, b| b.score.cmp(&a.score));
        hits
    }
}

/// Lowercases without ever changing byte offsets.
fn lowercase_same_len(s: &str) -> String {
    s.chars()
        .map(|c| {
            let l = c.to_lowercase().next().unwrap_or(c);
            if l.len_utf8() == c.len_utf8() { l } else { c }
        })
        .collect()
}

fn find_word(hay: &str, word: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = hay[from..].find(word).map(|i| i + from) {
        if hay[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric()) {
            return Some(i);
        }
        from = i + word.len();
    }
    hay.find(word)
}

fn snippet_range(text: &str, at: usize, before: usize, len: usize) -> (String, usize) {
    let mut start = at.saturating_sub(before);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    if start > 0
        && let Some(sp) = text[start..at].find(' ')
    {
        start += sp + 1;
    }
    let mut end = (start + len).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let lead = if start > 0 { "…" } else { "" };
    let tail = if end < text.len() { "…" } else { "" };
    (format!("{lead}{}{tail}", &text[start..end]), start)
}

fn snippet(text: &str, at: usize, words: &[String], before: usize, len: usize) -> (String, Vec<(usize, usize)>) {
    let (s, start) = snippet_range(text, at, before, len);
    let lead = if start > 0 { "…".len() } else { 0 };
    let lower = lowercase_same_len(&s);
    let mut marks = Vec::new();
    for w in words {
        let mut from = lead;
        while let Some(i) = lower.get(from..).and_then(|h| h.find(w.as_str())).map(|i| i + from) {
            marks.push((i, i + w.len()));
            from = i + w.len();
        }
    }
    marks.sort_unstable();
    (s, marks)
}
