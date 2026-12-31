// Native Oberfläche (ADR 0002): virtuelle Sample-Liste mit Filtern, Seitenleiste, Detail-Deck und Kits.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod detail;
mod folders;
mod glass;
mod kits;
mod layout;
mod mini;
mod settings;

use std::borrow::Cow;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::{channel::mpsc, StreamExt};
use gpui::{
    ExternalDragPayload, FileDragPaths, Role, Toggled,
    actions, div, prelude::*, px, rgb, rgba, size, svg, uniform_list, AnyElement, AnyView, App, AssetSource, Bounds, Context, Div,
    FocusHandle, FontWeight, KeyBinding, KeyContext, KeyDownEvent, MouseButton, PathPromptOptions, Pixels, ScrollStrategy,
    SharedString, Stateful, Svg, Task, TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowControlArea, WindowOptions,
};
use rusampl_core::engine::{Player, Trim};
use rusampl_core::export;
use rusampl_core::rusqlite::Connection;
use rusampl_core::{analysis, db, mark, scan, watch};
use layout::Pane;
use scan::{Entry, View};

const BATCH: usize = 500;
const ROW_H: Pixels = px(30.);
const DEBOUNCE: Duration = Duration::from_millis(120);

// Dunkle Palette von rustyfiles, deckend gerechnet: flache, fast schwarze Flächen, feine Linien, drei Textstufen.
pub const BG: u32 = 0x1c1c1c;
pub const PANEL: u32 = 0x181818;
pub const CARD: u32 = 0x262626;
pub const FIELD: u32 = 0x141414;
pub const LINE: u32 = 0x2c2c2c;
pub const INK: u32 = 0xf0f0f0;
pub const DIM: u32 = 0xb0b0b0;
pub const FAINT: u32 = 0x808080;
// Vics Akzentfarbe aus rustyfiles.
pub const ACC: u32 = 0x8764b8;
pub const ACC_TEXT: u32 = 0xffffff;
pub const BAD: u32 = 0xff99a4;
pub const HOVER: u32 = 0xffffff0f;
pub const SELECT: u32 = 0xffffff16;
/// Füllung ruhender Knöpfe.
pub const TILE: u32 = 0xffffff0d;
/// Eigene Titelleiste nur unter Windows; macOS behält seine Ampel-Knöpfe in der Systemleiste.
const CUSTOM_TITLEBAR: bool = cfg!(windows);

/// Zeigt den Namen am Mauszeiger, während eine Datei oder ein Ordner gezogen wird.
struct DragLabel(SharedString);

impl gpui::Render for DragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px_2().py_1().rounded_md().bg(rgb(CARD)).text_color(rgb(INK)).child(self.0.clone())
    }
}

/// Macht ein Element zur Quelle eines Datei-Drags nach außen (Windows, macOS, Wayland).
pub fn drag_out(d: Stateful<Div>, path: PathBuf, folder: bool) -> Stateful<Div> {
    let name: SharedString = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned().into();
    d.on_drag(path, move |_, _, _, cx| cx.new(|_| DragLabel(name.clone())))
        .external_drag_payload(move |p: &PathBuf, _, _| Some(ExternalDragPayload::Files(FileDragPaths::new([(p.clone(), folder)]))))
}

/// Wie `drag_out`, aber gezogen wird der markierte Ausschnitt; die Datei entsteht erst,
/// wenn der Zeiger das Fenster verlässt.
// shortcut: dekodiert dabei auf dem UI-Thread (Loops: kurz), bei spürbarem Haken vorab im Hintergrund schreiben.
pub fn drag_clip(d: Stateful<Div>, path: PathBuf, trim: Trim) -> Stateful<Div> {
    let name: SharedString = format!("Bereich aus {}", file_name(&path.to_string_lossy())).into();
    d.on_drag(path, move |_, _, _, cx| cx.new(|_| DragLabel(name.clone()))).external_drag_payload(
        move |p: &PathBuf, _, _| match export::clip(p, trim, &export::clips_dir(&db_path()?)) {
            Ok(out) => Some(ExternalDragPayload::Files(FileDragPaths::new([(out, false)]))),
            Err(e) => {
                eprintln!("{e}");
                None
            }
        },
    )
}

/// Die Symbole der Seitenleiste, in die exe eingebettet.
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let svg: &'static str = match path {
            "wave" => include_str!("../assets/wave.svg"),
            "star" => include_str!("../assets/star.svg"),
            "grid" => include_str!("../assets/grid.svg"),
            "play" => include_str!("../assets/play.svg"),
            "folder" => include_str!("../assets/folder.svg"),
            "star_filled" => include_str!("../assets/star_filled.svg"),
            "chevron_right" => include_str!("../assets/chevron_right.svg"),
            "chevron_down" => include_str!("../assets/chevron_down.svg"),
            "close" => include_str!("../assets/close.svg"),
            "music" => include_str!("../assets/music.svg"),
            "search" => include_str!("../assets/search.svg"),
            "minus" => include_str!("../assets/minus.svg"),
            "square" => include_str!("../assets/square.svg"),
            "copy" => include_str!("../assets/copy.svg"),
            "settings" => include_str!("../assets/settings.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(svg.as_bytes())))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

actions!(rusampl, [Next, Prev, Play, Escape, FocusSearch, Submit, TabNext, TabPrev, Favorite]);

/// Alle Textfelder; der Wert steht in `Root::texts`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Field {
    Query,
    Tag,
    BpmMin,
    BpmMax,
    Key,
    NewTag,
    Bpm,
    ManKey,
    KitName,
    NewKit,
    NewCat,
    Dest,
    TrackBpm,
    TrackKey,
    TplKit,
    TplGlobal,
}
const FIELDS: usize = Field::TplGlobal as usize + 1;

impl Field {
    fn filters(self) -> bool {
        matches!(self, Field::Query | Field::Tag | Field::BpmMin | Field::BpmMax | Field::Key)
    }
}

struct Filter {
    query: String,
    favorites: bool,
    tag: String,
    bpm: Option<(f64, f64)>,
    key: String,
    folder: String,
    duplicates: bool,
    similar: Option<String>,
}

/// BPM-Bereich aus den beiden Feldern; eine leere Grenze ist offen.
fn bpm_range(min: &str, max: &str) -> Option<(f64, f64)> {
    let parse = |s: &str| s.trim().replace(',', ".").parse::<f64>().ok();
    let (lo, hi) = (parse(min), parse(max));
    (lo.is_some() || hi.is_some()).then(|| (lo.unwrap_or(0.0), hi.unwrap_or(f64::MAX)))
}

/// BPM mit einer Nachkommastelle, wie in Liste und Detailfeld.
pub fn bpm_text(bpm: f64) -> String {
    ((bpm * 10.).round() / 10.).to_string()
}

/// Die geladenen Zeilen; `generation` zählt die Ladevorgänge, Häppchen älterer werden verworfen.
#[derive(Default)]
struct Rows {
    generation: u64,
    /// Die alten Zeilen bleiben bis zum ersten Häppchen stehen, damit nichts flackert.
    stale: bool,
    entries: Vec<Entry>,
}

impl Rows {
    fn restart(&mut self) -> u64 {
        self.generation += 1;
        self.stale = true;
        self.generation
    }

    /// Übernimmt ein Häppchen und liefert die Auswahl danach; `None`: veraltet, nichts geändert.
    /// Bei `keep` wird die jetzt gewählte Zeile gesucht, nicht die beim Ladebeginn gewählte.
    fn apply(&mut self, generation: u64, batch: Vec<Entry>, selected: Option<usize>, keep: bool) -> Option<Option<usize>> {
        if generation != self.generation {
            return None;
        }
        if !std::mem::take(&mut self.stale) {
            self.entries.extend(batch);
            return Some(selected);
        }
        let old = std::mem::replace(&mut self.entries, batch);
        let kept = selected.filter(|_| keep).and_then(|ix| old.get(ix));
        Some(kept.and_then(|k| self.entries.iter().position(|e| e.path == k.path)))
    }
}

/// Ein Tastendruck im Textfeld; `false`: der Text blieb gleich (Pfeil, Tab, F-Taste).
fn edit(text: &mut String, key: &str, typed: Option<&str>) -> bool {
    if key == "backspace" {
        return text.pop().is_some();
    }
    let before = text.len();
    text.extend(typed.unwrap_or_default().chars().filter(|c| !c.is_control()));
    text.len() != before
}

pub struct Root {
    rows: Rows,
    pub texts: [String; FIELDS],
    /// Feld mit Tastatureingabe; `None`: die Tasten gehören Liste und Pads.
    pub active: Option<Field>,
    favorites: bool,
    pub duplicates: bool,
    /// Bezugssample von „Klingt ähnlich“.
    pub similar: Option<String>,
    /// Größe vor dem Mini-Fenster; `None`: großes Fenster.
    pub full_size: Option<gpui::Size<gpui::Pixels>>,
    pub auto: bool,
    pub selected: Option<usize>,
    pub player: Player,
    focus: FocusHandle,
    cancel: Arc<AtomicBool>,
    pub error: Option<String>,
    scroll: UniformListScrollHandle,
    task: Option<Task<()>>,
    watcher: Option<Box<dyn std::any::Any>>,
    watch_task: Option<Task<()>>,
    pub detail: detail::Detail,
    pub kits: kits::Kits,
    folders: folders::Folders,
    layout: layout::Layout,
    settings: settings::Settings,
}

/// Dieselbe Datei wie die Tauri-App (`app_data_dir` mit Kennung `app.rusampl`).
fn db_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = PathBuf::from(std::env::var_os("APPDATA")?);
    #[cfg(not(windows))]
    let base = PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support");
    Some(base.join("app.rusampl").join("library.db"))
}

fn open_db() -> Result<Connection, String> {
    let path = db_path().ok_or("Kein Datenverzeichnis gefunden")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    db::open(&path).map_err(|e| e.to_string())
}

fn send_rows(f: &Filter, cancel: &AtomicBool, tx: &mpsc::UnboundedSender<Result<Vec<Entry>, String>>) -> Result<(), String> {
    let conn = open_db()?;
    let view = match &f.similar {
        Some(path) => View::Similar(path),
        None if f.duplicates => View::Duplicates,
        None => View::All,
    };
    scan::list_batched(&conn, &f.query, f.favorites, &f.tag, f.bpm, &f.key, &f.folder, view, BATCH, cancel, |batch| {
        let _ = tx.unbounded_send(Ok(batch));
    })
    .map_err(|e| e.to_string())?;
    // Leeres Schluss-Häppchen: auch null Treffer ersetzen die alte Liste.
    let _ = tx.unbounded_send(Ok(Vec::new()));
    Ok(())
}

pub fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// Tooltip mit vollem Pfad.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px_2().py_1().rounded_md().bg(rgb(INK)).text_color(rgb(BG)).text_size(px(12.)).child(self.0.clone())
    }
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

/// Symbol in Textgröße; SVG erbt die Textfarbe nicht.
pub fn icon(name: &'static str, color: u32) -> Svg {
    svg().path(name).size(px(12.)).flex_none().text_color(rgb(color))
}

/// Kurzer Akzentbalken links an der gewählten Zeile, wie in rustyfiles; die Zeile muss `relative` sein.
pub fn selection_bar() -> Div {
    div().absolute().left_0().top(px(8.)).bottom(px(8.)).w(px(3.)).rounded_full().bg(rgb(ACC))
}

/// Titelleiste: Name zum Ziehen, rechts die Fensterknöpfe, die Windows selbst bedient.
fn titlebar(maximized: bool) -> Div {
    let caption = |id: &'static str, name: &'static str, area, hover: u32| {
        div()
            .id(id)
            .w(px(46.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .hover(move |s| s.bg(rgba(hover)))
            .window_control_area(area)
            .child(icon(name, INK))
    };
    div()
        .h(px(32.))
        .flex_none()
        .flex()
        .child(
            div()
                .flex_1()
                .h_full()
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .text_color(rgb(DIM))
                .window_control_area(WindowControlArea::Drag)
                .child(icon("wave", ACC))
                .child("rusampl"),
        )
        .child(caption("min", "minus", WindowControlArea::Min, 0xffffff17))
        .child(caption("max", if maximized { "copy" } else { "square" }, WindowControlArea::Max, 0xffffff17))
        .child(caption("close", "close", WindowControlArea::Close, 0xc42b1cff))
}

/// Per Tab erreichbar (Enter und Leertaste lösen den Klick aus), für Screenreader benannt.
/// Den sichtbaren Fokus zeigt der Rand, den das Element deshalb haben muss.
pub fn tabbable(d: Stateful<Div>, role: Role, label: impl Into<SharedString>) -> Stateful<Div> {
    d.tab_index(0).focus_visible(|s| s.border_color(rgb(INK))).role(role).aria_label(label)
}

/// Knopf oder Chip; `on` hebt den gewählten Zustand hervor.
pub fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &mut Context<Root>,
    action: impl Fn(&mut Root, &mut Window, &mut Context<Root>) + 'static,
) -> Stateful<Div> {
    let (id, label): (SharedString, SharedString) = (id.into(), label.into());
    let chip = div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(3.))
        .rounded_md()
        .cursor_pointer()
        .border_1()
        .border_color(if on { rgb(ACC) } else { rgba(0xffffff14) })
        .bg(if on { rgb(ACC) } else { rgba(TILE) })
        .text_color(if on { rgb(ACC_TEXT) } else { rgb(INK) })
        .hover(move |s| if on { s.border_color(rgb(INK)) } else { s.bg(rgba(SELECT)) })
        .active(|s| s.opacity(0.7))
        .child(label.clone())
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            action(this, window, cx);
            cx.notify();
        }));
    tabbable(chip, Role::Button, label)
}

impl Root {
    fn new(cx: &mut Context<Self>) -> Self {
        let mut root = Root {
            rows: Rows::default(),
            texts: Default::default(),
            active: Some(Field::Query),
            favorites: false,
            duplicates: false,
            similar: None,
            full_size: None,
            auto: true,
            selected: None,
            player: Player::new(),
            focus: cx.focus_handle(),
            cancel: Arc::default(),
            error: None,
            scroll: UniformListScrollHandle::default(),
            task: None,
            watcher: None,
            watch_task: None,
            detail: detail::Detail::default(),
            kits: kits::Kits::default(),
            folders: folders::Folders::new(cx.focus_handle()),
            layout: layout::Layout::default(),
            settings: settings::Settings::default(),
        };
        if let Some(path) = db_path() {
            // Läuft bis zum Prozessende; der Thread endet mit der App.
            analysis::spawn(path, Default::default());
        }
        root.load(Duration::ZERO, false, cx);
        root.load_settings(cx);
        root.load_folders(cx);
        root.start_watching(cx);
        root.db(cx, |c| scan::rescan(c).map_err(|e| e.to_string()), |this, _, cx| {
            this.load(Duration::ZERO, true, cx);
            this.load_folders(cx);
        });
        root
    }

    pub fn text(&self, f: Field) -> &str {
        &self.texts[f as usize]
    }

    pub fn entry(&self) -> Option<&Entry> {
        self.rows.entries.get(self.selected?)
    }

    /// Wechselt das Feld mit Tastatureingabe. Vorlagen gelten wie im Webformular beim Verlassen.
    pub fn set_active(&mut self, f: Option<Field>, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.active, f);
        if let Some(t @ (Field::TplKit | Field::TplGlobal)) = old.filter(|o| Some(*o) != f) {
            self.submit_kit(t, cx);
        }
    }

    /// Führt `job` mit eigener Verbindung im Hintergrund aus; SQLite nie auf dem UI-Thread.
    pub fn db<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        job: impl FnOnce(&mut Connection) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { job(&mut open_db()?) }).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(value) => {
                        this.error = None;
                        done(this, value, cx)
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Auswahldialog des Systems für eine Datei (`files`) oder einen Ordner; `done` bekommt den gewählten Pfad.
    pub fn pick_path(&mut self, files: bool, cx: &mut Context<Self>, done: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files, directories: !files, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(dir) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| {
                done(this, dir, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn start_watching(&mut self, cx: &mut Context<Self>) {
        let (tx, mut rx) = mpsc::unbounded();
        self.watch_task = Some(cx.spawn(async move |this, cx| {
            let watcher = cx
                .background_spawn(async move {
                    let path = db_path().ok_or("Kein Datenverzeichnis gefunden")?;
                    let roots: Vec<PathBuf> = open_db()?
                        .prepare("SELECT path FROM library_folder")
                        .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>())
                        .map_err(|e| e.to_string())?
                        .into_iter()
                        .map(PathBuf::from)
                        .collect();
                    watch::watch(&path, &roots, move || {
                        let _ = tx.unbounded_send(());
                    })
                    .map_err(|e| e.to_string())
                })
                .await;
            let updated = this.update(cx, |this, cx| match watcher {
                Ok(w) => this.watcher = Some(Box::new(w)),
                Err(e) => {
                    this.error = Some(e);
                    cx.notify();
                }
            });
            if updated.is_err() {
                return;
            }
            while rx.next().await.is_some() {
                let reload = this.update(cx, |this, cx| {
                    this.load(Duration::ZERO, true, cx);
                    this.load_folders(cx);
                });
                if reload.is_err() {
                    break;
                }
            }
        }));
    }

    /// Die Tauri-App hat keinen Weg, Ordner aufzunehmen; ohne ihn bliebe die native Library leer.
    fn add_folder(&mut self, cx: &mut Context<Self>) {
        self.pick_path(false, cx, |this, dir, cx| {
            this.error = Some(format!("Scanne {} …", dir.display()));
            this.db(
                cx,
                move |c| scan::scan_folder(c, &dir).map_err(|e| e.to_string()),
                |this, _, cx| {
                    this.load(Duration::ZERO, true, cx);
                    this.load_folders(cx);
                    this.start_watching(cx);
                },
            );
        });
    }

    /// Lädt nach `delay` neu; ein weiterer Aufruf bricht den laufenden ab. `keep` behält die Auswahl.
    pub fn load(&mut self, delay: Duration, keep: bool, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        let generation = self.rows.restart();
        let cancel = self.cancel.clone();
        let filter = Filter {
            query: self.text(Field::Query).to_string(),
            favorites: self.favorites,
            tag: self.text(Field::Tag).to_string(),
            bpm: bpm_range(self.text(Field::BpmMin), self.text(Field::BpmMax)),
            key: self.text(Field::Key).to_string(),
            folder: self.folders.current.clone().unwrap_or_default(),
            duplicates: self.duplicates,
            similar: self.similar.clone(),
        };
        let (tx, mut rx) = mpsc::unbounded();
        // Ein ersetzter Task wird verworfen, die Abfrage startet dann gar nicht erst.
        self.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            cx.background_spawn(async move {
                if let Err(e) = send_rows(&filter, &cancel, &tx) {
                    let _ = tx.unbounded_send(Err(e));
                }
            })
            .detach();
            // Beim Behalten wird erst getauscht, wenn alles da ist: Scrollposition und Auswahl bleiben stehen.
            let mut held = Vec::new();
            while let Some(msg) = rx.next().await {
                let (msg, done) = match msg {
                    Ok(batch) if keep && !batch.is_empty() => {
                        held.extend(batch);
                        continue;
                    }
                    Ok(_) if keep => (Ok(std::mem::take(&mut held)), true),
                    Ok(batch) => {
                        let done = batch.is_empty();
                        (Ok(batch), done)
                    }
                    Err(e) => (Err(e), true),
                };
                let updated = this.update(cx, |this, cx| {
                    match msg {
                        Ok(batch) => this.apply_batch(generation, batch, keep, done, cx),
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

    fn apply_batch(&mut self, generation: u64, batch: Vec<Entry>, keep: bool, done: bool, cx: &mut Context<Self>) {
        let first = self.rows.stale;
        let Some(selected) = self.rows.apply(generation, batch, self.selected, keep) else { return };
        self.selected = selected;
        if first {
            if !keep {
                self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
            self.fill_fields();
        }
        // Auswahl weggefiltert: Wellenform, Trim und Felder des alten Samples verschwinden.
        if done && self.selected.is_none() {
            self.clear_detail();
        } else if done && keep {
            // Die Überwachung hat neu geladen: die Datei der Auswahl kann sich geändert haben.
            self.load_wave(cx);
        }
        cx.notify();
    }

    /// Wählt Zeile `ix`; dieselbe Zeile noch einmal behält den Trim.
    fn select(&mut self, ix: usize, play: bool, cx: &mut Context<Self>) {
        if ix >= self.rows.entries.len() {
            return;
        }
        if self.selected != Some(ix) {
            self.selected = Some(ix);
            self.show_detail(cx);
        }
        if play {
            self.play_selected();
        } else {
            self.player.stop();
        }
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn toggle_favorite(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(e) = self.rows.entries.get(ix) else { return };
        let (path, on) = (e.path.clone(), !e.favorite);
        self.db(
            cx,
            move |c| mark::set_favorite(c, &path, on).map_err(|e| e.to_string()),
            |this, _, cx| this.load(Duration::ZERO, true, cx),
        );
    }

    fn changed(&mut self, field: Field, cx: &mut Context<Self>) {
        if field.filters() {
            self.settings.open = false;
            self.load(DEBOUNCE, false, cx);
        } else if field == Field::Dest {
            self.save_settings(cx);
        }
    }

    fn next(&mut self, _: &Next, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.rows.entries.len().saturating_sub(1);
        self.select(self.selected.map_or(0, |ix| (ix + 1).min(last)), self.auto, cx);
    }

    fn prev(&mut self, _: &Prev, _: &mut Window, cx: &mut Context<Self>) {
        self.select(self.selected.map_or(0, |ix| ix.saturating_sub(1)), self.auto, cx);
    }

    fn play(&mut self, _: &Play, _: &mut Window, cx: &mut Context<Self>) {
        self.select(self.selected.unwrap_or(0), true, cx);
    }

    fn escape(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        self.player.stop();
        match self.active {
            Some(Field::Query) if !self.text(Field::Query).is_empty() => {
                self.texts[Field::Query as usize].clear();
                self.changed(Field::Query, cx);
            }
            Some(_) => self.set_active(None, cx),
            // Vom Bedienelement zurück zu Liste und Pads.
            None => {
                self.settings.open = false;
                window.focus(&self.focus, cx)
            }
        }
        cx.notify();
    }

    fn focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        // Sonst bliebe der Fokus auf einem Bedienelement, und Enter würde es auslösen.
        window.focus(&self.focus, cx);
        self.settings.open = false;
        self.set_active(Some(Field::Query), cx);
        cx.notify();
    }

    fn tab_next(&mut self, _: &TabNext, window: &mut Window, cx: &mut Context<Self>) {
        self.set_active(None, cx);
        window.focus_next(cx);
        cx.notify();
    }

    fn tab_prev(&mut self, _: &TabPrev, window: &mut Window, cx: &mut Context<Self>) {
        self.set_active(None, cx);
        window.focus_prev(cx);
        cx.notify();
    }

    fn favorite(&mut self, _: &Favorite, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.selected.filter(|_| !self.settings.open) {
            self.toggle_favorite(ix, cx);
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        match self.active {
            Some(f @ (Field::NewTag | Field::Bpm | Field::ManKey)) => self.submit_detail(f, cx),
            // Tempo und Tonart des Tracks: Enter lässt die Auswahl gleich so klingen.
            Some(Field::TrackBpm | Field::TrackKey) => {
                self.set_active(None, cx);
                self.play_selected();
            }
            Some(f) => self.submit_kit(f, cx),
            None => {}
        }
        cx.notify();
    }

    /// Texteingabe und Pad-Tasten; Navigation läuft über die Aktionen.
    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let mods = key.modifiers;
        // AltGr meldet Windows als Strg+Alt: das ist Texteingabe ({, @, \), kein Kürzel.
        let command = (mods.control || mods.platform) && !mods.alt;
        let Some(f) = self.active else {
            // Pad-Tasten: nur bei offener Kit-Ansicht und nicht beim Tippen; Halten löst nicht erneut aus.
            if self.kits.open && !self.settings.open && !command && !mods.alt && !event.is_held {
                self.tap_key(&key.key);
            }
            return;
        };
        // shortcut: eigene Textfelder ohne Cursor, Markierung und IME; ein echtes Eingabefeld, wenn das stört.
        let typed = match key.key.as_str() {
            "v" if command => cx.read_from_clipboard().and_then(|c| c.text()),
            _ if command => None,
            _ => key.key_char.clone(),
        };
        if edit(&mut self.texts[f as usize], &key.key, typed.as_deref()) {
            self.changed(f, cx);
            cx.notify();
        }
    }

    pub fn field(&self, f: Field, hint: &'static str, width: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.active == Some(f);
        let value = self.text(f);
        let (text, color) = match (value.is_empty(), active) {
            (true, false) => (hint.to_string(), DIM),
            (true, true) => (format!("▏{hint}"), DIM),
            (false, true) => (format!("{value}▏"), INK),
            (false, false) => (value.to_string(), INK),
        };
        let name = hint.trim_end_matches([' ', '⏎']);
        let value = value.to_string();
        let field = div()
            .id(("field", f as usize))
            .w(px(width))
            .flex_none()
            .px_2()
            .py(px(3.))
            .rounded_md()
            .overflow_hidden()
            .whitespace_nowrap()
            .cursor_text()
            .bg(rgb(FIELD))
            .border_1()
            .border_color(if active { rgb(ACC) } else { rgb(LINE) })
            .text_color(rgb(color))
            .child(text)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.set_active(Some(f), cx);
                cx.notify();
            }));
        tabbable(field, Role::TextInput, name).aria_value(value)
    }

    /// Bei Doppelten steht der Ordner dabei, sonst sähen beide Zeilen gleich aus.
    fn row_name(&self, path: &str) -> String {
        let name = file_name(path);
        match std::path::Path::new(path).parent().filter(|_| self.duplicates) {
            Some(dir) => format!("{name}  ·  {}", dir.display()),
            None => name,
        }
    }

    fn render_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // `uniform_list` fragt je Frame Zeile 0 nur ab, um die Höhe zu messen: dafür reicht eine leere Box.
        if range == (0..1) && self.rows.entries.len() > 1 && self.scroll.0.borrow().base_handle.bounds().size.height >= ROW_H * 2. {
            return vec![div().h(ROW_H).w_full().into_any_element()];
        }
        range
            .filter_map(|ix| Some((ix, self.rows.entries.get(ix)?)))
            .map(|(ix, e)| {
                let selected = self.selected == Some(ix);
                let manual = |m: bool| if m { "*" } else { "" };
                let info = [
                    e.bpm.map(|b| format!("{}{}", bpm_text(b), manual(e.bpm_manual))),
                    e.key.as_ref().map(|k| format!("{k}{}", manual(e.key_manual))),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(", ");
                let secs = e.duration_ms.map(|ms| format!("{:.1} s", ms as f64 / 1000.)).unwrap_or_default();
                div()
                    .id(ix)
                    .role(Role::ListBoxOption)
                    .aria_label(format!(
                        "{}{}{}",
                        file_name(&e.path),
                        if e.favorite { ", Favorit" } else { "" },
                        if e.missing { ", fehlt" } else { "" }
                    ))
                    .aria_selected(selected)
                    .when(selected, |d| d.aria_active_descendant())
                    .relative()
                    .h(ROW_H)
                    .w_full()
                    .px_3()
                    .gap_2()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .when(!selected, |d| d.hover(|s| s.bg(rgba(HOVER))))
                    .when(selected, |d| d.bg(rgba(SELECT)).child(selection_bar()))
                    .when(e.missing, |d| d.opacity(0.7).line_through())
                    .tooltip(tip(e.path.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_active(None, cx);
                        this.select(ix, this.auto, cx)
                    }))
                    .child(
                        div()
                            .id(("fav", ix))
                            .role(Role::Button)
                            .aria_label("Favorit")
                            .aria_toggled(if e.favorite { Toggled::True } else { Toggled::False })
                            .flex_none()
                            .w(px(20.))
                            .child(if e.favorite { icon("star_filled", ACC) } else { icon("star", DIM) })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_favorite(ix, cx)
                            })),
                    )
                    .child(icon("music", 0xff9f0a))
                    .children(columns(self.row_name(&e.path), e.tags.join(", "), info, secs, self.full_size.is_some()))
                    // Aus dem Fenster gezogen wird die echte Datei abgelegt, etwa in eine DAW.
                    .when(!e.missing, |d| drag_out(d, PathBuf::from(&e.path), false))
                    .into_any_element()
            })
            .collect()
    }

    fn show_favorites(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.open = false;
        if self.favorites != on || self.duplicates {
            self.favorites = on;
            self.duplicates = false;
            self.load(Duration::ZERO, false, cx);
        }
    }

    /// Dateien, deren Inhalt mehrfach vorkommt, aus der ganzen Library.
    fn show_duplicates(&mut self, cx: &mut Context<Self>) {
        self.settings.open = false;
        if !self.duplicates || self.similar.is_some() {
            (self.duplicates, self.favorites, self.folders.current, self.similar) = (true, false, None, None);
            self.load(Duration::ZERO, false, cx);
        }
    }

    /// Die Library nach Klangnähe zu `path`; Suche und Filter wirken weiter.
    pub fn show_similar(&mut self, path: String, cx: &mut Context<Self>) {
        (self.duplicates, self.similar) = (false, Some(path));
        // Die Auswahl bleibt (sie steht jetzt oben), samt Deck.
        self.load(Duration::ZERO, true, cx);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// Alles, was das Mini-Fenster nicht zeigt: Ordner, Favoriten und die Filterfelder.
    fn clear_filters(&mut self, cx: &mut Context<Self>) {
        for f in [Field::Tag, Field::BpmMin, Field::BpmMax, Field::Key] {
            self.texts[f as usize].clear();
        }
        (self.favorites, self.folders.current) = (false, None);
        self.load(Duration::ZERO, false, cx);
    }

    /// „Alle Samples": weder Ordner noch Favoriten.
    fn show_all(&mut self, cx: &mut Context<Self>) {
        self.settings.open = false;
        if self.favorites || self.duplicates || self.similar.is_some() || self.folders.current.is_some() {
            self.favorites = false;
            self.duplicates = false;
            self.similar = None;
            self.folders.current = None;
            self.load(Duration::ZERO, false, cx);
        }
    }

    fn sidebar(&mut self, width: f32, cx: &mut Context<Self>) -> Div {
        let auto = if self.auto { "Auto-Play: an" } else { "Auto-Play: aus" };
        div()
            .w(px(width))
            .flex_none()
            .flex()
            .flex_col()
            .min_h_0()
            .gap_1()
            .child(nav("all", "wave", "Alle Samples", !self.settings.open && !self.favorites && !self.duplicates && self.similar.is_none() && self.folders.current.is_none(), cx, |this, _, cx| this.show_all(cx)))
            .child(nav("favonly", "star", "Favoriten", !self.settings.open && self.favorites, cx, |this, _, cx| this.show_favorites(true, cx)))
            .child(nav("dups", "copy", "Doppelte", !self.settings.open && self.duplicates, cx, |this, _, cx| this.show_duplicates(cx)))
            .child(nav("kits", "grid", "Kits", false, cx, |this, _, cx| this.toggle_kits(cx)).when(self.kits.open && !self.settings.open, |d| d.text_color(rgb(ACC))))
            .child(div().flex_none().px_3().pt_2().text_size(px(11.)).text_color(rgb(FAINT)).child("Ordner"))
            .child(self.folder_tree(cx))
            .child(div().flex_none().mx_2().h(px(1.)).bg(rgb(LINE)))
            .child(nav("auto", "play", auto, false, cx, |this, _, cx| this.toggle_auto(cx)))
            .child(nav("folder", "folder", "Ordner hinzufügen", false, cx, |this, _, cx| this.add_folder(cx)))
            .child(nav("mini", "copy", "Mini-Fenster", false, cx, |this, window, cx| this.toggle_mini(window, cx)))
            .child(nav("settings", "settings", "Einstellungen", self.settings.open, cx, |this, _, cx| this.toggle_settings(cx)))
    }

    /// Leere Liste: sagen, was als Nächstes zu tun ist.
    fn empty(&mut self, cx: &mut Context<Self>) -> Div {
        let filtered = self.favorites
            || self.similar.is_some()
            || self.duplicates
            || self.folders.current.is_some()
            || [Field::Query, Field::Tag, Field::BpmMin, Field::BpmMax, Field::Key].into_iter().any(|f| !self.text(f).is_empty());
        let typed = [Field::Query, Field::Tag, Field::BpmMin, Field::BpmMax, Field::Key].into_iter().any(|f| !self.text(f).is_empty())
            || self.favorites
            || self.folders.current.is_some();
        let (title, hint) = if typed {
            ("Nichts gefunden", "Suche kürzen oder Filter leeren.")
        } else if self.similar.is_some() {
            ("Noch nichts zum Vergleichen", "Der Klang wird im Hintergrund erfasst (stumme Dateien nie). Gleich noch einmal versuchen.")
        } else if self.duplicates {
            ("Keine doppelten Dateien", "Jede Datei in der Library gibt es nur einmal.")
        } else if filtered {
            ("Nichts gefunden", "Suche kürzen oder Filter leeren.")
        } else {
            ("Noch keine Samples", "Wähle einen Ordner. Die Dateien bleiben, wo sie sind.")
        };
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(20.)).child(title))
            .child(div().text_color(rgb(DIM)).child(hint))
            .when(!filtered, |d| d.child(button("first-folder", "Ordner hinzufügen", true, cx, |this, _, cx| this.add_folder(cx))))
    }
}

/// Eintrag der Seitenleiste; gewählt: ruhige Pille mit Rand, wie in rustyfiles.
fn nav(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    on: bool,
    cx: &mut Context<Root>,
    action: impl Fn(&mut Root, &mut Window, &mut Context<Root>) + 'static,
) -> Stateful<Div> {
    let item = div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .h(px(32.))
        .px_3()
        .rounded_full()
        .border_1()
        .border_color(rgba(0x00000000))
        .cursor_pointer()
        .when(!on, |d| d.hover(|s| s.bg(rgba(HOVER))))
        .when(on, |d| d.bg(rgba(SELECT)).border_color(rgba(0xffffff30)))
        .active(|s| s.opacity(0.7))
        .child(svg().path(icon).size(px(16.)).flex_none().text_color(rgb(ACC)))
        .child(label)
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            action(this, window, cx);
            cx.notify();
        }));
    tabbable(item, Role::Button, label).aria_toggled(if on { Toggled::True } else { Toggled::False })
}

/// Name, Tags, BPM/Tonart und Dauer; Kopfzeile und Zeilen teilen die Breiten.
fn columns(name: String, tags: String, info: String, secs: String, mini: bool) -> [Div; 4] {
    let cell = |w: f32| div().flex_none().w(px(w)).overflow_hidden().whitespace_nowrap().text_color(rgb(DIM));
    [
        div().flex_1().overflow_hidden().whitespace_nowrap().child(name),
        // Im Mini-Fenster braucht der Name den Platz.
        cell(120.).child(tags).when(mini, |d| d.hidden()),
        cell(100.).child(info),
        cell(52.).child(secs),
    ]
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let glass = glass::running(window, self.settings.glass.on);
        let (window_wash, panel_wash) = self.settings.glass.washes();
        let count = self.rows.entries.len();
        let status = self.error.clone().unwrap_or_else(|| format!("{count} Sample{}", if count == 1 { "" } else { "s" }));
        // Kopfzeile über die ganze Breite, Felder als Pillen wie die Adresszeile in rustyfiles.
        let pill = |f: Stateful<Div>| f.h(px(34.)).px_3().rounded_lg().flex().items_center();
        let mini = self.full_size.is_some();
        let header = div()
            .gap_2()
            .flex()
            .child(
                div()
                    .flex_1()
                    .relative()
                    .child(pill(self.field(Field::Query, "Suchen (Name, Tags, bpm:120, key:Am)", 200., cx)).w_full().pl(px(34.)))
                    .child(icon("search", FAINT).absolute().left(px(12.)).top(px(11.))),
            );
        // Mini-Fenster: nur die Suche; BPM und Tonart gehen dort über `bpm:` und `key:`.
        let hidden_filter = self.favorites
            || self.folders.current.is_some()
            || [Field::Tag, Field::BpmMin, Field::BpmMax, Field::Key].into_iter().any(|f| !self.text(f).is_empty());
        let header = if mini {
            header
                .when(hidden_filter, |d| d.child(button("filters-off", "Filter aus", true, cx, |this, _, cx| this.clear_filters(cx))))
                .child(button("full", "Groß", false, cx, |this, window, cx| this.toggle_mini(window, cx)))
        } else {
            header
                .child(pill(self.field(Field::Tag, "Tag", 90., cx)))
                .child(pill(self.field(Field::BpmMin, "BPM von", 84., cx)))
                .child(pill(self.field(Field::BpmMax, "bis", 64., cx)))
                .child(pill(self.field(Field::Key, "Tonart", 76., cx)))
        };
        let similar = self.similar.as_deref().map(|p| {
            let label = format!("Ähnlich wie {}", file_name(p));
            div().flex_none().px_4().pb_1().flex().child(
                button("similar-off", label.clone(), false, cx, |this, _, cx| this.show_all(cx)).child(icon("close", DIM)).aria_label(format!("{label}: Ansicht schließen")),
            )
        });
        let cols = div()
            .h(px(24.))
            .border_b_1()
            .border_color(rgb(LINE))
            .px_4()
            .gap_2()
            .flex()
            .items_center()
            .text_xs()
            .text_color(rgb(DIM))
            .child(div().flex_none().w(px(20.)))
            .child(div().flex_none().w(px(12.)))
            .children(columns("Name".into(), "Tags".into(), "BPM, Tonart".into(), "Dauer".into(), mini));
        let list = uniform_list("samples", count, cx.processor(|this, range, _window, cx| this.render_rows(range, cx)))
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h(px(96.))
            .px_1();
        let kits_h = self.pane(Pane::Kits, window);
        let kits = (self.kits.open && !mini).then(|| (self.divider(Pane::Kits, cx), self.kit_view(cx).h(px(kits_h))));
        let sidebar_w = self.pane(Pane::Sidebar, window);
        let detail = self.detail_view(window, cx);
        if detail.is_none() || self.settings.open {
            glass::lens(window, None);
        }
        // Während des Ladens keine "leer"-Meldung, sonst blitzt sie beim Start auf.
        let empty = (count == 0 && !self.rows.stale).then(|| self.empty(cx));
        let mut keys = KeyContext::default();
        keys.add("Root");
        // Liegt der Fokus auf einem Bedienelement, gehören Enter, Leertaste und Pfeile ihm.
        let on_control = window.focused(cx).is_some_and(|h| h != self.focus && self.focus.contains(&h, window));
        match self.active {
            // Die Liste ist verdeckt: Pfeile, Enter und Leertaste dürfen nichts abspielen.
            _ if self.settings.open => {
                if self.active.is_some() {
                    keys.add("edit");
                }
            }
            None if on_control => {}
            None => {
                keys.add("list");
                keys.add("idle");
            }
            Some(Field::Query) => keys.add("list"),
            Some(_) => keys.add("edit"),
        }
        let main = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_lg()
            .bg(glass::surface(PANEL, glass, panel_wash))
            .border_1()
            .border_color(rgb(LINE))
            .child(div().h_3())
            .map(|d| {
                if self.settings.open {
                    return d.child(self.settings_view(cx));
                }
                d.children(detail)
                    .children(similar)
                    .child(match empty {
                        Some(empty) => empty,
                        None => div().flex_1().min_h(px(120.)).flex().flex_col().child(cols).child(list),
                    }.id("list").role(Role::ListBox).aria_label("Samples"))
                    .when_some(kits, |d, (handle, kits)| d.child(handle).child(kits))
            })
            .child(div().flex_none().px_3().py_1().border_t_1().border_color(rgb(LINE)).text_color(rgb(DIM)).child(status));
        div()
            .track_focus(&self.focus)
            .key_context(keys)
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::prev))
            .on_action(cx.listener(Self::play))
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(Self::focus_search))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::tab_next))
            .on_action(cx.listener(Self::tab_prev))
            .on_action(cx.listener(Self::favorite))
            .on_key_down(cx.listener(Self::key_down))
            // Klick daneben verlässt das Textfeld; Felder und Zeilen setzen danach ihr eigenes.
            // Mit der Maus bleibt der Fokus bei Liste und Pads, sonst nähme ein Klick ihnen die Tasten.
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.set_active(None, cx)
            }))
            .on_mouse_move(cx.listener(Self::drag_move))
            .on_mouse_move(cx.listener(Self::resize_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::resize_end))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::resize_end))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::drag_end))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::drag_end))
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .bg(glass::surface(BG, glass, window_wash))
            .text_color(rgb(INK))
            .when(CUSTOM_TITLEBAR, |d| d.child(titlebar(window.is_maximized())))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .p_2()
                    .gap_2()
                    .child(header)
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .when(!mini, |d| d.child(self.sidebar(sidebar_w, cx)).child(self.divider(Pane::Sidebar, cx)))
                            .child(main),
                    ),
            )
    }
}

fn main() {
    gpui_platform::application().with_assets(Assets).run(|cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("down", Next, Some("list")),
            KeyBinding::new("up", Prev, Some("list")),
            KeyBinding::new("enter", Play, Some("list")),
            KeyBinding::new("space", Play, Some("idle")),
            KeyBinding::new("enter", Submit, Some("edit")),
            KeyBinding::new("escape", Escape, Some("Root")),
            KeyBinding::new("ctrl-f", FocusSearch, Some("Root")),
            KeyBinding::new("cmd-f", FocusSearch, Some("Root")),
            KeyBinding::new("tab", TabNext, Some("Root")),
            KeyBinding::new("shift-tab", TabPrev, Some("Root")),
            KeyBinding::new("ctrl-d", Favorite, Some("Root")),
            KeyBinding::new("cmd-d", Favorite, Some("Root")),
        ]);
        let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // Klein genug für das Mini-Fenster.
                // shortcut: gilt auch fürs große Fenster; GPUI ändert die Mindestgröße nicht zur Laufzeit.
                window_min_size: Some(size(px(420.), px(420.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("rusampl".into()),
                    appears_transparent: CUSTOM_TITLEBAR,
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                glass::attach(window);
                let root = cx.new(Root::new);
                root.read(cx).focus.clone().focus(window, cx);
                root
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
        assert_eq!(rows.apply(new, vec![entry("neu.wav")], None, false), Some(None));
        assert_eq!(rows.apply(old, vec![entry("alt.wav")], None, false), None);
        assert_eq!(rows.entries, vec![entry("neu.wav")]);
    }

    #[test]
    fn keep_reload_follows_the_selection_made_while_loading() {
        let mut rows = Rows::default();
        let g = rows.restart();
        rows.apply(g, vec![entry("a.wav"), entry("b.wav")], None, false);
        let g = rows.restart();
        // Gewählt war beim Ladebeginn a, inzwischen b (Index 1); neu steht davor eine Datei.
        let new = vec![entry("0.wav"), entry("a.wav"), entry("b.wav")];
        assert_eq!(rows.apply(g, new, Some(1), true), Some(Some(2)));
        let g = rows.restart();
        assert_eq!(rows.apply(g, vec![entry("a.wav")], Some(2), true), Some(None));
    }

    #[test]
    fn keys_without_text_leave_the_field_unchanged() {
        let mut text = String::from("ab");
        assert!(!edit(&mut text, "left", None));
        assert!(!edit(&mut text, "tab", Some("\t")));
        assert!(edit(&mut text, "c", Some("c")));
        assert!(edit(&mut text, "backspace", None));
        assert_eq!(text, "ab");
        assert!(!edit(&mut String::new(), "backspace", None));
    }

    #[test]
    fn bpm_range_is_open_on_an_empty_side() {
        assert_eq!(bpm_range("", " "), None);
        assert_eq!(bpm_range("120", ""), Some((120.0, f64::MAX)));
        assert_eq!(bpm_range("", "99,5"), Some((0.0, 99.5)));
    }
}
