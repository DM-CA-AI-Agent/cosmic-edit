// SPDX-License-Identifier: GPL-3.0-only

//! Looks for a pattern in every file of the open projects.

use std::path::{Path, PathBuf};

use grep::{
    matcher::Matcher,
    regex::RegexMatcher,
    searcher::{BinaryDetection, SearcherBuilder, sinks::Lossy},
};

/// More lines than this cannot usefully be read, and would slow the window.
pub const LIMIT: usize = 1000;
/// Minified files have lines too long to draw.
const SHOWN: usize = 200;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Line {
    /// Counted from one.
    pub number: usize,
    pub text: String,
    /// Where the first match starts in the line, in bytes.
    pub column: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Hits {
    pub path: PathBuf,
    pub lines: Vec<Line>,
}

#[derive(Debug, Default)]
pub struct Found {
    pub files: Vec<Hits>,
    /// Set when [`LIMIT`] was reached and there may be more.
    pub cut_short: bool,
}

/// Searches the files under `roots` for the regular expression `pattern`.
/// Hidden files, what git ignores and binary files are passed over.
pub fn search(roots: &[PathBuf], pattern: &str) -> Result<Found, String> {
    let matcher = RegexMatcher::new(pattern).map_err(|error| error.to_string())?;
    let mut searcher = SearcherBuilder::new()
        .binary_detection(BinaryDetection::quit(0))
        .build();
    let mut found = Found::default();
    let mut left = LIMIT;
    for root in roots {
        let walk = ignore::WalkBuilder::new(root)
            .sort_by_file_path(Path::cmp)
            .build();
        for entry in walk {
            let Ok(entry) = entry.inspect_err(|error| log::warn!("cannot search: {error}")) else {
                continue;
            };
            if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                continue;
            }
            let mut lines = Vec::new();
            let sink = Lossy(|number, line| {
                let column = matcher
                    .find(line.as_bytes())
                    .ok()
                    .flatten()
                    .map_or(0, |found| found.start());
                lines.push(Line {
                    number: usize::try_from(number).unwrap_or(usize::MAX),
                    text: line.trim_end().chars().take(SHOWN).collect(),
                    column,
                });
                left -= 1;
                Ok(left > 0)
            });
            if let Err(error) = searcher.search_path(&matcher, entry.path(), sink) {
                log::warn!("cannot search {}: {error}", entry.path().display());
            }
            if !lines.is_empty() {
                found.files.push(Hits {
                    path: entry.into_path(),
                    lines,
                });
            }
            if left == 0 {
                found.cut_short = true;
                return Ok(found);
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn lines_are_found_by_pattern_and_binary_and_hidden_files_are_not() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("b.txt"), "no\n  Needle 12\n").unwrap();
        fs::write(dir.path().join("a.txt"), "Needle 3").unwrap();
        fs::write(dir.path().join(".env"), "Needle 4").unwrap();
        fs::write(dir.path().join("blob"), b"Needle 5\0\x01").unwrap();
        let found = search(&[dir.path().to_path_buf()], r"Needle \d").unwrap();
        let lines: Vec<_> = found
            .files
            .iter()
            .flat_map(|hits| {
                let name = hits.path.file_name().unwrap().to_str().unwrap();
                hits.lines
                    .iter()
                    .map(move |line| (name, line.number, line.column))
            })
            .collect();
        assert_eq!(lines, [("a.txt", 1, 0), ("b.txt", 2, 2)]);
        assert!(!found.cut_short);
    }

    #[test]
    fn a_search_stops_at_the_limit_and_refuses_a_broken_pattern() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("many"), "x\n".repeat(LIMIT + 5)).unwrap();
        let found = search(&[dir.path().to_path_buf()], "x").unwrap();
        assert_eq!(found.files[0].lines.len(), LIMIT);
        assert!(found.cut_short);
        assert!(search(&[], "(").is_err());
    }
}
