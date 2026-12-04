//! The indexing child process. It reports progress on stdout and exits when done,
//! which returns all of its memory to Windows.

use std::io::Write;

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use crate::search::content::{self, ContentIndex};
use crate::{config, search::index, util};

fn report(line: String) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

pub fn run() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let cfg = config::load();
    let started = std::time::Instant::now();
    let (candidates, names, count) = index::build(&cfg, |n| report(format!("WALK\t{}", util::thousands(n))));
    report(format!("NAMES\t{}\t{}", names.display(), util::thousands(count)));
    let walked = started.elapsed();
    let mut docs = 0;
    if cfg.content_search {
        let previous = util::latest_index("content").and_then(|p| ContentIndex::open(&p));
        if let Some(path) = content::build(candidates, previous, |a, b| report(format!("DOCS\t{a}\t{b}"))) {
            docs = ContentIndex::open(&path).map(|c| c.docs).unwrap_or(0);
            report(format!("CONTENT\t{}", path.display()));
        }
    }
    util::log(&format!(
        "indexed {count} items in {:.1}s and {docs} documents in {:.1}s total",
        walked.as_secs_f32(),
        started.elapsed().as_secs_f32()
    ));
    report("DONE".into());
}
