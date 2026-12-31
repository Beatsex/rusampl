// Detailspalte: Wellenform mit Trim, Gain, Tags und manuelle BPM/Tonart.
use std::cell::Cell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    canvas, div, fill, point, prelude::*, px, rgb, rgba, size, Bounds, Context, Div, FontWeight, MouseButton,
    KeyDownEvent, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Role, Task, Window,
};
use rusampl_core::engine::{self, Trim};
use rusampl_core::{analysis, mark, stretch};

use crate::layout::Pane;
use crate::glass;
use crate::{tabbable, bpm_text, button, drag_clip, file_name, icon, Field, Root, ACC, DIM, FIELD, INK, LINE, TILE};

/// Wie `PEAK_BUCKETS` der Tauri-App.
const BUCKETS: usize = 1000;
/// Obergrenze für die Peaks im Cache (ein Eintrag ist rund 16 KB groß).
const CACHE_BYTES: usize = 8 * 1024 * 1024;
pub const GAIN_MIN: f32 = -24.0;
pub const GAIN_MAX: f32 = 12.0;
/// So lange wartet der Playhead auf den Start eines gerade dekodierten Samples.
const START_WAIT: Duration = Duration::from_secs(3);

pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Gain in dB auf halbe dB gerundet, wie der Regler.
pub fn gain_to_db(gain: f32) -> f32 {
    (20.0 * gain.max(0.001).log10() * 2.0).round() / 2.0
}

/// Zuletzt benutzte Wellenformen, neueste vorn; Schlüssel Pfad + Änderungszeit.
#[derive(Default)]
pub struct Cache(VecDeque<(String, SystemTime, Arc<Vec<[f32; 4]>>)>);

impl Cache {
    fn get(&mut self, path: &str, mtime: SystemTime) -> Option<Arc<Vec<[f32; 4]>>> {
        let ix = self.0.iter().position(|(p, t, _)| p == path && *t == mtime)?;
        let hit = self.0.remove(ix)?;
        let peaks = hit.2.clone();
        self.0.push_front(hit);
        Some(peaks)
    }

    fn put(&mut self, path: String, mtime: SystemTime, peaks: Arc<Vec<[f32; 4]>>) {
        self.0.retain(|(p, _, _)| *p != path);
        self.0.push_front((path, mtime, peaks));
        let mut bytes = 0;
        let keep = self.0.iter().take_while(|(_, _, p)| {
            bytes += std::mem::size_of_val(p.as_slice());
            bytes <= CACHE_BYTES
        });
        let len = keep.count();
        self.0.truncate(len);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Start,
    End,
    Gain,
}

pub struct Detail {
    peaks: Arc<Vec<[f32; 4]>>,
    cache: Arc<Mutex<Cache>>,
    task: Option<Task<()>>,
    /// Trim (Anteil der Datei) und Gain gelten nur für das Vorhören; die Datei bleibt unverändert.
    start: f32,
    end: f32,
    gain_db: f32,
    drag: Option<Drag>,
    /// Abgeschickt, aber noch nicht gestartet: der Playhead bekommt solange Frames.
    awaiting: Option<Instant>,
    wave: Rc<Cell<Bounds<Pixels>>>,
    slider: Rc<Cell<Bounds<Pixels>>>,
}

impl Default for Detail {
    fn default() -> Self {
        Detail {
            peaks: Arc::default(),
            cache: Arc::default(),
            task: None,
            start: 0.0,
            end: 1.0,
            gain_db: 0.0,
            drag: None,
            awaiting: None,
            wave: Rc::default(),
            slider: Rc::default(),
        }
    }
}

fn load_peaks(path: &str, cache: &Mutex<Cache>) -> Option<Arc<Vec<[f32; 4]>>> {
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    if let Some(hit) = cache.lock().ok()?.get(path, mtime) {
        return Some(hit);
    }
    let peaks = Arc::new(engine::band_peaks(&PathBuf::from(path), BUCKETS).ok()?);
    cache.lock().ok()?.put(path.to_string(), mtime, peaks.clone());
    Some(peaks)
}

/// Bässe rot, Mitten grün, Höhen blau, wie die RGB-Wellenform von DJ-Programmen; das stärkste Band leuchtet voll.
fn band_color(&[_, low, mid, high]: &[f32; 4]) -> u32 {
    let top = low.max(mid).max(high).max(f32::EPSILON);
    // Sockel, damit reines Blau auf dem dunklen Grund noch lesbar ist.
    let channel = |v: f32| (64. + 191. * v / top) as u32;
    channel(low) << 16 | channel(mid) << 8 | channel(high)
}

/// Gain per Pfeiltaste in halben dB.
fn nudge_gain(db: f32, key: &str) -> Option<f32> {
    let step = match key {
        "left" | "down" => -0.5,
        "right" | "up" => 0.5,
        _ => return None,
    };
    Some((db + step).clamp(GAIN_MIN, GAIN_MAX))
}

/// Trim per Pfeiltaste in 1-%-Schritten: ohne Umschalt der Anfang, mit Umschalt das Ende.
fn nudge_trim((start, end): (f32, f32), key: &str, shift: bool) -> Option<(f32, f32)> {
    let step = match key {
        "left" => -0.01,
        "right" => 0.01,
        _ => return None,
    };
    Some(if shift { (start, (end + step).clamp(start, 1.0)) } else { ((start + step).clamp(0.0, end), end) })
}

fn fraction(x: Pixels, bounds: Bounds<Pixels>) -> f32 {
    ((x - bounds.origin.x) / bounds.size.width.max(px(1.))).clamp(0.0, 1.0)
}

impl Root {
    /// Spielt die Auswahl mit Trim und Gain; fehlende Samples halten nur an.
    pub fn play_selected(&mut self) {
        let Some(e) = self.entry().filter(|e| !e.missing) else {
            self.player.stop();
            return;
        };
        let d = &self.detail;
        let trim = Trim { start: d.start, end: d.end, gain: db_to_gain(d.gain_db) };
        let track_bpm = self.text(Field::TrackBpm).trim().replace(',', ".").parse().ok();
        let fit = stretch::fit(track_bpm, self.text(Field::TrackKey), e.bpm, e.key.as_deref());
        self.player.play_fitted(PathBuf::from(&e.path), trim, fit);
        self.detail.awaiting = Some(Instant::now());
    }

    /// BPM und Tonart der Auswahl in die Felder; ein Feld mit Eingabe bleibt, wie es ist.
    pub fn fill_fields(&mut self) {
        let Some(e) = self.entry() else { return };
        let bpm = e.bpm.map(bpm_text).unwrap_or_default();
        let key = e.key.clone().unwrap_or_default();
        for (f, v) in [(Field::Bpm, bpm), (Field::ManKey, key)] {
            if self.active != Some(f) {
                self.texts[f as usize] = v;
            }
        }
    }

    /// Keine Auswahl mehr: Wellenform, Trim und Felder leeren.
    pub fn clear_detail(&mut self) {
        let d = &mut self.detail;
        (d.start, d.end, d.peaks, d.task) = (0.0, 1.0, Arc::default(), None);
        for f in [Field::Bpm, Field::ManKey, Field::NewTag] {
            self.texts[f as usize].clear();
        }
    }

    /// Neue Auswahl: Trim zurück, Felder füllen, Wellenform im Hintergrund holen.
    pub fn show_detail(&mut self, cx: &mut Context<Self>) {
        self.clear_detail();
        self.fill_fields();
        self.load_wave(cx);
    }

    /// Holt die Wellenform der Auswahl; Trim und Gain bleiben, eine geänderte Datei ersetzt das alte Bild.
    pub fn load_wave(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.entry().filter(|e| !e.missing) else { return };
        let (path, cache) = (e.path.clone(), self.detail.cache.clone());
        // Der ersetzte Task wird verworfen: beim Durchlaufen wird nur das letzte Sample berechnet.
        self.detail.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(40)).await;
            let peaks = cx.background_spawn(async move { load_peaks(&path, &cache) }).await;
            let _ = this.update(cx, |this, cx| {
                this.detail.peaks = peaks.unwrap_or_default();
                cx.notify();
            });
        }));
    }

    pub fn submit_detail(&mut self, field: Field, cx: &mut Context<Self>) {
        let Some(path) = self.entry().map(|e| e.path.clone()) else { return };
        let value = self.text(field).trim().to_string();
        match field {
            Field::NewTag if value.is_empty() => return,
            Field::NewTag => self.texts[field as usize].clear(),
            // Enter übernimmt; danach füllt das Neuladen das Feld (leer: wieder die Erkennung).
            _ => self.set_active(None, cx),
        }
        self.db(
            cx,
            move |c| {
                let empty = value.is_empty();
                match field {
                    Field::NewTag => mark::add_tag(c, &path, &value),
                    Field::Bpm if empty => analysis::set_bpm(c, &path, None),
                    Field::Bpm => match value.replace(',', ".").parse() {
                        Ok(v) => analysis::set_bpm(c, &path, Some(v)),
                        Err(_) => return Err(format!("keine Zahl: {value}")),
                    },
                    Field::ManKey => analysis::set_key(c, &path, (!empty).then_some(value.as_str())),
                    _ => return Ok(()),
                }
                .map_err(|e| e.to_string())
            },
            |this, _, cx| this.load(Duration::ZERO, true, cx),
        );
    }

    fn drag_to(&mut self, x: Pixels) {
        let d = &mut self.detail;
        match d.drag {
            Some(Drag::Start) => d.start = fraction(x, d.wave.get()).min(d.end),
            Some(Drag::End) => d.end = fraction(x, d.wave.get()).max(d.start),
            Some(Drag::Gain) => {
                let db = GAIN_MIN + fraction(x, d.slider.get()) * (GAIN_MAX - GAIN_MIN);
                d.gain_db = (db * 2.0).round() / 2.0;
            }
            None => {}
        }
    }

    fn gain_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(db) = nudge_gain(self.detail.gain_db, &e.keystroke.key) else { return };
        self.detail.gain_db = db;
        self.replay(cx);
    }

    fn trim_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let trim = (self.detail.start, self.detail.end);
        let Some(trim) = nudge_trim(trim, &e.keystroke.key, e.keystroke.modifiers.shift) else { return };
        (self.detail.start, self.detail.end) = trim;
        self.replay(cx);
    }

    /// Wie beim Loslassen der Maus: der neue Ausschnitt klingt.
    fn replay(&mut self, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if self.auto {
            self.play_selected();
        }
        cx.notify();
    }

    /// Hängt am ganzen Fenster, damit das Ziehen auch außerhalb der Spalte weiterläuft.
    pub fn drag_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.detail.drag.is_some() && e.pressed_button == Some(MouseButton::Left) {
            self.drag_to(e.position.x);
            cx.notify();
        }
    }

    /// Beim Loslassen klingt der neue Ausschnitt.
    pub fn drag_end(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.detail.drag.take().is_some() && self.auto {
            self.play_selected();
        }
        cx.notify();
    }

    /// Das Deck über der Liste; ohne Auswahl entfällt es.
    pub fn detail_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let position = self.player.position();
        if position.is_some() {
            self.detail.awaiting = None;
        }
        let d = &self.detail;
        let (peaks, start, end, gain) = (d.peaks.clone(), d.start, d.end, d.gain_db);
        // Position zählt ab dem Trim-Start; hinter dem Trim-Ende steht der Playhead nicht mehr.
        let head = self
            .entry()
            .and_then(|e| e.duration_ms)
            .filter(|ms| *ms > 0)
            .zip(position)
            .map(|(ms, pos)| start + pos.as_secs_f32() * 1000. / ms as f32)
            .filter(|at| *at <= end);
        if head.is_some() || d.awaiting.is_some_and(|t| t.elapsed() < START_WAIT) {
            window.request_animation_frame();
        }

        let wave_bounds = d.wave.clone();
        let wave = canvas(
            move |bounds, _, _| wave_bounds.set(bounds),
            move |b, _, window, _| {
                // Die Linse deckt die ganze Fläche samt Innenabstand.
                glass::lens(window, Some(b.dilate(px(8.))));
                let (w, h) = (b.size.width, b.size.height);
                let bar = |x: Pixels, y: Pixels, bw: Pixels, bh: Pixels| Bounds::new(point(b.origin.x + x, b.origin.y + y), size(bw, bh));
                // Platzhalter, bis die Wellenform berechnet ist.
                if peaks.is_empty() {
                    window.paint_quad(fill(bar(px(0.), h / 2., w, px(1.)), rgb(LINE)));
                }
                let step = w / peaks.len().max(1) as f32;
                for (i, p) in peaks.iter().enumerate() {
                    let ph = (h * p[0]).max(px(1.));
                    window.paint_quad(fill(bar(step * i as f32, (h - ph) / 2., step.max(px(1.)), ph), rgb(band_color(p))));
                }
                window.paint_quad(fill(bar(px(0.), px(0.), w * start, h), rgba((FIELD << 8) | 0xd0)));
                window.paint_quad(fill(bar(w * end, px(0.), w * (1. - end), h), rgba((FIELD << 8) | 0xd0)));
                // Trim-Griffe mit Fähnchen oben, damit sie greifbar aussehen.
                window.paint_quad(fill(bar(w * start, px(0.), px(2.), h), rgb(INK)));
                window.paint_quad(fill(bar(w * start, px(0.), px(9.), px(9.)), rgb(INK)));
                window.paint_quad(fill(bar(w * end - px(2.), px(0.), px(2.), h), rgb(INK)));
                window.paint_quad(fill(bar(w * end - px(9.), px(0.), px(9.), px(9.)), rgb(INK)));
                if let Some(at) = head {
                    window.paint_quad(fill(bar(w * at, px(0.), px(2.), h), rgb(INK)));
                }
            },
        )
        .size_full();

        let slider_bounds = d.slider.clone();
        let slider = canvas(
            move |bounds, _, _| slider_bounds.set(bounds),
            move |b, _, window, _| {
                let level = b.size.width * ((gain - GAIN_MIN) / (GAIN_MAX - GAIN_MIN));
                let y = b.origin.y + b.size.height / 2. - px(2.);
                window.paint_quad(fill(Bounds::new(point(b.origin.x, y), size(b.size.width, px(4.))), rgb(LINE)));
                window.paint_quad(fill(Bounds::new(point(b.origin.x, y), size(level, px(4.))), rgb(ACC)));
                window.paint_quad(fill(Bounds::new(point(b.origin.x + level - px(5.), y - px(4.)), size(px(10.), px(12.))), rgb(INK)));
            },
        )
        .size_full();

        let glass = glass::running(window, self.settings.glass.on);
        let wave_area = div().h(px(self.pane(Pane::Wave, window))).flex_none().p_2().rounded_lg().bg(glass::surface(FIELD, glass, 0)).border_1().border_color(rgb(LINE)).child(wave).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &MouseDownEvent, _, cx| {
                if this.selected.is_none() {
                    return;
                }
                // Der nähere Griff folgt der Maus.
                let x = fraction(e.position.x, this.detail.wave.get());
                let near_start = (x - this.detail.start).abs() <= (x - this.detail.end).abs();
                this.detail.drag = Some(if near_start { Drag::Start } else { Drag::End });
                this.drag_to(e.position.x);
                cx.notify();
            }),
        );
        let trim_label = format!("Trim: Anfang {:.0} %, Ende {:.0} % (Pfeile, mit Umschalt das Ende)", start * 100., end * 100.);
        let wave_area = tabbable(wave_area.id("wave"), Role::Slider, trim_label).on_key_down(cx.listener(Self::trim_key));
        let gain_track = div().id("gain").w_full().h(px(18.)).border_1().border_color(rgba(0)).rounded_md().cursor_pointer().child(slider);
        let gain_track = tabbable(gain_track, Role::Slider, "Gain in dB")
            .aria_numeric_value(gain as f64)
            .aria_min_numeric_value(GAIN_MIN as f64)
            .aria_max_numeric_value(GAIN_MAX as f64)
            .on_key_down(cx.listener(Self::gain_key))
            .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &MouseDownEvent, _, cx| {
                this.detail.drag = Some(Drag::Gain);
                this.drag_to(e.position.x);
                cx.notify();
            }),
        );
        let e = self.entry()?;
        let (path, file_tags, tags) = (e.path.clone(), e.file_tags.clone(), e.tags.clone());
        let name = file_name(&path);
        let chips: Vec<_> = tags
            .into_iter()
            .map(|tag| {
                let path = path.clone();
                let tag_name = tag.clone();
                button(format!("tag-{tag}"), tag.clone(), false, cx, move |this, _, cx| {
                    let (path, tag) = (path.clone(), tag.clone());
                    this.db(
                        cx,
                        move |c| mark::remove_tag(c, &path, &tag).map_err(|e| e.to_string()),
                        |this, _, cx| this.load(Duration::ZERO, true, cx),
                    );
                })
                .child(icon("close", DIM))
                .aria_label(format!("Tag {tag_name} entfernen"))
            })
            .collect();
        // Erst wenn etwas markiert oder der Gain geändert ist; sonst zieht man die Zeile selbst.
        let clip = ((start, end, gain) != (0.0, 1.0, 0.0) && !e.missing).then(|| {
            let chip = div().id("clip").flex_none().px_2().py(px(3.)).rounded_md().border_1().border_color(rgb(ACC)).cursor_grab().child("Bereich ziehen ⠿");
            drag_clip(chip, PathBuf::from(&path), Trim { start, end, gain: db_to_gain(gain) })
        });
        let mini = self.full_size.is_some();
        let title = div()
            .flex()
            .items_center()
            .gap_3()
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).text_size(px(18.)).child(name))
            .children(clip)
            .when(!e.missing, |d| {
                let path = path.clone();
                d.child(button("similar", "Ähnliche", false, cx, move |this, _, cx| this.show_similar(path.clone(), cx)))
            })
            // Im Mini-Fenster ist dafür kein Platz.
            .when(!mini, |d| {
                d.child(div().text_color(rgb(DIM)).child("Gain"))
                    .child(div().w(px(140.)).flex_none().child(gain_track))
                    .child(div().w(px(56.)).flex_none().child(format!("{gain} dB")))
            });
        // Ruhige Zeile: Beschriftung davor, Felder ohne Rahmen, bis man tippt.
        let mut quiet = |f: Field, hint: &'static str, name: &'static str, width: f32| {
            let idle = self.active != Some(f);
            self.field(f, hint, width, cx).aria_label(name).when(idle, |d| d.bg(rgba(TILE)).border_color(rgba(0)))
        };
        let label = |text: &'static str| div().text_color(rgb(DIM)).child(text);
        let pair = |text: &'static str, field| div().flex().items_center().gap_1().child(label(text)).child(field);
        let marks = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .child(pair("BPM", quiet(Field::Bpm, "–", "BPM", 56.)))
            .child(pair("Tonart", quiet(Field::ManKey, "–", "Tonart", 56.)))
            .children(chips)
            .child(quiet(Field::NewTag, "+ Tag", "Neuer Tag", 100.))
            // Vorhören wie im eigenen Track; leer: wie die Datei.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_l_1()
                    .border_color(rgb(LINE))
                    .pl_3()
                    .child(label("Mein Track:"))
                    .child(pair("BPM", quiet(Field::TrackBpm, "–", "BPM meines Tracks", 56.)))
                    .child(pair("Tonart", quiet(Field::TrackKey, "–", "Tonart meines Tracks", 56.))),
            )
            .when(!file_tags.is_empty(), |d| d.child(div().italic().text_color(rgb(DIM)).child(format!("Datei: {file_tags}"))));
        let handle = self.divider(Pane::Wave, cx);
        Some(div().flex_none().px_3().gap_2().flex().flex_col().child(title).child(wave_area).child(marks).child(handle))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_misses_on_new_mtime_and_stays_within_budget() {
        let mut c = Cache::default();
        let t = SystemTime::UNIX_EPOCH;
        c.put("a".into(), t, Arc::default());
        assert!(c.get("a", t).is_some());
        assert!(c.get("a", t + Duration::from_secs(1)).is_none());
        let entry = Arc::new(vec![[0.0f32; 4]; BUCKETS]);
        let fits = CACHE_BYTES / std::mem::size_of_val(entry.as_slice());
        for i in 0..fits + 5 {
            c.put(i.to_string(), t, entry.clone());
        }
        assert_eq!(c.0.len(), fits);
        assert!(c.get("a", t).is_none());
    }

    #[test]
    fn arrow_keys_move_gain_and_trim_within_bounds() {
        assert_eq!(nudge_gain(0.0, "right"), Some(0.5));
        assert_eq!(nudge_gain(GAIN_MIN, "left"), Some(GAIN_MIN));
        assert_eq!(nudge_gain(0.0, "a"), None);
        assert_eq!(nudge_trim((0.0, 1.0), "left", false), Some((0.0, 1.0)));
        assert_eq!(nudge_trim((0.5, 0.5), "right", false), Some((0.5, 0.5)));
        assert_eq!(nudge_trim((0.0, 0.5), "right", true), Some((0.0, 0.51)));
        assert_eq!(nudge_trim((0.0, 1.0), "enter", false), None);
    }

    #[test]
    fn gain_round_trips_in_half_db_steps() {
        assert_eq!(gain_to_db(db_to_gain(-6.0)), -6.0);
        assert_eq!(gain_to_db(db_to_gain(GAIN_MAX)), GAIN_MAX);
        assert_eq!(gain_to_db(0.0), -60.0);
    }
}
