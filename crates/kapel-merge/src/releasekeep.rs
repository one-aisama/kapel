//! What a released version keeps: the released files with their hashes and the build record.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use thiserror::Error;

/// Why files were not stored.
#[derive(Debug, Error)]
pub enum StoreError {
    /// The device failed; the same files may be stored later.
    #[error("{0}")]
    Write(String),
    /// The list of files cannot be stored as it is.
    #[error("{0}")]
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildRecord {
    pub commit: String,
    pub env_version: u32,
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// Path and SHA-256 in hex of each released file.
    pub files: Vec<(String, String)>,
    pub build: BuildRecord,
    /// Folder the released files are stored in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

pub fn keep(files: &[(String, Vec<u8>)], build: BuildRecord) -> Kept {
    let files = files
        .iter()
        .map(|(path, content)| (path.clone(), format!("{:x}", Sha256::digest(content))))
        .collect();
    Kept {
        files,
        build,
        folder: None,
    }
}

/// Writes each file under `folder` at its relative path. All paths are checked first.
/// Refused: a path given twice or being a parent of another, and a symbolic link
/// at any existing part of a path under `folder`.
pub fn store(folder: &Path, files: &[(String, Vec<u8>)]) -> Result<(), StoreError> {
    let mut seen: Vec<PathBuf> = Vec::new();
    for (path, _) in files {
        let mut parts = Path::new(path).components();
        let inside = parts.all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        let named = Path::new(path).file_name().is_some();
        if !inside || !named {
            return Err(StoreError::Refused(format!("bad path of a released file: {path:?}")));
        }
        // Without `.` parts, so that `./a` and `a` are the same path.
        let plain: PathBuf = Path::new(path)
            .components()
            .filter(|part| matches!(part, Component::Normal(_)))
            .collect();
        if seen
            .iter()
            .any(|other| other.starts_with(&plain) || plain.starts_with(other))
        {
            return Err(StoreError::Refused(format!("released file paths clash at {path:?}")));
        }
        refuse_link(folder, &plain)?;
        seen.push(plain);
    }
    for (path, content) in files {
        let target = folder.join(path);
        let parent = target.parent().unwrap_or(folder);
        fs::create_dir_all(parent)
            .and_then(|()| fs::write(&target, content))
            .map_err(|error| StoreError::Write(format!("cannot store released file {path:?}: {error}")))?;
    }
    Ok(())
}

fn refuse_link(folder: &Path, path: &Path) -> Result<(), StoreError> {
    let mut target = folder.to_path_buf();
    for part in path.components() {
        target.push(part);
        match fs::symlink_metadata(&target) {
            Ok(found) if found.is_symlink() => {
                return Err(StoreError::Refused(format!(
                    "a link is in the way of released file {path:?}"
                )));
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => break,
            Err(error) => {
                let why = format!("cannot check released file {path:?}: {error}");
                // A file in the way or a name too long stays so; anything else is the device.
                return Err(match error.kind() {
                    ErrorKind::NotADirectory | ErrorKind::InvalidFilename => StoreError::Refused(why),
                    _ => StoreError::Write(why),
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> BuildRecord {
        BuildRecord {
            commit: "abc123".to_string(),
            env_version: 7,
            commands: vec!["cargo build --release".to_string()],
        }
    }

    #[test]
    fn hash_matches_known_value() {
        let kept = keep(&[("a.txt".to_string(), b"abc".to_vec())], record());
        let known = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(kept.files, vec![("a.txt".to_string(), known.to_string())]);
        assert_eq!(kept.build, record());
    }

    #[test]
    fn round_trip() {
        let kept = keep(&[("a.txt".to_string(), b"abc".to_vec())], record());
        let json = serde_json::to_string(&kept).unwrap();
        let back: Kept = serde_json::from_str(&json).unwrap();
        assert_eq!(back, kept);
    }

    #[test]
    fn stored_bytes_match_the_hash() {
        let folder = std::env::temp_dir().join(format!("kapel-store-{}", std::process::id()));
        let files = [("bin/app".to_string(), b"abc".to_vec())];
        store(&folder, &files).unwrap();
        let stored = fs::read(folder.join("bin/app")).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        let again = keep(&[("bin/app".to_string(), stored)], record());
        assert_eq!(again.files, keep(&files, record()).files);
    }

    #[test]
    fn bad_path_writes_nothing() {
        let folder = std::env::temp_dir().join(format!("kapel-refuse-{}", std::process::id()));
        for bad in ["", ".", "/abs", "../up", "a/../../up"] {
            let files = [("good".to_string(), b"a".to_vec()), (bad.to_string(), b"b".to_vec())];
            assert!(store(&folder, &files).is_err(), "{bad:?}");
            assert!(!folder.exists(), "{bad:?}");
        }
    }

    #[test]
    fn clashing_paths_write_nothing() {
        let folder = std::env::temp_dir().join(format!("kapel-clash-{}", std::process::id()));
        for (first, second) in [("a", "a"), ("a", "./a"), ("a", "a/b"), ("a/b", "a")] {
            let files = [
                ("good".to_string(), b"g".to_vec()),
                (first.to_string(), b"a".to_vec()),
                (second.to_string(), b"b".to_vec()),
            ];
            let refused = store(&folder, &files);
            assert!(matches!(refused, Err(StoreError::Refused(_))), "{first:?} {second:?}");
            assert!(!folder.exists(), "{first:?} {second:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn link_in_the_way_writes_nothing() {
        let root = std::env::temp_dir().join(format!("kapel-link-{}", std::process::id()));
        let folder = root.join("folder");
        let outside = root.join("outside");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, folder.join("dir")).unwrap();
        std::os::unix::fs::symlink(outside.join("missing"), folder.join("file")).unwrap();
        for bad in ["dir/x", "dir", "file"] {
            let files = [("good".to_string(), b"a".to_vec()), (bad.to_string(), b"b".to_vec())];
            let refused = store(&folder, &files);
            assert!(matches!(refused, Err(StoreError::Refused(_))), "{bad:?}");
            assert!(!folder.join("good").exists(), "{bad:?}");
            assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "{bad:?}");
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn failed_write_may_pass() {
        let folder = std::env::temp_dir().join(format!("kapel-device-{}", std::process::id()));
        std::os::unix::fs::symlink(folder.join("missing/gone"), &folder).unwrap();
        let failed = store(&folder, &[("a".to_string(), b"a".to_vec())]);
        fs::remove_file(&folder).unwrap();
        assert!(matches!(failed, Err(StoreError::Write(_))), "{failed:?}");
    }

    #[test]
    fn old_record_without_folder_reads() {
        let json = r#"{"files":[],"build":{"commit":"abc123","env_version":7,"commands":[]}}"#;
        let kept: Kept = serde_json::from_str(json).unwrap();
        assert_eq!(kept.folder, None);
        assert!(!serde_json::to_string(&kept).unwrap().contains("folder"));
    }
}
