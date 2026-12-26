// Ordnerbaum der Seitenleiste: Library-Ordner und Unterordner aus den Pfaden in der Datenbank.
use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;
use std::time::Duration;

use gpui::{div, prelude::*, px, rgba, AnyElement, Context, PromptLevel, Task, UniformListScrollHandle, Window};
use rusampl_core::scan::{self, Folder};
use rusampl_core::watch;

use crate::{file_name, icon, open_db, tip, Root, DIM, HOVER, ROW_H, SELECT};

#[derive(Default)]
pub struct Folders {
    all: Vec<Folder>,
    /// Indizes in `all`, die gerade zu sehen sind.
    shown: Vec<usize>,
    open: HashSet<String>,
    /// Gewählter Ordner; die Liste zeigt nur ihn samt Unterordnern.
    pub current: Option<String>,
    scroll: UniformListScrollHandle,
    /// Ein neuer Ladevorgang ersetzt den alten, damit kein veralteter Stand gewinnt.
    task: Option<Task<()>>,
}

/// Alle Zeilen, deren Eltern aufgeklappt sind; `all` steht in Baumreihenfolge.
fn visible(all: &[Folder], open: &HashSet<String>) -> Vec<usize> {
    let mut deepest = 0;
    let mut out = Vec::new();
    for (ix, f) in all.iter().enumerate() {
        if f.depth <= deepest {
            out.push(ix);
            deepest = f.depth + usize::from(open.contains(&f.path));
        }
    }
    out
}

impl Root {
    /// Liest den Baum im Hintergrund neu; verschwindet der gewählte Ordner, gilt wieder alles.
    pub fn load_folders(&mut self, cx: &mut Context<Self>) {
        self.folders.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { scan::folders(&open_db()?).map_err(|e| e.to_string()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(all) => {
                        let f = &mut this.folders;
                        f.all = all;
                        f.shown = visible(&f.all, &f.open);
                        if f.current.as_ref().is_some_and(|c| !f.all.iter().any(|d| d.path == *c)) {
                            f.current = None;
                            this.load(Duration::ZERO, false, cx);
                        }
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        }));
    }

    fn toggle_folder(&mut self, path: String) {
        let f = &mut self.folders;
        if !f.open.remove(&path) {
            f.open.insert(path);
        }
        f.shown = visible(&f.all, &f.open);
    }

    fn select_folder(&mut self, path: String, cx: &mut Context<Self>) {
        let current = &mut self.folders.current;
        *current = (current.as_ref() != Some(&path)).then_some(path);
        self.load(Duration::ZERO, false, cx);
    }

    fn remove_folder(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Library-Ordner „{}“ entfernen?", label(&path)),
            Some(
                "Die Dateien bleiben auf der Platte. Samples in Kits, Favoriten oder mit eigenen Tags bleiben als \
                 „fehlend“. Alle anderen verschwinden aus der Library, auch eine manuell gesetzte BPM oder Tonart \
                 geht dabei verloren.",
            ),
            &["Entfernen", "Abbrechen"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.db(
                    cx,
                    move |c| watch::remove_folder(c, Path::new(&path)).map_err(|e| e.to_string()),
                    |this, _, cx| {
                        this.load(Duration::ZERO, true, cx);
                        this.load_folders(cx);
                        this.start_watching(cx);
                        if this.kits.open {
                            this.reload_kits(cx);
                        }
                    },
                );
            });
        })
        .detach();
    }

    fn render_folders(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let f = &self.folders;
        // Wie in `render_rows`: die Messzeile braucht nur eine leere Box.
        if range == (0..1) && f.shown.len() > 1 && f.scroll.0.borrow().base_handle.bounds().size.height >= ROW_H * 2. {
            return vec![div().h(ROW_H).w_full().into_any_element()];
        }
        range
            .filter_map(|row| {
                let ix = *f.shown.get(row)?;
                Some((ix, f.all.get(ix)?))
            })
            .map(|(ix, d)| {
                let selected = f.current.as_ref() == Some(&d.path);
                let arrow = match (d.children, f.open.contains(&d.path)) {
                    (false, _) => None,
                    (true, false) => Some("chevron_right"),
                    (true, true) => Some("chevron_down"),
                };
                let (open, select, remove) = (d.path.clone(), d.path.clone(), d.path.clone());
                // Element-IDs nach Index: verschachtelte Library-Ordner zeigen denselben Pfad zweimal.
                div()
                    .id(("dir", ix))
                    .h(ROW_H)
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl(px(4. + 12. * d.depth as f32))
                    .pr_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(!selected, |d| d.hover(|s| s.bg(rgba(HOVER))))
                    .when(selected, |d| d.bg(rgba(SELECT)))
                    .tooltip(tip(d.path.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.select_folder(select.clone(), cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id(("arrow", ix))
                            .flex_none()
                            .w(px(16.))
                            .h_full()
                            .flex()
                            .items_center()
                            .children(arrow.map(|a| icon(a, DIM)))
                            .when(d.children, |a| {
                                a.on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_folder(open.clone());
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(label(&d.path)))
                    .when(d.depth == 0, |row| {
                        row.child(
                            div()
                                .id(("remove", ix))
                                .flex_none()
                                .px_1()
                                .h_full()
                                .flex()
                                .items_center()
                                .rounded_md()
                                .hover(|s| s.bg(rgba(HOVER)))
                                .child(icon("close", DIM))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.remove_folder(remove.clone(), window, cx);
                                })),
                        )
                    })
                    .into_any_element()
            })
            .collect()
    }

    pub fn folder_tree(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        gpui::uniform_list("folders", self.folders.shown.len(), cx.processor(|this, range, _window, cx| this.render_folders(range, cx)))
            .track_scroll(&self.folders.scroll)
            .flex_1()
            .min_h_0()
    }
}

/// Ordnername; ohne einen (Wurzelverzeichnis) der ganze Pfad.
fn label(path: &str) -> String {
    let name = file_name(path.trim_end_matches(['/', '\\']));
    if name.is_empty() {
        path.to_string()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_parent_hides_even_open_grandchildren() {
        let f = |path: &str, depth, children| Folder { path: path.into(), depth, children };
        let all = [f("/a", 0, true), f("/a/b", 1, true), f("/a/b/c", 2, false), f("/d", 0, false)];
        let open = |paths: &[&str]| paths.iter().map(|p| p.to_string()).collect::<HashSet<_>>();
        assert_eq!(visible(&all, &open(&[])), [0, 3]);
        assert_eq!(visible(&all, &open(&["/a/b"])), [0, 3]);
        assert_eq!(visible(&all, &open(&["/a"])), [0, 1, 3]);
        assert_eq!(visible(&all, &open(&["/a", "/a/b"])), [0, 1, 2, 3]);
    }
}
