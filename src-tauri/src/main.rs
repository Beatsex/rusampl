#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use tauri::Manager;

fn main() {
    tauri::Builder::default()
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
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Tauri-App konnte nicht starten");
}
