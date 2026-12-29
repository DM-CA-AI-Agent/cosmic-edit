// SPDX-License-Identifier: GPL-3.0-only

//! The folders open beside the text, as the flat list of rows the sidebar draws.

use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
};

use cosmic_files::{localize::LANGUAGE_SORTER, mime_icon::mime_for_path};
use cosmic_gpui::lookup_icon;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Folder { open: bool },
    File,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    /// How far in it is. A project's own folder is at zero.
    pub depth: usize,
    pub kind: Kind,
    pub icon: Option<PathBuf>,
}

impl Row {
    fn new(path: PathBuf, depth: usize, open: bool) -> Self {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let kind = if path.is_dir() {
            Kind::Folder { open }
        } else {
            Kind::File
        };
        let icon = icon(&path, kind);
        Self {
            path,
            name,
            depth,
            kind,
            icon,
        }
    }

    pub fn is_open(&self) -> bool {
        self.kind == Kind::Folder { open: true }
    }
}

fn icon(path: &Path, kind: Kind) -> Option<PathBuf> {
    match kind {
        Kind::Folder { open: true } => lookup_icon("go-down-symbolic"),
        Kind::Folder { open: false } => lookup_icon("go-next-symbolic"),
        Kind::File => {
            let mime = mime_for_path(path, None, false);
            lookup_icon(&mime.essence_str().replace('/', "-"))
                .or_else(|| lookup_icon("text-x-generic"))
        }
    }
}

/// What is in `folder`: folders first, then by name. What git ignores is left out.
fn list(folder: &Path, depth: usize) -> Vec<Row> {
    let mut rows: Vec<Row> = ignore::WalkBuilder::new(folder)
        .filter_entry(|entry| entry.file_name() != ".git")
        .hidden(false)
        .max_depth(Some(1))
        .build()
        .filter_map(|entry| {
            entry
                .inspect_err(|error| log::warn!("cannot read {}: {error}", folder.display()))
                .ok()
        })
        .filter(|entry| entry.depth() > 0)
        .map(|entry| Row::new(entry.into_path(), depth, false))
        .collect();
    rows.sort_by(|a, b| {
        (a.kind == Kind::File)
            .cmp(&(b.kind == Kind::File))
            .then_with(|| LANGUAGE_SORTER.compare(&a.name, &b.name))
    });
    rows
}

#[derive(Default)]
pub struct Tree {
    rows: Vec<Row>,
}

impl Tree {
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Adds `folder` as a project, or returns `false` if it is one already.
    pub fn open(&mut self, folder: &Path) -> io::Result<bool> {
        let folder = folder.canonicalize()?;
        if !folder.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        if self
            .rows
            .iter()
            .any(|row| row.depth == 0 && row.path == folder)
        {
            return Ok(false);
        }
        let inside = list(&folder, 1);
        self.rows.push(Row::new(folder, 0, true));
        self.rows.extend(inside);
        Ok(true)
    }

    /// Where the rows under the one at `index` end.
    fn end(&self, index: usize) -> usize {
        let depth = self.rows[index].depth;
        self.rows[index + 1..]
            .iter()
            .position(|row| row.depth <= depth)
            .map_or(self.rows.len(), |length| index + 1 + length)
    }

    /// Opens the folder at `index` if it is closed, and closes it if it is open.
    pub fn toggle(&mut self, index: usize) {
        let end = self.end(index);
        let row = &mut self.rows[index];
        let Kind::Folder { open } = row.kind else {
            return;
        };
        row.kind = Kind::Folder { open: !open };
        row.icon = icon(&row.path, row.kind);
        let inside = if open {
            Vec::new()
        } else {
            list(&row.path, row.depth + 1)
        };
        self.rows.splice(index + 1..end, inside);
    }

    /// Takes away the project whose folder is the row at `index`.
    pub fn close(&mut self, index: usize) {
        if self.rows.get(index).is_some_and(|row| row.depth == 0) {
            let end = self.end(index);
            self.rows.drain(index..end);
        }
    }

    /// The folders whose contents are on show.
    pub fn open_folders(&self) -> impl Iterator<Item = &Path> {
        self.rows
            .iter()
            .filter(|row| row.is_open())
            .map(|row| row.path.as_path())
    }

    /// Reads the open folders again, after something in one of them changed.
    pub fn refresh(&mut self) {
        let open: HashSet<PathBuf> = self.open_folders().map(Path::to_path_buf).collect();
        let roots: Vec<Row> = self.rows.drain(..).filter(|row| row.depth == 0).collect();
        for root in roots {
            // A project that was removed goes from the sidebar with it.
            if !root.path.is_dir() {
                continue;
            }
            let start = self.rows.len();
            self.rows.push(root);
            if !self.rows[start].is_open() {
                continue;
            }
            let inside = list(&self.rows[start].path, 1);
            self.rows.extend(inside);
            let mut index = start + 1;
            while index < self.rows.len() {
                if open.contains(&self.rows[index].path) {
                    self.toggle(index);
                }
                index += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src/deep")).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        for file in ["b10.txt", "b9.txt", ".env", "src/main.rs", "src/deep/x"] {
            fs::write(root.join(file), "").unwrap();
        }
        dir
    }

    fn shown(tree: &Tree) -> Vec<(usize, &str)> {
        tree.rows()
            .iter()
            .skip(1)
            .map(|row| (row.depth, row.name.as_str()))
            .collect()
    }

    fn index(tree: &Tree, name: &str) -> usize {
        tree.rows().iter().position(|row| row.name == name).unwrap()
    }

    #[test]
    fn a_project_lists_folders_first_then_files_in_number_order() {
        let dir = sample();
        let mut tree = Tree::default();
        assert!(tree.open(dir.path()).unwrap());
        assert!(tree.rows()[0].is_open());
        assert_eq!(
            shown(&tree),
            [(1, "src"), (1, ".env"), (1, "b9.txt"), (1, "b10.txt")]
        );
    }

    #[test]
    fn a_project_is_opened_only_once_and_must_be_a_folder() {
        let dir = sample();
        let mut tree = Tree::default();
        assert!(tree.open(dir.path()).unwrap());
        assert!(!tree.open(&dir.path().join("src/..")).unwrap());
        assert!(tree.open(&dir.path().join(".env")).is_err());
    }

    #[test]
    fn a_folder_opens_and_closes_with_everything_under_it() {
        let dir = sample();
        let mut tree = Tree::default();
        tree.open(dir.path()).unwrap();
        let before = tree.rows().len();
        tree.toggle(index(&tree, "src"));
        tree.toggle(index(&tree, "deep"));
        assert_eq!(
            shown(&tree)[..4],
            [(1, "src"), (2, "deep"), (3, "x"), (2, "main.rs")]
        );
        tree.toggle(index(&tree, "src"));
        assert_eq!(tree.rows().len(), before);
    }

    #[test]
    fn refreshing_shows_new_files_and_keeps_folders_open() {
        let dir = sample();
        let mut tree = Tree::default();
        tree.open(dir.path()).unwrap();
        tree.toggle(index(&tree, "src"));
        fs::write(dir.path().join("src/new.rs"), "").unwrap();
        fs::remove_file(dir.path().join("b9.txt")).unwrap();
        tree.refresh();
        assert_eq!(
            shown(&tree),
            [
                (1, "src"),
                (2, "deep"),
                (2, "main.rs"),
                (2, "new.rs"),
                (1, ".env"),
                (1, "b10.txt")
            ]
        );
    }

    #[test]
    fn closing_a_project_leaves_the_others() {
        let (one, two) = (sample(), sample());
        let mut tree = Tree::default();
        tree.open(one.path()).unwrap();
        tree.open(two.path()).unwrap();
        tree.close(0);
        assert_eq!(tree.rows()[0].path, two.path().canonicalize().unwrap());
        assert_eq!(tree.rows().iter().filter(|row| row.depth == 0).count(), 1);
    }
}
