//! Reads the hand-in of an executor, from the local unit folder or from a remote one (R-058, R-005).

use std::path::Path;
use std::sync::Arc;

use kapel_wire::unitclone::{HandInRead, read_hand_in};

use crate::remoteclone::RemoteRepo;
use crate::remotehandin::read_remote_hand_in;

/// Reads what `unit` hands in: from the device when `remote` is set, else from the folder in `units`.
pub fn read_unit(
    remote: Option<&Arc<RemoteRepo>>,
    repo: &Path,
    units: &Path,
    unit: &str,
    base: &str,
) -> Result<HandInRead, String> {
    match remote {
        Some(remote) => read_remote_hand_in(remote, repo, units, unit, base),
        None => read_hand_in(repo, &units.join(unit), unit, base).map_err(|error| error.to_string()),
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use crate::remoteclone::{core_git, create};
    use std::path::PathBuf;

    fn commit_empty(folder: &Path) -> String {
        let identity = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "-c",
            "commit.gpgsign=false",
        ];
        core_git(
            folder,
            &[&identity[..], &["commit", "-q", "--allow-empty", "-m", "work"]].concat(),
        )
        .unwrap();
        let tip = core_git(folder, &["rev-parse", "HEAD"]).unwrap();
        String::from_utf8(tip).unwrap().trim().to_string()
    }

    #[test]
    fn the_local_folder_is_read_without_a_remote() {
        let fixture = Fixture::new("feed-local", LOCAL_SH);
        let (repo, base) = (fixture.0.join("repo"), fixture.commit());
        let units = fixture.0.join("units");
        std::fs::create_dir(&units).unwrap();
        let folder = units.join("U-1");
        core_git(
            &repo,
            &["clone", "-q", &repo.to_string_lossy(), &folder.to_string_lossy()],
        )
        .unwrap();
        core_git(&folder, &["checkout", "-q", "-b", "unit/U-1"]).unwrap();
        let tip = commit_empty(&folder);
        assert_eq!(
            read_unit(None, &repo, &units, "U-1", &base),
            Ok(HandInRead::Commit(tip))
        );
    }

    #[test]
    fn the_remote_folder_is_read_through_the_stand_in() {
        let fixture = Fixture::new("feed-remote", LOCAL_SH);
        let (repo, base) = (fixture.0.join("repo"), fixture.commit());
        let remote = Arc::new(fixture.remote());
        create(&remote, &repo, "U-1", &base).unwrap();
        let tip = commit_empty(&PathBuf::from(remote.folder("U-1")));
        let units = fixture.0.join("units");
        std::fs::create_dir(&units).unwrap();
        let read = read_unit(Some(&remote), &repo, &units, "U-1", &base);
        assert_eq!(read, Ok(HandInRead::Commit(tip)));
    }
}
