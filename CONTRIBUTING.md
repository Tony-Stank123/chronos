# Contributing

Thank you for looking. Bug reports, ideas and pull requests are all welcome.

## Ways to help

- **Report a misunderstood command.** Include the sentence and the output of `chronos --parse "your sentence"`.
- **Report a bug.** The [issue form](https://github.com/Tony-Stank123/chronos/issues/new/choose) asks for what's needed.
- **Try it on Windows 10** and tell us what breaks.
- **Pick an issue** labelled `good first issue`.

## Build and test

You need Windows, a recent stable Rust MSVC toolchain (1.88 or newer) and the Windows SDK.

```powershell
cargo test --release
cargo build --release
```

Before opening a pull request:

```powershell
cargo fmt
cargo clippy --release
```

## Run a development copy beside your installed one

`CHRONOS_HOME` gives a separate data folder and a separate window, so a development copy runs alongside the installed one. Installing and "start with Windows" then only write inside that folder. `CHRONOS_ROOTS` limits what is indexed.

```powershell
$env:CHRONOS_HOME = "$env:TEMP\chronos-dev"; $env:CHRONOS_ROOTS = "$PWD\src"; .\target\release\chronos.exe
```

To check a change to the design without opening a window:

```powershell
.\target\release\chronos.exe --render out.png "open settings on right and notepad on left" --demo
```

`--demo` leaves out your open windows. A render still shows the file names and apps in your data folder, so look at it before attaching it anywhere.

## Project layout

See [docs/architecture.md](docs/architecture.md). In short:

| Folder | What it does |
|---|---|
| `src/commands/` | understands a sentence and carries it out |
| `src/search/` | file-name and document indexes, and the result list |
| `src/platform/` | apps, windows, shortcuts and installation on Windows |
| `src/ui/` | the window, drawing and design tokens |

## Ground rules

- Memory use and start-up time are features. Please discuss a new dependency in an issue first.
- No network requests and no telemetry.
- Anything visible follows [docs/design.md](docs/design.md).
- New parsing or calculation rules come with a test.
- Keep pull requests focused on one change, and describe how you tested it.

By contributing you agree that your work is released under the [MIT License](LICENSE), and to follow the [code of conduct](CODE_OF_CONDUCT.md).
