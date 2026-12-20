#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use rusampl_core::{engine::{Player, Trim}, scan};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{Manager, State};

type Db = Mutex<rusqlite::Connection>;

const PEAK_BUCKETS: usize = 1000;

/// Library-Liste oder Suchtreffer als (Pfad, fehlend, Dauer in ms).
#[tauri::command]
fn list(db: State<Db>, query: String) -> Result<Vec<(String, bool, Option<i64>)>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let rows = scan::list(&conn, &query).map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|e| (e.path, e.missing, e.duration_ms)).collect())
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
        .invoke_handler(tauri::generate_handler![list, peaks, play, stop, position])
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
            app.manage(Mutex::new(conn));
            app.manage(Player::new());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Tauri-App konnte nicht starten");
}
