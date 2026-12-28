// Einstellungen: die Ansicht und was davon den Neustart überlebt (Tabelle `setting`, gilt auch für die Mac-App).
use std::sync::{Arc, Mutex};

use gpui::{div, prelude::*, px, rgb, Context, Div, FontWeight, Toggled};
use rusampl_core::{db, export, rusqlite};

use crate::kits::{group, FORMATS};
use crate::{button, Field, Root, DIM};

#[derive(Default)]
pub struct Settings {
    pub open: bool,
    /// Nummer des zuletzt geschriebenen Stands: ein älterer, später laufender Job schreibt nicht mehr.
    written: Arc<Mutex<u64>>,
    edits: u64,
}

fn sizes_text(s: [f32; 3]) -> String {
    format!("{},{},{}", s[0], s[1], s[2])
}

/// `None`: unlesbar, die Standardgrößen bleiben.
fn parse_sizes(text: &str) -> Option<[f32; 3]> {
    let v: Vec<f32> = text.split(',').map(|x| x.parse().ok().filter(|x: &f32| x.is_finite())).collect::<Option<_>>()?;
    v.try_into().ok()
}

const KEYS: [&str; 5] = ["auto_play", "export_format", "export_normalize", "export_dest", "pane_sizes"];

impl Root {
    pub fn load_settings(&mut self, cx: &mut Context<Self>) {
        self.db(
            cx,
            |c| {
                let read = || -> rusqlite::Result<_> {
                    let mut values = Vec::new();
                    for key in KEYS {
                        values.push(db::setting(c, key)?);
                    }
                    Ok((values, export::template(c, None)?))
                };
                read().map_err(|e| e.to_string())
            },
            |this, (values, template), _| {
                let [auto, format, normalize, dest, sizes] = &values[..] else { return };
                this.auto = auto.as_deref() != Some("0");
                this.kits.format = FORMATS.iter().position(|f| Some(f.0) == format.as_deref()).unwrap_or(0);
                this.kits.normalize = normalize.as_deref() == Some("1");
                this.texts[Field::Dest as usize] = dest.clone().unwrap_or_default();
                this.texts[Field::TplGlobal as usize] = template.unwrap_or_default();
                if let Some(s) = sizes.as_deref().and_then(parse_sizes) {
                    this.layout.sizes = s;
                }
            },
        );
    }

    pub fn save_settings(&mut self, cx: &mut Context<Self>) {
        let flag = |on: bool| if on { "1" } else { "0" }.to_string();
        let values = [
            flag(self.auto),
            FORMATS[self.kits.format].0.to_string(),
            flag(self.kits.normalize),
            self.text(Field::Dest).to_string(),
            sizes_text(self.layout.sizes),
        ];
        self.settings.edits += 1;
        let (edit, written) = (self.settings.edits, self.settings.written.clone());
        self.db(
            cx,
            move |c| {
                let mut last = written.lock().unwrap_or_else(|p| p.into_inner());
                if *last > edit {
                    return Ok(());
                }
                *last = edit;
                KEYS.iter().zip(&values).try_for_each(|(k, v)| db::set_setting(c, k, v)).map_err(|e| e.to_string())
            },
            |_, _, _| {},
        );
    }

    pub fn toggle_auto(&mut self, cx: &mut Context<Self>) {
        self.auto = !self.auto;
        self.save_settings(cx);
    }

    pub fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.settings.open = !self.settings.open;
        self.set_active(None, cx);
    }

    pub fn settings_view(&mut self, cx: &mut Context<Self>) -> Div {
        let row = || div().flex().flex_wrap().items_center().gap_2();
        let auto = button("set-auto", if self.auto { "an" } else { "aus" }, self.auto, cx, |this, _, cx| this.toggle_auto(cx))
            .aria_label("Auto-Play")
            .aria_toggled(if self.auto { Toggled::True } else { Toggled::False });
        div()
            .flex_1()
            .min_h_0()
            .px_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(20.)).child("Einstellungen"))
            .child(group("Audio", row().child("Auto-Play beim Durchgehen").child(auto)))
            .child(group(
                "Export",
                row()
                    .child(self.field(Field::Dest, "Zielordner", 260., cx))
                    .child(button("set-pick", "…", false, cx, |this, _, cx| this.pick_dest(cx)).aria_label("Zielordner wählen"))
                    .child(self.format_button(cx))
                    .child(self.normalize_button(cx)),
            ))
            .child(group("Namen", row().child(self.field(Field::TplGlobal, "Vorlage global: {name}", 260., cx))))
            .child(div().text_color(rgb(DIM)).child("Platzhalter: {name}, {kategorie}, {nummer}, {bpm}, {tonart}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_survive_the_round_trip_and_garbage_is_ignored() {
        assert_eq!(parse_sizes(&sizes_text([190., 112.5, 300.])), Some([190., 112.5, 300.]));
        assert_eq!(parse_sizes("1,2"), None);
        assert_eq!(parse_sizes("1,NaN,3"), None);
    }
}
