//! Hot spots: the files that change most often in the history of a repository (R-111).

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

/// A file path and the number of commits that changed it.
#[derive(Debug, PartialEq, Eq)]
pub struct HotSpot {
    pub path: String,
    pub changes: u32,
}

/// Counts the changes per path in the output of `git log --name-only --pretty=format:`,
/// ranks by count descending then path, and keeps the first `top`.
/// Blank lines and paths with a leading or trailing blank are ignored.
pub fn from_log(log: &str, top: usize) -> Vec<HotSpot> {
    let mut counts: HashMap<&str, u32> = HashMap::new();
    for line in log.lines() {
        if line.is_empty() || line.trim() != line {
            continue;
        }
        *counts.entry(line).or_insert(0) += 1;
    }
    let mut spots: Vec<HotSpot> = counts
        .into_iter()
        .map(|(path, changes)| HotSpot {
            path: path.to_string(),
            changes,
        })
        .collect();
    spots.sort_by(|a, b| b.changes.cmp(&a.changes).then_with(|| a.path.cmp(&b.path)));
    spots.truncate(top);
    spots
}

/// Runs `git log --name-only --pretty=format:` in the repository and returns its output.
pub fn read_log(repo: &Path) -> Result<String, String> {
    if repo.to_string_lossy().starts_with('-') {
        return Err("repository path starts with '-'".to_string());
    }
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["log", "--name-only", "--pretty=format:"])
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    String::from_utf8(output.stdout).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_ranks() {
        let spots = from_log("a.rs\nb.rs\n\nb.rs\n\nb.rs\na.rs\n c.rs\nd.rs \n", 10);
        assert_eq!(spots.len(), 2);
        assert_eq!((spots[0].path.as_str(), spots[0].changes), ("b.rs", 3));
        assert_eq!((spots[1].path.as_str(), spots[1].changes), ("a.rs", 2));
    }

    #[test]
    fn ties_by_path() {
        let spots = from_log("z.rs\na.rs\nm.rs\n", 10);
        let paths: Vec<&str> = spots.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(paths, ["a.rs", "m.rs", "z.rs"]);
    }

    #[test]
    fn top_cuts() {
        assert_eq!(from_log("a\nb\nc\n", 2).len(), 2);
        assert!(from_log("a\n", 0).is_empty());
    }

    #[test]
    fn empty_log_gives_none() {
        assert!(from_log("", 5).is_empty());
        assert!(from_log("\n\n", 5).is_empty());
    }

    #[test]
    fn read_log_of_temp_repository() {
        let dir = std::env::temp_dir().join(format!("kapel-hotspots-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .status()
                .unwrap();
            assert!(status.success());
        };
        git(&["init", "-q"]);
        for text in ["one", "two"] {
            std::fs::write(dir.join("f.txt"), text).unwrap();
            git(&["add", "f.txt"]);
            git(&["commit", "-q", "-m", text]);
        }
        let log = read_log(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            from_log(&log, 5),
            [HotSpot {
                path: "f.txt".into(),
                changes: 2
            }]
        );
        assert!(read_log(Path::new("-x")).is_err());
    }
}
