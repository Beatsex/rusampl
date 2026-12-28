# 05: Wellenform-Cache

**What to build:** Wellenform des gewählten Samples mit sofortigem Platzhalter, Berechnung im Hintergrund, Cache nach Sample-ID + mtime mit LRU und Byte-Budget.

**Blocked by:** 04

**Status:** done

- [x] Platzhalter erscheint sofort
- [x] Geänderte Datei (mtime) erzeugt neue Wellenform
- [x] Cache bleibt unter dem Byte-Budget (Test)

## Comments

2026-12-27: Platzhalter-Linie, Budget 8 MB, Wellenform der Auswahl wird nach dem Neuladen der Überwachung aktualisiert. Nicht am Bildschirm geprüft.
