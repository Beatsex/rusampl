# Klingt ähnlich

Status: ready-for-agent

Von der gewählten Datei aus zeigt die Liste die Library nach Klangnähe sortiert (Vorbild samplz, eigener Code).

- Merkmale je Sample im Kern: Klangfarbe (MFCC), Helligkeit, Rauschanteil, Anschlag, Länge; aus den ersten 10 s,
  lautstärkeunabhängig. Berechnung im Hintergrund, geänderte Dateien neu.
- Liste: Bezugssample zuerst, dann nach Abstand. Suche und Filter wirken weiter.
- Kein KI-Modell, keine Regler zur Gewichtung.
- Seam für Tests: `analysis::analyze_next` und `scan::list_batched` mit `View::Similar`.
