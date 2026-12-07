//! Merge run: the merge of the unit branch in a merge folder at main's tip (R-041, R-076, R-077).

use crate::base::draft_in;
use crate::freshtree::CheckedTree;
use crate::mergeadmit::{MergeAdmitError, admit_checked};
use kapel_code::mapfs::{MapState, rebuild_map};
use kapel_core::core::Core;
use kapel_gate::steps::Gate;
use kapel_merge::mapqueue::{FreshTree, MapAdmitError};
use kapel_merge::queue::{Admitted, Check, Failed, Queue};
use kapel_model::{Role, RunOutcome};
use serde_json::json;
use std::collections::HashSet;
use std::error::Error;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{self, Path, PathBuf};
use std::process::Command;

/// Switches hooks off: no hook can be found under a path that is not a folder.
const NO_HOOKS: &str = "core.hooksPath=/dev/null";

/// Keeps files in the merge folder byte for byte as committed, whatever the user's git config says;
/// committed `.gitattributes` stay in force.
const BYTE_EXACT: [&str; 4] = ["-c", "core.autocrlf=false", "-c", "core.eol=lf"];

/// How the merge of a unit ended; `old` is the commit the merge started from.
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
    /// The unit branch, or what was merged of it, is not the change held in the queue.
    ChangeMoved,
    /// A checkout of the main branch holds changes or files that the move would run over.
    /// Holds those files, relative to the checkout.
    DirtyMain(Vec<String>),
    /// The main branch could not be moved from the commit the check ran on.
    MainMoved,
    /// The map check or the queue refused the merge, or the refusal could not be recorded.
    Admit(MergeAdmitError),
    /// The journal is faulted (R-118): main does not move while it cannot record the move.
    JournalFault(String),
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
            Self::ChangeMoved => write!(f, "the unit branch is not at the queued change"),
            Self::DirtyMain(files) => {
                let named: Vec<&str> = files.iter().take(10).map(String::as_str).collect();
                write!(f, "the checkout of the main branch is not clean: {}", named.join(", "))?;
                match files.len() - named.len() {
                    0 => Ok(()),
                    more => write!(f, " and {more} more"),
                }
            }
            Self::MainMoved => write!(f, "the main branch is not where the check ran"),
            Self::Admit(error) => write!(f, "admission failed: {error:?}"),
            Self::JournalFault(fault) => write!(f, "the journal is faulted: {fault}"),
            Self::Io(error) => write!(f, "cannot run git: {error}"),
            Self::Git { args, stderr } => write!(f, "git {args} failed: {stderr}"),
        }
    }
}

impl Error for MergeRunError {}

/// Refuses a name that is empty or that git would read as an option.
fn refuse_bad_names(names: &[&str]) -> Result<(), MergeRunError> {
    let bad = |name: &&&str| name.is_empty() || name.starts_with('-');
    let refuse = |name: &&str| Err(MergeRunError::BadName(name.to_string()));
    names.iter().find(bad).map_or(Ok(()), refuse)
}

/// Merges the branch of `unit` into `base`, or without one into the tip of `main_branch`, in a new
/// detached worktree at `merge_folder`, which agents must not be able to write. The main branch is never moved.
/// The folder stays after any outcome that got as far as making it. A configured `code_map` is rebuilt
/// into the merge commit (R-076, R-092), so a merge with only that file unmerged is no conflict.
pub fn prepare_merge(
    repo: &Path,
    merge_folder: &Path,
    main_branch: &str,
    unit: &str,
    code_map: Option<&Path>,
    base: Option<&str>,
) -> Result<Prepared, MergeRunError> {
    refuse_bad_names(&[main_branch, unit, base.unwrap_or(main_branch)])?;
    // Git would read a relative folder from `repo`, not from where this program checks it.
    let folder = path::absolute(merge_folder).map_err(MergeRunError::Io)?;
    if folder.symlink_metadata().is_ok() {
        return Err(MergeRunError::FolderExists);
    }
    let main_tip = || format!("refs/heads/{main_branch}");
    let start = format!("{}^{{commit}}", base.map_or_else(main_tip, str::to_owned));
    let old = git(repo, &["rev-parse", "--verify", &start])?;
    let mut add: Vec<&OsStr> = BYTE_EXACT.map(OsStr::new).to_vec();
    add.extend(["-c", NO_HOOKS, "worktree", "add", "-q", "--detach"].map(OsStr::new));
    add.extend([folder.as_os_str(), OsStr::new(&old)]);
    git(repo, &add)?;
    let message = format!("Merge {unit}");
    let branch = format!("refs/heads/unit/{unit}");
    let mut merge = as_kapel();
    merge.extend(["merge", "-q", "--no-ff", "-m", &message, &branch]);
    let mut conflicted = false;
    if let Err(error) = git(&folder, &merge) {
        let unmerged = git(&folder, &["ls-files", "-u"])?;
        if unmerged.is_empty() {
            return Err(error);
        }
        let is_map = |line: &str| {
            let path = line.split_once('\t').map(|(_, path)| Path::new(path));
            path.is_some() && path == code_map
        };
        if !unmerged.lines().all(is_map) {
            return Ok(Prepared::Conflict { old });
        }
        conflicted = true;
    }
    if let Some(map) = code_map {
        commit_map(&folder, map, &message, conflicted)?;
    }
    let new = git(&folder, &["rev-parse", "HEAD"])?;
    Ok(Prepared::Merged { old, new })
}

/// The git settings of every commit that Kapel makes in a merge folder.
fn as_kapel() -> Vec<&'static str> {
    let mut settings = BYTE_EXACT.to_vec();
    settings.extend(["-c", "user.name=Kapel", "-c", "user.email=kapel@localhost"]);
    settings.extend(["-c", "commit.gpgsign=false", "-c", NO_HOOKS]);
    settings
}

/// Rebuilds the code map in the merge `folder` and puts it into the merge commit: a `conflicted`
/// merge is committed, a clean one amended. A module without a header leaves the map as it was
/// (on a conflict, as on main), for the admission to refuse.
fn commit_map(folder: &Path, map: &Path, message: &str, conflicted: bool) -> Result<(), MergeRunError> {
    let at = folder.join(map);
    // The unit's tree is not trusted: nothing is written through a linked folder.
    let linked = |dir: &Path| folder.join(dir).is_symlink();
    let mut rebuilt = false;
    if !map.ancestors().skip(1).any(linked) {
        if let Some(parent) = at.parent() {
            fs::create_dir_all(parent).map_err(MergeRunError::Io)?;
        }
        rebuilt = rebuild_map(folder, &at).map_err(MergeRunError::Io)? == MapState::Fresh;
    }
    if !rebuilt && !conflicted {
        return Ok(());
    }
    let mut take: Vec<&OsStr> = as_kapel().into_iter().map(OsStr::new).collect();
    let how: &[&str] = if rebuilt {
        &["add", "-f"]
    } else {
        &["checkout", "-q", "HEAD"]
    };
    take.extend(how.iter().map(OsStr::new));
    take.extend([OsStr::new("--"), map.as_os_str()]);
    git(folder, &take)?;
    let mut commit = as_kapel();
    commit.extend(["commit", "-q", "-m", message]);
    if !conflicted {
        commit.push("--amend");
    }
    git(folder, &commit).map(drop)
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
/// changes only after both succeed; its head is then `new`. With the journal faulted nothing
/// moves; `main_move_started` is journaled before the move, `main_move_failed` after a failed one (R-118).
#[allow(
    clippy::too_many_arguments,
    reason = "the plan fixes the project as one more argument after core"
)]
pub fn admit_and_move(
    core: &mut Core,
    project: &str,
    queue: &mut Queue,
    check: &Check,
    tree: &MapTree,
    repo: &Path,
    main_branch: &str,
    new: &str,
) -> Result<Admitted, MergeRunError> {
    if let Some(fault) = core.journal_fault() {
        return Err(MergeRunError::JournalFault(fault.to_string()));
    }
    let mut next = queue.clone();
    let admitted = admit_checked(core, project, &mut next, check, true, tree).map_err(MergeRunError::Admit)?;
    let units: Vec<&str> = admitted.merged.iter().map(|entry| entry.unit.as_str()).collect();
    let mut started = draft_in(
        project,
        "main_move_started",
        Role::Program,
        None,
        json!({"units": units, "old": check.base, "new": new}),
    );
    started.commit = Some(new.to_string());
    core.record(started)
        .map_err(|error| MergeRunError::JournalFault(error.to_string()))?;
    if let Err(error) = move_main(repo, main_branch, &check.base, new) {
        let data = json!({"old": check.base, "new": new, "reason": error.to_string()});
        // A failed write sets the fault; the move error is the one to return.
        drop(core.record(draft_in(project, "main_move_failed", Role::Program, None, data)));
        return Err(error);
    }
    next.head = new.to_string();
    *queue = next;
    Ok(admitted)
}

/// Moves `main_branch` from `old` to `new` only if it still is at `old`. A worktree that has the
/// branch checked out must be clean, and follows the move; otherwise the branch stays at `old`.
fn move_main(repo: &Path, main_branch: &str, old: &str, new: &str) -> Result<(), MergeRunError> {
    refuse_bad_names(&[main_branch, old, new])?;
    let main_ref = format!("refs/heads/{main_branch}");
    let checkout = checkout_of(repo, &main_ref)?;
    if let Some(folder) = &checkout {
        let edited = tracked_changes(folder)?;
        if !edited.is_empty() {
            return Err(MergeRunError::DirtyMain(edited));
        }
    }
    let forward = ["-c", NO_HOOKS, "update-ref", &main_ref, new, old];
    if let Err(error) = git(repo, &forward) {
        // Git also refuses for other reasons, such as a leftover lock file: then main is at `old`.
        return Err(match git(repo, &["rev-parse", "--verify", &main_ref]) {
            Ok(tip) if tip == old => error,
            Ok(_) | Err(MergeRunError::Git { .. }) => MergeRunError::MainMoved,
            Err(other) => other,
        });
    }
    if let Some(folder) = &checkout {
        if let Err(error) = follow_move(folder, old, new) {
            git(repo, &["-c", NO_HOOKS, "update-ref", &main_ref, old, new])?;
            let in_the_way = in_the_way(folder, old, new)?;
            return Err(match in_the_way.is_empty() {
                true => error,
                false => MergeRunError::DirtyMain(in_the_way),
            });
        }
    }
    Ok(())
}

/// Brings the index and the files of the checkout in `folder` from `old` to `new`.
fn follow_move(folder: &Path, old: &str, new: &str) -> Result<(), MergeRunError> {
    git(folder, &["-c", NO_HOOKS, "read-tree", "-m", "-u", old, new]).map(drop)
}

/// The untracked files of `folder` at the paths that differ between `old` and `new`.
fn in_the_way(folder: &Path, old: &str, new: &str) -> Result<Vec<String>, MergeRunError> {
    let changed = git(folder, &["diff", "--name-only", "--no-renames", "-z", old, new])?;
    let changed: Vec<&str> = changed.split('\0').filter(|path| !path.is_empty()).collect();
    let others = untracked(folder, &changed)?;
    let changed = changed.into_iter().filter(|path| others.contains(*path));
    Ok(changed.map(str::to_string).collect())
}

/// Finishes a recorded move of `main_branch` from `old` to `new` that stopped before its checkout
/// followed (R-118): the branch is at `new`, and the index and tracked files of the checkout are
/// still `old`, with nothing untracked in the way. Says whether it did; otherwise nothing changes.
pub fn finish_move(repo: &Path, main_branch: &str, old: &str, new: &str) -> Result<bool, MergeRunError> {
    refuse_bad_names(&[main_branch, old, new])?;
    let main_ref = format!("refs/heads/{main_branch}");
    if git(repo, &["rev-parse", "--verify", &main_ref])? != new {
        return Ok(false);
    }
    let Some(folder) = checkout_of(repo, &main_ref)? else {
        return Ok(false);
    };
    // An unmerged entry is listed here too, so the refresh below meets none.
    if !git(&folder, &["diff-index", "--cached", "--name-only", old, "--"])?.is_empty() {
        return Ok(false);
    }
    // A file that was only touched is not an edit.
    git(&folder, &["update-index", "-q", "--refresh"])?;
    if !git(&folder, &["diff-files", "--name-only"])?.is_empty() || !in_the_way(&folder, old, new)?.is_empty() {
        return Ok(false);
    }
    follow_move(&folder, old, new)?;
    Ok(true)
}

/// The tracked files that `git status` lists in `folder`. The second porcelain format starts no
/// line with a space, so the trimming of the output cannot shift a path.
fn tracked_changes(folder: &Path) -> Result<Vec<String>, MergeRunError> {
    let status = ["status", "--porcelain=v2", "-z", "--no-renames", "--untracked-files=no"];
    let list = git(folder, &status)?;
    let path = |entry: &str| {
        // An unmerged entry has two more fields before its path than a changed one.
        let fields = if entry.starts_with('u') { 11 } else { 9 };
        entry.splitn(fields, ' ').last().map(str::to_string)
    };
    Ok(list
        .split('\0')
        // A header line, such as the stash count under `status.showStash`, names no file.
        .filter(|entry| !entry.is_empty() && !entry.starts_with('#'))
        .filter_map(path)
        .collect())
}

/// The untracked files of `folder` at `paths`, the ignored ones too: git does not write over either.
fn untracked(folder: &Path, paths: &[&str]) -> Result<HashSet<String>, MergeRunError> {
    // Without a pathspec git would list every file of the checkout.
    if paths.is_empty() {
        return Ok(HashSet::new());
    }
    let mut args = vec!["--literal-pathspecs", "ls-files", "--others", "-z", "--"];
    args.extend_from_slice(paths);
    let list = git(folder, &args)?;
    let files = list.split('\0').filter(|path| !path.is_empty());
    Ok(files.map(str::to_string).collect())
}

/// Whether the checkout of `main_branch` still stops a move that `files` stopped before.
pub fn still_stops_move(repo: &Path, main_branch: &str, files: &[String]) -> Result<bool, MergeRunError> {
    refuse_bad_names(&[main_branch])?;
    let Some(folder) = checkout_of(repo, &format!("refs/heads/{main_branch}"))? else {
        return Ok(false);
    };
    if !tracked_changes(&folder)?.is_empty() {
        return Ok(true);
    }
    let asked: Vec<&str> = files.iter().map(String::as_str).collect();
    let others = untracked(&folder, &asked)?;
    Ok(files.iter().any(|file| others.contains(file)))
}

/// What to merge: `change` is the unit commit held in the queue entry.
pub struct MergeJob {
    pub project: String,
    pub repo: PathBuf,
    pub merge_folder: PathBuf,
    pub main_branch: String,
    pub unit: String,
    pub change: String,
    pub code_map: Option<PathBuf>,
}

/// How a merge run ended.
#[derive(Debug)]
pub enum MergeOutcome {
    Admitted { admitted: Admitted, merge_commit: String },
    Failed(Failed),
    NoResult,
}

/// Runs the merge of `job`: merges in the merge folder, checks the result with `gate`, settles the
/// queue and the main branch, and removes the folder however the run ended. A folder that was there
/// before is refused and kept. Recording the `merged` and `merge_failed` events is the caller's.
pub fn run_merge(
    core: &mut Core,
    queue: &mut Queue,
    job: &MergeJob,
    gate: impl FnOnce(&Path) -> Gate,
) -> Result<MergeOutcome, MergeRunError> {
    let map = job.code_map.as_deref();
    let (repo, folder) = (&job.repo, &job.merge_folder);
    let prepared = prepare_merge(repo, folder, &job.main_branch, &job.unit, map, None);
    let outcome = match prepared {
        // Refused before any folder was made: what is at that path is not this run's.
        Err(error @ (MergeRunError::BadName(_) | MergeRunError::FolderExists)) => return Err(error),
        prepared => prepared.and_then(|prepared| check_merge(core, queue, job, prepared, gate)),
    };
    // A failed removal must not hide how the merge ended.
    remove_merge_folder(&job.repo, &job.merge_folder).ok();
    outcome
}

/// Settles the queue and the main branch for `prepared`, the merge of `job`: a clean merge by the
/// result of `gate` on the merged tree, a conflict as a failure.
fn check_merge(
    core: &mut Core,
    queue: &mut Queue,
    job: &MergeJob,
    prepared: Prepared,
    gate: impl FnOnce(&Path) -> Gate,
) -> Result<MergeOutcome, MergeRunError> {
    let branch = format!("refs/heads/unit/{}", job.unit);
    let tip = git(&job.repo, &["rev-parse", "--verify", &branch])?;
    if tip != job.change {
        return Err(MergeRunError::ChangeMoved);
    }
    let (old, merged) = match prepared {
        Prepared::Conflict { old } => (old, None),
        Prepared::Merged { old, new } => (old, Some(new)),
    };
    let stack = vec![job.change.clone()];
    let check = Check { base: old, stack };
    let Some(new) = merged else {
        return fail(queue, &check, &job.change);
    };
    // The branch may have moved between the merge and the look at it above.
    let second_parent = format!("{new}^2");
    if git(&job.repo, &["rev-parse", "--verify", &second_parent])? != job.change {
        return Err(MergeRunError::ChangeMoved);
    }
    // Read before the gate: nothing the gate writes can freshen a stale map.
    let tree = MapTree::read(&job.merge_folder, job.code_map.as_deref())?;
    match gate(&job.merge_folder).outcome() {
        RunOutcome::Red => fail(queue, &check, &job.change),
        RunOutcome::NoResult => Ok(MergeOutcome::NoResult),
        RunOutcome::Green => {
            let admitted = admit_and_move(
                core,
                &job.project,
                queue,
                &check,
                &tree,
                &job.repo,
                &job.main_branch,
                &new,
            )?;
            Ok(MergeOutcome::Admitted {
                admitted,
                merge_commit: new,
            })
        }
    }
}

/// Takes `change` out of the queue after a conflict or a red gate.
fn fail(queue: &mut Queue, check: &Check, change: &str) -> Result<MergeOutcome, MergeRunError> {
    let failed = queue.fail(check, change).map_err(|error| {
        let refused = MapAdmitError::Queue(error);
        MergeRunError::Admit(MergeAdmitError::Refused(refused))
    })?;
    Ok(MergeOutcome::Failed(failed))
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
    use crate::projectlife::leave_merge_queue;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use crate::unitdiff::tests::{commit, repository};
    use kapel_gate::steps::StepResult;
    use kapel_journal::Recorded;
    use kapel_merge::queue::Entry;
    use kapel_model::UnitStatus::{self, AtGate, InList, InMergeQueue, Running};
    use kapel_plan::MoveProof;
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
        let Prepared::Merged { old, new } = prepare_merge(&repo, &folder, "main", "U-1", None, None)? else {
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
    fn merge_folder_is_byte_exact_when_the_repository_wants_crlf() -> Outcome {
        let (repo, _) = forked("merge-bytes", "unit.rs")?;
        git(&repo, &["config", "core.autocrlf", "true"])?;
        let holder = TestDir::new("mergerun", "bytes")?;
        let folder = holder.join("tree");
        let outcome = prepare_merge(&repo, &folder, "main", "U-1", None, None)?;
        assert!(matches!(outcome, Prepared::Merged { .. }));
        // The checkout writes the first two files, the merge writes the last.
        for (file, bytes) in [("lib.rs", "start\n"), ("shared", "main\n"), ("unit.rs", "unit\n")] {
            assert_eq!(fs::read(folder.join(file))?, bytes.as_bytes(), "{file}");
        }
        assert_eq!(git(&repo, &["config", "--local", "core.autocrlf"])?, "true");
        Ok(())
    }

    #[test]
    fn conflicting_change_is_a_conflict_and_remove_leaves_no_worktree() -> Outcome {
        let (repo, main) = forked("merge-conflict", "shared")?;
        let holder = TestDir::new("mergerun", "conflict")?;
        let folder = holder.join("tree");
        let outcome = prepare_merge(&repo, &folder, "main", "U-1", None, None)?;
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
        let unknown = prepare_merge(&repo, &folder, "main", "U-2", None, None);
        assert!(matches!(unknown, Err(MergeRunError::Git { .. })));
        for (main, unit) in [("", "U-1"), ("--all", "U-1"), ("main", ""), ("main", "-p")] {
            let refused = prepare_merge(&repo, &folder, main, unit, None, None);
            assert!(matches!(refused, Err(MergeRunError::BadName(_))));
        }
        let taken = prepare_merge(&repo, &holder, "main", "U-1", None, None);
        assert!(matches!(taken, Err(MergeRunError::FolderExists)));
        Ok(())
    }

    #[test]
    fn main_moves_and_its_clean_checkout_follows() -> Outcome {
        let (repo, _) = forked("move-checked-out", "unit.rs")?;
        let holder = TestDir::new("mergerun", "move-checked-out")?;
        let Prepared::Merged { old, new } = prepare_merge(&repo, &holder.join("tree"), "main", "U-1", None, None)?
        else {
            return Err("expected a merge".into());
        };
        move_main(&repo, "main", &old, &new)?;
        assert_eq!(git(&repo, &["rev-parse", "main"])?, new);
        assert_eq!(fs::read_to_string(repo.join("unit.rs"))?, "unit\n");
        assert_eq!(git(&repo, &["status", "--porcelain"])?, "");
        Ok(())
    }

    #[test]
    fn half_done_move_is_finished() -> Outcome {
        let (repo, old) = forked("finish-half", "unit.rs")?;
        let new = git(&repo, &["rev-parse", "unit/U-1"])?;
        assert!(!finish_move(&repo, "main", &old, &new)?);
        assert!(!repo.join("unit.rs").exists());
        git(&repo, &["update-ref", "refs/heads/main", &new, &old])?;
        // Written again with the same bytes: only the file times differ from the index.
        fs::write(repo.join("lib.rs"), "start\n")?;
        assert!(finish_move(&repo, "main", &old, &new)?);
        assert_eq!(fs::read_to_string(repo.join("unit.rs"))?, "unit\n");
        assert_eq!(git(&repo, &["status", "--porcelain"])?, "");
        Ok(())
    }

    #[test]
    fn half_done_move_with_anything_else_in_the_checkout_changes_nothing() -> Outcome {
        for (name, file, staged) in [
            ("finish-edit", "lib.rs", false),
            ("finish-staged", "lib.rs", true),
            ("finish-untracked", "unit.rs", false),
        ] {
            let (repo, old) = forked(name, "unit.rs")?;
            let new = git(&repo, &["rev-parse", "unit/U-1"])?;
            git(&repo, &["update-ref", "refs/heads/main", &new, &old])?;
            fs::write(repo.join(file), "mine\n")?;
            if staged {
                git(&repo, &["add", file])?;
            }
            let before = git(&repo, &["status", "--porcelain"])?;
            assert!(!finish_move(&repo, "main", &old, &new)?, "{name}");
            assert_eq!(git(&repo, &["status", "--porcelain"])?, before, "{name}");
            assert_eq!(fs::read_to_string(repo.join(file))?, "mine\n", "{name}");
            assert!(repo.join("shared").exists(), "{name}");
        }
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
    fn bad_names_do_not_move_main() -> Outcome {
        let (repo, main) = forked("move-bad-names", "unit.rs")?;
        let new = git(&repo, &["rev-parse", "unit/U-1"])?;
        for bad in ["", "-d"] {
            for [branch, old, to] in [[bad, &main, &new], ["main", bad, &new], ["main", &main, bad]] {
                let refused = move_main(&repo, branch, old, to);
                assert!(matches!(refused, Err(MergeRunError::BadName(name)) if name == bad));
                assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
            }
        }
        Ok(())
    }

    #[test]
    fn leftover_lock_file_is_a_git_error() -> Outcome {
        let (repo, main) = forked("move-locked", "unit.rs")?;
        let new = git(&repo, &["rev-parse", "unit/U-1"])?;
        fs::write(repo.join(".git/refs/heads/main.lock"), "")?;
        let moved = move_main(&repo, "main", &main, &new);
        assert!(matches!(moved, Err(MergeRunError::Git { stderr, .. }) if stderr.contains("main.lock")));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
        Ok(())
    }

    #[test]
    fn uncommitted_change_in_the_checkout_keeps_main() -> Outcome {
        let (repo, main) = forked("move-dirty", "unit.rs")?;
        let new = git(&repo, &["rev-parse", "unit/U-1"])?;
        fs::write(repo.join("lib.rs"), "edited\n")?;
        let moved = move_main(&repo, "main", &main, &new);
        assert!(matches!(moved, Err(MergeRunError::DirtyMain(files)) if files == ["lib.rs"]));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
        assert_eq!(fs::read_to_string(repo.join("lib.rs"))?, "edited\n");
        let files = ["lib.rs".to_string()];
        assert!(still_stops_move(&repo, "main", &files)?);
        git(&repo, &["checkout", "-q", "lib.rs"])?;
        assert!(!still_stops_move(&repo, "main", &files)?);
        Ok(())
    }

    #[test]
    fn untracked_file_in_the_way_moves_main_back_and_is_kept() -> Outcome {
        let (repo, main) = forked("move-untracked", "unit.rs")?;
        let new = git(&repo, &["rev-parse", "unit/U-1"])?;
        fs::write(repo.join("unit.rs"), "mine\n")?;
        let Err(error @ MergeRunError::DirtyMain(_)) = move_main(&repo, "main", &main, &new) else {
            return Err("expected a dirty checkout".into());
        };
        assert!(error.to_string().ends_with("not clean: unit.rs"));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
        assert_eq!(fs::read_to_string(repo.join("unit.rs"))?, "mine\n");
        assert!(repo.join("shared").exists());
        let files = ["unit.rs".to_string()];
        assert!(still_stops_move(&repo, "main", &files)?);
        fs::remove_file(repo.join("unit.rs"))?;
        assert!(!still_stops_move(&repo, "main", &files)?);
        Ok(())
    }

    #[test]
    fn unstaged_change_and_staged_rename_are_all_named() -> Outcome {
        let (repo, main) = forked("move-renamed", "unit.rs")?;
        let new = git(&repo, &["rev-parse", "unit/U-1"])?;
        git(&repo, &["mv", "shared", "to share"])?;
        fs::write(repo.join("lib.rs"), "edited\n")?;
        let moved = move_main(&repo, "main", &main, &new);
        let named = ["lib.rs", "shared", "to share"];
        assert!(matches!(moved, Err(MergeRunError::DirtyMain(files)) if files == named));
        Ok(())
    }

    #[test]
    fn stash_header_of_the_status_is_not_a_file() -> Outcome {
        let (repo, main) = forked("move-stash", "unit.rs")?;
        let new = git(&repo, &["rev-parse", "unit/U-1"])?;
        git(&repo, &["config", "status.showStash", "true"])?;
        fs::write(repo.join("lib.rs"), "stashed\n")?;
        git(&repo, &["stash", "push", "-q"])?;
        assert!(!still_stops_move(&repo, "main", &[])?);
        fs::write(repo.join("lib.rs"), "edited\n")?;
        let moved = move_main(&repo, "main", &main, &new);
        assert!(matches!(moved, Err(MergeRunError::DirtyMain(files)) if files == ["lib.rs"]));
        Ok(())
    }

    #[test]
    fn dirty_checkout_error_names_ten_files_and_counts_the_rest() {
        let files = (1..=12).map(|number| format!("f{number}")).collect();
        let text = MergeRunError::DirtyMain(files).to_string();
        assert!(text.ends_with("not clean: f1, f2, f3, f4, f5, f6, f7, f8, f9, f10 and 2 more"));
    }

    type Run = (TestDir, TestDir, Core, Queue, MergeJob, String);

    /// A forked repository with unit U-1 queued, its merge job, and the tip of main.
    fn queued(name: &str, unit_file: &str) -> Result<Run, Box<dyn Error>> {
        let (repo, main) = forked(name, unit_file)?;
        let holder = TestDir::new("mergerun", name)?;
        let change = git(&repo, &["rev-parse", "unit/U-1"])?;
        let mut queue = Queue::new(&main);
        let (unit, held) = ("U-1".to_string(), change.clone());
        let entry = Entry { unit, change: held };
        queue.push(entry).map_err(|e| format!("{e:?}"))?;
        let core = Core::open(&holder.join("journal.jsonl"))?;
        let job = MergeJob {
            project: "demo".into(),
            repo: repo.to_path_buf(),
            merge_folder: holder.join("tree"),
            main_branch: "main".into(),
            unit: "U-1".into(),
            change,
            code_map: None,
        };
        Ok((repo, holder, core, queue, job, main))
    }

    type Merge = (TestDir, TestDir, Core, Queue, Check, String);

    /// A forked repository with unit U-1 queued and merged in a merge folder.
    fn merged(name: &str) -> Result<Merge, Box<dyn Error>> {
        let (repo, holder, core, queue, job, _) = queued(name, "unit.rs")?;
        let Prepared::Merged { old, new } = prepare_merge(&repo, &job.merge_folder, "main", "U-1", None, None)? else {
            return Err("expected a merge".into());
        };
        let stack = vec![job.change];
        Ok((repo, holder, core, queue, Check { base: old, stack }, new))
    }

    #[test]
    fn green_merge_moves_main_to_the_merge_and_drains_the_queue() -> Outcome {
        let (repo, holder, mut core, mut queue, check, new) = merged("admit-green")?;
        let tree = MapTree::read(&holder.join("tree"), None)?;
        let admitted = admit_and_move(&mut core, "demo", &mut queue, &check, &tree, &repo, "main", &new)?;
        assert_eq!(admitted.merged.len(), 1);
        assert_eq!(git(&repo, &["rev-parse", "main"])?, new);
        assert_eq!((queue.head, queue.entries.len()), (new, 0));
        Ok(())
    }

    #[test]
    fn green_merge_journals_the_start_before_main_moves() -> Outcome {
        let (repo, holder, mut core, mut queue, check, new) = merged("admit-journal")?;
        let tree = MapTree::read(&holder.join("tree"), None)?;
        admit_and_move(&mut core, "demo", &mut queue, &check, &tree, &repo, "main", &new)?;
        let events = core.events_after(0);
        let started = events
            .iter()
            .map(Recorded::event)
            .filter(|e| e.kind == "main_move_started");
        let started: Vec<_> = started.collect();
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].commit.as_deref(), Some(new.as_str()));
        assert_eq!(started[0].project, "demo");
        let data = json!({"units": ["U-1"], "old": check.base, "new": new});
        assert_eq!(started[0].data, Some(data));
        Ok(())
    }

    #[test]
    fn faulted_journal_keeps_main_and_the_queue() -> Outcome {
        let (repo, holder, mut core, mut queue, check, new) = merged("admit-faulted")?;
        let (before, tree) = (queue.clone(), MapTree::read(&holder.join("tree"), None)?);
        core.fail_journal_for_tests("disk full");
        let refused = admit_and_move(&mut core, "demo", &mut queue, &check, &tree, &repo, "main", &new);
        assert!(matches!(refused, Err(MergeRunError::JournalFault(why)) if why.contains("disk full")));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, check.base);
        assert_eq!(queue, before);
        Ok(())
    }

    #[test]
    fn stale_code_map_is_refused_with_main_and_queue_unchanged() -> Outcome {
        let (repo, holder, mut core, mut queue, check, new) = merged("admit-stale")?;
        let before = queue.clone();
        let tree = MapTree::read(&holder.join("tree"), Some(Path::new("lib.rs")))?;
        let refused = admit_and_move(&mut core, "demo", &mut queue, &check, &tree, &repo, "main", &new);
        assert!(matches!(
            refused,
            Err(MergeRunError::Admit(MergeAdmitError::Refused(MapAdmitError::Map(_))))
        ));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, check.base);
        assert_eq!(queue, before);
        Ok(())
    }

    #[test]
    fn a_unit_that_left_the_queue_moves_nothing_until_it_enters_again() -> Outcome {
        let (repo, holder, mut core, mut queue, check, new) = merged("admit-left")?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let enter = |core: &mut Core, path: &[UnitStatus]| {
            let mut moves = path.iter();
            moves.try_for_each(|&to| record_move_in(core, "demo", "U-1", to, Role::Program, &proof).map(drop))
        };
        enter(&mut core, &[InList, Running, AtGate, InMergeQueue]).map_err(|e| format!("{e:?}"))?;
        leave_merge_queue(&mut core, "demo", "U-1")?;
        let (before, recorded) = (queue.clone(), core.events_after(0).len());
        let tree = MapTree::read(&holder.join("tree"), None)?;
        let refused = admit_and_move(&mut core, "demo", &mut queue, &check, &tree, &repo, "main", &new);
        assert!(matches!(
            refused,
            Err(MergeRunError::Admit(MergeAdmitError::LeftQueue(unit))) if unit == "U-1"
        ));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, check.base);
        assert_eq!(queue, before);
        assert_eq!(core.events_after(0).len(), recorded);

        enter(&mut core, &[AtGate, InMergeQueue]).map_err(|e| format!("{e:?}"))?;
        let admitted = admit_and_move(&mut core, "demo", &mut queue, &check, &tree, &repo, "main", &new)?;
        assert_eq!(admitted.merged.len(), 1);
        assert_eq!(git(&repo, &["rev-parse", "main"])?, new);
        Ok(())
    }

    #[test]
    fn main_moved_meanwhile_keeps_the_queue() -> Outcome {
        let (repo, holder, mut core, mut queue, check, new) = merged("admit-moved")?;
        let before = queue.clone();
        let tree = MapTree::read(&holder.join("tree"), None)?;
        fs::write(repo.join("other"), "other\n")?;
        let tip = commit(&repo)?;
        let moved = admit_and_move(&mut core, "demo", &mut queue, &check, &tree, &repo, "main", &new);
        assert!(matches!(moved, Err(MergeRunError::MainMoved)));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, tip);
        assert_eq!(queue, before);
        Ok(())
    }

    fn gate(exit: Option<i32>) -> Gate {
        let name = "test".to_string();
        Gate {
            steps: vec![StepResult { name, exit }],
        }
    }

    #[test]
    fn green_run_sees_the_merge_moves_main_and_removes_the_folder() -> Outcome {
        let (repo, _holder, mut core, mut queue, job, _) = queued("run-green", "unit.rs")?;
        let ran = run_merge(&mut core, &mut queue, &job, |tree| {
            let both = tree.join("unit.rs").is_file() && tree.join("shared").is_file();
            gate(Some(i32::from(!both)))
        })?;
        let MergeOutcome::Admitted { admitted, merge_commit } = ran else {
            return Err(format!("not admitted: {ran:?}").into());
        };
        assert_eq!(admitted.merged.len(), 1);
        assert_eq!(git(&repo, &["rev-parse", "main"])?, merge_commit);
        assert_eq!((queue.head, queue.entries.len()), (merge_commit, 0));
        assert!(!job.merge_folder.exists());
        Ok(())
    }

    #[test]
    fn conflict_fails_the_unit_with_main_unchanged_and_no_folder() -> Outcome {
        let (repo, _holder, mut core, mut queue, job, main) = queued("run-conflict", "shared")?;
        let ran = run_merge(&mut core, &mut queue, &job, |_| gate(Some(0)))?;
        assert!(matches!(ran, MergeOutcome::Failed(failed) if failed.removed.unit == "U-1"));
        assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
        assert!(!job.merge_folder.exists());
        Ok(())
    }

    #[test]
    fn branch_not_at_the_change_keeps_queue_and_main_and_leaves_no_folder() -> Outcome {
        let (repo, _holder, mut core, mut queue, job, main) = queued("run-moved", "unit.rs")?;
        let before = queue.clone();
        git(&repo, &["branch", "-f", "unit/U-1", "main~1"])?;
        let ran = run_merge(&mut core, &mut queue, &job, |_| gate(Some(0)));
        assert!(matches!(ran, Err(MergeRunError::ChangeMoved)));
        assert_eq!(queue, before);
        assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
        assert!(!job.merge_folder.exists());
        Ok(())
    }

    #[test]
    fn existing_merge_folder_is_refused_and_kept() -> Outcome {
        let (_repo, _holder, mut core, mut queue, job, _) = queued("run-taken", "unit.rs")?;
        // A real worktree: removing it would succeed, so only the early return keeps it.
        prepare_merge(&job.repo, &job.merge_folder, &job.main_branch, &job.unit, None, None)?;
        let ran = run_merge(&mut core, &mut queue, &job, |_| gate(Some(0)));
        assert!(matches!(ran, Err(MergeRunError::FolderExists)));
        assert!(job.merge_folder.join("unit.rs").is_file());
        Ok(())
    }

    #[test]
    fn red_check_fails_the_unit_and_no_result_keeps_the_queue_with_main_unchanged() -> Outcome {
        for (name, exit, red) in [("check-red", Some(1), true), ("check-no-result", None, false)] {
            let (repo, _holder, mut core, mut queue, job, main) = queued(name, "unit.rs")?;
            let before = queue.clone();
            let prepared = prepare_merge(&job.repo, &job.merge_folder, &job.main_branch, &job.unit, None, None)?;
            let ran = check_merge(&mut core, &mut queue, &job, prepared, |_| gate(exit))?;
            if red {
                assert!(matches!(ran, MergeOutcome::Failed(failed) if failed.removed.unit == "U-1"));
                assert!(queue.entries.is_empty());
            } else {
                assert!(matches!(ran, MergeOutcome::NoResult));
                assert_eq!(queue, before);
            }
            assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
        }
        Ok(())
    }
}
