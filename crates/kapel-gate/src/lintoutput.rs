//! Findings of an ordinary linter output, each in a tracked file (R-112).

use std::collections::HashSet;

use crate::lintscope::without_colours;
use crate::place::{Place, findings};

/// One finding of a linter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintFinding {
    pub path: String,
    pub line: u32,
    pub rule: String,
    pub message: String,
}

struct Tracked<'a> {
    files: &'a [String],
    all: HashSet<&'a str>,
}

impl Tracked<'_> {
    fn resolve(&self, raw: &str) -> Option<String> {
        let path = raw.trim().replace('\\', "/");
        let path = path.strip_prefix("./").unwrap_or(&path);
        if self.all.contains(path) {
            return Some(path.to_owned());
        }
        if path.starts_with('/') || path.get(1..3) == Some(":/") {
            let mut tails = path.match_indices('/').map(|(at, _)| &path[at + 1..]);
            return tails.find(|tail| self.all.contains(tail)).map(str::to_owned);
        }
        if path.is_empty() || !path.contains('.') {
            return None;
        }
        let tail = format!("/{path}");
        let mut under = self.files.iter().filter(|file| file.ends_with(&tail));
        under.next().filter(|_| under.next().is_none()).cloned()
    }

    fn finding(&self, path: &str, line: u32, message: &str) -> Option<LintFinding> {
        let message = message.trim();
        if message.is_empty() || message.starts_with("note:") || message.starts_with("help:") {
            return None;
        }
        Some(LintFinding {
            path: self.resolve(path)?,
            line,
            rule: rule_of(message),
            message: message.to_owned(),
        })
    }
}

/// The findings of `output` in the `tracked` files; `None` when it cannot be judged: nothing is
/// found, or a summary of the linter counts more than was read.
pub fn read(output: &str, tracked: &[String]) -> Option<Vec<LintFinding>> {
    let tracked = Tracked {
        files: tracked,
        all: tracked.iter().map(String::as_str).collect(),
    };
    let text = without_colours(output);
    let mut found = Vec::new();
    let mut counted: u64 = 0;
    let mut header: Option<&str> = None;
    let mut listed: Option<String> = None;
    for line in text.lines().map(str::trim_end) {
        if line.is_empty() {
            listed = None;
            continue;
        }
        let indented = line.starts_with(char::is_whitespace);
        if let Some(place) = line.trim_start().strip_prefix("--> ") {
            found.extend(header.take().and_then(|message| arrow(&tracked, place, message)));
            continue;
        }
        header = (!indented).then_some(line);
        if indented {
            found.extend(listed.as_ref().and_then(|path| stylish(&tracked, path, line)));
        } else if line.starts_with("finding:") {
            found.extend(marked(&tracked, line));
        } else if let Some(count) = summary(line) {
            counted = counted.saturating_add(count);
        } else if let Some(finding) = colon(&tracked, line).or_else(|| parenthesis(&tracked, line)) {
            found.push(finding);
        } else {
            listed = tracked.resolve(line);
        }
    }
    let whole = !found.is_empty() && u64::try_from(found.len()).is_ok_and(|read| read >= counted);
    whole.then_some(found)
}

/// The number at the start of `text` and what follows it.
fn number(text: &str) -> Option<(u32, &str)> {
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (digits, rest) = text.split_at(end);
    Some((digits.parse().ok()?, rest))
}

fn arrow(tracked: &Tracked, place: &str, message: &str) -> Option<LintFinding> {
    let mut parts = place.rsplitn(3, ':');
    let (_column, line, path) = (parts.next()?, parts.next()?, parts.next()?);
    tracked.finding(path, line.parse().ok()?, message)
}

fn colon(tracked: &Tracked, line: &str) -> Option<LintFinding> {
    line.match_indices(':').find_map(|(at, _)| {
        let (number_of_line, rest) = number(&line[at + 1..])?;
        let rest = rest.strip_prefix(':')?;
        let column = number(rest).and_then(|(_, rest)| rest.strip_prefix(':'));
        tracked.finding(&line[..at], number_of_line, column.unwrap_or(rest))
    })
}

fn parenthesis(tracked: &Tracked, line: &str) -> Option<LintFinding> {
    line.match_indices('(').find_map(|(at, _)| {
        let (number_of_line, rest) = number(&line[at + 1..])?;
        let (_, rest) = number(rest.strip_prefix(',')?)?;
        tracked.finding(&line[..at], number_of_line, rest.strip_prefix("):")?)
    })
}

fn stylish(tracked: &Tracked, path: &str, line: &str) -> Option<LintFinding> {
    let (number_of_line, rest) = number(line.trim_start())?;
    let (_, rest) = number(rest.strip_prefix(':')?)?;
    let rest = rest.trim_start();
    let (severity, what) = rest.split_once(char::is_whitespace)?;
    if severity != "error" && severity != "warning" {
        return None;
    }
    let what = what.trim();
    let mut finding = tracked.finding(path, number_of_line, &format!("{severity} {what}"))?;
    if let Some((_, rule)) = what.rsplit_once("  ") {
        finding.rule = rule.to_owned();
    }
    Some(finding)
}

fn marked(tracked: &Tracked, line: &str) -> Option<LintFinding> {
    let finding = findings(line).into_iter().next()?;
    let (path, number_of_line) = match finding.place {
        Place::Line { file, line } => (file, line),
        Place::File(file) => (file, 0),
        Place::Package(_) | Place::Unknown => return None,
    };
    tracked.finding(&path, number_of_line, &finding.text)
}

/// The count of a line `Found N errors` or `N problems`.
fn summary(line: &str) -> Option<u64> {
    let (rest, noun) = match line.strip_prefix("Found ") {
        Some(rest) => (rest, "error"),
        None => (line.trim_start_matches(['✖', '✗', '×', ' ']), "problem"),
    };
    let mut words = rest.split_whitespace();
    let count = words.next()?.parse().ok()?;
    words.next()?.starts_with(noun).then_some(count)
}

fn is_code(word: &str) -> bool {
    let digits = word.trim_start_matches(|c: char| c.is_ascii_uppercase());
    !digits.is_empty() && digits.len() < word.len() && digits.chars().all(|c| c.is_ascii_digit())
}

fn rule_of(message: &str) -> String {
    let severity = ["fatal error", "error", "warning"];
    let rest = severity.iter().find_map(|word| message.strip_prefix(word));
    if let Some((code, _)) = rest
        .and_then(|rest| rest.strip_prefix('['))
        .and_then(|rest| rest.split_once(']'))
    {
        return code.to_owned();
    }
    let body = rest
        .filter(|rest| rest.starts_with([':', ' ']))
        .map_or(message, |rest| rest.trim_start_matches([':', ' ']));
    let first = body.split_whitespace().next().unwrap_or_default().trim_end_matches(':');
    if is_code(first) {
        return first.to_owned();
    }
    if let Some((_, last)) = message.strip_suffix(']').and_then(|head| head.rsplit_once('[')) {
        return format!("[{last}]");
    }
    without_line_numbers(message)
}

fn without_line_numbers(message: &str) -> String {
    let mut after_line = false;
    let words = message.split_whitespace().map(|word| {
        let numbered = after_line && word.starts_with(|c: char| c.is_ascii_digit());
        after_line = word == "line";
        if numbered { "N" } else { word }
    });
    words.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracked() -> Vec<String> {
        ["app/a.py", "src/b.rs", "web/c.ts", "web/d.js", "e.c"]
            .map(str::to_owned)
            .to_vec()
    }

    fn keys(output: &str) -> Option<Vec<(String, u32, String)>> {
        let found = read(output, &tracked())?;
        Some(found.into_iter().map(|f| (f.path, f.line, f.rule)).collect())
    }

    fn want(list: &[(&str, u32, &str)]) -> Option<Vec<(String, u32, String)>> {
        let own = |(path, line, rule): &(&str, u32, &str)| ((*path).to_owned(), *line, (*rule).to_owned());
        Some(list.iter().map(own).collect())
    }

    #[test]
    fn ruff_full_reads_the_header_and_its_place_only() {
        let output = "UP035 `typing.Dict` is deprecated, use `dict` instead\n  --> app/a.py:3:1\n  |\n\
                      3 | from typing import Dict  # app/a.py:9: F401 quoted\n  | ^^^\n  |\n\
                      help: Remove `typing.Dict`\n3   - from typing import Dict\n\n\
                      \x1b[1;31mF401\x1b[0m [*] `os` imported but unused\n \x1b[34m-->\x1b[0m app\\a.py:1:8\n\n\
                      Found 2 errors.\n[*] 1 fixable with the `--fix` option.\n";
        let expected = want(&[("app/a.py", 3, "UP035"), ("app/a.py", 1, "F401")]);
        assert_eq!(keys(output), expected);
    }

    #[test]
    fn rustc_and_clippy_headers_are_read_and_their_notes_are_not() {
        let output = "error[E0308]: mismatched types\n --> src/b.rs:4:5\n  |\n\
                      note: function defined here\n --> src/b.rs:1:4\n\n\
                      warning: unneeded `return` statement\n  --> /work/clone/src/b.rs:7:5\n";
        let expected = want(&[
            ("src/b.rs", 4, "E0308"),
            ("src/b.rs", 7, "warning: unneeded `return` statement"),
        ]);
        assert_eq!(keys(output), expected);
    }

    #[test]
    fn concise_lines_of_ruff_flake8_mypy_and_gcc_are_read() {
        let output = "app/a.py:1:8: F401 [*] `os` imported but unused\n\
                      ./app/a.py:2:1: E302 expected 2 blank lines\n\
                      app/a.py:5: error: Incompatible types in assignment  [assignment]\n\
                      app/a.py:5: note: See the docs\n\
                      e.c:3:5: warning: unused variable 'x' [-Wunused-variable]\n\
                      C:\\work\\app\\a.py:9: redefinition of 'f' from line 4\n\
                      gone.py:1: F401 untracked\n";
        let expected = want(&[
            ("app/a.py", 1, "F401"),
            ("app/a.py", 2, "E302"),
            ("app/a.py", 5, "[assignment]"),
            ("e.c", 3, "[-Wunused-variable]"),
            ("app/a.py", 9, "redefinition of 'f' from line N"),
        ]);
        assert_eq!(keys(output), expected);
    }

    #[test]
    fn tsc_eslint_and_finding_lines_are_read() {
        let output = "web/c.ts(3,7): error TS2322: Type 'string' is not assignable.\n\n\
                      /work/clone/web/d.js\n   3:5   error    'x' is never used  no-unused-vars\n\
                      \u{20} 10:1   warning  Missing semicolon  semi\n\n\
                      \u{2716} 2 problems (1 error, 1 warning)\n\
                      finding: app/a.py:4 | B101 assert used\n";
        let expected = want(&[
            ("web/c.ts", 3, "TS2322"),
            ("web/d.js", 3, "no-unused-vars"),
            ("web/d.js", 10, "semi"),
            ("app/a.py", 4, "B101"),
        ]);
        assert_eq!(keys(output), expected);
    }

    #[test]
    fn nothing_found_or_a_larger_summary_cannot_be_judged() {
        for output in [
            "linter crashed: segmentation fault\n",
            "",
            "app/a.py:1:8: F401 unused\nFound 2 errors.\n",
            "web/d.js\n  3:5  error  Bad  semi\n\n\u{2716} 4 problems\n",
            "F401 unused\n --> gone.py:1:1\nFound 1 error.\n",
        ] {
            assert_eq!(keys(output), None, "{output:?}");
        }
    }
}
