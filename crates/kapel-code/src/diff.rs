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

const PATH_NOT_UTF8: &str = "path is not valid UTF-8";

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

/// A `diff --git` section that has no `---` header so far.
struct Section<'a> {
    at: usize,
    paths: &'a str,
    mode: Option<Mode>,
}

/// What the mode lines of a section say happened to its file.
enum Mode {
    Changed,
    Added,
    Deleted,
}

impl Section<'_> {
    /// The entry of a section that ended without `---`; nothing if it had no mode line.
    fn entry(self) -> Result<Option<FileDiff>, DiffError> {
        let Some(mode) = self.mode else {
            return Ok(None);
        };
        let path = header_path(self.paths).map_err(|reason| DiffError { line: self.at, reason })?;
        let (old_path, new_path) = match mode {
            Mode::Changed => (Some(path.clone()), Some(path)),
            Mode::Added => (None, Some(path)),
            Mode::Deleted => (Some(path), None),
        };
        Ok(Some(FileDiff {
            old_path,
            new_path,
            ..FileDiff::default()
        }))
    }
}

/// The path of `a/P b/P`, either side possibly quoted. Both sides name the same path
/// (no renames), so they are equally long and the line splits at its middle.
fn header_path(paths: &str) -> Result<String, &'static str> {
    const UNREADABLE: &str = "unreadable paths in `diff --git` line";
    let middle = paths.len() / 2;
    if paths.as_bytes().get(middle) != Some(&b' ') {
        return Err(UNREADABLE);
    }
    let side = |text: Option<&str>, prefix: &str| {
        let text = unquote(text.ok_or(UNREADABLE)?)?;
        text.strip_prefix(prefix).map(str::to_string).ok_or(UNREADABLE)
    };
    let old = side(paths.get(..middle), "a/")?;
    let new = side(paths.get(middle + 1..), "b/")?;
    (new == old).then_some(old).ok_or(UNREADABLE)
}

/// [`parse_diff`] for the raw output of git, which is rejected if it is not valid UTF-8.
pub fn parse_diff_bytes(diff: &[u8]) -> Result<Vec<FileDiff>, DiffError> {
    let text = std::str::from_utf8(diff).map_err(|bad| {
        let before = diff.iter().take(bad.valid_up_to());
        DiffError {
            line: 1 + before.filter(|&&byte| byte == b'\n').count(),
            reason: "diff is not valid UTF-8",
        }
    })?;
    parse_diff(text)
}

/// The files of a `git diff --no-renames` output, in its order: those with `---` and `+++`
/// headers, and those that git shows only by `diff --git` and a mode line (a mode-only
/// change, an added or deleted empty file), kept with no added and no removed lines.
/// A binary section without a mode line is left out.
pub fn parse_diff(diff: &str) -> Result<Vec<FileDiff>, DiffError> {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut lines = diff.lines().enumerate();
    let mut section: Option<Section> = None;
    while let Some((index, line)) = lines.next() {
        let at = index + 1;
        let error = |reason| DiffError { line: at, reason };
        if let Some(paths) = line.strip_prefix("diff --git ") {
            if let Some(ended) = section.replace(Section { at, paths, mode: None }) {
                files.extend(ended.entry()?);
            }
        } else if let Some(old) = line.strip_prefix("--- ") {
            section = None;
            let new = lines.next().and_then(|(_, next)| next.strip_prefix("+++ "));
            let new = new.ok_or_else(|| error("no `+++` header after `---`"))?;
            files.push(FileDiff {
                old_path: path(old, "a/").map_err(error)?,
                new_path: path(new, "b/").map_err(|reason| DiffError { line: at + 1, reason })?,
                ..FileDiff::default()
            });
        } else if line.starts_with("@@") {
            let (old, new) = hunk_header(line).ok_or_else(|| error("malformed hunk header"))?;
            let file = files.last_mut();
            let file = file.ok_or_else(|| error("hunk before any file header"))?;
            read_hunk(&mut lines, old, new, file).ok_or_else(|| error("truncated hunk"))?;
        } else if line.starts_with(['+', '-', ' ']) {
            return Err(error("content line outside a hunk"));
        } else if let Some(open) = &mut section {
            if line.starts_with("new mode ") {
                open.mode = Some(Mode::Changed);
            } else if line.starts_with("new file mode ") {
                open.mode = Some(Mode::Added);
            } else if line.starts_with("deleted file mode ") {
                open.mode = Some(Mode::Deleted);
            }
        }
    }
    if let Some(ended) = section {
        files.extend(ended.entry()?);
    }
    Ok(files)
}

fn path(header: &str, prefix: &str) -> Result<Option<String>, &'static str> {
    // git ends a path that contains spaces with a tab.
    let path = unquote(header.strip_suffix('\t').unwrap_or(header))?;
    Ok((path != "/dev/null").then(|| path.strip_prefix(prefix).unwrap_or(&path).to_string()))
}

/// The text of a path that git may have printed in quotes with C-style escapes
/// (`core.quotePath`); unquoted text, unknown and cut-off escapes stay as written.
/// An error if the escaped bytes are not valid UTF-8.
fn unquote(path: &str) -> Result<String, &'static str> {
    let Some(quoted) = path.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')) else {
        return Ok(path.to_string());
    };
    let mut rest = quoted.as_bytes();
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
    String::from_utf8(bytes).map_err(|_| PATH_NOT_UTF8)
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
    fn escaped_invalid_byte_in_a_quoted_path_is_an_error_at_its_line() {
        for (diff, at) in [
            ("--- \"a/x\\377\"\n+++ b/x\n", 1),
            ("--- a/x\n+++ \"b/x\\377\"\n", 2),
            ("diff --git \"a/x\\377\" \"b/x\\377\"\nnew file mode 100644\n", 1),
        ] {
            let bad = parse_diff(diff).unwrap_err();
            assert_eq!((bad.line, bad.reason), (at, "path is not valid UTF-8"));
        }
    }

    #[test]
    fn bytes_are_parsed_as_text_or_rejected_at_the_first_bad_line() {
        let diff = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+caf\u{e9}\n";
        assert_eq!(parse_diff_bytes(diff.as_bytes()), parse_diff(diff));
        let bad = parse_diff_bytes(b"--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+\xff\n").unwrap_err();
        assert_eq!((bad.line, bad.reason), (5, "diff is not valid UTF-8"));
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

    fn sides(files: &[FileDiff]) -> Vec<(Option<&str>, Option<&str>)> {
        let sides = files.iter().map(|f| (f.old_path.as_deref(), f.new_path.as_deref()));
        sides.collect()
    }

    #[test]
    fn sections_without_content_are_kept_in_order() {
        let diff = "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n\
                    diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n\
                    diff --git a/gone b/gone\ndeleted file mode 100644\nindex e69de29..0000000\n\
                    diff --git a/img b/img\nindex 1111111..2222222 100644\n\
                    Binary files a/img and b/img differ\n\
                    diff --git a/my dir/a b.sh b/my dir/a b.sh\nold mode 100644\nnew mode 100755\n\
                    diff --git \"a/caf\\303\\251\" \"b/caf\\303\\251\"\nnew file mode 100644\n\
                    diff --git a/empty.rs b/empty.rs\nnew file mode 100644\nindex 0000000..e69de29\n";
        let files = parse_diff(diff).unwrap();
        let (run, spaced) = (Some("run.sh"), Some("my dir/a b.sh"));
        let expected = [
            (run, run),
            (Some("x"), Some("x")),
            (Some("gone"), None),
            (spaced, spaced),
            (None, Some("caf\u{e9}")),
            (None, Some("empty.rs")),
        ];
        assert_eq!(sides(&files), expected);
        let changed = files.iter().map(|f| f.added.len() + f.removed.len());
        assert_eq!(changed.collect::<Vec<_>>(), [0, 2, 0, 0, 0, 0]);
    }

    #[test]
    fn mode_change_with_content_gives_one_entry() {
        let diff = "diff --git a/x b/x\nold mode 100644\nnew mode 100755\n\
                    --- a/x\n+++ b/x\n@@ -3,2 +7 @@\n-a\n-c\n+b\n";
        let files = parse_diff(diff).unwrap();
        assert_eq!(sides(&files), [(Some("x"), Some("x"))]);
        assert_eq!(files[0].added, [line(7, "b")]);
        assert_eq!(files[0].removed, [line(3, "a"), line(4, "c")]);
    }

    #[test]
    fn unreadable_paths_of_a_kept_section_are_an_error_at_its_line() {
        let diff = "diff --git a/x b/x\nnew mode 100755\ndiff --git a/x b/y\nnew mode 100755\n";
        let bad = parse_diff(diff).unwrap_err();
        assert_eq!((bad.line, bad.reason), (3, "unreadable paths in `diff --git` line"));
    }

    #[test]
    fn error_text_names_the_diff_line_and_reason() {
        let cut = parse_diff("--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n-a\n+b\n").unwrap_err();
        let error: &dyn Error = &cut;
        assert_eq!(error.to_string(), "diff line 3: truncated hunk");
    }
}
