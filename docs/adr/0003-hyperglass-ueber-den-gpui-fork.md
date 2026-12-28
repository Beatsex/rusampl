# GPUI-Fork von rustyfiles für echtes Glas

Ändert ADR 0002 in einem Punkt: `crates/app` baut nicht mehr mit dem offiziellen GPUI, sondern mit dem Fork `gelenmedya/rf-gpui` (auf einen Commit festgenagelt, Apache-2.0), gepatcht in der Workspace-`Cargo.toml`. Dazu kommt unter Windows `rf-glass` aus `gelenmedya/rustyfiles` (MIT). Grund: Das gewünschte Glas bricht und mattiert den Bildschirm hinter dem Fenster. rf-glass zeichnet dafür eine zweite Ebene hinter die Oberfläche, und das offizielle GPUI 0.3.0 belegt genau diese Ebene selbst.

Folgen: GPUI-Updates hängen am Fork. Das Glas gibt es nur unter Windows; sonst bleibt die Oberfläche deckend. Gebrochen wird nur, was hinter dem Fenster liegt, nicht der Inhalt der App. Wo Windows die Aufnahme ohne Rahmen nicht erlaubt (vor Windows 11 24H2), blendet rf-glass das Fenster aus Screenshots, Aufnahmen und Bildschirmfreigaben aus.
