//! Which added lines of a file are code, by its language: blank and comment-only lines are not (R-035).

use std::path::Path;

/// The comment syntax of a code or test file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    /// `//` and `/* */` comments.
    Slash,
    /// `#` comments.
    Hash,
}

/// The language of a file by its extension; `None` for a file that is neither code nor test.
pub fn lang_of(path: &str) -> Option<Lang> {
    match Path::new(path).extension()?.to_str()? {
        "rs" | "c" | "h" | "cpp" | "hpp" | "go" | "js" | "jsx" | "ts" | "tsx" | "java" | "kt" | "swift" | "cs" => {
            Some(Lang::Slash)
        }
        "py" | "sh" | "rb" => Some(Lang::Hash),
        _ => None,
    }
}

/// Reads the new side of one hunk line by line; use a fresh counter for each hunk.
#[derive(Debug, Clone)]
pub struct LineCounter {
    lang: Lang,
    in_block: bool,
}

impl LineCounter {
    pub fn new(lang: Lang) -> Self {
        Self { lang, in_block: false }
    }

    /// Takes the next line, without the diff marker; false when it is blank or comment-only.
    pub fn counts(&mut self, line: &str) -> bool {
        match self.lang {
            Lang::Slash => self.slash_counts(line),
            Lang::Hash => {
                let text = line.trim();
                !text.is_empty() && !text.starts_with('#')
            }
        }
    }

    /// A block comment opens only at the start of the text, so code is never hidden.
    fn slash_counts(&mut self, line: &str) -> bool {
        let mut rest = line;
        loop {
            if self.in_block {
                let Some((_, after)) = rest.split_once("*/") else {
                    return false;
                };
                self.in_block = false;
                rest = after;
            }
            rest = rest.trim();
            let Some(comment) = rest.strip_prefix("/*") else {
                return !rest.is_empty() && !rest.starts_with("//");
            };
            self.in_block = true;
            rest = comment;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a fresh counter says about each line in turn.
    fn counted(lang: Lang, lines: &[&str]) -> Vec<bool> {
        let mut counter = LineCounter::new(lang);
        lines.iter().map(|line| counter.counts(line)).collect()
    }

    #[test]
    fn the_language_comes_from_the_extension() {
        assert_eq!(lang_of("src/a.rs"), Some(Lang::Slash));
        assert_eq!(lang_of("tools/a.py"), Some(Lang::Hash));
        assert_eq!(lang_of("docs/a.md"), None);
        assert_eq!(lang_of("bin/tool"), None);
    }

    #[test]
    fn blank_and_line_comments_do_not_count() {
        let lines = ["", "  \t", "// a", "    /// b", "    let x = 1; // c"];
        assert_eq!(counted(Lang::Slash, &lines), [false, false, false, false, true]);
    }

    #[test]
    fn a_block_comment_hides_its_lines_until_it_closes() {
        let lines = ["    /* a", "let hidden = 1;", "", " */", "let x = 1;"];
        assert_eq!(counted(Lang::Slash, &lines), [false, false, false, false, true]);
        // `/*/` opens a block and does not close it.
        assert_eq!(counted(Lang::Slash, &["/*/", "a", "*/"]), [false, false, false]);
    }

    #[test]
    fn code_after_the_closing_mark_counts() {
        assert_eq!(counted(Lang::Slash, &["/*", "a */ let x = 1;"]), [false, true]);
        assert_eq!(counted(Lang::Slash, &["/* a */ let x = 1;"]), [true]);
        let lines = ["/* a */", "/* a */ // b", "/* a */ /* b */", "let x = 1;"];
        assert_eq!(counted(Lang::Slash, &lines), [false, false, false, true]);
        // A second comment on the closing line may stay open.
        let lines = ["/*", "*/ /* b", "c", "*/"];
        assert_eq!(counted(Lang::Slash, &lines), [false, false, false, false]);
    }

    #[test]
    fn an_opening_mark_after_code_hides_nothing() {
        let lines = [r#"let glob = "src/*";"#, "let x = 1; /* a", "let y = 2;"];
        assert_eq!(counted(Lang::Slash, &lines), [true, true, true]);
    }

    #[test]
    fn hash_comments_do_not_count_but_slashes_are_code() {
        let lines = ["#!/bin/sh", "  # a", "", "x = 1  # b", "// c", "/* d", "y = 2"];
        let expected = [false, false, false, true, true, true, true];
        assert_eq!(counted(Lang::Hash, &lines), expected);
    }
}
