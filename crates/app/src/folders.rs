// Ordnerbaum der Seitenleiste: Library-Ordner und Unterordner aus den Pfaden in der Datenbank.
use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;
use std::time::Duration;

use gpui::{
    div, prelude::*, px, rgb, rgba, AnyElement, Context, FocusHandle, KeyDownEvent, PromptLevel, Role, ScrollStrategy, Task,
    UniformListScrollHandle, Window,
};
use rusampl_core::scan::{self, Folder};
use rusampl_core::watch;

use crate::{file_name, icon, open_db, tip, Root, DIM, HOVER, INK, ROW_H, SELECT, selection_bar, FAINT};

pub struct Folders {
    /// Der Baum ist ein einziger Tab-Halt; darin laufen die Pfeiltasten, auch zu weggescrollten Zeilen.
    focus: FocusHandle,
    /// Zeile (Index in `shown`), auf der die Tastatur steht.
    cursor: usize,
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

impl Folders {
    pub fn new(focus: FocusHandle) -> Self {
        Folders {
            focus: focus.tab_index(0).tab_stop(true),
            cursor: 0,
            all: Vec::new(),
            shown: Vec::new(),
            open: HashSet::new(),
            current: None,
            scroll: UniformListScrollHandle::default(),
            task: None,
        }
    }
}

#[derive(Debug, PartialEq)]
enum Step {
    Move(usize),
    Toggle(String),
    Select(String),
    Remove(String),
}

/// Was eine Taste im Baum bewirkt; `row` zählt in `shown`.
fn step(all: &[Folder], open: &HashSet<String>, shown: &[usize], row: usize, key: &str) -> Option<Step> {
    let f = &all[*shown.get(row)?];
    let opened = f.children && open.contains(&f.path);
    let last = shown.len() - 1;
    Some(match key {
        "up" => Step::Move(row.saturating_sub(1)),
        "down" => Step::Move((row + 1).min(last)),
        "home" => Step::Move(0),
        "end" => Step::Move(last),
        "right" if f.children && !opened => Step::Toggle(f.path.clone()),
        "right" if opened => Step::Move((row + 1).min(last)),
        "left" if opened => Step::Toggle(f.path.clone()),
        "left" => Step::Move(shown[..row].iter().rposition(|&ix| all[ix].depth < f.depth)?),
        "enter" | "space" => Step::Select(f.path.clone()),
        "delete" | "backspace" if f.depth == 0 => Step::Remove(f.path.clone()),
        _ => return None,
    })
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
                        f.cursor = f.cursor.min(f.shown.len().saturating_sub(1));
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
        self.settings.open = false;
        self.duplicates = false;
        self.similar = None;
        let current = &mut self.folders.current;
        *current = (current.as_ref() != Some(&path)).then_some(path);
        self.load(Duration::ZERO, false, cx);
    }

    fn remove_folder(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let detail = "Die Dateien bleiben auf der Platte. Samples in Kits, Favoriten und Samples mit eigenen Tags bleiben als \
                 „fehlend“ stehen. Alle anderen entfernt rusampl aus der Library, samt manuell gesetzter BPM und Tonart.";
        // GPUIs Ersatzdialog unter Linux bricht den Erklärtext nicht um, sondern schneidet ihn ab.
        let detail = if cfg!(target_os = "linux") { wrap(detail, 34) } else { detail.to_string() };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Library-Ordner „{}“ entfernen?", label(&path)),
            Some(&detail),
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

    fn tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let f = &mut self.folders;
        let Some(step) = step(&f.all, &f.open, &f.shown, f.cursor, &event.keystroke.key) else { return };
        cx.stop_propagation();
        match step {
            Step::Move(row) => {
                f.cursor = row;
                f.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            }
            Step::Toggle(path) => self.toggle_folder(path),
            Step::Select(path) => self.select_folder(path, cx),
            Step::Remove(path) => self.remove_folder(path, window, cx),
        }
        cx.notify();
    }

    fn render_folders(&mut self, range: Range<usize>, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let f = &self.folders;
        // Wie in `render_rows`: die Messzeile braucht nur eine leere Box.
        if range == (0..1) && f.shown.len() > 1 && f.scroll.0.borrow().base_handle.bounds().size.height >= ROW_H * 2. {
            return vec![div().h(ROW_H).w_full().into_any_element()];
        }
        range
            .filter_map(|row| {
                let ix = *f.shown.get(row)?;
                Some((row, ix, f.all.get(ix)?))
            })
            .map(|(row, ix, d)| {
                let cursor = row == f.cursor && f.focus.is_focused(window) && window.last_input_was_keyboard();
                let expanded = f.open.contains(&d.path);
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
                    .role(Role::TreeItem)
                    .aria_label(label(&d.path))
                    .aria_level(d.depth + 1)
                    .aria_selected(selected)
                    .when(d.children, |r| r.aria_expanded(expanded))
                    .when(cursor, |r| r.aria_active_descendant())
                    .border_1()
                    .border_color(if cursor { rgb(INK) } else { rgba(0) })
                    .relative()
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
                    .when(selected, |d| d.bg(rgba(SELECT)).child(selection_bar()))
                    .tooltip(tip(d.path.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.folders.cursor = row;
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
                            .children(arrow.map(|a| icon(a, FAINT)))
                            .when(d.children, |a| {
                                a.on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_folder(open.clone());
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(icon("folder", 0xf2b33d))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(label(&d.path)))
                    .when(d.depth == 0, |line| {
                        line.child(
                            div()
                                .id(("remove", ix))
                                .role(Role::Button)
                                .aria_label(format!("Library-Ordner {} entfernen", label(&d.path)))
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
        let rows = gpui::uniform_list("folders", self.folders.shown.len(), cx.processor(|this, range, window, cx| this.render_folders(range, window, cx)))
            .track_scroll(&self.folders.scroll)
            .flex_1()
            .min_h_0();
        div()
            .id("tree")
            .track_focus(&self.folders.focus)
            .role(Role::Tree)
            .aria_label("Library-Ordner")
            .on_key_down(cx.listener(Self::tree_key))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(rows)
    }
}

/// Bricht an Leerzeichen um, sobald eine Zeile länger als `width` Zeichen würde.
fn wrap(text: &str, width: usize) -> String {
    let (mut out, mut len) = (String::new(), 0);
    for word in text.split_whitespace() {
        let n = word.chars().count();
        if len > 0 {
            let fits = len + 1 + n <= width;
            out.push(if fits { ' ' } else { '\n' });
            len = if fits { len + 1 } else { 0 };
        }
        out.push_str(word);
        len += n;
    }
    out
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
    fn wrap_breaks_at_spaces_and_counts_characters() {
        assert_eq!(wrap("aa bb ccccccc d", 5), "aa bb\nccccccc\nd");
        assert_eq!(wrap("„ää“ öö", 7), "„ää“ öö");
    }

    #[test]
    fn arrow_keys_walk_open_close_and_delete_like_a_tree() {
        let f = |path: &str, depth, children| Folder { path: path.into(), depth, children };
        let all = [f("/a", 0, true), f("/a/b", 1, false), f("/d", 0, false)];
        let closed = HashSet::new();
        let open = HashSet::from(["/a".to_string()]);
        let go = |open: &HashSet<String>, row, key| step(&all, open, &visible(&all, open), row, key);
        assert_eq!(go(&closed, 0, "down"), Some(Step::Move(1)));
        assert_eq!(go(&closed, 1, "down"), Some(Step::Move(1)));
        assert_eq!(go(&closed, 0, "up"), Some(Step::Move(0)));
        assert_eq!(go(&closed, 0, "right"), Some(Step::Toggle("/a".into())));
        assert_eq!(go(&open, 0, "right"), Some(Step::Move(1)));
        assert_eq!(go(&open, 0, "left"), Some(Step::Toggle("/a".into())));
        assert_eq!(go(&open, 1, "left"), Some(Step::Move(0)));
        assert_eq!(go(&open, 1, "enter"), Some(Step::Select("/a/b".into())));
        assert_eq!(go(&open, 0, "delete"), Some(Step::Remove("/a".into())));
        // Nur Library-Ordner lassen sich entfernen.
        assert_eq!(go(&open, 1, "delete"), None);
        assert_eq!(go(&open, 0, "x"), None);
    }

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
