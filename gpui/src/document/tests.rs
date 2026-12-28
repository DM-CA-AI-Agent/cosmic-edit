// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn open(content: &str) -> (Document, FontSystem, tempfile::TempDir) {
    let mut fonts = FontSystem::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.txt");
    fs::write(&path, content).unwrap();
    let mut document = Document::new(&Config::default(), true, &mut fonts);
    document.open(&path, &mut fonts).unwrap();
    (document, fonts, dir)
}

#[test]
fn what_is_opened_is_what_would_be_saved() {
    for content in ["", "one\ntwo\n", "no newline", "crlf\r\nline\r\n"] {
        let (document, _, _dir) = open(content);
        assert_eq!(document.text(), content);
        assert!(!document.changed());
    }
}

#[test]
fn replacing_changes_one_match_at_a_time_and_can_be_undone() {
    let (mut document, _, _dir) = open("a b a");
    let regex = Regex::new("a").unwrap();
    assert!(document.replace(&regex, "x", false));
    assert_eq!(document.text(), "x b a");
    assert!(document.changed());
    document.editor.undo();
    assert_eq!(document.text(), "a b a");
}

#[test]
fn reloading_takes_the_new_text_and_leaves_the_document_unchanged() {
    let (mut document, mut fonts, _dir) = open("héllo\nworld");
    document.editor.set_cursor(Cursor::new(1, 5));
    document.reload("h", &mut fonts);
    assert_eq!(document.text(), "h");
    assert_eq!(document.editor.cursor(), Cursor::new(0, 1));
    assert!(!document.changed());
}

#[test]
fn a_file_that_is_not_there_yet_opens_as_an_unsaved_one() {
    let mut fonts = FontSystem::new();
    let dir = tempfile::tempdir().unwrap();
    let mut document = Document::new(&Config::default(), true, &mut fonts);
    document
        .open(&dir.path().join("new.rs"), &mut fonts)
        .unwrap();
    assert!(document.changed());
    assert_eq!(document.title().as_deref(), Some("new.rs"));
}
