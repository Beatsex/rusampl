#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use rusampl_core::{analysis, engine::{Player, Trim}, mark, scan};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{Manager, State};

type Db = Mutex<rusqlite::Connection>;

const PEAK_BUCKETS: usize = 1000;

/// Zeile der Library-Liste: (Pfad, fehlend, Dauer in ms, Favorit, eigene Tags, Datei-Tags, BPM, Tonart, BPM manuell, Tonart manuell).
type Row = (String, bool, Option<i64>, bool, Vec<String>, String, Option<f64>, Option<String>, bool, bool);

#[tauri::command]
fn list(
    db: State<Db>,
    query: String,
    favorites_only: bool,
    tag: String,
    bpm_min: Option<f64>,
    bpm_max: Option<f64>,
    key: String,
) -> Result<Vec<Row>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let bpm = (bpm_min.is_some() || bpm_max.is_some()).then(|| (bpm_min.unwrap_or(0.0), bpm_max.unwrap_or(f64::MAX)));
    let rows = scan::list_filtered(&conn, &query, favorites_only, &tag, bpm, &key).map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|e| (e.path, e.missing, e.duration_ms, e.favorite, e.tags, e.file_tags, e.bpm, e.key, e.bpm_manual, e.key_manual)).collect())
}

#[tauri::command]
fn set_favorite(db: State<Db>, path: String, on: bool) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    mark::set_favorite(&conn, &path, on).map_err(|e| e.to_string())
}

#[tauri::command]
fn add_tag(db: State<Db>, path: String, tag: String) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    mark::add_tag(&conn, &path, &tag).map_err(|e| e.to_string())
}

#[tauri::command]
fn remove_tag(db: State<Db>, path: String, tag: String) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    mark::remove_tag(&conn, &path, &tag).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_bpm(db: State<Db>, path: String, bpm: Option<f64>) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    analysis::set_bpm(&conn, &path, bpm).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_key(db: State<Db>, path: String, key: Option<String>) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    analysis::set_key(&conn, &path, key.as_deref()).map_err(|e| e.to_string())
}

#[tauri::command]
fn peaks(path: String) -> Result<Vec<f32>, String> {
    rusampl_core::engine::peaks(&PathBuf::from(path), PEAK_BUCKETS)
}

#[tauri::command]
fn play(player: State<Player>, path: String, start: f32, end: f32, gain: f32) {
    player.play(PathBuf::from(path), Trim { start, end, gain });
}

#[tauri::command]
fn stop(player: State<Player>) {
    player.stop();
}

/// Millisekunden seit Start des laufenden Samples.
#[tauri::command]
fn position(player: State<Player>) -> Option<u64> {
    player.position().map(|d| d.as_millis() as u64)
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![list, set_favorite, add_tag, remove_tag, set_bpm, set_key, peaks, play, stop, position])
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let db_path = dir.join("library.db");
            let conn = rusampl_core::db::open(&db_path)?;
            let roots: Vec<PathBuf> = conn
                .prepare("SELECT path FROM library_folder")?
                .query_map([], |r| r.get::<_, String>(0))?
                .filter_map(Result::ok)
                .map(PathBuf::from)
                .collect();
            // Der Debouncer hält die Überwachung am Leben, solange die App läuft.
            let watcher = rusampl_core::watch::watch(&db_path, &roots, || {})?;
            app.manage(watcher);
            // Läuft bis zum Prozessende; der Thread endet mit der App.
            analysis::spawn(db_path.clone(), Default::default());
            app.manage(Mutex::new(conn));
            app.manage(Player::new());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Tauri-App konnte nicht starten");
}
