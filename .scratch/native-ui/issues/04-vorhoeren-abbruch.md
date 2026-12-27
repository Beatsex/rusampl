# 04: Vorhören mit Abbruch

**What to build:** Klick oder Pfeiltaste spielt das Sample über die bestehende Engine; neue Auswahl bricht altes Dekodieren ab, nur die aktuelle Epoche wird angewendet.

**Blocked by:** 02

**Status:** done

- [x] Dekodieren im Hintergrund, nie auf dem UI-Thread
- [x] Schneller Auswahlwechsel spielt nur das zuletzt gewählte Sample
- [x] Test: Ergebnis einer alten Epoche wird verworfen

## Comments

2026-12-27: Liegt in `engine.rs`. Ergänzt: auch eine Auswahl während des letzten Pakets oder Resamplens verwirft das alte Ergebnis. Nicht am Gerät angehört.
