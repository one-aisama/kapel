//! The unit folder of an agent: a local clone on the unit branch (R-015, R-077).

use std::io;
use std::path::Path;
use std::process::Command;

/// Why the unit folder could not be made; a failing git is never ignored.
#[derive(Debug, thiserror::Error)]
pub enum CloneError {
    #[error("folder already exists")]
    FolderExists,
    #[error("bad unit name {0:?}")]
    BadUnit(String),
    #[error("bad base revision {0:?}")]
    BadBase(String),
    #[error("cannot run git: {0}")]
    Io(#[from] io::Error),
    #[error("git {args} failed: {stderr}")]
    Git { args: String, stderr: String },
}

/// Clones `repo` into the new `folder` and puts the clone on branch `unit/<unit>` at `base`.
/// No hard links: writing in the clone must not change object files of `repo`.
pub fn create_unit_folder(repo: &Path, folder: &Path, unit: &str, base: &str) -> Result<(), CloneError> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if unit.is_empty() || unit.starts_with('-') || !unit.chars().all(allowed) {
        return Err(CloneError::BadUnit(unit.to_string()));
    }
    if base.is_empty() || base.starts_with('-') {
        return Err(CloneError::BadBase(base.to_string()));
    }
    if folder.try_exists()? {
        return Err(CloneError::FolderExists);
    }
    let mut clone = Command::new("git");
    clone.args(["clone", "-q", "--local", "--no-hardlinks", "--no-checkout", "--"]);
    run(clone.arg(repo).arg(folder))?;
    let mut checkout = Command::new("git");
    checkout.arg("-C").arg(folder);
    checkout.args(["checkout", "-q", "-b", &format!("unit/{unit}"), base, "--"]);
    run(&mut checkout)
}

/// One git run, without a shell.
fn run(git: &mut Command) -> Result<(), CloneError> {
    let output = git.output()?;
    if !output.status.success() {
        let args: Vec<_> = git.get_args().map(|arg| arg.to_string_lossy()).collect();
        return Err(CloneError::Git {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(())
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
    fn existing_folder_and_bad_names_are_refused_before_git() -> Outcome {
        let work = TestDir::new("unitclone", "refused")?;
        // No repository there: any git run would end in a git error instead.
        let repo = work.join("missing");
        let existing = create_unit_folder(&repo, &work, "U-1", "HEAD");
        assert!(matches!(existing, Err(CloneError::FolderExists)));
        let folder = work.join("U-1");
        for unit in ["", "-U", "a/b", "a b", "a.b", "é"] {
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
    fn unknown_base_is_a_git_error() -> Outcome {
        let repo = repository("clone-unknown")?;
        fs::write(repo.join("lib.rs"), "start\n")?;
        commit(&repo)?;
        let work = TestDir::new("unitclone", "unknown")?;
        let unknown = create_unit_folder(&repo, &work.join("U-1"), "U-1", "no-such-revision");
        assert!(matches!(unknown, Err(CloneError::Git { .. })));
        Ok(())
    }
}
