//! Reads the files a check of the release step gives (R-152).

use std::fmt;

/// A path a check gave that cannot be kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    /// The path is blank.
    Blank,
    /// The path is absolute.
    Absolute(String),
    /// The path goes up with `..`.
    Parent(String),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FileError::Blank => write!(f, "release file with a blank path"),
            FileError::Absolute(p) => write!(f, "release file with an absolute path: {p}"),
            FileError::Parent(p) => write!(f, "release file with a '..' path: {p}"),
        }
    }
}

/// Paths of the lines `file: <relative path>`; other lines are ignored.
pub fn files(output: &str) -> Result<Vec<String>, FileError> {
    let mut paths = Vec::new();
    for line in output.lines() {
        let Some(rest) = line.strip_prefix("file:") else {
            continue;
        };
        let path = rest.trim();
        if path.is_empty() {
            return Err(FileError::Blank);
        }
        let drive = matches!(path.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
        if drive || path.starts_with(['/', '\\']) {
            return Err(FileError::Absolute(path.to_string()));
        }
        if path.split(['/', '\\']).any(|part| part == "..") {
            return Err(FileError::Parent(path.to_string()));
        }
        paths.push(path.to_string());
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_lines_give_paths() {
        let out = "file: dist/app.tar\nfile:  notes.txt \n";
        assert_eq!(files(out), Ok(vec!["dist/app.tar".into(), "notes.txt".into()]));
    }

    #[test]
    fn absolute_path_is_refused() {
        assert_eq!(
            files("file: /etc/passwd"),
            Err(FileError::Absolute("/etc/passwd".into()))
        );
    }

    #[test]
    fn drive_path_is_refused() {
        assert_eq!(files("file: C:\\x"), Err(FileError::Absolute("C:\\x".into())));
        assert_eq!(files("file: C:x"), Err(FileError::Absolute("C:x".into())));
    }

    #[test]
    fn parent_path_is_refused() {
        assert_eq!(files("file: a/../b"), Err(FileError::Parent("a/../b".into())));
    }

    #[test]
    fn blank_path_is_refused() {
        assert_eq!(files("file:   \n"), Err(FileError::Blank));
    }

    #[test]
    fn other_text_is_ignored() {
        assert_eq!(files("building\n  file: x\nprofile: y\n"), Ok(vec![]));
    }
}
