# Changelog

All notable changes to Chronos are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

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

[1.2.0]: https://github.com/Tony-Stank123/chronos/compare/v1.1.0...v1.2.0
[1.1.0]: https://github.com/Tony-Stank123/chronos/releases/tag/v1.1.0
[1.0.0]: https://github.com/Tony-Stank123/chronos/commits/v1.1.0
