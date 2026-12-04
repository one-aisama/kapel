//! Removal of the folders of a unit on the core, review clones included (R-015, R-057, R-077).

use std::io::ErrorKind;
use std::path::Path;

use crate::remoteclone::plain_name;

/// Removes from `units` the folder of `unit`, its review clones, its unfinished preparation records
/// and last its base file; gives the removed names. An agent wrote in these folders: nothing runs in them and no link is followed.
pub fn remove_unit_folders(units: &Path, unit: &str) -> Result<Vec<String>, String> {
    if !plain_name(unit) {
        return Err(format!("bad unit name {unit:?}"));
    }
    let cannot_list = |error: std::io::Error| format!("cannot list {}: {error}", units.display());
    let entries = match std::fs::read_dir(units) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(cannot_list(error)),
    };
    let prefix = format!("review-{unit}-");
    let is_clone = |name: &str| {
        name.strip_prefix(&prefix)
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
    };
    // The records `remoteprep` holds while a preparation on a device has not finished.
    let record = format!("{unit}.making.");
    let is_record = |name: &str| name.strip_prefix(&record).is_some_and(|id| !id.is_empty());
    let (mut names, mut records) = (Vec::new(), Vec::new());
    for entry in entries {
        let name = entry.map_err(cannot_list)?.file_name();
        let Some(name) = name.to_str() else { continue };
        if is_clone(name) {
            names.push(name.to_string());
        } else if is_record(name) {
            records.push(name.to_string());
        }
    }
    names.sort();
    records.sort();
    names.insert(0, unit.to_string());
    names.append(&mut records);
    // The base file goes last: after a failure the unit folder is still recognised on the retry.
    names.push(format!("{unit}.base"));
    let mut removed = Vec::new();
    for name in names {
        let path = units.join(&name);
        if remove_entry(&path).map_err(|error| format!("cannot remove {}: {error}", path.display()))? {
            removed.push(name);
        }
    }
    Ok(removed)
}

/// Removes what lies at `path`, a link as the link itself; false when nothing is there.
fn remove_entry(path: &Path) -> std::io::Result<bool> {
    let found = match std::fs::symlink_metadata(path) {
        Ok(found) => found,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if found.is_dir() {
        std::fs::remove_dir_all(path)?;
    } else {
        // On Windows a link to a folder goes only by remove_dir.
        std::fs::remove_file(path).or_else(|error| std::fs::remove_dir(path).map_err(|_| error))?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    type Outcome = std::io::Result<()>;

    /// Makes a folder with one file inside.
    fn folder(path: &Path) -> Outcome {
        std::fs::create_dir_all(path.join("sub"))?;
        std::fs::write(path.join("sub/file"), "x")
    }

    #[test]
    fn the_folder_clones_records_and_the_base_file_go_and_others_stay() -> Outcome {
        let units = TestDir::new("kapel-coreremove", "all")?;
        for name in ["U-1", "review-U-1-2", "review-U-1-13"] {
            folder(&units.join(name))?;
        }
        let others = [
            "U-10",
            "U-1-2",
            "review-U-10-1",
            "review-U-1-2-3",
            "review-U-1-",
            "review-U-1-2a",
            "U-1.making.",
        ];
        for name in others {
            folder(&units.join(name))?;
        }
        std::fs::write(units.join("U-1.base"), "abc")?;
        std::fs::write(units.join("U-10.base"), "abc")?;
        for name in ["U-1.making.dev-b", "U-1.making.dev-a", "U-10.making.dev-a"] {
            std::fs::write(units.join(name), "folder\n")?;
        }
        let expected = [
            "U-1",
            "review-U-1-13",
            "review-U-1-2",
            "U-1.making.dev-a",
            "U-1.making.dev-b",
            "U-1.base",
        ];
        assert_eq!(
            remove_unit_folders(&units, "U-1"),
            Ok(expected.map(String::from).to_vec())
        );
        assert!(expected.iter().all(|name| !units.join(name).exists()));
        assert!(others.iter().all(|name| units.join(name).join("sub/file").exists()));
        assert!(units.join("U-10.base").exists() && units.join("U-10.making.dev-a").exists());
        Ok(())
    }

    #[test]
    fn a_record_left_without_folder_or_base_goes() -> Outcome {
        let units = TestDir::new("kapel-coreremove", "record")?;
        std::fs::write(units.join("U-1.making.dev-a"), "folder\n")?;
        let expected = vec!["U-1.making.dev-a".to_string()];
        assert_eq!(remove_unit_folders(&units, "U-1"), Ok(expected));
        assert_eq!(std::fs::read_dir(&*units)?.count(), 0);
        Ok(())
    }

    #[test]
    fn nothing_there_gives_an_empty_list() -> Outcome {
        let units = TestDir::new("kapel-coreremove", "empty")?;
        assert_eq!(remove_unit_folders(&units, "U-1"), Ok(Vec::new()));
        assert_eq!(remove_unit_folders(&units.join("missing"), "U-1"), Ok(Vec::new()));
        Ok(())
    }

    #[test]
    fn a_unit_name_that_is_not_one_plain_part_is_refused() -> Outcome {
        let root = TestDir::new("kapel-coreremove", "name")?;
        let units = root.join("units");
        folder(&units.join("U-1"))?;
        folder(&root.join("outside"))?;
        for bad in ["", ".", "..", "../outside", "U-1/sub", "-x"] {
            assert!(remove_unit_folders(&units, bad).is_err(), "{bad:?}");
        }
        assert!(units.join("U-1/sub/file").exists() && root.join("outside/sub/file").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_removed_and_its_target_stays() -> Outcome {
        use std::os::unix::fs::symlink;
        let root = TestDir::new("kapel-coreremove", "link")?;
        let (units, target) = (root.join("units"), root.join("target"));
        folder(&units.join("review-U-1-1"))?;
        folder(&target)?;
        symlink(&target, units.join("U-1"))?;
        symlink(&target, units.join("review-U-1-1/inner"))?;
        symlink(target.join("sub/file"), units.join("U-1.base"))?;
        symlink(&target, units.join("U-1.making.dev-a"))?;
        let removed = remove_unit_folders(&units, "U-1");
        assert_eq!(removed.map(|names| names.len()), Ok(4));
        assert_eq!(std::fs::read_dir(&units)?.count(), 0);
        assert!(target.join("sub/file").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_removal_keeps_the_base_file_for_the_retry() -> Outcome {
        use std::os::unix::fs::PermissionsExt;
        let units = TestDir::new("kapel-coreremove", "retry")?;
        let locked = units.join("review-U-1-1/sub");
        folder(&units.join("review-U-1-1"))?;
        std::fs::write(units.join("U-1.base"), "abc")?;
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500))?;
        let failed = remove_unit_folders(&units, "U-1");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700))?;
        assert!(failed.is_err() && units.join("U-1.base").exists());
        let expected = ["review-U-1-1", "U-1.base"].map(String::from).to_vec();
        assert_eq!(remove_unit_folders(&units, "U-1"), Ok(expected));
        Ok(())
    }
}
