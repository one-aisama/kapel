//! The real diff of a unit, read from git (R-052, R-054).

use std::error::Error;
use std::fmt;
use std::io;
use std::path::Path;
use std::process::Command;

use kapel_code::codemap::SourceFile;
use kapel_code::diff::{DiffError, FileDiff, parse_diff_bytes};

/// Why the diff could not be read; a failing git is never an empty diff.
#[derive(Debug)]
pub enum UnitDiffError {
    BadRevision(String),
    Io(io::Error),
    Git {
        args: String,
        stderr: String,
    },
    Diff(DiffError),
    /// A touched Rust source whose committed bytes are not UTF-8.
    SourceNotUtf8 {
        revision: String,
        path: String,
    },
}

impl fmt::Display for UnitDiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadRevision(revision) => write!(f, "bad revision {revision:?}"),
            Self::Io(error) => write!(f, "cannot run git: {error}"),
            Self::Git { args, stderr } => write!(f, "git {args} failed: {stderr}"),
            Self::Diff(error) => error.fmt(f),
            Self::SourceNotUtf8 { revision, path } => {
                write!(f, "source {path:?} at revision {revision} is not valid UTF-8")
            }
        }
    }
}

impl Error for UnitDiffError {}

/// The fork commit of `base` (the main branch commit) and `tip` (the unit commit), and the diff
/// from it to `tip`, so later commits of the main branch are no part of it.
pub fn read_unit_diff(repo: &Path, base: &str, tip: &str) -> Result<(String, Vec<FileDiff>), UnitDiffError> {
    let (fork, raw) = fork_diff(repo, base, tip)?;
    let diff = parse_diff_bytes(&raw).map_err(UnitDiffError::Diff)?;
    Ok((fork, diff))
}

/// The unified diff [`read_unit_diff`] parses, as git prints it; bytes that are not UTF-8 are replaced.
pub fn read_unit_raw_diff(repo: &Path, base: &str, tip: &str) -> Result<String, UnitDiffError> {
    let (_, raw) = fork_diff(repo, base, tip)?;
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

/// The fork commit of `base` and `tip`, and the bytes of the diff from it to `tip`.
fn fork_diff(repo: &Path, base: &str, tip: &str) -> Result<(String, Vec<u8>), UnitDiffError> {
    for revision in [base, tip] {
        if revision.is_empty() || revision.starts_with('-') {
            return Err(UnitDiffError::BadRevision(revision.to_string()));
        }
    }
    let fork = git(repo, &["merge-base", base, tip])?;
    let fork = fork.trim();
    let raw = git_bytes(
        repo,
        &[
            "-c",
            "core.quotePath=true",
            "diff",
            "--no-renames",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            fork,
            tip,
            "--",
        ],
    )?;
    Ok((fork.to_string(), raw))
}

/// The diff of a unit and its touched Rust files, before (at the fork) and after (at the tip).
pub struct UnitChange {
    pub diff: Vec<FileDiff>,
    pub old: Vec<SourceFile>,
    pub new: Vec<SourceFile>,
}

/// [`read_unit_diff`] with the full texts of the touched `.rs` files; a missing side is absent.
pub fn read_unit_change(repo: &Path, base: &str, tip: &str) -> Result<UnitChange, UnitDiffError> {
    read_unit_change_of(repo, base, tip, &["rs".to_string()])
}

/// [`read_unit_change`] with the touched files of these extensions.
pub fn read_unit_change_of(
    repo: &Path,
    base: &str,
    tip: &str,
    extensions: &[String],
) -> Result<UnitChange, UnitDiffError> {
    let (fork, diff) = read_unit_diff(repo, base, tip)?;
    let (mut old, mut new) = (Vec::new(), Vec::new());
    for file in &diff {
        old.extend(source(repo, &fork, file.old_path.as_deref(), extensions)?);
        new.extend(source(repo, tip, file.new_path.as_deref(), extensions)?);
    }
    Ok(UnitChange { diff, old, new })
}

/// The file at `path` as committed in `revision`; nothing for no path or an extension not asked for.
fn source(
    repo: &Path,
    revision: &str,
    path: Option<&str>,
    extensions: &[String],
) -> Result<Option<SourceFile>, UnitDiffError> {
    let asked = |path: &&str| extensions.iter().any(|e| path.ends_with(&format!(".{e}")));
    let Some(path) = path.filter(asked) else {
        return Ok(None);
    };
    let bytes = git_bytes(repo, &["show", &format!("{revision}:{path}")])?;
    let text = String::from_utf8(bytes).map_err(|_| UnitDiffError::SourceNotUtf8 {
        revision: revision.to_string(),
        path: path.to_string(),
    })?;
    Ok(Some(SourceFile {
        path: path.to_string(),
        text,
    }))
}

/// [`git_bytes`] as text; bytes that are not UTF-8 are replaced.
fn git(repo: &Path, args: &[&str]) -> Result<String, UnitDiffError> {
    Ok(String::from_utf8_lossy(&git_bytes(repo, args)?).into_owned())
}

/// The output of one git run in `repo`, without a shell.
fn git_bytes(repo: &Path, args: &[&str]) -> Result<Vec<u8>, UnitDiffError> {
    let output = Command::new("git").arg("-C").arg(repo).args(args).output();
    let output = output.map_err(UnitDiffError::Io)?;
    if !output.status.success() {
        return Err(UnitDiffError::Git {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(output.stdout)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use std::fs;

    type Outcome = Result<(), Box<dyn Error>>;

    pub(crate) fn repository(name: &str) -> Result<TestDir, Box<dyn Error>> {
        let repo = TestDir::new("unitdiff", name)?;
        git(&repo, &["init", "-q"])?;
        git(&repo, &["config", "core.autocrlf", "false"])?;
        Ok(repo)
    }

    /// Commits the whole tree and returns the commit hash.
    pub(crate) fn commit(repo: &Path) -> Result<String, UnitDiffError> {
        git(repo, &["add", "-A"])?;
        let mut args = vec!["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        args.extend(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"]);
        args.extend(["commit", "-q", "-m", "step"]);
        git(repo, &args)?;
        Ok(git(repo, &["rev-parse", "HEAD"])?.trim().to_string())
    }

    #[test]
    fn base_commit_after_the_fork_is_not_part_of_the_diff() -> Outcome {
        let repo = repository("fork")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let fork = commit(&repo)?;
        fs::write(repo.join("main_only.rs"), "later\n")?;
        let base = commit(&repo)?;
        git(&repo, &["checkout", "-q", &fork])?;
        fs::write(repo.join("unit.rs"), "unit\n")?;
        let (found, diff) = read_unit_diff(&repo, &base, &commit(&repo)?)?;
        assert_eq!(found, fork);
        let paths: Vec<_> = diff.iter().map(|file| file.new_path.as_deref()).collect();
        assert_eq!(paths, [Some("unit.rs")]);
        Ok(())
    }

    #[test]
    fn unknown_revision_is_a_git_error_and_an_option_is_refused() -> Outcome {
        let repo = repository("revisions")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        let unknown = read_unit_diff(&repo, &base, "no-such-revision");
        assert!(matches!(unknown, Err(UnitDiffError::Git { .. })));
        for (from, to) in [("--all", base.as_str()), (base.as_str(), "-p"), ("", base.as_str())] {
            let refused = read_unit_diff(&repo, from, to);
            assert!(matches!(refused, Err(UnitDiffError::BadRevision(_))));
        }
        Ok(())
    }

    #[test]
    fn diff_that_is_not_utf8_is_an_error() -> Outcome {
        let repo = repository("bytes")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        fs::write(repo.join("notes.txt"), b"text \xff\xfe line\n")?;
        let Err(error @ UnitDiffError::Diff(_)) = read_unit_diff(&repo, &base, &commit(&repo)?) else {
            return Err("the diff was not rejected".into());
        };
        assert!(error.to_string().contains("diff is not valid UTF-8"));
        Ok(())
    }

    #[test]
    fn rust_source_that_is_not_utf8_outside_the_changed_lines_is_an_error() -> Outcome {
        let repo = repository("source-bytes")?;
        let rest = "same\n".repeat(20);
        let write = |last: &str| {
            let text = [b"// \xff\xfe\n", rest.as_bytes(), last.as_bytes()].concat();
            fs::write(repo.join("lib.rs"), text)
        };
        write("before\n")?;
        let base = commit(&repo)?;
        write("after\n")?;
        let tip = commit(&repo)?;
        // The diff itself is UTF-8: the invalid line is outside its context.
        read_unit_diff(&repo, &base, &tip)?;
        let Err(error @ UnitDiffError::SourceNotUtf8 { .. }) = read_unit_change(&repo, &base, &tip) else {
            return Err("the source was not rejected".into());
        };
        let expected = format!("source \"lib.rs\" at revision {base} is not valid UTF-8");
        assert_eq!(error.to_string(), expected);
        Ok(())
    }

    fn texts(files: &[SourceFile]) -> Vec<(&str, &str)> {
        files
            .iter()
            .map(|file| (file.path.as_str(), file.text.as_str()))
            .collect()
    }

    #[test]
    fn changed_added_and_deleted_rust_files_are_read_on_their_sides() -> Outcome {
        let repo = repository("sides")?;
        fs::write(repo.join("changed.rs"), "before\n")?;
        fs::write(repo.join("deleted.rs"), "gone\n")?;
        fs::write(repo.join("notes.txt"), "before\n")?;
        let base = commit(&repo)?;
        fs::write(repo.join("changed.rs"), "after\n")?;
        fs::write(repo.join("added.rs"), "fresh\n")?;
        fs::remove_file(repo.join("deleted.rs"))?;
        fs::write(repo.join("notes.txt"), "after\n")?;
        let tip = commit(&repo)?;
        // The texts come from the commits, not from the working tree.
        fs::write(repo.join("changed.rs"), "uncommitted\n")?;
        let change = read_unit_change(&repo, &base, &tip)?;
        assert_eq!(change.diff.len(), 4);
        assert_eq!(
            texts(&change.old),
            [("changed.rs", "before\n"), ("deleted.rs", "gone\n")]
        );
        assert_eq!(texts(&change.new), [("added.rs", "fresh\n"), ("changed.rs", "after\n")]);
        Ok(())
    }

    #[test]
    fn renamed_rust_file_is_old_under_the_old_name_and_new_under_the_new_one() -> Outcome {
        let repo = repository("rename")?;
        fs::write(repo.join("before.rs"), "same\n")?;
        let base = commit(&repo)?;
        fs::rename(repo.join("before.rs"), repo.join("after.rs"))?;
        let change = read_unit_change(&repo, &base, &commit(&repo)?)?;
        assert_eq!(texts(&change.old), [("before.rs", "same\n")]);
        assert_eq!(texts(&change.new), [("after.rs", "same\n")]);
        Ok(())
    }
}
