# 03: Live-Überwachung

**What to build:** Änderungen im Dateisystem werden live übernommen: neue, umbenannte, verschobene und gelöschte Dateien; fehlende Samples werden markiert und per Hash wiedererkannt; Ordner lassen sich entfernen.

**Blocked by:** 02

**Status:** resolved

- [x] Neue Datei erscheint ohne Neustart
- [x] Umbenannte Datei mit gleichem Hash übernimmt Favoriten, Tags und Kit-Einträge des fehlenden Samples (ADR-0001)
- [x] Gelöschte Datei wird als fehlend markiert
- [x] Ordner entfernen: Samples in Kits oder Favoriten bleiben fehlend, andere werden entfernt, Dateien bleiben auf der Platte
- [x] Events werden entprellt, kein Voll-Rescan pro Event
