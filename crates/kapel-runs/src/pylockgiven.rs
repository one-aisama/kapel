//! The record of a uv.lock the program wrote into a folder: its bytes and what tells that very file apart (R-077).

use std::fs::{self, File, Metadata};
use std::io::Write;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::boundedread;
use crate::pylock::NAME;

fn record_of(folder: &Path, deps: &Path) -> PathBuf {
    let place = Sha256::digest(folder.as_os_str().as_encoded_bytes());
    deps.join(format!("pylock-given-{place:x}"))
}

/// Unlike the bytes, this differs for a file written again by anyone.
#[cfg(unix)]
fn identity(file: &Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    format!(
        "{} {} {}.{} {}.{}",
        file.dev(),
        file.ino(),
        file.mtime(),
        file.mtime_nsec(),
        file.ctime(),
        file.ctime_nsec()
    )
}

#[cfg(windows)]
fn identity(file: &Metadata) -> String {
    use std::os::windows::fs::MetadataExt;
    format!("{} {}", file.creation_time(), file.last_write_time())
}

fn mark(file: &Metadata, lock: &[u8]) -> String {
    format!("{:x} {}", Sha256::digest(lock), identity(file))
}

/// Records that the program wrote the lock file of `folder`, which holds `lock`.
pub fn note_given(folder: &Path, deps: &Path, lock: &[u8]) -> Result<(), String> {
    let record = record_of(folder, deps);
    let path = folder.join(NAME);
    // Removed first and made anew, so that nothing is written through a link.
    let _ = fs::remove_file(&record);
    // Taken before the bytes: a file written in between then never matches.
    let file = fs::symlink_metadata(&path);
    let (Ok(file), Ok(found)) = (file, boundedread::read(&path)) else {
        return Ok(());
    };
    if found != lock {
        return Ok(());
    }
    File::create_new(&record)
        .and_then(|mut to| to.write_all(mark(&file, lock).as_bytes()))
        .map_err(|error| format!("cannot keep {}: {error}", record.display()))
}

/// Whether the lock file of `folder`, which holds `lock`, is still the very one the program wrote.
pub(crate) fn was_given(folder: &Path, deps: &Path, lock: &[u8]) -> bool {
    let record = boundedread::read_text(&record_of(folder, deps));
    let file = fs::symlink_metadata(folder.join(NAME));
    matches!((record, file), (Ok(record), Ok(file)) if record == mark(&file, lock))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::pylock::{Slot, drop_outdated, key};
    use std::time::{Duration, Instant};

    #[test]
    fn only_the_very_file_written_is_removed_and_only_when_outdated() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("kapel-pylockgiven-{}", std::process::id()));
        let (unit, deps) = (root.join("unit"), root.join("deps"));
        fs::create_dir_all(&unit)?;
        fs::write(unit.join("pyproject.toml"), "[project]\nname = \"app\"\n")?;
        let soon = Instant::now() + Duration::from_secs(60);
        Slot::hold(&deps, &key(&unit)?, soon)?.keep(b"given")?;
        let lock = unit.join(NAME);
        let give = || -> Result<(), String> {
            fs::write(&lock, "given").map_err(|error| error.to_string())?;
            note_given(&unit, &deps, b"given")
        };
        give()?;
        drop_outdated(&unit, &deps)?;
        assert!(lock.exists(), "still current");
        fs::write(unit.join("requirements.txt"), "other\n")?;
        drop_outdated(&unit, &deps)?;
        assert!(!lock.exists(), "outdated");
        give()?;
        // Another file with equal bytes, as an agent writes one.
        fs::write(unit.join("new"), "given")?;
        fs::rename(unit.join("new"), &lock)?;
        drop_outdated(&unit, &deps)?;
        assert!(lock.exists(), "written again");
        fs::write(record_of(&unit, &deps), format!("{:x}", Sha256::digest(b"given")))?;
        drop_outdated(&unit, &deps)?;
        assert!(lock.exists(), "a record of the bytes alone");
        Ok(fs::remove_dir_all(root)?)
    }
}
