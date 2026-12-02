//! The revert branch of a rolled-back version: one commit on the main tip that takes the bad change back (R-082).

use std::path::Path;
use std::process::Command;

/// Why a revert branch was not made.
#[derive(Debug, thiserror::Error)]
pub enum RollbackError {
    /// A name or commit starts with '-' or is empty, so git could take it for an option.
    #[error("refused name or commit: {0:?}")]
    BadName(String),
    /// Later work on main changes the same lines as the bad change.
    #[error("the revert conflicts with later work")]
    Conflict,
    /// Taking the change back leaves the tree of main as it is.
    #[error("the revert changes nothing")]
    Empty,
    /// Git could not be run or refused a step.
    #[error("git failed: {0}")]
    Git(String),
}

fn git(repo: &Path, args: &[&str]) -> Result<std::process::Output, RollbackError> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(repo)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgSign=false"]);
    cmd.args(args).env("GIT_NO_LAZY_FETCH", "1");
    for who in ["AUTHOR", "COMMITTER"] {
        cmd.env(format!("GIT_{who}_NAME"), "Kapel")
            .env(format!("GIT_{who}_EMAIL"), "kapel@localhost");
    }
    cmd.output().map_err(|error| RollbackError::Git(error.to_string()))
}

fn git_ok(repo: &Path, args: &[&str]) -> Result<String, RollbackError> {
    let out = git(repo, args)?;
    if !out.status.success() {
        return Err(RollbackError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn commit_of(repo: &Path, name: &str) -> Result<String, RollbackError> {
    if name.is_empty() || name.starts_with('-') {
        return Err(RollbackError::BadName(name.to_string()));
    }
    git_ok(repo, &["rev-parse", "--verify", &format!("{name}^{{commit}}")])
}

/// Merges the change back in a temporary detached worktree of `tip` and returns the tree written.
fn merged_tree(repo: &Path, tip: &str, good: &str, bad: &str) -> Result<String, RollbackError> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let folder = std::env::temp_dir().join(format!("kapel-revert-{}-{nanos}", std::process::id()));
    let path = folder.to_string_lossy().to_string();
    let result = git_ok(repo, &["worktree", "add", "--detach", &path, tip]).and_then(|_| merge_in(&folder, good, bad));
    let removed = git(repo, &["worktree", "remove", "--force", &path]);
    let _ = git(repo, &["worktree", "prune"]);
    if removed.is_err() || folder.exists() {
        let _ = std::fs::remove_dir_all(&folder);
    }
    result
}

fn merge_in(worktree: &Path, good: &str, bad: &str) -> Result<String, RollbackError> {
    let merged = git(worktree, &["merge-recursive", bad, "--", "HEAD", good])?;
    match merged.status.code() {
        Some(0) => git_ok(worktree, &["write-tree"]),
        Some(1) if !git_ok(worktree, &["ls-files", "-u"])?.is_empty() => Err(RollbackError::Conflict),
        _ => Err(RollbackError::Git(
            String::from_utf8_lossy(&merged.stderr).trim().to_string(),
        )),
    }
}

/// Makes `refs/heads/unit/<name>` hold one commit on the tip of `main_branch` that takes back the
/// change from `good_commit` to `bad_commit` and keeps later work. Returns the new commit.
pub fn revert_branch(
    repo: &Path,
    main_branch: &str,
    good_commit: &str,
    bad_commit: &str,
    name: &str,
) -> Result<String, RollbackError> {
    if name.is_empty() || name.starts_with('-') {
        return Err(RollbackError::BadName(name.to_string()));
    }
    let (tip, good, bad) = (
        commit_of(repo, main_branch)?,
        commit_of(repo, good_commit)?,
        commit_of(repo, bad_commit)?,
    );
    let tree = merged_tree(repo, &tip, &good, &bad)?;
    let tree = tree.as_str();
    if git_ok(repo, &["rev-parse", &format!("{tip}^{{tree}}")])? == tree {
        return Err(RollbackError::Empty);
    }
    let message = format!("Revert {bad} back to {good}");
    let commit = git_ok(repo, &["commit-tree", tree, "-p", &tip, "-m", &message])?;
    git_ok(repo, &["update-ref", &format!("refs/heads/unit/{name}"), &commit, ""])?;
    Ok(commit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn commit(repo: &Path, file: &str, text: &str) -> Result<String, RollbackError> {
        std::fs::write(repo.join(file), text).map_err(|error| RollbackError::Git(error.to_string()))?;
        git_ok(repo, &["add", "-A"])?;
        git_ok(
            repo,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@localhost",
                "commit",
                "-m",
                text,
            ],
        )?;
        git_ok(repo, &["rev-parse", "HEAD"])
    }

    fn repo(name: &str) -> Result<TestDir, Box<dyn std::error::Error>> {
        let dir = TestDir::new("rollbackbranch", name)?;
        git_ok(&dir, &["init", "-q", "-b", "main"])?;
        Ok(dir)
    }

    #[test]
    fn later_work_stays_and_the_bad_change_is_gone() -> Result<(), Box<dyn std::error::Error>> {
        let dir = repo("stays")?;
        let good = commit(&dir, "a", "one\n")?;
        let bad = commit(&dir, "a", "bad\n")?;
        commit(&dir, "b", "later\n")?;
        let made = revert_branch(&dir, "main", &good, &bad, "undo")?;
        assert_eq!(git_ok(&dir, &["rev-parse", "refs/heads/unit/undo"])?, made);
        assert_eq!(git_ok(&dir, &["show", &format!("{made}:a")])?, "one");
        assert_eq!(git_ok(&dir, &["show", &format!("{made}:b")])?, "later");
        assert!(matches!(
            revert_branch(&dir, "main", &good, &bad, "-x"),
            Err(RollbackError::BadName(_))
        ));
        Ok(())
    }

    #[test]
    fn a_conflicting_later_change_is_refused() -> Result<(), Box<dyn std::error::Error>> {
        let dir = repo("conflict")?;
        let good = commit(&dir, "a", "one\n")?;
        let bad = commit(&dir, "a", "bad\n")?;
        commit(&dir, "a", "worse\n")?;
        assert!(matches!(
            revert_branch(&dir, "main", &good, &bad, "undo"),
            Err(RollbackError::Conflict)
        ));
        assert!(git_ok(&dir, &["rev-parse", "--verify", "refs/heads/unit/undo"]).is_err());
        Ok(())
    }
}
