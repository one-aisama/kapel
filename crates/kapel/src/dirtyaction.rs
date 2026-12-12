//! Git actions for a dirty checkout: commit exactly the listed files, or discard them.

use std::path::{Component, Path};
use std::process::Command;

use crate::remoteclone::RemoteRepo;

/// At most this many names go into a commit message.
const NAMES_SHOWN: usize = 5;

/// Where the files are: a local checkout, or a folder on a device reached through its remote.
pub(crate) enum Place<'a> {
    Local(&'a Path),
    Device(&'a RemoteRepo, &'a str),
}

/// Runs git in the place and returns its trimmed stdout, or the stderr text on failure.
pub(crate) fn git(place: &Place, args: &[&str]) -> Result<String, String> {
    let (code, out, err) = match place {
        Place::Local(repo) => {
            let output = Command::new("git")
                .arg("--literal-pathspecs")
                .arg("-C")
                .arg(repo)
                .args(args)
                .output()
                .map_err(|error| format!("git cannot start: {error}"))?;
            (output.status.code(), output.stdout, output.stderr)
        }
        Place::Device(remote, folder) => {
            let all = ["--literal-pathspecs", "-C", folder]
                .iter()
                .chain(args)
                .copied()
                .collect::<Vec<_>>();
            let output = remote.git(&all, &[], b"")?;
            (Some(output.code), output.stdout, output.stderr.into_bytes())
        }
    };
    if code != Some(0) {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&err).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out).trim().to_owned())
}

/// Refuses an empty list and any path that is absolute or has a `..` part.
fn check_files(files: &[String]) -> Result<(), String> {
    if files.is_empty() {
        return Err("no files listed".to_owned());
    }
    for file in files {
        let path = Path::new(file);
        if path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
            return Err(format!("path {file} is outside the repository"));
        }
    }
    Ok(())
}

/// Makes one commit that holds exactly `files`; returns the new commit id.
pub(crate) fn commit_files(repo: &Place, files: &[String]) -> Result<String, String> {
    check_files(files)?;
    let mut names = files.iter().take(NAMES_SHOWN).cloned().collect::<Vec<_>>().join(", ");
    if files.len() > NAMES_SHOWN {
        names.push_str(&format!(" and {} more", files.len() - NAMES_SHOWN));
    }
    let message = format!("Commit uncommitted files: {names}");
    let paths = files.iter().map(String::as_str);
    // A path gone from both the work tree and the index (git rm, git mv) is left to `git commit`.
    let known = |file: &&str| {
        git(repo, &["ls-files", "--error-unmatch", "--", file]).is_ok()
            || git(repo, &["ls-files", "--others", "--", file]).is_ok_and(|found| !found.is_empty())
    };
    let to_add = paths.clone().filter(known).collect::<Vec<_>>();
    if !to_add.is_empty() {
        git(repo, &["add", "--"].into_iter().chain(to_add).collect::<Vec<_>>())?;
    }
    let commit = ["commit", "-q", "-m", &message, "--"]
        .into_iter()
        .chain(paths)
        .collect::<Vec<_>>();
    git(repo, &commit)?;
    git(repo, &["rev-parse", "HEAD"])
}

/// Returns files known to HEAD to their committed state (index and tree) and removes the others.
pub(crate) fn discard_files(repo: &Place, files: &[String]) -> Result<(), String> {
    check_files(files)?;
    for file in files {
        if git(repo, &["cat-file", "-e", &format!("HEAD:{file}")]).is_ok() {
            git(
                repo,
                &["restore", "--source=HEAD", "--staged", "--worktree", "--", file],
            )?;
        } else {
            if git(repo, &["ls-files", "--error-unmatch", "--", file]).is_ok() {
                git(repo, &["rm", "-q", "--cached", "--", file])?;
            }
            git(repo, &["clean", "-fqx", "--", file])?;
        }
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::mergejob::tests::Temp;
    use std::error::Error;
    use std::fs;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn commit_takes_only_the_listed_files() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("dirty-commit", "unit.rs")?;
        let repo = temp.0.join("repo");
        temp.git(&["config", "user.name", "test"])?;
        temp.git(&["config", "user.email", "test@example.invalid"])?;
        fs::write(repo.join("start"), "changed")?;
        fs::write(repo.join("shared"), "other")?;
        fs::write(repo.join("new.txt"), "new")?;
        fs::write(repo.join("staged"), "staged")?;
        temp.git(&["add", "staged"])?;
        let id = commit_files(&Place::Local(&repo), &names(&["start", "new.txt"]))?;
        assert_eq!(id, temp.git(&["rev-parse", "HEAD"])?);
        assert_eq!(
            temp.git(&["show", "--name-only", "--format=%s", "HEAD"])?,
            "Commit uncommitted files: start, new.txt\n\nnew.txt\nstart"
        );
        assert_eq!(temp.git(&["status", "--porcelain"])?, "M shared\nA  staged");
        Ok(())
    }

    #[test]
    fn discard_restores_tracked_and_removes_untracked() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("dirty-discard", "unit.rs")?;
        let repo = temp.0.join("repo");
        let committed = fs::read_to_string(repo.join("start"))?;
        fs::write(repo.join("start"), "changed")?;
        fs::write(repo.join("new.txt"), "new")?;
        discard_files(&Place::Local(&repo), &names(&["start", "new.txt"]))?;
        assert_eq!(fs::read_to_string(repo.join("start"))?, committed);
        assert!(!repo.join("new.txt").exists());
        assert_eq!(temp.git(&["status", "--porcelain"])?, "");
        Ok(())
    }

    #[test]
    fn discard_undoes_staged_changes() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("dirty-staged", "unit.rs")?;
        let repo = temp.0.join("repo");
        fs::write(repo.join("start"), "changed")?;
        fs::write(repo.join("new.txt"), "new")?;
        temp.git(&["add", "start", "new.txt"])?;
        discard_files(&Place::Local(&repo), &names(&["start", "new.txt"]))?;
        assert_eq!(temp.git(&["status", "--porcelain"])?, "");
        Ok(())
    }

    #[test]
    fn staged_deletion_and_rename_are_committed() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("dirty-rename", "unit.rs")?;
        let repo = temp.0.join("repo");
        temp.git(&["config", "user.name", "test"])?;
        temp.git(&["config", "user.email", "test@example.invalid"])?;
        temp.git(&["rm", "-q", "shared"])?;
        temp.git(&["mv", "start", "moved"])?;
        commit_files(&Place::Local(&repo), &names(&["shared", "start", "moved"]))?;
        assert_eq!(temp.git(&["status", "--porcelain"])?, "");
        assert!(!repo.join("shared").exists() && repo.join("moved").exists());
        Ok(())
    }

    #[test]
    fn bad_lists_are_refused() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("dirty-bad", "unit.rs")?;
        let repo = temp.0.join("repo");
        fs::write(repo.join("start"), "changed")?;
        let state =
            |t: &Temp| Ok::<_, Box<dyn Error>>((t.git(&["rev-parse", "HEAD"])?, t.git(&["status", "--porcelain"])?));
        let before = state(&temp)?;
        for list in [names(&[]), names(&["/etc/passwd"]), names(&["start", "a/../b"])] {
            assert!(commit_files(&Place::Local(&repo), &list).is_err());
            assert!(discard_files(&Place::Local(&repo), &list).is_err());
        }
        assert_eq!(state(&temp)?, before);
        assert_eq!(fs::read_to_string(repo.join("start"))?, "changed");
        Ok(())
    }
}
