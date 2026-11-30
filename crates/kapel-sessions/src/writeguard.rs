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
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Allows a write only when the normalized path lies under one of the worktree roots.
pub fn check_write(path: &Path, worktree_roots: &[PathBuf]) -> Result<(), WriteRefused> {
    if !path.is_absolute() {
        return Err(WriteRefused::Relative(path.to_path_buf()));
    }
    let clean = normalize(path);
    if worktree_roots.iter().any(|root| clean.starts_with(normalize(root))) {
        Ok(())
    } else {
        Err(WriteRefused::Outside(clean))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots() -> Vec<PathBuf> {
        vec![PathBuf::from("/repo/wt/U-1")]
    }

    #[test]
    fn file_in_worktree_passes() {
        assert_eq!(check_write(Path::new("/repo/wt/U-1/src/a.rs"), &roots()), Ok(()));
    }

    #[test]
    fn repository_root_file_is_refused() {
        let got = check_write(Path::new("/repo/a.rs"), &roots());
        assert_eq!(got, Err(WriteRefused::Outside(PathBuf::from("/repo/a.rs"))));
    }

    #[test]
    fn prefix_sibling_is_refused() {
        let got = check_write(Path::new("/repo/wt/U-10/a.rs"), &roots());
        assert!(matches!(got, Err(WriteRefused::Outside(_))));
    }

    #[test]
    fn dot_dot_escape_is_refused() {
        let got = check_write(Path::new("/repo/wt/U-1/../../a.rs"), &roots());
        assert_eq!(got, Err(WriteRefused::Outside(PathBuf::from("/repo/a.rs"))));
    }

    #[test]
    fn relative_path_is_refused() {
        let got = check_write(Path::new("wt/U-1/a.rs"), &roots());
        assert!(matches!(got, Err(WriteRefused::Relative(_))));
    }
}
