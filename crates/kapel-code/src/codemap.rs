//! Code map text built from module headers (R-092).

/// One source file: its path in the repository and its full text.
pub struct SourceFile {
    pub path: String,
    pub text: String,
}

const HEAD: &str = "# Code map — built by `tools/bm codemap` from module headers; do not edit by hand\n\n\
                    | File | Purpose |\n|---|---|\n";

/// The purpose from the `//! <purpose>` header on the first line, if there is one.
pub fn header_of(text: &str) -> Option<&str> {
    let purpose = text.lines().next()?.trim().strip_prefix("//!")?.trim();
    (!purpose.is_empty()).then_some(purpose)
}

/// The map text, or the sorted paths of all files without a header.
pub fn build_map(files: &[SourceFile]) -> Result<String, Vec<String>> {
    let mut sorted: Vec<&SourceFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut rows = Vec::new();
    let mut missing = Vec::new();
    for file in sorted {
        match header_of(&file.text) {
            Some(purpose) => rows.push(format!("| `{}` | {purpose} |", file.path)),
            None => missing.push(file.path.clone()),
        }
    }
    if missing.is_empty() {
        Ok(format!("{HEAD}{}\n", rows.join("\n")))
    } else {
        Err(missing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> SourceFile {
        SourceFile {
            path: path.to_string(),
            text: text.to_string(),
        }
    }

    #[test]
    fn map_of_one_file_matches_the_literal_text() {
        let files = [file("a.rs", "//! First.\n")];
        let expected = "# Code map — built by `tools/bm codemap` from module headers; do not edit by hand\n\
                        \n\
                        | File | Purpose |\n\
                        |---|---|\n\
                        | `a.rs` | First. |\n";
        assert_eq!(build_map(&files), Ok(expected.to_string()));
    }

    #[test]
    fn rows_are_sorted_by_path() {
        let files = [file("b.rs", "//! Second.\n"), file("a.rs", "//! First.\n")];
        let expected = format!("{HEAD}| `a.rs` | First. |\n| `b.rs` | Second. |\n");
        assert_eq!(build_map(&files), Ok(expected));
    }

    #[test]
    fn missing_and_empty_headers_are_both_named() {
        let files = [
            file("c.rs", "//!   \n"),
            file("a.rs", "//! Fine.\n"),
            file("b.rs", "fn main() {}\n"),
        ];
        let expected = vec!["b.rs".to_string(), "c.rs".to_string()];
        assert_eq!(build_map(&files), Err(expected));
    }

    #[test]
    fn header_on_the_second_line_does_not_count() {
        assert_eq!(header_of("\n//! Late.\n"), None);
    }
}
