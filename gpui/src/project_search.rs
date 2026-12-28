// SPDX-License-Identifier: GPL-3.0-only

//! Searching the open projects, and going to what is found.

use std::{ops::Range, path::PathBuf};

use cosmic_gpui::{CosmicTheme, TextInput, TextInputEvent, caption, rgba};
use cosmic_text::{Cursor, Edit, Selection};
use gpui::{
    Context, Entity, Focusable, Subscription, Task, Window, div, prelude::*, px, uniform_list,
};

use crate::{
    drawer::Drawer,
    search::{self, Found},
    text::text,
    window::Editor,
};

const ROW_HEIGHT: f32 = 24.0;

/// One row of the results: a file's name, or a line in it.
#[derive(Clone, Copy)]
enum Row {
    File(usize),
    Line(usize, usize),
}

pub struct ProjectSearch {
    input: Entity<TextInput>,
    found: Found,
    rows: Vec<Row>,
    message: Option<String>,
    /// Replacing it gives up on the search before.
    running: Option<Task<()>>,
    _submitted: Subscription,
}

impl Editor {
    pub(crate) fn open_project_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_search.is_none() {
            let input =
                cx.new(|cx| TextInput::new(text("project-search"), cx).keep_text_on_escape());
            let submitted = cx.subscribe(&input, |this, _, event, cx| {
                if matches!(event, TextInputEvent::Submitted) {
                    this.search_projects(cx);
                }
            });
            self.project_search = Some(ProjectSearch {
                input,
                found: Found::default(),
                rows: Vec::new(),
                message: None,
                running: None,
                _submitted: submitted,
            });
        }
        self.drawer = Some(Drawer::Search);
        if let Some(search) = &self.project_search {
            let focus = search.input.focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn search_projects(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = self
            .tree
            .rows()
            .iter()
            .filter(|row| row.depth == 0)
            .map(|row| row.path.clone())
            .collect();
        let Some(state) = &mut self.project_search else {
            return;
        };
        let pattern = state.input.read(cx).text().to_owned();
        state.rows.clear();
        state.found = Found::default();
        state.running = None;
        if roots.is_empty() {
            state.message = Some(text("open-project").to_string());
        } else if !pattern.is_empty() {
            state.message = Some("\u{2026}".to_owned());
            let found = cx
                .background_executor()
                .spawn(async move { search::search(&roots, &pattern) });
            state.running = Some(cx.spawn(async move |this, cx| {
                let found = found.await;
                // It fails only once the window has gone.
                let _ = this.update(cx, |this, cx| this.searched(found, cx));
            }));
        } else {
            state.message = None;
        }
        cx.notify();
    }

    fn searched(&mut self, found: Result<Found, String>, cx: &mut Context<Self>) {
        let Some(state) = &mut self.project_search else {
            return;
        };
        match found {
            Ok(found) => {
                state.rows = found
                    .files
                    .iter()
                    .enumerate()
                    .flat_map(|(file, hits)| {
                        std::iter::once(Row::File(file))
                            .chain((0..hits.lines.len()).map(move |line| Row::Line(file, line)))
                    })
                    .collect();
                let count: usize = found.files.iter().map(|hits| hits.lines.len()).sum();
                let more = if found.cut_short { "+" } else { "" };
                state.message = Some(format!("{count}{more}"));
                state.found = found;
            }
            Err(error) => state.message = Some(error),
        }
        cx.notify();
    }

    fn go_to_hit(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &self.project_search else {
            return;
        };
        let Some(&Row::Line(file, line)) = state.rows.get(row) else {
            return;
        };
        let hits = &state.found.files[file];
        let (path, hit) = (hits.path.clone(), hits.lines[line].clone());
        self.open_path(&path, cx);
        let editor = &mut self.tabs[self.active].document.editor;
        // The file may have changed since it was searched.
        let cursor = editor.with_buffer(|buffer| {
            let line = (hit.number - 1).min(buffer.lines.len().saturating_sub(1));
            let text = buffer.lines.get(line).map_or("", |line| line.text());
            let mut column = hit.column.min(text.len());
            while !text.is_char_boundary(column) {
                column -= 1;
            }
            Cursor::new(line, column)
        });
        editor.set_selection(Selection::None);
        editor.set_cursor(cursor);
        editor.set_redraw(true);
        window.focus(&self.focus, cx);
        self.update_title(window);
        cx.notify();
    }

    pub(crate) fn search_rows(&self, cx: &mut Context<Self>) -> gpui::Div {
        let column = div().flex().flex_col().flex_1().min_h_0().gap(px(8.0));
        let Some(state) = &self.project_search else {
            return column;
        };
        column
            .child(state.input.clone())
            .children(state.message.clone().map(caption))
            .child(
                uniform_list(
                    "found",
                    state.rows.len(),
                    cx.processor(|this, range, _, cx| this.found_rows(range, cx)),
                )
                .flex_1(),
            )
    }

    fn found_rows(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let theme = CosmicTheme::get(cx);
        let hover = rgba(theme.text_button.hover);
        let accent = rgba(theme.accent_color());
        let Some(state) = &self.project_search else {
            return Vec::new();
        };
        let roots: Vec<&std::path::Path> = self
            .tree
            .rows()
            .iter()
            .filter(|row| row.depth == 0)
            .filter_map(|row| row.path.parent())
            .collect();
        let shown: Vec<_> = range
            .filter_map(|index| {
                let row = *state.rows.get(index)?;
                Some(match row {
                    Row::File(file) => {
                        let path = &state.found.files[file].path;
                        // From the project's own folder on.
                        let short = roots
                            .iter()
                            .find_map(|root| path.strip_prefix(root).ok())
                            .unwrap_or(path);
                        (index, None, short.display().to_string())
                    }
                    Row::Line(file, line) => {
                        let line = &state.found.files[file].lines[line];
                        (index, Some(line.number), line.text.trim_start().to_owned())
                    }
                })
            })
            .collect();
        shown
            .into_iter()
            .map(|(index, number, words)| {
                div()
                    .id(("found-row", index))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(ROW_HEIGHT))
                    .w_full()
                    .px(px(4.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .rounded(px(4.0))
                    .when(number.is_none(), |div| div.text_color(accent))
                    .when(number.is_some(), |row| {
                        row.cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.go_to_hit(index, window, cx);
                            }))
                    })
                    .children(number.map(|number| caption(number.to_string()).w(px(36.0))))
                    .child(caption(words).min_w_0().text_ellipsis())
            })
            .collect()
    }
}
