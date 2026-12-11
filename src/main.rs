// Radar: a desktop app for searching Radicle repositories, issues and patches.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod app;
mod markdown;
mod selectable_text;
mod text_input;
mod theme;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;

fn main() {
    application()
        .with_assets(theme::Assets)
        .run(|cx: &mut App| {
            text_input::bind_keys(cx);
            selectable_text::bind_keys(cx);
            app::bind_keys(cx);

            cx.on_window_closed(|cx, _window_id| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            // `radar heartwood` opens with that search already running.
            let initial_query = std::env::args().skip(1).collect::<Vec<_>>().join(" ");

            // The screenshot script sets this, so its window opens without
            // keyboard focus and can't catch what the user is typing elsewhere.
            let background = std::env::var_os("RADAR_BACKGROUND").is_some();
            let bounds = Bounds::centered(None, size(px(1320.), px(820.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(960.), px(560.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Radar".into()),
                        ..Default::default()
                    }),
                    focus: !background,
                    ..Default::default()
                },
                move |window, cx| {
                    cx.new(|cx| app::Radar::new(&initial_query, app::Backend::live(), window, cx))
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
