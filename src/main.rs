// Radar: a desktop app for searching Radicle repositories, issues and patches.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod app;
mod cli;
mod crash;
mod i18n;
mod local_node;
mod log;
mod markdown;
mod motion;
mod net;
mod old_files;
mod recent;
mod selectable_text;
mod smooth_scroll;
mod text_input;
mod theme;
mod updates;
mod window_state;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;

fn main() {
    // `radar --version` and `radar --help` answer and exit before anything
    // else: no log, no window.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(text) = cli::answer(&args) {
        cli::print(&text);
        return;
    }

    // First, so a panic anywhere after this is written to the log.
    let log_path = log::path();
    if let Some(path) = &log_path {
        crash::install(path.clone());
    }
    let crashed_last_time = log_path.as_deref().is_some_and(crash::take_marker);

    application()
        .with_assets(theme::Assets)
        .run(move |cx: &mut App| {
            i18n::init();
            theme::init();
            // Less motion: placeholders stop pulsing and scrolling stops gliding.
            cx.set_reduce_motion(motion::reduced());
            text_input::bind_keys(cx);
            selectable_text::bind_keys(cx);
            app::bind_keys(cx);
            cx.background_spawn(async { old_files::remove() }).detach();

            cx.on_window_closed(|cx, _window_id| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            // `radar heartwood` opens with that search already running.
            let initial_query = args.join(" ");

            // The screenshot script sets this, so its window opens without
            // keyboard focus and can't catch what the user is typing elsewhere.
            let background = std::env::var_os("RADAR_BACKGROUND").is_some();
            // Reopen where the window was, unless that screen is gone.
            let screens: Vec<_> = cx.displays().iter().map(|d| d.bounds()).collect();
            let state_path = window_state::path();
            let saved = state_path
                .as_deref()
                .and_then(|path| {
                    window_state::SavedWindow::load(path)
                        .inspect_err(|error| {
                            log::error(format!(
                                "Could not read the window's place {}: {error}",
                                path.display()
                            ))
                        })
                        .ok()
                        .flatten()
                })
                .filter(|saved| !background && saved.is_visible_on(&screens));
            let window_bounds = match saved {
                Some(saved) => saved.window_bounds(),
                None => {
                    WindowBounds::Windowed(Bounds::centered(None, size(px(1320.), px(820.)), cx))
                }
            };
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(window_bounds),
                    window_min_size: Some(size(
                        px(window_state::MIN_WIDTH),
                        px(window_state::MIN_HEIGHT),
                    )),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Radar".into()),
                        // Radar draws its own title bar on Windows and macOS.
                        // Linux keeps the one its desktop provides.
                        appears_transparent: app::CUSTOM_TITLEBAR,
                        traffic_light_position: Some(gpui::point(px(14.), px(10.))),
                    }),
                    // Lets a Linux desktop match the window to radar.desktop and
                    // its icon.
                    app_id: Some("radar".into()),
                    focus: !background,
                    ..Default::default()
                },
                move |window, cx| {
                    // Save the size and position when the window closes.
                    if let Some(path) = state_path.filter(|_| !background) {
                        window.on_window_should_close(cx, move |window, _| {
                            let saved =
                                window_state::SavedWindow::from_window(window.window_bounds());
                            saved.save_or_log(&path, &log::error);
                            true
                        });
                    }
                    cx.new(|cx| {
                        let mut radar =
                            app::Radar::new(&initial_query, app::Backend::live(), window, cx);
                        if let Some(log) = log_path.filter(|_| crashed_last_time) {
                            radar.say_closed_unexpectedly(&log, cx);
                        }
                        radar
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
