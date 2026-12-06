//! Write guard: a sub-center writes only inside its worktrees (R-016).

use kapel_device::card::Os;
use std::path::{Path, PathBuf};

/// Why a write was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WriteRefused {
    #[error("path is not absolute: {0}")]
    Relative(PathBuf),
    #[error("path is outside the worktrees: {0}")]
    Outside(PathBuf),
}

/// An absolute path read from its text, by the rules of the session's device.
struct Parsed<'a> {
    /// The prefix form: `/`, nothing (drive), `\\` (UNC) or `\\?\` (verbatim).
    lead: &'static str,
    /// The drive, or the server and share: `..` never removes them.
    fixed: Vec<&'a [u8]>,
    /// The names after them as written, `.` and `..` included.
    names: Vec<&'a [u8]>,
}

/// Parses the text of a path; `None` means it is not absolute on that OS.
fn parse(os: Os, path: &Path) -> Option<Parsed<'_>> {
    let text = path.as_os_str().as_encoded_bytes();
    let separator = |b: &u8| *b == b'/' || (os == Os::Windows && *b == b'\\');
    let verbatim = text.strip_prefix(br"\\?\").filter(|_| os == Os::Windows);
    let (lead, rest, count) = match (os, text, verbatim) {
        (Os::Linux | Os::Macos, [b'/', ..], _) => ("/", text, 0),
        (Os::Linux | Os::Macos, ..) => return None,
        (Os::Windows, _, Some(rest)) => {
            let unc = rest.split(|b| *b == b'\\').next()?.eq_ignore_ascii_case(b"UNC");
            (r"\\?\", rest, if unc { 3 } else { 1 })
        }
        (Os::Windows, [a, b, rest @ ..], _) if separator(a) && separator(b) => (r"\\", rest, 2),
        (Os::Windows, [drive, b':', next, ..], _) if drive.is_ascii_alphabetic() && separator(next) => ("", text, 1),
        (Os::Windows, ..) => return None,
    };
    // In a verbatim path only `\` separates.
    let mut pieces = rest.split(|b| if verbatim.is_some() { *b == b'\\' } else { separator(b) });
    let fixed: Vec<_> = pieces.by_ref().take(count).filter(|name| !name.is_empty()).collect();
    let names = pieces.filter(|name| !name.is_empty()).collect();
    (fixed.len() == count).then_some(Parsed { lead, fixed, names })
}

/// Normalizes the names lexically: drops `.` and resolves `..` without touching the disk.
/// `..` never climbs above the root, drive or share.
fn normalize<'a>(names: &[&'a [u8]]) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    for &name in names {
        match name {
            b"." => {}
            b".." => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// A name Windows may read differently than it is written: it strips trailing dots and spaces
/// (so `.. ` could escape), `:` starts a drive or a stream, `/` survives only in verbatim paths.
fn doubtful(name: &[u8]) -> bool {
    !matches!(name, b"." | b"..")
        && (matches!(name.last(), Some(b'.' | b' ')) || name.iter().any(|b| b":/".contains(b)))
}

/// Compares names: ignoring ASCII case only on Windows, exactly elsewhere.
fn same(os: Os, a: &[&[u8]], b: &[&[u8]]) -> bool {
    let equal = |(a, b): (&&[u8], &&[u8])| {
        if os == Os::Windows {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    a.iter().zip(b).all(equal)
}

/// The normalized path for a refusal; text that is not UTF-8 is reported as written.
fn shown(os: Os, parsed: &Parsed<'_>, clean: &[&[u8]], path: &Path) -> PathBuf {
    let sep: &[u8] = if os == Os::Windows { br"\" } else { b"/" };
    let mut text = parsed.lead.as_bytes().to_vec();
    if !parsed.fixed.is_empty() {
        text.extend(parsed.fixed.join(sep));
        text.extend(sep);
    }
    text.extend(clean.join(sep));
    String::from_utf8(text).map_or_else(|_| path.to_path_buf(), PathBuf::from)
}

/// The drive form of a Git-Bash path: `/c/rest` or `/cygdrive/c/rest` becomes `C:/rest`.
fn git_bash_drive(path: &Path) -> Option<PathBuf> {
    let text = path.to_str()?;
    let rest = text.strip_prefix("/cygdrive").unwrap_or(text).strip_prefix('/')?;
    let (drive, tail) = rest.split_at_checked(1)?;
    let letter = drive.chars().next().filter(char::is_ascii_alphabetic)?;
    let tail = if tail.is_empty() { "/" } else { tail };
    tail.starts_with(['/', '\\'])
        .then(|| format!("{}:{tail}", letter.to_ascii_uppercase()).into())
}

/// Allows a write only when the normalized path lies under one of the worktree roots,
/// read by the rules of the OS of the session's device (R-057).
pub fn check_write_on(os: Os, path: &Path, worktree_roots: &[PathBuf]) -> Result<(), WriteRefused> {
    let converted = git_bash_drive(path).filter(|_| os == Os::Windows);
    let path = converted.as_deref().unwrap_or(path);
    // On Windows this also refuses `\x` (no drive) and `C:x` (drive-relative).
    let Some(parsed) = parse(os, path) else {
        return Err(WriteRefused::Relative(path.to_path_buf()));
    };
    // Checked before normalization, so `..` cannot hide a doubtful name.
    if os == Os::Windows && parsed.names.iter().any(|name| doubtful(name)) {
        return Err(WriteRefused::Outside(path.to_path_buf()));
    }
    let clean = normalize(&parsed.names);
    let under = |root: &PathBuf| {
        parse(os, root).is_some_and(|root| {
            let names = normalize(&root.names);
            root.lead == parsed.lead
                && root.fixed.len() == parsed.fixed.len()
                && same(os, &root.fixed, &parsed.fixed)
                && clean.len() >= names.len()
                && same(os, &names, &clean)
        })
    };
    if worktree_roots.iter().any(under) {
        Ok(())
    } else {
        Err(WriteRefused::Outside(shown(os, &parsed, &clean, path)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The repository root of the tests, absolute on the current system.
    fn repo(rest: &str) -> PathBuf {
        Path::new(if cfg!(windows) { r"C:\repo" } else { "/repo" }).join(rest)
    }

    fn roots() -> Vec<PathBuf> {
        vec![repo("wt/U-1")]
    }

    /// `check_write_on` by the rules of the system the tests run on.
    fn check_write(path: &Path, roots: &[PathBuf]) -> Result<(), WriteRefused> {
        let os = if cfg!(windows) { Os::Windows } else { Os::Linux };
        check_write_on(os, path, roots)
    }

    #[test]
    fn file_in_worktree_passes() {
        assert_eq!(check_write(&repo("wt/U-1/src/a.rs"), &roots()), Ok(()));
    }

    #[test]
    fn repository_root_file_is_refused() {
        let got = check_write(&repo("a.rs"), &roots());
        assert_eq!(got, Err(WriteRefused::Outside(repo("a.rs"))));
    }

    #[test]
    fn prefix_sibling_is_refused() {
        let got = check_write(&repo("wt/U-10/a.rs"), &roots());
        assert!(matches!(got, Err(WriteRefused::Outside(_))));
    }

    #[test]
    fn dot_dot_escape_is_refused() {
        let got = check_write(&repo("wt/U-1/../../a.rs"), &roots());
        assert_eq!(got, Err(WriteRefused::Outside(repo("a.rs"))));
    }

    #[test]
    fn dot_dot_stops_at_the_root() {
        // If `..` removed the root or the drive, the result would no longer lie under the worktree.
        let top = if cfg!(windows) { r"C:\" } else { "/" };
        let path = Path::new(top).join("../../../repo/wt/U-1/a.rs");
        assert_eq!(check_write(&path, &roots()), Ok(()));
    }

    fn on(os: Os, path: &str, root: &str) -> Result<(), WriteRefused> {
        check_write_on(os, Path::new(path), &[PathBuf::from(root)])
    }

    fn windows(path: &str) -> Result<(), WriteRefused> {
        on(Os::Windows, path, r"C:\repo\wt\U-1")
    }

    #[test]
    fn dot_dot_escape_from_a_root_is_refused_for_both_device_oses() {
        let got = on(Os::Linux, "/repo/wt/U-1/../../a.rs", "/repo/wt/U-1");
        assert_eq!(got, Err(WriteRefused::Outside("/repo/a.rs".into())));
        let got = windows(r"C:\repo\wt\U-1\..\..\a.rs");
        assert_eq!(got, Err(WriteRefused::Outside(r"C:\repo\a.rs".into())));
    }

    #[test]
    fn prefix_sibling_is_refused_for_both_device_oses() {
        let got = on(Os::Linux, "/repo/wt/U-10/a.rs", "/repo/wt/U-1");
        assert_eq!(got, Err(WriteRefused::Outside("/repo/wt/U-10/a.rs".into())));
        let got = windows(r"C:\repo\wt\U-10\a.rs");
        assert_eq!(got, Err(WriteRefused::Outside(r"C:\repo\wt\U-10\a.rs".into())));
    }

    #[test]
    fn other_letter_case_passes_only_on_windows() {
        for os in [Os::Linux, Os::Macos] {
            let got = on(os, "/repo/wt/u-1/a.rs", "/repo/wt/U-1");
            assert!(matches!(got, Err(WriteRefused::Outside(_))));
        }
        assert_eq!(windows(r"c:\REPO\Wt\u-1\a.rs"), Ok(()));
    }

    #[test]
    fn backslash_separates_only_on_windows() {
        let got = on(Os::Linux, r"/repo/wt/U-1\a.rs", "/repo/wt/U-1");
        assert!(matches!(got, Err(WriteRefused::Outside(_))));
        assert_eq!(windows("C:/repo/wt/U-1/src/a.rs"), Ok(()));
    }

    #[test]
    fn other_drive_and_climb_above_drive_root_are_refused() {
        for path in [r"D:\repo\wt\U-1\a.rs", r"C:\..\..\a.rs"] {
            assert!(matches!(windows(path), Err(WriteRefused::Outside(_))), "{path}");
        }
        let got = windows(r"C:\..\..\a.rs");
        assert_eq!(got, Err(WriteRefused::Outside(r"C:\a.rs".into())));
    }

    #[test]
    fn doubtful_component_is_refused() {
        for rest in [
            r".. \a.rs",
            r"src.\a.rs",
            r"src\a.rs ",
            r"...\a.rs",
            r"src\D:\a.rs",
            r"x.\..\a.rs",
        ] {
            let got = windows(&format!(r"C:\repo\wt\U-1\{rest}"));
            assert!(matches!(got, Err(WriteRefused::Outside(_))), "{rest}");
        }
        let got = on(Os::Windows, r"\\?\C:\wt\a/..\b", r"\\?\C:\wt");
        assert!(matches!(got, Err(WriteRefused::Outside(_))));
    }

    #[test]
    fn git_bash_file_paths_are_read_as_drive_paths_on_windows() {
        let check = |path: &str| on(Os::Windows, path, "C:/work/unit");
        for path in ["/c/work/unit/a", "/cygdrive/c/work/unit/a"] {
            assert_eq!(check(path), Ok(()), "{path}");
        }
        for path in ["/d/work/unit/a", "/c/work/other/a"] {
            assert!(matches!(check(path), Err(WriteRefused::Outside(_))), "{path}");
        }
        let got = on(Os::Linux, "/c/work/unit/a", "C:/work/unit");
        assert!(matches!(got, Err(WriteRefused::Outside(_))));
    }

    #[test]
    fn rooted_and_drive_relative_paths_are_refused() {
        for path in [r"\repo\wt\U-1\a.rs", r"C:repo\wt\U-1\a.rs", r"\\server", "/repo/wt/U-1"] {
            assert!(matches!(windows(path), Err(WriteRefused::Relative(_))), "{path}");
        }
        let got = on(Os::Linux, r"C:\repo\a.rs", r"C:\repo");
        assert!(matches!(got, Err(WriteRefused::Relative(_))));
    }

    #[test]
    fn unc_and_verbatim_paths_stay_under_their_share() {
        for root in [r"\\host\share\wt", r"\\?\C:\wt", r"\\?\UNC\host\share\wt"] {
            assert_eq!(on(Os::Windows, &format!(r"{root}\.\a.rs"), root), Ok(()), "{root}");
        }
        let got = on(Os::Windows, r"\\host\share\..\..\other", r"\\host\other");
        assert_eq!(got, Err(WriteRefused::Outside(r"\\host\share\other".into())));
    }

    #[test]
    fn other_prefix_form_does_not_match() {
        for path in [r"\\?\C:\repo\wt\U-1\a.rs", r"\\C:\repo\wt\U-1\a.rs"] {
            assert!(matches!(windows(path), Err(WriteRefused::Outside(_))), "{path}");
        }
    }

    #[test]
    fn relative_root_matches_nothing() {
        for (os, path) in [(Os::Linux, "/wt/a.rs"), (Os::Windows, r"C:\wt\a.rs")] {
            let got = on(os, path, "wt");
            assert!(matches!(got, Err(WriteRefused::Outside(_))));
        }
    }

    #[test]
    fn relative_path_is_refused() {
        let got = check_write(Path::new("wt/U-1/a.rs"), &roots());
        assert!(matches!(got, Err(WriteRefused::Relative(_))));
    }
}
