//! A browser prototype: the window, tab strip and address bar are drawn with GPUI, and each
//! tab's page is drawn by a web engine behind the [`engine::Engine`] trait (CEF for now).

/// A keystroke with the app-shortcut modifier: Cmd on macOS, Ctrl everywhere else.
#[cfg(target_os = "macos")]
macro_rules! secondary {
    ($key:literal) => {
        concat!("cmd-", $key)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! secondary {
    ($key:literal) => {
        concat!("ctrl-", $key)
    };
}

mod address;
mod cef_engine;
mod engine;
mod options;
mod shell;
mod tabs;
mod text_input;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use std::path::PathBuf;
use std::sync::Arc;

const APP_NAME: &str = "rust-gpui-browser";

/// Where cookies, cache and site data live. Override with `BROWSER_PROFILE_DIR`.
fn profile_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("BROWSER_PROFILE_DIR").filter(|dir| !dir.is_empty()) {
        return PathBuf::from(dir);
    }
    let base = if cfg!(target_os = "windows") {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
    };
    base.unwrap_or_else(std::env::temp_dir).join(APP_NAME)
}

fn application() -> gpui::Application {
    // The page view is embedded as an X11 child window, so the shell must be an X11 window
    // too. On a Wayland session this runs through XWayland.
    #[cfg(target_os = "linux")]
    return gpui_platform::linux(gpui::WindowingModes::X11);
    #[cfg(not(target_os = "linux"))]
    return gpui_platform::application();
}

fn main() {
    // Chromium's helper processes are this same executable; they never reach the UI code.
    if let Some(exit_code) = cef_engine::run_subprocess_if_needed() {
        std::process::exit(exit_code);
    }
    let options = options::Options::parse(std::env::args().skip(1));

    application().run(move |cx: &mut App| {
        cx.bind_keys(text_input::key_bindings());
        cx.bind_keys(shell::key_bindings());

        // CEF asks for work from any thread; the shell's pump loop receives it on the UI thread.
        let (pump_sender, pump_requests) = futures::channel::mpsc::unbounded::<i64>();
        let schedule: cef_engine::PumpScheduler = Arc::new(move |delay_ms| {
            pump_sender.unbounded_send(delay_ms).ok();
        });
        let engine = match cef_engine::CefEngine::new(&profile_dir(), schedule) {
            Ok(engine) => engine,
            Err(error) => {
                eprintln!("{APP_NAME}: {error}");
                cx.quit();
                return;
            }
        };

        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(APP_NAME.into()),
                    ..Default::default()
                }),
                app_id: Some(APP_NAME.into()),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    shell::BrowserShell::new(Box::new(engine), pump_requests, options, window, cx)
                })
            },
        )
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}
