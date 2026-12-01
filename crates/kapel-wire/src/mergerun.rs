//! Merge run: the merge of the unit branch in a merge folder at main's tip (R-041, R-076, R-077).

use std::error::Error;
use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::path::{self, Path, PathBuf};
use std::process::Command;

/// Switches hooks off: no hook can be found under a path that is not a folder.
const NO_HOOKS: &str = "core.hooksPath=/dev/null";

/// How the merge of a unit ended; `old` is the main branch commit the merge started from.
#[derive(Debug)]
pub enum Prepared {
    Merged { old: String, new: String },
    Conflict { old: String },
}

/// Why there is no merge result; a failing git is never a conflict by itself.
#[derive(Debug)]
pub enum MergeRunError {
    BadName(String),
    FolderExists,
    /// A checkout of the main branch holds changes or files that the move would run over.
    DirtyMain,
    /// The main branch could not be moved from the commit the check ran on.
    MainMoved,
    Io(io::Error),
    Git {
        args: String,
        stderr: String,
    },
}

impl fmt::Display for MergeRunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadName(name) => write!(f, "bad name {name:?}"),
            Self::FolderExists => write!(f, "the merge folder already exists"),
            Self::DirtyMain => write!(f, "the checkout of the main branch is not clean"),
            Self::MainMoved => write!(f, "the main branch is not where the check ran"),
            Self::Io(error) => write!(f, "cannot run git: {error}"),
            Self::Git { args, stderr } => write!(f, "git {args} failed: {stderr}"),
        }
    }
}

impl Error for MergeRunError {}

/// Merges the branch of `unit` into the tip of `main_branch` in a new detached worktree at
/// `merge_folder`, which agents must not be able to write. The main branch is never moved.
/// The folder stays after any outcome that got as far as making it.
pub fn prepare_merge(
    repo: &Path,
    merge_folder: &Path,
    main_branch: &str,
    unit: &str,
) -> Result<Prepared, MergeRunError> {
    for name in [main_branch, unit] {
        if name.is_empty() || name.starts_with('-') {
            return Err(MergeRunError::BadName(name.to_string()));
        }
    }
    // Git would read a relative folder from `repo`, not from where this program checks it.
    let folder = path::absolute(merge_folder).map_err(MergeRunError::Io)?;
    if folder.symlink_metadata().is_ok() {
        return Err(MergeRunError::FolderExists);
    }
    let main_tip = format!("refs/heads/{main_branch}^{{commit}}");
    let old = git(repo, &["rev-parse", "--verify", &main_tip])?;
    let mut add: Vec<&OsStr> = ["-c", NO_HOOKS, "worktree", "add", "-q", "--detach"]
        .map(OsStr::new)
        .to_vec();
    add.extend([folder.as_os_str(), OsStr::new(&old)]);
    git(repo, &add)?;
    let message = format!("Merge {unit}");
    let branch = format!("refs/heads/unit/{unit}");
    let mut merge = vec!["-c", "user.name=Kapel", "-c", "user.email=kapel@localhost"];
    merge.extend(["-c", "commit.gpgsign=false", "-c", NO_HOOKS]);
    merge.extend(["merge", "-q", "--no-ff", "-m", &message, &branch]);
    if let Err(error) = git(&folder, &merge) {
        if git(&folder, &["ls-files", "-u"])?.is_empty() {
            return Err(error);
        }
        return Ok(Prepared::Conflict { old });
    }
    let new = git(&folder, &["rev-parse", "HEAD"])?;
    Ok(Prepared::Merged { old, new })
}

/// Moves `main_branch` from `old` to `new` only if it still is at `old`. A worktree that has the
/// branch checked out must be clean, and follows the move; otherwise the branch stays at `old`.
pub fn move_main(repo: &Path, main_branch: &str, old: &str, new: &str) -> Result<(), MergeRunError> {
    let main_ref = format!("refs/heads/{main_branch}");
    let checkout = checkout_of(repo, &main_ref)?;
    if let Some(folder) = &checkout {
        let status = ["status", "--porcelain", "--untracked-files=no"];
        if !git(folder, &status)?.is_empty() {
            return Err(MergeRunError::DirtyMain);
        }
    }
    let forward = ["-c", NO_HOOKS, "update-ref", &main_ref, new, old];
    git(repo, &forward).map_err(|error| match error {
        MergeRunError::Git { .. } => MergeRunError::MainMoved,
        other => other,
    })?;
    if let Some(folder) = &checkout {
        let follow = ["-c", NO_HOOKS, "read-tree", "-m", "-u", old, new];
        if git(folder, &follow).is_err() {
            git(repo, &["-c", NO_HOOKS, "update-ref", &main_ref, old, new])?;
            return Err(MergeRunError::DirtyMain);
        }
    }
    Ok(())
}

/// The worktree of `repo` that has `full_ref` checked out, if one has.
fn checkout_of(repo: &Path, full_ref: &str) -> Result<Option<PathBuf>, MergeRunError> {
    let list = git(repo, &["worktree", "list", "--porcelain"])?;
    let wanted = format!("branch {full_ref}");
    let mut folder = None;
    for line in list.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            folder = Some(PathBuf::from(path));
        } else if line == wanted {
            return Ok(folder);
        }
    }
    Ok(None)
}

/// Removes the merge folder with whatever the merge or a check left in it.
pub fn remove_merge_folder(repo: &Path, merge_folder: &Path) -> Result<(), MergeRunError> {
    let folder = path::absolute(merge_folder).map_err(MergeRunError::Io)?;
    let mut remove: Vec<&OsStr> = ["worktree", "remove", "--force"].map(OsStr::new).to_vec();
    remove.push(folder.as_os_str());
    git(repo, &remove).map(drop)
}

/// The trimmed output of one git run in `dir`, without a shell.
fn git<S: AsRef<OsStr>>(dir: &Path, args: &[S]) -> Result<String, MergeRunError> {
    let output = Command::new("git").arg("-C").arg(dir).args(args).output();
    let output = output.map_err(MergeRunError::Io)?;
    if !output.status.success() {
        let args: Vec<_> = args.iter().map(|arg| arg.as_ref().to_string_lossy()).collect();
        return Err(MergeRunError::Git {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::unitdiff::tests::{commit, repository};
    use std::fs;

    type Outcome = Result<(), Box<dyn Error>>;

    /// A repository on `main` whose branch `unit/U-1` adds `unit_file`, while `main` adds `shared`.
    fn forked(name: &str, unit_file: &str) -> Result<(TestDir, String), Box<dyn Error>> {
        let repo = repository(name)?;
        git(&repo, &["symbolic-ref", "HEAD", "refs/heads/main"])?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        commit(&repo)?;
        git(&repo, &["checkout", "-q", "-b", "unit/U-1"])?;
        fs::write(repo.join(unit_file), "unit\n")?;
        commit(&repo)?;
        git(&repo, &["checkout", "-q", "main"])?;
        fs::write(repo.join("shared"), "main\n")?;
        let main = commit(&repo)?;
        Ok((repo, main))
    }

    #[test]
    fn clean_merge_has_two_parents_and_main_stays() -> Outcome {
        let (repo, main) = forked("merge-clean", "unit.rs")?;
        let holder = TestDir::new("mergerun", "clean")?;
        let folder = holder.join("tree");
        let Prepared::Merged { old, new } = prepare_merge(&repo, &folder, "main", "U-1")? else {
            return Err("expected a merge".into());
        };
        assert_eq!(old, main);
        let unit = git(&repo, &["rev-parse", "unit/U-1"])?;
        let commit_line = git(&repo, &["show", "-s", "--format=%P|%s", &new])?;
        assert_eq!(commit_line, format!("{main} {unit}|Merge U-1"));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
        Ok(())
    }

    #[test]
    fn conflicting_change_is_a_conflict_and_remove_leaves_no_worktree() -> Outcome {
        let (repo, main) = forked("merge-conflict", "shared")?;
        let holder = TestDir::new("mergerun", "conflict")?;
        let folder = holder.join("tree");
        let outcome = prepare_merge(&repo, &folder, "main", "U-1")?;
        assert!(matches!(outcome, Prepared::Conflict { old } if old == main));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
        remove_merge_folder(&repo, &folder)?;
        assert!(!folder.exists());
        let list = git(&repo, &["worktree", "list", "--porcelain"])?;
        assert_eq!(list.matches("worktree ").count(), 1);
        Ok(())
    }

    #[test]
    fn unknown_unit_is_a_git_error_and_bad_input_is_refused() -> Outcome {
        let (repo, _) = forked("merge-refused", "unit.rs")?;
        let holder = TestDir::new("mergerun", "refused")?;
        let folder = holder.join("tree");
        let unknown = prepare_merge(&repo, &folder, "main", "U-2");
        assert!(matches!(unknown, Err(MergeRunError::Git { .. })));
        for (main, unit) in [("", "U-1"), ("--all", "U-1"), ("main", ""), ("main", "-p")] {
            let refused = prepare_merge(&repo, &folder, main, unit);
            assert!(matches!(refused, Err(MergeRunError::BadName(_))));
        }
        let taken = prepare_merge(&repo, &holder, "main", "U-1");
        assert!(matches!(taken, Err(MergeRunError::FolderExists)));
        Ok(())
    }

    #[test]
    fn main_moves_and_its_clean_checkout_follows() -> Outcome {
        let (repo, _) = forked("move-checked-out", "unit.rs")?;
        let holder = TestDir::new("mergerun", "move-checked-out")?;
        let Prepared::Merged { old, new } = prepare_merge(&repo, &holder.join("tree"), "main", "U-1")? else {
            return Err("expected a merge".into());
        };
        move_main(&repo, "main", &old, &new)?;
        assert_eq!(git(&repo, &["rev-parse", "main"])?, new);
        assert_eq!(fs::read_to_string(repo.join("unit.rs"))?, "unit\n");
        assert_eq!(git(&repo, &["status", "--porcelain"])?, "");
        Ok(())
    }

    #[test]
    fn main_that_is_not_checked_out_moves() -> Outcome {
        let (repo, old) = forked("move-detached", "unit.rs")?;
        git(&repo, &["checkout", "-q", "unit/U-1"])?;
        let new = git(&repo, &["rev-parse", "unit/U-1"])?;
        move_main(&repo, "main", &old, &new)?;
        assert_eq!(git(&repo, &["rev-parse", "main"])?, new);
        assert_eq!(git(&repo, &["status", "--porcelain"])?, "");
        Ok(())
    }

    #[test]
    fn stale_old_commit_leaves_main_where_it_is() -> Outcome {
        let (repo, main) = forked("move-stale", "unit.rs")?;
        let stale = git(&repo, &["rev-parse", "main~1"])?;
        let new = git(&repo, &["rev-parse", "unit/U-1"])?;
        let moved = move_main(&repo, "main", &stale, &new);
        assert!(matches!(moved, Err(MergeRunError::MainMoved)));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
        assert_eq!(git(&repo, &["status", "--porcelain"])?, "");
        Ok(())
    }

    #[test]
    fn uncommitted_change_in_the_checkout_keeps_main() -> Outcome {
        let (repo, main) = forked("move-dirty", "unit.rs")?;
        let new = git(&repo, &["rev-parse", "unit/U-1"])?;
        fs::write(repo.join("lib.rs"), "edited\n")?;
        let moved = move_main(&repo, "main", &main, &new);
        assert!(matches!(moved, Err(MergeRunError::DirtyMain)));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
        assert_eq!(fs::read_to_string(repo.join("lib.rs"))?, "edited\n");
        Ok(())
    }

    #[test]
    fn untracked_file_in_the_way_moves_main_back_and_is_kept() -> Outcome {
        let (repo, main) = forked("move-untracked", "unit.rs")?;
        let new = git(&repo, &["rev-parse", "unit/U-1"])?;
        fs::write(repo.join("unit.rs"), "mine\n")?;
        let moved = move_main(&repo, "main", &main, &new);
        assert!(matches!(moved, Err(MergeRunError::DirtyMain)));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
        assert_eq!(fs::read_to_string(repo.join("unit.rs"))?, "mine\n");
        assert!(repo.join("shared").exists());
        Ok(())
    }
}
