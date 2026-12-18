# Changelog

All notable changes to Chronos are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## [1.3.0] - 2026-12-18

### Fixed
- The launch shortcut now works while games and other full-screen apps that block shortcuts are in front: a lightweight backup notices the keys when Windows doesn't deliver them.
- When Windows won't hand Chronos the keyboard, it tries again and then says so, instead of sitting unfocused.
- Installing turns on **Start with Windows**, so the shortcut still works after a restart (updates keep your choice).
- A loosely worded command could open an unrelated file whose name shared a few letters (for example `make the screen brighter`). Files are now chosen only when their name contains the words typed.
- "Get Help" was hidden from the app list.

### Added
- `undo` puts windows back where they were before the last command that moved them.
- Many more everyday phrasings: `i want to use paint`, `show me file explorer`, `discord left spotify right`, `make notepad take the left half`, `tile my windows`, `turn on dark mode`, `turn off the sound`, `turn it down`, `go back a song`, `look up the weather on google`, `wifi settings`, `go to github.com`, `copy my ip address`.
- A time after any command: `shutdown in 10 minutes` (still asks for confirmation).
- Questions get answers: `what's 15% of 80`, `how much is 25 * 4`, `what time is it`, `what is the date`, `how much battery do I have`, `how much disk space is left`.

## [1.2.0] - 2026-12-06

### Added
- **Works inside Windows search.** Type in the Start menu or Win + S search as usual and a Chronos panel appears beside it with files, document contents, apps, answers and commands. Ctrl + Up/Down chooses a result, Ctrl + Enter or a click opens it.
- **Settings › Windows search**: *Show alongside* (default), *Replace* (typing in Start menu search opens Chronos with what you typed) or *Off*. Also `windows_search` in the settings file.
- `chronos --render out.png <query> --side` draws the Windows search panel.

## [1.1.0] - 2026-12-04

First public release.

### Added
- One-press installation from the downloaded program, without administrator rights, with an entry in **Installed apps** and a clean uninstall.
- **Settings** tab: launch shortcut, start with Windows, keep the window open, accent colour, animations, content search, clipboard history, index rebuild.
- Record any key combination as the launch shortcut.
- System-wide keyboard shortcuts for any app, file or command (**Ctrl + K › Assign a keyboard shortcut**).
- Drag the window anywhere; its position is remembered. Double-click the top to centre it.
- Keep-open pin, so the window stays while you work elsewhere.
- Pins on the home screen (**Ctrl + D**).
- Text snippets, emoji search, colour formats, number bases, date counting, battery and disk information, and a 25-minute focus timer.
- Desktop shortcut on request.
- Keyboard shortcut reference (`?`).

### Changed
- New interface: a calm graphite design with one accent colour, a miniature screen preview for commands, a document preview pane and an actions menu.
- Motion is shorter and follows the Windows animation setting; nothing animates while idle.
- Built-in examples only mention apps that come with Windows.
- Source code reorganised into `search`, `commands`, `platform` and `ui` modules.

## [1.0.0] - 2026-12-03

### Added
- File and folder search over all fixed drives, with typo tolerance and usage-based ranking.
- Search inside Office, OpenDocument, PDF, RTF, text and code files.
- Plain-English commands that open and arrange apps, websites and folders.
- Calculator, unit conversion, timers, reminders, notes, clipboard history, system controls.
- Your own commands and saved window layouts.

[1.3.0]: https://github.com/Tony-Stank123/chronos/compare/v1.2.0...v1.3.0
[1.2.0]: https://github.com/Tony-Stank123/chronos/compare/v1.1.0...v1.2.0
[1.1.0]: https://github.com/Tony-Stank123/chronos/releases/tag/v1.1.0
[1.0.0]: https://github.com/Tony-Stank123/chronos/commits/v1.1.0
