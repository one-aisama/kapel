//! The unit folder of an agent: a local clone on the unit branch (R-015, R-077).

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

/// The work files hold exactly the committed bytes, whatever the user's git config says.
const BYTE_EXACT: [&str; 4] = ["-c", "core.autocrlf=false", "-c", "core.eol=lf"];

/// The git setting of every unit folder that makes a plain `git push` to its origin fail (R-077):
/// no git transport serves this address, and fetching keeps the real one. This is a second layer
/// only: an agent can edit the config of its own clone; the sandbox and the session push guard
/// hold that case.
pub const NO_PUSH: &str = "remote.origin.pushurl=kapel-queue-only://push-refused";

/// The names that the Bash sandbox of the harness puts into the working folder of a session.
const PLACEHOLDERS: [&str; 12] = [
    ".bash_profile",
    ".bashrc",
    ".claude",
    ".gitconfig",
    ".gitmodules",
    ".idea",
    ".mcp.json",
    ".profile",
    ".ripgreprc",
    ".vscode",
    ".zprofile",
    ".zshrc",
];

/// Why the unit folder could not be made; a failing git is never ignored.
#[derive(Debug, thiserror::Error)]
pub enum CloneError {
    #[error("folder already exists")]
    FolderExists,
    #[error("bad unit name {0:?}")]
    BadUnit(String),
    #[error("bad base revision {0:?}")]
    BadBase(String),
    #[error("path is not Unicode: {0:?}")]
    NotUnicode(PathBuf),
    #[error("cannot run git: {0}")]
    Io(#[from] io::Error),
    #[error("git {args} failed: {stderr}")]
    Git { args: String, stderr: String },
}

/// Clones `repo` into the new `folder` and puts the clone on branch `unit/<unit>` at `base`.
/// Objects are copied, never hard-linked: writing in the clone must not change object files of `repo`.
/// When git fails, the new folder is removed again; one that existed before is never touched.
pub fn create_unit_folder(repo: &Path, folder: &Path, unit: &str, base: &str) -> Result<(), CloneError> {
    check_names(unit, base)?;
    if let Some(parent) = folder.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Made here, in one step: only a folder this run created may be removed.
    std::fs::create_dir(folder).map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => CloneError::FolderExists,
        _ => CloneError::Io(error),
    })?;
    let made = clone_and_checkout(repo, folder, unit, base);
    if made.is_err() {
        // A failed removal must not replace the git error.
        drop(std::fs::remove_dir_all(folder));
    }
    made
}

fn clone_and_checkout(repo: &Path, folder: &Path, unit: &str, base: &str) -> Result<(), CloneError> {
    let mut clone = Command::new("git");
    // After `clone`, `-c` also writes into the config of the clone: later git runs there keep it.
    clone.arg("clone").args(BYTE_EXACT).args(["-c", NO_PUSH]);
    clone.args(["-q", "--no-checkout", "--"]);
    let repo = std::path::absolute(repo)?;
    clone.arg(upload_address(&repo)?).arg(folder);
    run(clone.env(ALLOW_EXT.0, ALLOW_EXT.1))?;
    let mut origin = Command::new("git");
    origin.arg("-C").arg(folder).args(["remote", "set-url", "origin"]);
    run(origin.arg(&repo))?;
    let mut checkout = Command::new("git");
    checkout.arg("-C").arg(folder);
    checkout.args(["checkout", "-q", "-b", &format!("unit/{unit}"), base, "--"]);
    run(&mut checkout)?;
    let info = folder.join(".git").join("info");
    std::fs::create_dir_all(&info)?;
    std::fs::write(info.join("exclude"), placeholder_exclude(&repo, base)?)?;
    Ok(())
}

/// The text of the exclude file of a unit folder: one anchored line for each sandbox placeholder
/// that `base` of `repo` does not hold at its top, so git lists none of them as untracked.
pub fn placeholder_exclude(repo: &Path, base: &str) -> Result<String, CloneError> {
    if base.is_empty() || base.starts_with('-') {
        return Err(CloneError::BadBase(base.to_string()));
    }
    let mut list = Command::new("git");
    list.arg("-C").arg(repo).args(["ls-tree", "--name-only", base]);
    let held = run(&mut list)?;
    let absent = PLACEHOLDERS
        .iter()
        .filter(|name| !held.lines().any(|line| line == **name));
    Ok(absent.map(|name| format!("/{name}\n")).collect())
}

/// The ext transport is off by default, because its address is a command to run. It is allowed by
/// environment on the commands that take an `upload_address` only: never in a config, which would
/// open it to addresses that Kapel did not build.
const ALLOW_EXT: (&str, &str) = ("GIT_ALLOW_PROTOCOL", "ext");

/// The address of the repository at the absolute `path` for git's ext transport, which starts the
/// upload side directly. For a plain path git starts it through its shell, and that shell cannot
/// start under the write-restricted token of the Windows gate sandbox (R-133).
fn upload_address(path: &Path) -> Result<String, CloneError> {
    let text = path
        .to_str()
        .ok_or_else(|| CloneError::NotUnicode(path.to_path_buf()))?;
    // git splits the command at spaces; `% ` is a space inside a word and `%%` is a percent sign.
    let escaped = text.replace('%', "%%").replace(' ', "% ");
    Ok(format!("ext::git upload-pack {escaped}"))
}

/// Tells whether `name` is a safe unit id: ASCII letters, digits, `-`, `_` and `.`, not starting with `-` or `.`,
/// with no `..`, and not ending with `.` or `.lock` (git refuses such branch names).
pub fn is_unit_name(name: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let start = name.starts_with(['-', '.']);
    !name.is_empty()
        && !start
        && name.chars().all(allowed)
        && !name.contains("..")
        && !name.ends_with(['.'])
        && !name.ends_with(".lock")
}

fn check_names(unit: &str, base: &str) -> Result<(), CloneError> {
    if !is_unit_name(unit) {
        return Err(CloneError::BadUnit(unit.to_string()));
    }
    if base.is_empty() || base.starts_with('-') {
        return Err(CloneError::BadBase(base.to_string()));
    }
    Ok(())
}

/// What the unit folder hands in.
#[derive(Debug, PartialEq, Eq)]
pub enum HandInRead {
    /// The tip of the unit branch, now also in the main repository.
    Commit(String),
    NoCommit,
    Dirty,
    WrongBranch,
}

/// Reads what `folder` hands in (R-058, R-077): the tip of the unit branch, fetched into `repo`.
/// `Commit` also says that the files of `folder` are that commit, apart from ignored ones.
/// An agent can write `folder`, so its git config is untrusted: no git runs with it as its repository.
pub fn read_hand_in(repo: &Path, folder: &Path, unit: &str, base: &str) -> Result<HandInRead, CloneError> {
    let read = fetch_unit_tip(repo, folder, unit, base)?;
    match &read {
        HandInRead::Commit(tip) if !is_clean(repo, folder, tip)? => Ok(HandInRead::Dirty),
        _ => Ok(read),
    }
}

/// A scratch index file, removed on drop.
struct TempIndex(PathBuf);

impl Drop for TempIndex {
    fn drop(&mut self) {
        // The file may not exist when git failed before writing it.
        drop(std::fs::remove_file(&self.0));
    }
}

/// Compares the files of `folder` with `tip`, with the git directory and config of `repo`.
fn is_clean(repo: &Path, folder: &Path, tip: &str) -> Result<bool, CloneError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut ask = Command::new("git");
    ask.arg("-C").arg(repo).args(BYTE_EXACT);
    ask.args(["rev-parse", "--absolute-git-dir"]);
    let git_dir = PathBuf::from(run(&mut ask)?.trim_end_matches(['\r', '\n']));
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let index = TempIndex(git_dir.join(format!("kapel-index-{}-{number}", std::process::id())));
    // Absolute: git runs inside the folder, where a relative path would point elsewhere.
    let folder = std::path::absolute(folder)?;
    let on_folder = |args: &[&str]| {
        let mut git = Command::new("git");
        git.args(BYTE_EXACT);
        git.arg("--git-dir").arg(&git_dir).arg("--work-tree").arg(&folder);
        git.args(args).current_dir(&folder);
        git.env("GIT_INDEX_FILE", &index.0).env("GIT_NO_LAZY_FETCH", "1");
        git
    };
    run(&mut on_folder(&["read-tree", tip]))?;
    // A fresh index has no file times: the refresh compares the contents.
    run(&mut on_folder(&["update-index", "-q", "--refresh"]))?;
    // `diff-files --quiet` exits with 0 when nothing differs.
    if !is_yes(&mut on_folder(&["diff-files", "--quiet", "--ignore-submodules=all"]))? {
        return Ok(false);
    }
    let others = run(&mut on_folder(&["ls-files", "--others", "--exclude-standard"]))?;
    Ok(others.is_empty())
}

fn fetch_unit_tip(repo: &Path, folder: &Path, unit: &str, base: &str) -> Result<HandInRead, CloneError> {
    check_names(unit, base)?;
    // Absolute: `-C` must not move it.
    let address = upload_address(&std::path::absolute(folder)?)?;
    // The upload side reads the folder: a lazy fetch there would follow the folder's config.
    let in_repo = || {
        let mut git = Command::new("git");
        git.arg("-C").arg(repo).env("GIT_NO_LAZY_FETCH", "1");
        git
    };
    let branch = format!("refs/heads/unit/{unit}");
    let commit_of = |name: &str| {
        let spec = format!("{name}^{{commit}}");
        run(in_repo().args(["rev-parse", "--verify", &spec])).map(|hash| hash.trim().to_string())
    };
    let base = commit_of(base)?;
    let mut list = in_repo();
    list.args(["ls-remote", "--symref", &address, "HEAD"]);
    let heads = run(list.env(ALLOW_EXT.0, ALLOW_EXT.1))?;
    // The pattern also matches `refs/remotes/origin/HEAD`: only the exact name counts.
    let mut head = heads.lines().filter_map(|line| line.strip_suffix("\tHEAD"));
    if head.next() != Some(format!("ref: {branch}").as_str()) {
        return Ok(HandInRead::WrongBranch);
    }
    let Some(tip) = head.next() else {
        return Ok(HandInRead::WrongBranch);
    };
    if tip == base {
        return Ok(HandInRead::NoCommit);
    }
    let mut fetch = in_repo();
    fetch.args(["fetch", "-q", "--no-tags", "--no-recurse-submodules"]);
    fetch.arg(&address).arg(format!("+{branch}:{branch}"));
    run(fetch.env(ALLOW_EXT.0, ALLOW_EXT.1))?;
    // The folder can change between the two reads: only the commit that was listed counts.
    if commit_of(&branch)? != tip || !is_yes(in_repo().args(["merge-base", "--is-ancestor", &base, tip]))? {
        return Ok(HandInRead::WrongBranch);
    }
    Ok(HandInRead::Commit(tip.to_string()))
}

/// One git run, without a shell, that must succeed; returns what it printed.
fn run(git: &mut Command) -> Result<String, CloneError> {
    let output = git.output()?;
    if !output.status.success() {
        return Err(failure(git, &output));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A git question: exit code 0 is yes, 1 is no, anything else is an error.
fn is_yes(git: &mut Command) -> Result<bool, CloneError> {
    let output = git.output()?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(failure(git, &output)),
    }
}

fn failure(git: &Command, output: &Output) -> CloneError {
    let args: Vec<_> = git.get_args().map(|arg| arg.to_string_lossy()).collect();
    CloneError::Git {
        args: args.join(" "),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::unitdiff::tests::{commit, repository};
    use std::error::Error;
    use std::fs;

    type Outcome = Result<(), Box<dyn Error>>;

    fn read(repo: &Path, args: &[&str]) -> Result<String, Box<dyn Error>> {
        let output = Command::new("git").arg("-C").arg(repo).args(args).output()?;
        assert!(output.status.success(), "git {args:?}");
        Ok(String::from_utf8(output.stdout)?.trim().to_string())
    }

    #[test]
    fn clone_is_on_the_unit_branch_at_base_after_main_moved_on() -> Outcome {
        let repo = repository("clone-base")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        fs::write(repo.join("main_only.rs"), "later\n")?;
        commit(&repo)?;
        let work = TestDir::new("unitclone", "base")?;
        let folder = work.join("U-1");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        assert_eq!(read(&folder, &["symbolic-ref", "--short", "HEAD"])?, "unit/U-1");
        assert_eq!(read(&folder, &["rev-parse", "HEAD"])?, base);
        assert!(folder.join("lib.rs").exists());
        assert!(!folder.join("main_only.rs").exists());
        Ok(())
    }

    #[test]
    fn sandbox_placeholders_are_not_untracked_in_a_new_unit_folder() -> Outcome {
        let repo = repository("clone-placeholders")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        let work = TestDir::new("unitclone", "placeholders")?;
        let folder = work.join("U-1");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        fs::write(folder.join(".bashrc"), "")?;
        fs::create_dir(folder.join(".claude"))?;
        fs::write(folder.join(".claude/x"), "")?;
        fs::write(folder.join("new.rs"), "new\n")?;
        assert_eq!(read(&folder, &["status", "--porcelain"])?, "?? new.rs");
        Ok(())
    }

    #[test]
    fn a_name_that_the_base_holds_is_not_excluded() -> Outcome {
        let repo = repository("clone-held")?;
        fs::write(repo.join(".gitmodules"), "")?;
        let base = commit(&repo)?;
        let text = placeholder_exclude(&repo, &base)?;
        assert!(!text.lines().any(|line| line == "/.gitmodules"), "{text}");
        assert!(text.lines().any(|line| line == "/.bashrc"), "{text}");
        Ok(())
    }

    #[test]
    fn commit_in_the_clone_leaves_the_main_refs_unchanged() -> Outcome {
        let repo = repository("clone-refs")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        let before = read(&repo, &["show-ref", "--head"])?;
        let work = TestDir::new("unitclone", "refs")?;
        let folder = work.join("U-1");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        fs::write(folder.join("unit.rs"), "unit\n")?;
        assert_ne!(commit(&folder)?, base);
        assert_eq!(read(&repo, &["show-ref", "--head"])?, before);
        Ok(())
    }

    #[test]
    fn push_from_the_clone_to_main_is_refused_and_fetch_still_works() -> Outcome {
        let repo = repository("clone-push")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        // Main is not checked out there, so only the clone's config stands against the push.
        read(&repo, &["branch", "-q", "-M", "main"])?;
        read(&repo, &["checkout", "-q", "-b", "aside"])?;
        let work = TestDir::new("unitclone", "push")?;
        let folder = work.join("U-1");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        fs::write(folder.join("unit.rs"), "unit\n")?;
        commit(&folder)?;
        let mut push = Command::new("git");
        push.arg("-C").arg(&folder).args(["push", "origin", "HEAD:main"]);
        let refused = push.output()?;
        assert!(!refused.status.success());
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(stderr.contains("kapel-queue-only"), "{stderr}");
        assert_eq!(read(&repo, &["rev-parse", "refs/heads/main"])?, base);
        read(&repo, &["checkout", "-q", "main"])?;
        fs::write(repo.join("main_only.rs"), "later\n")?;
        let later = commit(&repo)?;
        read(&folder, &["fetch", "-q", "origin"])?;
        assert_eq!(read(&folder, &["rev-parse", "refs/remotes/origin/main"])?, later);
        Ok(())
    }

    #[cfg(unix)]
    fn inodes(dir: &Path, found: &mut Vec<(u64, u64)>) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let data = entry.metadata()?;
            if data.is_dir() {
                inodes(&entry.path(), found)?;
            } else {
                found.push((data.dev(), data.ino()));
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn no_object_file_of_the_clone_is_shared_with_the_main_repository() -> Outcome {
        let repo = repository("clone-inodes")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        let work = TestDir::new("unitclone", "inodes")?;
        let folder = work.join("U-1");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        let (mut main, mut clone) = (Vec::new(), Vec::new());
        inodes(&repo.join(".git/objects"), &mut main)?;
        inodes(&folder.join(".git/objects"), &mut clone)?;
        assert!(!main.is_empty() && !clone.is_empty());
        assert!(clone.iter().all(|file| !main.contains(file)));
        Ok(())
    }

    #[test]
    fn paths_with_a_space_and_a_percent_sign_are_cloned_and_handed_in() -> Outcome {
        let repo = repository("clone %% odd % path")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        let work = TestDir::new("unitclone", "odd %s folder %")?;
        let folder = work.join("U-1 100% done");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        let url = read(&folder, &["config", "--get", "remote.origin.url"])?;
        assert_eq!(Path::new(&url), &*repo);
        fs::write(folder.join("unit.rs"), "unit\n")?;
        let tip = commit(&folder)?;
        assert_eq!(read_hand_in(&repo, &folder, "U-1", &base)?, HandInRead::Commit(tip));
        Ok(())
    }

    #[test]
    fn a_unit_id_with_dots_gets_its_branch() -> Outcome {
        let repo = repository("clone-dots")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        let work = TestDir::new("unitclone", "dots")?;
        let folder = work.join("fix");
        create_unit_folder(&repo, &folder, "fix-0.5.0-1", &base)?;
        assert_eq!(read(&folder, &["symbolic-ref", "--short", "HEAD"])?, "unit/fix-0.5.0-1");
        Ok(())
    }

    #[test]
    fn existing_folder_and_bad_names_are_refused_before_git() -> Outcome {
        let work = TestDir::new("unitclone", "refused")?;
        // No repository there: any git run would end in a git error instead.
        let repo = work.join("missing");
        let existing = create_unit_folder(&repo, &work, "U-1", "HEAD");
        assert!(matches!(existing, Err(CloneError::FolderExists)));
        let folder = work.join("U-1");
        for unit in ["", "-U", "a/b", "a b", "a..b", ".x", "x.lock", "x.", "-x", "é"] {
            let refused = create_unit_folder(&repo, &folder, unit, "HEAD");
            assert!(matches!(refused, Err(CloneError::BadUnit(_))), "{unit:?}");
        }
        for base in ["", "--all"] {
            let refused = create_unit_folder(&repo, &folder, "U-1", base);
            assert!(matches!(refused, Err(CloneError::BadBase(_))), "{base:?}");
        }
        assert!(!folder.exists());
        Ok(())
    }

    #[test]
    fn existing_folder_and_its_file_are_kept_after_the_refusal() -> Outcome {
        let repo = repository("clone-kept")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        let work = TestDir::new("unitclone", "kept")?;
        let folder = work.join("U-1");
        fs::create_dir(&folder)?;
        fs::write(folder.join("keep.txt"), "mine\n")?;
        let refused = create_unit_folder(&repo, &folder, "U-1", &base);
        assert!(matches!(refused, Err(CloneError::FolderExists)));
        assert_eq!(fs::read_to_string(folder.join("keep.txt"))?, "mine\n");
        Ok(())
    }

    #[test]
    fn failing_clone_leaves_no_folder() -> Outcome {
        let work = TestDir::new("unitclone", "no-repository")?;
        // An empty folder, not a repository: the clone itself fails, before any checkout.
        let repo = work.join("plain");
        fs::create_dir(&repo)?;
        let folder = work.join("U-1");
        let failed = create_unit_folder(&repo, &folder, "U-1", "HEAD");
        assert!(matches!(failed, Err(CloneError::Git { args, .. }) if args.starts_with("clone ")));
        assert!(!folder.exists());
        Ok(())
    }

    #[test]
    fn unknown_base_is_a_git_error() -> Outcome {
        let repo = repository("clone-unknown")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        commit(&repo)?;
        let work = TestDir::new("unitclone", "unknown")?;
        let folder = work.join("U-1");
        let unknown = create_unit_folder(&repo, &folder, "U-1", "no-such-revision");
        assert!(matches!(unknown, Err(CloneError::Git { .. })));
        assert!(!folder.exists());
        create_unit_folder(&repo, &folder, "U-1", "HEAD")?;
        Ok(())
    }

    #[test]
    fn tip_is_no_commit_until_a_commit_which_is_then_fetched() -> Outcome {
        let repo = repository("tip-fetch")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        let work = TestDir::new("unitclone", "tip-fetch")?;
        let folder = work.join("U-1");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        assert_eq!(fetch_unit_tip(&repo, &folder, "U-1", &base)?, HandInRead::NoCommit);
        fs::write(folder.join("unit.rs"), "unit\n")?;
        let tip = commit(&folder)?;
        let main = read(&repo, &["rev-parse", "HEAD"])?;
        let found = fetch_unit_tip(&repo, &folder, "U-1", &base)?;
        assert_eq!(found, HandInRead::Commit(tip.clone()));
        assert_eq!(read(&repo, &["rev-parse", "refs/heads/unit/U-1"])?, tip);
        assert_eq!(read(&repo, &["rev-parse", "HEAD"])?, main);
        Ok(())
    }

    #[test]
    fn modified_or_untracked_file_is_dirty() -> Outcome {
        let repo = repository("hand-in-dirty")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        let work = TestDir::new("unitclone", "hand-in-dirty")?;
        let folder = work.join("U-1");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        fs::write(folder.join("unit.rs"), "unit\n")?;
        commit(&folder)?;
        fs::write(folder.join("unit.rs"), "edit\n")?;
        assert_eq!(read_hand_in(&repo, &folder, "U-1", &base)?, HandInRead::Dirty);
        fs::write(folder.join("unit.rs"), "unit\n")?;
        fs::write(folder.join("new.rs"), "new\n")?;
        assert_eq!(read_hand_in(&repo, &folder, "U-1", &base)?, HandInRead::Dirty);
        Ok(())
    }

    #[test]
    fn clean_commit_is_handed_in_and_no_index_changes() -> Outcome {
        let repo = repository("hand-in-clean")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        let work = TestDir::new("unitclone", "hand-in-clean")?;
        let folder = work.join("U-1");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        fs::write(folder.join("unit.rs"), "unit\n")?;
        let tip = commit(&folder)?;
        let indexes = [repo.join(".git/index"), folder.join(".git/index")];
        let before = [fs::read(&indexes[0])?, fs::read(&indexes[1])?];
        assert_eq!(read_hand_in(&repo, &folder, "U-1", &base)?, HandInRead::Commit(tip));
        assert_eq!([fs::read(&indexes[0])?, fs::read(&indexes[1])?], before);
        for entry in fs::read_dir(repo.join(".git"))? {
            assert!(!entry?.file_name().to_string_lossy().starts_with("kapel-index-"));
        }
        Ok(())
    }

    #[test]
    fn clone_keeps_byte_exact_config_and_checks_out_the_committed_bytes() -> Outcome {
        let repo = repository("clone-bytes")?;
        fs::write(repo.join("lib.rs"), "one\ntwo\n")?;
        let base = commit(&repo)?;
        let work = TestDir::new("unitclone", "bytes")?;
        let folder = work.join("U-1");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        assert_eq!(
            read(&folder, &["config", "--local", "--get", "core.autocrlf"])?,
            "false"
        );
        assert_eq!(read(&folder, &["config", "--local", "--get", "core.eol"])?, "lf");
        assert_eq!(fs::read(folder.join("lib.rs"))?, b"one\ntwo\n");
        Ok(())
    }

    #[test]
    fn crlf_rewrite_is_dirty_even_with_autocrlf_in_the_main_config() -> Outcome {
        let repo = repository("hand-in-crlf")?;
        fs::write(repo.join("lib.rs"), "one\ntwo\n")?;
        let base = commit(&repo)?;
        let work = TestDir::new("unitclone", "hand-in-crlf")?;
        let folder = work.join("U-1");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        fs::write(folder.join("unit.rs"), "unit\n")?;
        commit(&folder)?;
        read(&repo, &["config", "core.autocrlf", "true"])?;
        fs::write(folder.join("lib.rs"), "one\r\ntwo\r\n")?;
        assert_eq!(read_hand_in(&repo, &folder, "U-1", &base)?, HandInRead::Dirty);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn fsmonitor_command_of_the_clone_is_not_executed() -> Outcome {
        let repo = repository("hand-in-fsmonitor")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        let work = TestDir::new("unitclone", "hand-in-fsmonitor")?;
        let folder = work.join("U-1");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        fs::write(folder.join("unit.rs"), "unit\n")?;
        let tip = commit(&folder)?;
        let marker = work.join("marker");
        let command = format!("touch '{}' #", marker.display());
        read(&folder, &["config", "core.fsmonitor", &command])?;
        assert_eq!(read_hand_in(&repo, &folder, "U-1", &base)?, HandInRead::Commit(tip));
        assert!(!marker.exists());
        // The command is live: a git run on the clone itself executes it.
        read(&folder, &["status", "--porcelain"])?;
        assert!(marker.exists());
        Ok(())
    }

    #[test]
    fn another_branch_or_a_history_without_base_is_the_wrong_branch() -> Outcome {
        let repo = repository("tip-branch")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        let base = commit(&repo)?;
        let work = TestDir::new("unitclone", "tip-branch")?;
        let folder = work.join("U-1");
        create_unit_folder(&repo, &folder, "U-1", &base)?;
        read(&folder, &["checkout", "-q", "-b", "other"])?;
        assert_eq!(fetch_unit_tip(&repo, &folder, "U-1", &base)?, HandInRead::WrongBranch);
        read(&folder, &["checkout", "-q", "--orphan", "fresh"])?;
        read(&folder, &["branch", "-q", "-D", "unit/U-1"])?;
        read(&folder, &["branch", "-q", "-m", "unit/U-1"])?;
        // The new file keeps this root commit apart from base, itself a root commit.
        fs::write(folder.join("unit.rs"), "unit\n")?;
        commit(&folder)?;
        assert_eq!(fetch_unit_tip(&repo, &folder, "U-1", &base)?, HandInRead::WrongBranch);
        Ok(())
    }
}
