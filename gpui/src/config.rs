// SPDX-License-Identifier: GPL-3.0-only

//! The same settings, under the same name and version, as the libcosmic app.

use std::{collections::VecDeque, path::PathBuf};

use cosmic_config::{CosmicConfigEntry, cosmic_config_derive::CosmicConfigEntry};
use cosmic_text::Metrics;
use serde::{Deserialize, Serialize};

pub const APP_ID: &str = "com.system76.CosmicEdit";
const VERSION: u64 = 1;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum AppTheme {
    Dark,
    Light,
    System,
}

#[derive(Clone, CosmicConfigEntry, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Config {
    pub app_theme: AppTheme,
    pub auto_indent: bool,
    pub find_case_sensitive: bool,
    pub find_use_regex: bool,
    pub find_wrap_around: bool,
    pub font_name: String,
    pub font_size: u16,
    pub font_size_zoom_step_mul_100: u16,
    pub highlight_current_line: bool,
    pub line_numbers: bool,
    pub syntax_theme_dark: String,
    pub syntax_theme_light: String,
    pub tab_width: u16,
    pub vim_bindings: bool,
    pub word_wrap: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            app_theme: AppTheme::System,
            auto_indent: true,
            find_case_sensitive: false,
            find_use_regex: false,
            find_wrap_around: true,
            font_name: "Noto Sans Mono".to_string(),
            font_size: 14,
            font_size_zoom_step_mul_100: 100,
            highlight_current_line: true,
            line_numbers: true,
            syntax_theme_dark: "COSMIC Dark".to_string(),
            syntax_theme_light: "COSMIC Light".to_string(),
            tab_width: 4,
            vim_bindings: false,
            word_wrap: true,
        }
    }
}

impl Config {
    fn handler() -> Option<cosmic_config::Config> {
        cosmic_config::Config::new(APP_ID, VERSION)
            .inspect_err(|error| log::error!("cannot open the settings: {error}"))
            .ok()
    }

    pub fn load() -> Self {
        let Some(handler) = Self::handler() else {
            return Self::default();
        };
        Self::get_entry(&handler).unwrap_or_else(|(errors, config)| {
            log::info!("errors loading the settings: {errors:?}");
            config
        })
    }

    /// Changes the stored settings and returns them as they now are.
    pub fn update(change: impl FnOnce(&mut Self)) -> Self {
        let mut config = Self::load();
        change(&mut config);
        if let Some(handler) = Self::handler()
            && let Err(error) = config.write_entry(&handler)
        {
            log::error!("cannot save the settings: {error}");
        }
        config
    }

    /// The font and line size, `zoom` steps away from the chosen one.
    pub fn metrics(&self, zoom: i8) -> Metrics {
        let step = f32::from(self.font_size_zoom_step_mul_100) / 100.0;
        let size = (f32::from(self.font_size).max(1.0) + f32::from(zoom) * step).max(1.0);
        Metrics::new(size, (size * 1.4).ceil())
    }

    pub fn find_regex(&self, pattern: &str) -> Result<regex::Regex, regex::Error> {
        let pattern = if self.find_use_regex {
            pattern.to_owned()
        } else {
            regex::escape(pattern)
        };
        regex::RegexBuilder::new(&pattern)
            .case_insensitive(!self.find_case_sensitive)
            .build()
    }
}

/// What was opened lately, shared with the libcosmic app.
#[derive(Clone, CosmicConfigEntry, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ConfigState {
    pub recent_files: VecDeque<PathBuf>,
    pub recent_projects: VecDeque<PathBuf>,
}

const RECENT: usize = 10;

/// Puts `path` at the head of `list`, where it appears once.
fn remember(list: &mut VecDeque<PathBuf>, path: PathBuf) {
    list.retain(|old| *old != path);
    list.push_front(path);
    list.truncate(RECENT);
}

impl ConfigState {
    fn handler() -> Option<cosmic_config::Config> {
        cosmic_config::Config::new_state(APP_ID, VERSION)
            .inspect_err(|error| log::error!("cannot open the state: {error}"))
            .ok()
    }

    pub fn load() -> Self {
        let Some(handler) = Self::handler() else {
            return Self::default();
        };
        Self::get_entry(&handler).unwrap_or_else(|(errors, state)| {
            log::info!("errors loading the state: {errors:?}");
            state
        })
    }

    fn update(change: impl FnOnce(&mut Self)) -> Self {
        let mut state = Self::load();
        change(&mut state);
        if let Some(handler) = Self::handler()
            && let Err(error) = state.write_entry(&handler)
        {
            log::error!("cannot save the state: {error}");
        }
        state
    }

    pub fn remember_file(path: PathBuf) -> Self {
        Self::update(|state| remember(&mut state.recent_files, path))
    }

    pub fn remember_project(path: PathBuf) -> Self {
        Self::update(|state| remember(&mut state.recent_projects, path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_entries_move_to_the_front_and_only_ten_are_kept() {
        let mut list = VecDeque::new();
        for number in 0..12 {
            remember(&mut list, PathBuf::from(number.to_string()));
        }
        remember(&mut list, PathBuf::from("5"));
        assert_eq!(list.len(), RECENT);
        assert_eq!(list[0], PathBuf::from("5"));
        assert_eq!(
            list.iter()
                .filter(|p| **p == *std::path::Path::new("5"))
                .count(),
            1
        );
    }
}
