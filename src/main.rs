mod app;
mod convert;

use gpui::{
    App, Application, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds,
    WindowOptions, actions, prelude::*, px, size,
};

use crate::app::ConverterView;

actions!(image_converter, [Quit]);

fn main() {
    Application::new().run(|cx: &mut App| {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus(vec![Menu {
            name: "Image Converter".into(),
            items: vec![MenuItem::action("Quit Image Converter", Quit)],
        }]);

        let bounds = Bounds::centered(None, size(px(760.), px(640.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Image Converter".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(560.), px(480.))),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| ConverterView::new(window, cx)),
        )
        .expect("failed to open the main window");

        // Closing the only window should end the app.
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
