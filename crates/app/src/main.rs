// Native Oberfläche (ADR 0002): Sample-Liste als virtuelle Liste, in Häppchen aus der Datenbank geladen.
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use futures::{channel::mpsc, StreamExt};
use gpui::{
    div, prelude::*, px, rgb, size, uniform_list, AnyElement, App, Bounds, Context, Pixels, Task, TitlebarOptions,
    UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use rusampl_core::{db, scan};
use scan::Entry;

const BATCH: usize = 500;
const ROW_H: Pixels = px(28.);

/// Die geladenen Zeilen; `generation` zählt die Ladevorgänge, Häppchen älterer werden verworfen.
#[derive(Default)]
struct Rows {
    generation: u64,
    entries: Vec<Entry>,
}

impl Rows {
    fn restart(&mut self) -> u64 {
        self.generation += 1;
        self.entries.clear();
        self.generation
    }

    fn apply(&mut self, generation: u64, batch: Vec<Entry>) -> bool {
        let current = generation == self.generation;
        if current {
            self.entries.extend(batch);
        }
        current
    }
}

#[derive(Default)]
struct Root {
    rows: Rows,
    cancel: Arc<AtomicBool>,
    error: Option<String>,
    scroll: UniformListScrollHandle,
    task: Option<Task<()>>,
}

/// Dieselbe Datei wie die Tauri-App (`app_data_dir` mit Kennung `app.rusampl`).
fn db_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = PathBuf::from(std::env::var_os("APPDATA")?);
    #[cfg(not(windows))]
    let base = PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support");
    Some(base.join("app.rusampl").join("library.db"))
}

fn send_rows(cancel: &AtomicBool, tx: &mpsc::UnboundedSender<Result<Vec<Entry>, String>>) -> Result<(), String> {
    let path = db_path().ok_or("Kein Datenverzeichnis gefunden")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let conn = db::open(&path).map_err(|e| e.to_string())?;
    scan::list_batched(&conn, "", BATCH, cancel, |batch| {
        let _ = tx.unbounded_send(Ok(batch));
    })
    .map_err(|e| e.to_string())
}

impl Root {
    fn load(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        self.error = None;
        let generation = self.rows.restart();
        let cancel = self.cancel.clone();
        let (tx, mut rx) = mpsc::unbounded();
        cx.background_spawn(async move {
            if let Err(e) = send_rows(&cancel, &tx) {
                let _ = tx.unbounded_send(Err(e));
            }
        })
        .detach();
        self.task = Some(cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.next().await {
                let updated = this.update(cx, |this, cx| {
                    match msg {
                        Ok(batch) => {
                            this.rows.apply(generation, batch);
                        }
                        Err(e) => this.error = Some(e),
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    fn render_rows(&mut self, range: Range<usize>) -> Vec<AnyElement> {
        // `uniform_list` fragt je Frame Zeile 0 nur ab, um die Höhe zu messen: dafür reicht eine leere Box.
        if range == (0..1) && self.rows.entries.len() > 1 && self.scroll.0.borrow().base_handle.bounds().size.height >= ROW_H * 2. {
            return vec![div().h(ROW_H).w_full().into_any_element()];
        }
        range
            .filter_map(|ix| self.rows.entries.get(ix))
            .map(|e| {
                let name = e.path.rsplit(['/', '\\']).next().unwrap_or(&e.path).to_string();
                let secs = e.duration_ms.map(|ms| format!("{:.1} s", ms as f64 / 1000.)).unwrap_or_default();
                div()
                    .h(ROW_H)
                    .w_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .when(e.missing, |d| d.text_color(rgb(0x6e6e73)))
                    .child(div().overflow_hidden().whitespace_nowrap().child(name))
                    .child(div().flex_none().text_color(rgb(0x8e8e93)).child(secs))
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for Root {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.rows.entries.len();
        let status = self.error.clone().unwrap_or_else(|| format!("{count} Samples"));
        div()
            .size_full()
            .bg(rgb(0x1c1c1e))
            .text_color(rgb(0xffffff))
            .flex()
            .flex_col()
            .child(
                uniform_list("samples", count, cx.processor(|this, range, _window, _cx| this.render_rows(range)))
                    .track_scroll(&self.scroll)
                    .flex_1(),
            )
            .child(div().px_3().py_1().text_color(rgb(0x8e8e93)).child(status))
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1100.), px(700.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("rusampl".into()), ..Default::default() }),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|cx| {
                    let mut root = Root::default();
                    root.load(cx);
                    root
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str) -> Entry {
        Entry {
            path: path.into(),
            missing: false,
            duration_ms: None,
            favorite: false,
            tags: Vec::new(),
            file_tags: String::new(),
            bpm: None,
            key: None,
            bpm_manual: false,
            key_manual: false,
        }
    }

    #[test]
    fn stale_batches_do_not_change_the_list() {
        let mut rows = Rows::default();
        let old = rows.restart();
        let new = rows.restart();
        assert!(rows.apply(new, vec![entry("neu.wav")]));
        assert!(!rows.apply(old, vec![entry("alt.wav")]));
        assert_eq!(rows.entries, vec![entry("neu.wav")]);
    }
}
