//! The history of an existing repository in a device folder fetched into the core repository (R-142, R-116).

use std::path::Path;

use crate::remoteclone::{RemoteRepo, core_git};
use crate::remotefile;

/// Fetches `branch` of the git repository in `device_folder` into `repo` under `refs/kapel/history/<branch>`
/// and gives its tip commit id; a folder that is no repository, is only a subfolder of one, or has no such branch,
/// is `None`.
pub fn fetch_history(
    remote: &RemoteRepo,
    device_folder: &str,
    repo: &Path,
    branch: &str,
) -> Result<Option<String>, String> {
    let inside = remote.git(&["-C", device_folder, "rev-parse", "--absolute-git-dir"], &[], b"")?;
    let prefix = remote.git(&["-C", device_folder, "rev-parse", "--show-prefix"], &[], b"")?;
    let tip = format!("refs/heads/{branch}^{{commit}}");
    let found = remote.git(&["-C", device_folder, "rev-parse", "--verify", "-q", &tip], &[], b"")?;
    if inside.code != 0 || found.code != 0 || !prefix.stdout.trim_ascii().is_empty() {
        return Ok(None);
    }
    let bundle = format!(
        "{}/kapel-history.bundle",
        String::from_utf8_lossy(&inside.stdout).trim()
    );
    let head = format!("refs/heads/{branch}");
    let made = remote.git(&["-C", device_folder, "bundle", "create", &bundle, &head], &[], b"")?;
    let bytes = if made.code == 0 {
        remotefile::get(remote, &bundle)?
    } else {
        None
    };
    remotefile::remove(remote, &bundle)?;
    let bytes = bytes.ok_or_else(|| format!("making the bundle on the device {} failed", remote.device.id.as_str()))?;
    let local = repo.join(".git/kapel-history.bundle");
    std::fs::write(&local, bytes).map_err(|error| format!("cannot write the bundle: {error}"))?;
    let private = format!("refs/kapel/history/{branch}");
    let fetched = core_git(
        repo,
        &[
            "fetch",
            "-q",
            &local.display().to_string(),
            &format!("+{head}:{private}"),
        ],
    );
    drop(std::fs::remove_file(&local));
    fetched?;
    let id = core_git(repo, &["rev-parse", &private])?;
    Ok(Some(String::from_utf8_lossy(&id).trim().to_string()))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn a_device_repository_arrives_with_both_commits_and_a_plain_folder_gives_none() -> Outcome {
        let fixture = Fixture::new("fetch", LOCAL_SH);
        let (device, repo) = (fixture.0.join("device"), fixture.0.join("repo"));
        std::fs::create_dir_all(&device)?;
        core_git(&repo, &["init", "-q"])?;
        let remote = fixture.remote();
        let folder = device.display().to_string();
        assert_eq!(fetch_history(&remote, &folder, &repo, "main"), Ok(None));
        core_git(&device, &["init", "-q", "-b", "main"])?;
        assert_eq!(fetch_history(&remote, &folder, &repo, "main"), Ok(None));
        let identity = ["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q"];
        for name in ["one", "two"] {
            std::fs::write(device.join(name), name)?;
            core_git(&device, &["add", name])?;
            core_git(&device, &[&identity[..], &["--no-gpg-sign", "-m", name][..]].concat())?;
        }
        let expected = String::from_utf8(core_git(&device, &["rev-parse", "HEAD"])?)?;
        let tip = fetch_history(&remote, &folder, &repo, "main")?;
        assert_eq!(tip.as_deref(), Some(expected.trim()));
        let count = core_git(&repo, &["rev-list", "--count", "refs/kapel/history/main"])?;
        assert_eq!(String::from_utf8(count)?.trim(), "2");
        assert!(!device.join(".git/kapel-history.bundle").exists());
        assert_eq!(fetch_history(&remote, &folder, &repo, "other"), Ok(None));
        Ok(())
    }
}
