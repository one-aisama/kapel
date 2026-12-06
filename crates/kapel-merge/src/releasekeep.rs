//! What a released version keeps: the released files with their hashes and the build record.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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
}

pub fn keep(files: &[(String, Vec<u8>)], build: BuildRecord) -> Kept {
    let files = files
        .iter()
        .map(|(path, content)| (path.clone(), format!("{:x}", Sha256::digest(content))))
        .collect();
    Kept { files, build }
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
}
