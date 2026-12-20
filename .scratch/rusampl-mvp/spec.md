# rusampl MVP

**Status:** ready-for-agent

## Problem Statement

Als Produzent habe ich tausende **Samples** in lokalen Ordnern und finde sie schwer wieder. Ich will sie schnell durchsuchen, vorhören, zuschneiden und als **Kit** (Ordner nach **Kategorien**) an andere weitergeben, ohne meine Originaldateien anzufassen und ohne meine DAW zu blockieren.

## Solution

Eine Tauri-v2-App (Windows und macOS) mit Rust-Backend. Die Library indexiert Sample-Ordner live in SQLite, eine Echtzeit-Engine spielt Samples vor, Kits sammeln **Kit-Einträge** mit Trim und Gain, und der Export schreibt einen sauber benannten Ordnerbaum. Samples lassen sich per Datei-Drag in die DAW ziehen.

## User Stories

1. Als Produzent will ich Ordner als Library hinzufügen, damit meine Samples indexiert werden.
2. Als Produzent will ich, dass Unterordner rekursiv gescannt werden, damit nichts fehlt.
3. Als Produzent will ich, dass neue, umbenannte und gelöschte Dateien live erkannt werden, damit die Library aktuell bleibt.
4. Als Produzent will ich Dauer, Samplerate und Tags eines Samples sehen, damit ich es einschätzen kann.
5. Als Produzent will ich per Volltext nach Name, Pfad und Tags suchen, damit ich Samples schnell finde.
6. Als Produzent will ich ein Sample per Klick oder Pfeiltasten sofort hören, damit ich schnell sichte.
7. Als Produzent will ich das automatische Abspielen bei Pfeiltasten abschalten können.
8. Als Produzent will ich eine Wellenform mit Playhead sehen, damit ich die Struktur erkenne.
9. Als Produzent will ich Start und Ende per Ziehen trimmen, damit nur der gewünschte Teil zählt.
10. Als Produzent will ich den Gain eines Eintrags einstellen, damit Pegel zusammenpassen.
11. Als Produzent will ich, dass meine DAW nicht blockiert wird, wenn die App Pause macht, damit ich parallel arbeiten kann.
12. Als Produzent will ich keine Knackser oder Aussetzer beim Vorhören, damit die Wiedergabe verlässlich ist.
13. Als Produzent will ich Favoriten markieren, damit ich Lieblingssamples sofort finde.
14. Als Produzent will ich eigene Tags vergeben, ohne die Datei zu verändern.
15. Als Produzent will ich BPM und Tonart bei Loops automatisch erkennen lassen, damit ich passend suchen kann.
16. Als Produzent will ich erkannte BPM und Tonart überschreiben können, damit Fehler korrigierbar sind.
17. Als Produzent will ich ein Kit anlegen und benennen.
18. Als Produzent will ich Samples einem Kit in einer Kategorie (Kick, Snare, Hi-Hat, 808, Loop ...) hinzufügen.
19. Als Produzent will ich eigene Kategorien ergänzen.
20. Als Produzent will ich dasselbe Sample in mehreren Kits mit unterschiedlichem Trim und Gain verwenden.
21. Als Produzent will ich Kit-Einträge per Klick und Tastatur antippen und sie sich überlagern lassen, wie bei einem Drumpad.
22. Als Produzent will ich ein Kit exportieren, damit ich es an andere weitergeben kann.
23. Als Produzent will ich das Export-Format wählen (WAV 16/24/32f, FLAC, Original behalten).
24. Als Produzent will ich optional auf -1 dBFS normalisieren.
25. Als Produzent will ich die Dateinamen per Vorlage mit Platzhaltern festlegen, global und pro Kit.
26. Als Produzent will ich, dass Namenskonflikte automatisch mit Zähler gelöst werden.
27. Als Produzent will ich, dass meine Originaldateien nie verändert werden.
28. Als Produzent will ich, dass umbenannte oder verschobene Dateien wiedererkannt werden und ihre Favoriten, Tags und Kit-Einträge behalten.
29. Als Produzent will ich fehlende Samples als "fehlend" sehen, statt dass Kits still kaputtgehen.
30. Als Produzent will ich einen Ordner aus der Library entfernen, ohne Dateien zu löschen.
31. Als Produzent will ich Samples und exportierte Kits per Drag & Drop in meine DAW ziehen.
32. Als Produzent will ich die App unter Windows und macOS nutzen.

## Implementation Decisions

- Tauri v2, Rust-Backend, Web-Frontend (Svelte oder Vanilla-TS); Wellenform, Trim und Playhead nur auf `<canvas>`. Das Backend liefert vorberechnete Peaks.
- Die Fachlogik liegt in einer Core-Crate ohne Tauri- und Audio-Geräte-Abhängigkeit; die Tauri-Commands sind dünne Aufrufer.
- **Sample** wird über den Pfad identifiziert; ein Inhalts-Hash dient nur zur Wiedererkennung fehlender Samples (ADR-0001). Zwei Kopien sind zwei Samples.
- SQLite per rusqlite im WAL-Modus, FTS5 für die Suche. Favoriten, eigene Tags, überschriebene BPM/Tonart, Kits, Kategorien, Trim und Gain liegen nur dort.
- Tags aus Dateien werden einmal per lofty gelesen und getrennt von eigenen Tags geführt; nie zurückgeschrieben.
- Decoding per symphonia (WAV, FLAC, MP3, OGG, AIFF), Ausgabe per cpal.
- Audio-Callback: keine Locks, keine Heap-Allokation oder -Freigabe; Kommunikation über rtrb, Freigabe über basedrop beziehungsweise einen Collector-Thread. Das Device wird nach kurzer Inaktivität freigegeben und bei Bedarf neu geöffnet.
- Vorhören ist monophon, in der Kit-Ansicht für One-Shots polyphon. Loops können im Loop-Modus laufen.
- BPM und Tonart per stratum-dsp im Hintergrund mit niedriger Priorität, nur für Loops und lange Samples; manuelle Werte haben Vorrang.
- Standardkategorien mit eigenen Ergänzungen; Kategorie, Trim und Gain gehören zum Kit-Eintrag.
- Export: Kategorie-Unterordner, WAV (hound, 16/24/32f), FLAC oder Original kopieren, wenn ungetrimmt und ohne Gain; Normalisierung optional auf -1 dBFS (Standard aus); Namensvorlage mit Platzhaltern (`{name}`, `{kategorie}`, `{nummer}`, `{bpm}`, `{tonart}`), bereinigt für Windows und macOS, Zähler bei Konflikten. MP3/OGG-Export nach dem MVP.
- Wird ein Ordner entfernt: Fundorte gelöscht, Samples in Kits oder Favoriten bleiben als fehlend, andere werden entfernt.
- DAW: nur Datei-Drag & Drop.

## Testing Decisions

- Gute Tests prüfen äußeres Verhalten, nicht Interna.
- **Seam 1, Core-API:** Tests gegen temporäre Ordner mit echten Mini-Audiodateien und einer echten SQLite-Datei: Scan, Suche, Umbenennen/Wiedererkennung, fehlende Samples, Kits, Export (Zieldateien zurücklesen), Originale byteweise unverändert.
- **Seam 2, Engine-Render:** Die vom Callback aufgerufene Render-Funktion wird mit einem Testpuffer getrieben: Wiedergabe, Abbruch, Polyphonie, Trim, Gain; ein Allokator-Wächter schlägt bei Allokation im Callback fehl.
- Nicht getestet: Tauri-Shell und Canvas-Zeichnung. Prior Art: keine, das Repo ist neu.

## Out of Scope

- VST3/CLAP-Plugin, Plugin-Hosting, MP3/OGG-Export, Cloud-Sync, Linux.

## Further Notes

Begriffe stehen in `CONTEXT.md`, die Entscheidung zur Sample-Identität in `docs/adr/0001-sample-identity-path-with-hash-relink.md`.
