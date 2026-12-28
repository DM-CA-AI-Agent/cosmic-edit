// SPDX-License-Identifier: GPL-3.0-only

//! `cosmic-edit-gpui [file or folder…]`

mod config;
mod document;
mod drawer;
mod git;
mod git_panel;
mod project;
mod project_search;
mod raster;
mod search;
mod sidebar;
mod statistics;
mod text;
mod view;
mod window;

use std::path::PathBuf;

use cosmic_gpui::{CosmicTheme, Mode};
use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};

use crate::config::{APP_ID, AppTheme, Config};

/// Draws in the chosen theme, or in the desktop's.
fn follow_theme(theme: AppTheme, cx: &mut App) {
    let mode = match theme {
        AppTheme::System => Mode::System,
        AppTheme::Dark => Mode::Dark,
        AppTheme::Light => Mode::Light,
    };
    CosmicTheme::set_mode(mode, cx);
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();

    gpui_platform::application().run(move |cx: &mut App| {
        follow_theme(Config::load().app_theme, cx);
        CosmicTheme::follow_changes(cx);
        cosmic_files_gpui::init(cx);
        text::localize();
        window::bind_keys(cx);

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1024.0), px(768.0)),
                cx,
            ))),
            window_min_size: Some(size(px(360.0), px(180.0))),
            app_id: Some(APP_ID.into()),
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            cx.new(|cx| window::Editor::new(paths, window, cx))
        });
        // Without a window there is nothing to close, so quit instead of lingering.
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                log::error!("failed to open the window: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}
