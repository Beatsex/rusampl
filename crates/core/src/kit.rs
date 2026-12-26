//! Kits: benannte Sammlungen von Kit-Einträgen (Sample + Kategorie + Trim + Gain). Alles liegt nur in SQLite.
use rusqlite::{params, Connection, Error};

#[derive(Debug, PartialEq)]
pub struct KitEntry {
    pub id: i64,
    pub path: String,
    pub missing: bool,
    pub category: String,
    pub start: f32,
    pub end: f32,
    /// Linear, wie `engine::Trim::gain`.
    pub gain: f32,
}

fn clean(s: &str) -> Result<&str, Error> {
    let s = s.trim();
    if s.is_empty() || s.chars().any(char::is_control) {
        return Err(Error::InvalidParameterName(format!("ungültiger Name: {s:?}")));
    }
    Ok(s)
}

pub fn create_kit(conn: &Connection, name: &str) -> rusqlite::Result<i64> {
    conn.query_row("INSERT INTO kit(name) VALUES (?1) RETURNING id", [clean(name)?], |r| r.get(0))
}

pub fn rename_kit(conn: &Connection, kit: i64, name: &str) -> rusqlite::Result<()> {
    match conn.execute("UPDATE kit SET name = ?1 WHERE id = ?2", params![clean(name)?, kit])? {
        0 => Err(Error::QueryReturnedNoRows),
        _ => Ok(()),
    }
}

pub fn kits(conn: &Connection) -> rusqlite::Result<Vec<(i64, String)>> {
    conn.prepare("SELECT id, name FROM kit ORDER BY id")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
}

pub const COVER_EXT: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// Cover-Bild setzen; `None` entfernt es.
pub fn set_cover(conn: &Connection, kit: i64, path: Option<&str>) -> rusqlite::Result<()> {
    let is_image = |p: &str| {
        let ext = std::path::Path::new(p).extension().and_then(|x| x.to_str());
        ext.is_some_and(|x| COVER_EXT.iter().any(|c| x.eq_ignore_ascii_case(c)))
    };
    if let Some(p) = path.filter(|p| !is_image(p)) {
        return Err(Error::InvalidParameterName(format!("kein Bild (PNG, JPG, WebP): {p}")));
    }
    match conn.execute("UPDATE kit SET cover = ?1 WHERE id = ?2", params![path, kit])? {
        0 => Err(Error::QueryReturnedNoRows),
        _ => Ok(()),
    }
}

pub fn cover(conn: &Connection, kit: i64) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT cover FROM kit WHERE id = ?1", [kit], |r| r.get(0))
}

/// Standardliste zuerst, danach eigene in Anlegereihenfolge.
pub fn categories(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    conn.prepare("SELECT name FROM category ORDER BY id")?.query_map([], |r| r.get(0))?.collect()
}

/// Eigene Kategorie; Groß/Kleinschreibung zählt nicht, Doppelte werden ignoriert.
pub fn add_category(conn: &Connection, name: &str) -> rusqlite::Result<()> {
    conn.execute("INSERT OR IGNORE INTO category(name) VALUES (?1)", [clean(name)?])?;
    Ok(())
}

/// Fügt das Sample mit ungetrimmtem Ausschnitt und Gain 1 hinzu; die Kategorie muss existieren.
/// Dasselbe Sample darf mehrfach und in mehreren Kits stehen.
pub fn add_entry(conn: &Connection, kit: i64, path: &str, category: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        "INSERT INTO kit_entry(kit_id, sample_id, category)
         SELECT ?1, (SELECT id FROM sample WHERE path = ?2), name FROM category WHERE name = ?3
         RETURNING id",
        params![kit, path, category],
        |r| r.get(0),
    )
}

/// Ändert Kategorie, Trim und Gain eines Eintrags; Trim wird auf 0..=1 und start <= end gebracht.
pub fn set_entry(conn: &Connection, entry: i64, category: &str, start: f32, end: f32, gain: f32) -> rusqlite::Result<()> {
    let start = start.clamp(0.0, 1.0);
    let end = end.clamp(start, 1.0);
    let gain = if gain.is_finite() { gain.max(0.0) } else { 1.0 };
    let n = conn.execute(
        "UPDATE kit_entry SET category = (SELECT name FROM category WHERE name = ?2), trim_start = ?3, trim_end = ?4, gain = ?5
         WHERE id = ?1",
        params![entry, category, start, end, gain],
    )?;
    if n == 0 { Err(Error::QueryReturnedNoRows) } else { Ok(()) }
}

pub fn remove_entry(conn: &Connection, entry: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM kit_entry WHERE id = ?1", [entry])?;
    Ok(())
}

/// Fehlende Samples bleiben als Einträge erhalten und sind markiert.
pub fn entries(conn: &Connection, kit: i64) -> rusqlite::Result<Vec<KitEntry>> {
    conn.prepare(
        "SELECT e.id, s.path, s.missing, e.category, e.trim_start, e.trim_end, e.gain
         FROM kit_entry e JOIN sample s ON s.id = e.sample_id WHERE e.kit_id = ?1 ORDER BY e.id",
    )?
    .query_map([kit], |r| {
        Ok(KitEntry { id: r.get(0)?, path: r.get(1)?, missing: r.get(2)?, category: r.get(3)?, start: r.get(4)?, end: r.get(5)?, gain: r.get(6)? })
    })?
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, scan::scan_folder, testutil::{temp_dir, write_wav}, watch::apply_changes};

    fn setup() -> (tempfile::TempDir, Connection, String) {
        let dir = temp_dir();
        let p = dir.path().join("kick.wav");
        write_wav(&p, 44100, 4410);
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        (dir, conn, p.to_string_lossy().into_owned())
    }

    #[test]
    fn same_sample_in_two_kits_keeps_separate_trim_and_gain() {
        let (_d, conn, p) = setup();
        let (a, b) = (create_kit(&conn, "Techno").unwrap(), create_kit(&conn, " House ").unwrap());
        let ea = add_entry(&conn, a, &p, "Kick").unwrap();
        let eb = add_entry(&conn, b, &p, "808").unwrap();
        set_entry(&conn, ea, "Kick", 0.1, 0.5, 0.5).unwrap();
        set_entry(&conn, eb, "808", 0.0, 1.0, 2.0).unwrap();
        let (x, y) = (entries(&conn, a).unwrap(), entries(&conn, b).unwrap());
        assert_eq!((x[0].start, x[0].end, x[0].gain, x[0].category.as_str()), (0.1, 0.5, 0.5, "Kick"));
        assert_eq!((y[0].start, y[0].end, y[0].gain, y[0].category.as_str()), (0.0, 1.0, 2.0, "808"));
        assert_eq!(kits(&conn).unwrap()[1].1, "House");
    }

    #[test]
    fn custom_categories_are_added_once_and_usable() {
        let (_d, conn, p) = setup();
        assert!(categories(&conn).unwrap().contains(&"Snare".to_string()));
        add_category(&conn, "Riser").unwrap();
        add_category(&conn, "riser").unwrap();
        let cats = categories(&conn).unwrap();
        assert_eq!(cats.iter().filter(|c| c.eq_ignore_ascii_case("riser")).count(), 1);
        assert_eq!(cats.last().unwrap(), "Riser");
        let k = create_kit(&conn, "K").unwrap();
        add_entry(&conn, k, &p, "riser").unwrap();
        assert_eq!(entries(&conn, k).unwrap()[0].category, "Riser");
        assert!(add_category(&conn, "  ").is_err());
    }

    #[test]
    fn rejects_unknown_category_unknown_sample_and_bad_names() {
        let (_d, conn, p) = setup();
        let k = create_kit(&conn, "K").unwrap();
        assert!(add_entry(&conn, k, &p, "Gibt es nicht").is_err());
        assert!(add_entry(&conn, k, "/nirgends.wav", "Kick").is_err());
        assert!(create_kit(&conn, "").is_err());
        assert!(rename_kit(&conn, 999, "x").is_err());
        let e = add_entry(&conn, k, &p, "Kick").unwrap();
        assert!(set_entry(&conn, e, "Gibt es nicht", 0.0, 1.0, 1.0).is_err());
        assert!(entries(&conn, k).unwrap().len() == 1);
    }

    #[test]
    fn set_entry_sanitizes_trim_and_gain() {
        let (_d, conn, p) = setup();
        let k = create_kit(&conn, "K").unwrap();
        let e = add_entry(&conn, k, &p, "Kick").unwrap();
        set_entry(&conn, e, "Kick", 0.8, 0.2, f32::NAN).unwrap();
        let x = &entries(&conn, k).unwrap()[0];
        assert_eq!((x.start, x.end, x.gain), (0.8, 0.8, 1.0));
    }

    #[test]
    fn missing_sample_stays_visible_and_marked_and_relink_keeps_the_entry() {
        let (dir, mut conn, p) = setup();
        let k = create_kit(&conn, "K").unwrap();
        let e = add_entry(&conn, k, &p, "Kick").unwrap();
        set_entry(&conn, e, "Kick", 0.2, 0.6, 0.5).unwrap();
        std::fs::remove_file(&p).unwrap();
        apply_changes(&mut conn, &[p.clone().into()]).unwrap();
        let x = &entries(&conn, k).unwrap()[0];
        assert!(x.missing && x.path == p);
        // Umbenannt zurück: Wiedererkennung per Hash, Trim und Gain bleiben.
        let q = dir.path().join("renamed.wav");
        write_wav(&q, 44100, 4410);
        apply_changes(&mut conn, std::slice::from_ref(&q)).unwrap();
        let x = &entries(&conn, k).unwrap()[0];
        assert!(!x.missing && x.path == q.to_string_lossy());
        assert_eq!((x.start, x.end, x.gain), (0.2, 0.6, 0.5));
    }

    #[test]
    fn everything_persists_in_sqlite_and_remove_entry_works() {
        let dir = temp_dir();
        let wav = dir.path().join("a.wav");
        write_wav(&wav, 44100, 4410);
        let db_path = dir.path().join("lib.db");
        let (k, e);
        {
            let mut conn = db::open(&db_path).unwrap();
            scan_folder(&mut conn, dir.path()).unwrap();
            k = create_kit(&conn, "Persist").unwrap();
            add_category(&conn, "Riser").unwrap();
            e = add_entry(&conn, k, &wav.to_string_lossy(), "Riser").unwrap();
        }
        let conn = db::open(&db_path).unwrap();
        assert_eq!(entries(&conn, k).unwrap()[0].category, "Riser");
        remove_entry(&conn, e).unwrap();
        assert!(entries(&conn, k).unwrap().is_empty());
    }
}
