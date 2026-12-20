//! Favoriten und eigene Tags: liegen nur in SQLite, die Audiodatei wird nie angefasst.
use rusqlite::{params, Connection};

fn sample_id(conn: &Connection, path: &str) -> rusqlite::Result<i64> {
    conn.query_row("SELECT id FROM sample WHERE path = ?1", [path], |r| r.get(0))
}

pub fn set_favorite(conn: &Connection, path: &str, on: bool) -> rusqlite::Result<()> {
    let id = sample_id(conn, path)?;
    if on {
        conn.execute("INSERT OR IGNORE INTO favorite(sample_id) VALUES (?1)", [id])?;
    } else {
        conn.execute("DELETE FROM favorite WHERE sample_id = ?1", [id])?;
    }
    Ok(())
}

/// Leere Tags und Tags mit Steuerzeichen werden ignoriert; Groß/Kleinschreibung zählt nicht.
pub fn add_tag(conn: &Connection, path: &str, tag: &str) -> rusqlite::Result<()> {
    let tag = tag.trim();
    if tag.is_empty() || tag.chars().any(char::is_control) {
        return Ok(());
    }
    conn.execute("INSERT OR IGNORE INTO tag(sample_id, name) VALUES (?1, ?2)", params![sample_id(conn, path)?, tag])?;
    Ok(())
}

pub fn remove_tag(conn: &Connection, path: &str, tag: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM tag WHERE sample_id = ?1 AND name = ?2", params![sample_id(conn, path)?, tag.trim()])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, scan::{list, scan_folder}, testutil::{temp_dir, write_wav}};
    use lofty::config::WriteOptions;
    use lofty::file::{AudioFile, TaggedFileExt};
    use lofty::tag::{Accessor, Tag, TagType};

    fn setup() -> (tempfile::TempDir, Connection, String, String) {
        let dir = temp_dir();
        let (a, b) = (dir.path().join("kick.wav"), dir.path().join("snare.wav"));
        write_wav(&a, 44100, 4410);
        write_wav(&b, 44100, 4410);
        let mut tagged = lofty::read_from_path(&b).unwrap();
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_genre("Techno".into());
        tagged.insert_tag(tag);
        tagged.save_to_path(&b, WriteOptions::default()).unwrap();
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        (dir, conn, a.to_string_lossy().into(), b.to_string_lossy().into())
    }

    #[test]
    fn favorite_and_tags_set_remove_and_filter() {
        let (_d, conn, kick, snare) = setup();
        set_favorite(&conn, &kick, true).unwrap();
        add_tag(&conn, &kick, " Punchy ").unwrap();
        add_tag(&conn, &kick, "punchy").unwrap(); // Duplikat ohne Groß/Klein
        add_tag(&conn, &kick, "  ").unwrap();
        add_tag(&conn, &kick, "a\u{1f}b").unwrap(); // Steuerzeichen werden abgelehnt
        add_tag(&conn, &snare, "dark").unwrap();

        let all = list(&conn, "", false, "").unwrap();
        assert_eq!(all[0].tags, ["Punchy"]);
        assert!(all[0].favorite && !all[1].favorite);

        let fav = list(&conn, "", true, "").unwrap();
        assert_eq!(fav.len(), 1);
        assert_eq!(list(&conn, "", false, "PUNCHY").unwrap().len(), 1);
        assert_eq!(list(&conn, "", true, "dark").unwrap().len(), 0);
        assert_eq!(list(&conn, "kick", false, "dark").unwrap().len(), 0);

        remove_tag(&conn, &kick, "punchy").unwrap();
        set_favorite(&conn, &kick, false).unwrap();
        let all = list(&conn, "", false, "").unwrap();
        assert!(all[0].tags.is_empty() && !all[0].favorite);
    }

    #[test]
    fn file_tags_are_separate_and_file_is_never_written() {
        let (_d, conn, kick, snare) = setup();
        let before = (std::fs::read(&kick).unwrap(), std::fs::read(&snare).unwrap());
        add_tag(&conn, &snare, "dark").unwrap();
        set_favorite(&conn, &snare, true).unwrap();
        let all = list(&conn, "", false, "").unwrap();
        assert_eq!(all[1].file_tags, "Techno");
        assert_eq!(all[1].tags, ["dark"]);
        // Eigene Tags landen nicht in den Datei-Tags und sind nicht über die Volltextsuche der Datei-Tags gemischt.
        assert!(all[0].file_tags.is_empty());
        assert_eq!(before, (std::fs::read(&kick).unwrap(), std::fs::read(&snare).unwrap()));
    }

    #[test]
    fn tags_follow_offline_rename() {
        let (dir, mut conn, kick, _) = setup();
        add_tag(&conn, &kick, "keep").unwrap();
        let moved = dir.path().join("kick2.wav");
        std::fs::rename(&kick, &moved).unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        let hit = list(&conn, "", false, "keep").unwrap();
        assert_eq!(hit.len(), 1);
        assert!(hit[0].path.ends_with("kick2.wav") && !hit[0].missing);
    }

    #[test]
    fn removing_folder_keeps_tagged_samples() {
        let (dir, mut conn, kick, _) = setup();
        add_tag(&conn, &kick, "keep").unwrap();
        crate::watch::remove_folder(&mut conn, dir.path()).unwrap();
        let all = list(&conn, "", false, "").unwrap();
        assert_eq!(all.len(), 1);
        assert!(all[0].missing);
    }
}
