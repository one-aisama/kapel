//! What a released version keeps: the released files with their hashes and the build record.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Component, Path};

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
pub fn store(folder: &Path, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    for (path, _) in files {
        let mut parts = Path::new(path).components();
        let inside = parts.all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        let named = Path::new(path).file_name().is_some();
        if !inside || !named {
            return Err(format!("bad path of a released file: {path:?}"));
        }
    }
    for (path, content) in files {
        let target = folder.join(path);
        let parent = target.parent().unwrap_or(folder);
        fs::create_dir_all(parent)
            .and_then(|()| fs::write(&target, content))
            .map_err(|error| format!("cannot store released file {path:?}: {error}"))?;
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
    fn old_record_without_folder_reads() {
        let json = r#"{"files":[],"build":{"commit":"abc123","env_version":7,"commands":[]}}"#;
        let kept: Kept = serde_json::from_str(json).unwrap();
        assert_eq!(kept.folder, None);
        assert!(!serde_json::to_string(&kept).unwrap().contains("folder"));
    }
}
