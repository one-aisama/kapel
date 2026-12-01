//! The real diff of a unit, read from git (R-052, R-054).

use std::error::Error;
use std::fmt;
use std::io;
use std::path::Path;
use std::process::Command;

use kapel_code::diff::{DiffError, FileDiff, parse_diff};

/// Why the diff could not be read; a failing git is never an empty diff.
#[derive(Debug)]
pub enum UnitDiffError {
    BadRevision(String),
    Io(io::Error),
    Git { args: String, stderr: String },
    Diff(DiffError),
}

impl fmt::Display for UnitDiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadRevision(revision) => write!(f, "bad revision {revision:?}"),
            Self::Io(error) => write!(f, "cannot run git: {error}"),
            Self::Git { args, stderr } => write!(f, "git {args} failed: {stderr}"),
            Self::Diff(error) => error.fmt(f),
        }
    }
}

impl Error for UnitDiffError {}

/// The fork commit of `base` (the main branch commit) and `tip` (the unit commit), and the diff
/// from it to `tip`, so later commits of the main branch are no part of it.
pub fn read_unit_diff(repo: &Path, base: &str, tip: &str) -> Result<(String, Vec<FileDiff>), UnitDiffError> {
    for revision in [base, tip] {
        if revision.is_empty() || revision.starts_with('-') {
            return Err(UnitDiffError::BadRevision(revision.to_string()));
        }
    }
    let fork = git(repo, &["merge-base", base, tip])?;
    let fork = fork.trim();
    let text = git(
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
    let diff = parse_diff(&text).map_err(UnitDiffError::Diff)?;
    Ok((fork.to_string(), diff))
}

/// The output of one git run in `repo`, without a shell.
fn git(repo: &Path, args: &[&str]) -> Result<String, UnitDiffError> {
    let output = Command::new("git").arg("-C").arg(repo).args(args).output();
    let output = output.map_err(UnitDiffError::Io)?;
    if !output.status.success() {
        return Err(UnitDiffError::Git {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use std::fs;

    type Outcome = Result<(), Box<dyn Error>>;

    fn repository(name: &str) -> Result<TestDir, Box<dyn Error>> {
        let repo = TestDir::new("unitdiff", name)?;
        git(&repo, &["init", "-q"])?;
        git(&repo, &["config", "core.autocrlf", "false"])?;
        Ok(repo)
    }

    /// Commits the whole tree and returns the commit hash.
    fn commit(repo: &Path) -> Result<String, UnitDiffError> {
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
}
