# 10: Kit-Export

**What to build:** Ein Kit wird als Ordner mit Kategorie-Unterordnern exportiert: Format wählbar (WAV 16/24/32f, FLAC, Original behalten), optional auf -1 dBFS normalisiert, Dateinamen per Vorlage.

**Blocked by:** 09

**Status:** done

- [x] Export-Test liest die Zieldateien zurück und prüft Struktur, Trim, Gain und Format
- [x] Original behalten kopiert nur ungetrimmte Samples ohne Gain, sonst wird gerendert
- [x] Namensvorlage global und pro Kit, bereinigt für Windows und macOS, Zähler bei Konflikten
- [x] Normalisierung ohne Clipping
- [x] Originale bleiben byteweise unverändert
