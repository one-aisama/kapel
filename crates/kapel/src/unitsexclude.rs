//! Keeps the unit folders out of the repository through its own exclude file.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::remoteclone::core_git;
use crate::seedfolder::AS_KAPEL;

const LINE: &str = ".kapel/units/";

/// Adds the units line to `.git/info/exclude` of `repo` when missing; a folder that is not a repository
/// yet is left alone, a link on the way is refused.
pub(crate) fn keep_units_out(repo: &Path) -> Result<(), String> {
    let git = repo.join(".git");
    let info = git.join("info");
    let file = info.join("exclude");
    if [&git, &info, &file].iter().any(|path| path.is_symlink()) {
        return Err(format!("{}: a link at .git/info/exclude", repo.display()));
    }
    if !git.is_dir() {
        return Ok(());
    }
    let fail = |error: std::io::Error| format!("{}: {error}", file.display());
    fs::create_dir_all(&info).map_err(fail)?;
    let mut text = match fs::read_to_string(&file) {
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        read => read.map_err(fail)?,
    };
    if text.lines().any(|line| line == LINE) {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(LINE);
    text.push('\n');
    fs::write(&file, text).map_err(fail)
}

/// Stops tracking `.kapel/units` in `repo`, keeping the files on disk, with one commit by Kapel of that path
/// only; returns whether it committed, nothing tracked there gets no commit.
pub(crate) fn untrack_units(repo: &Path) -> Result<bool, String> {
    keep_units_out(repo)?;
    let tracked = core_git(repo, &["ls-files", ".kapel/units"])?;
    if tracked.iter().all(u8::is_ascii_whitespace) {
        return Ok(false);
    }
    let staged = ["diff", "--cached", "--name-only", "--", ".", ":(exclude).kapel/units"];
    if repo.join(".git/MERGE_HEAD").exists() || !core_git(repo, &staged)?.is_empty() {
        return Err(format!(
            "{}: staged work or a merge, units stay tracked",
            repo.display()
        ));
    }
    core_git(repo, &["rm", "-r", "-q", "--cached", "--", ".kapel/units"])?;
    let message = "Kapel: stop tracking unit folders";
    let commit = ["commit", "-q", "-m", message];
    core_git(repo, &[&AS_KAPEL[..], &commit].concat())?;
    Ok(true)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::remoteclone::core_git;
    use crate::seedfolder::seed;
    use crate::testdir::TestDir;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn the_line_is_written_once_after_a_missing_newline() -> Outcome {
        let dir = TestDir::new("kapel-unitsexclude", "once")?;
        core_git(&dir, &["init", "-q"])?;
        let file = dir.join(".git/info/exclude");
        fs::create_dir_all(dir.join(".git/info"))?;
        fs::write(&file, "target")?;
        keep_units_out(&dir)?;
        keep_units_out(&dir)?;
        assert_eq!(fs::read_to_string(&file)?, "target\n.kapel/units/\n");
        Ok(())
    }

    #[test]
    fn a_link_at_the_exclude_file_is_refused_and_its_target_kept() -> Outcome {
        let dir = TestDir::new("kapel-unitsexclude", "link")?;
        core_git(&dir, &["init", "-q"])?;
        let target = dir.join("elsewhere");
        fs::write(&target, "mine\n")?;
        fs::create_dir_all(dir.join(".git/info"))?;
        fs::remove_file(dir.join(".git/info/exclude"))?;
        std::os::unix::fs::symlink(&target, dir.join(".git/info/exclude"))?;
        assert!(keep_units_out(&dir).is_err());
        assert_eq!(fs::read_to_string(&target)?, "mine\n");
        Ok(())
    }

    #[test]
    fn a_folder_without_a_repository_is_left_alone() -> Outcome {
        let dir = TestDir::new("kapel-unitsexclude", "none")?;
        keep_units_out(&dir)?;
        assert!(!dir.join(".git").exists());
        Ok(())
    }

    #[test]
    fn a_unit_file_stays_untracked_ignored_after_seed() -> Outcome {
        let dir = TestDir::new("kapel-unitsexclude", "seed")?;
        core_git(&dir, &["init", "-q", "-b", "main"])?;
        fs::write(dir.join(".gitignore"), "target\n")?;
        seed(&dir, "demo")?;
        fs::create_dir_all(dir.join(".kapel/units/U-001"))?;
        fs::write(dir.join(".kapel/units/U-001/note.txt"), "x")?;
        let status = core_git(&dir, &["status", "--porcelain"])?;
        assert_eq!(String::from_utf8_lossy(&status), "");
        Ok(())
    }

    #[test]
    fn tracked_unit_folders_are_untracked_and_kept_on_disk() -> Outcome {
        let dir = TestDir::new("kapel-unitsexclude", "untrack")?;
        core_git(&dir, &["init", "-q", "-b", "main"])?;
        let nested = dir.join(".kapel/units/U-001");
        fs::create_dir_all(&nested)?;
        core_git(&nested, &["init", "-q"])?;
        let empty = [&AS_KAPEL[..], &["commit", "-q", "--allow-empty", "-m", "x"]].concat();
        core_git(&nested, &empty)?;
        fs::write(dir.join(".kapel/units/U-001.base"), "b")?;
        core_git(&dir, &["add", "-f", ".kapel/units"])?;
        core_git(&dir, &[&AS_KAPEL[..], &["commit", "-q", "-m", "units"]].concat())?;
        assert!(untrack_units(&dir)?);
        assert_eq!(core_git(&dir, &["ls-files", ".kapel/units"])?, b"");
        assert!(nested.is_dir() && dir.join(".kapel/units/U-001.base").is_file());
        let last = core_git(&dir, &["log", "-1", "--format=%s"])?;
        assert_eq!(
            String::from_utf8_lossy(&last).trim(),
            "Kapel: stop tracking unit folders"
        );
        assert_eq!(core_git(&dir, &["status", "--porcelain"])?, b"");
        Ok(())
    }

    #[test]
    fn other_staged_work_is_not_committed_by_kapel() -> Outcome {
        let dir = TestDir::new("kapel-unitsexclude", "staged")?;
        core_git(&dir, &["init", "-q", "-b", "main"])?;
        fs::create_dir_all(dir.join(".kapel/units"))?;
        fs::write(dir.join(".kapel/units/U-001.base"), "b")?;
        core_git(&dir, &["add", "-f", ".kapel/units"])?;
        core_git(&dir, &[&AS_KAPEL[..], &["commit", "-q", "-m", "units"]].concat())?;
        fs::write(dir.join("mine.txt"), "m")?;
        core_git(&dir, &["add", "mine.txt"])?;
        assert!(untrack_units(&dir).is_err());
        assert_eq!(core_git(&dir, &["rev-list", "--count", "HEAD"])?, b"1\n");
        assert_eq!(core_git(&dir, &["diff", "--cached", "--name-only"])?, b"mine.txt\n");
        Ok(())
    }

    #[test]
    fn nothing_tracked_gets_no_commit() -> Outcome {
        let dir = TestDir::new("kapel-unitsexclude", "nothing")?;
        core_git(&dir, &["init", "-q", "-b", "main"])?;
        core_git(
            &dir,
            &[&AS_KAPEL[..], &["commit", "-q", "--allow-empty", "-m", "x"]].concat(),
        )?;
        assert!(!untrack_units(&dir)?);
        assert_eq!(core_git(&dir, &["rev-list", "--count", "HEAD"])?, b"1\n");
        Ok(())
    }
}
