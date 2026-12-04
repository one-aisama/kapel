//! The preparation of a unit folder on an ssh device, repeatable after a break at any step (R-005, R-061).

use crate::remoteclone::{RemoteRepo, create};
use crate::remoteremove::{present_remote_unit, remove_half_made};
use crate::unitdirs;
use std::io::ErrorKind;
use std::path::Path;

/// Makes the unit folder on the device and records its base; a based unit keeps the good folder it has there.
/// While a preparation has not finished, the core holds the file `<unit>.making.<device id>`: no session ever
/// had that folder, and the file names what may be removed.
pub(crate) fn prepare_folder(
    remote: &RemoteRepo,
    repo: &Path,
    units: &Path,
    unit: &str,
    tip: Option<String>,
) -> Result<(), String> {
    let id = remote.device.id.as_str();
    let making = units.join(format!("{unit}.making.{id}"));
    let left = match std::fs::read_to_string(&making) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(format!("cannot read {}: {error}", making.display())),
    };
    // Read here: an earlier preparation on this device may have recorded the base since the turn.
    let recorded = unitdirs::base_of(units, unit);
    if left.is_none() && recorded.is_some() {
        // A line retried on another device has the base but no folder there.
        let probe = ["-C", &remote.folder(unit), "rev-parse", "--git-dir"];
        if remote.git(&probe, &[], b"")?.code == 0 {
            return Ok(());
        }
    }
    let base = recorded.clone().or(tip);
    let base = base.ok_or_else(|| format!("the base of unit {unit} is gone"))?;
    if let Some(text) = left {
        remove_half_made(remote, unit, text.lines().any(|line| line == "judge"))?;
    } else {
        let there = present_remote_unit(remote, unit)?;
        if there.folder {
            return Err(format!(
                "Kapel did not make the folder of unit {unit} that is on the device {id}"
            ));
        }
        let text = if there.judge { "folder\n" } else { "folder\njudge\n" };
        std::fs::create_dir_all(units).map_err(|e| e.to_string())?;
        write(&making, text)?;
    }
    create(remote, repo, unit, &base)?;
    if recorded.is_none() {
        write(&units.join(format!("{unit}.base")), &base)?;
    }
    std::fs::remove_file(&making).map_err(|e| format!("cannot remove {}: {e}", making.display()))
}

fn write(file: &Path, text: &str) -> Result<(), String> {
    std::fs::write(file, text).map_err(|e| format!("cannot write {}: {e}", file.display()))
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::remoteclone::core_git;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use std::path::PathBuf;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn a_link_broken_after_the_clone_is_repaired_by_the_next_preparation() -> Outcome {
        // The link fails once, at the first git config call after the clone.
        let once = r#"case "$*" in *user.name*) [ -e "${0%/*}/broke" ] || { : > "${0%/*}/broke"; exit 255; };; esac"#;
        let fixture = Fixture::new("prep-break", &format!("{once}\n{LOCAL_SH}"));
        let tip = fixture.commit();
        let (remote, repo, units) = (fixture.remote(), fixture.0.join("repo"), fixture.0.join("units"));
        let prepare = || prepare_folder(&remote, &repo, &units, "U-1", Some(tip.clone()));
        let making = units.join("U-1.making.dev-a");
        assert!(prepare().is_err());
        assert_eq!(std::fs::read_to_string(&making)?, "folder\njudge\n");
        assert_eq!(unitdirs::base_of(&units, "U-1"), None);
        prepare()?;
        let folder = PathBuf::from(remote.folder("U-1"));
        for (args, expected) in [
            (&["symbolic-ref", "HEAD"][..], "refs/heads/unit/U-1"),
            (&["config", "--local", "user.name"], "Kapel executor"),
            (&["config", "--local", "user.email"], "kapel@localhost"),
        ] {
            assert_eq!(core_git(&folder, args)?, format!("{expected}\n").into_bytes());
        }
        assert_eq!(unitdirs::base_of(&units, "U-1"), Some(tip.clone()));
        assert!(!making.exists());
        Ok(())
    }

    #[test]
    fn a_foreign_folder_stays_untouched_and_no_making_file_appears() -> Outcome {
        let fixture = Fixture::new("prep-foreign", LOCAL_SH);
        let tip = fixture.commit();
        let (remote, repo, units) = (fixture.remote(), fixture.0.join("repo"), fixture.0.join("units"));
        let folder = PathBuf::from(remote.folder("U-1"));
        std::fs::create_dir_all(&folder)?;
        std::fs::write(folder.join("theirs.txt"), "theirs")?;
        let refused = Err("Kapel did not make the folder of unit U-1 that is on the device dev-a".to_string());
        for _ in 0..2 {
            assert_eq!(
                prepare_folder(&remote, &repo, &units, "U-1", Some(tip.clone())),
                refused
            );
        }
        assert_eq!(std::fs::read_to_string(folder.join("theirs.txt"))?, "theirs");
        assert!(!units.join("U-1.making.dev-a").exists());
        assert_eq!(unitdirs::base_of(&units, "U-1"), None);
        assert!(!Path::new(&remote.judge("U-1")).exists());
        Ok(())
    }

    #[test]
    fn a_based_unit_with_a_good_folder_is_not_remade() -> Outcome {
        let fixture = Fixture::new("prep-based", LOCAL_SH);
        let tip = fixture.commit();
        let (remote, repo, units) = (fixture.remote(), fixture.0.join("repo"), fixture.0.join("units"));
        prepare_folder(&remote, &repo, &units, "U-1", Some(tip))?;
        let work = PathBuf::from(remote.folder("U-1")).join("work.txt");
        std::fs::write(&work, "unfinished")?;
        prepare_folder(&remote, &repo, &units, "U-1", None)?;
        assert_eq!(std::fs::read_to_string(&work)?, "unfinished");
        assert!(!units.join("U-1.making.dev-a").exists());
        Ok(())
    }
}
