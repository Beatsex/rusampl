# rusampl

[English](README.md) · Deutsch

Desktop-App für Windows und macOS, um Samples zu finden, vorzuhören und als Kit weiterzugeben. Die Audiodateien bleiben, wo sie sind, und werden nie verändert.

## Funktionen

**Library**
- Ordner hinzufügen; alle Unterordner werden eingelesen (WAV, AIFF, FLAC, MP3, OGG) und live überwacht
- Ordnerbaum, virtuelle Liste und Suche über Name, Pfad und Tags
- Filter nach Favoriten, Tag, BPM-Bereich und Tonart; `bpm:118-124` oder `key:Am` gehen auch direkt im Suchfeld
- „Ähnliche“ sortiert die Library nach Klangnähe zum gewählten Sample (Klangfarbe, Helligkeit, Anschlag, Länge; ohne KI-Modell)
- „Doppelte“ zeigt Dateien mit gleichem Inhalt, egal wo sie in der Library liegen
- Eigene Tags; BPM und Tonart werden erkannt und lassen sich von Hand überschreiben
- Umbenannte oder verschobene Dateien werden am Inhalt wiedererkannt und behalten Favoriten, Tags und Kit-Einträge
- Samples direkt aus der Liste in die DAW ziehen, ebenso nach dem Export den Kit-Ordner (am Gerät noch nicht ausprobiert)

**Vorhören**
- Farbige Wellenform (Bässe rot, Mitten grün, Höhen blau)
- Auto-Play beim Durchgehen mit den Pfeiltasten, abschaltbar
- Vorhören in Tempo und Tonart deines Tracks („Mein Track“; Signalsmith Stretch, nur fürs Hören)
- Start, Ende und Gain einstellen und genau diesen Ausschnitt in die DAW ziehen („Bereich ziehen“; liegt als WAV neben der Datenbank, noch nicht am echten Gerät probiert)

**Mini-Fenster**
- „Mini-Fenster“ macht die App klein (Suche, Wellenform, Liste) und hält sie über der DAW (im Vordergrund unter Windows und macOS, nicht unter Linux)

**Einstellungen**
- Auto-Play, Export-Zielordner, Format, Normalisieren und die globale Namensvorlage bleiben nach dem Neustart erhalten (Windows: „Einstellungen" in der Seitenleiste, Mac: `Cmd` + `,`)
- Unter Windows merkt sich die App auch die gezogenen Bereichsgrößen

**Kits**
- Windows: „Aus Ordner …“ sortiert einen ungeordneten Ordner nach Datei- und Ordnernamen in ein neues Kit; MIDI, Presets und Templates kommen mit, der Export legt eine README mit Nutzungsbedingungen oder eine eigene Datei bei
- Samples nach Kategorien sammeln, dasselbe Sample mit eigenem Trim und Gain je Kit
- Als Pads mit der Tastatur spielen
- Cover-Bild
- Export als Ordner je Kategorie: WAV 16/24/32f, FLAC oder Original, optional auf -1 dBFS normalisiert
- Dateinamen per Vorlage mit `{name}`, `{kategorie}`, `{nummer}`, `{bpm}`, `{tonart}`

## Bauen

Gebraucht wird ein aktuelles [Rust](https://rustup.rs).

### Windows

```sh
cargo run --release -p rusampl-app
```

Das Glas hinter dem Fenster gibt es nur unter Windows. Vor Windows 11 24H2 kann es das Fenster aus Screenshots und Bildschirmfreigaben ausblenden.

### macOS

Braucht macOS 26 und das passende Xcode.

```sh
macos/build.sh
open macos/build/rusampl.app
```

Die App ist nur ad-hoc signiert.

## Tastatur

Unter macOS `Cmd`, unter Windows `Strg`.

| Taste | Aktion |
| --- | --- |
| `↑` `↓` | Sample wählen |
| `Enter`, `Leertaste` | Abspielen |
| `Esc` | Stoppen |
| `Strg/Cmd` + `F` | Suchen |
| `Strg/Cmd` + `D` | Favorit |
| `←` `→` auf der Wellenform | Start verschieben, mit `Umschalt` das Ende |
| `1`–`0`, `Q`–`P` | Pads bei offener Kit-Ansicht |

## Aufbau

| Pfad | Inhalt |
| --- | --- |
| `crates/core` | Rust-Kern: Scan, SQLite-Index, Wiedergabe, Analyse, Export |
| `crates/app` | Oberfläche für Windows (GPUI) |
| `macos/`, `crates/ffi` | Oberfläche für den Mac (SwiftUI) und die Brücke zum Kern (UniFFI) |
| `src-tauri/`, `ui/` | Alte Tauri-Oberfläche, wird noch abgelöst |

Tests: `cargo test -p rusampl-core -p rusampl-app`

Begriffe stehen in [CONTEXT.md](CONTEXT.md), Entscheidungen in [docs/adr](docs/adr).

Die Library-Datenbank liegt unter `%APPDATA%\app.rusampl\library.db` (Windows) bzw. `~/Library/Application Support/app.rusampl/library.db` (macOS).
