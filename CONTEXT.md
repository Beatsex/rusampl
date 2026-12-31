# rusampl

Desktop-App (Windows und macOS) zum Finden, Vorhören und Weitergeben von Samples: Die Library indexiert lokale Sample-Ordner, Kits sammeln Samples zum Teilen.

## Language

**Sample**:
Eine Audiodatei der Library, identifiziert durch ihren Pfad. Taucht eine neue Datei mit demselben Inhalts-Hash wie ein fehlendes Sample auf, übernimmt sie dessen Favoriten, Tags und Kit-Einträge (Wiedererkennung).
_Avoid_: Datei, Asset, Sound

**Library-Ordner**:
Ein Ordner, den der Nutzer in die Library aufgenommen hat; alle Audiodateien darunter sind Samples. Ihn zu entfernen lässt die Dateien auf der Platte.
_Avoid_: Wurzel, Quelle, Watch-Ordner

**Kit**:
Eine benannte Sammlung von Samples, nach Kategorien sortiert, zum Weitergeben an andere. Gilt für Drums ebenso wie One-Shots von Instrumenten, FX oder Vocals. Ein exportierter Kit ist ein Ordner mit je einem Unterordner pro Kategorie. Ein optionales Cover-Bild liegt im Export als `cover.<Endung>` daneben.
_Avoid_: Soundkit, Drum-Kit, Pack

**Kit-Eintrag**:
Die Zuordnung eines Samples zu einem Kit, mit Kategorie, Trim und Gain. Dasselbe Sample kann in mehreren Kits stehen, jeweils mit eigenen Werten.
_Avoid_: Pad, Slot

**Kit-Datei**:
Eine Datei im Kit, die kein Sample ist (MIDI, Preset, Template). Wird beim Export unverändert kopiert.
_Avoid_: Anhang, Extra

**Fehlend**:
Zustand eines Samples, dessen Pfad nicht mehr existiert. Seine Favoriten, Tags und Kit-Einträge bleiben erhalten, bis es wiedererkannt oder entfernt wird.
_Avoid_: Gelöscht, verwaist

**Kategorie**:
Eine Gruppe innerhalb eines Kits (Kick, Snare, Hi-Hat, 808, Loop ...); wird im Export zum Unterordner.
_Avoid_: Gruppe, Typ, Ordner

**Ausschnitt**:
Der zwischen Anfang und Ende markierte Teil eines Samples. In die DAW gezogen wird er als neue WAV-Datei; das Sample bleibt unverändert.
_Avoid_: Region, Slice

**Doppelte**:
Samples, deren Dateien denselben Inhalt haben.
_Avoid_: Duplikate, Kopien

**Ähnliche**:
Die Library nach Klangnähe zu einem Sample sortiert.
_Avoid_: Empfehlungen
