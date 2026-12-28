# 03: Suche mit Debounce

**What to build:** Sucheingabe filtert die Liste über den Core, 100–150 ms nach dem letzten Tastendruck, ältere Abfragen werden abgebrochen.

**Blocked by:** 02

**Status:** ready-for-human

- [x] Abfrage startet erst nach der Debounce-Zeit
- [x] Neuer Tastendruck bricht die laufende Abfrage ab
- [ ] UI bleibt bei schnellem Tippen flüssig

## Comments

2026-12-27: Im Code geprüft (`Root::load`, `list_batched` mit Abbruch-Flag). Offen: Flüssigkeit beim schnellen Tippen am Gerät prüfen.
