//! Kit-Export: ein Ordner pro Kit, darin ein Unterordner je Kategorie. Originale werden nur gelesen.
use crate::{engine, kit, sort};
use rusqlite::{params, Connection, Error};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Wav16,
    Wav24,
    Wav32f,
    Flac,
    /// Ungetrimmte Samples ohne Gain werden kopiert, alle anderen als WAV 32f gerendert.
    Original,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub format: Format,
    /// Auf -1 dBFS Spitzenpegel; ein Gain des Eintrags geht darin auf.
    pub normalize: bool,
}

#[derive(Debug, Default)]
pub struct Report {
    pub folder: PathBuf,
    pub written: Vec<PathBuf>,
    /// (Sample-Pfad, Grund), z. B. fehlend oder nicht lesbar.
    pub skipped: Vec<(String, String)>,
}

pub const DEFAULT_TEMPLATE: &str = "{name}";
/// 10^(-1/20)
const PEAK: f32 = 0.891_250_94;

fn db(e: Error) -> String {
    e.to_string()
}

/// Vorlage setzen; `kit` None = global. Leer oder `None` setzt zurück.
pub fn set_template(conn: &Connection, kit: Option<i64>, template: Option<&str>) -> rusqlite::Result<()> {
    let t = template.map(str::trim).filter(|t| !t.is_empty());
    if t.is_some_and(|t| t.chars().any(char::is_control)) {
        return Err(Error::InvalidParameterName("ungültige Vorlage".into()));
    }
    match (kit, t) {
        (Some(k), t) => match conn.execute("UPDATE kit SET name_template = ?2 WHERE id = ?1", params![k, t])? {
            0 => Err(Error::QueryReturnedNoRows),
            _ => Ok(()),
        },
        (None, Some(t)) => conn.execute("INSERT OR REPLACE INTO setting(key, value) VALUES ('name_template', ?1)", [t]).map(drop),
        (None, None) => conn.execute("DELETE FROM setting WHERE key = 'name_template'", []).map(drop),
    }
}

/// Die eigene Vorlage des Kits beziehungsweise die globale; `None`, wenn nichts gesetzt ist.
pub fn template(conn: &Connection, kit: Option<i64>) -> rusqlite::Result<Option<String>> {
    let sql = if kit.is_some() { "SELECT name_template FROM kit WHERE id = ?1" } else { "SELECT value FROM setting WHERE key = 'name_template' AND ?1 IS NULL" };
    match conn.query_row(sql, [kit], |r| r.get(0)) {
        Err(Error::QueryReturnedNoRows) if kit.is_none() => Ok(None),
        r => r,
    }
}

/// Eigene README- oder Lizenzdatei, die jedem Export beiliegt; `None` = Standardtext.
pub fn set_readme(conn: &Connection, path: Option<&str>) -> rusqlite::Result<()> {
    match path {
        Some(p) => conn.execute("INSERT OR REPLACE INTO setting(key, value) VALUES ('readme_file', ?1)", [p]).map(drop),
        None => conn.execute("DELETE FROM setting WHERE key = 'readme_file'", []).map(drop),
    }
}

pub fn readme(conn: &Connection) -> rusqlite::Result<Option<String>> {
    match conn.query_row("SELECT value FROM setting WHERE key = 'readme_file'", [], |r| r.get(0)) {
        Err(Error::QueryReturnedNoRows) => Ok(None),
        r => r.map(Some),
    }
}

const TERMS: &str = "Nutzungsbedingungen\n\
- Die Sounds dürfen in eigenen Musikproduktionen genutzt werden, auch kommerziell und ohne Abgaben.\n\
- Die Dateien dürfen nicht einzeln oder als Sample-Pack weitergegeben oder verkauft werden.\n";

/// Dateisystem-sicherer Name für Windows und macOS (gilt für beide, unabhängig vom aktuellen System).
pub fn sanitize(s: &str) -> String {
    let edge = |c: char| c == '.' || c.is_whitespace();
    let s: String = s.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let s: String = s.trim_matches(edge).chars().take(100).collect();
    let s = s.trim_end_matches(edge);
    let base = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4 && (base.starts_with("COM") || base.starts_with("LPT")) && matches!(base.as_bytes()[3], b'1'..=b'9'));
    match (s.is_empty(), reserved) {
        (true, _) => "unbenannt".into(),
        (_, true) => format!("_{s}"),
        _ => s.into(),
    }
}

/// Setzt die Platzhalter in einem Durchgang ein, damit Werte nie selbst als Platzhalter gelten.
fn expand(template: &str, vals: &[(&str, &str)]) -> String {
    let (mut out, mut rest) = (String::new(), template);
    while let Some(i) = rest.find('{') {
        out += &rest[..i];
        rest = &rest[i..];
        match vals.iter().find(|(k, _)| rest.starts_with(k)) {
            Some((k, v)) => {
                out += v;
                rest = &rest[k.len()..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// Freier Pfad `dir/stem[_n][.ext]`; Groß/Kleinschreibung zählt nicht (beide Systeme), nichts wird überschrieben.
fn unique(dir: &Path, stem: &str, ext: &str, used: &mut HashSet<String>) -> PathBuf {
    let dot = if ext.is_empty() { "" } else { "." };
    (1..)
        .map(|n| dir.join(if n == 1 { format!("{stem}{dot}{ext}") } else { format!("{stem}_{n}{dot}{ext}") }))
        .find(|p| used.insert(p.to_string_lossy().to_lowercase()) && !p.exists())
        .unwrap()
}

/// Kopiert `src` unter seinem Namen nach `dir`, ohne etwas zu überschreiben.
fn copy_as(src: &Path, dir: &Path, used: &mut HashSet<String>) -> Result<PathBuf, String> {
    let stem = src.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let ext = src.extension().map_or_else(String::new, |x| x.to_string_lossy().into_owned());
    let out = unique(dir, &sanitize(&stem), &ext, used);
    std::fs::copy(src, &out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Trim, Gain und optional Normalisierung auf interleaved Stereo; `None` bei leerem Ausschnitt.
fn render(stereo: &[f32], e: &kit::KitEntry, normalize: bool) -> Option<Vec<f32>> {
    let frames = stereo.len() / 2;
    let at = |x: f32| (x.clamp(0.0, 1.0) * frames as f32) as usize;
    let (a, b) = (at(e.start), at(e.end));
    let mut out: Vec<f32> = stereo.get(a * 2..b.max(a) * 2)?.iter().map(|s| s * e.gain).collect();
    if normalize {
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        if peak > 0.0 {
            out.iter_mut().for_each(|s| *s *= PEAK / peak);
        }
    }
    (!out.is_empty()).then_some(out)
}

fn write(path: &Path, stereo: &[f32], rate: u32, format: Format) -> Result<(), String> {
    // Identische Kanäle (z. B. Mono-Quelle) werden mono geschrieben.
    let mono = stereo.chunks_exact(2).all(|f| f[0] == f[1]);
    let channels = if mono { 1 } else { 2 };
    let data: Vec<f32> = if mono { stereo.iter().step_by(2).copied().collect() } else { stereo.to_vec() };
    let int = |bits: u32| {
        let max = (1i64 << (bits - 1)) as f32;
        data.iter().map(move |s| (s * max).round().clamp(-max, max - 1.0) as i32).collect::<Vec<i32>>()
    };
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let spec = |bits, fmt| hound::WavSpec { channels, sample_rate: rate, bits_per_sample: bits, sample_format: fmt };
    match format {
        Format::Wav16 | Format::Wav24 => {
            let bits = if format == Format::Wav16 { 16 } else { 24 };
            let mut w = hound::WavWriter::create(path, spec(bits as u16, hound::SampleFormat::Int)).map_err(|e| err(&e))?;
            int(bits).into_iter().try_for_each(|s| w.write_sample(s)).map_err(|e| err(&e))?;
            w.finalize().map_err(|e| err(&e))
        }
        Format::Wav32f | Format::Original => {
            let mut w = hound::WavWriter::create(path, spec(32, hound::SampleFormat::Float)).map_err(|e| err(&e))?;
            data.iter().try_for_each(|&s| w.write_sample(s)).map_err(|e| err(&e))?;
            w.finalize().map_err(|e| err(&e))
        }
        Format::Flac => {
            use flacenc::{bitsink::ByteSink, component::BitRepr, error::Verify};
            let config = flacenc::config::Encoder::default().into_verified().map_err(|e| err(&format!("{e:?}")))?;
            let source = flacenc::source::MemSource::from_samples(&int(24), channels as usize, 24, rate as usize);
            let mut stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size).map_err(|e| err(&format!("{e:?}")))?;
            // flacenc trägt die kürzere letzte Blockgröße als Minimum ein; symphonia liest das als ungültig (EOF).
            let bs = config.block_size;
            stream.stream_info_mut().set_block_sizes(bs, bs).map_err(|e| err(&format!("{e:?}")))?;
            let mut sink = ByteSink::new();
            stream.write(&mut sink).map_err(|e| err(&format!("{e:?}")))?;
            std::fs::write(path, sink.as_slice()).map_err(|e| err(&e))
        }
    }
}

/// Ordner der gezogenen Ausschnitte, neben der Datenbank.
pub fn clips_dir(db: &Path) -> PathBuf {
    db.with_file_name("clips")
}

/// Der markierte Ausschnitt samt Gain als WAV 24 in `dir`, zum Ziehen in eine DAW. Die DAW behält den
/// Pfad, deshalb wird nichts überschrieben; derselbe Ausschnitt noch einmal liefert dieselbe Datei.
pub fn clip(src: &Path, trim: engine::Trim, dir: &Path) -> Result<PathBuf, String> {
    let (stereo, rate) = engine::decode(src)?;
    let at = |x: f32| (x.clamp(0.0, 1.0) * (stereo.len() / 2) as f32) as usize;
    let (a, b) = (at(trim.start), at(trim.end).max(at(trim.start)));
    let (from, to) = (a as u64 * 1000 / rate as u64, b as u64 * 1000 / rate as u64);
    let data: Vec<f32> = stereo
        .get(a * 2..b * 2)
        .filter(|s| !s.is_empty())
        .ok_or("Der Ausschnitt ist leer")?
        .iter()
        .map(|s| s * trim.gain)
        .collect();
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut stem = format!("{} {from}-{to}ms", src.file_stem().unwrap_or_default().to_string_lossy());
    if trim.gain != 1.0 {
        stem += &format!(" {:+.1}dB", 20.0 * trim.gain.max(0.001).log10());
    }
    let stem = sanitize(&stem);
    let fresh = dir.join(format!(".neu-{}", std::process::id()));
    write(&fresh, &data, rate, Format::Wav24)?;
    let bytes = std::fs::read(&fresh).map_err(|e| e.to_string())?;
    for n in 1.. {
        let out = dir.join(if n == 1 { format!("{stem}.wav") } else { format!("{stem}_{n}.wav") });
        match std::fs::read(&out) {
            Ok(old) if old == bytes => {
                let _ = std::fs::remove_file(&fresh);
                return Ok(out);
            }
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::rename(&fresh, &out).map_err(|e| e.to_string())?;
                return Ok(out);
            }
            Err(e) => return Err(format!("{}: {e}", out.display())),
        }
    }
    unreachable!()
}

/// Exportiert das Kit nach `dest/<Kitname>/<Kategorie>/<Vorlage>.<Endung>`. Existiert der Kit-Ordner
/// schon, entsteht ein neuer mit Zähler; vorhandene Dateien werden nie überschrieben.
/// Fehlende oder nicht lesbare Samples werden übersprungen und im Bericht genannt.
pub fn export_kit(conn: &Connection, kit_id: i64, dest: &Path, opts: &Options) -> Result<Report, String> {
    let kit_name: String = conn.query_row("SELECT name FROM kit WHERE id = ?1", [kit_id], |r| r.get(0)).map_err(db)?;
    let tpl = match template(conn, Some(kit_id)).map_err(db)? {
        Some(t) => t,
        None => template(conn, None).map_err(db)?.unwrap_or_else(|| DEFAULT_TEMPLATE.into()),
    };
    let entries = kit::entries(conn, kit_id).map_err(db)?;
    std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut used = HashSet::new();
    let folder = unique(dest, &sanitize(&kit_name), "", &mut used);
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut report = Report { folder: folder.clone(), ..Default::default() };
    let mut numbers: HashMap<String, usize> = HashMap::new();

    if let Some(cover) = kit::cover(conn, kit_id).map_err(db)? {
        let ext = Path::new(&cover).extension().map_or_else(String::new, |x| x.to_string_lossy().to_lowercase());
        let out = unique(&folder, "cover", &ext, &mut used);
        match std::fs::copy(&cover, &out) {
            Ok(_) => report.written.push(out),
            Err(e) => report.skipped.push((cover, e.to_string())),
        }
    }

    for e in &entries {
        let n = numbers.entry(e.category.to_lowercase()).or_default();
        *n += 1;
        let skip = |report: &mut Report, why: String| report.skipped.push((e.path.clone(), why));
        if e.missing {
            skip(&mut report, "fehlt".into());
            continue;
        }
        let src = Path::new(&e.path);
        let (bpm, key): (Option<f64>, Option<String>) =
            conn.query_row("SELECT bpm, key FROM sample WHERE path = ?1", [&e.path], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db)?;
        let stem = src.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        let nr = format!("{n:02}");
        let bpm = bpm.map_or_else(String::new, |b| format!("{}", b.round() as i64));
        let name = expand(&tpl, &[("{name}", &stem), ("{kategorie}", &e.category), ("{nummer}", &nr), ("{bpm}", &bpm), ("{tonart}", key.as_deref().unwrap_or(""))]);
        let name = sanitize(name.trim_matches(|c: char| c == '_' || c == '-' || c.is_whitespace()));

        let untouched = e.start == 0.0 && e.end == 1.0 && e.gain == 1.0 && !opts.normalize;
        let copy = opts.format == Format::Original && untouched;
        let ext = match opts.format {
            _ if copy => src.extension().map_or_else(String::new, |x| x.to_string_lossy().to_lowercase()),
            Format::Flac => "flac".into(),
            _ => "wav".into(),
        };
        let dir = folder.join(sanitize(&e.category));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let out = unique(&dir, &name, &ext, &mut used);

        let done = if copy {
            std::fs::copy(src, &out).map(drop).map_err(|e| format!("{}: {e}", src.display()))
        } else {
            engine::decode(src).and_then(|(stereo, rate)| {
                let data = render(&stereo, e, opts.normalize).ok_or("leerer Ausschnitt")?;
                write(&out, &data, rate, opts.format)
            })
        };
        match done {
            Ok(()) => report.written.push(out),
            Err(why) => skip(&mut report, why),
        }
    }

    // Kit-Dateien werden unverändert kopiert, unter ihrem Namen.
    for (_, src, category) in sort::files(conn, kit_id).map_err(db)? {
        let dir = folder.join(sanitize(&category));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        match copy_as(&src, &dir, &mut used) {
            Ok(out) => report.written.push(out),
            Err(e) => report.skipped.push((src.to_string_lossy().into_owned(), e)),
        }
    }

    match readme(conn).map_err(db)? {
        Some(file) => {
            if let Err(e) = copy_as(Path::new(&file), &folder, &mut used) {
                report.skipped.push((file, e));
            }
        }
        None => {
            let out = unique(&folder, "README", "txt", &mut used);
            std::fs::write(&out, format!("{kit_name}\n\n{TERMS}")).map_err(|e| format!("{}: {e}", out.display()))?;
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, kit::*, scan::scan_folder, testutil::{temp_dir, write_wav}, watch::apply_changes};

    struct Rig {
        dir: tempfile::TempDir,
        conn: Connection,
        kit: i64,
    }

    /// Zwei Samples (kick: 4410 Frames Rampe, snare gleich) in Kit "Mein Kit".
    fn rig() -> Rig {
        let dir = temp_dir();
        let src = dir.path().join("src");
        std::fs::create_dir(&src).unwrap();
        write_wav(&src.join("kick.wav"), 44100, 4410);
        write_wav(&src.join("snare.wav"), 44100, 2000);
        let mut conn = db::open_in_memory().unwrap();
        scan_folder(&mut conn, &src).unwrap();
        let kit = create_kit(&conn, "Mein Kit").unwrap();
        Rig { dir, conn, kit }
    }

    impl Rig {
        fn p(&self, n: &str) -> String {
            self.dir.path().join("src").join(n).to_string_lossy().into_owned()
        }
        fn add(&self, n: &str, cat: &str, start: f32, end: f32, gain: f32) -> i64 {
            let e = add_entry(&self.conn, self.kit, &self.p(n), cat).unwrap();
            set_entry(&self.conn, e, cat, start, end, gain).unwrap();
            e
        }
        fn export(&self, format: Format, normalize: bool) -> Report {
            export_kit(&self.conn, self.kit, &self.dir.path().join("out"), &Options { format, normalize }).unwrap()
        }
    }

    fn wav16(p: &Path) -> (hound::WavSpec, Vec<i16>) {
        let mut r = hound::WavReader::open(p).unwrap();
        (r.spec(), r.samples::<i16>().map(Result::unwrap).collect())
    }

    fn names(r: &Report) -> Vec<String> {
        let mut v: Vec<String> = r.written.iter().map(|p| p.strip_prefix(&r.folder).unwrap().to_string_lossy().replace('\\', "/")).collect();
        v.sort();
        v
    }

    #[test]
    fn cover_is_copied_into_the_kit_folder_and_a_lost_one_is_reported() {
        let r = rig();
        let img = r.dir.path().join("Mein Bild.JPG");
        std::fs::write(&img, b"bild").unwrap();
        let path = img.to_string_lossy().into_owned();
        assert!(set_cover(&r.conn, r.kit, Some(&r.p("kick.wav"))).is_err());
        set_cover(&r.conn, r.kit, Some(&path)).unwrap();
        assert_eq!(cover(&r.conn, r.kit).unwrap().as_deref(), Some(path.as_str()));
        let rep = r.export(Format::Wav16, false);
        assert_eq!(std::fs::read(rep.folder.join("cover.jpg")).unwrap(), b"bild");

        std::fs::remove_file(&img).unwrap();
        let rep = r.export(Format::Wav16, false);
        assert!(!rep.folder.join("cover.jpg").exists());
        assert_eq!(rep.skipped[0].0, path);

        set_cover(&r.conn, r.kit, None).unwrap();
        assert!(r.export(Format::Wav16, false).skipped.is_empty());
    }

    #[test]
    fn writes_category_folders_with_trim_and_gain_and_leaves_originals_alone() {
        let r = rig();
        r.add("kick.wav", "Kick", 0.25, 0.75, 0.5);
        r.add("snare.wav", "Snare", 0.0, 1.0, 1.0);
        let before: Vec<_> = ["kick.wav", "snare.wav"].map(|n| std::fs::read(r.p(n)).unwrap()).into();
        let rep = r.export(Format::Wav16, false);
        assert_eq!(rep.folder.file_name().unwrap(), "Mein Kit");
        assert_eq!(names(&rep), ["Kick/kick.wav", "Snare/snare.wav"]);
        let (spec, got) = wav16(&rep.folder.join("Kick/kick.wav"));
        assert_eq!((spec.channels, spec.bits_per_sample, spec.sample_rate), (1, 16, 44100));
        assert_eq!(got.len(), 2205); // 0.25..0.75 von 4410
        // Quelle: (i % 100) * 100; Ausschnitt beginnt bei Frame 1102, Gain 0.5.
        for (i, s) in got.iter().enumerate() {
            let want = ((1102 + i) % 100) as f32 * 100.0 * 0.5;
            assert!((*s as f32 - want).abs() <= 1.0, "frame {i}: {s} vs {want}");
        }
        assert_eq!(wav16(&rep.folder.join("Snare/snare.wav")).1.len(), 2000);
        assert_eq!(before, ["kick.wav", "snare.wav"].map(|n| std::fs::read(r.p(n)).unwrap()));
    }

    #[test]
    fn every_format_reads_back_with_the_right_length_and_depth() {
        let r = rig();
        r.add("kick.wav", "Kick", 0.0, 0.5, 1.0);
        for (f, ext, bits) in [(Format::Wav24, "wav", 24), (Format::Wav32f, "wav", 32), (Format::Flac, "flac", 24)] {
            let rep = r.export(f, false);
            let p = rep.folder.join(format!("Kick/kick.{ext}"));
            if ext == "wav" {
                let spec = hound::WavReader::open(&p).unwrap().spec();
                assert_eq!((spec.bits_per_sample, spec.sample_rate), (bits, 44100));
            }
            let (stereo, rate) = engine::decode(&p).unwrap();
            assert_eq!((stereo.len() / 2, rate), (2205, 44100), "{f:?}");
            let want = (1 % 100) as f32 * 100.0 / 32768.0; // Frame 1 der Rampe
            assert!((stereo[2] - want).abs() < 1e-3, "{f:?}: {} vs {want}", stereo[2]);
        }
    }

    #[test]
    fn original_copies_untouched_samples_and_renders_the_rest() {
        let r = rig();
        r.add("kick.wav", "Kick", 0.0, 1.0, 1.0);
        r.add("snare.wav", "Snare", 0.0, 0.5, 1.0);
        let rep = r.export(Format::Original, false);
        assert_eq!(std::fs::read(rep.folder.join("Kick/kick.wav")).unwrap(), std::fs::read(r.p("kick.wav")).unwrap());
        let snare = rep.folder.join("Snare/snare.wav");
        let spec = hound::WavReader::open(&snare).unwrap().spec();
        assert_eq!((spec.sample_format, spec.bits_per_sample), (hound::SampleFormat::Float, 32));
        assert_eq!(engine::decode(&snare).unwrap().0.len() / 2, 1000);
        // Normalisieren zählt als Bearbeitung: auch ungetrimmt wird gerendert.
        let rep = r.export(Format::Original, true);
        assert_ne!(std::fs::read(rep.folder.join("Kick/kick.wav")).unwrap(), std::fs::read(r.p("kick.wav")).unwrap());
    }

    #[test]
    fn normalizes_to_minus_one_dbfs_without_clipping() {
        let r = rig();
        r.add("kick.wav", "Kick", 0.0, 1.0, 8.0); // Gain 8 würde ohne Normalisierung clippen
        let clipped = wav16(&r.export(Format::Wav16, false).folder.join("Kick/kick.wav")).1;
        assert!(clipped.iter().any(|&s| s == i16::MAX));
        let (_, got) = wav16(&r.export(Format::Wav16, true).folder.join("Kick/kick.wav"));
        let peak = got.iter().map(|s| s.unsigned_abs()).max().unwrap() as f32 / 32768.0;
        assert!((peak - 10f32.powf(-1.0 / 20.0)).abs() < 1.0 / 32768.0, "{peak}");
        assert!(got.iter().all(|&s| s != i16::MAX && s != i16::MIN));
    }

    #[test]
    fn templates_apply_per_kit_over_global_and_conflicts_get_a_counter() {
        let r = rig();
        r.add("kick.wav", "Kick", 0.0, 1.0, 1.0);
        r.add("kick.wav", "Kick", 0.0, 0.5, 1.0);
        r.add("snare.wav", "Snare", 0.0, 1.0, 1.0);
        r.conn.execute("UPDATE sample SET bpm = 127.6, key = 'Am' WHERE path = ?1", [r.p("snare.wav")]).unwrap();
        // Standard: Name, Konflikte zählen hoch.
        assert_eq!(names(&r.export(Format::Wav16, false)), ["Kick/kick.wav", "Kick/kick_2.wav", "Snare/snare.wav"]);
        // Global, dann pro Kit überschrieben.
        set_template(&r.conn, None, Some("{kategorie}-{nummer}_{name}")).unwrap();
        assert_eq!(names(&r.export(Format::Wav16, false)), ["Kick/Kick-01_kick.wav", "Kick/Kick-02_kick.wav", "Snare/Snare-01_snare.wav"]);
        set_template(&r.conn, Some(r.kit), Some("{name}_{bpm}_{tonart}")).unwrap();
        let n = names(&r.export(Format::Wav16, false));
        assert!(n.contains(&"Snare/snare_128_Am.wav".to_string()) && n.contains(&"Kick/kick.wav".to_string()), "{n:?}");
        // Zurücksetzen: wieder die globale.
        set_template(&r.conn, Some(r.kit), None).unwrap();
        assert!(names(&r.export(Format::Wav16, false))[0].contains("Kick-01"));
        assert!(set_template(&r.conn, None, Some("a\nb")).is_err() && set_template(&r.conn, Some(999), Some("x")).is_err());
    }

    #[test]
    fn repeated_export_never_overwrites_and_names_collide_case_insensitively() {
        let r = rig();
        r.add("kick.wav", "Kick", 0.0, 1.0, 1.0);
        set_template(&r.conn, None, Some("KICK")).unwrap();
        r.add("kick.wav", "kick", 0.0, 1.0, 1.0); // Kategorie-Ordner "Kick" ist derselbe
        let a = r.export(Format::Wav16, false);
        assert_eq!(names(&a), ["Kick/KICK.wav", "Kick/KICK_2.wav"]);
        let b = r.export(Format::Wav16, false);
        assert_eq!(b.folder.file_name().unwrap(), "Mein Kit_2");
        assert!(a.folder.join("Kick/KICK.wav").exists());
    }

    #[test]
    fn sanitize_holds_for_windows_and_macos() {
        assert_eq!(sanitize(r#"a<b>c:d"e/f\g|h?i*j"#), "a_b_c_d_e_f_g_h_i_j");
        assert_eq!(sanitize("Kick. "), "Kick");
        assert_eq!(sanitize(".hidden"), "hidden");
        assert_eq!(sanitize("con"), "_con");
        assert_eq!(sanitize("LPT3.txt"), "_LPT3.txt");
        assert_eq!(sanitize("COM0"), "COM0");
        assert_eq!(sanitize("  "), "unbenannt");
        assert_eq!(sanitize("a\u{7}b"), "a_b");
        assert_eq!(sanitize(&"x".repeat(300)).len(), 100);
        assert_eq!(sanitize("Größe"), "Größe");
    }

    #[test]
    fn placeholder_values_are_not_expanded_again() {
        assert_eq!(expand("{name}-{nummer}-{x}", &[("{name}", "{nummer}"), ("{nummer}", "01")]), "{nummer}-01-{x}");
    }

    #[test]
    fn missing_and_unreadable_samples_are_skipped_not_fatal() {
        let mut r = rig();
        r.add("kick.wav", "Kick", 0.0, 1.0, 1.0);
        r.add("snare.wav", "Snare", 0.0, 1.0, 1.0);
        let k = r.p("kick.wav");
        std::fs::remove_file(&k).unwrap();
        apply_changes(&mut r.conn, &[k.clone().into()]).unwrap();
        let rep = r.export(Format::Wav16, false);
        assert_eq!(names(&rep), ["Snare/snare.wav"]);
        assert_eq!(rep.skipped, [(k, "fehlt".to_string())]);
        // Leerer Ausschnitt: übersprungen, nichts Halbes auf der Platte.
        r.add("snare.wav", "Snare", 0.5, 0.5, 1.0);
        let rep = r.export(Format::Wav16, false);
        assert_eq!(rep.skipped.len(), 2);
        assert_eq!(names(&rep), ["Snare/snare.wav"]);
        assert!(export_kit(&r.conn, 999, r.dir.path(), &Options { format: Format::Wav16, normalize: false }).is_err());
    }

    #[test]
    fn stereo_sources_stay_stereo() {
        let r = rig();
        let p = r.dir.path().join("src").join("st.wav");
        let spec = hound::WavSpec { channels: 2, sample_rate: 48000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&p, spec).unwrap();
        (0..100).for_each(|i| { w.write_sample(i as i16 * 10).unwrap(); w.write_sample(-(i as i16) * 10).unwrap(); });
        w.finalize().unwrap();
        let mut conn = r.conn;
        scan_folder(&mut conn, &r.dir.path().join("src")).unwrap();
        add_entry(&conn, r.kit, &p.to_string_lossy(), "FX").unwrap();
        let rep = export_kit(&conn, r.kit, &r.dir.path().join("out"), &Options { format: Format::Wav16, normalize: false }).unwrap();
        let (spec, got) = wav16(&rep.folder.join("FX/st.wav"));
        assert_eq!((spec.channels, spec.sample_rate, got.len()), (2, 48000, 200));
        assert_eq!((got[2], got[3]), (10, -10));
    }

    #[test]
    fn clip_writes_the_marked_part_once_and_never_overwrites() {
        let dir = crate::testutil::temp_dir();
        let (src, out) = (dir.path().join("loop.wav"), dir.path().join("clips"));
        crate::testutil::write_wav(&src, 44100, 44100);
        let trim = |start, end, gain| engine::Trim { start, end, gain };
        let half = clip(&src, trim(0.25, 0.75, 1.0), &out).unwrap();
        assert_eq!(half.file_name().unwrap(), "loop 250-750ms.wav");
        assert_eq!(hound::WavReader::open(&half).unwrap().duration(), 22050);
        assert_eq!(clip(&src, trim(0.25, 0.75, 1.0), &out).unwrap(), half);
        std::fs::write(&half, b"anderes").unwrap();
        assert_eq!(clip(&src, trim(0.25, 0.75, 1.0), &out).unwrap().file_name().unwrap(), "loop 250-750ms_2.wav");
        assert_eq!(std::fs::read(&half).unwrap(), b"anderes");
        assert!(clip(&src, trim(0.5, 0.5, 1.0), &out).is_err());
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2);
    }
}
