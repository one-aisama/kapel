//! Reads the hand-in of an executor, from the local unit folder or from a remote one (R-058, R-005).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use kapel_wire::unitclone::{HandInRead, read_hand_in};

use crate::remoteclone::RemoteRepo;
use crate::remotehandin::read_remote_hand_in;

/// Picks where the hand-in of a session of `device` is read from; `None` is the local unit folder.
/// A `pinned` repository serves every session; else a device other than `local` must be in `fleet`.
pub fn source<'a>(
    pinned: Option<&'a Arc<RemoteRepo>>,
    fleet: &'a BTreeMap<String, Arc<RemoteRepo>>,
    device: &str,
) -> Result<Option<&'a Arc<RemoteRepo>>, String> {
    if pinned.is_some() {
        return Ok(pinned);
    }
    if device == "local" {
        return Ok(None);
    }
    let unknown = || format!("cannot read the hand-in: device {device} is not in the fleet");
    fleet.get(device).map(Some).ok_or_else(unknown)
}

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

    /// The root of the repository the choice names, `None` for the local folder.
    fn chosen(
        pinned: Option<&Arc<RemoteRepo>>,
        fleet: &BTreeMap<String, Arc<RemoteRepo>>,
        device: &str,
    ) -> Result<Option<String>, String> {
        source(pinned, fleet, device).map(|remote| remote.map(|remote| remote.device.root.clone()))
    }

    fn rooted(fixture: &Fixture, root: &str) -> Arc<RemoteRepo> {
        let mut remote = fixture.remote();
        remote.device.root = root.to_string();
        Arc::new(remote)
    }

    #[test]
    fn a_session_is_read_from_its_device_and_a_local_one_from_the_folder() {
        let fixture = Fixture::new("feed-choice", LOCAL_SH);
        let fleet = BTreeMap::from(["dev-a", "dev-b"].map(|id| (id.to_string(), rooted(&fixture, id))));
        assert_eq!(chosen(None, &fleet, "dev-a"), Ok(Some("dev-a".to_string())));
        assert_eq!(chosen(None, &fleet, "dev-b"), Ok(Some("dev-b".to_string())));
        assert_eq!(chosen(None, &fleet, "local"), Ok(None));
    }

    #[test]
    fn a_device_outside_the_fleet_is_an_error_and_not_a_local_read() {
        let fixture = Fixture::new("feed-unknown", LOCAL_SH);
        let fleet = BTreeMap::from([("dev-a".to_string(), rooted(&fixture, "dev-a"))]);
        let error = "cannot read the hand-in: device dev-c is not in the fleet";
        assert_eq!(chosen(None, &fleet, "dev-c"), Err(error.to_string()));
        assert!(chosen(None, &BTreeMap::new(), "dev-a").is_err());
    }

    #[test]
    fn the_pinned_repository_serves_every_session() {
        let fixture = Fixture::new("feed-pinned", LOCAL_SH);
        let pinned = rooted(&fixture, "pinned");
        let fleet = BTreeMap::from([("dev-a".to_string(), rooted(&fixture, "dev-a"))]);
        for device in ["dev-a", "dev-c", "local"] {
            assert_eq!(chosen(Some(&pinned), &fleet, device), Ok(Some("pinned".to_string())));
        }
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
