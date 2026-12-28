// SPDX-License-Identifier: GPL-3.0-only

//! The changes in the open projects, staging them, and reading a diff.

use std::{
    io,
    ops::Range,
    path::{Path, PathBuf},
};

use cosmic_gpui::{Button, ButtonKind, CosmicTheme, caption, icon_button, rgba};
use gpui::{Context, IntoElement, Task, div, prelude::*, px, uniform_list};

use crate::{
    drawer::Drawer,
    git::{self, Change, DiffLine, LineKind, Status},
    text::text,
    window::Editor,
};

const ROW_HEIGHT: f32 = 30.0;
const LINE_HEIGHT: f32 = 20.0;

#[derive(Clone)]
enum Row {
    Repository(String),
    Heading(&'static str),
    Change {
        repository: PathBuf,
        status: Status,
        staged: bool,
    },
}

#[derive(Default)]
pub struct Changes {
    rows: Vec<Row>,
    message: Option<String>,
    /// Replacing it gives up on the reading before.
    reading: Option<Task<()>>,
}

/// The diff shown in place of the text.
pub struct Diff {
    title: String,
    lines: Vec<DiffLine>,
}

fn rows(repositories: &[PathBuf]) -> io::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for repository in repositories {
        let all = git::status(repository)?;
        let name = repository.file_name().unwrap_or(repository.as_os_str());
        rows.push(Row::Repository(name.to_string_lossy().into_owned()));
        for (heading, staged) in [("unstaged-changes", false), ("staged-changes", true)] {
            let mut changes = all
                .iter()
                .filter(|status| {
                    if staged {
                        status.staged.is_some()
                    } else {
                        status.unstaged.is_some()
                    }
                })
                .peekable();
            if changes.peek().is_some() {
                rows.push(Row::Heading(heading));
            }
            rows.extend(changes.map(|status| Row::Change {
                repository: repository.clone(),
                status: status.clone(),
                staged,
            }));
        }
    }
    Ok(rows)
}

impl Editor {
    /// Reads the status of every open project again.
    pub(crate) fn read_changes(&mut self, cx: &mut Context<Self>) {
        let mut repositories: Vec<PathBuf> = self
            .tree
            .rows()
            .iter()
            .filter(|row| row.depth == 0)
            .filter_map(|row| git::top(&row.path))
            .collect();
        repositories.dedup();
        if repositories.is_empty() {
            self.changes.rows.clear();
            self.changes.message = Some(text("git-management-description").to_string());
            self.changes.reading = None;
            cx.notify();
            return;
        }
        let found = cx
            .background_executor()
            .spawn(async move { rows(&repositories) });
        self.changes.reading = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            // It fails only once the window has gone.
            let _ = this.update(cx, |this, cx| {
                match found {
                    Ok(rows) => {
                        this.changes.rows = rows;
                        this.changes.message = None;
                    }
                    Err(error) => this.changes.message = Some(error.to_string()),
                }
                cx.notify();
            });
        }));
    }

    fn set_staged(&mut self, repository: &Path, path: &Path, stage: bool, cx: &mut Context<Self>) {
        let done = if stage {
            git::stage(repository, path)
        } else {
            git::unstage(repository, path)
        };
        if let Err(error) = done {
            self.error = Some(error.to_string().into());
        }
        self.read_changes(cx);
    }

    fn show_change(
        &mut self,
        repository: &Path,
        status: &Status,
        staged: bool,
        cx: &mut Context<Self>,
    ) {
        // There is nothing to compare a new file with, so it is opened as it is.
        if status.untracked {
            self.open_path(&repository.join(&status.path), cx);
            return;
        }
        match git::diff(repository, &status.path, staged) {
            Ok(lines) => {
                self.diff = Some(Diff {
                    title: status.path.display().to_string(),
                    lines,
                });
            }
            Err(error) => self.error = Some(error.to_string().into()),
        }
        cx.notify();
    }

    pub(crate) fn git_rows(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(8.0))
            .children(self.changes.message.clone().map(caption))
            .child(
                uniform_list(
                    "changes",
                    self.changes.rows.len(),
                    cx.processor(|this, range, _, cx| this.change_rows(range, cx)),
                )
                .flex_1(),
            )
    }

    fn change_rows(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let theme = CosmicTheme::get(cx);
        let hover = rgba(theme.text_button.hover);
        let added = rgba(theme.success_color());
        let deleted = rgba(theme.destructive_color());
        let modified = rgba(theme.warning_color());
        let rows: Vec<(usize, Row)> = range
            .filter_map(|index| Some((index, self.changes.rows.get(index)?.clone())))
            .collect();
        rows.into_iter()
            .map(|(index, row)| {
                let line = div()
                    .id(("change-row", index))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(ROW_HEIGHT))
                    .w_full()
                    .px(px(4.0))
                    .rounded(px(4.0))
                    .whitespace_nowrap();
                match row {
                    Row::Repository(name) => line.child(cosmic_gpui::heading(name)),
                    Row::Heading(heading) => line.child(caption(text(heading))),
                    Row::Change {
                        repository,
                        status,
                        staged,
                    } => {
                        let change = if staged {
                            status.staged
                        } else {
                            status.unstaged
                        };
                        let (mark, color) = match change {
                            Some(Change::Added) => ("+", added),
                            Some(Change::Deleted) => ("\u{2212}", deleted),
                            _ => ("\u{2022}", modified),
                        };
                        let name = match &status.old_path {
                            Some(old) => {
                                format!("{} \u{2192} {}", old.display(), status.path.display())
                            }
                            None => status.path.display().to_string(),
                        };
                        let act = {
                            let (repository, path) = (repository.clone(), status.path.clone());
                            let label = text(if staged { "unstage" } else { "stage" });
                            Button::new(("stage", index), label)
                                .kind(ButtonKind::Text)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.set_staged(&repository, &path, !staged, cx);
                                }))
                        };
                        line.cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .child(div().w(px(10.0)).text_color(color).child(mark))
                            .child(
                                caption(name)
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis(),
                            )
                            .child(act)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.show_change(&repository, &status, staged, cx);
                            }))
                    }
                }
            })
            .collect()
    }

    /// The diff being read, if there is one, to go where the text is.
    pub(crate) fn diff_view(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let diff = self.diff.as_ref()?;
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .px(px(8.0))
            .child(cosmic_gpui::heading(diff.title.clone()))
            .child(
                icon_button("close-diff", "window-close-symbolic", "\u{d7}", cx).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.diff = None;
                        cx.notify();
                    }),
                ),
            );
        let lines = uniform_list(
            "diff",
            diff.lines.len(),
            cx.processor(|this, range, _, cx| this.diff_lines(range, cx)),
        )
        .flex_1();
        Some(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(header)
                .child(lines),
        )
    }

    fn diff_lines(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let theme = CosmicTheme::get(cx);
        let tint = |mut color: gpui::Rgba| {
            color.a = 0.2;
            color
        };
        let added = tint(rgba(theme.success_color()));
        let deleted = tint(rgba(theme.destructive_color()));
        let quiet = rgba(theme.accent_color());
        let font = gpui::SharedString::from(self.config.font_name.clone());
        let Some(diff) = &self.diff else {
            return Vec::new();
        };
        diff.lines
            .get(range)
            .unwrap_or_default()
            .iter()
            .map(|line| {
                let number = |number: Option<usize>| {
                    div()
                        .w(px(40.0))
                        .flex_none()
                        .child(number.map_or_else(String::new, |number| number.to_string()))
                };
                let sign = match line.kind {
                    LineKind::Added => "+",
                    LineKind::Deleted => "-",
                    LineKind::Hunk | LineKind::Context => " ",
                };
                div()
                    .flex()
                    .items_center()
                    .h(px(LINE_HEIGHT))
                    .w_full()
                    .px(px(8.0))
                    .font_family(font.clone())
                    .text_size(px(13.0))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .when(line.kind == LineKind::Added, |div| div.bg(added))
                    .when(line.kind == LineKind::Deleted, |div| div.bg(deleted))
                    .when(line.kind == LineKind::Hunk, |div| div.text_color(quiet))
                    .child(number(line.old))
                    .child(number(line.new))
                    .child(div().w(px(16.0)).flex_none().child(sign))
                    .child(line.text.replace('\t', "    "))
            })
            .collect()
    }

    pub(crate) fn open_changes(&mut self, cx: &mut Context<Self>) {
        self.toggle_drawer(Drawer::Git, cx);
        if self.drawer == Some(Drawer::Git) {
            self.read_changes(cx);
        }
    }
}
