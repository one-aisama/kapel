//! Added and removed lines of a unified diff as printed by `git diff` (R-052, R-056).

use std::error::Error;
use std::fmt;
use std::iter::Enumerate;
use std::str::Lines;

/// The changed lines of one file; a missing side (`/dev/null`) has no path.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FileDiff {
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub added: Vec<Line>,
    pub removed: Vec<Line>,
}

/// A changed line: numbered in the new file if added, in the old file if removed.
#[derive(Debug, PartialEq, Eq)]
pub struct Line {
    pub number: u32,
    pub text: String,
}

/// Why the diff was rejected; `line` is the 1-based line of the diff text.
#[derive(Debug, PartialEq, Eq)]
pub struct DiffError {
    pub line: usize,
    pub reason: &'static str,
}

impl fmt::Display for DiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "diff line {}: {}", self.line, self.reason)
    }
}

impl Error for DiffError {}

/// The next line number and the lines still expected on one side of a hunk.
struct Side {
    number: u32,
    left: u32,
}

impl Side {
    fn parse(range: &str) -> Option<Self> {
        let (start, count) = range.split_once(',').unwrap_or((range, "1"));
        let (number, left) = (start.parse::<u32>().ok()?, count.parse().ok()?);
        number.checked_add(left)?;
        Some(Self { number, left })
    }

    /// The number of the next line, or nothing if the header's count is used up.
    fn take(&mut self) -> Option<u32> {
        self.left = self.left.checked_sub(1)?;
        self.number += 1;
        Some(self.number - 1)
    }
}

/// The files of a `git diff` output that have `---` and `+++` headers.
pub fn parse_diff(diff: &str) -> Result<Vec<FileDiff>, DiffError> {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut lines = diff.lines().enumerate();
    while let Some((index, line)) = lines.next() {
        let at = index + 1;
        let error = |reason| DiffError { line: at, reason };
        if let Some(old) = line.strip_prefix("--- ") {
            let new = lines.next().and_then(|(_, next)| next.strip_prefix("+++ "));
            let new = new.ok_or_else(|| error("no `+++` header after `---`"))?;
            files.push(FileDiff {
                old_path: path(old, "a/"),
                new_path: path(new, "b/"),
                ..FileDiff::default()
            });
        } else if line.starts_with("@@") {
            let (old, new) = hunk_header(line).ok_or_else(|| error("malformed hunk header"))?;
            let file = files.last_mut();
            let file = file.ok_or_else(|| error("hunk before any file header"))?;
            read_hunk(&mut lines, old, new, file).ok_or_else(|| error("truncated hunk"))?;
        } else if line.starts_with(['+', '-', ' ']) {
            return Err(error("content line outside a hunk"));
        }
    }
    Ok(files)
}

fn path(header: &str, prefix: &str) -> Option<String> {
    // git ends a path that contains spaces with a tab.
    let path = header.strip_suffix('\t').unwrap_or(header);
    let path = unquote(path).unwrap_or_else(|| path.to_string());
    (path != "/dev/null").then(|| path.strip_prefix(prefix).unwrap_or(&path).to_string())
}

/// The text of a path that git printed in quotes with C-style escapes (`core.quotePath`);
/// nothing if it is not quoted. Unknown or cut-off escapes stay as written.
fn unquote(path: &str) -> Option<String> {
    let mut rest = path.strip_prefix('"')?.strip_suffix('"')?.as_bytes();
    let mut bytes = Vec::with_capacity(rest.len());
    while let [first, tail @ ..] = rest {
        let (byte, next) = match (*first, tail) {
            (b'\\', [same @ (b'\\' | b'"'), next @ ..]) => (*same, next),
            (b'\\', [b't', next @ ..]) => (b'\t', next),
            (b'\\', [b'n', next @ ..]) => (b'\n', next),
            (b'\\', [b'r', next @ ..]) => (b'\r', next),
            (b'\\', [h @ b'0'..=b'3', m @ b'0'..=b'7', l @ b'0'..=b'7', next @ ..]) => {
                ((h - b'0') * 64 + (m - b'0') * 8 + (l - b'0'), next)
            }
            (other, _) => (other, tail),
        };
        bytes.push(byte);
        rest = next;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn hunk_header(line: &str) -> Option<(Side, Side)> {
    let (ranges, _) = line.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    Some((Side::parse(old)?, Side::parse(new)?))
}

/// Reads exactly the lines the header counts; nothing if the hunk breaks off.
fn read_hunk(lines: &mut Enumerate<Lines>, mut old: Side, mut new: Side, file: &mut FileDiff) -> Option<()> {
    while old.left > 0 || new.left > 0 {
        let (_, line) = lines.next()?;
        let mut chars = line.chars();
        let sign = chars.next()?;
        let text = chars.as_str().to_string();
        match sign {
            '+' => file.added.push(Line {
                number: new.take()?,
                text,
            }),
            '-' => file.removed.push(Line {
                number: old.take()?,
                text,
            }),
            ' ' => {
                old.take()?;
                new.take()?;
            }
            // The "no newline at end of file" marker belongs to neither side.
            '\\' => {}
            _ => return None,
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(number: u32, text: &str) -> Line {
        Line {
            number,
            text: text.to_string(),
        }
    }

    #[test]
    fn two_files_with_line_numbers() {
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -2 +2 @@ fn x()\n-old\n+new\n\
                    @@ -10,2 +10,3 @@\n keep\n+more\n keep\n\
                    diff --git a/y b/y\n--- a/y\n+++ b/y\n@@ -5,2 +5 @@\n-gone\n stay\n";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].new_path.as_deref(), Some("x"));
        assert_eq!(files[0].added, [line(2, "new"), line(11, "more")]);
        assert_eq!(files[0].removed, [line(2, "old")]);
        assert_eq!(files[1].old_path.as_deref(), Some("y"));
        assert_eq!(files[1].added, []);
        assert_eq!(files[1].removed, [line(5, "gone")]);
    }

    #[test]
    fn new_and_deleted_file() {
        let diff = "--- /dev/null\n+++ b/new\n@@ -0,0 +1 @@\n+one\n\\ No newline at end of file\n\
                    --- a/dead\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n";
        let files = parse_diff(diff).unwrap();
        assert_eq!((&files[0].old_path, &files[1].new_path), (&None, &None));
        assert_eq!(files[0].new_path.as_deref(), Some("new"));
        assert_eq!(files[1].old_path.as_deref(), Some("dead"));
        assert_eq!(files[0].added, [line(1, "one")]);
        assert_eq!(files[1].removed, [line(1, "bye")]);
    }

    #[test]
    fn header_lookalikes_inside_a_hunk_are_content() {
        let diff = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n--- was\n+++ now\n";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].removed, [line(1, "-- was")]);
        assert_eq!(files[0].added, [line(1, "++ now")]);
    }

    #[test]
    fn quoted_paths_are_decoded_without_the_prefix() {
        let diff = "--- \"a/caf\\303\\251\"\n+++ \"b/say \\\"hi\\\"\"\t\n";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files[0].old_path.as_deref(), Some("caf\u{e9}"));
        assert_eq!(files[0].new_path.as_deref(), Some("say \"hi\""));
    }

    #[test]
    fn bad_header_and_truncated_hunk_are_errors() {
        let failure = |hunk: &str| parse_diff(&format!("--- a/x\n+++ b/x\n{hunk}")).unwrap_err();
        let bad = failure("@@ -1,z +1 @@\n+a\n");
        assert_eq!((bad.line, bad.reason), (3, "malformed hunk header"));
        let cut = failure("@@ -1 +1,2 @@\n-a\n+b\n");
        assert_eq!((cut.line, cut.reason), (3, "truncated hunk"));
    }

    #[test]
    fn malformed_header_after_files_and_hunks_is_at_its_line() {
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n\
                    @@ -9 +9,2 @@\n c\n+d\n\
                    diff --git a/y b/y\n--- a/y\n+++ b/y\n@@ -1 +1 @@\n-e\n+f\n@@ bad @@\n+g\n";
        let bad = parse_diff(diff).unwrap_err();
        assert_eq!((bad.line, bad.reason), (16, "malformed hunk header"));
    }

    #[test]
    fn no_newline_marker_in_the_middle_of_a_hunk_is_on_neither_side() {
        let diff = "--- a/x\n+++ b/x\n@@ -3 +3,2 @@\n-old\n\\ No newline at end of file\n\
                    +new\n+more\n";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files[0].removed, [line(3, "old")]);
        assert_eq!(files[0].added, [line(3, "new"), line(4, "more")]);
    }

    #[test]
    fn error_text_names_the_diff_line_and_reason() {
        let cut = parse_diff("--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n-a\n+b\n").unwrap_err();
        let error: &dyn Error = &cut;
        assert_eq!(error.to_string(), "diff line 3: truncated hunk");
    }
}
