//! Write guard: a sub-center writes only inside its worktrees (R-016).

use std::path::{Component, Path, PathBuf};

/// Why a write was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WriteRefused {
    #[error("path is not absolute: {0}")]
    Relative(PathBuf),
    #[error("path is outside the worktrees: {0}")]
    Outside(PathBuf),
}

/// Normalizes an absolute path lexically: drops `.` and resolves `..` without touching the disk.
/// `..` never climbs above the root (or the drive root).
fn normalize(path: &Path) -> Vec<Component<'_>> {
    let mut out = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.last(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// A name Windows may read differently than it is written: it strips trailing dots and spaces
/// (so `.. ` could escape), `:` starts a drive or a stream, `/` survives only in verbatim paths.
fn doubtful(part: &Component<'_>) -> bool {
    let Component::Normal(name) = part else {
        return false;
    };
    let bytes = name.as_encoded_bytes();
    cfg!(windows) && (matches!(bytes.last(), Some(b'.' | b' ')) || bytes.iter().any(|b| b":/".contains(b)))
}

/// Compares components: ignoring ASCII case only on Windows, exactly elsewhere.
fn same(a: &Component<'_>, b: &Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
    } else {
        a == b
    }
}

/// Allows a write only when the normalized path lies under one of the worktree roots.
pub fn check_write(path: &Path, worktree_roots: &[PathBuf]) -> Result<(), WriteRefused> {
    // On Windows this also refuses `\x` (no drive) and `C:x` (drive-relative).
    if !path.is_absolute() {
        return Err(WriteRefused::Relative(path.to_path_buf()));
    }
    // Checked before normalization, so `..` cannot hide a doubtful name.
    if path.components().any(|part| doubtful(&part)) {
        return Err(WriteRefused::Outside(path.to_path_buf()));
    }
    let clean = normalize(path);
    let under = |root: &PathBuf| {
        let root = normalize(root);
        clean.len() >= root.len() && root.iter().zip(&clean).all(|(a, b)| same(a, b))
    };
    if worktree_roots.iter().any(under) {
        Ok(())
    } else {
        Err(WriteRefused::Outside(clean.iter().collect()))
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

    #[cfg(not(windows))]
    #[test]
    fn other_letter_case_is_refused() {
        let got = check_write(&repo("wt/u-1/a.rs"), &roots());
        assert!(matches!(got, Err(WriteRefused::Outside(_))));
    }

    #[cfg(windows)]
    #[test]
    fn other_letter_case_passes() {
        assert_eq!(check_write(Path::new(r"c:\REPO\Wt\u-1\a.rs"), &roots()), Ok(()));
    }

    #[cfg(windows)]
    #[test]
    fn forward_slashes_pass() {
        assert_eq!(check_write(Path::new("C:/repo/wt/U-1/src/a.rs"), &roots()), Ok(()));
    }

    #[cfg(windows)]
    #[test]
    fn other_drive_and_climb_above_drive_root_are_refused() {
        for path in [r"D:\repo\wt\U-1\a.rs", r"C:\..\..\a.rs"] {
            let got = check_write(Path::new(path), &roots());
            assert!(matches!(got, Err(WriteRefused::Outside(_))), "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn doubtful_component_is_refused() {
        for rest in [r".. \a.rs", r"src.\a.rs", r"src\a.rs ", r"...\a.rs", r"src\D:\a.rs"] {
            let got = check_write(&repo("wt/U-1").join(rest), &roots());
            assert!(matches!(got, Err(WriteRefused::Outside(_))), "{rest}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn rooted_and_drive_relative_paths_are_refused() {
        for path in [r"\repo\wt\U-1\a.rs", r"C:repo\wt\U-1\a.rs"] {
            let got = check_write(Path::new(path), &roots());
            assert!(matches!(got, Err(WriteRefused::Relative(_))), "{path}");
        }
    }

    #[test]
    fn relative_path_is_refused() {
        let got = check_write(Path::new("wt/U-1/a.rs"), &roots());
        assert!(matches!(got, Err(WriteRefused::Relative(_))));
    }
}
