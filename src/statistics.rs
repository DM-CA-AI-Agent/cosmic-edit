// SPDX-License-Identifier: GPL-3.0-only

//! Counts of what is in a document.

use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Default, Eq, PartialEq)]
pub struct Statistics {
    pub words: usize,
    /// Characters as a reader sees them, not counting line breaks.
    pub characters: usize,
    pub characters_no_spaces: usize,
    pub lines: usize,
}

impl Statistics {
    pub fn of<'a>(lines: impl IntoIterator<Item = &'a str>) -> Self {
        let mut counts = Self::default();
        for line in lines {
            counts.lines += 1;
            let mut after_space = true;
            for grapheme in line.graphemes(true) {
                let space = grapheme.chars().all(char::is_whitespace);
                counts.characters += 1;
                if !space {
                    counts.characters_no_spaces += 1;
                    if after_space {
                        counts.words += 1;
                    }
                }
                after_space = space;
            }
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_end_at_spaces_and_lines_and_accented_letters_count_once() {
        assert_eq!(
            Statistics::of(["two  words", "e\u{301}t", ""]),
            Statistics {
                words: 3,
                characters: 12,
                characters_no_spaces: 10,
                lines: 3,
            }
        );
    }
}
