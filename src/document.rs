// SPDX-License-Identifier: GPL-3.0-only

//! One open file: its text, where it lives, and what can be done to it.
//! Search and replace over the text of a document.

use std::{
    fs, io,
    io::Write,
    path::{self, Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, LazyLock},
};

use cosmic_text::{
    Attrs, Buffer, Cursor, Edit, Family, FontSystem, Selection, Shaping, SyntaxEditor,
    SyntaxSystem, ViEditor, Wrap,
};
use regex::Regex;

use crate::config::Config;

/// The syntaxes and themes, loaded once.
static SYNTAX: LazyLock<SyntaxSystem> = LazyLock::new(|| {
    let lazy = two_face::theme::LazyThemeSet::from(two_face::theme::extra());
    let mut themes = syntect::highlighting::ThemeSet::from(&lazy);
    for (name, data) in [
        ("COSMIC Dark", cosmic_syntax_theme::COSMIC_DARK_TM_THEME),
        ("COSMIC Light", cosmic_syntax_theme::COSMIC_LIGHT_TM_THEME),
    ] {
        match syntect::highlighting::ThemeSet::load_from_reader(&mut io::Cursor::new(data)) {
            Ok(mut theme) => {
                // The window's own background shows through.
                let clear = syntect::highlighting::Color {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 0,
                };
                theme.settings.background = Some(clear);
                theme.settings.gutter = Some(clear);
                themes.themes.insert(name.to_owned(), theme);
            }
            Err(error) => log::error!("cannot load the {name} syntax theme: {error}"),
        }
    }
    SyntaxSystem {
        syntax_set: two_face::syntax::extra_no_newlines(),
        theme_set: themes,
    }
});

/// The names of the syntax themes there are.
pub fn theme_names() -> Vec<String> {
    SYNTAX.theme_set.themes.keys().cloned().collect()
}

/// The families installed that have every letter the same width.
pub fn fixed_width_fonts(fonts: &FontSystem) -> Vec<String> {
    let mut names: Vec<String> = fonts
        .db()
        .faces()
        .filter(|face| face.monospaced)
        .map(|face| {
            face.families
                .first()
                .map_or_else(|| face.post_script_name.clone(), |family| family.0.clone())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

fn attrs() -> Attrs<'static> {
    Attrs::new().family(Family::Monospace)
}

fn editor_text(editor: &ViEditor<'static, 'static>) -> String {
    editor.with_buffer(|buffer| {
        let mut text = String::new();
        for line in &buffer.lines {
            text.push_str(line.text());
            text.push_str(line.ending().as_str());
        }
        text
    })
}

pub struct Document {
    pub editor: ViEditor<'static, 'static>,
    pub path: Option<PathBuf>,
}

impl Document {
    pub fn new(config: &Config, dark: bool, fonts: &mut FontSystem) -> Self {
        let mut buffer = Buffer::new_empty(config.metrics(0));
        // A size it keeps until the first time it is drawn.
        buffer.set_size(Some(0.0), Some(0.0));
        buffer.set_text("", &attrs(), Shaping::Advanced, None);
        let fallback = if dark { "COSMIC Dark" } else { "COSMIC Light" };
        let buffer = Arc::new(buffer);
        let editor = SyntaxEditor::new(buffer.clone(), &SYNTAX, syntax_theme(config, dark))
            .or_else(|| SyntaxEditor::new(buffer, &SYNTAX, fallback))
            .expect("the COSMIC themes are built in");
        let mut document = Self {
            editor: ViEditor::new(editor),
            path: None,
        };
        document.configure(config, dark, fonts);
        document
    }

    pub fn configure(&mut self, config: &Config, dark: bool, fonts: &mut FontSystem) {
        let mut editor = self.editor.borrow_with(fonts);
        editor.set_auto_indent(config.auto_indent);
        editor.set_passthrough(!config.vim_bindings);
        editor.set_tab_width(config.tab_width);
        editor.with_buffer_mut(|buffer| {
            // What was shaped may have been in another font.
            for line in &mut buffer.lines {
                line.reset();
            }
            buffer.set_wrap(if config.word_wrap {
                Wrap::WordOrGlyph
            } else {
                Wrap::None
            })
        });
        editor.update_theme(syntax_theme(config, dark));
        editor.set_redraw(true);
    }

    /// Reads `path`. A file that does not exist yet opens empty, to be created.
    pub fn open(&mut self, path: &Path, fonts: &mut FontSystem) -> io::Result<()> {
        let absolute = fs::canonicalize(path).or_else(|_| path::absolute(path))?;
        let mut editor = self.editor.borrow_with(fonts);
        match editor.load_text(&absolute, attrs()) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => editor.set_changed(true),
            Err(error) => return Err(error),
        }
        self.path = Some(absolute);
        Ok(())
    }

    pub fn text(&self) -> String {
        editor_text(&self.editor)
    }

    /// Takes in what is now on disk, as one change that can be undone.
    pub fn reload(&mut self, content: &str, fonts: &mut FontSystem) {
        if content == self.text() {
            return;
        }
        let mut editor = self.editor.borrow_with(fonts);
        let scroll = editor.with_buffer(|buffer| buffer.scroll());
        let mut cursor = editor.cursor();
        editor.start_change();
        let end = editor.with_buffer(|buffer| {
            let last = buffer.lines.len().saturating_sub(1);
            let length = buffer.lines.get(last).map_or(0, |line| line.text().len());
            Cursor::new(last, length)
        });
        editor.delete_range(Cursor::new(0, 0), end);
        editor.insert_at(Cursor::new(0, 0), content, None);
        editor.with_buffer(|buffer| {
            cursor.line = cursor.line.min(buffer.lines.len().saturating_sub(1));
            let line = buffer.lines.get(cursor.line).map_or("", |line| line.text());
            cursor.index = cursor.index.min(line.len());
            while !line.is_char_boundary(cursor.index) {
                cursor.index -= 1;
            }
        });
        editor.set_cursor(cursor);
        editor.set_selection(Selection::None);
        editor.finish_change();
        editor.set_changed(false);
        editor.with_buffer_mut(|buffer| buffer.set_scroll(scroll));
    }

    pub fn changed(&self) -> bool {
        self.editor.changed()
    }

    pub fn title(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        let name = path.file_name()?.to_string_lossy();
        // Rust modules of one name are told apart by their folder.
        match path.parent().and_then(Path::file_name) {
            Some(parent) if name == "mod.rs" => {
                Some(format!("{}/{name}", parent.to_string_lossy()))
            }
            _ => Some(name.into_owned()),
        }
    }

    pub fn replace(&mut self, regex: &Regex, replace: &str, wrap_around: bool) -> bool {
        let editor = &mut self.editor;
        let mut cursor = editor.cursor();
        let mut wrapped = false; // Keeps track of whether the search has wrapped around yet.
        let start_line = cursor.line;
        while cursor.line < editor.with_buffer(|buffer| buffer.lines.len()) {
            if let Some((index, len)) = editor.with_buffer(|buffer| {
                regex
                    .find_iter(buffer.lines[cursor.line].text())
                    .filter_map(|m| {
                        if cursor.line != start_line
                            || m.start() >= cursor.index
                            || m.start() < cursor.index && wrapped
                        {
                            Some((m.start(), m.len()))
                        } else {
                            None
                        }
                    })
                    .next()
            }) {
                cursor.index = index;
                let mut end = cursor;
                end.index = index + len;

                editor.start_change();
                // if index = 0 and len = 0, we are targeting and deleting an empty line
                // we'll move either cursor or end to delete the newline
                if index == 0 && len == 0 {
                    if cursor.line > 0 {
                        // move the cursor up one line
                        cursor.line -= 1;
                        cursor.index =
                            editor.with_buffer(|buffer| buffer.lines[cursor.line].text().len());
                    } else if cursor.line + 1 < editor.with_buffer(|buffer| buffer.lines.len()) {
                        // move the end down one line
                        end.line += 1;
                        end.index = 0;
                    }
                }
                editor.delete_range(cursor, end);
                cursor = editor.insert_at(cursor, replace, None);
                editor.set_cursor(cursor);
                // Need to disable selection to prevent the new cursor showing selection to old location
                editor.set_selection(Selection::None);
                editor.finish_change();
                return true;
            }

            cursor.line += 1;

            // If we haven't wrapped yet and we've reached the last line, reset cursor line to 0 and
            // set wrapped to true so we don't wrap again
            if wrap_around
                && !wrapped
                && cursor.line == editor.with_buffer(|buffer| buffer.lines.len())
            {
                cursor.line = 0;
                wrapped = true;
            }
        }
        false
    }

    // Code adapted from cosmic-text ViEditor search
    pub fn search(&mut self, regex: &Regex, forwards: bool, wrap_around: bool) -> bool {
        let editor = &mut self.editor;
        let mut cursor = editor.cursor();
        let mut wrapped = false; // Keeps track of whether the search has wrapped around yet.
        let start_line = cursor.line;
        let current_selection = editor.selection();

        if forwards {
            while cursor.line < editor.with_buffer(|buffer| buffer.lines.len()) {
                if let Some((start, end)) = editor.with_buffer(|buffer| {
                    regex
                        .find_iter(buffer.lines[cursor.line].text())
                        .filter_map(|m| {
                            if cursor.line != start_line
                                || m.start() > cursor.index
                                || m.start() == cursor.index && current_selection == Selection::None
                                || m.start() < cursor.index && wrapped
                            {
                                Some((m.start(), m.end()))
                            } else {
                                None
                            }
                        })
                        .next()
                }) {
                    cursor.index = start;
                    editor.set_cursor(cursor);

                    // Highlight searched text
                    let selection = Selection::Normal(Cursor::new(cursor.line, end));
                    editor.set_selection(selection);

                    return true;
                }

                cursor.line += 1;

                // If we haven't wrapped yet and we've reached the last line, reset cursor line to 0 and
                // set wrapped to true so we don't wrap again
                if wrap_around
                    && !wrapped
                    && cursor.line == editor.with_buffer(|buffer| buffer.lines.len())
                {
                    cursor.line = 0;
                    wrapped = true;
                }
            }
        } else {
            cursor.line += 1;
            while cursor.line > 0 {
                cursor.line -= 1;

                if let Some((start, end)) = editor.with_buffer(|buffer| {
                    regex
                        .find_iter(buffer.lines[cursor.line].text())
                        .filter_map(|m| {
                            if cursor.line != start_line
                                || m.start() < cursor.index
                                || m.start() == cursor.index && current_selection == Selection::None
                                || m.start() > cursor.index && wrapped
                            {
                                Some((m.start(), m.end()))
                            } else {
                                None
                            }
                        })
                        .last()
                }) {
                    cursor.index = start;
                    editor.set_cursor(cursor);

                    // Highlight searched text
                    let selection = Selection::Normal(Cursor::new(cursor.line, end));
                    editor.set_selection(selection);

                    return true;
                }

                // If we haven't wrapped yet and we've reached the first line, reset cursor line to the
                // last line and set wrapped to true so we don't wrap again
                if wrap_around && !wrapped && cursor.line == 0 {
                    cursor.line = editor.with_buffer(|buffer| buffer.lines.len());
                    wrapped = true;
                }
            }
        }
        false
    }
}

fn syntax_theme(config: &Config, dark: bool) -> &str {
    if dark {
        &config.syntax_theme_dark
    } else {
        &config.syntax_theme_light
    }
}

/// Writes `text` to `path`, asking for administrator rights if it takes them.
/// Blocks, possibly for as long as the password prompt is up.
pub fn save(path: &Path, text: &str) -> io::Result<()> {
    match fs::write(path, text) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let mut child = Command::new("pkexec")
                .arg("tee")
                .arg(path)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()?;
            // Dropping the pipe tells `tee` that this is all.
            let written = child
                .stdin
                .take()
                .map(|mut stdin| stdin.write_all(text.as_bytes()));
            let status = child.wait()?;
            written.transpose()?;
            if status.success() { Ok(()) } else { Err(error) }
        }
        other => other,
    }
}

#[cfg(test)]
mod tests;
