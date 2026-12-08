//! Brings the main branch of a device folder to a new tip when its checkout is clean (R-142).

use std::path::Path;

use crate::remoteclone::{RemoteRepo, core_git, plain_name};
use crate::remotefile;

/// What happened to the main branch of the device folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Follow {
    Moved,
    Same,
    /// Tracked files are changed; the first changed paths.
    Dirty(Vec<String>),
    /// The new tip is not a descendant of the device main branch.
    Diverged,
}

/// Runs git in `folder` on the device and gives its stdout; a non-zero exit is an error.
fn device(remote: &RemoteRepo, folder: &str, args: &[&str]) -> Result<String, String> {
    let all: Vec<&str> = ["-C", folder].iter().chain(args).copied().collect();
    let output = remote.git(&all, &[], b"")?;
    if output.code != 0 {
        return Err(format!(
            "git {} failed with exit code {}: {}",
            args.join(" "),
            output.code,
            output.stderr.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end().to_string())
}

/// Moves `main_branch` of `device_folder` to commit `new` of the core `repo`, when nothing there is changed.
pub fn follow_main(
    remote: &RemoteRepo,
    repo: &Path,
    device_folder: &str,
    main_branch: &str,
    new: &str,
) -> Result<Follow, String> {
    if !plain_name(main_branch) || ![40, 64].contains(&new.len()) || !new.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("bad branch name or commit id {main_branch:?} {new:?}"));
    }
    let head = format!("refs/heads/{main_branch}");
    let bundle = core_git(repo, &["bundle", "create", "-q", "-", &head])?;
    // Git on Windows cannot read a bundle from stdin, so it goes through a file.
    let file = format!("{device_folder}/.git/kapel-follow.bundle");
    let fetch = format!("+{head}:refs/kapel/follow");
    let fetched = remotefile::put(remote, &file, &bundle)
        .and_then(|()| device(remote, device_folder, &["fetch", "-q", &file, &fetch]));
    let removed = remotefile::remove(remote, &file);
    fetched.and(removed)?;
    if device(remote, device_folder, &["symbolic-ref", "-q", "HEAD"])? != head {
        return Err(format!("the device folder is not on {main_branch}"));
    }
    if device(remote, device_folder, &["rev-parse", &head])? == new {
        return Ok(Follow::Same);
    }
    let status = device(
        remote,
        device_folder,
        &["status", "--porcelain", "--untracked-files=no"],
    )?;
    if !status.is_empty() {
        let paths = status
            .lines()
            .take(10)
            .map(|line| line.get(3..).unwrap_or(line).to_string());
        return Ok(Follow::Dirty(paths.collect()));
    }
    let ancestor = remote.git(
        &["-C", device_folder, "merge-base", "--is-ancestor", &head, new],
        &[],
        b"",
    )?;
    match ancestor.code {
        0 => {}
        1 => return Ok(Follow::Diverged),
        code => {
            return Err(format!(
                "git merge-base failed with exit code {code}: {}",
                ancestor.stderr.trim()
            ));
        }
    }
    device(remote, device_folder, &["merge", "-q", "--ff-only", new])?;
    Ok(Follow::Moved)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use std::path::PathBuf;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const IDENTITY: [&str; 7] = [
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@localhost",
        "-c",
        "commit.gpgsign=false",
        "commit",
    ];

    fn commit(dir: &Path, file: &str) -> Result<String, Box<dyn std::error::Error>> {
        std::fs::write(dir.join(file), file)?;
        core_git(dir, &["add", file])?;
        core_git(dir, &[&IDENTITY[..], &["-q", "-m", file]].concat())?;
        Ok(String::from_utf8(core_git(dir, &["rev-parse", "HEAD"])?)?
            .trim()
            .to_string())
    }

    /// The core with a new commit, and a device folder cloned before it; gives the commit.
    fn setup() -> Result<(PathBuf, String, Fixture), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("follow", LOCAL_SH);
        fixture.commit();
        let repo = fixture.0.join("repo");
        core_git(&repo, &["branch", "-M", "main"])?;
        core_git(&fixture.0, &["clone", "-q", "repo", "dev"])?;
        let new = commit(&repo, "next.txt")?;
        Ok((fixture.0.join("dev"), new, fixture))
    }

    fn follow(fixture: &Fixture, folder: &Path, new: &str) -> Result<Follow, String> {
        let (remote, repo) = (fixture.remote(), fixture.0.join("repo"));
        follow_main(&remote, &repo, &folder.display().to_string(), "main", new)
    }

    #[test]
    fn a_clean_folder_moves_and_the_files_move_with_it() -> Outcome {
        let (folder, new, fixture) = setup()?;
        assert_eq!(follow(&fixture, &folder, &new), Ok(Follow::Moved));
        assert!(folder.join("next.txt").exists());
        assert_eq!(follow(&fixture, &folder, &new), Ok(Follow::Same));
        Ok(())
    }

    #[test]
    fn a_changed_tracked_file_is_dirty_and_an_untracked_file_does_not_stop_it() -> Outcome {
        let (folder, new, fixture) = setup()?;
        std::fs::write(folder.join("crlf.txt"), "mine")?;
        assert_eq!(
            follow(&fixture, &folder, &new),
            Ok(Follow::Dirty(vec!["crlf.txt".into()]))
        );
        assert!(!folder.join("next.txt").exists());
        assert_eq!(std::fs::read(folder.join("crlf.txt"))?, b"mine");
        core_git(&folder, &["checkout", "-q", "--", "crlf.txt"])?;
        std::fs::write(folder.join("scratch.txt"), "x")?;
        assert_eq!(follow(&fixture, &folder, &new), Ok(Follow::Moved));
        assert!(folder.join("scratch.txt").exists());
        Ok(())
    }

    #[test]
    fn a_folder_with_its_own_commit_is_diverged_and_stays() -> Outcome {
        let (folder, new, fixture) = setup()?;
        let own = commit(&folder, "own.txt")?;
        assert_eq!(follow(&fixture, &folder, &new), Ok(Follow::Diverged));
        assert_eq!(
            core_git(&folder, &["rev-parse", "HEAD"])?,
            format!("{own}\n").into_bytes()
        );
        Ok(())
    }
}
