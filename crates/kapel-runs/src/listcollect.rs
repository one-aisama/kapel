//! Collects the dependency files of a folder, opening only regular files of a fair size.

use std::fs;
use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 4 << 20;

fn walk(root: &Path, rel: &Path, files: &mut Vec<(PathBuf, String)>) {
    for entry in fs::read_dir(root.join(rel)).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.is_dir() {
            if name != "target" && name != ".git" {
                walk(root, &rel.join(&name), files);
            }
            continue;
        }
        let wanted = ["Cargo.lock", "uv.lock", "package-lock.json"].contains(&name.as_str())
            || (name.starts_with("requirements") && name.ends_with(".txt"));
        // Only a regular file (never a link) of a wanted name and a fair size is opened.
        if wanted
            && meta.is_file()
            && meta.len() <= MAX_FILE
            && let Ok(text) = fs::read_to_string(entry.path())
        {
            files.push((rel.join(&name), text));
        }
    }
}

/// The Cargo.lock, uv.lock, package-lock.json and requirements*.txt files under `folder` as (relative path, text); no
/// links, no other entries, no file above 4 MiB, nothing under target or .git.
pub fn collect(folder: &Path) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    walk(folder, Path::new(""), &mut files);
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kapel-listcollect-{test}-{}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).unwrap_or_default();
        dir
    }

    #[test]
    fn nested_files_are_found_and_target_is_skipped() {
        let dir = folder("nested");
        fs::create_dir_all(dir.join("docs")).unwrap_or_default();
        fs::create_dir_all(dir.join("target")).unwrap_or_default();
        fs::write(dir.join("Cargo.lock"), "a").unwrap_or_default();
        fs::write(dir.join("docs/requirements-dev.txt"), "b").unwrap_or_default();
        fs::write(dir.join("target/Cargo.lock"), "c").unwrap_or_default();
        fs::write(dir.join("notes.txt"), "d").unwrap_or_default();
        fs::write(dir.join("docs/uv.lock"), "e").unwrap_or_default();
        fs::write(dir.join("docs/package-lock.json"), "f").unwrap_or_default();
        let mut found = collect(&dir);
        found.sort();
        let want = vec![
            (PathBuf::from("Cargo.lock"), "a".to_string()),
            (PathBuf::from("docs/package-lock.json"), "f".to_string()),
            (PathBuf::from("docs/requirements-dev.txt"), "b".to_string()),
            (PathBuf::from("docs/uv.lock"), "e".to_string()),
        ];
        assert_eq!(found, want);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_never_opened() {
        let dir = folder("links");
        fs::write(dir.join("real.txt"), "x").unwrap_or_default();
        std::os::unix::fs::symlink(dir.join("real.txt"), dir.join("Cargo.lock")).unwrap_or_default();
        let made = std::process::Command::new("mkfifo").arg(dir.join("pipe")).status();
        assert!(made.is_ok_and(|status| status.success()));
        std::os::unix::fs::symlink(dir.join("pipe"), dir.join("requirements.txt")).unwrap_or_default();
        // An open of the pipe would block here for ever.
        assert!(collect(&dir).is_empty());
    }

    #[test]
    fn a_file_above_the_limit_is_skipped() {
        let dir = folder("big");
        fs::write(dir.join("Cargo.lock"), " ".repeat(MAX_FILE as usize + 1)).unwrap_or_default();
        assert!(collect(&dir).is_empty());
    }
}
