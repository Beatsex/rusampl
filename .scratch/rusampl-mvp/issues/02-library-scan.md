# 02: Library-Scan

**What to build:** Ein Ordner wird rekursiv gescannt; Samples erscheinen mit Pfad, Dauer, Samplerate und gelesenen Tags in der Library und sind per Volltext findbar.

**Blocked by:** 01

**Status:** resolved

- [x] Scan eines Testordners indexiert alle Audioformate (WAV, FLAC, MP3, OGG, AIFF)
- [x] Nicht-Audio-Dateien werden übersprungen, defekte Dateien brechen den Scan nicht ab
- [x] Volltextsuche findet nach Name, Pfad und Tags
- [x] Originaldateien bleiben byteweise unverändert
