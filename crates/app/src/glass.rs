// HyperGlass aus rustyfiles (ADR 0003): bricht und mattiert den Bildschirm hinter dem Fenster; die Wellenform liegt auf einer
// Linse. Nur Windows; sonst und bei jedem Fehler bleibt die Oberfläche deckend.
use gpui::{rgb, rgba, Rgba};
#[cfg(not(windows))]
use gpui::{Bounds, Pixels, Window};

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
        }
    }

    /// Ob das Glas schon zeichnet; solange es startet, kommt noch ein Frame.
    pub fn running(window: &mut Window) -> bool {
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
pub use imp::{attach, lens, running};

#[cfg(not(windows))]
pub fn attach(_: &mut Window) {}

#[cfg(not(windows))]
pub fn running(_: &mut Window) -> bool {
    false
}

#[cfg(not(windows))]
pub fn lens(_: &Window, _: Option<Bounds<Pixels>>) {}
