//! Merge run: the merge of the unit branch in a merge folder at main's tip (R-041, R-076, R-077).

use crate::freshtree::CheckedTree;
use crate::mergeadmit::{MergeAdmitError, admit_checked};
use kapel_core::core::Core;
use kapel_merge::mapqueue::FreshTree;
use kapel_merge::queue::{Admitted, Check, Queue};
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
    /// The map check or the queue refused the merge, or the refusal could not be recorded.
    Admit(MergeAdmitError),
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
            Self::Admit(error) => write!(f, "admission failed: {error:?}"),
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

/// The tree behind the map check; without a code map both of its texts are empty.
pub struct MapTree(Option<CheckedTree>);

impl MapTree {
    /// Reads the tree at `root` now, so that nothing written later can freshen a stale map.
    pub fn read(root: &Path, code_map: Option<&Path>) -> Result<MapTree, MergeRunError> {
        let read = |map| CheckedTree::read(root, map);
        let tree = code_map.map(read).transpose().map_err(MergeRunError::Io)?;
        Ok(MapTree(tree))
    }
}

impl FreshTree for MapTree {
    fn committed_map(&self) -> String {
        self.0.as_ref().map(FreshTree::committed_map).unwrap_or_default()
    }

    fn rebuild_map(&self) -> Result<String, Vec<String>> {
        let none = || Ok(String::new());
        self.0.as_ref().map_or_else(none, FreshTree::rebuild_map)
    }
}

/// Admits the green merge `new` of the checked stack and moves the main branch to it. The queue
/// changes only after both succeed; its head is then `new`.
pub fn admit_and_move(
    core: &mut Core,
    queue: &mut Queue,
    check: &Check,
    tree: &MapTree,
    repo: &Path,
    main_branch: &str,
    new: &str,
) -> Result<Admitted, MergeRunError> {
    let mut next = queue.clone();
    let admitted = admit_checked(core, &mut next, check, true, tree).map_err(MergeRunError::Admit)?;
    move_main(repo, main_branch, &check.base, new)?;
    next.head = new.to_string();
    *queue = next;
    Ok(admitted)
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
    use kapel_merge::mapqueue::MapAdmitError;
    use kapel_merge::queue::Entry;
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

    type Merge = (TestDir, TestDir, Core, Queue, Check, String);

    /// A forked repository with unit U-1 queued and merged in a merge folder.
    fn merged(name: &str) -> Result<Merge, Box<dyn Error>> {
        let (repo, main) = forked(name, "unit.rs")?;
        let holder = TestDir::new("mergerun", name)?;
        let Prepared::Merged { old, new } = prepare_merge(&repo, &holder.join("tree"), "main", "U-1")? else {
            return Err("expected a merge".into());
        };
        let change = git(&repo, &["rev-parse", "unit/U-1"])?;
        let mut queue = Queue::new(&main);
        let (unit, stack) = ("U-1".to_string(), vec![change.clone()]);
        queue.push(Entry { unit, change }).map_err(|e| format!("{e:?}"))?;
        let core = Core::open(&holder.join("journal.jsonl"))?;
        Ok((repo, holder, core, queue, Check { base: old, stack }, new))
    }

    #[test]
    fn green_merge_moves_main_to_the_merge_and_drains_the_queue() -> Outcome {
        let (repo, holder, mut core, mut queue, check, new) = merged("admit-green")?;
        let tree = MapTree::read(&holder.join("tree"), None)?;
        let admitted = admit_and_move(&mut core, &mut queue, &check, &tree, &repo, "main", &new)?;
        assert_eq!(admitted.merged.len(), 1);
        assert_eq!(git(&repo, &["rev-parse", "main"])?, new);
        assert_eq!((queue.head, queue.entries.len()), (new, 0));
        Ok(())
    }

    #[test]
    fn stale_code_map_is_refused_with_main_and_queue_unchanged() -> Outcome {
        let (repo, holder, mut core, mut queue, check, new) = merged("admit-stale")?;
        let before = queue.clone();
        let tree = MapTree::read(&holder.join("tree"), Some(Path::new("lib.rs")))?;
        let refused = admit_and_move(&mut core, &mut queue, &check, &tree, &repo, "main", &new);
        assert!(matches!(
            refused,
            Err(MergeRunError::Admit(MergeAdmitError::Refused(MapAdmitError::Map(_))))
        ));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, check.base);
        assert_eq!(queue, before);
        Ok(())
    }

    #[test]
    fn main_moved_meanwhile_keeps_the_queue() -> Outcome {
        let (repo, holder, mut core, mut queue, check, new) = merged("admit-moved")?;
        let before = queue.clone();
        let tree = MapTree::read(&holder.join("tree"), None)?;
        fs::write(repo.join("other"), "other\n")?;
        let tip = commit(&repo)?;
        let moved = admit_and_move(&mut core, &mut queue, &check, &tree, &repo, "main", &new);
        assert!(matches!(moved, Err(MergeRunError::MainMoved)));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, tip);
        assert_eq!(queue, before);
        Ok(())
    }
}
