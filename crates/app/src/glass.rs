// HyperGlass aus rustyfiles (ADR 0003): bricht und mattiert den Bildschirm hinter dem Fenster; die Wellenform liegt auf einer
// Linse. Nur Windows; sonst und bei jedem Fehler bleibt die Oberfläche deckend.
use gpui::{rgb, rgba, Rgba};
#[cfg(not(windows))]
use gpui::{Bounds, Pixels, Window};

/// Die Glas-Einstellungen von rustyfiles: Unschärfe, Ton, Randbrechung, Sättigung, Oberflächenschleier (je 0..=100).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub on: bool,
    pub values: [u8; 5],
    pub flat_maximized: bool,
    pub freeze_behind: bool,
}

impl Default for Look {
    /// Vics Werte aus rustyfiles (2026-12-28).
    fn default() -> Self {
        Look { on: true, values: [9, 44, 100, 81, 34], flat_maximized: false, freeze_behind: false }
    }
}

impl Look {
    /// Ablage in der Tabelle `setting`: an, die fünf Werte, maximiert flach, hinten einfrieren.
    pub fn text(self) -> String {
        let [a, b, c, d, e] = self.values;
        format!("{},{a},{b},{c},{d},{e},{},{}", u8::from(self.on), u8::from(self.flat_maximized), u8::from(self.freeze_behind))
    }

    /// `None`: unlesbar, die Standardwerte bleiben.
    pub fn parse(text: &str) -> Option<Look> {
        let v: Vec<u8> = text.split(',').map(|x| x.parse().ok()).collect::<Option<_>>()?;
        let [on, a, b, c, d, e, flat, freeze]: [u8; 8] = v.try_into().ok()?;
        Some(Look { on: on != 0, values: [a, b, c, d, e].map(|v| v.min(100)), flat_maximized: flat != 0, freeze_behind: freeze != 0 })
    }

    /// Deckkraft von Fenster und Liste über dem Glas; Kurve wie `glass_washes` in rustyfiles (dunkles Thema).
    pub fn washes(self) -> (u8, u8) {
        let v = f32::from(self.values[4].min(100));
        let wash = |at50: f32, at100: f32| {
            let a = if v <= 50. { at50 * v / 50. } else { at50 + (at100 - at50) * (v - 50.) / 50. };
            (a * 255.).round() as u8
        };
        (wash(0.18, 0.40), wash(0.22, 0.45))
    }
}

/// Flächenfarbe: über laufendem Glas durchscheinend mit `alpha`, sonst deckend.
pub fn surface(color: u32, glass: bool, alpha: u8) -> Rgba {
    if glass {
        rgba((color << 8) | u32::from(alpha))
    } else {
        rgb(color)
    }
}

#[cfg(windows)]
mod imp {
    use gpui::{Bounds, Pixels, Window, WindowBackgroundAppearance};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use rf_glass::{GlassState, LensSpec};

    fn hwnd(window: &Window) -> isize {
        match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        }
    }

    pub fn attach(window: &mut Window) {
        if rf_glass::attach(hwnd(window), true) {
            window.set_background_appearance(WindowBackgroundAppearance::Transparent);
            // Greift erst, wenn "hinten einfrieren" an ist.
            rf_glass::set_freezable(hwnd(window), true);
        }
    }

    /// Gibt die Werte an die Engine.
    pub fn apply(look: super::Look) {
        let [frost, tint, refraction, saturation, _] = look.values.map(f32::from);
        rf_glass::set_look(rf_glass::LookParams { frost, tint, refraction, saturation });
        rf_glass::set_flat_maximized(look.flat_maximized);
        rf_glass::set_freeze_when_behind(look.freeze_behind);
    }

    /// Ob das Glas schon zeichnet; solange es startet, kommt noch ein Frame.
    /// `on == false` nimmt das Glas ganz ab, damit das Fenster wieder in Screenshots erscheint (Windows 10).
    pub fn running(window: &mut Window, on: bool) -> bool {
        if !on {
            if rf_glass::state(hwnd(window)) != GlassState::Off {
                rf_glass::detach(hwnd(window));
                window.set_background_appearance(WindowBackgroundAppearance::Opaque);
            }
            return false;
        }
        if rf_glass::state(hwnd(window)) == GlassState::Off {
            attach(window);
        }
        match rf_glass::state(hwnd(window)) {
            GlassState::Running => true,
            GlassState::Starting => {
                window.request_animation_frame();
                false
            }
            GlassState::Off | GlassState::Failed(_) => false,
        }
    }

    /// Die eine Linse der App, in Fensterkoordinaten; `None` nimmt sie weg.
    pub fn lens(window: &Window, bounds: Option<Bounds<Pixels>>) {
        let scale = window.scale_factor();
        let spec = bounds.map(|b| {
            let rect = [b.origin.x, b.origin.y, b.size.width, b.size.height].map(|v| f32::from(v) * scale);
            LensSpec { key: 1, rect, clip: rect, radius: 8. * scale }
        });
        rf_glass::set_lens(hwnd(window), 0, spec, false);
    }
}

#[cfg(windows)]
pub use imp::{apply, attach, lens, running};

#[cfg(not(windows))]
pub fn attach(_: &mut Window) {}

#[cfg(not(windows))]
pub fn apply(_: Look) {}

#[cfg(not(windows))]
pub fn running(_: &mut Window, _: bool) -> bool {
    false
}

#[cfg(not(windows))]
pub fn lens(_: &Window, _: Option<Bounds<Pixels>>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_survives_the_round_trip_and_washes_follow_rustyfiles() {
        let look = Look { on: false, values: [0, 100, 13, 77, 5], flat_maximized: true, freeze_behind: true };
        assert_eq!(Look::parse(&look.text()), Some(look));
        assert_eq!(Look::parse("1,2,3"), None);
        assert_eq!(Look::parse("1,200,0,0,0,0,0,0").map(|l| l.values[0]), Some(100));
        let at = |v| Look { values: [0, 0, 0, 0, v], ..Look::default() }.washes();
        assert_eq!((at(0), at(50), at(100)), ((0, 0), (46, 56), (102, 115)));
    }
}
