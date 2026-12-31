# rusampl

English · [Deutsch](README.de.md)

Desktop app for Windows and macOS to find and preview samples and share them as kits. Your audio files stay where they are and are never modified.

The app's interface is currently German.

## Features

**Library**
- Add folders; all subfolders are scanned (WAV, AIFF, FLAC, MP3, OGG) and watched live
- Folder tree, virtual list, and search by name, path and tags
- Filter by favorites, tag, BPM range and key; you can also type `bpm:118-124` or `key:Am` into the search box
- "Ähnliche" sorts the library by how close each sample sounds to the selected one (timbre, brightness, attack, length; no AI model)
- "Doppelte" lists files with identical content, wherever they are in the library
- Your own tags; BPM and key are detected and can be overridden by hand
- Renamed or moved files are recognized by their content and keep favorites, tags and kit entries
- Drag samples from the list into your DAW, or the kit folder after an export (not yet tried on real hardware)

**Preview**
- Colored waveform (lows red, mids green, highs blue)
- Hear a sample at your track's tempo and key ("Mein Track"; time-stretch and pitch-shift with Signalsmith Stretch, preview only)
- Auto-play while stepping through with the arrow keys, can be turned off
- Set start, end and gain, and drag just that part into your DAW ("Bereich ziehen"; written as WAV next to the database, not yet tried on real hardware)

**Mini window**
- "Mini-Fenster" shrinks the app to search, waveform and list and keeps it above your DAW (always on top on Windows and macOS, not on Linux)

**Settings**
- Auto-play, export folder, format, normalizing and the global naming template survive a restart (Windows: "Einstellungen" in the sidebar, Mac: `Cmd` + `,`)
- On Windows the app also remembers the pane sizes you dragged

**Kits**
- Windows: "Aus Ordner …" sorts an unsorted folder into a new kit by file and folder names; MIDI, presets and templates come along, and the export adds a README with usage terms or your own file
- Collect samples by category; the same sample can have its own trim and gain in each kit
- Play them as pads on the keyboard
- Cover image
- Export as one folder per category: WAV 16/24/32f, FLAC or original, optionally normalized to -1 dBFS
- File names from a template with `{name}`, `{kategorie}` (category), `{nummer}` (number), `{bpm}`, `{tonart}` (key)

## Building

You need a recent [Rust](https://rustup.rs).

### Windows

```sh
cargo run --release -p rusampl-app
```

The glass effect behind the window is Windows only. Before Windows 11 24H2 it can hide the window from screenshots and screen sharing.

### macOS

Requires macOS 26 and the matching Xcode.

```sh
macos/build.sh
open macos/build/rusampl.app
```

The app is only ad-hoc signed.

## Keyboard

`Cmd` on macOS, `Ctrl` on Windows.

| Key | Action |
| --- | --- |
| `↑` `↓` | Select sample |
| `Enter`, `Space` | Play |
| `Esc` | Stop |
| `Ctrl/Cmd` + `F` | Search |
| `Ctrl/Cmd` + `D` | Favorite |
| `←` `→` on the waveform | Move the start, with `Shift` the end |
| `1`–`0`, `Q`–`P` | Pads while the kit view is open |

## Layout

| Path | Contents |
| --- | --- |
| `crates/core` | Rust core: scanning, SQLite index, playback, analysis, export |
| `crates/app` | Windows interface (GPUI) |
| `macos/`, `crates/ffi` | Mac interface (SwiftUI) and the bridge to the core (UniFFI) |
| `src-tauri/`, `ui/` | Old Tauri interface, being replaced |

Tests: `cargo test -p rusampl-core -p rusampl-app`

Terms are defined in [CONTEXT.md](CONTEXT.md), decisions in [docs/adr](docs/adr) (both in German).

The library database is at `%APPDATA%\app.rusampl\library.db` (Windows) or `~/Library/Application Support/app.rusampl/library.db` (macOS).
