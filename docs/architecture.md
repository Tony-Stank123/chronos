# Architecture

Chronos is a single Rust program with no runtime dependencies beyond Windows itself. It has three dependencies: the official [`windows`](https://github.com/microsoft/windows-rs) bindings, [`memchr`](https://github.com/BurntSushi/memchr) for fast byte search, and [`miniz_oxide`](https://github.com/Frommi/miniz_oxide) for reading zipped Office documents.

## Processes

```text
 chronos.exe  (resident, ~1 MB while hidden)
 ├─ UI thread           hotkeys, tray icon, layered window, input, drawing
 ├─ search threads      one query at a time; results are streamed back in stages
 ├─ icon thread         shell icons and thumbnails, cached as raw pixels
 ├─ watcher threads     ReadDirectoryChangesW on each indexed root
 ├─ search-box reader   only while Windows search is open (see below)
 └─ chronos.exe --index (child, below-normal priority, exits when done)
        walks the drives, extracts document text, writes new index files
```

Indexing runs in a separate, throwaway process. It may use around 125 MB while it reads documents, and all of that goes back to Windows when it exits. The resident process then maps the new files.

## Source layout

| Folder | Responsibility |
|---|---|
| `src/main.rs`, `src/cli.rs` | argument handling and command-line tools |
| `src/engine.rs` | shared state: indexes, apps, history, pins, background indexing, file watching |
| `src/config.rs`, `src/store.rs` | the settings file, usage history and clipboard |
| `src/search/` | the result list (`mod.rs`), file-name index, content index, text extraction and the indexer process |
| `src/commands/` | the sentence parser (`nlp.rs`), carrying out plans (`actions.rs`), calculator, instant answers |
| `src/platform/` | Windows integration: installed apps, windows and monitors, keyboard shortcuts, installation, Windows search (`winsearch.rs`) |
| `src/ui/` | the window (`window.rs`), state (`view.rs`), drawing (`paint.rs`, `gfx.rs`), icons, design tokens (`theme.rs`) and offscreen rendering |
| `assets/` | icon, application manifest and version resource |
| `scripts/` | install and uninstall scripts, icon generator |

## Indexes

**File names** (`src/search/index.rs`). A flat binary file, memory-mapped and scanned in place with `memchr`. Matching is forgiving of small typos and ranks by match quality, recency and how often you open things.

**Document text** (`src/search/content.rs`). Stored document text plus a sorted term dictionary with delta-coded postings. A query touches only the pages it needs. Up to 40,000 documents are covered, and only the first part of very long ones. Files whose names suggest secrets are never opened.

**Text extraction** (`src/search/extract.rs`). Office Open XML and OpenDocument files are unzipped and their XML read directly; PDFs use the Windows filter when one is installed and a small built-in reader otherwise; older Office formats go through Windows IFilters.

## From a sentence to arranged windows

1. `commands/nlp.rs` turns the text into a `Plan`: a list of `Step`s, each with a verb, a target (app, file, URL, folder or "this window") and a place (half, third, quarter, monitor). It is a hand-written, rule-based parser; it never calls a network service.
2. The UI shows the plan as a miniature of the target monitor, at the monitor's real aspect ratio and with each window's final size in pixels.
3. `commands/actions.rs` starts or finds each app, waits for its window, and `platform/wm.rs` places it, allowing for the invisible borders Windows adds around windows.

## Beside Windows search

Windows 11 offers apps no way to add local results to Start menu search, so `platform/winsearch.rs` works next to it instead:

1. A `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` callback, out of context, posts a message whenever another window comes to the front. Windows search is recognised as a `Windows.UI.Core.CoreWindow` belonging to `SearchHost.exe`; both Win+S and the Start menu show it.
2. While it is in front, a short-lived thread finds the `SearchTextBox` element with UI Automation and reads its value every 70 ms, reporting changes in the text or the window's position. It ends when search leaves the front.
3. **Companion mode:** the UI thread runs an ordinary search for the text and draws the results in a second layered window, `WS_EX_NOACTIVATE`, placed on whichever side of the search window has room. Clicks act on button-down and the window never takes the focus, so Windows search stays open and keeps receiving typing. A low-level keyboard hook, installed only while the panel is shown, takes Ctrl+Up, Ctrl+Down and Ctrl+Enter when Windows search is in front.
4. **Replace mode:** on the first letter, Windows search is closed with Esc (sent only while search or Start is in front, and only once Ctrl and Win are released) and the launcher opens with the text. Keys typed during the handover are held by the same hook and typed into the launcher once it has the focus.

## Drawing

The window is a layered popup. Each frame is drawn with Direct2D into a 32-bit DIB (a software render target, so no GPU device is created) and handed to `UpdateLayeredWindow`. Animations use critically damped springs and the frame timer stops as soon as everything has settled. When the window hides, the drawing surface is freed and the working set is trimmed.

`chronos --render out.png "<query>"` draws the same view into a PNG without opening a window, which is how the screenshots in this repository are made.

## Testing

`cargo test` covers the settings file, keyboard shortcut text, instant answers (colours, number bases, dates, emoji), animation springs, and the contrast of every text colour. Interactive behaviour is easiest to try in a separate copy: see [CONTRIBUTING.md](../CONTRIBUTING.md).
