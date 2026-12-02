//! Reads the tip of a remote unit folder in the judge repository (R-058, R-077, R-015).

use kapel_device::sshrun::SshOutput;
use kapel_wire::unitclone::HandInRead;

use crate::remoteclone::{RemoteRepo, core_git, plain_name};
use std::io::Write;
use std::path::Path;

fn is_commit_id(text: &str) -> bool {
    [40, 64].contains(&text.len()) && text.chars().all(|c| c.is_ascii_hexdigit())
}

/// Runs git in the judge repository on the device; the agent's folder is never its repository.
fn in_judge(remote: &RemoteRepo, judge: &str, args: &[&str]) -> Result<SshOutput, String> {
    let full: Vec<&str> = ["-C", judge].into_iter().chain(args.iter().copied()).collect();
    remote.git(&full, &[("GIT_NO_LAZY_FETCH", "1")], b"")
}

/// Like `in_judge`, but exit code 0 is needed; gives stdout.
fn must(remote: &RemoteRepo, judge: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = in_judge(remote, judge, args)?;
    if output.code != 0 {
        let words = args.join(" ");
        return Err(format!(
            "git {words} failed with exit code {}: {}",
            output.code, output.stderr
        ));
    }
    Ok(output.stdout)
}

/// Reads what the folder of `unit` on the device hands in and brings it into the judge repository.
pub fn fetch_judge_tip(remote: &RemoteRepo, unit: &str, base: &str) -> Result<HandInRead, String> {
    if !plain_name(unit) || !is_commit_id(base) {
        return Err(format!("bad unit name {unit:?} or base commit id {base:?}"));
    }
    let (judge, folder) = (remote.judge(unit), remote.folder(unit));
    let branch = format!("refs/heads/unit/{unit}");
    let listed = must(remote, &judge, &["ls-remote", "--symref", &folder, "HEAD"])?;
    let heads = String::from_utf8_lossy(&listed).into_owned();
    // The pattern also matches `refs/remotes/origin/HEAD`: only the exact name counts.
    let mut head = heads.lines().filter_map(|line| line.strip_suffix("\tHEAD"));
    if head.next() != Some(format!("ref: {branch}").as_str()) {
        return Ok(HandInRead::WrongBranch);
    }
    let Some(tip) = head.next().filter(|tip| is_commit_id(tip)) else {
        return Err(format!("no commit id for HEAD in {heads:?}"));
    };
    if tip == base {
        return Ok(HandInRead::NoCommit);
    }
    let spec = format!("+{branch}:{branch}");
    must(
        remote,
        &judge,
        &["fetch", "-q", "--no-tags", "--no-recurse-submodules", &folder, &spec],
    )?;
    // The folder can change between the two reads: only the commit that was listed counts.
    let now = must(remote, &judge, &["rev-parse", "--verify", &branch])?;
    if String::from_utf8_lossy(&now).trim() != tip {
        return Ok(HandInRead::WrongBranch);
    }
    match in_judge(remote, &judge, &["merge-base", "--is-ancestor", base, tip])? {
        SshOutput { code: 0, .. } => Ok(HandInRead::Commit(tip.to_string())),
        SshOutput { code: 1, .. } => Ok(HandInRead::WrongBranch),
        other => Err(format!(
            "git merge-base failed with exit code {}: {}",
            other.code, other.stderr
        )),
    }
}

/// Brings the hand-in commit of `unit` from the device into branch `unit/<unit>` of the core `repo`.
/// The bundle goes through a new file in `scratch`, removed afterwards, also on an error.
pub fn fetch_remote_tip(
    remote: &RemoteRepo,
    repo: &Path,
    scratch: &Path,
    unit: &str,
    base: &str,
) -> Result<HandInRead, String> {
    let tip = match fetch_judge_tip(remote, unit, base)? {
        HandInRead::Commit(tip) => tip,
        other => return Ok(other),
    };
    let branch = format!("refs/heads/unit/{unit}");
    let range = format!("{base}..{branch}");
    let bundle = must(remote, &remote.judge(unit), &["bundle", "create", "-q", "-", &range])?;
    let file = scratch.join(format!("{unit}.bundle"));
    let brought = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file)
        .and_then(|mut open| open.write_all(&bundle))
        .map_err(|error| format!("cannot write {}: {error}", file.display()))
        .and_then(|()| {
            let spec = format!("+{branch}:{branch}");
            let from = file.to_string_lossy();
            core_git(repo, &["fetch", "-q", "--no-tags", &from, &spec])
        });
    drop(std::fs::remove_file(&file));
    brought?;
    let now = core_git(repo, &["rev-parse", "--verify", &branch])?;
    if String::from_utf8_lossy(&now).trim() != tip {
        return Err(format!("core branch {branch} is not at the tip {tip}"));
    }
    Ok(HandInRead::Commit(tip))
}

/// Reads what `unit` hands in (R-058, R-077): the tip into `repo`, and for a commit the clean check
/// of unitclone's `is_clean` on the device, with the judge repository and never the folder's config.
pub fn read_remote_hand_in(
    remote: &RemoteRepo,
    repo: &Path,
    scratch: &Path,
    unit: &str,
    base: &str,
) -> Result<HandInRead, String> {
    let tip = match fetch_remote_tip(remote, repo, scratch, unit, base)? {
        HandInRead::Commit(tip) => tip,
        other => return Ok(other),
    };
    let (judge, folder) = (remote.judge(unit), remote.folder(unit));
    let index = format!("{judge}/kapel-index");
    let env = [("GIT_INDEX_FILE", index.as_str()), ("GIT_NO_LAZY_FETCH", "1")];
    let on_folder = |args: &[&str]| {
        let head = ["-C", &folder, "-c", "core.autocrlf=false", "-c", "core.eol=lf"];
        let tree = ["--git-dir", &judge, "--work-tree", &folder];
        remote.git(&[&head[..], &tree[..], args].concat(), &env, b"")
    };
    let failed = |words: &str, output: &SshOutput| {
        format!("git {words} failed with exit code {}: {}", output.code, output.stderr)
    };
    let output = on_folder(&["read-tree", &tip])?;
    if output.code != 0 {
        return Err(failed("read-tree", &output));
    }
    // A fresh index has no file times: the refresh compares the contents.
    let output = on_folder(&["update-index", "-q", "--refresh"])?;
    if output.code != 0 {
        return Err(failed("update-index", &output));
    }
    let output = on_folder(&["diff-files", "--quiet", "--ignore-submodules=all"])?;
    match output.code {
        0 => {}
        1 => return Ok(HandInRead::Dirty),
        _ => return Err(failed("diff-files", &output)),
    }
    let output = on_folder(&["ls-files", "--others", "--exclude-standard"])?;
    if output.code != 0 {
        return Err(failed("ls-files", &output));
    }
    if output.stdout.is_empty() {
        Ok(HandInRead::Commit(tip))
    } else {
        Ok(HandInRead::Dirty)
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::remoteclone::core_git;
    use crate::remoteclone::create;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use std::path::{Path, PathBuf};

    /// A remote unit U-1 made on the stand-in ssh; gives the fixture, the remote, the folder and the base.
    fn made(name: &str) -> (Fixture, RemoteRepo, PathBuf, String) {
        let fixture = Fixture::new(name, LOCAL_SH);
        let (base, remote) = (fixture.commit(), fixture.remote());
        create(&remote, &fixture.0.join("repo"), "U-1", &base).unwrap();
        let folder = PathBuf::from(remote.folder("U-1"));
        (fixture, remote, folder, base)
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let identity = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "-c",
            "commit.gpgsign=false",
        ];
        let out = core_git(dir, &[&identity[..], args].concat()).unwrap();
        String::from_utf8(out).unwrap().trim().to_string()
    }

    #[test]
    fn no_commit_in_the_folder_is_no_commit() {
        let (_fixture, remote, _, base) = made("hand-none");
        assert_eq!(fetch_judge_tip(&remote, "U-1", &base), Ok(HandInRead::NoCommit));
    }

    #[test]
    fn a_commit_is_read_into_the_judge() {
        let (_fixture, remote, folder, base) = made("hand-commit");
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "work"]);
        let tip = git(&folder, &["rev-parse", "HEAD"]);
        assert_eq!(
            fetch_judge_tip(&remote, "U-1", &base),
            Ok(HandInRead::Commit(tip.clone()))
        );
        let judge = PathBuf::from(remote.judge("U-1"));
        assert_eq!(git(&judge, &["rev-parse", "refs/heads/unit/U-1"]), tip);
        assert!(fetch_judge_tip(&remote, "-x", &base).is_err());
    }

    #[test]
    fn another_branch_is_wrong_branch() {
        let (_fixture, remote, folder, base) = made("hand-other");
        git(&folder, &["checkout", "-q", "-b", "other"]);
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "work"]);
        assert_eq!(fetch_judge_tip(&remote, "U-1", &base), Ok(HandInRead::WrongBranch));
    }

    #[test]
    fn a_history_not_on_base_is_wrong_branch() {
        let (_fixture, remote, folder, base) = made("hand-orphan");
        git(&folder, &["checkout", "-q", "--orphan", "tmp"]);
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "other root"]);
        git(&folder, &["branch", "-M", "unit/U-1"]);
        assert_eq!(fetch_judge_tip(&remote, "U-1", &base), Ok(HandInRead::WrongBranch));
    }

    #[test]
    fn a_remote_commit_arrives_in_the_core_at_the_tip() {
        let (fixture, remote, folder, base) = made("hand-core");
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "work"]);
        let tip = git(&folder, &["rev-parse", "HEAD"]);
        let (repo, scratch) = (fixture.0.join("repo"), fixture.0.join("scratch"));
        std::fs::create_dir(&scratch).unwrap();
        let read = fetch_remote_tip(&remote, &repo, &scratch, "U-1", &base);
        assert_eq!(read, Ok(HandInRead::Commit(tip.clone())));
        assert_eq!(git(&repo, &["rev-parse", "refs/heads/unit/U-1"]), tip);
        assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
    }

    /// Commits `.gitignore` in the folder, then reads the hand-in with the folder `edit`ed.
    fn read_after(name: &str, edit: impl FnOnce(&Path)) -> Result<HandInRead, String> {
        let (fixture, remote, folder, base) = made(name);
        std::fs::write(folder.join(".gitignore"), "ignored.txt\n").unwrap();
        git(&folder, &["add", ".gitignore"]);
        git(&folder, &["commit", "-q", "-m", "work"]);
        edit(&folder);
        let (repo, scratch) = (fixture.0.join("repo"), fixture.0.join("scratch"));
        std::fs::create_dir(&scratch).unwrap();
        read_remote_hand_in(&remote, &repo, &scratch, "U-1", &base)
    }

    #[test]
    fn a_clean_hand_in_is_a_commit_and_an_ignored_file_stays_clean() {
        assert!(matches!(read_after("clean-a", |_| {}), Ok(HandInRead::Commit(_))));
        let ignored = read_after("clean-b", |dir| std::fs::write(dir.join("ignored.txt"), "x").unwrap());
        assert!(matches!(ignored, Ok(HandInRead::Commit(_))));
    }

    #[test]
    fn a_changed_or_an_untracked_file_is_dirty() {
        let changed = read_after("dirty-a", |dir| {
            std::fs::write(dir.join("crlf.txt"), "three\n").unwrap()
        });
        assert_eq!(changed, Ok(HandInRead::Dirty));
        let untracked = read_after("dirty-b", |dir| std::fs::write(dir.join("new.txt"), "x").unwrap());
        assert_eq!(untracked, Ok(HandInRead::Dirty));
    }

    #[test]
    fn the_folder_exclude_file_cannot_hide_an_untracked_file() {
        let hide = read_after("config-a", |dir| {
            let hidden = dir.parent().unwrap().join("hide.txt");
            std::fs::write(&hidden, "new.txt\n").unwrap();
            git(dir, &["config", "core.excludesFile", &hidden.display().to_string()]);
            std::fs::write(dir.join("new.txt"), "x").unwrap();
        });
        assert_eq!(hide, Ok(HandInRead::Dirty));
    }

    #[test]
    fn the_folder_autocrlf_cannot_hide_a_change() {
        let hide = read_after("config-b", |dir| {
            git(dir, &["config", "core.autocrlf", "true"]);
            std::fs::write(dir.join(".gitignore"), "ignored.txt\r\n").unwrap();
        });
        assert_eq!(hide, Ok(HandInRead::Dirty));
    }
}
