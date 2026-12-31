//! Mini-Fenster neben der DAW: nur Suche, Deck und Liste; unter Windows immer im Vordergrund.
use gpui::{px, size, Context, Window};

use crate::Root;

impl Root {
    pub fn toggle_mini(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.full_size.take() {
            Some(full) => window.resize(full),
            None => {
                self.full_size = Some(window.viewport_size());
                window.resize(size(px(460.), px(560.)));
                self.settings.open = false;
                // Sonst lösten Buchstaben unsichtbare Pads aus.
                self.kits.open = false;
            }
        }
        set_topmost(window, self.full_size.is_some(), cx);
    }
}

/// Unter Linux gibt es dafür keinen allgemeinen Weg, dort bleibt es beim kleinen Fenster.
#[cfg(not(windows))]
fn set_topmost(_: &Window, _: bool, _: &mut Context<Root>) {}

#[cfg(windows)]
fn set_topmost(window: &Window, on: bool, cx: &mut Context<Root>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[link(name = "user32")]
    extern "system" {
        fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    }
    const NOSIZE_NOMOVE_NOACTIVATE: u32 = 0x0001 | 0x0002 | 0x0010;
    let Ok(RawWindowHandle::Win32(h)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) else { return };
    let hwnd = h.hwnd.get();
    let after = if on { -1 } else { -2 }; // HWND_TOPMOST / HWND_NOTOPMOST
    // Erst nach diesem Durchlauf: Windows ruft dabei in die Fensterprozedur zurück.
    cx.spawn(async move |_, _| {
        // SAFETY: Handle des eigenen Fensters, keine Zeiger; ein geschlossenes Fenster liefert nur 0.
        unsafe { SetWindowPos(hwnd, after, 0, 0, 0, 0, NOSIZE_NOMOVE_NOACTIVATE) };
    })
    .detach();
}
