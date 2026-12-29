// SPDX-License-Identifier: GPL-3.0-only

//! What git says about a project, and staging.

use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    Added,
    Modified,
    Deleted,
}

impl Change {
    /// One letter of `git status --short`, or `None` if nothing changed.
    fn from_code(code: u8) -> Option<Self> {
        match code {
            b' ' => None,
            b'A' | b'?' => Some(Self::Added),
            b'D' => Some(Self::Deleted),
            _ => Some(Self::Modified),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Status {
    /// Relative to the top of the repository, as are the others.
    pub path: PathBuf,
    /// Where it was, if it was renamed or copied.
    pub old_path: Option<PathBuf>,
    pub staged: Option<Change>,
    pub unstaged: Option<Change>,
    pub untracked: bool,
}

/// Reads the output of `git status -z`.
fn parse_status(output: &str) -> Vec<Status> {
    let mut entries = output.split('\0');
    let mut all = Vec::new();
    while let Some(entry) = entries.next() {
        let (Some(codes), Some(path)) = (entry.get(..3), entry.get(3..)) else {
            continue;
        };
        let codes = codes.as_bytes();
        let untracked = codes[0] == b'?';
        let renamed = matches!(codes[0], b'R' | b'C') || matches!(codes[1], b'R' | b'C');
        all.push(Status {
            path: path.into(),
            old_path: if renamed {
                entries.next().map(PathBuf::from)
            } else {
                None
            },
            staged: Change::from_code(codes[0]).filter(|_| !untracked),
            unstaged: Change::from_code(codes[1]),
            untracked,
        });
    }
    all
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineKind {
    /// The `@@` line between two parts of a file.
    Hunk,
    Context,
    Added,
    Deleted,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
}

/// The number a range such as `-12,4` starts at.
fn start(range: &str) -> Option<usize> {
    range.get(1..)?.split(',').next()?.parse().ok()
}

/// Reads the unified diff of one file.
fn parse_diff(output: &str) -> Vec<DiffLine> {
    let mut lines = Vec::new();
    let (mut old, mut new) = (0, 0);
    let mut inside = false;
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("@@ ") {
            let mut ranges = rest.split(' ');
            old = ranges.next().and_then(start).unwrap_or(0);
            new = ranges.next().and_then(start).unwrap_or(0);
            inside = true;
            lines.push(DiffLine {
                kind: LineKind::Hunk,
                old: None,
                new: None,
                text: line.to_owned(),
            });
            continue;
        }
        if !inside {
            continue;
        }
        let (kind, text) = match line.as_bytes().first() {
            Some(b'+') => (LineKind::Added, &line[1..]),
            Some(b'-') => (LineKind::Deleted, &line[1..]),
            Some(b' ') => (LineKind::Context, &line[1..]),
            // "\ No newline at end of file".
            _ => continue,
        };
        let in_old = kind != LineKind::Added;
        let in_new = kind != LineKind::Deleted;
        lines.push(DiffLine {
            kind,
            old: in_old.then_some(old),
            new: in_new.then_some(new),
            text: text.to_owned(),
        });
        old += usize::from(in_old);
        new += usize::from(in_new);
    }
    lines
}

/// The top of the repository `folder` is in.
pub fn top(folder: &Path) -> Option<PathBuf> {
    folder
        .ancestors()
        .find(|folder| folder.join(".git").exists())
        .map(Path::to_path_buf)
}

/// Runs git in `repository`. A repository may name programs in its own config for
/// git to run; merely looking at one must not do that.
fn git(repository: &Path, arguments: &[&str], path: Option<&Path>) -> io::Result<String> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(repository)
        .args(["--literal-pathspecs", "-c", "core.fsmonitor=false"])
        .args(arguments)
        // Looking must not rewrite the index either.
        .env("GIT_OPTIONAL_LOCKS", "0");
    if let Some(path) = path {
        command.arg("--").arg(path);
    }
    let output = command.output()?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

pub fn status(repository: &Path) -> io::Result<Vec<Status>> {
    git(repository, &["status", "-z"], None).map(|output| parse_status(&output))
}

pub fn diff(repository: &Path, path: &Path, staged: bool) -> io::Result<Vec<DiffLine>> {
    let mut arguments = vec!["diff", "--no-ext-diff", "--no-textconv", "--no-color"];
    if staged {
        arguments.push("--staged");
    }
    git(repository, &arguments, Some(path)).map(|output| parse_diff(&output))
}

pub fn stage(repository: &Path, path: &Path) -> io::Result<()> {
    git(repository, &["add", "--all"], Some(path)).map(drop)
}

pub fn unstage(repository: &Path, path: &Path) -> io::Result<()> {
    git(repository, &["reset", "--quiet"], Some(path)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn status_tells_staged_from_unstaged_and_follows_renames() {
        let all = parse_status("M  a\0 D b\0?? c\0R  new\0old\0MM d e\0");
        let shown: Vec<_> = all
            .iter()
            .map(|s| (s.path.to_str().unwrap(), s.staged, s.unstaged))
            .collect();
        use Change::{Added, Deleted, Modified};
        assert_eq!(
            shown,
            [
                ("a", Some(Modified), None),
                ("b", None, Some(Deleted)),
                ("c", None, Some(Added)),
                ("new", Some(Modified), None),
                ("d e", Some(Modified), Some(Modified)),
            ]
        );
        assert_eq!(all[3].old_path, Some("old".into()));
        assert!(all[2].untracked);
    }

    #[test]
    fn a_diff_numbers_both_sides() {
        let lines = parse_diff(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -3,3 +3,3 @@ fn x\n a\n-b\n+c\n d\n\\ No newline at end of file\n",
        );
        let shown: Vec<_> = lines.iter().map(|l| (l.kind, l.old, l.new)).collect();
        use LineKind::*;
        assert_eq!(
            shown,
            [
                (Hunk, None, None),
                (Context, Some(3), Some(3)),
                (Deleted, Some(4), None),
                (Added, None, Some(4)),
                (Context, Some(5), Some(5)),
            ]
        );
    }

    #[test]
    fn a_change_can_be_staged_and_unstaged_and_config_programs_do_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let top_folder = dir.path();
        let run = |arguments: &[&str]| git(top_folder, arguments, None).unwrap();
        run(&["init", "--quiet"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test"]);
        fs::write(top_folder.join("f"), "one\n").unwrap();
        run(&["add", "f"]);
        run(&["commit", "--quiet", "-m", "first"]);
        let trap = top_folder.join("ran");
        let program = format!("touch '{}' #", trap.display());
        run(&["config", "core.fsmonitor", &program]);
        run(&["config", "diff.external", &program]);
        fs::write(top_folder.join("f"), "two\n").unwrap();

        let file = Path::new("f");
        assert_eq!(
            status(top_folder).unwrap()[0].unstaged,
            Some(Change::Modified)
        );
        assert_eq!(diff(top_folder, file, false).unwrap().len(), 3);
        assert!(!trap.exists(), "a program from the repository's config ran");
        stage(top_folder, file).unwrap();
        assert_eq!(
            status(top_folder).unwrap()[0].staged,
            Some(Change::Modified)
        );
        unstage(top_folder, file).unwrap();
        assert_eq!(status(top_folder).unwrap()[0].staged, None);
        assert_eq!(top(&top_folder.join("sub")), Some(top_folder.to_path_buf()));
    }
}
