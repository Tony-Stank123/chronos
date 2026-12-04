//! Pulls plain text out of documents: Office/OpenDocument (zip + XML), PDF, RTF, text and code.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use miniz_oxide::inflate::{decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};
use windows::Win32::Storage::IndexServer::{CHUNK_TEXT, IFilter, LoadIFilter, STAT_CHUNK};

use crate::util;

const DOC_EXT: &[&str] = &["pdf", "docx", "docm", "pptx", "pptm", "xlsx", "xlsm", "odt", "odp", "ods", "doc", "ppt", "xls", "rtf"];
const TEXT_EXT: &[&str] = &["txt", "md", "markdown", "csv", "org", "tex", "srt"];
const CODE_EXT: &[&str] = &[
    "rs", "py", "js", "ts", "tsx", "jsx", "java", "c", "cpp", "cc", "h", "hpp", "cs", "go", "html", "htm", "css", "scss", "json", "xml",
    "yml", "yaml", "toml", "ini", "cfg", "sh", "ps1", "bat", "sql", "php", "rb", "kt", "swift", "lua", "dart", "ino", "ipynb",
];
/// Files whose names suggest secrets are searchable by name only, never by content.
const SENSITIVE: &[&str] = &[
    "password",
    "passwd",
    "recoverycode",
    "recovery-code",
    "recovery_code",
    "recovery code",
    "backup-code",
    "backup_code",
    "backup code",
    "secret",
    "credential",
    "id_rsa",
    "id_ed25519",
    "2fa",
    "private_key",
    "private-key",
    "apikey",
    "api_key",
    "token",
    "mnemonic",
    "seedphrase",
    "seed phrase",
];

/// Decides whether a file is worth reading; higher priority is indexed first.
pub fn priority(name_lower: &str, size: u64) -> Option<u8> {
    let ext = util::ext_of(name_lower);
    if size < 8 || name_lower.starts_with("~$") || SENSITIVE.iter().any(|s| name_lower.contains(s)) {
        return None;
    }
    let ext = ext.as_str();
    if DOC_EXT.contains(&ext) {
        (size <= 40 << 20).then_some(3)
    } else if TEXT_EXT.contains(&ext) {
        (size <= 2 << 20).then_some(2)
    } else if CODE_EXT.contains(&ext) {
        let junk = name_lower.contains(".min.") || name_lower.ends_with("-lock.json") || name_lower.ends_with(".lock");
        (!junk && size <= 300 << 10).then_some(1)
    } else {
        None
    }
}

pub fn text_cap(priority: u8) -> usize {
    match priority {
        3 => 160 << 10,
        2 => 96 << 10,
        _ => 40 << 10,
    }
}

/// Returns whitespace-collapsed text, at most `cap` bytes.
pub fn extract(path: &str, cap: usize) -> Option<String> {
    let ext = util::ext_of(path.rsplit('\\').next().unwrap_or(path));
    let raw = match ext.as_str() {
        "docx" | "docm" => office(path, cap, |n| {
            n == "word/document.xml" || n.starts_with("word/header") || n.starts_with("word/footer") || n == "word/footnotes.xml"
        }),
        "pptx" | "pptm" => {
            office(path, cap, |n| (n.starts_with("ppt/slides/slide") || n.starts_with("ppt/notesSlides/")) && n.ends_with(".xml"))
        }
        "xlsx" | "xlsm" => {
            office(path, cap, |n| n == "xl/sharedStrings.xml" || (n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml")))
        }
        "odt" | "odp" | "ods" => office(path, cap, |n| n == "content.xml"),
        "pdf" => ifilter(path, cap).filter(|t| t.trim().len() > 20).or_else(|| pdf_fallback(path, cap)),
        "doc" | "ppt" | "xls" => ifilter(path, cap),
        "rtf" => read_plain(path, cap * 4).map(|t| strip_rtf(&t)),
        _ => read_plain(path, cap),
    }?;
    let text = collapse(&raw, cap);
    (!text.is_empty()).then_some(text)
}

pub fn collapse(s: &str, cap: usize) -> String {
    let mut out = String::with_capacity(s.len().min(cap));
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() || c.is_control() {
            space = !out.is_empty();
            continue;
        }
        if out.len() + c.len_utf8() + 1 > cap {
            break;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    out
}

fn read_plain(path: &str, cap: usize) -> Option<String> {
    let mut buf = Vec::new();
    File::open(path).ok()?.take(cap as u64).read_to_end(&mut buf).ok()?;
    if buf.starts_with(&[0xFF, 0xFE]) || buf.starts_with(&[0xFE, 0xFF]) {
        let le = buf[0] == 0xFF;
        let units: Vec<u16> = buf[2..]
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        return Some(String::from_utf16_lossy(&units));
    }
    if buf.iter().take(4096).any(|&b| b == 0) {
        return None; // binary
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

// ---------------------------------------------------------------- zip containers

struct ZipEntry {
    name: String,
    method: u16,
    packed: u32,
    offset: u32,
}

fn zip_entries(f: &mut File) -> Option<Vec<ZipEntry>> {
    let len = f.metadata().ok()?.len();
    let tail_len = len.min(66_000);
    f.seek(SeekFrom::Start(len - tail_len)).ok()?;
    let mut tail = vec![0; tail_len as usize];
    f.read_exact(&mut tail).ok()?;
    let eocd = memchr::memmem::rfind(&tail, b"PK\x05\x06")?;
    let count = util::rd_u16(&tail, eocd + 10) as usize;
    let size = util::rd_u32(&tail, eocd + 12) as u64;
    let start = util::rd_u32(&tail, eocd + 16) as u64;
    if size > 8 << 20 || start + size > len {
        return None;
    }
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut dir = vec![0; size as usize];
    f.read_exact(&mut dir).ok()?;
    let mut out = Vec::new();
    let mut p = 0;
    for _ in 0..count {
        if p + 46 > dir.len() || &dir[p..p + 4] != b"PK\x01\x02" {
            break;
        }
        let n = util::rd_u16(&dir, p + 28) as usize;
        let skip = util::rd_u16(&dir, p + 30) as usize + util::rd_u16(&dir, p + 32) as usize;
        let name = String::from_utf8_lossy(dir.get(p + 46..p + 46 + n)?).into_owned();
        out.push(ZipEntry {
            name,
            method: util::rd_u16(&dir, p + 10),
            packed: util::rd_u32(&dir, p + 20),
            offset: util::rd_u32(&dir, p + 42),
        });
        p += 46 + n + skip;
    }
    Some(out)
}

fn zip_read(f: &mut File, e: &ZipEntry) -> Option<Vec<u8>> {
    if e.packed > 16 << 20 {
        return None;
    }
    let mut head = [0u8; 30];
    f.seek(SeekFrom::Start(e.offset as u64)).ok()?;
    f.read_exact(&mut head).ok()?;
    let skip = util::rd_u16(&head, 26) as i64 + util::rd_u16(&head, 28) as i64;
    f.seek(SeekFrom::Current(skip)).ok()?;
    let mut data = vec![0; e.packed as usize];
    f.read_exact(&mut data).ok()?;
    match e.method {
        0 => Some(data),
        8 => decompress_to_vec_with_limit(&data, 24 << 20).ok(),
        _ => None,
    }
}

fn office(path: &str, cap: usize, wanted: impl Fn(&str) -> bool) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let mut entries: Vec<ZipEntry> = zip_entries(&mut f)?.into_iter().filter(|e| wanted(&e.name)).collect();
    // slide2 before slide10
    entries.sort_by(|a, b| (a.name.len(), &a.name).cmp(&(b.name.len(), &b.name)));
    // the body of a Word file should come before headers and footers
    entries.sort_by_key(|e| e.name != "word/document.xml" && e.name != "xl/sharedStrings.xml");
    let mut out = String::new();
    for e in &entries {
        if out.len() >= cap {
            break;
        }
        if let Some(xml) = zip_read(&mut f, e) {
            let sheet = e.name.starts_with("xl/worksheets/");
            xml_text(&String::from_utf8_lossy(&xml), &mut out, cap, sheet);
            out.push('\n');
        }
    }
    Some(out)
}

/// Collects character data. Only paragraph/cell boundaries add spacing, so words that
/// Word splits across several runs stay whole. In worksheets only inline strings count.
fn xml_text(xml: &str, out: &mut String, cap: usize, sheet: bool) {
    let mut rest = xml;
    let mut skipping = false;
    let mut inline = false;
    while !rest.is_empty() && out.len() < cap {
        let lt = rest.find('<').unwrap_or(rest.len());
        if lt > 0 && !skipping && (!sheet || inline) {
            decode_entities(&rest[..lt], out);
        }
        if lt == rest.len() {
            break;
        }
        rest = &rest[lt..];
        let gt = match rest.find('>') {
            Some(g) => g,
            None => break,
        };
        let tag = &rest[1..gt];
        let closing = tag.starts_with('/');
        let empty = tag.ends_with('/');
        let name = tag.trim_start_matches('/').split([' ', '/']).next().unwrap_or("");
        match name {
            "w:instrText" | "w:delText" => skipping = !closing && !empty,
            "is" => inline = !closing && !empty,
            "w:p" | "a:p" | "text:p" | "text:h" | "si" | "row" | "table:table-cell" if closing || empty => out.push(' '),
            "w:tab" | "w:br" | "text:tab" | "text:s" | "c" | "a:br" => out.push(' '),
            _ => {}
        }
        rest = &rest[gt + 1..];
    }
}

fn decode_entities(s: &str, out: &mut String) {
    let mut rest = s;
    while let Some(a) = rest.find('&') {
        out.push_str(&rest[..a]);
        rest = &rest[a..];
        match rest.find(';').filter(|&e| e <= 10) {
            Some(e) => {
                let ent = &rest[1..e];
                let c = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => ent.strip_prefix('#').and_then(|n| {
                        let v = match n.strip_prefix('x') {
                            Some(h) => u32::from_str_radix(h, 16).ok(),
                            None => n.parse().ok(),
                        };
                        v.and_then(char::from_u32)
                    }),
                };
                match c {
                    Some(c) => out.push(c),
                    None => out.push_str(&rest[..=e]),
                }
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
}

// ---------------------------------------------------------------- PDF / legacy Office

/// Uses the text filters Windows ships (the same ones Windows Search uses).
/// Runs only inside the short-lived indexer process; requires COM on the calling thread.
fn ifilter(path: &str, cap: usize) -> Option<String> {
    let w = util::wide(path);
    unsafe {
        let mut raw = std::ptr::null_mut();
        LoadIFilter(util::pcw(&w), None, &mut raw).ok()?;
        if raw.is_null() {
            return None;
        }
        let filter: IFilter = windows::core::Interface::from_raw(raw);
        let mut flags = 0u32;
        if filter.Init(1 | 2 | 4 | 8 | 16, &[], &mut flags) < 0 {
            return None;
        }
        let mut out = String::new();
        let mut buf = vec![0u16; 4096];
        let mut chunks = 0;
        while out.len() < cap && chunks < 20_000 {
            chunks += 1;
            let mut stat = STAT_CHUNK::default();
            let hr = filter.GetChunk(&mut stat);
            if hr < 0 {
                // embedding/link errors only affect one chunk
                if hr == 0x8004_1704_u32 as i32 || hr == 0x8004_1705_u32 as i32 {
                    continue;
                }
                break;
            }
            if stat.flags.0 & CHUNK_TEXT.0 == 0 {
                continue;
            }
            if stat.breakType.0 != 0 {
                out.push(' ');
            }
            loop {
                let mut n = buf.len() as u32;
                let hr = filter.GetText(&mut n, windows::core::PWSTR(buf.as_mut_ptr()));
                if hr < 0 {
                    break;
                }
                out.push_str(&String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())]));
                if hr == 0x41709 || out.len() >= cap {
                    break;
                }
            }
        }
        Some(out)
    }
}

/// Best-effort reader for simple PDFs when no filter is installed.
fn pdf_fallback(path: &str, cap: usize) -> Option<String> {
    let mut data = Vec::new();
    File::open(path).ok()?.take(12 << 20).read_to_end(&mut data).ok()?;
    let mut out = String::new();
    let mut pos = 0;
    while out.len() < cap {
        let Some(s) = memchr::memmem::find(&data[pos..], b"stream").map(|i| pos + i) else { break };
        let mut start = s + 6;
        while start < data.len() && (data[start] == b'\r' || data[start] == b'\n') {
            start += 1;
        }
        let Some(end) = memchr::memmem::find(&data[start..], b"endstream").map(|i| start + i) else { break };
        let head = &data[s.saturating_sub(250)..s];
        let body = if memchr::memmem::find(head, b"FlateDecode").is_some() {
            decompress_to_vec_zlib_with_limit(&data[start..end], 4 << 20).ok()
        } else {
            Some(data[start..end].to_vec())
        };
        if let Some(b) = body
            && memchr::memmem::find(&b, b"BT").is_some()
        {
            pdf_strings(&b, &mut out, cap);
        }
        pos = end + 9;
    }
    let letters = out.chars().filter(|c| c.is_alphabetic()).count();
    (letters > 20 && letters * 2 > out.chars().filter(|c| !c.is_whitespace()).count()).then_some(out)
}

fn pdf_strings(b: &[u8], out: &mut String, cap: usize) {
    let mut i = 0;
    while i < b.len() && out.len() < cap {
        match b[i] {
            b'(' => {
                let mut depth = 1;
                i += 1;
                while i < b.len() && depth > 0 {
                    match b[i] {
                        b'\\' => {
                            i += 1;
                            if i < b.len() && matches!(b[i], b'(' | b')' | b'\\') {
                                out.push(b[i] as char);
                            }
                        }
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        c if c >= 32 => out.push(c as char),
                        _ => {}
                    }
                    i += 1;
                }
                continue;
            }
            // large negative kerning inside TJ arrays marks a word gap
            b'-' if i + 3 < b.len() && b[i + 1..i + 4].iter().all(u8::is_ascii_digit) => out.push(' '),
            b'T' if i + 1 < b.len() && matches!(b[i + 1], b'd' | b'D' | b'*') => out.push(' '),
            b'E' if i + 1 < b.len() && b[i + 1] == b'T' => out.push(' '),
            _ => {}
        }
        i += 1;
    }
}

fn strip_rtf(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let mut depth = 0usize;
    let mut skip_from = usize::MAX;
    while i < b.len() {
        match b[i] {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth < skip_from {
                    skip_from = usize::MAX;
                }
            }
            b'\\' => {
                i += 1;
                if i >= b.len() {
                    break;
                }
                if b[i] == b'\'' {
                    if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
                        && skip_from == usize::MAX
                    {
                        out.push(v as char);
                    }
                    i += 3;
                    continue;
                }
                if !b[i].is_ascii_alphabetic() {
                    if b[i] == b'*' {
                        skip_from = skip_from.min(depth);
                    } else if skip_from == usize::MAX && matches!(b[i], b'{' | b'}' | b'\\') {
                        out.push(b[i] as char);
                    }
                    i += 1;
                    continue;
                }
                let start = i;
                while i < b.len() && b[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let word = &s[start..i];
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'-') {
                    i += 1;
                }
                if i < b.len() && b[i] == b' ' {
                    i += 1;
                }
                match word {
                    "fonttbl" | "colortbl" | "stylesheet" | "info" | "pict" => skip_from = skip_from.min(depth),
                    "par" | "line" | "tab" => out.push(' '),
                    _ => {}
                }
                continue;
            }
            b'\r' | b'\n' => {}
            _ => {
                if skip_from == usize::MAX {
                    let c = s[i..].chars().next().unwrap_or(' ');
                    out.push(c);
                    i += c.len_utf8();
                    continue;
                }
            }
        }
        i += 1;
        while i < b.len() && !s.is_char_boundary(i) {
            i += 1;
        }
    }
    out
}
