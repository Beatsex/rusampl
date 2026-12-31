use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior};
use std::path::Path;

/// Migrationen in Reihenfolge; Index + 1 = `user_version` nach Anwendung.
const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE library_folder (
    id   INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE
);
CREATE TABLE sample (
    id       INTEGER PRIMARY KEY,
    path     TEXT NOT NULL UNIQUE,
    hash     TEXT,
    missing  INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX sample_hash ON sample(hash);
-- rowid = sample.id; name/path/tags für die Volltextsuche
CREATE VIRTUAL TABLE sample_fts USING fts5(name, path, tags);
"#,
r#"
ALTER TABLE sample ADD COLUMN duration_ms INTEGER;
ALTER TABLE sample ADD COLUMN sample_rate INTEGER;
"#,
// Verweise auf Samples; Favoriten (07) und Kits (09) bauen darauf auf.
r#"
CREATE TABLE favorite (sample_id INTEGER PRIMARY KEY REFERENCES sample(id));
CREATE TABLE kit_entry (id INTEGER PRIMARY KEY, sample_id INTEGER NOT NULL REFERENCES sample(id));
"#,
// Änderungserkennung: unveränderte Dateien werden beim Rescan nicht neu gelesen.
r#"
ALTER TABLE sample ADD COLUMN size INTEGER;
ALTER TABLE sample ADD COLUMN mtime INTEGER;
"#,
// Eigene Tags (07); getrennt von den Datei-Tags in sample_fts.tags.
r#"
CREATE TABLE tag (
    sample_id INTEGER NOT NULL REFERENCES sample(id),
    name      TEXT NOT NULL COLLATE NOCASE,
    PRIMARY KEY (sample_id, name)
);
"#,
// BPM und Tonart (08): erkannt oder manuell; manuelle Werte haben Vorrang und werden nie überschrieben.
r#"
ALTER TABLE sample ADD COLUMN bpm REAL;
ALTER TABLE sample ADD COLUMN key TEXT;
ALTER TABLE sample ADD COLUMN bpm_manual INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sample ADD COLUMN key_manual INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sample ADD COLUMN analyzed INTEGER NOT NULL DEFAULT 0;
"#,
// Kits (09): Kategorie, Trim und Gain gehören zum Kit-Eintrag; Standardkategorien vorbelegt.
r#"
CREATE TABLE kit (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE category (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE);
INSERT INTO category(name) VALUES ('Kick'), ('Snare'), ('Hi-Hat'), ('Clap'), ('Percussion'), ('808'),
    ('Bass'), ('Synth'), ('Loop'), ('FX'), ('Vocal');
ALTER TABLE kit_entry ADD COLUMN kit_id INTEGER REFERENCES kit(id) ON DELETE CASCADE;
ALTER TABLE kit_entry ADD COLUMN category TEXT NOT NULL DEFAULT '';
ALTER TABLE kit_entry ADD COLUMN trim_start REAL NOT NULL DEFAULT 0;
ALTER TABLE kit_entry ADD COLUMN trim_end REAL NOT NULL DEFAULT 1;
ALTER TABLE kit_entry ADD COLUMN gain REAL NOT NULL DEFAULT 1;
"#,
// Namensvorlagen für den Export (10): global in setting, pro Kit in kit.name_template.
r#"
CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
ALTER TABLE kit ADD COLUMN name_template TEXT;
"#,
// Cover-Bild pro Kit: nur der Pfad, das Original bleibt, wo es ist.
r#"
ALTER TABLE kit ADD COLUMN cover TEXT;
"#,
// Kit-Dateien: MIDI, Presets, Templates; keine Samples, nur der Pfad.
r#"
CREATE TABLE kit_file (id INTEGER PRIMARY KEY, kit_id INTEGER NOT NULL REFERENCES kit(id) ON DELETE CASCADE,
    path TEXT NOT NULL, category TEXT NOT NULL);
"#,
// Klang-Merkmale für „Klingt ähnlich“; leer: stumm oder nicht lesbar. Ohne Zeile: noch nicht berechnet.
r#"
CREATE TABLE feature (sample_id INTEGER PRIMARY KEY REFERENCES sample(id) ON DELETE CASCADE, data BLOB NOT NULL);
"#];

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    init(Connection::open(path)?)
}

pub fn open_in_memory() -> rusqlite::Result<Connection> {
    init(Connection::open_in_memory()?)
}

/// Gemerkte Einstellung der Oberflächen; `None`: nie gesetzt.
pub fn setting(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM setting WHERE key = ?1", [key], |r| r.get(0)).optional()
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute("INSERT OR REPLACE INTO setting(key, value) VALUES (?1, ?2)", [key, value]).map(drop)
}

fn init(mut conn: Connection) -> rusqlite::Result<Connection> {
    // journal_mode liefert eine Zeile zurück, daher query_row.
    // Der Wechsel zu WAL ruft den busy_timeout nicht auf, deshalb selbst wiederholen (bis ca. 5 s).
    let mut tries = 0;
    loop {
        match conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(())) {
            Err(e) if tries < 500 && e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            r => break r?,
        }
    }
    conn.pragma_update(None, "foreign_keys", true)?;
    migrate(&mut conn)?;
    Ok(conn)
}

fn migrate(conn: &mut Connection) -> rusqlite::Result<()> {
    let version = |c: &Connection| c.pragma_query_value(None, "user_version", |r| r.get::<_, usize>(0));
    while version(conn)? < MIGRATIONS.len() {
        // Schreibsperre vor dem Lesen: mehrere Verbindungen öffnen beim Start gleichzeitig.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = version(&tx)?;
        if let Some(sql) = MIGRATIONS.get(current) {
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", current + 1)?;
        }
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::temp_dir;

    #[test]
    fn opens_in_wal_mode_with_fts5() {
        let dir = temp_dir();
        let conn = open(&dir.path().join("lib.db")).unwrap();
        let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "wal");

        conn.execute("INSERT INTO sample_fts(rowid, name, path, tags) VALUES (1, 'kick', '/a/kick.wav', 'drum')", [])
            .unwrap();
        let id: i64 = conn
            .query_row("SELECT rowid FROM sample_fts WHERE sample_fts MATCH 'drum'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(id, 1);
    }

    #[test]
    fn simultaneous_first_opens_all_succeed() {
        for _ in 0..20 {
            let dir = temp_dir();
            let p = dir.path().join("lib.db");
            let go = std::sync::Barrier::new(4);
            std::thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| {
                        go.wait();
                        open(&p).unwrap();
                    });
                }
            });
        }
    }

    #[test]
    fn settings_are_overwritten_and_start_unset() {
        let conn = open_in_memory().unwrap();
        assert_eq!(setting(&conn, "auto_play").unwrap(), None);
        set_setting(&conn, "auto_play", "1").unwrap();
        set_setting(&conn, "auto_play", "0").unwrap();
        assert_eq!(setting(&conn, "auto_play").unwrap().as_deref(), Some("0"));
    }

    #[test]
    fn reopening_keeps_schema_and_data() {
        let dir = temp_dir();
        let p = dir.path().join("lib.db");
        open(&p).unwrap().execute("INSERT INTO library_folder(path) VALUES ('/x')", []).unwrap();
        let conn = open(&p).unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM library_folder", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }
}
