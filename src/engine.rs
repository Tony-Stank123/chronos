//! Shared state: indexes, apps, history, background indexing and live file watching.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

use crate::commands::nlp::{self, Plan};
use crate::config::{self, Config};
use crate::platform::apps::{self, App};
use crate::search::content::ContentIndex;
use crate::search::index::{self, NameIndex, Query};
use crate::store::{History, Pins};
use crate::{platform::wm, search, util};

/// Messages from background threads to whoever owns the user interface.
pub enum Msg {
    Results {
        generation: u64,
        items: Vec<search::Item>,
        done: bool,
    },
    Notify {
        title: String,
        body: String,
    },
    Copy {
        text: String,
        note: String,
    },
    Icon {
        key: String,
        pixels: Option<crate::ui::icons::Pixels>,
    },
    IndexChanged,
    RunCommand(String),
    Reindex,
    Reload,
    ClearClipboard,
    /// what is typed in Windows search, and where its window is (left, top, right, bottom)
    SearchText {
        session: u64,
        text: String,
        frame: (i32, i32, i32, i32),
    },
    SearchClosed {
        session: u64,
    },
    /// Windows search has been closed for Chronos to carry on, with the last text read from it
    SearchDismissed(Option<String>),
    Quit,
}

pub type Bus = Arc<dyn Fn(Msg) + Send + Sync>;

pub struct Engine {
    pub names: RwLock<Option<Arc<NameIndex>>>,
    pub content: RwLock<Option<Arc<ContentIndex>>>,
    pub apps: RwLock<Arc<Vec<App>>>,
    pub config: RwLock<Config>,
    pub history: Mutex<History>,
    pub pins: Mutex<Pins>,
    /// copied text waiting to be given a snippet name
    pub held: Mutex<Option<String>>,
    /// files created since the index was built: (path, is_dir)
    pub delta: Mutex<VecDeque<(String, bool)>>,
    pub changes: AtomicUsize,
    pub clips: Mutex<VecDeque<String>>,
    pub status: Mutex<String>,
    pub indexing: AtomicBool,
    pub generation: AtomicU64,
    /// the window that had focus before the launcher appeared
    pub previous: AtomicU64,
}

impl Engine {
    pub fn new() -> Arc<Engine> {
        let engine = Arc::new(Engine {
            names: RwLock::new(None),
            content: RwLock::new(None),
            apps: RwLock::new(Arc::new(apps::load_cache())),
            config: RwLock::new(config::load()),
            history: Mutex::new(History::load()),
            pins: Mutex::new(Pins::load()),
            held: Mutex::new(None),
            delta: Mutex::new(VecDeque::new()),
            changes: AtomicUsize::new(0),
            clips: Mutex::new(VecDeque::new()),
            status: Mutex::new(String::new()),
            indexing: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            previous: AtomicU64::new(0),
        });
        engine.load_names(util::latest_index("names").as_deref());
        engine.load_content(util::latest_index("content").as_deref());
        engine
    }

    pub fn load_names(&self, path: Option<&Path>) {
        if let Some(ix) = path.and_then(NameIndex::open) {
            *self.names.write().unwrap() = Some(Arc::new(ix));
            self.delta.lock().unwrap().clear();
        }
    }

    pub fn load_content(&self, path: Option<&Path>) {
        if let Some(ix) = path.and_then(ContentIndex::open) {
            *self.content.write().unwrap() = Some(Arc::new(ix));
        }
    }

    pub fn names(&self) -> Option<Arc<NameIndex>> {
        self.names.read().unwrap().clone()
    }

    pub fn content(&self) -> Option<Arc<ContentIndex>> {
        self.content.read().unwrap().clone()
    }

    pub fn apps(&self) -> Arc<Vec<App>> {
        self.apps.read().unwrap().clone()
    }

    pub fn refresh_apps(self: &Arc<Self>, bus: Bus) {
        let me = self.clone();
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let list = apps::enumerate();
            if !list.is_empty() {
                apps::save_cache(&list);
                *me.apps.write().unwrap() = Arc::new(list);
                bus(Msg::IndexChanged);
            }
        });
    }

    /// Best file or folder for a spoken name such as "my resume".
    pub fn find_file(&self, name: &str) -> Option<(String, bool)> {
        let ix = self.names()?;
        let name = name.trim().trim_start_matches("file ").trim_start_matches("folder ");
        let q = Query::parse(name);
        if q.is_empty() {
            return None;
        }
        // a private counter so command parsing never cancels the visible search
        let own = AtomicU64::new(0);
        ix.search(&q, 8, &own, 0)
            .into_iter()
            .filter(|(score, _)| *score >= 420)
            .map(|(_, i)| (ix.path_of(i), ix.entry(i).flags & index::F_DIR != 0))
            .find(|(p, _)| Path::new(p).exists())
    }

    pub fn parse(&self, text: &str) -> Option<Plan> {
        let apps = self.apps();
        let cfg = self.config.read().unwrap().clone();
        let find = |n: &str| self.find_file(n);
        let cx = nlp::Context {
            apps: &apps,
            routines: &cfg.routines,
            quicklinks: &cfg.quicklinks,
            workspaces: wm::workspace_names(),
            profile: util::user_profile().to_string_lossy().into_owned(),
            find_file: &find,
        };
        nlp::parse(text, &cx)
    }

    pub fn status_text(&self) -> String {
        let s = self.status.lock().unwrap().clone();
        if self.indexing.load(Ordering::Relaxed) && !s.is_empty() {
            return s;
        }
        let files = self.names().map(|n| n.count).unwrap_or(0);
        let docs = self.content().map(|c| c.docs).unwrap_or(0);
        if files == 0 { "No index yet".into() } else { format!("{} items · {} documents", util::thousands(files), util::thousands(docs)) }
    }

    pub fn needs_reindex(&self) -> bool {
        let hours = self.config.read().unwrap().reindex_hours;
        match self.names() {
            None => true,
            Some(n) => util::now_secs().saturating_sub(n.built) > hours * 3600,
        }
    }

    /// Runs the indexer as a separate low-priority process so its memory is returned
    /// to Windows the moment it finishes.
    pub fn reindex(self: &Arc<Self>, bus: Bus) {
        if self.indexing.swap(true, Ordering::SeqCst) {
            return;
        }
        *self.status.lock().unwrap() = "Scanning drives…".into();
        self.changes.store(0, Ordering::Relaxed);
        let me = self.clone();
        std::thread::spawn(move || {
            let result = (|| -> std::io::Result<()> {
                let mut child = Command::new(std::env::current_exe()?)
                    .arg("--index")
                    .stdout(Stdio::piped())
                    .creation_flags(0x0800_0000 | 0x0000_4000) // no window, below normal priority
                    .spawn()?;
                if let Some(out) = child.stdout.take() {
                    for line in BufReader::new(out).lines() {
                        let line = line?;
                        let mut p = line.splitn(3, '\t');
                        let (kind, a, b) = (p.next().unwrap_or(""), p.next().unwrap_or(""), p.next().unwrap_or(""));
                        match kind {
                            "WALK" => *me.status.lock().unwrap() = format!("Scanning… {a} items"),
                            "NAMES" => {
                                me.load_names(Some(Path::new(a)));
                                *me.status.lock().unwrap() = format!("{b} items · reading documents…");
                            }
                            "DOCS" => *me.status.lock().unwrap() = format!("Reading documents {a} / {b}"),
                            "CONTENT" => me.load_content(Some(Path::new(a))),
                            _ => continue,
                        }
                        bus(Msg::IndexChanged);
                    }
                }
                child.wait()?;
                Ok(())
            })();
            if let Err(e) = result {
                util::log(&format!("indexer failed: {e}"));
            }
            let _ = util::latest_index("names");
            let _ = util::latest_index("content");
            me.indexing.store(false, Ordering::SeqCst);
            bus(Msg::IndexChanged);
        });
    }

    pub fn watch(self: &Arc<Self>) {
        let cfg = self.config.read().unwrap().clone();
        let roots = if cfg.roots.is_empty() { index::fixed_drives() } else { cfg.roots };
        for root in roots {
            let me = self.clone();
            let _ = std::thread::Builder::new().stack_size(96 * 1024).spawn(move || watch_root(me, root));
        }
    }
}

const IGNORE: &[&str] = &[
    "\\appdata\\",
    "\\windows\\",
    "$recycle.bin",
    "\\node_modules\\",
    "\\.git\\",
    "\\programdata\\",
    "\\temp\\",
    "system volume information",
    "\\target\\",
    "\\__pycache__\\",
];

fn watch_root(engine: Arc<Engine>, root: PathBuf) {
    let wide = util::wide_path(&root);
    let base = root.to_string_lossy().trim_end_matches('\\').to_string();
    unsafe {
        let Ok(dir) = CreateFileW(
            util::pcw(&wide),
            1, // FILE_LIST_DIRECTORY
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        ) else {
            return;
        };
        let mut buffer = vec![0u32; 8 * 1024];
        loop {
            let mut returned = 0u32;
            if ReadDirectoryChangesW(
                dir,
                buffer.as_mut_ptr() as *mut _,
                (buffer.len() * 4) as u32,
                true,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME,
                Some(&mut returned),
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            let bytes = std::slice::from_raw_parts(buffer.as_ptr() as *const u8, returned as usize);
            let mut at = 0;
            while at + 12 <= bytes.len() {
                let next = util::rd_u32(bytes, at) as usize;
                let action = util::rd_u32(bytes, at + 4);
                let len = util::rd_u32(bytes, at + 8) as usize;
                if at + 12 + len > bytes.len() {
                    break;
                }
                let units: Vec<u16> = bytes[at + 12..at + 12 + len].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                let path = format!("{base}\\{}", String::from_utf16_lossy(&units));
                let lower = path.to_lowercase();
                if !IGNORE.iter().any(|i| lower.contains(i)) {
                    let mut delta = engine.delta.lock().unwrap();
                    delta.retain(|d| d.0 != path);
                    // 1 = added, 5 = renamed to
                    if action == 1 || action == 5 {
                        let is_dir = Path::new(&path).is_dir();
                        delta.push_front((path, is_dir));
                        delta.truncate(3000);
                        engine.changes.fetch_add(1, Ordering::Relaxed);
                    }
                }
                if next == 0 {
                    break;
                }
                at += next;
            }
        }
        let _ = CloseHandle(dir);
    }
}
