//! `rusampl-core` für die Swift-Oberfläche (macos/), über UniFFI. Wie in der GPUI-App öffnet jeder Aufruf
//! seine eigene Verbindung; Swift ruft alles außer der Wiedergabe abseits des UI-Threads auf.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusampl_core::rusqlite::{self, Connection};
use rusampl_core::{analysis, db, engine, export, kit, mark, scan, stretch, watch};

uniffi::setup_scaffolding!();

#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum CoreError {
    Failed(String),
}

impl std::fmt::Display for CoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let CoreError::Failed(m) = self;
        f.write_str(m)
    }
}

impl From<rusqlite::Error> for CoreError {
    fn from(e: rusqlite::Error) -> Self {
        CoreError::Failed(e.to_string())
    }
}

type Result<T> = std::result::Result<T, CoreError>;

#[derive(uniffi::Record)]
pub struct Sample {
    pub path: String,
    pub missing: bool,
    pub duration_ms: Option<i64>,
    pub favorite: bool,
    pub tags: Vec<String>,
    /// Tags aus der Datei, nur gelesen.
    pub file_tags: String,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub bpm_manual: bool,
    pub key_manual: bool,
}

#[derive(uniffi::Record)]
pub struct Filter {
    pub query: String,
    pub favorites: bool,
    pub tag: String,
    pub bpm_min: Option<f64>,
    pub bpm_max: Option<f64>,
    pub key: String,
    /// Samt Unterordnern; leer: alle.
    pub folder: String,
    /// Nur Dateien, deren Inhalt mehrfach vorkommt.
    pub duplicates: bool,
    /// Pfad des Bezugssamples für „Klingt ähnlich“; leer: keine solche Ansicht.
    pub similar_to: String,
}

#[derive(uniffi::Record)]
pub struct Folder {
    pub path: String,
    /// 0: Library-Ordner.
    pub depth: u32,
}

#[derive(uniffi::Record)]
pub struct Kit {
    pub id: i64,
    pub name: String,
}

/// Ein Kit-Eintrag; `gain` ist linear.
#[derive(uniffi::Record)]
pub struct Pad {
    pub id: i64,
    pub path: String,
    pub missing: bool,
    pub category: String,
    pub start: f32,
    pub end: f32,
    pub gain: f32,
}

#[derive(uniffi::Record)]
pub struct Trim {
    pub start: f32,
    pub end: f32,
    pub gain: f32,
}

impl From<Trim> for engine::Trim {
    fn from(t: Trim) -> Self {
        engine::Trim { start: t.start, end: t.end, gain: t.gain }
    }
}

/// Maxima eines Wellenform-Abschnitts.
#[derive(uniffi::Record)]
pub struct Peak {
    pub all: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

#[derive(uniffi::Enum)]
pub enum ExportFormat {
    Wav16,
    Wav24,
    Wav32f,
    Flac,
    Original,
}

#[derive(uniffi::Record)]
pub struct ExportReport {
    pub folder: String,
    pub written: u32,
    /// „Datei: Grund".
    pub skipped: Vec<String>,
}

#[uniffi::export(with_foreign)]
pub trait ChangeListener: Send + Sync {
    /// Kommt vom Überwachungs-Thread.
    fn changed(&self);
}

#[derive(uniffi::Object)]
pub struct Library {
    db: PathBuf,
    player: engine::Player,
    /// Drop beendet die Überwachung.
    watcher: Mutex<Option<Box<dyn std::any::Any + Send>>>,
}

#[uniffi::export]
impl Library {
    /// Öffnet (oder legt an) die Datenbank und startet die BPM/Tonart-Erkennung.
    #[uniffi::constructor]
    pub fn new(db_path: String) -> Result<Arc<Self>> {
        let path = PathBuf::from(db_path);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| CoreError::Failed(e.to_string()))?;
        }
        db::open(&path)?;
        // Läuft bis zum Prozessende, wie in der GPUI-App.
        analysis::spawn(path.clone(), Default::default());
        Ok(Arc::new(Library { db: path, player: engine::Player::new(), watcher: Mutex::new(None) }))
    }

    pub fn add_folder(&self, path: String) -> Result<()> {
        scan::scan_folder(&mut self.open()?, Path::new(&path))?;
        Ok(())
    }

    /// Holt nach, was sich bei geschlossener App geändert hat.
    pub fn rescan(&self) -> Result<()> {
        Ok(scan::rescan(&mut self.open()?)?)
    }

    pub fn remove_folder(&self, path: String) -> Result<()> {
        Ok(watch::remove_folder(&mut self.open()?, Path::new(&path))?)
    }

    pub fn folders(&self) -> Result<Vec<Folder>> {
        Ok(scan::folders(&self.open()?)?.into_iter().map(|f| Folder { path: f.path, depth: f.depth as u32 }).collect())
    }

    // shortcut: die ganze Trefferliste auf einmal; bei spürbarer Wartezeit (>100k Samples) zeilenweise abfragen wie rf-mac.
    pub fn samples(&self, f: Filter) -> Result<Vec<Sample>> {
        let bpm = (f.bpm_min.is_some() || f.bpm_max.is_some())
            .then(|| (f.bpm_min.unwrap_or(0.0), f.bpm_max.unwrap_or(f64::MAX)));
        let view = match f.similar_to.as_str() {
            "" if f.duplicates => scan::View::Duplicates,
            "" => scan::View::All,
            path => scan::View::Similar(path),
        };
        let mut out = Vec::new();
        scan::list_batched(&self.open()?, &f.query, f.favorites, &f.tag, bpm, &f.key, &f.folder, view, 1000, &Default::default(), |batch| {
            out.extend(batch.into_iter().map(|e| Sample {
                path: e.path,
                missing: e.missing,
                duration_ms: e.duration_ms,
                favorite: e.favorite,
                tags: e.tags,
                file_tags: e.file_tags,
                bpm: e.bpm,
                key: e.key,
                bpm_manual: e.bpm_manual,
                key_manual: e.key_manual,
            }))
        })?;
        Ok(out)
    }

    /// Beobachtet die Library-Ordner; ein neuer Aufruf ersetzt den alten (nach Hinzufügen und Entfernen).
    pub fn watch(&self, listener: Arc<dyn ChangeListener>) -> Result<()> {
        let conn = self.open()?;
        let roots: Vec<PathBuf> = conn
            .prepare("SELECT path FROM library_folder")?
            .query_map([], |r| r.get::<_, String>(0))?
            .map(|p| p.map(PathBuf::from))
            .collect::<rusqlite::Result<_>>()?;
        let w = watch::watch(&self.db, &roots, move || listener.changed()).map_err(|e| CoreError::Failed(e.to_string()))?;
        *self.watcher.lock().unwrap_or_else(|p| p.into_inner()) = Some(Box::new(w));
        Ok(())
    }

    pub fn set_favorite(&self, path: String, on: bool) -> Result<()> {
        Ok(mark::set_favorite(&self.open()?, &path, on)?)
    }

    pub fn add_tag(&self, path: String, tag: String) -> Result<()> {
        Ok(mark::add_tag(&self.open()?, &path, &tag)?)
    }

    pub fn remove_tag(&self, path: String, tag: String) -> Result<()> {
        Ok(mark::remove_tag(&self.open()?, &path, &tag)?)
    }

    /// `None`: wieder die Erkennung.
    pub fn set_bpm(&self, path: String, bpm: Option<f64>) -> Result<()> {
        Ok(analysis::set_bpm(&self.open()?, &path, bpm)?)
    }

    pub fn set_key(&self, path: String, key: Option<String>) -> Result<()> {
        Ok(analysis::set_key(&self.open()?, &path, key.as_deref())?)
    }

    pub fn peaks(&self, path: String, buckets: u32) -> Result<Vec<Peak>> {
        let bands = engine::band_peaks(Path::new(&path), buckets as usize).map_err(CoreError::Failed)?;
        Ok(bands.into_iter().map(|[all, low, mid, high]| Peak { all, low, mid, high }).collect())
    }

    pub fn play(&self, path: String, trim: Trim) {
        self.player.play(path.into(), trim.into());
    }

    /// Legt das Sample über das Laufende (Pads).
    /// Wie `play`, in Tempo und Tonart des eigenen Tracks; `None`/leer: unverändert.
    pub fn play_fitted(&self, path: String, trim: Trim, track_bpm: Option<f64>, track_key: String, bpm: Option<f64>, key: Option<String>) {
        let fit = stretch::fit(track_bpm, &track_key, bpm, key.as_deref());
        self.player.play_fitted(PathBuf::from(path), trim.into(), fit);
    }

    pub fn layer(&self, path: String, trim: Trim) {
        self.player.layer(path.into(), trim.into());
    }

    /// Markierter Ausschnitt als WAV neben der Datenbank, zum Ziehen in eine DAW; liefert den Pfad.
    pub fn clip(&self, path: String, trim: Trim) -> Result<String> {
        let dir = self.db.with_file_name("clips");
        let out = export::clip(Path::new(&path), trim.into(), &dir).map_err(CoreError::Failed)?;
        Ok(out.to_string_lossy().into_owned())
    }

    pub fn stop(&self) {
        self.player.stop();
    }

    pub fn position_ms(&self) -> Option<u64> {
        self.player.position().map(|d| d.as_millis() as u64)
    }

    pub fn kits(&self) -> Result<Vec<Kit>> {
        Ok(kit::kits(&self.open()?)?.into_iter().map(|(id, name)| Kit { id, name }).collect())
    }

    pub fn create_kit(&self, name: String) -> Result<i64> {
        Ok(kit::create_kit(&self.open()?, &name)?)
    }

    pub fn rename_kit(&self, kit: i64, name: String) -> Result<()> {
        Ok(kit::rename_kit(&self.open()?, kit, &name)?)
    }

    pub fn cover(&self, kit: i64) -> Result<Option<String>> {
        Ok(kit::cover(&self.open()?, kit)?)
    }

    pub fn set_cover(&self, kit: i64, path: Option<String>) -> Result<()> {
        Ok(kit::set_cover(&self.open()?, kit, path.as_deref())?)
    }

    pub fn categories(&self) -> Result<Vec<String>> {
        Ok(kit::categories(&self.open()?)?)
    }

    pub fn add_category(&self, name: String) -> Result<()> {
        Ok(kit::add_category(&self.open()?, &name)?)
    }

    pub fn pads(&self, kit: i64) -> Result<Vec<Pad>> {
        Ok(kit::entries(&self.open()?, kit)?
            .into_iter()
            .map(|e| Pad { id: e.id, path: e.path, missing: e.missing, category: e.category, start: e.start, end: e.end, gain: e.gain })
            .collect())
    }

    pub fn add_pad(&self, kit: i64, path: String, category: String) -> Result<()> {
        kit::add_entry(&self.open()?, kit, &path, &category)?;
        Ok(())
    }

    /// Kategorie, Trim und Gain; `path` und `missing` werden ignoriert.
    pub fn set_pad(&self, pad: Pad) -> Result<()> {
        Ok(kit::set_entry(&self.open()?, pad.id, &pad.category, pad.start, pad.end, pad.gain)?)
    }

    pub fn remove_pad(&self, pad: i64) -> Result<()> {
        Ok(kit::remove_entry(&self.open()?, pad)?)
    }

    /// `kit` None: die globale Namensvorlage.
    pub fn setting(&self, key: String) -> Result<Option<String>> {
        Ok(db::setting(&self.open()?, &key)?)
    }
    pub fn set_setting(&self, key: String, value: String) -> Result<()> {
        Ok(db::set_setting(&self.open()?, &key, &value)?)
    }
    pub fn template(&self, kit: Option<i64>) -> Result<Option<String>> {
        Ok(export::template(&self.open()?, kit)?)
    }

    pub fn set_template(&self, kit: Option<i64>, template: String) -> Result<()> {
        Ok(export::set_template(&self.open()?, kit, Some(&template))?)
    }

    pub fn export_kit(&self, kit: i64, dest: String, format: ExportFormat, normalize: bool) -> Result<ExportReport> {
        let format = match format {
            ExportFormat::Wav16 => export::Format::Wav16,
            ExportFormat::Wav24 => export::Format::Wav24,
            ExportFormat::Wav32f => export::Format::Wav32f,
            ExportFormat::Flac => export::Format::Flac,
            ExportFormat::Original => export::Format::Original,
        };
        let opts = export::Options { format, normalize };
        let r = export::export_kit(&self.open()?, kit, Path::new(&dest), &opts).map_err(CoreError::Failed)?;
        Ok(ExportReport {
            folder: r.folder.display().to_string(),
            written: r.written.len() as u32,
            skipped: r.skipped.iter().map(|(p, why)| format!("{}: {why}", p.rsplit(['/', '\\']).next().unwrap_or(p))).collect(),
        })
    }
}

impl Library {
    fn open(&self) -> Result<Connection> {
        Ok(db::open(&self.db)?)
    }
}
