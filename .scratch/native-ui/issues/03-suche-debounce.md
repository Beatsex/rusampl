# 03: Suche mit Debounce

**What to build:** Sucheingabe filtert die Liste über den Core, 100–150 ms nach dem letzten Tastendruck, ältere Abfragen werden abgebrochen.

**Blocked by:** 02

**Status:** ready-for-agent

- [ ] Abfrage startet erst nach der Debounce-Zeit
- [ ] Neuer Tastendruck bricht die laufende Abfrage ab
- [ ] UI bleibt bei schnellem Tippen flüssig
