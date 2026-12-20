# 10: Kit-Export

**What to build:** Ein Kit wird als Ordner mit Kategorie-Unterordnern exportiert: Format wählbar (WAV 16/24/32f, FLAC, Original behalten), optional auf -1 dBFS normalisiert, Dateinamen per Vorlage.

**Blocked by:** 09

**Status:** ready-for-agent

- [ ] Export-Test liest die Zieldateien zurück und prüft Struktur, Trim, Gain und Format
- [ ] Original behalten kopiert nur ungetrimmte Samples ohne Gain, sonst wird gerendert
- [ ] Namensvorlage global und pro Kit, bereinigt für Windows und macOS, Zähler bei Konflikten
- [ ] Normalisierung ohne Clipping
- [ ] Originale bleiben byteweise unverändert
