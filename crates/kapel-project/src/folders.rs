//! The folder browser of this machine: list, create and ensure folders (R-142).

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

/// Why a folder was not listed, created or accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderError {
    NotAbsolute,
    Missing,
    NotAFolder,
    BadName,
    Exists,
    /// Carries the message of the operating system.
    Io(String),
}

impl fmt::Display for FolderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAbsolute => f.write_str("the path is not absolute"),
            Self::Missing => f.write_str("the folder does not exist"),
            Self::NotAFolder => f.write_str("the path is not a folder"),
            Self::BadName => f.write_str("the folder name is not allowed"),
            Self::Exists => f.write_str("the name is already taken"),
            Self::Io(message) => write!(f, "folder access failed: {message}"),
        }
    }
}

impl std::error::Error for FolderError {}

fn io_error(error: Error) -> FolderError {
    match error.kind() {
        ErrorKind::NotFound => FolderError::Missing,
        ErrorKind::NotADirectory => FolderError::NotAFolder,
        _ => FolderError::Io(error.to_string()),
    }
}

/// Accepts only the absolute path of an existing folder.
fn existing_folder(path: &Path) -> Result<(), FolderError> {
    if !path.is_absolute() {
        return Err(FolderError::NotAbsolute);
    }
    if fs::metadata(path).map_err(io_error)?.is_dir() {
        Ok(())
    } else {
        Err(FolderError::NotAFolder)
    }
}

/// The sorted names of the direct subfolders; names that are not UTF-8 are left out.
pub fn list_folders(path: &Path) -> Result<Vec<String>, FolderError> {
    existing_folder(path)?;
    let mut names = Vec::new();
    for entry in fs::read_dir(path).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        if entry.path().is_dir() {
            names.extend(entry.file_name().into_string().ok());
        }
    }
    names.sort();
    Ok(names)
}

/// Creates the folder `name` directly in `parent` and returns its path.
pub fn create_folder(parent: &Path, name: &str) -> Result<PathBuf, FolderError> {
    // The file name differs from the text for `.`, `..` and anything that is more than one name.
    if name.trim().is_empty() || name.contains(['/', '\\']) || Path::new(name).file_name() != Some(OsStr::new(name)) {
        return Err(FolderError::BadName);
    }
    existing_folder(parent)?;
    let path = parent.join(name);
    match fs::create_dir(&path) {
        Ok(()) => Ok(path),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(FolderError::Exists),
        Err(error) => Err(io_error(error)),
    }
}

/// Accepts an existing folder; a missing one is created with its parents only when `create` is true.
pub fn ensure_folder(path: &Path, create: bool) -> Result<(), FolderError> {
    match existing_folder(path) {
        Err(FolderError::Missing) if create => fs::create_dir_all(path).map_err(io_error),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temp folder with one file named "file", removed on drop.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Result<Self, Error> {
            let dir = std::env::temp_dir().join(format!("kapel-project-folders-{name}-{}", std::process::id()));
            fs::create_dir_all(&dir)?;
            let temp = Self(dir);
            fs::write(temp.0.join("file"), "text")?;
            Ok(temp)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn lists_only_subfolders_sorted() -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("list")?;
        for folder in ["b", "a/inner", "C"] {
            fs::create_dir_all(temp.0.join(folder))?;
        }
        #[cfg(target_os = "linux")]
        fs::create_dir(
            temp.0
                .join(<OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"\xff")),
        )?;
        assert_eq!(list_folders(&temp.0)?, ["C", "a", "b"]);
        for (path, error) in [
            (PathBuf::from("a"), FolderError::NotAbsolute),
            (temp.0.join("none"), FolderError::Missing),
            (temp.0.join("file"), FolderError::NotAFolder),
        ] {
            assert_eq!(list_folders(&path), Err(error), "{path:?}");
        }
        Ok(())
    }

    #[test]
    fn creates_one_new_folder() -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("create")?;
        assert_eq!(create_folder(&temp.0, "new")?, temp.0.join("new"));
        assert!(temp.0.join("new").is_dir());
        for name in ["", "  ", ".", "..", "a/b", "a/", "/a", "a\\b"] {
            assert_eq!(create_folder(&temp.0, name), Err(FolderError::BadName), "{name:?}");
        }
        for (parent, name, error) in [
            (temp.0.clone(), "new", FolderError::Exists),
            (temp.0.clone(), "file", FolderError::Exists),
            (PathBuf::from("new"), "x", FolderError::NotAbsolute),
            (temp.0.join("none"), "x", FolderError::Missing),
            (temp.0.join("file"), "x", FolderError::NotAFolder),
        ] {
            assert_eq!(create_folder(&parent, name), Err(error), "{parent:?} {name}");
        }
        Ok(())
    }

    #[test]
    fn ensures_a_folder_and_creates_only_when_asked() -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("ensure")?;
        let deep = temp.0.join("x/y");
        assert_eq!(ensure_folder(&deep, false), Err(FolderError::Missing));
        assert!(!temp.0.join("x").exists());
        ensure_folder(&deep, true)?;
        assert!(deep.is_dir());
        ensure_folder(&deep, false)?;
        assert_eq!(ensure_folder(Path::new("x/y"), true), Err(FolderError::NotAbsolute));
        assert_eq!(ensure_folder(&temp.0.join("file"), true), Err(FolderError::NotAFolder));
        Ok(())
    }
}
