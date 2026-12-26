use crate::scan::{index_file, index_tree, is_audio, ScanReport};
use notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_mini::{new_debouncer, Debouncer};
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf, MAIN_SEPARATOR};
use std::time::Duration;

fn trim_sep(s: &str) -> &str {
    s.trim_end_matches(['/', '\\'])
}

/// Übernimmt geänderte Pfade in den Index, ohne Voll-Rescan.
/// Erst verschwundene Pfade (-> fehlend), dann vorhandene: so findet eine Umbenennung
/// ihr fehlendes Sample per Hash wieder.
pub fn apply_changes(conn: &mut Connection, paths: &[PathBuf]) -> rusqlite::Result<()> {
    let sep = MAIN_SEPARATOR.to_string();
    // Nur Pfade unter registrierten Library-Ordnern (nach `remove_folder` kommen noch Events).
    let mut tracked = Vec::new();
    for p in paths {
        let s = p.to_string_lossy();
        let s = trim_sep(&s);
        if conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM library_folder WHERE ?1 = rtrim(path, '\\/')
               OR substr(?1, 1, length(rtrim(path, '\\/')) + 1) = rtrim(path, '\\/') || ?2)",
            params![s, sep],
            |r| r.get::<_, bool>(0),
        )? {
            tracked.push(p);
        }
    }
    let (present, gone): (Vec<_>, Vec<_>) = tracked.into_iter().partition(|p| p.exists());
    for p in gone {
        // Datei oder ganzer Ordner (Präfix mit Trenner).
        let s = p.to_string_lossy();
        conn.execute(
            "UPDATE sample SET missing = 1
             WHERE path = ?1 OR substr(path, 1, length(?1) + 1) = ?1 || ?2",
            params![trim_sep(&s), sep],
        )?;
    }
    for p in present {
        if p.is_dir() {
            index_tree(conn, p, &mut ScanReport::default())?;
        } else if is_audio(p) {
            index_file(conn, p)?;
        }
    }
    Ok(())
}

/// Entfernt einen Ordner aus der Library. Samples in Kits, Favoriten oder mit eigenen Tags bleiben (fehlend),
/// alle anderen werden gelöscht; Dateien auf der Platte werden nicht angefasst.
pub fn remove_folder(conn: &mut Connection, root: &Path) -> rusqlite::Result<()> {
    let root_cow = root.to_string_lossy();
    let root_s = trim_sep(&root_cow).to_string();
    let sep = MAIN_SEPARATOR.to_string();
    // Samples, die auch unter einem weiter registrierten (Kind-)Ordner liegen, bleiben unberührt.
    let under = "substr(sample.path, 1, length(?1) + 1) = ?1 || ?2 AND NOT EXISTS (SELECT 1 FROM library_folder f
        WHERE substr(sample.path, 1, length(rtrim(f.path, '\\/')) + 1) = rtrim(f.path, '\\/') || ?2)";
    let tx = conn.transaction()?;
    // Zuerst abmelden, damit die Prüfung oben nur die verbleibenden Ordner sieht.
    tx.execute("DELETE FROM library_folder WHERE rtrim(path, '\\/') = ?1", [&root_s])?;
    tx.execute(
        &format!(
            "DELETE FROM sample_fts WHERE rowid IN (SELECT id FROM sample WHERE {under}
               AND id NOT IN (SELECT sample_id FROM favorite UNION SELECT sample_id FROM tag UNION SELECT sample_id FROM kit_entry))"
        ),
        params![root_s, sep],
    )?;
    tx.execute(
        &format!(
            "DELETE FROM sample WHERE {under}
               AND id NOT IN (SELECT sample_id FROM favorite UNION SELECT sample_id FROM tag UNION SELECT sample_id FROM kit_entry)"
        ),
        params![root_s, sep],
    )?;
    tx.execute(
        &format!("UPDATE sample SET missing = 1 WHERE {under}"),
        params![root_s, sep],
    )?;
    tx.commit()
}

/// Beobachtet `roots` und hält die Datenbank in `db_path` aktuell. Events werden 500 ms
/// gesammelt; `on_change` läuft nach jedem übernommenen Stapel. Drop beendet die Überwachung.
pub fn watch(
    db_path: &Path,
    roots: &[PathBuf],
    on_change: impl Fn() + Send + 'static,
) -> Result<Debouncer<RecommendedWatcher>, Box<dyn std::error::Error>> {
    let mut conn = crate::db::open(db_path)?;
    let mut debouncer = new_debouncer(Duration::from_millis(500), move |res: notify_debouncer_mini::DebounceEventResult| {
        let Ok(events) = res else { return };
        let paths: Vec<PathBuf> = events.into_iter().map(|e| e.path).collect();
        match apply_changes(&mut conn, &paths) {
            Ok(()) => on_change(),
            Err(e) => eprintln!("rusampl: Watcher-Fehler, Stapel verworfen: {e}"),
        }
    })?;
    // Ein fehlender Ordner (z. B. abgezogenes Laufwerk) darf die übrigen nicht mitreißen.
    for r in roots {
        if let Err(e) = debouncer.watcher().watch(r, RecursiveMode::Recursive) {
            eprintln!("rusampl: {} wird nicht überwacht: {e}", r.display());
        }
    }
    Ok(debouncer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, scan::scan_folder, testutil::{temp_dir, write_wav}};
    use std::time::Instant;

    fn count(conn: &Connection, sql: &str) -> i64 {
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn rename_keeps_identity_and_references() {
        let dir = temp_dir();
        let old = dir.path().join("kick.wav");
        write_wav(&old, 44100, 4410);
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        let id = count(&conn, "SELECT id FROM sample");
        conn.execute("INSERT INTO favorite(sample_id) VALUES (?1)", [id]).unwrap();
        conn.execute("INSERT INTO kit_entry(sample_id) VALUES (?1)", [id]).unwrap();

        let new = dir.path().join("renamed.wav");
        std::fs::rename(&old, &new).unwrap();
        // Reihenfolge der Events darf keine Rolle spielen
        apply_changes(&mut conn, &[new.clone(), old]).unwrap();

        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample"), 1);
        assert_eq!(count(&conn, "SELECT id FROM sample WHERE missing = 0"), id);
        let p: String = conn.query_row("SELECT path FROM sample", [], |r| r.get(0)).unwrap();
        assert_eq!(p, new.to_string_lossy());
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM favorite WHERE sample_id = 1"), 1);
        assert_eq!(crate::scan::search(&conn, "renamed").unwrap().len(), 1);
    }

    #[test]
    fn deleted_file_is_marked_missing_and_new_file_is_indexed() {
        let dir = temp_dir();
        let a = dir.path().join("a.wav");
        write_wav(&a, 44100, 4410);
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();

        std::fs::remove_file(&a).unwrap();
        let b = dir.path().join("b.wav");
        write_wav(&b, 22050, 2205);
        apply_changes(&mut conn, &[a, b]).unwrap();

        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample WHERE missing = 1"), 1);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample WHERE missing = 0"), 1);
    }

    #[test]
    fn moved_folder_relinks_all_samples() {
        let dir = temp_dir();
        let old = dir.path().join("pack");
        std::fs::create_dir(&old).unwrap();
        write_wav(&old.join("x.wav"), 44100, 4410);
        write_wav(&old.join("y.wav"), 44100, 8820);
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();

        let new = dir.path().join("pack2");
        std::fs::rename(&old, &new).unwrap();
        apply_changes(&mut conn, &[old, new]).unwrap();

        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample"), 2);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample WHERE missing = 1"), 0);
    }

    #[test]
    fn remove_folder_keeps_referenced_samples_as_missing_and_leaves_files() {
        let dir = temp_dir();
        for n in ["fav", "kit", "plain"] {
            write_wav(&dir.path().join(format!("{n}.wav")), 44100, 4410 + n.len() as u32);
        }
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        let id = |n: &str| count(&conn, &format!("SELECT id FROM sample WHERE path LIKE '%{n}.wav'"));
        let (fav, kit) = (id("fav"), id("kit"));
        conn.execute("INSERT INTO favorite(sample_id) VALUES (?1)", [fav]).unwrap();
        conn.execute("INSERT INTO kit_entry(sample_id) VALUES (?1)", [kit]).unwrap();

        remove_folder(&mut conn, dir.path()).unwrap();

        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample WHERE missing = 1"), 2);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample"), 2);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM library_folder"), 0);
        assert!(crate::scan::search(&conn, "plain").unwrap().is_empty());
        assert!(dir.path().join("plain.wav").exists());
    }

    #[test]
    fn duplicates_relink_by_file_name_and_trailing_separator_is_ok() {
        let dir = temp_dir();
        let old = dir.path().join("pack");
        std::fs::create_dir(&old).unwrap();
        write_wav(&old.join("a.wav"), 44100, 4410);
        write_wav(&old.join("b.wav"), 44100, 4410); // identischer Inhalt
        let mut conn = db::open_in_memory().unwrap();
        // Wurzel mit abschließendem Trenner, wie aus einem Ordnerdialog
        scan_folder(&mut conn, Path::new(&format!("{}{}", dir.path().display(), MAIN_SEPARATOR))).unwrap();
        let id_b = count(&conn, "SELECT id FROM sample WHERE path LIKE '%b.wav'");

        let new = dir.path().join("pack2");
        std::fs::rename(&old, &new).unwrap();
        apply_changes(&mut conn, &[old, new.clone()]).unwrap();

        let p: String = conn.query_row("SELECT path FROM sample WHERE id = ?1", [id_b], |r| r.get(0)).unwrap();
        assert_eq!(p, new.join("b.wav").to_string_lossy());
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample WHERE missing = 1"), 0);
    }

    #[test]
    fn remove_parent_folder_keeps_samples_of_registered_child() {
        let dir = temp_dir();
        let child = dir.path().join("child");
        std::fs::create_dir(&child).unwrap();
        write_wav(&dir.path().join("top.wav"), 44100, 4410);
        write_wav(&child.join("kid.wav"), 44100, 8820);
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        scan_folder(&mut conn, &child).unwrap();

        remove_folder(&mut conn, dir.path()).unwrap();

        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample"), 1);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample WHERE missing = 1"), 0);
    }

    #[test]
    fn rescan_marks_offline_deleted_missing_and_skips_unchanged() {
        let dir = temp_dir();
        let a = dir.path().join("a.wav");
        write_wav(&a, 44100, 4410);
        write_wav(&dir.path().join("b.wav"), 44100, 8820);
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        // Unveränderte Datei wird nicht erneut gelesen: ein manipulierter Hash bleibt stehen.
        conn.execute("UPDATE sample SET hash = 'x' WHERE path LIKE '%b.wav'", []).unwrap();

        std::fs::remove_file(&a).unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();

        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample WHERE missing = 1 AND path LIKE '%a.wav'"), 1);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample WHERE hash = 'x'"), 1);
        let hits = crate::scan::search(&conn, "a").unwrap();
        assert!(hits.iter().any(|(p, missing)| p.ends_with("a.wav") && *missing));
    }

    #[test]
    fn events_after_remove_folder_are_ignored() {
        let dir = temp_dir();
        write_wav(&dir.path().join("a.wav"), 44100, 4410);
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        remove_folder(&mut conn, dir.path()).unwrap();

        let b = dir.path().join("b.wav");
        write_wav(&b, 22050, 2205);
        apply_changes(&mut conn, &[b]).unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample"), 0);
    }

    #[test]
    fn a_vanished_library_folder_does_not_stop_watching_the_others() {
        let dir = temp_dir();
        let db_dir = temp_dir();
        let db_path = db_dir.path().join("lib.db");
        let mut conn = db::open(&db_path).unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();

        let _w = watch(&db_path, &[db_dir.path().join("weg"), dir.path().to_path_buf()], || {}).unwrap();
        write_wav(&dir.path().join("live.wav"), 44100, 4410);

        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end && count(&conn, "SELECT COUNT(*) FROM sample") == 0 {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample"), 1);
    }

    #[test]
    fn watcher_picks_up_new_file_without_rescan() {
        let dir = temp_dir();
        let db_dir = temp_dir();
        let db_path = db_dir.path().join("lib.db");
        let mut conn = db::open(&db_path).unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();

        let _w = watch(&db_path, &[dir.path().to_path_buf()], || {}).unwrap();
        write_wav(&dir.path().join("live.wav"), 44100, 4410);

        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end && count(&conn, "SELECT COUNT(*) FROM sample") == 0 {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sample"), 1);
    }
}
