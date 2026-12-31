// Kit-Ansicht: Kits, Kategorien, Pads und Export.
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{div, img, prelude::*, px, rgb, ClickEvent, Context, Div, MouseButton, ObjectFit, Role, Stateful, Toggled};
use rusampl_core::engine::Trim;
use rusampl_core::export::{self, Format};
use rusampl_core::kit::{self, KitEntry};
use rusampl_core::rusqlite::{self, Connection};
use rusampl_core::sort;

use crate::detail::{db_to_gain, gain_to_db, GAIN_MAX, GAIN_MIN};
use crate::{drag_out, tabbable, button, file_name, icon, tip, Field, Root, ACC, ACC_TEXT, BAD, BG, CARD, DIM, INK, LINE};

const PAD_KEYS: &str = "1234567890qwertyuiop";
pub const FORMATS: [(&str, Format); 5] = [
    ("WAV 24", Format::Wav24),
    ("WAV 16", Format::Wav16),
    ("WAV 32f", Format::Wav32f),
    ("FLAC", Format::Flac),
    ("Original", Format::Original),
];

#[derive(Default)]
pub struct Kits {
    pub open: bool,
    list: Vec<(i64, String)>,
    categories: Vec<String>,
    entries: Vec<KitEntry>,
    current: Option<i64>,
    /// Kit-Dateien (MIDI, Presets, Templates) als (id, Pfad, Kategorie).
    files: Vec<(i64, PathBuf, String)>,
    /// Eigene README-/Lizenzdatei für alle Exporte.
    readme: Option<String>,
    /// Bildpfad des gewählten Kits.
    cover: Option<String>,
    /// Kategorie, in die „+ Sample" einfügt.
    category: usize,
    pub format: usize,
    pub normalize: bool,
    export_open: bool,
    result: String,
    /// Ordner des letzten Exports; die Ergebniszeile lässt sich von dort in eine DAW ziehen.
    folder: Option<PathBuf>,
    /// Zählt die Ladevorgänge; nur der neueste wird angezeigt.
    generation: u64,
    /// Laufende Schreibvorgänge; solange einer läuft, zeigt ein Neuladen alte Werte und wird verworfen.
    writing: usize,
    /// Nummer der zuletzt geschriebenen Pad-Änderung: ein älterer, später laufender Job schreibt nicht mehr.
    written: Arc<Mutex<u64>>,
    edits: u64,
}

/// Einstellungen eines Kit-Eintrags, wie `kit::set_entry` sie nimmt.
struct Setting {
    category: String,
    start: f32,
    end: f32,
    gain: f32,
}

type Change = fn(&mut Setting);

struct Loaded {
    list: Vec<(i64, String)>,
    categories: Vec<String>,
    entries: Vec<KitEntry>,
    current: Option<i64>,
    cover: Option<String>,
    template: String,
    global: String,
    files: Vec<(i64, PathBuf, String)>,
    readme: Option<String>,
}

fn read(c: &Connection, wanted: Option<i64>) -> rusqlite::Result<Loaded> {
    let list = kit::kits(c)?;
    let current = wanted.filter(|w| list.iter().any(|k| k.0 == *w)).or(list.first().map(|k| k.0));
    Ok(Loaded {
        categories: kit::categories(c)?,
        entries: match current {
            Some(k) => kit::entries(c, k)?,
            None => Vec::new(),
        },
        cover: match current {
            Some(k) => kit::cover(c, k)?,
            None => None,
        },
        template: match current {
            Some(k) => export::template(c, Some(k))?.unwrap_or_default(),
            None => String::new(),
        },
        global: export::template(c, None)?.unwrap_or_default(),
        files: match current {
            Some(k) => sort::files(c, k)?,
            None => Vec::new(),
        },
        readme: export::readme(c)?,
        list,
        current,
    })
}

impl Root {
    pub fn toggle_kits(&mut self, cx: &mut Context<Self>) {
        // Aus den Einstellungen heraus zeigt „Kits" die Kits, statt sie zuzuklappen.
        self.kits.open = std::mem::take(&mut self.settings.open) || !self.kits.open;
        self.set_active(if self.kits.open { None } else { Some(Field::Query) }, cx);
        if self.kits.open {
            self.reload_kits(cx);
        }
    }

    pub fn reload_kits(&mut self, cx: &mut Context<Self>) {
        self.kits.generation += 1;
        let (generation, wanted) = (self.kits.generation, self.kits.current);
        self.db(cx, move |c| read(c, wanted).map_err(|e| e.to_string()), move |this, l, _| {
            if this.kits.generation != generation || this.kits.writing > 0 {
                return;
            }
            let name = l.list.iter().find(|k| Some(k.0) == l.current).map(|k| k.1.clone()).unwrap_or_default();
            // Ein Feld mit laufender Eingabe behält den getippten Text.
            for (f, v) in [(Field::KitName, name), (Field::TplKit, l.template), (Field::TplGlobal, l.global)] {
                if this.active != Some(f) {
                    this.texts[f as usize] = v;
                }
            }
            let k = &mut this.kits;
            k.category = k.category.min(l.categories.len().saturating_sub(1));
            (k.list, k.categories, k.entries, k.current, k.cover) = (l.list, l.categories, l.entries, l.current, l.cover);
            (k.files, k.readme) = (l.files, l.readme);
        });
    }

    /// Führt eine Änderung aus und lädt die Kit-Ansicht danach neu.
    fn kit_job(&mut self, cx: &mut Context<Self>, job: impl FnOnce(&Connection) -> rusqlite::Result<()> + Send + 'static) {
        self.kits.writing += 1;
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { open_and(job) }).await;
            let _ = this.update(cx, |this, cx| {
                this.kits.writing -= 1;
                if let Err(e) = result {
                    this.error = Some(e);
                }
                this.reload_kits(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn submit_kit(&mut self, field: Field, cx: &mut Context<Self>) {
        let value = self.text(field).to_string();
        let filled = !value.trim().is_empty();
        let current = self.kits.current;
        match field {
            Field::NewKit if filled => {
                self.texts[field as usize].clear();
                self.db(cx, move |c| kit::create_kit(c, &value).map_err(|e| e.to_string()), |this, id, cx| {
                    this.kits.current = Some(id);
                    this.reload_kits(cx);
                });
            }
            Field::KitName if filled => {
                if let Some(k) = current {
                    self.kit_job(cx, move |c| kit::rename_kit(c, k, &value));
                }
            }
            Field::NewCat if filled => {
                self.texts[field as usize].clear();
                self.kit_job(cx, move |c| kit::add_category(c, &value));
            }
            // Leeres Feld setzt die Vorlage zurück (Kit: auf global, global: auf {name}).
            Field::TplKit => {
                if let Some(k) = current {
                    self.kit_job(cx, move |c| export::set_template(c, Some(k), Some(&value)));
                }
            }
            Field::TplGlobal => self.kit_job(cx, move |c| export::set_template(c, None, Some(&value))),
            _ => {}
        }
    }

    fn add_entry(&mut self, cx: &mut Context<Self>) {
        let (Some(k), Some(path), Some(cat)) = (
            self.kits.current,
            self.entry().map(|e| e.path.clone()),
            self.kits.categories.get(self.kits.category).cloned(),
        ) else {
            self.error = Some("Kit und Sample wählen".into());
            return;
        };
        self.kit_job(cx, move |c| kit::add_entry(c, k, &path, &cat).map(|_| ()));
    }

    /// Ordner wählen, indexieren und als neues, einsortiertes Kit anlegen.
    fn kit_from_folder(&mut self, cx: &mut Context<Self>) {
        self.pick_path(false, cx, |this, dir, cx| {
            this.kits.result = format!("Sortiere {} …", dir.display());
            this.db(
                cx,
                move |c| Ok(sort::add_folder(c, &dir).map_err(|e| e.to_string())),
                |this, sorted, cx| {
                    let s = match sorted {
                        Ok(s) => s,
                        Err(e) => {
                            this.kits.result.clear();
                            this.error = Some(e);
                            return;
                        }
                    };
                    this.kits.current = Some(s.kit);
                    this.kits.result = format!(
                        "{} Samples einsortiert ({} davon in {}), {} weitere Dateien",
                        s.samples, s.unknown, sort::OTHER, s.files
                    );
                    this.reload_kits(cx);
                    this.load(Duration::ZERO, true, cx);
                    this.load_folders(cx);
                    this.start_watching(cx);
                },
            );
        });
    }

    fn pick_readme(&mut self, cx: &mut Context<Self>) {
        if self.kits.readme.is_some() {
            self.kit_job(cx, |c| export::set_readme(c, None));
            return;
        }
        self.pick_path(true, cx, |this, file, cx| {
            let file = file.to_string_lossy().into_owned();
            this.kit_job(cx, move |c| export::set_readme(c, Some(&file)));
        });
    }

    fn pick_cover(&mut self, cx: &mut Context<Self>) {
        let Some(k) = self.kits.current else {
            self.error = Some("Kit wählen".into());
            return;
        };
        self.pick_path(true, cx, move |this, file, cx| {
            let file = file.to_string_lossy().into_owned();
            this.kit_job(cx, move |c| kit::set_cover(c, k, Some(&file)));
        });
    }

    /// Vorschau des Covers mit Knopf zum Entfernen.
    fn cover_view(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (k, path) = (self.kits.current?, self.kits.cover.clone()?);
        let picture = img(PathBuf::from(&path))
            .size(px(96.))
            .rounded_md()
            .object_fit(ObjectFit::Cover)
            .with_fallback(|| div().text_color(rgb(BAD)).child("Bild fehlt").into_any_element());
        let remove = button("nocover", "", false, cx, move |this, _, cx| this.kit_job(cx, move |c| kit::set_cover(c, k, None)))
            .child(icon("close", INK))
            .aria_label("Cover entfernen");
        Some(div().flex_none().flex().items_start().gap_1().child(div().id("cover").size(px(96.)).child(picture).tooltip(tip(path))).child(remove))
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let Some(k) = self.kits.current else {
            self.error = Some("Kit wählen".into());
            return;
        };
        let dest = self.text(Field::Dest).trim().to_string();
        if dest.is_empty() {
            // Gleich dort aufklappen, wo man es einträgt.
            self.kits.export_open = true;
            self.error = Some("Zielordner fehlt".into());
            return;
        }
        let (tpl, global) = (self.text(Field::TplKit).to_string(), self.text(Field::TplGlobal).to_string());
        let opts = export::Options { format: FORMATS[self.kits.format].1, normalize: self.kits.normalize };
        self.kits.result = "Exportiere …".into();
        self.kits.folder = None;
        self.db(
            cx,
            // Die Vorlagen im selben Job: getippt und gleich exportiert gilt die neue Vorlage.
            move |c| {
                export::set_template(c, Some(k), Some(&tpl)).map_err(|e| e.to_string())?;
                export::set_template(c, None, Some(&global)).map_err(|e| e.to_string())?;
                Ok(export::export_kit(c, k, &PathBuf::from(dest), &opts))
            },
            |this, report, _| match report {
                Ok(r) => {
                    let skipped: Vec<_> = r.skipped.iter().map(|(p, w)| format!("{}: {w}", file_name(p))).collect();
                    this.kits.result = format!("{} Datei{} nach {}", r.written.len(), if r.written.len() == 1 { "" } else { "en" }, r.folder.display());
                    this.kits.result += " · Zeile zieht den Ordner";
                    this.kits.folder = Some(r.folder);
                    if !skipped.is_empty() {
                        this.kits.result += &format!(" · übersprungen: {}", skipped.join("; "));
                    }
                }
                Err(e) => {
                    this.kits.result.clear();
                    this.error = Some(e);
                }
            },
        );
    }

    fn tap(&self, ix: usize) {
        // Fehlende Samples klingen nicht.
        if let Some(e) = self.kits.entries.get(ix).filter(|e| !e.missing) {
            self.player.layer(PathBuf::from(&e.path), Trim { start: e.start, end: e.end, gain: e.gain });
        }
    }

    pub fn tap_key(&self, key: &str) {
        let mut chars = key.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if let Some(ix) = PAD_KEYS.find(c) {
                self.tap(ix);
            }
        }
    }

    /// Ändert den Eintrag sofort in der Ansicht, damit ein schneller zweiter Klick vom neuen Wert ausgeht.
    fn save_entry(&mut self, ix: usize, change: impl FnOnce(&mut Setting), cx: &mut Context<Self>) {
        let Some(e) = self.kits.entries.get_mut(ix) else { return };
        let mut v = Setting { category: e.category.clone(), start: e.start, end: e.end, gain: e.gain };
        change(&mut v);
        // Wie `kit::set_entry` begrenzen, damit Ansicht und Datenbank gleich bleiben.
        v.start = v.start.clamp(0.0, 1.0);
        v.end = v.end.clamp(v.start, 1.0);
        (e.category, e.start, e.end, e.gain) = (v.category.clone(), v.start, v.end, v.gain);
        let id = e.id;
        self.kits.edits += 1;
        let (edit, written) = (self.kits.edits, self.kits.written.clone());
        self.kit_job(cx, move |c| {
            let mut last = written.lock().unwrap_or_else(|p| p.into_inner());
            if *last > edit {
                return Ok(());
            }
            *last = edit;
            kit::set_entry(c, id, &v.category, v.start, v.end, v.gain)
        });
    }

    fn pad(&self, ix: usize, e: &KitEntry, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = PAD_KEYS.chars().nth(ix).map(|c| format!("{}  ", c.to_ascii_uppercase())).unwrap_or_default();
        let missing = if e.missing { " (fehlt)" } else { "" };
        let id = e.id;
        let mut row = |name: char, label: String, minus: Change, plus: Change| {
            let what = label.split(' ').next().unwrap_or_default().to_string();
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().flex_1().child(label))
                .child(button(format!("{name}-{id}"), "−", false, cx, move |this, _, cx| this.save_entry(ix, minus, cx)).aria_label(format!("{what} verringern")))
                .child(button(format!("{name}+{id}"), "+", false, cx, move |this, _, cx| this.save_entry(ix, plus, cx)).aria_label(format!("{what} erhöhen")))
        };
        let start_row = row('s', format!("Start {:.0} %", e.start * 100.), |v| v.start -= 0.05, |v| v.start = (v.start + 0.05).min(v.end));
        let end_row = row('e', format!("Ende {:.0} %", e.end * 100.), |v| v.end -= 0.05, |v| v.end += 0.05);
        let gain_row = row(
            'g',
            format!("Gain {} dB", gain_to_db(e.gain)),
            |v| v.gain = db_to_gain((gain_to_db(v.gain) - 1.0).max(GAIN_MIN)),
            |v| v.gain = db_to_gain((gain_to_db(v.gain) + 1.0).min(GAIN_MAX)),
        );
        let categories = self.kits.categories.clone();
        let category = button(format!("cat-{id}"), e.category.clone(), false, cx, move |this, _, cx| {
            let categories = categories.clone();
            this.save_entry(
                ix,
                move |v| {
                    let next = categories.iter().position(|c| *c == v.category).map_or(0, |i| (i + 1) % categories.len());
                    if let Some(c) = categories.get(next) {
                        v.category = c.clone();
                    }
                },
                cx,
            );
        })
        .aria_label(format!("Kategorie {}, wechseln", e.category));
        let remove = button(format!("del-{id}"), "", false, cx, move |this, _, cx| this.kit_job(cx, move |c| kit::remove_entry(c, id)))
            .child(icon("close", INK))
            .aria_label("Aus dem Kit entfernen");
        let hit = div()
            .id(("hit", ix))
            .p_2()
            .rounded_md()
            .overflow_hidden()
            .whitespace_nowrap()
            .bg(rgb(CARD))
            .border_1()
            .border_color(rgb(LINE))
            .when(!e.missing, |d| d.cursor_pointer().active(|s| s.bg(rgb(ACC)).text_color(rgb(ACC_TEXT))))
            .tooltip(tip(e.path.clone()))
            .child(format!("{key}{}{missing}", file_name(&e.path)))
            // Enter/Leertaste spielen; die Maus spielt schon beim Drücken.
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if matches!(ev, ClickEvent::Keyboard(_)) {
                    this.tap(ix);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.tap(ix);
                    cx.notify();
                }),
            );
        let hit = tabbable(hit, Role::Button, format!("Pad {} abspielen{missing}", file_name(&e.path)));
        div()
            .id(("pad", ix))
            .w(px(200.))
            .p_2()
            .gap_1()
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(rgb(BG))
            .border_1()
            .border_color(if e.missing { rgb(BAD) } else { rgb(LINE) })
            .child(hit)
            .child(div().flex().gap_1().child(category.flex_1()).child(remove))
            .child(start_row)
            .child(end_row)
            .child(gain_row)
    }

    pub fn pick_dest(&mut self, cx: &mut Context<Self>) {
        self.pick_path(false, cx, |this, dir, cx| {
            this.texts[Field::Dest as usize] = dir.to_string_lossy().into_owned();
            this.save_settings(cx);
        });
    }

    pub fn format_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let name = FORMATS[self.kits.format].0;
        button("fmt", name, false, cx, |this, _, cx| {
            this.kits.format = (this.kits.format + 1) % FORMATS.len();
            this.save_settings(cx);
        })
        .child(icon("chevron_right", DIM))
        .aria_label(format!("Format {name}, wechseln"))
    }

    pub fn normalize_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        button("norm", "-1 dBFS", self.kits.normalize, cx, |this, _, cx| {
            this.kits.normalize = !this.kits.normalize;
            this.save_settings(cx);
        })
        .aria_toggled(if self.kits.normalize { Toggled::True } else { Toggled::False })
    }

    pub fn kit_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let chips: Vec<_> = self
            .kits
            .list
            .clone()
            .into_iter()
            .map(|(id, name)| {
                button(format!("kit-{id}"), name, self.kits.current == Some(id), cx, move |this, _, cx| {
                    this.kits.current = Some(id);
                    this.kits.result.clear();
                    this.kits.folder = None;
                    this.reload_kits(cx);
                })
                .aria_toggled(if self.kits.current == Some(id) { Toggled::True } else { Toggled::False })
            })
            .collect();
        let category = self.kits.categories.get(self.kits.category).cloned().unwrap_or_default();
        let category_name = format!("Neue Pads in Kategorie {category}, wechseln");
        let pads: Vec<_> = self.kits.entries.iter().enumerate().map(|(ix, e)| self.pad(ix, e, cx)).collect();
        let row = || div().flex().flex_wrap().items_center().gap_2();
        let cover = self.cover_view(cx);
        let readme = match &self.kits.readme {
            Some(p) => format!("README: {} ×", file_name(p)),
            None => "README: Standard …".to_string(),
        };
        let files: Vec<_> = self
            .kits
            .files
            .clone()
            .into_iter()
            .map(|(id, path, category)| {
                let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                button(format!("file-{id}"), format!("{category}: {name} ×"), false, cx, move |this, _, cx| {
                    this.kit_job(cx, move |c| sort::remove_file(c, id))
                })
                .aria_label(format!("{name} aus dem Kit entfernen"))
            })
            .collect();
        let open = self.kits.export_open;
        let dest = self.text(Field::Dest);
        let summary = format!(
            "{} · {}{}",
            if dest.is_empty() { "kein Zielordner".to_string() } else { file_name(dest) },
            FORMATS[self.kits.format].0,
            if self.kits.normalize { " · -1 dBFS" } else { "" }
        );
        let toggle = button("export-options", "Optionen", false, cx, |this, _, _| this.kits.export_open = !this.kits.export_open)
            .child(icon(if open { "chevron_down" } else { "chevron_right" }, DIM))
            .aria_expanded(open);
        let export = row()
            .child(button("export", "Exportieren", true, cx, |this, _, cx| this.export(cx)))
            .child(toggle);
        // Selten gebraucht; die globale Vorlage steht in den Einstellungen.
        let export = if open {
            export
                .child(self.field(Field::Dest, "Zielordner", 190., cx))
                .child(button("pick", "…", false, cx, |this, _, cx| this.pick_dest(cx)).aria_label("Zielordner wählen"))
                .child(self.format_button(cx))
                .child(self.normalize_button(cx))
                .child(button("readme", readme, false, cx, |this, _, cx| this.pick_readme(cx)))
                .child(self.field(Field::TplKit, "Vorlage Kit", 120., cx))
        } else {
            export.child(div().text_color(rgb(DIM)).child(summary))
        };
        div()
            .id("kitview")
            .min_h(px(60.))
            .overflow_y_scroll()
            .p_2()
            .gap_2()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(rgb(LINE))
            .child(group(
                "Kit",
                row()
                    .children(chips)
                    .child(self.field(Field::KitName, "Kit umbenennen ⏎", 140., cx))
                    .child(self.field(Field::NewKit, "Neues Kit ⏎", 110., cx))
                    .child(button("fromfolder", "Aus Ordner …", false, cx, |this, _, cx| this.kit_from_folder(cx)))
                    .child(button("setcover", "Cover …", false, cx, |this, _, cx| this.pick_cover(cx))),
            ))
            .child(group(
                "Pads",
                row()
                    .child(button("addcat", category, false, cx, |this, _, _| {
                        this.kits.category = (this.kits.category + 1) % this.kits.categories.len().max(1);
                    })
                    .child(icon("chevron_right", DIM))
                    .aria_label(category_name))
                    .child(button("addentry", "+ Sample", false, cx, |this, _, cx| this.add_entry(cx)))
                    .child(self.field(Field::NewCat, "Neue Kategorie ⏎", 130., cx)),
            ))
            .child(group("Export", export))
            .child({
                let line = div().id("result").text_color(rgb(DIM)).child(self.kits.result.clone());
                match &self.kits.folder {
                    Some(dir) => drag_out(line.cursor_grab(), dir.clone(), true),
                    None => line,
                }
            })
            .child(row().items_start().children(cover).children(pads))
            .child(row().children(files))
    }
}

/// Beschriftete Zeile der Kit-Ansicht.
pub fn group(label: &'static str, controls: Div) -> Div {
    div()
        .flex()
        .gap_2()
        .child(div().w(px(48.)).flex_none().py(px(4.)).text_color(rgb(DIM)).child(label))
        .child(controls.flex_1().min_w_0())
}

fn open_and(job: impl FnOnce(&Connection) -> rusqlite::Result<()>) -> Result<(), String> {
    job(&crate::open_db()?).map_err(|e| e.to_string())
}
