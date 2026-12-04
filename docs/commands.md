# Commands

Everything below is typed into the Chronos search field. Commands show a preview first; press **Enter** to run them. Actions that could lose work (shutting down, closing apps, emptying the Recycle Bin) ask for a second **Enter**.

The parser is rule-based and runs offline, so it understands phrasings like these rather than any English sentence. `chronos --parse "<sentence>"` shows how a sentence is understood without running it.

- [Arranging windows](#arranging-windows)
- [Apps and websites](#apps-and-websites)
- [Searching](#searching)
- [Answers](#answers)
- [Time](#time)
- [Notes, snippets and the clipboard](#notes-snippets-and-the-clipboard)
- [System](#system)
- [Your own commands](#your-own-commands)
- [Chronos itself](#chronos-itself)

## Arranging windows

Name the apps and where they go. Apps that are not running are started; apps that are running are moved.

| Example | Result |
|---|---|
| `open settings on right and notepad on left` | two halves |
| `notepad on the top half and calculator on the bottom half` | top and bottom |
| `open notepad, paint and calculator side by side` | three columns |
| `open notepad, calculator, paint and settings in a grid` | four quarters |
| `edge top left, notepad bottom left and paint on the right half` | mixed quarters and halves |
| `put edge on left two thirds and notepad` | two thirds and one third |
| `open calculator on the right third` | one third |
| `open paint fullscreen` | full screen |
| `edge on the left and notepad on the right on monitor 2` | another monitor |
| `move notepad to the right` | move a running app |
| `split with calculator` | the current window and another app, side by side |

**The window you are using:** `snap this to the left`, `maximize this`, `center this`, `close this`, `move this to the other monitor`.

**All windows:** `tile all windows`, `swap windows`, `minimize all`, `restore all`, `show desktop`, `focus mode on notepad` (minimises everything else), `close everything except edge`.

**Switching:** `switch to edge`, `close notepad`, `kill notepad` (force quit).

Positions you can name: left, right, top, bottom, top left, top right, bottom left, bottom right, left third, middle third, right third, left two thirds, right two thirds, centre, full screen.

## Apps and websites

| Example | Result |
|---|---|
| `notepad` | open an app; small typos and abbreviations work (`calc`, `ntpad`) |
| `open edge incognito` | a private browser window |
| `open edge with github.com` | an app with a website or file |
| `open youtube on right and notepad on left` | websites can be placed like apps |
| `open downloads on left and documents on right` | folders too |
| `open recycle bin`, `open task manager` | Windows places and tools |
| `google rust async`, `youtube lofi` | web searches in your default browser |

## Searching

| Example | Result |
|---|---|
| `budget` | apps, files and folders by name |
| words from a document | files containing those words (all tabs, or the **Inside files** tab) |
| `"exact phrase"` | the words in that order |
| `pdfs from today`, `images this week` | recent files of one kind |
| `ext:pdf invoice` | one file extension |
| `kind:folder`, `kind:image`, `kind:video` | one kind of item |
| `size:>100mb` | by size |
| `modified:month` | changed recently (`today`, `week`, `month`, `year`) |
| `bluetooth settings` | a page of Windows Settings |

Filters can be combined: `kind:document modified:week budget`.

## Answers

Press **Enter** on an answer to copy it.

| Example | Result |
|---|---|
| `18% of 2450`, `(4 + 6) * 3.5` | calculator |
| `10 km to miles`, `72 f to c` | unit conversion |
| `255 in hex`, `0xff`, `0b1010` | number bases |
| `#4f8cff`, `rgb(79, 140, 255)` | colour formats, with a swatch |
| `days until christmas` | counting days |
| `battery`, `disk space` | system facts |
| `emoji rocket` or `:rocket` | emoji, pasted into the app you were using |
| `ip address`, `generate password`, `uuid` | copied to the clipboard |

## Time

| Example | Result |
|---|---|
| `set a timer for 10 minutes` | a notification when it ends |
| `pomodoro` | a 25-minute focus session |
| `remind me in 20 minutes to stretch` | a reminder |
| `in 5 minutes open notepad` | run any command later |

## Notes, snippets and the clipboard

| Example | Result |
|---|---|
| `note buy milk and eggs` | adds a line to your notes file |
| `open notes` | opens it |
| `snippet sign = Kind regards` | saves text you paste often |
| `sign` | pastes it into the app you were using |
| **Clipboard** tab | the last 40 texts you copied (memory only) |

To save copied text as a snippet, copy it first and type `snippet` followed by a name.

## System

| Example | Result |
|---|---|
| `volume 40`, `volume up`, `mute` | sound |
| `play pause`, `next song`, `previous song` | media keys |
| `brightness 60`, `brightness down` | built-in display brightness |
| `dark mode`, `light mode`, `toggle dark mode` | Windows colour mode |
| `screenshot` | the Windows snipping tool |
| `lock`, `sleep`, `restart`, `shutdown` | power |
| `empty recycle bin` | after a second Enter |

Commands can be chained with *and*: `set volume to 25 and open notepad on left`.

## Your own commands

| Example | Result |
|---|---|
| `create command study = open edge on left and notepad on right` | type `study` to run it |
| `delete command study` | remove it |
| `save layout as work` | remembers where your open windows are |
| `work` | puts them back |

Your commands also appear on the **Commands** tab. Any result, including your own commands, can get a system-wide keyboard shortcut: select it, press **Ctrl + K** and choose *Assign a keyboard shortcut*.

## Chronos itself

`chronos settings` (the Settings tab), `edit settings file`, `reload settings`, `desktop shortcut`, `start with windows`, `reindex`, `quit chronos`, and `?` for keyboard shortcuts.
