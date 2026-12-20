# 02: Virtuelle Sample-Liste mit Streaming

**What to build:** Die Sample-Liste aus der Datenbank als `uniform_list` mit fester Zeilenhöhe, geladen in Häppchen im Hintergrund mit Generationszähler und Abbruch-Flag.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Nur sichtbare Zeilen werden gebaut; Zeile-0-Messaufruf bekommt eine Attrappe
- [ ] Laden läuft nie auf dem UI-Thread; Ergebnisse kommen in Häppchen (~500)
- [ ] Ein neuer Ladevorgang verwirft Ergebnisse der alten Generation
- [ ] Test: Häppchen einer alten Generation ändern die Liste nicht
