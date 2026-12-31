//! BPM und Tonart: Erkennung per stratum-dsp im Hintergrund, manuelle Werte haben Vorrang.
use rusqlite::{params, Connection, OptionalExtension};
use std::path::PathBuf;
use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
use std::thread::JoinHandle;
use std::time::Duration;

/// Kürzere Samples gelten als One-Shots und werden nicht analysiert.
// shortcut: feste Grenze, bei Bedarf einstellbar machen.
pub const MIN_ANALYZE_MS: i64 = 4000;
const RATE: u32 = 44100;

/// Analysiert das nächste offene Sample. `Ok(false)`: nichts mehr zu tun.
/// Defekte Dateien und Fehlschläge werden als erledigt markiert, damit sie nicht endlos wiederkehren.
pub fn analyze_next(conn: &Connection) -> rusqlite::Result<bool> {
    // Erst die Klang-Merkmale (schnell, sonst bliebe „Ähnliche“ lange leer), dann BPM und Tonart.
    Ok(features_next(conn)? || bpm_and_key_next(conn)?)
}

fn features_next(conn: &Connection) -> rusqlite::Result<bool> {
    let next: Option<(i64, String, Option<i64>, Option<i64>)> = conn
        .query_row(
            "SELECT id, path, size, mtime FROM sample WHERE missing = 0 AND id NOT IN (SELECT sample_id FROM feature) ORDER BY id LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((id, path, size, mtime)) = next else { return Ok(false) };
    let data: Vec<u8> = crate::similar::features(std::path::Path::new(&path)).iter().flat_map(|v| v.to_le_bytes()).collect();
    // Nur, wenn die Datei während des Rechnens dieselbe blieb; sonst beim nächsten Mal neu.
    conn.execute(
        "INSERT OR REPLACE INTO feature(sample_id, data) SELECT id, ?2 FROM sample WHERE id = ?1 AND size IS ?3 AND mtime IS ?4",
        params![id, data, size, mtime],
    )?;
    Ok(true)
}

fn bpm_and_key_next(conn: &Connection) -> rusqlite::Result<bool> {
    let next: Option<(i64, String)> = conn
        .query_row(
            "SELECT id, path FROM sample WHERE analyzed = 0 AND missing = 0 AND duration_ms >= ?1 ORDER BY id LIMIT 1",
            [MIN_ANALYZE_MS],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((id, path)) = next else { return Ok(false) };

    let result = crate::engine::load(std::path::Path::new(&path), RATE).ok().and_then(|stereo| {
        let mono: Vec<f32> = stereo.chunks_exact(2).map(|f| (f[0] + f[1]) * 0.5).collect();
        stratum_dsp::analyze_audio(&mono, RATE, &stratum_dsp::AnalysisConfig::default()).ok()
    });
    let (bpm, key) = result.map_or((None, None), |r| {
        ((r.bpm > 0.0).then(|| (r.bpm as f64 * 10.0).round() / 10.0), r.key.map(|k| k.name()))
    });
    // Manuelle Werte bleiben unangetastet.
    conn.execute(
        "UPDATE sample SET analyzed = 1,
             bpm = CASE WHEN bpm_manual = 1 THEN bpm ELSE ?2 END,
             key = CASE WHEN key_manual = 1 THEN key ELSE ?3 END
         WHERE id = ?1",
        params![id, bpm, key],
    )?;
    Ok(true)
}

/// Startet die Erkennung in einem eigenen Thread mit niedriger Priorität; `stop` beendet ihn.
/// Er nutzt eine eigene Verbindung, blockiert also weder UI noch Audio.
pub fn spawn(db_path: PathBuf, stop: Arc<AtomicBool>) -> JoinHandle<()> {
    std::thread::spawn(move || {
        // Fehlschlag (z. B. fehlende Rechte) ist unkritisch: die Erkennung läuft dann mit Normalpriorität.
        let _ = thread_priority::set_current_thread_priority(thread_priority::ThreadPriority::Min);
        let Ok(conn) = crate::db::open(&db_path) else { return };
        while !stop.load(Ordering::Relaxed) {
            // shortcut: Polling im Sekundentakt, bei Bedarf per Kanal wecken.
            match analyze_next(&conn) {
                Ok(true) => {}
                _ => std::thread::sleep(Duration::from_secs(1)),
            }
        }
    })
}

/// Setzt den BPM-Wert von Hand (Vorrang vor der Erkennung); `None` hebt ihn auf und erkennt neu.
/// Werte außerhalb von 1..=999 werden ignoriert.
pub fn set_bpm(conn: &Connection, path: &str, bpm: Option<f64>) -> rusqlite::Result<()> {
    match bpm {
        Some(v) if v.is_finite() && (1.0..=999.0).contains(&v) => conn.execute(
            "UPDATE sample SET bpm = ?2, bpm_manual = 1 WHERE path = ?1",
            params![path, v],
        )?,
        Some(_) => 0,
        None => conn.execute("UPDATE sample SET bpm = NULL, bpm_manual = 0, analyzed = 0 WHERE path = ?1", [path])?,
    };
    Ok(())
}

/// Setzt die Tonart von Hand, z. B. "Am" oder "F#"; leer oder `None` hebt sie auf und erkennt neu.
pub fn set_key(conn: &Connection, path: &str, key: Option<&str>) -> rusqlite::Result<()> {
    match key.map(str::trim).filter(|k| !k.is_empty() && !k.chars().any(char::is_control)) {
        Some(k) => conn.execute("UPDATE sample SET key = ?2, key_manual = 1 WHERE path = ?1", params![path, k])?,
        None => conn.execute("UPDATE sample SET key = NULL, key_manual = 0, analyzed = 0 WHERE path = ?1", [path])?,
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, scan::{list, list_filtered, scan_folder}, testutil::{temp_dir, write_wav}};
    use std::path::Path;

    /// 120-BPM-Klickspur mit A-Dur-Akkord darunter, `secs` Sekunden lang.
    fn write_loop(path: &Path, secs: u32) {
        let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..RATE * secs {
            let t = i as f32 / RATE as f32;
            let beat_pos = (t * 2.0).fract() / 2.0; // 120 BPM: Schlag alle 0,5 s
            let click = if beat_pos < 0.02 { (-beat_pos * 300.0).exp() * (t * 3000.0).sin() } else { 0.0 };
            let chord: f32 = [220.0f32, 277.18, 329.63].iter().map(|f| (t * f * std::f32::consts::TAU).sin()).sum();
            w.write_sample(((click * 0.6 + chord * 0.1) * i16::MAX as f32) as i16).unwrap();
        }
        w.finalize().unwrap();
    }

    fn setup() -> (tempfile::TempDir, Connection, String, String) {
        let dir = temp_dir();
        let (lp, shot) = (dir.path().join("loop.wav"), dir.path().join("kick.wav"));
        write_loop(&lp, 12);
        write_wav(&shot, RATE, 4410);
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        (dir, conn, lp.to_string_lossy().into(), shot.to_string_lossy().into())
    }

    #[test]
    fn detects_loop_and_skips_one_shots() {
        let (_d, conn, lp, shot) = setup();
        // BPM/Tonart nur für den Loop, Klang-Merkmale für beide, dann ist Schluss.
        assert_eq!((0..10).take_while(|_| analyze_next(&conn).unwrap()).count(), 3);
        let all = list(&conn, "", false, "").unwrap();
        let (l, s) = (all.iter().find(|e| e.path == lp).unwrap(), all.iter().find(|e| e.path == shot).unwrap());
        let bpm = l.bpm.expect("BPM erkannt");
        assert!((bpm - 120.0).abs() < 4.0 || (bpm - 60.0).abs() < 2.0 || (bpm - 240.0).abs() < 8.0, "bpm = {bpm}");
        assert!(l.key.is_some() && !l.bpm_manual && !l.key_manual);
        assert!(s.bpm.is_none() && s.key.is_none());
    }

    #[test]
    fn manual_values_win_and_survive_detection() {
        let (_d, conn, lp, _) = setup();
        set_bpm(&conn, &lp, Some(93.5)).unwrap();
        set_key(&conn, &lp, Some(" Dm ")).unwrap();
        set_bpm(&conn, &lp, Some(f64::NAN)).unwrap(); // ungültig, ignoriert
        while analyze_next(&conn).unwrap() {}
        let e = &list(&conn, "loop", false, "").unwrap()[0];
        assert_eq!((e.bpm, e.key.as_deref(), e.bpm_manual, e.key_manual), (Some(93.5), Some("Dm"), true, true));

        // Aufheben: Wert weg, wird neu erkannt.
        set_bpm(&conn, &lp, None).unwrap();
        set_key(&conn, &lp, None).unwrap();
        while analyze_next(&conn).unwrap() {}
        let e = &list(&conn, "loop", false, "").unwrap()[0];
        assert!(!e.bpm_manual && !e.key_manual && e.key.as_deref() != Some("Dm"));
    }

    #[test]
    fn filters_by_bpm_range_and_key() {
        let (_d, conn, lp, shot) = setup();
        set_bpm(&conn, &lp, Some(128.0)).unwrap();
        set_key(&conn, &lp, Some("Am")).unwrap();
        set_bpm(&conn, &shot, Some(90.0)).unwrap();
        let f = |bpm, key| list_filtered(&conn, "", false, "", bpm, key).unwrap().len();
        assert_eq!(f(Some((120.0, 130.0)), ""), 1);
        assert_eq!(f(Some((80.0, 130.0)), ""), 2);
        assert_eq!(f(Some((130.0, 140.0)), ""), 0);
        assert_eq!(f(None, "am"), 1);
        assert_eq!(f(Some((80.0, 100.0)), "Am"), 0);
        assert_eq!(f(None, ""), 2);
    }

    #[test]
    fn background_thread_analyzes_and_stops() {
        let dir = temp_dir();
        write_loop(&dir.path().join("loop.wav"), 12);
        let db = dir.path().join("lib.db");
        scan_folder(&mut crate::db::open(&db).unwrap(), dir.path()).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let h = spawn(db.clone(), stop.clone());
        let conn = crate::db::open(&db).unwrap();
        let done = (0..300).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            conn.query_row("SELECT analyzed FROM sample", [], |r| r.get::<_, bool>(0)).unwrap()
        });
        stop.store(true, Ordering::Relaxed);
        h.join().unwrap();
        assert!(done);
    }
}
