//! Ungeordneten Ordner zu einem Kit machen: Audio wird Kit-Eintrag, alles andere Kit-Datei.
use crate::{kit, scan};
use rusqlite::{params, Connection, TransactionBehavior};
use std::path::{Path, PathBuf};

/// Kategorie für Audiodateien, deren Name nichts verrät.
pub const OTHER: &str = "Sonstiges";

/// Reihenfolge zählt: „hihat loop“ ist ein Loop, „808 kick“ ein 808.
const RULES: &[(&str, &[&str])] = &[
    ("Loop", &["loop", "loops", "drumloop", "drumloops"]),
    ("Vocal", &["vocal", "vocals", "vox", "acapella", "chant", "chants", "adlib", "adlibs"]),
    ("FX", &["fx", "sfx", "riser", "risers", "impact", "impacts", "transition", "transitions", "sweep", "effect", "effects"]),
    ("808", &["808", "808s"]),
    ("Kick", &["kick", "kicks", "kik", "bd", "bassdrum", "kickdrum"]),
    ("Snare", &["snare", "snares", "snr", "sn"]),
    ("Clap", &["clap", "claps", "clp", "snap", "snaps"]),
    ("Hi-Hat", &["hat", "hats", "hihat", "hihats", "hh", "openhat", "openhats", "closedhat", "closedhats"]),
    ("Percussion", &["perc", "percs", "percussion", "tom", "toms", "rim", "rims", "shaker", "shakers", "conga", "bongo", "cowbell", "cymbal", "cymbals", "crash", "ride"]),
    ("Bass", &["bass", "sub", "reese", "reeses"]),
    ("Synth", &["synth", "synths", "lead", "leads", "pad", "pads", "key", "keys", "pluck", "plucks", "chord", "chords", "piano", "bell", "bells", "guitar", "guitars", "brass", "strings"]),
];

fn match_name(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase().replace("bass drum", "bassdrum");
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        // „kick01“ zählt als „kick“; reine Zahlen wie „808“ bleiben.
        .map(|w| match w.trim_end_matches(|c: char| c.is_ascii_digit()) {
            "" => w,
            t => t,
        })
        .collect();
    RULES.iter().find(|(_, keys)| words.iter().any(|w| keys.contains(w))).map(|r| r.0)
}

/// Kategorie einer Audiodatei nach Namen: erst Unterordner (schon vorsortiert), dann Dateiname.
/// shortcut: nur Namen, keine Klanganalyse; nachrüsten, wenn zu viel unter `OTHER` landet.
pub fn category(relative: &Path) -> &'static str {
    let folders = relative.parent().into_iter().flat_map(Path::iter).rev();
    folders
        .chain(relative.file_stem())
        .find_map(|p| match_name(&p.to_string_lossy()))
        .unwrap_or(OTHER)
}

/// Unterordner für Kit-Dateien nach Endung.
fn file_category(path: &Path) -> &'static str {
    let ext = path.extension().map_or_else(String::new, |x| x.to_string_lossy().to_lowercase());
    match ext.as_str() {
        "mid" | "midi" => "MIDI",
        "fst" | "fxp" | "fxb" | "vital" | "vitalbank" | "serumpreset" | "nmsv" | "h2p" | "adg" | "adv" | "aupreset" | "vstpreset" => "Presets",
        "als" | "alp" | "flp" | "ptx" | "rpp" | "cpr" | "song" | "xrns" | "bwtemplate" => "Templates",
        _ => OTHER,
    }
}

/// Analyse- und Systemdateien, die nie ins Kit gehören; auch keine ausführbaren Dateien.
fn junk(path: &Path) -> bool {
    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().to_lowercase());
    let ext = path.extension().map_or_else(String::new, |x| x.to_string_lossy().to_lowercase());
    name.starts_with('.') || name == "thumbs.db" || matches!(ext.as_str(), "asd" | "ini" | "tmp" | "url" | "lnk" | "exe" | "dll" | "bat" | "cmd" | "com" | "msi" | "scr" | "ps1" | "vbs")
}

#[derive(Debug, PartialEq)]
pub struct Sorted {
    pub kit: i64,
    /// Audiodateien im Kit.
    pub samples: usize,
    /// Davon ohne erkannte Kategorie.
    pub unknown: usize,
    /// MIDI, Presets, Templates und Sonstiges.
    pub files: usize,
}

/// Indexiert `root` und legt ein neues Kit mit allem darunter an; es heißt wie der Ordner.
/// Audiodateien, die sich nicht lesen ließen, kommen als Kit-Datei mit.
pub fn add_folder(conn: &mut Connection, root: &Path) -> rusqlite::Result<Sorted> {
    // Liegt der Ordner schon in der Library, wird er nicht noch einmal als Library-Ordner eingetragen.
    let inside = scan::folders(conn)?.iter().any(|f| f.depth == 0 && root.starts_with(&f.path));
    if inside {
        scan::index_tree(conn, root, &mut Default::default())?;
    } else {
        scan::scan_folder(conn, root)?;
    }
    let mut paths = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            // Verknüpfungen und Junctions nicht verfolgen (Schleifen), versteckte Ordner wie .git nicht weitergeben.
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                if !entry.file_name().to_string_lossy().starts_with('.') {
                    stack.push(path);
                }
            } else if !junk(&path) {
                paths.push(path);
            }
        }
    }
    paths.sort();
    let name = root.file_name().map_or_else(|| "Kit".into(), |n| n.to_string_lossy().into_owned());

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut out = Sorted { kit: kit::create_kit(&tx, &name)?, samples: 0, unknown: 0, files: 0 };
    for path in &paths {
        let relative = path.strip_prefix(root).unwrap_or(path);
        let category = category(relative);
        let added = scan::is_audio(path)
            && tx.execute(
                "INSERT INTO kit_entry(kit_id, sample_id, category) SELECT ?1, id, ?3 FROM sample WHERE path = ?2",
                params![out.kit, path.to_string_lossy(), category],
            )? == 1;
        if added {
            out.samples += 1;
            if category == OTHER {
                kit::add_category(&tx, OTHER)?;
                out.unknown += 1;
            }
        } else {
            tx.execute(
                "INSERT INTO kit_file(kit_id, path, category) VALUES (?1, ?2, ?3)",
                params![out.kit, path.to_string_lossy(), file_category(path)],
            )?;
            out.files += 1;
        }
    }
    tx.commit()?;
    Ok(out)
}

/// Kit-Dateien als (id, Pfad, Kategorie).
pub fn files(conn: &Connection, kit: i64) -> rusqlite::Result<Vec<(i64, PathBuf, String)>> {
    conn.prepare("SELECT id, path, category FROM kit_file WHERE kit_id = ?1 ORDER BY id")?
        .query_map([kit], |r| Ok((r.get(0)?, PathBuf::from(r.get::<_, String>(1)?), r.get(2)?)))?
        .collect()
}

pub fn remove_file(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM kit_file WHERE id = ?1", [id]).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, export, testutil::{temp_dir, write_wav}};

    #[test]
    fn names_decide_the_category() {
        for (path, want) in [
            ("Kick_01.wav", "Kick"),
            ("kick01.wav", "Kick"),
            ("Big Bass Drum.wav", "Kick"),
            ("808 kick.wav", "808"),
            ("hihat loop 140.wav", "Loop"),
            ("02 percs/thing.wav", "Percussion"),
            ("Kicks/snappy hat.wav", "Kick"),
            ("that sound.wav", OTHER),
        ] {
            assert_eq!(category(Path::new(path)), want, "{path}");
        }
    }

    #[test]
    fn messy_folder_becomes_a_sorted_kit_with_readme() {
        let dir = temp_dir();
        let src = dir.path().join("Mein Ordner");
        std::fs::create_dir_all(src.join("neu")).unwrap();
        std::fs::create_dir_all(src.join(".git")).unwrap();
        std::fs::write(src.join(".git").join("config"), b"x").unwrap();
        write_wav(&src.join("kick.wav"), 44100, 100);
        write_wav(&src.join("neu").join("zzz.wav"), 44100, 200);
        for name in ["melody.mid", "lead.fxp", "beat.flp", "kick.wav.asd", "._kick.wav"] {
            std::fs::write(src.join(name), b"x").unwrap();
        }
        let mut conn = db::open_in_memory().unwrap();
        let s = add_folder(&mut conn, &src).unwrap();
        assert_eq!((s.samples, s.unknown, s.files), (2, 1, 3));

        let opts = export::Options { format: export::Format::Original, normalize: false };
        let rep = export::export_kit(&conn, s.kit, &dir.path().join("out"), &opts).unwrap();
        for file in ["Kick/kick.wav", "Sonstiges/zzz.wav", "MIDI/melody.mid", "Presets/lead.fxp", "Templates/beat.flp"] {
            assert!(rep.folder.join(file).is_file(), "{file}");
        }
        assert!(std::fs::read_to_string(rep.folder.join("README.txt")).unwrap().contains("Mein Ordner"));

        let terms = dir.path().join("Lizenz.pdf");
        std::fs::write(&terms, b"meine").unwrap();
        export::set_readme(&conn, Some(&terms.to_string_lossy())).unwrap();
        let rep = export::export_kit(&conn, s.kit, &dir.path().join("out"), &opts).unwrap();
        assert_eq!(std::fs::read(rep.folder.join("Lizenz.pdf")).unwrap(), b"meine");
        assert!(!rep.folder.join("README.txt").exists());
    }
}
