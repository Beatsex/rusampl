# 07: Ordnerbaum in der Seitenleiste

**What to build:** Unter „Kits" ein scrollbarer Baum aus Library-Ordnern und deren Unterordnern (aus den Pfaden in SQLite, ohne Migration). Ein gewählter Ordner filtert die Liste samt Unterordnern; Library-Ordner lassen sich entfernen (MVP-Story 30).

**Blocked by:** 02

**Status:** done

- [x] Library-Ordner erscheinen immer, Unterordner nur mit nicht fehlenden Samples; anfangs eingeklappt
- [x] Klick auf einen Ordner zeigt seine Samples samt Unterordnern, ein zweiter hebt die Auswahl auf
- [x] Suche, Tag, BPM, Tonart und Favoriten wirken im gewählten Ordner; „Alle Samples" hebt Ordner und Favoriten auf
- [x] „×" entfernt einen Library-Ordner nach Rückfrage; Dateien bleiben auf der Platte
- [x] Der Baum folgt Änderungen auf der Platte; verschwindet der gewählte Ordner, zeigt die Liste alle Samples
- [x] Test: `drums` trifft `drums/kicks/x.wav`, aber nicht `drums2/y.wav`
- [x] Test: eingeklappter Elternordner verbirgt auch aufgeklappte Enkel
- [ ] Unter Windows ansehen: Aussehen, Rückfrage-Dialog, lange Ordnernamen in der 190 px breiten Leiste

Nicht dabei: Tastatursteuerung im Baum, Sample-Anzahl je Ordner, gemerkter Klappzustand, Baum in der Tauri-Oberfläche, Drag & Drop in die DAW.
