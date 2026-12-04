# Configuration

Most settings are on the **Settings** tab inside Chronos (<kbd>Ctrl</kbd> <kbd>,</kbd>). The rest live in a plain text file.

## The settings file

Type `edit settings file` to open `%LOCALAPPDATA%\ChronosLauncher\config.ini`. After saving it, type `reload settings`.

```ini
[general]
# alt+space, ctrl+space, ctrl+alt+space, win+shift+space ...
hotkey = alt+space
# blue, teal, amber, rose, graphite or windows
accent = blue
# search words inside documents
content_search = true
# keep the last 40 copied texts in memory (never written to disk)
clipboard_history = true
animations = true
# stay on screen when you click another window
keep_open = false
# how Chronos works with Windows 11 search:
#   companion  results in a panel beside it (Ctrl+Up/Down to choose, Ctrl+Enter to open)
#   replace    typing in Start menu search opens Chronos instead
#   off        leave Windows search alone
windows_search = companion
# how often to re-scan the drives, in hours
reindex_hours = 6

[roots]
# Folders to index. Leave empty to index every fixed drive.
path = D:\Projects

[exclude]
# Folder names to skip entirely.
name = node_modules

[routines]
# Your own commands. Type the name to run it.
work = open edge on left and notepad on right

[hotkeys]
# Shortcuts that work anywhere in Windows.
ctrl+alt+n = open notepad on right

[snippets]
# Type the name and press Enter to paste. \n is a line break.
sign = Kind regards,\nAlex

[quicklinks]
# Type the keyword, a space and your search.
so = https://stackoverflow.com/search?q={q}
```

Lines starting with `#` are comments. Unknown keys are ignored, and Chronos rewrites only the lines it changes, so your comments are kept.

## Where data is stored

Everything is in `%LOCALAPPDATA%\ChronosLauncher`:

| File | Contents |
|---|---|
| `config.ini` | your settings |
| `names-*.idx` | the file-name index |
| `content-*.idx` | extracted document text and its word index |
| `apps.tsv` | installed apps, cached |
| `history.tsv` | what you open, for ranking |
| `pins.txt` | pinned results |
| `window.txt` | where you last left the window |
| `chronos.log` | a short log, useful in bug reports |

Quick notes go to `Documents\Chronos Notes.md`. The program itself is installed to `%LOCALAPPDATA%\Programs\ChronosLauncher`.

## Command line

```text
chronos                          start, or show the running launcher
chronos --background             start hidden in the tray
chronos --toggle                 show or hide
chronos --quit                   stop
chronos --run "<command>"        run a command
chronos --parse "<command>"      show what a command would do, without running it
chronos --search "<text>" [tab]  print results and timings
chronos --index                  rebuild the index now (quit the launcher first)
chronos --windows                list monitors and open windows
chronos --install [--quiet] [--no-start]
chronos --uninstall [--quiet] [--data]
chronos --render out.png [query] [--scope tab] [--menu] [--demo] [--side]
```

## Environment variables

These are for development and testing.

| Variable | Effect |
|---|---|
| `CHRONOS_HOME` | use another data folder; also gives the window its own identity, so it runs beside your normal copy, and keeps installation and start-up changes inside that folder |
| `CHRONOS_ROOTS` | index only these folders (separated by `;`) |
