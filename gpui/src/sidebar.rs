// SPDX-License-Identifier: GPL-3.0-only

//! The project folders down the side of the window.

use std::{ops::Range, path::Path};

use cosmic_files_gpui::{
    DialogKind,
    chooser::{self, ChooserSettings},
};
use cosmic_gpui::{CosmicTheme, caption, icon, icon_button, rgba};
use gpui::{Context, IntoElement, Window, div, prelude::*, px, uniform_list};

use crate::{config::ConfigState, project::Kind, window::Editor};

const WIDTH: f32 = 240.0;
const ROW_HEIGHT: f32 = 28.0;
const INDENT: f32 = 16.0;

impl Editor {
    pub(crate) fn choose_project(&mut self, cx: &mut Context<Self>) {
        let mut settings = ChooserSettings::new(DialogKind::OpenFolder);
        settings.folder = self.folder();
        let answer = chooser::open(settings, cx);
        cx.spawn(async move |this, cx| {
            // It fails when the chooser is cancelled.
            let Ok(selection) = answer.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                for path in &selection.paths {
                    this.open_project(path, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn open_project(&mut self, folder: &Path, cx: &mut Context<Self>) {
        match self.tree.open(folder) {
            Ok(_) => {
                self.sidebar = true;
                if let Ok(folder) = folder.canonicalize() {
                    self.recent = ConfigState::remember_project(folder);
                }
                self.watch_project();
            }
            Err(error) => self.error = Some(format!("{}: {error}", folder.display()).into()),
        }
        cx.notify();
    }

    /// A folder was clicked to open or close it, or a file to edit it.
    fn select_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.tree.rows().get(index) else {
            return;
        };
        if row.kind == Kind::File {
            let path = row.path.clone();
            self.open_path(&path, cx);
            window.focus(&self.focus, cx);
            self.update_title(window);
        } else {
            self.tree.toggle(index);
            self.watch_project();
        }
        cx.notify();
    }

    fn close_project(&mut self, index: usize, cx: &mut Context<Self>) {
        self.tree.close(index);
        cx.notify();
    }

    pub(crate) fn sidebar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.sidebar || self.tree.rows().is_empty() {
            return None;
        }
        let theme = CosmicTheme::get(cx);
        let list = uniform_list(
            "project",
            self.tree.rows().len(),
            cx.processor(|this, range, _, cx| this.sidebar_rows(range, cx)),
        )
        .size_full();
        Some(
            div()
                .flex_none()
                .w(px(WIDTH))
                .min_h_0()
                .p(px(4.0))
                .border_r_1()
                .border_color(rgba(theme.primary(false).divider))
                .child(list),
        )
    }

    fn sidebar_rows(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let theme = CosmicTheme::get(cx);
        let colors = &theme.text_button;
        let (hover, selected) = (
            rgba(colors.hover),
            rgba(theme.primary(false).component.base),
        );
        let on = rgba(colors.on);
        let editing = self.tabs[self.active].document.path.as_deref();
        let rows: Vec<_> = range
            .filter_map(|index| Some((index, self.tree.rows().get(index)?.clone())))
            .map(|(index, row)| {
                let current = editing == Some(row.path.as_path());
                (index, row, current)
            })
            .collect();
        rows.into_iter()
            .map(|(index, row, current)| {
                let close = (row.depth == 0).then(|| {
                    icon_button(
                        ("close-project", index),
                        "window-close-symbolic",
                        "\u{d7}",
                        cx,
                    )
                    .size(px(24.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_project(index, cx);
                    }))
                });
                div()
                    .id(("project-row", index))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(ROW_HEIGHT))
                    .w_full()
                    .pl(px(4.0 + INDENT * row.depth as f32))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .when(current, |div| div.bg(selected))
                    .hover(move |style| style.bg(hover))
                    .children(row.icon.map(|path| icon(path, px(16.0), on)))
                    .child(
                        caption(row.name)
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis(),
                    )
                    .children(close)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_row(index, window, cx);
                    }))
            })
            .collect()
    }
}
