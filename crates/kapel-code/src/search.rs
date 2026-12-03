//! Combined search over paths, module headers and lines, and the code map query (R-093).

use crate::codemap::{SourceFile, header_of};

const NO_HEADER: &str = "(no header)";

/// One search result.
#[derive(Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: String,
    /// The 1-based line number; 0 for a path or header hit.
    pub line: usize,
    /// The matched line, trimmed; the module purpose for a path or header hit.
    pub text: String,
}

/// Files whose path and header hold every word of the query come first, then the lines
/// holding every word; both in path order, at most `limit` hits. An empty query finds nothing.
pub fn search(files: &[SourceFile], query: &str, limit: usize) -> Vec<Hit> {
    let words = words_of(query);
    if words.is_empty() {
        return Vec::new();
    }
    let sorted = by_path(files);
    let heads = sorted
        .iter()
        .filter(|file| names(file, &words))
        .map(|file| hit(file, 0, header_of(&file.text).unwrap_or(NO_HEADER)));
    let lines = sorted.iter().flat_map(|file| {
        let numbered = file.text.lines().enumerate();
        numbered
            .filter(|(_, line)| holds(line, &words))
            .map(|(at, line)| hit(file, at + 1, line.trim()))
    });
    heads.chain(lines).take(limit).collect()
}

/// The code map table rows in path order; with a query, only the files whose path
/// and header hold every word.
pub fn map_rows(files: &[SourceFile], query: Option<&str>) -> String {
    let words = words_of(query.unwrap_or_default());
    by_path(files)
        .into_iter()
        .filter(|file| names(file, &words))
        .map(|file| {
            let purpose = header_of(&file.text).unwrap_or(NO_HEADER);
            format!("| `{}` | {purpose} |\n", file.path)
        })
        .collect()
}

fn words_of(query: &str) -> Vec<String> {
    query.to_lowercase().split_whitespace().map(str::to_string).collect()
}

fn by_path(files: &[SourceFile]) -> Vec<&SourceFile> {
    let mut sorted: Vec<&SourceFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    sorted
}

fn holds(text: &str, words: &[String]) -> bool {
    let lower = text.to_lowercase();
    words.iter().all(|word| lower.contains(word.as_str()))
}

fn names(file: &SourceFile, words: &[String]) -> bool {
    let header = header_of(&file.text).unwrap_or_default();
    holds(&format!("{} {header}", file.path), words)
}

fn hit(file: &SourceFile, line: usize, text: &str) -> Hit {
    Hit {
        path: file.path.clone(),
        line,
        text: text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> [SourceFile; 3] {
        [
            ("c.rs", "fn parse_limit() {}\n"),
            ("b.rs", "//! Parse the rate Limit.\n    fn limit() {}\n"),
            ("a.rs", "//! Other.\nfn other() {}\n// parse a limit\n"),
        ]
        .map(|(path, text)| SourceFile {
            path: path.to_string(),
            text: text.to_string(),
        })
    }

    fn found(query: &str, limit: usize) -> Vec<(String, usize, String)> {
        let hits = search(&files(), query, limit);
        hits.into_iter().map(|h| (h.path, h.line, h.text)).collect()
    }

    fn row(path: &str, line: usize, text: &str) -> (String, usize, String) {
        (path.to_string(), line, text.to_string())
    }

    #[test]
    fn header_hits_come_first_then_lines_in_path_order() {
        let expected = vec![
            row("b.rs", 0, "Parse the rate Limit."),
            row("a.rs", 3, "// parse a limit"),
            row("b.rs", 1, "//! Parse the rate Limit."),
            row("c.rs", 1, "fn parse_limit() {}"),
        ];
        assert_eq!(found("LIMIT  parse", 10), expected);
        assert_eq!(found("limit parse", 2), expected[..2]);
    }

    #[test]
    fn a_path_hit_without_a_header_says_so() {
        assert_eq!(found("c.rs", 10), vec![row("c.rs", 0, "(no header)")]);
    }

    #[test]
    fn an_empty_query_or_zero_limit_finds_nothing() {
        assert_eq!(found("  ", 10), vec![]);
        assert_eq!(found("limit", 0), vec![]);
    }

    #[test]
    fn map_rows_lists_all_files_or_the_matching_ones() {
        let all = "| `a.rs` | Other. |\n| `b.rs` | Parse the rate Limit. |\n| `c.rs` | (no header) |\n";
        assert_eq!(map_rows(&files(), None), all);
        let rate = "| `b.rs` | Parse the rate Limit. |\n";
        assert_eq!(map_rows(&files(), Some("RATE b.rs")), rate);
        assert_eq!(map_rows(&files(), Some("header")), "");
    }
}
