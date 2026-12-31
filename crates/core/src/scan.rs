use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::Accessor;
use rusqlite::{params, Connection};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const AUDIO_EXT: &[&str] = &["wav", "flac", "mp3", "ogg", "aif", "aiff"];

#[derive(Debug, Default, PartialEq)]
pub struct ScanReport {
    pub indexed: usize,
    /// Audiodateien, die sich nicht lesen ließen.
    pub failed: usize,
}

/// Scannt `root` rekursiv und indexiert Audiodateien. Originale werden nur gelesen.
pub fn scan_folder(conn: &mut Connection, root: &Path) -> rusqlite::Result<ScanReport> {
    conn.execute(
        "INSERT OR IGNORE INTO library_folder(path) VALUES (?1)",
        [root.to_string_lossy()],
    )?;
    let mut report = ScanReport::default();
    // Zuerst verschwundene Dateien als fehlend markieren, damit index_tree umbenannte Dateien wiedererkennt (ADR-0001).
    let root_s = root.to_string_lossy();
    let root_s = root_s.trim_end_matches(['/', '\\']);
    let gone: Vec<i64> = {
        let mut stmt = conn.prepare(
            "SELECT id, path FROM sample WHERE missing = 0 AND substr(path, 1, length(?1) + 1) = ?1 || ?2",
        )?;
        let rows = stmt.query_map(params![root_s, std::path::MAIN_SEPARATOR.to_string()], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        rows.filter_map(|r| r.ok()).filter(|(_, p)| !Path::new(p).exists()).map(|(id, _)| id).collect()
    };
    for id in gone {
        conn.execute("UPDATE sample SET missing = 1 WHERE id = ?1", [id])?;
    }
    index_tree(conn, root, &mut report)?;
    Ok(report)
}

/// Holt nach, was sich bei geschlossener App in den Library-Ordnern geändert hat.
pub fn rescan(conn: &mut Connection) -> rusqlite::Result<()> {
    let roots = conn
        .prepare("SELECT path FROM library_folder")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for root in roots {
        // Ein abgezogenes Laufwerk soll seine Samples nicht als fehlend markieren.
        if Path::new(&root).is_dir() {
            scan_folder(conn, Path::new(&root))?;
        }
    }
    Ok(())
}

/// Indexiert alle Audiodateien unter `root` (ohne den Ordner zu registrieren).
pub(crate) fn index_tree(conn: &mut Connection, root: &Path, report: &mut ScanReport) -> rusqlite::Result<()> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        // Unlesbare Ordner überspringen statt den Scan abzubrechen.
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if is_audio(&path) {
                match index_file(conn, &path) {
                    Ok(true) => report.indexed += 1,
                    Ok(false) => report.failed += 1,
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXT.iter().any(|a| e.eq_ignore_ascii_case(a)))
}

/// `Ok(false)`: Datei defekt, nichts indexiert. `Err`: Datenbankfehler.
pub(crate) fn index_file(conn: &mut Connection, path: &Path) -> rusqlite::Result<bool> {
    let Ok(meta) = std::fs::metadata(path) else { return Ok(false) };
    let size = meta.len() as i64;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64);
    // Unverändert (gleiche Größe und Änderungszeit): weder Tags lesen noch hashen.
    let unchanged: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sample WHERE path = ?1 AND size = ?2 AND mtime = ?3 AND missing = 0)",
        params![path.to_string_lossy(), size, mtime],
        |r| r.get(0),
    )?;
    if unchanged {
        return Ok(true);
    }
    let Ok(tagged) = lofty::read_from_path(path) else { return Ok(false) };
    let props = tagged.properties();
    let duration_ms = props.duration().as_millis() as i64;
    let sample_rate = props.sample_rate().map(i64::from);
    let tags = tagged
        .primary_tag()
        .or_else(|| tagged.first_tag())
        .map(|t| {
            [t.title(), t.artist(), t.album(), t.genre(), t.comment()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let Ok(hash) = hash_file(path) else { return Ok(false) };
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let path_s = path.to_string_lossy();

    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // Wiedererkennung (ADR-0001): neuer Pfad + Hash eines fehlenden Samples -> dessen Zeile (und damit
    // Favoriten, Tags, Kit-Einträge) zieht auf den neuen Pfad um.
    // Bei mehreren Kandidaten (Duplikate) gewinnt der mit gleichem Dateinamen, sonst die kleinste id.
    let known: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM sample WHERE path = ?1)", [&path_s], |r| r.get(0))?;
    if !known {
        let candidates: Vec<(i64, String)> = {
            let mut stmt = tx.prepare("SELECT id, path FROM sample WHERE missing = 1 AND hash = ?1 ORDER BY id")?;
            let rows = stmt.query_map([&hash], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let same_name = |p: &str| Path::new(p).file_name() == path.file_name();
        let pick = candidates.iter().find(|(_, p)| same_name(p)).or(candidates.first());
        if let Some((old_id, _)) = pick {
            tx.execute("UPDATE sample SET path = ?1, missing = 0 WHERE id = ?2", params![path_s, old_id])?;
        }
    }
    let id: i64 = tx.query_row(
        "INSERT INTO sample(path, hash, duration_ms, sample_rate, size, mtime) VALUES (?1, ?4, ?2, ?3, ?5, ?6)
         ON CONFLICT(path) DO UPDATE SET hash = ?4, duration_ms = ?2, sample_rate = ?3, size = ?5, mtime = ?6, missing = 0, analyzed = 0
         RETURNING id",
        params![path_s, duration_ms, sample_rate, hash, size, mtime],
        |r| r.get(0),
    )?;
    tx.execute("DELETE FROM feature WHERE sample_id = ?1", [id])?;
    tx.execute("DELETE FROM sample_fts WHERE rowid = ?1", [id])?;
    tx.execute(
        "INSERT INTO sample_fts(rowid, name, path, tags) VALUES (?1, ?2, ?3, ?4)",
        params![id, name, path_s, tags],
    )?;
    tx.commit()?;
    Ok(true)
}

/// Inhalts-Hash nur zur Wiedererkennung (FNV-1a, 64 Bit, hex).
// shortcut: 64 Bit, nicht kryptografisch; bei Kollisionen auf blake3 wechseln.
fn hash_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h: u64 = 0xcbf29ce484222325;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(format!("{h:016x}"));
        }
        for b in &buf[..n] {
            h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
        }
    }
}

/// Zeile der Library-Liste.
#[derive(Debug, PartialEq)]
pub struct Entry {
    pub path: String,
    pub missing: bool,
    pub duration_ms: Option<i64>,
    pub favorite: bool,
    /// Eigene Tags (nur in SQLite).
    pub tags: Vec<String>,
    /// Tags aus der Datei, nur gelesen.
    pub file_tags: String,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    /// Manuell gesetzt (hat Vorrang vor der Erkennung).
    pub bpm_manual: bool,
    pub key_manual: bool,
}

/// Jedes Wort als Präfix-Phrase quoten, damit Sonderzeichen keine FTS-Syntax auslösen.
fn fts_query(query: &str) -> String {
    query
        .split_whitespace()
        .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Zieht `bpm:120`, `bpm:118-124` und `key:Am` aus der Suche: (Rest, BPM-Bereich, Tonart).
/// Ein halb getipptes `bpm:` filtert noch nicht.
fn search_filters(query: &str) -> (String, Option<(f64, f64)>, Option<&str>) {
    let (mut rest, mut bpm, mut key) = (Vec::new(), None, None);
    for word in query.split_whitespace() {
        match word.split_once(':') {
            Some((name, value)) if name.eq_ignore_ascii_case("bpm") => {
                let number = |s: &str| s.replace(',', ".").parse::<f64>().ok();
                bpm = match value.split_once('-') {
                    Some((lo, hi)) => match (number(lo), number(hi)) {
                        (None, None) => bpm,
                        (lo, hi) => Some((lo.unwrap_or(0.0), hi.unwrap_or(f64::MAX))),
                    },
                    // Ohne Bereich: der angezeigte, gerundete Wert.
                    None => number(value).map(|v| (v - 0.5, v + 0.5)).or(bpm),
                };
            }
            Some((name, value)) if name.eq_ignore_ascii_case("key") => key = Some(value).filter(|v| !v.is_empty()).or(key),
            _ => rest.push(word),
        }
    }
    (rest.join(" "), bpm, key)
}

/// Library-Liste nach Pfad sortiert; leere Suche liefert alle Samples, sonst die Treffer.
/// `favorites_only` und ein nicht leerer `tag` (eigener Tag, ohne Groß/Kleinschreibung) filtern zusätzlich.
pub fn list(conn: &Connection, query: &str, favorites_only: bool, tag: &str) -> rusqlite::Result<Vec<Entry>> {
    list_filtered(conn, query, favorites_only, tag, None, "")
}

/// Wie `list`, zusätzlich nach BPM-Bereich (inklusive) und Tonart (ohne Groß/Kleinschreibung, z. B. "Am").
pub fn list_filtered(
    conn: &Connection,
    query: &str,
    favorites_only: bool,
    tag: &str,
    bpm: Option<(f64, f64)>,
    key: &str,
) -> rusqlite::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for_each_entry(conn, query, favorites_only, tag, bpm, key, "", View::All, |e| {
        out.push(e);
        true
    })?;
    Ok(out)
}

/// Welche Samples die Liste zeigt und in welcher Reihenfolge; Suche und Filter wirken in jeder Ansicht.
#[derive(Clone, Copy, Default)]
pub enum View<'a> {
    #[default]
    All,
    /// Dateien mit gleichem Inhalt wie eine andere, gleiche nebeneinander.
    Duplicates,
    /// Nach Klangnähe zum Sample mit diesem Pfad, es selbst zuerst.
    Similar(&'a str),
}

/// Liest die Treffer zeilenweise; `on_entry` liefert `false`, um abzubrechen.
fn for_each_entry(
    conn: &Connection,
    query: &str,
    favorites_only: bool,
    tag: &str,
    bpm: Option<(f64, f64)>,
    key: &str,
    folder: &str,
    view: View,
    mut on_entry: impl FnMut(Entry) -> bool,
) -> rusqlite::Result<()> {
    // In die Suche Getipptes hat Vorrang vor den Feldern.
    let (query, typed_bpm, typed_key) = search_filters(query);
    let (bpm, key) = (typed_bpm.or(bpm), typed_key.unwrap_or(key));
    let mut stmt = conn.prepare(
        "SELECT s.path, s.missing, s.duration_ms,
                EXISTS(SELECT 1 FROM favorite WHERE sample_id = s.id),
                (SELECT group_concat(name, char(31)) FROM (SELECT name FROM tag WHERE sample_id = s.id ORDER BY name)),
                COALESCE((SELECT tags FROM sample_fts WHERE rowid = s.id), ''),
                s.bpm, s.key, s.bpm_manual, s.key_manual
         FROM sample s WHERE (?1 = '' OR s.id IN (SELECT rowid FROM sample_fts WHERE sample_fts MATCH ?1))
           AND (?2 = 0 OR EXISTS(SELECT 1 FROM favorite WHERE sample_id = s.id))
           AND (?3 = '' OR EXISTS(SELECT 1 FROM tag WHERE sample_id = s.id AND name = ?3))
           AND (?4 IS NULL OR s.bpm BETWEEN ?4 AND ?5)
           AND (?6 = '' OR s.key = ?6 COLLATE NOCASE)
           AND (?7 = '' OR substr(s.path, 1, length(rtrim(?7, '\\/')) + 1) = rtrim(?7, '\\/') || ?8)
           AND (?9 = 0 OR (s.missing = 0 AND EXISTS(SELECT 1 FROM sample d
                WHERE d.hash = s.hash AND d.size = s.size AND d.missing = 0 AND d.id <> s.id)))
         ORDER BY CASE WHEN ?9 THEN s.hash END, s.path",
    )?;
    let rows = stmt.query_map(params![fts_query(&query), favorites_only, tag.trim(), bpm.map(|b| b.0), bpm.map(|b| b.1), key.trim(), folder, std::path::MAIN_SEPARATOR.to_string(), matches!(view, View::Duplicates)], |r| {
        let tags: Option<String> = r.get(4)?;
        Ok(Entry {
            path: r.get(0)?,
            missing: r.get(1)?,
            duration_ms: r.get(2)?,
            favorite: r.get(3)?,
            tags: tags.map(|t| t.split('\u{1f}').map(String::from).collect()).unwrap_or_default(),
            file_tags: r.get(5)?,
            bpm: r.get(6)?,
            key: r.get(7)?,
            bpm_manual: r.get(8)?,
            key_manual: r.get(9)?,
        })
    })?;
    for row in rows {
        if !on_entry(row?) {
            break;
        }
    }
    Ok(())
}

/// Wie `list_filtered`, zusätzlich auf `folder` samt Unterordnern (leer: alle) und in der Ansicht `view`,
/// aber in Häppchen zu `batch` Zeilen an `on_batch`; bricht ab, sobald `cancel` gesetzt ist.
pub fn list_batched(
    conn: &Connection,
    query: &str,
    favorites_only: bool,
    tag: &str,
    bpm: Option<(f64, f64)>,
    key: &str,
    folder: &str,
    view: View,
    batch: usize,
    cancel: &std::sync::atomic::AtomicBool,
    mut on_batch: impl FnMut(Vec<Entry>),
) -> rusqlite::Result<()> {
    use std::sync::atomic::Ordering;
    let mut buf = Vec::with_capacity(batch);
    let mut push = |e| {
        buf.push(e);
        if buf.len() == batch {
            on_batch(std::mem::replace(&mut buf, Vec::with_capacity(batch)));
        }
        !cancel.load(Ordering::Relaxed)
    };
    if let View::Similar(reference) = view {
        // Sortiert wird erst, wenn alle Treffer da sind.
        let mut found = Vec::new();
        for_each_entry(conn, query, favorites_only, tag, bpm, key, folder, view, |e| {
            found.push(e);
            !cancel.load(Ordering::Relaxed)
        })?;
        for e in crate::similar::sort(conn, reference, found)? {
            if !push(e) {
                break;
            }
        }
    } else {
        for_each_entry(conn, query, favorites_only, tag, bpm, key, folder, view, push)?;
    }
    if !buf.is_empty() && !cancel.load(Ordering::Relaxed) {
        on_batch(buf);
    }
    Ok(())
}

/// Zeile des Ordnerbaums.
#[derive(Debug)]
pub struct Folder {
    pub path: String,
    /// 0: Library-Ordner.
    pub depth: usize,
    pub children: bool,
}

/// Ordnerbaum aus den Pfaden in der Datenbank, Eltern vor Kindern: alle Library-Ordner,
/// darunter die Unterordner mit nicht fehlenden Samples.
pub fn folders(conn: &Connection) -> rusqlite::Result<Vec<Folder>> {
    let paths = |sql: &str| -> rusqlite::Result<Vec<String>> { conn.prepare(sql)?.query_map([], |r| r.get(0))?.collect() };
    let mut roots = paths("SELECT path FROM library_folder")?;
    roots.sort_by(|a, b| Path::new(a).cmp(Path::new(b)));
    let samples = paths("SELECT path FROM sample WHERE missing = 0")?;
    let mut out = Vec::new();
    for root in roots {
        let top = Path::new(&root);
        // `PathBuf` sortiert nach Bestandteilen: Eltern stehen vor ihren Kindern.
        let mut dirs = BTreeSet::<PathBuf>::new();
        for sample in &samples {
            for dir in Path::new(sample).ancestors().skip(1).take_while(|d| d.starts_with(top) && *d != top) {
                // Ein schon bekannter Ordner hat auch schon alle Eltern.
                if !dirs.insert(dir.to_path_buf()) {
                    break;
                }
            }
        }
        let depth = |d: &Path| d.components().count() - top.components().count();
        let mut below = dirs.iter().peekable();
        let children = below.peek().is_some();
        out.push(Folder { path: root.clone(), depth: 0, children });
        while let Some(dir) = below.next() {
            out.push(Folder {
                path: dir.to_string_lossy().into_owned(),
                depth: depth(dir),
                children: below.peek().is_some_and(|next| next.starts_with(dir)),
            });
        }
    }
    Ok(out)
}

/// Volltextsuche über Name, Pfad und Tags; liefert (Pfad, fehlend).
pub fn search(conn: &Connection, query: &str) -> rusqlite::Result<Vec<(String, bool)>> {
    let q = fts_query(query);
    if q.is_empty() {
        return Ok(vec![]);
    }
    let mut stmt = conn.prepare(
        "SELECT s.path, s.missing FROM sample_fts f JOIN sample s ON s.id = f.rowid
         WHERE sample_fts MATCH ?1 ORDER BY s.path",
    )?;
    let rows = stmt.query_map([q], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, testutil::{temp_dir, write_wav}};
    use lofty::config::WriteOptions;
    use lofty::tag::{Tag, TagType};

    #[test]
    fn rescan_picks_up_changes_and_skips_absent_roots() {
        let (dir, away) = (temp_dir(), temp_dir());
        write_wav(&dir.path().join("a.wav"), 44100, 441);
        write_wav(&away.path().join("x.wav"), 44100, 882);
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        scan_folder(&mut conn, away.path()).unwrap();
        write_wav(&dir.path().join("b.wav"), 44100, 1323);
        std::fs::remove_file(dir.path().join("a.wav")).unwrap();
        drop(away);
        rescan(&mut conn).unwrap();
        let missing = |n: &str| -> bool {
            conn.query_row(&format!("SELECT missing FROM sample WHERE path LIKE '%{n}.wav'"), [], |r| r.get(0)).unwrap()
        };
        assert!(missing("a") && !missing("b") && !missing("x"));
    }

    #[test]
    fn typed_filters_leave_the_rest_of_the_search() {
        assert_eq!(search_filters("kick bpm:118-124 key:Am"), ("kick".into(), Some((118.0, 124.0)), Some("Am")));
        assert_eq!(search_filters("BPM:120,5"), (String::new(), Some((120.0, 121.0)), None));
        assert_eq!(search_filters("bpm:90-"), (String::new(), Some((90.0, f64::MAX)), None));
        assert_eq!(search_filters("bpm: key: bpm:x a:b"), ("a:b".into(), None, None));
    }

    #[test]
    fn duplicates_are_files_with_equal_content_side_by_side() {
        let dir = temp_dir();
        for (n, frames) in [("a.wav", 441), ("b.wav", 882), ("c.wav", 441), ("d.wav", 882), ("single.wav", 100)] {
            write_wav(&dir.path().join(n), 44100, frames);
        }
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        let dups = |conn: &Connection| {
            let mut names = Vec::new();
            list_batched(conn, "", false, "", None, "", "", View::Duplicates, 10, &Default::default(), |b| {
                names.extend(b.iter().map(|e| Path::new(&e.path).file_name().unwrap().to_string_lossy().into_owned()))
            })
            .unwrap();
            names
        };
        let found = dups(&conn);
        assert_eq!(found.len(), 4);
        for pair in found.chunks(2) {
            assert!(pair == ["a.wav", "c.wav"] || pair == ["b.wav", "d.wav"], "{found:?}");
        }
        std::fs::remove_file(dir.path().join("c.wav")).unwrap();
        rescan(&mut conn).unwrap();
        assert_eq!(dups(&conn), ["b.wav", "d.wav"]);
    }

    #[test]
    fn list_batched_delivers_batches_and_stops_on_cancel() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = temp_dir();
        for n in ["a.wav", "b.wav", "c.wav"] {
            write_wav(&dir.path().join(n), 44100, 441);
        }
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();

        let mut sizes = Vec::new();
        list_batched(&conn, "", false, "", None, "", "", View::All, 2, &AtomicBool::new(false), |b| sizes.push(b.len())).unwrap();
        assert_eq!(sizes, [2, 1]);

        let cancel = AtomicBool::new(false);
        let mut batches = 0;
        list_batched(&conn, "", false, "", None, "", "", View::All, 1, &cancel, |_| {
            batches += 1;
            cancel.store(true, Ordering::Relaxed);
        })
        .unwrap();
        assert_eq!(batches, 1);
    }

    #[test]
    fn folder_filter_matches_the_folder_and_below_but_not_siblings() {
        let dir = temp_dir();
        for f in ["drums/kicks/x.wav", "drums/z.wav", "drums2/y.wav"] {
            let p = dir.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            write_wav(&p, 44100, 441);
        }
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        let drums = dir.path().join("drums").to_string_lossy().into_owned();
        let names = |query: &str, folder: &str| {
            let mut out = Vec::new();
            list_batched(&conn, query, false, "", None, "", folder, View::All, 10, &Default::default(), |b| {
                out.extend(b.into_iter().map(|e| Path::new(&e.path).file_name().unwrap().to_string_lossy().into_owned()))
            })
            .unwrap();
            out
        };
        assert_eq!(names("", &drums), ["x.wav", "z.wav"]);
        assert_eq!(names("", &format!("{drums}{}", std::path::MAIN_SEPARATOR)), ["x.wav", "z.wav"]);
        assert_eq!(names("x", &drums), ["x.wav"]);
        assert_eq!(names("", "").len(), 3);
    }

    #[test]
    fn folders_list_parents_first_and_hide_those_without_present_samples() {
        let dir = temp_dir();
        let empty = temp_dir();
        for f in ["a/b/x.wav", "a2/y.wav", "gone/z.wav", "top.wav"] {
            let p = dir.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            write_wav(&p, 44100, 441);
        }
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        scan_folder(&mut conn, empty.path()).unwrap();
        // Ein verschachtelter Library-Ordner erscheint selbst und unter seinem Elternordner.
        scan_folder(&mut conn, &dir.path().join("a")).unwrap();
        conn.execute("UPDATE sample SET missing = 1 WHERE path LIKE '%z.wav'", []).unwrap();

        let got: Vec<_> = folders(&conn).unwrap().into_iter().map(|f| (PathBuf::from(f.path), f.depth, f.children)).collect();
        let (root, a) = (dir.path().to_path_buf(), dir.path().join("a"));
        let mut roots = vec![
            vec![
                (root.clone(), 0, true),
                (a.clone(), 1, true),
                (a.join("b"), 2, false),
                (root.join("a2"), 1, false),
            ],
            vec![(a.clone(), 0, true), (a.join("b"), 1, false)],
            vec![(empty.path().to_path_buf(), 0, false)],
        ];
        roots.sort_by(|x, y| x[0].0.cmp(&y[0].0));
        assert_eq!(got, roots.concat());
    }

    #[test]
    fn scans_recursively_skips_non_audio_and_broken_files() {
        let dir = temp_dir();
        let sub = dir.path().join("drums").join("kicks");
        std::fs::create_dir_all(&sub).unwrap();
        write_wav(&dir.path().join("a.wav"), 44100, 4410);
        write_wav(&sub.join("Deep Kick.WAV"), 48000, 48000);
        std::fs::write(dir.path().join("notes.txt"), "hi").unwrap();
        std::fs::write(dir.path().join("broken.flac"), "not audio").unwrap();

        let mut conn = db::open_in_memory().unwrap();
        let report = scan_folder(&mut conn, dir.path()).unwrap();
        assert_eq!(report, ScanReport { indexed: 2, failed: 1 });

        let (ms, sr): (i64, i64) = conn
            .query_row(
                "SELECT duration_ms, sample_rate FROM sample WHERE path LIKE '%Deep Kick.WAV'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((ms, sr), (1000, 48000));

        // Name, Pfadsegment, Präfix
        assert_eq!(search(&conn, "deep").unwrap().len(), 1);
        assert_eq!(search(&conn, "kicks").unwrap().len(), 1);
        assert_eq!(search(&conn, "wav").unwrap().len(), 2);
        assert!(search(&conn, "\"(").unwrap().is_empty());

        // Rescan erzeugt keine Duplikate
        scan_folder(&mut conn, dir.path()).unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM sample", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn list_returns_all_for_empty_query_and_filters_otherwise() {
        let dir = temp_dir();
        write_wav(&dir.path().join("kick.wav"), 44100, 4410);
        write_wav(&dir.path().join("snare.wav"), 44100, 44100);
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        let all = list(&conn, "  ", false, "").unwrap();
        assert_eq!(all.len(), 2);
        assert!(all[0].path.ends_with("kick.wav") && all[0].duration_ms == Some(100));
        let hit = list(&conn, "snar", false, "").unwrap();
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].duration_ms, Some(1000));
        assert!(list(&conn, "nope", false, "").unwrap().is_empty());
    }

    #[test]
    fn finds_by_tag_and_leaves_original_untouched() {
        let dir = temp_dir();
        let p = dir.path().join("x.wav");
        write_wav(&p, 44100, 4410);
        let mut tagged = lofty::read_from_path(&p).unwrap();
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_genre("Techno".into());
        tagged.insert_tag(tag);
        tagged.save_to_path(&p, WriteOptions::default()).unwrap();
        let before = std::fs::read(&p).unwrap();

        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, dir.path()).unwrap();
        assert_eq!(search(&conn, "techno").unwrap().len(), 1);
        assert_eq!(std::fs::read(&p).unwrap(), before);
    }
}
