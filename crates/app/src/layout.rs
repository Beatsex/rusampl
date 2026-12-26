// Verstellbare Bereiche: Seitenleiste (Breite), Wellenform und Kits (Höhe). Die Liste bekommt den Rest.
use gpui::{div, prelude::*, px, rgba, Context, Div, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Stateful, Window};

use crate::{Root, HOVER};

const HANDLE: f32 = 8.;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pane {
    Sidebar,
    Wave,
    Kits,
}

// shortcut: Größen gelten bis zum Beenden; in `setting` speichern, wenn sie den Neustart überleben sollen.
pub struct Layout {
    sizes: [f32; 3],
    /// Laufendes Ziehen: Bereich, Mausposition und Größe beim Anfassen.
    drag: Option<(Pane, (f32, f32), f32)>,
}

impl Default for Layout {
    fn default() -> Self {
        Layout { sizes: [190., 112., 300.], drag: None }
    }
}

/// Höhe des Decks ohne die Wellenform (Titel, Felder, Griff).
const DECK_CHROME: f32 = 100.;

/// Größe nach dem Ziehen um `delta`, begrenzt so, dass im Fenster noch Platz für den Rest bleibt.
/// `deck` ist die Höhe des Decks über der Liste (0: nichts gewählt).
fn resized(pane: Pane, start: f32, delta: (f32, f32), window: (f32, f32), deck: f32) -> f32 {
    let (size, min, max) = match pane {
        Pane::Sidebar => (start + delta.0, 150., (window.0 - 480.).min(420.)),
        Pane::Wave => (start + delta.1, 60., (window.1 - 360.).min(420.)),
        Pane::Kits => (start - delta.1, 100., window.1 - 240. - deck),
    };
    size.min(max).max(min)
}

fn window_size(window: &Window) -> (f32, f32) {
    let s = window.viewport_size();
    (s.width.into(), s.height.into())
}

impl Root {
    /// Aktuelle Größe; ein inzwischen verkleinertes Fenster begrenzt auch gezogene Werte.
    pub fn pane(&self, pane: Pane, window: &Window) -> f32 {
        let deck = if pane == Pane::Kits { self.deck(window) } else { 0. };
        resized(pane, self.layout.sizes[pane as usize], (0., 0.), window_size(window), deck)
    }

    fn deck(&self, window: &Window) -> f32 {
        match self.entry() {
            Some(_) => self.pane(Pane::Wave, window) + DECK_CHROME,
            None => 0.,
        }
    }

    /// Griff zwischen zwei Bereichen.
    pub fn divider(&self, pane: Pane, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(("divider", pane as usize))
            .flex_none()
            .map(|d| match pane {
                Pane::Sidebar => d.w(px(HANDLE)).h_full().cursor_col_resize(),
                _ => d.h(px(HANDLE)).w_full().cursor_row_resize(),
            })
            .rounded_full()
            .hover(|s| s.bg(rgba(HOVER)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    // Ziehen lässt das Textfeld, in dem man gerade tippt, stehen.
                    cx.stop_propagation();
                    let at = (e.position.x.into(), e.position.y.into());
                    this.layout.drag = Some((pane, at, this.pane(pane, window)));
                }),
            )
    }

    pub fn resize_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pane, from, start)) = self.layout.drag else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            self.layout.drag = None;
            return;
        }
        let delta = (f32::from(e.position.x) - from.0, f32::from(e.position.y) - from.1);
        self.layout.sizes[pane as usize] = resized(pane, start, delta, window_size(window), if pane == Pane::Kits { self.deck(window) } else { 0. });
        cx.notify();
    }

    pub fn resize_end(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.layout.drag = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_follows_the_pointer_and_stays_inside_the_window() {
        let win = (1180., 760.);
        assert_eq!(resized(Pane::Sidebar, 190., (40., 9.), win, 0.), 230.);
        assert_eq!(resized(Pane::Wave, 112., (9., 40.), win, 0.), 152.);
        // Der Griff der Kits sitzt oben: nach oben ziehen macht sie höher.
        assert_eq!(resized(Pane::Kits, 300., (9., -40.), win, 0.), 340.);
        assert_eq!(resized(Pane::Sidebar, 190., (-900., 0.), win, 0.), 150.);
        assert_eq!(resized(Pane::Sidebar, 190., (900., 0.), (720., 520.), 0.), 240.);
        assert_eq!(resized(Pane::Wave, 400., (0., 0.), (720., 520.), 0.), 160.);
        assert_eq!(resized(Pane::Kits, 300., (0., -900.), win, 0.), 520.);
        // Die Wellenform darüber nimmt den Kits Platz, damit der Griff nicht ins Leere zieht.
        assert_eq!(resized(Pane::Kits, 400., (0., 0.), win, 212.), 308.);
    }
}
