// SPDX-License-Identifier: GPL-3.0-only

//! The panel down the right of the window: settings, or what is in the document.

use cosmic_gpui::{
    CosmicTheme, Dropdown, about, caption, divider, heading, icon_button, rgba, scroll, switch,
};
use cosmic_text::Edit;
use gpui::{AnyElement, Context, IntoElement, SharedString, div, prelude::*, px};

use crate::{
    config::{APP_ID, AppTheme, Config},
    document,
    statistics::Statistics,
    text::{label, text},
    window::Editor,
};

const WIDTH: f32 = 320.0;
const REPOSITORY: &str = "https://github.com/pop-os/cosmic-edit";
const ZOOM_STEPS: [u16; 6] = [25, 50, 75, 100, 150, 200];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Drawer {
    Settings,
    Statistics,
    Search,
    Git,
    About,
}

/// One setting, named on the left.
fn row(label: &str, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .min_h(px(36.0))
        .child(caption(text(label)))
        .child(control)
}

impl Editor {
    pub(crate) fn toggle_drawer(&mut self, drawer: Drawer, cx: &mut Context<Self>) {
        self.drawer = (self.drawer != Some(drawer)).then_some(drawer);
        if self.drawer == Some(Drawer::Settings) && self.fixed_width.is_empty() {
            self.fixed_width = document::fixed_width_fonts(&self.fonts);
        }
        cx.notify();
    }

    /// A dropdown over `values` that writes the chosen one to the settings.
    fn choice<T: Clone + PartialEq + 'static>(
        &self,
        id: &'static str,
        values: Vec<T>,
        name: impl Fn(&T) -> String,
        current: &T,
        change: fn(&mut Config, T),
        cx: &mut Context<Self>,
    ) -> Dropdown {
        let labels = values.iter().map(name).collect();
        let selected = values.iter().position(|value| value == current);
        let this = cx.weak_entity();
        Dropdown::new(id, labels, selected, move |index, _, cx| {
            let Some(value) = values.get(*index).cloned() else {
                return;
            };
            // It fails only once the window has gone.
            let _ = this.update(cx, |this, cx| this.set(|config| change(config, value), cx));
        })
    }

    fn settings_rows(&self, cx: &mut Context<Self>) -> gpui::Div {
        let config = self.config.clone();
        let themes = document::theme_names();
        let app_theme = {
            let values = [AppTheme::System, AppTheme::Dark, AppTheme::Light];
            let labels = values
                .iter()
                .map(|theme| {
                    text(match theme {
                        AppTheme::System => "match-desktop",
                        AppTheme::Dark => "dark",
                        AppTheme::Light => "light",
                    })
                    .to_string()
                })
                .collect();
            let selected = values.iter().position(|theme| *theme == config.app_theme);
            let this = cx.weak_entity();
            Dropdown::new("app-theme", labels, selected, move |index, _, cx| {
                if let Some(&theme) = values.get(*index) {
                    let _ = this.update(cx, |this, cx| this.set_theme(theme, cx));
                }
            })
        };
        let syntax_dark = self.choice(
            "syntax-dark",
            themes.clone(),
            String::clone,
            &config.syntax_theme_dark,
            |config, name| config.syntax_theme_dark = name,
            cx,
        );
        let syntax_light = self.choice(
            "syntax-light",
            themes,
            String::clone,
            &config.syntax_theme_light,
            |config, name| config.syntax_theme_light = name,
            cx,
        );
        let font = self.choice(
            "font",
            self.fixed_width.clone(),
            String::clone,
            &config.font_name,
            |config, name| config.font_name = name,
            cx,
        );
        let size = self.choice(
            "font-size",
            (4..=32).collect(),
            |size| format!("{size}px"),
            &config.font_size,
            |config, size| config.font_size = size,
            cx,
        );
        let zoom = self.choice(
            "zoom-step",
            ZOOM_STEPS.to_vec(),
            |step| format!("{}px", f32::from(*step) / 100.0),
            &config.font_size_zoom_step_mul_100,
            |config, step| config.font_size_zoom_step_mul_100 = step,
            cx,
        );
        let vim = switch("vim", config.vim_bindings, cx).on_click(cx.listener(|this, _, _, cx| {
            this.set(|config| config.vim_bindings = !config.vim_bindings, cx);
        }));
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(heading(text("appearance")))
            .child(row("theme", app_theme))
            .child(row("syntax-dark", syntax_dark))
            .child(row("syntax-light", syntax_light))
            .child(row("default-font", font))
            .child(row("default-font-size", size))
            .child(row("default-zoom-step", zoom))
            .child(divider(cx))
            .child(heading(text("keyboard-shortcuts")))
            .child(row("enable-vim-bindings", vim))
    }

    fn statistics_rows(&self) -> gpui::Div {
        let counts = self.tabs[self.active]
            .document
            .editor
            .with_buffer(|buffer| Statistics::of(buffer.lines.iter().map(|line| line.text())));
        [
            ("word-count", counts.words),
            ("character-count", counts.characters),
            ("character-count-no-spaces", counts.characters_no_spaces),
            ("line-count", counts.lines),
        ]
        .into_iter()
        .fold(div().flex().flex_col(), |rows, (label, count)| {
            rows.child(row(label, caption(count.to_string())))
        })
    }

    pub(crate) fn drawer(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let drawer = self.drawer?;
        let (title, content): (SharedString, AnyElement) = match drawer {
            Drawer::Settings => (
                text("settings"),
                scroll("drawer", self.settings_rows(cx))
                    .flex_1()
                    .into_any_element(),
            ),
            Drawer::Statistics => (
                text("document-statistics"),
                self.statistics_rows().into_any_element(),
            ),
            // The results scroll by themselves.
            Drawer::Search => (
                text("project-search"),
                self.search_rows(cx).into_any_element(),
            ),
            Drawer::Git => (text("git-management"), self.git_rows(cx).into_any_element()),
            Drawer::About => (
                label("menu-about"),
                about(
                    APP_ID,
                    text("cosmic-text-editor"),
                    env!("CARGO_PKG_VERSION"),
                    "GPL-3.0-only",
                    [
                        (text("repository"), REPOSITORY.to_owned()),
                        (text("support"), format!("{REPOSITORY}/issues")),
                    ],
                    cx,
                )
                .into_any_element(),
            ),
        };
        let border = rgba(CosmicTheme::get(cx).primary(false).divider);
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .child(heading(title))
            .child(
                icon_button("close-drawer", "window-close-symbolic", "\u{d7}", cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_drawer(drawer, cx))),
            );
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(WIDTH))
                .min_h_0()
                .gap(px(8.0))
                .p(px(12.0))
                .border_l_1()
                .border_color(border)
                .child(header)
                .child(content),
        )
    }
}
