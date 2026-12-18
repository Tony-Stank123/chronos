<div align="center">

<img src="docs/images/icon.png" width="96" alt="Chronos icon">

# Chronos

**Find anything. Arrange everything. Just type.**

A fast, private launcher for Windows. Search every file on your PC, search the words *inside* your documents,<br>
and arrange your apps by typing what you want, like *“open settings on the right and notepad on the left”*.

[![Build](https://img.shields.io/github/actions/workflow/status/Tony-Stank123/chronos/build.yml?branch=main&label=build&style=flat-square)](https://github.com/Tony-Stank123/chronos/actions/workflows/build.yml)
[![Release](https://img.shields.io/github/v/release/Tony-Stank123/chronos?style=flat-square&color=6BA4FF)](https://github.com/Tony-Stank123/chronos/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Tony-Stank123/chronos/total?style=flat-square&color=3FC4B2)](https://github.com/Tony-Stank123/chronos/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-AAB1BA?style=flat-square)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4?style=flat-square&logo=windows11&logoColor=white)
![Rust](https://img.shields.io/badge/made%20with-Rust-DEA584?style=flat-square&logo=rust&logoColor=white)

[**Download**](https://github.com/Tony-Stank123/chronos/releases/latest/download/chronos.exe) ·
[Features](#features) ·
[Windows search](#works-inside-windows-search) ·
[Get started](#get-started) ·
[Commands](docs/commands.md) ·
[FAQ](#faq) ·
[Contributing](CONTRIBUTING.md)

<br>

<img src="docs/images/demo.gif" width="820" alt="Typing a command shows where each window will go; then a search inside documents, a calculation and an emoji search">

</div>

<br>

## Why Chronos

Start menu search is built around apps and the web. Chronos is built around **your files**, and it can arrange your windows too. It is one key away, from anywhere.

|  |  |  |
|---|---|---|
| **Finds every file** <br> 1.8 million files searched as you type, with typos forgiven. | **Reads inside documents** <br> Word, PowerPoint, Excel, PDF, text and code, with the matching passage. | **Arranges your apps from a sentence** <br> Halves, thirds, quarters, grids and other monitors, with a preview first. |
| **Answers on the spot** <br> Maths, units, colours, number bases, dates, battery and disk space. | **Inside Windows search** <br> Press <kbd>Win</kbd> and type as usual; Chronos results appear alongside. | **Tiny and private** <br> A 1.5 MB native program, about 1 MB of RAM while waiting, offline. |

## Features

### Arrange windows by typing

Say what you want. Chronos shows a miniature of your screen with each window's final size, and <kbd>Enter</kbd> makes it happen. Apps that aren't running are started; apps that are running are moved.

```text
open settings on right and notepad on left
open notepad, paint and calculator side by side
edge top left, notepad bottom left and paint on the right
put edge on left two thirds and notepad
move this to the other monitor
tile all windows
```

<p align="center"><img src="docs/images/screenshots/commands.png" width="720" alt="A command with a preview of the screen layout"></p>

### Search inside your files

Type a few words you remember and get the documents that **contain** them, with the passage highlighted and a preview alongside. Chronos reads `.docx` `.pptx` `.xlsx` `.pdf` `.odt` `.rtf` `.txt` `.md` `.csv`, the older Office formats and source code. Use `"quotes"` for an exact phrase.

<p align="center"><img src="docs/images/screenshots/search-inside.png" width="720" alt="Searching for a word inside documents, with a preview"></p>

### Works inside Windows search

Keep using the Start menu the way you always have. Press <kbd>Win</kbd> or <kbd>Win</kbd> <kbd>S</kbd> and start typing: Windows search stays exactly as it is, and a slim Chronos panel appears beside it with your files, document contents, apps, answers and commands for the same words.

<p align="center"><img src="docs/images/windows-search.gif" width="430" alt="As words are typed in Windows search, the Chronos panel beside it lists Notepad, a document, a custom command and a unit conversion"></p>

| Key, while typing in Windows search | Action |
|---|---|
| <kbd>Ctrl</kbd> <kbd>↓</kbd> <kbd>Ctrl</kbd> <kbd>↑</kbd> | choose a Chronos result |
| <kbd>Ctrl</kbd> <kbd>Enter</kbd> | open it (Windows search closes) |
| click | open that result |
| <kbd>Enter</kbd> | Windows' own top result, as usual |

Prefer Chronos for everything? Switch **Settings › Windows search** to **Replace**: the moment you type in the Start menu, Windows search closes and Chronos opens with what you typed, letters included. **Off** leaves Windows search alone.

<details>
<summary><b>How it works, and what it doesn't do</b></summary>

Windows has no public way for apps to add results to Start menu search (Microsoft's search provider API is limited to web results in the European Economic Area). So Chronos sits *beside* it: it notices when the search window comes to the front, reads the search box through UI Automation, the accessibility interface screen readers use, and shows its own panel. It does not patch, inject into or modify Windows. Reading stops as soon as search closes, and a keyboard hook (for <kbd>Ctrl</kbd> + arrows and <kbd>Ctrl</kbd> <kbd>Enter</kbd>) is active only while the panel is on screen. Nothing typed is stored or sent anywhere.

Because it relies on how Windows 11 search is built today, a future Windows update could change it. If the panel stops appearing, please [open an issue](https://github.com/Tony-Stank123/chronos/issues/new/choose).
</details>

### Everything else, one key away

<table>
<tr>
<td width="50%" align="center"><img src="docs/images/screenshots/actions.png" alt="The actions menu for a file"><br><sub><b>Ctrl + K</b> on any result: open it on half the screen, copy it or its path, open a terminal there, pin it or give it a shortcut.</sub></td>
<td width="50%" align="center"><img src="docs/images/screenshots/settings.png" alt="The Settings tab"><br><sub><b>Settings tab</b>: record a launch shortcut, choose how Chronos works with Windows search, pick an accent colour, start with Windows.</sub></td>
</tr>
<tr>
<td width="50%" align="center"><img src="docs/images/screenshots/home.png" alt="The home screen with pinned and recent items"><br><sub><b>Home</b>: pinned favourites, recent files and apps, and ideas to try.</sub></td>
<td width="50%" align="center"><img src="docs/images/screenshots/answers.png" alt="Instant colour conversion"><br><sub><b>Instant answers</b>: maths, units, colours, number bases and dates. Enter copies.</sub></td>
</tr>
</table>

**And a lot more:**
calculator and unit conversion (`18% of 2450`, `10 km to miles`) ·
colours (`#4f8cff`) · number bases (`255 in hex`) · `days until christmas` ·
`battery` and `disk space` · emoji (`:rocket`) · timers and reminders ·
`in 5 minutes open notepad` · quick notes · text snippets ·
clipboard history · volume, brightness, media and dark mode ·
Windows Settings pages · web searches · lock, sleep, restart.
See the [full command list](docs/commands.md).

## Get started

### Install

1. **[Download `chronos.exe`](https://github.com/Tony-Stank123/chronos/releases/latest/download/chronos.exe)** from the latest release.
2. Run it. The top row says **Install Chronos on this PC**; press <kbd>Enter</kbd>.
3. Press <kbd>Alt</kbd> <kbd>Space</kbd> from anywhere, or just type in the Start menu.

Installing is per-user and needs no administrator rights. To remove it, use **Settings › Apps › Installed apps**.

> [!NOTE]
> Windows SmartScreen may warn you because the program isn't code-signed yet. Choose **More info › Run anyway**, compare the file with the `chronos.exe.sha256` published beside it, or [build it yourself](#build-from-source).

### Try these first

| Type | What happens |
|---|---|
| `budget` | files, folders and apps by name |
| `pdfs from this week` | recent files of one kind |
| `open settings on right and notepad on left` | both apps open, side by side |
| `18% of 2450` | `441`, press <kbd>Enter</kbd> to copy |
| `create command study = open edge on left and notepad on right` | your own command; then just type `study` |
| `?` | every keyboard shortcut |

### Keyboard

| Key | Action |
|---|---|
| <kbd>Alt</kbd> <kbd>Space</kbd> | open or hide Chronos (change it in Settings) |
| <kbd>Enter</kbd> | open or run |
| <kbd>Ctrl</kbd> <kbd>K</kbd> | all actions for the selected result |
| <kbd>Ctrl</kbd> <kbd>Enter</kbd> | show in folder |
| <kbd>Alt</kbd> <kbd>←</kbd> <kbd>→</kbd> <kbd>↑</kbd> | open on the left half, right half or full screen |
| <kbd>Ctrl</kbd> <kbd>D</kbd> | pin to the home screen |
| <kbd>Ctrl</kbd> <kbd>C</kbd> · <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>C</kbd> | copy the file · copy its path |
| <kbd>Ctrl</kbd> <kbd>1</kbd>…<kbd>9</kbd> | run that result |
| <kbd>Tab</kbd> | next category: All, Apps, Files, Inside files, Commands, Clipboard, Settings |
| <kbd>Ctrl</kbd> <kbd>,</kbd> | settings |
| <kbd>Esc</kbd> | clear, go back or close |

## Performance

Measured on one Windows 11 laptop with **1.87 million** files and folders and **24,000** documents indexed.

| | |
|---|---|
| Program size | **1.5 MB**, one file, no runtime to install |
| Memory while waiting in the tray | **about 1 MB** (private working set) |
| Memory while open and searching | 8–15 MB |
| First results | 4–200 ms; the complete list in about 120–270 ms |
| First full index | under 2 minutes, in a separate low-priority process that then exits |

How: indexes are memory-mapped instead of loaded, drawing uses Direct2D without a GPU device, the drawing surface is released whenever the window hides, and nothing runs on a timer while you are idle. [More in the architecture notes](docs/architecture.md).

## Privacy

- **Nothing leaves your PC.** No account, no telemetry, no network requests. Web searches open in your browser.
- The index in `%LOCALAPPDATA%\ChronosLauncher` contains file names and document text, **unencrypted**, readable by your Windows account.
- Files whose names suggest secrets (*password*, *recovery code*, *2fa*, *private key* …) are listed by name but never read. Exclude whole folders in the [settings file](docs/configuration.md).
- Clipboard history lives in memory only, skips anything password managers mark as private, and can be turned off.

## FAQ

<details>
<summary><b>Alt + Space doesn't open it.</b></summary>

First check that Chronos is running (its icon is in the tray). Installing it turns on **Start with Windows**, so it is there after a restart; you can change that in Settings.

If it is running, another app may own that shortcut, so Chronos picked the next free one: hover the tray icon to see which, or choose your own in **Settings › Shortcut to open Chronos**. Games that block other programs' shortcuts are handled by a backup that notices the keys anyway. Games in exclusive full-screen mode can still hide Chronos; switch the game to borderless or windowed mode.
</details>

<details>
<summary><b>The Chronos panel doesn't appear next to Windows search.</b></summary>

Check that **Settings › Windows search** is set to **Show alongside** and that Chronos is running (its icon is in the tray). The panel appears once you type at least one letter. It needs Windows 11's search; on Windows 10, use <kbd>Alt</kbd> <kbd>Space</kbd>. Programs running as administrator can block it while they are in front.
</details>

<details>
<summary><b>A command did something different from what I meant.</b></summary>

The command parser is rule-based and runs offline. It understands phrasings like the examples in [docs/commands.md](docs/commands.md), not arbitrary English. The preview always shows what will happen before you press Enter. If a reasonable sentence is misunderstood, please [open an issue](https://github.com/Tony-Stank123/chronos/issues/new/choose) with the sentence.
</details>

<details>
<summary><b>Why can't it move some windows?</b></summary>

Windows doesn't let a normal program move the windows of apps running as administrator. Some apps also refuse to shrink below a minimum width.
</details>

<details>
<summary><b>Does it work on Windows 10?</b></summary>

It is built and tested on Windows 11. Windows 10 may work, but it hasn't been tested yet. Reports are welcome.
</details>

<details>
<summary><b>Can it search scanned PDFs or images?</b></summary>

Not yet. There is no OCR, so a PDF that is only a picture of text can be found by name but not by its words.
</details>

<details>
<summary><b>How do I remove it completely?</b></summary>

Use **Settings › Apps › Installed apps › Chronos Launcher › Uninstall**. It asks whether to also delete your settings and index. From a terminal: `chronos --uninstall --data`.
</details>

## Build from source

Requires Windows, a recent stable [Rust](https://rustup.rs) toolchain (MSVC) and the Windows SDK.

```powershell
git clone https://github.com/Tony-Stank123/chronos.git
cd chronos
cargo build --release
```

The program is `target\release\chronos.exe`. `scripts\install.ps1` builds and installs it in one step.

## Documentation

| | |
|---|---|
| [Commands](docs/commands.md) | everything you can type |
| [Configuration](docs/configuration.md) | the settings file, command line and data folder |
| [Architecture](docs/architecture.md) | how it is built and why it stays small |
| [Design](docs/design.md) | the visual rules and design tokens |
| [Changelog](CHANGELOG.md) | what changed in each release |

## Roadmap

Ideas being considered. Feedback decides the order.

- [ ] Installation with `winget`
- [ ] Code signing, so SmartScreen stops warning
- [ ] Searching text inside images and scanned PDFs (OCR)
- [ ] A light theme
- [ ] Clipboard history for images
- [ ] Commands in languages other than English

## Contributing

Bug reports, ideas and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md); it explains how to run a development copy beside your installed one. Please follow the [code of conduct](CODE_OF_CONDUCT.md), and report security issues privately as described in [SECURITY.md](SECURITY.md).

If Chronos saves you time, a ⭐ helps other people find it.

## Acknowledgements

Inspired by macOS Spotlight and Raycast. Built with [windows-rs](https://github.com/microsoft/windows-rs), [memchr](https://github.com/BurntSushi/memchr) and [miniz_oxide](https://github.com/Frommi/miniz_oxide). The design review followed [Impeccable](https://github.com/pbakaus/impeccable).

Chronos is an independent project and is not affiliated with Microsoft, Apple or Raycast.

## License

[MIT](LICENSE)
