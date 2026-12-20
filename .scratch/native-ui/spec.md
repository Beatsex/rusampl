# Native Oberfläche (GPUI)

Siehe docs/adr/0002-native-ui-mit-gpui.md.

Neues Crate `crates/app` (GPUI, offizielle Version), nutzt `rusampl-core`. Tauri (`src-tauri/`, `ui/`) bleibt bis zur Gleichwertigkeit.

## Geschwindigkeits-Regeln (aus rustyfiles übernommen)

1. Nie auf dem UI-Thread blockieren: SQLite und Dekodieren nur im Hintergrund-Executor.
2. Ergebnisse in Häppchen (~500) mit Generationszähler und Abbruch-Flag; alte Generationen werden verworfen.
3. Virtuelle Liste (`uniform_list`) mit fester Zeilenhöhe; Zeile-0-Messaufruf bekommt eine Attrappe.
4. Wellenform-Cache: Platzhalter sofort, Bild im Hintergrund, Schlüssel Sample-ID + mtime, LRU mit Byte-Budget.
5. Debounce 100–150 ms auf der Sucheingabe.
6. Vorhören: neue Auswahl setzt das alte Abbruch-Flag; nur die aktuelle Epoche wird angewendet.
7. Release-Profil: lto thin, codegen-units 4, panic abort, strip; dazu ein `fast`-Profil.
8. Tastatursteuerung über Aktionen und `key_context`.

## Später

Befehlspalette, Drag & Drop in die DAW, Fensterhintergrund Solid/Acryl/Mica.
