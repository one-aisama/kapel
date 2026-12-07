//! Hot spots: the files that change most often in the history of a repository (R-111).

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

/// How many of the latest commits `read_log` reads.
const LOG_LIMIT: usize = 2000;

/// Path segments that hold vendored or generated files.
const SKIPPED_DIRS: [&str; 7] = [
    "vendor",
    "vendored",
    "third_party",
    "node_modules",
    "generated",
    "target",
    "dist",
];

/// Parts of a file name that mark a generated or minified file.
const SKIPPED_NAMES: [&str; 4] = [".generated.", "_generated.", ".min.", ".pb."];

/// Lock files that do not end in `.lock`.
const LOCK_FILES: [&str; 3] = ["package-lock.json", "pnpm-lock.yaml", "npm-shrinkwrap.json"];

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

/// Like `from_log`, but counts only the files of the stack: the extension (without
/// the dot) is in `extensions` and the path is not a lock file, vendored or generated.
pub fn from_log_of(log: &str, top: usize, extensions: &[String]) -> Vec<HotSpot> {
    let kept: Vec<&str> = log.lines().filter(|line| is_stack_file(line, extensions)).collect();
    from_log(&kept.join("\n"), top)
}

fn is_stack_file(path: &str, extensions: &[String]) -> bool {
    let file = Path::new(path);
    let (Some(name), Some(extension)) = (file.file_name(), file.extension()) else {
        return false;
    };
    let name = name.to_string_lossy();
    extensions.iter().any(|wanted| extension == wanted.as_str())
        && !path.split('/').any(|part| SKIPPED_DIRS.contains(&part))
        && !SKIPPED_NAMES.iter().any(|mark| name.contains(mark))
        && !LOCK_FILES.contains(&name.as_ref())
        && !name.ends_with(".lock")
}

/// The arguments `read_log` gives to git.
fn log_args() -> [String; 5] {
    [
        "log".to_string(),
        "-n".to_string(),
        LOG_LIMIT.to_string(),
        "--name-only".to_string(),
        "--pretty=format:".to_string(),
    ]
}

/// What git is given after `-C <repository>` to read the history, here or on a device.
pub fn log_command() -> Vec<String> {
    // Without it git quotes and escapes non-ASCII paths, which hides the extension.
    let config = ["-c", "core.quotepath=false"].map(String::from);
    config.into_iter().chain(log_args()).collect()
}

/// Runs `git log -n 2000 --name-only --pretty=format:` in the repository and returns its output.
pub fn read_log(repo: &Path) -> Result<String, String> {
    if repo.to_string_lossy().starts_with('-') {
        return Err("repository path starts with '-'".to_string());
    }
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(log_command())
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    // A name that is not UTF-8 must not lose the whole history.
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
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
    fn only_stack_files_count() {
        let log = "Cargo.lock\nvendor/a.rs\nx/vendored/a.rs\nthird_party/a.rs\n\
                   node_modules/a.rs\ngenerated/a.rs\ntarget/a.rs\ndist/a.rs\n\
                   a.generated.rs\na_generated.rs\na.min.rs\na.pb.rs\nlogo.png\n\
                   main.py\nMakefile\nsrc/vendor.rs\n";
        let spots = from_log_of(log, 20, &["rs".to_string()]);
        assert_eq!(
            spots,
            [HotSpot {
                path: "src/vendor.rs".into(),
                changes: 1
            }]
        );
    }

    #[test]
    fn top_counts_only_kept_paths() {
        let log = "Cargo.lock\nCargo.lock\nCargo.lock\nb.rs\nb.rs\na.ts\n";
        let spots = from_log_of(log, 2, &["rs".to_string(), "ts".to_string()]);
        let paths: Vec<&str> = spots.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(paths, ["b.rs", "a.ts"]);
    }

    #[test]
    fn lock_files_never_count() {
        let log = "package-lock.json\nweb/pnpm-lock.yaml\nnpm-shrinkwrap.json\n\
                   Cargo.lock\ndeno.lock\npackage.json\n";
        let extensions = ["json", "yaml", "lock"].map(String::from);
        let spots = from_log_of(log, 20, &extensions);
        let paths: Vec<&str> = spots.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(paths, ["package.json"]);
    }

    #[test]
    fn log_is_limited() {
        assert_eq!(log_args()[1..3], ["-n", "2000"]);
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
            std::fs::write(dir.join("\u{e9}.rs"), text).unwrap();
            git(&["add", "."]);
            git(&["commit", "-q", "-m", text]);
        }
        let log = read_log(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            from_log(&log, 5),
            [
                HotSpot {
                    path: "f.txt".into(),
                    changes: 2
                },
                HotSpot {
                    path: "\u{e9}.rs".into(),
                    changes: 2
                }
            ]
        );
        assert_eq!(from_log_of(&log, 5, &["rs".to_string()]).len(), 1);
        assert!(read_log(Path::new("-x")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn read_log_keeps_history_with_a_non_utf8_name() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = std::env::temp_dir().join(format!("kapel-hotspots-raw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&OsStr]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .status()
                .unwrap();
            assert!(status.success());
        };
        git(&["init", "-q"].map(OsStr::new));
        std::fs::write(dir.join("f.rs"), "").unwrap();
        git(&["add", "."].map(OsStr::new));
        // Added to the index only: some file systems refuse such a name. The blob is the empty one.
        git(&[
            OsStr::new("update-index"),
            OsStr::new("--add"),
            OsStr::new("--cacheinfo"),
            OsStr::new("100644"),
            OsStr::new("e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"),
            OsStr::from_bytes(b"\xe9.rs"),
        ]);
        git(&["commit", "-q", "-m", "one"].map(OsStr::new));
        let log = read_log(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        let spots = from_log_of(&log.unwrap(), 5, &["rs".to_string()]);
        let paths: Vec<&str> = spots.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(paths, ["f.rs", "\u{fffd}.rs"]);
    }
}
