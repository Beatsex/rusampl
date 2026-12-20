// Native Oberfläche (ADR 0002). Erst das Gerüst: ein leeres Fenster.
use gpui::{div, prelude::*, px, rgb, size, App, Bounds, Context, Window, WindowBounds, WindowOptions};

struct Root;

impl Render for Root {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0x1c1c1e))
            .text_color(rgb(0xffffff))
            .flex()
            .items_center()
            .justify_center()
            .child("rusampl")
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1100.), px(700.)), cx);
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| cx.new(|_| Root),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
