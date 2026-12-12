//! The busy and result files of the lock judge and update in a project store: who holds them and when they go (R-077).

use std::fs::{self, File, TryLockError};
use std::io::{Error, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How old a file left behind must be to be removed.
pub const STALE_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

const JUDGED: &str = "pylock-judged-";
const UPDATE: &str = "pylock-update-";
const BUSY: &str = "busy";

/// Held while a busy file is opened and locked, or removed: nobody then locks a file that is gone.
fn guard(folder: &Path) -> Result<File> {
    let path = folder.join("pylock-marks.lock");
    let file = File::options().create(true).truncate(false).write(true).open(path)?;
    file.lock()?;
    Ok(file)
}

/// Whether nobody else holds `file`, which then is held.
fn take(file: &File) -> Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// A busy file held by one worker; it is removed when dropped.
pub struct Busy {
    path: PathBuf,
    _held: File,
}

impl Busy {
    /// `None` while another worker holds the file at `path`.
    pub fn hold(path: PathBuf) -> Result<Option<Self>> {
        let folder = path.parent().ok_or_else(|| Error::other("a busy file has a folder"))?;
        let _guard = guard(folder)?;
        let held = File::options().create(true).truncate(false).write(true).open(&path)?;
        // Never built unless held: dropping it removes the file.
        Ok(match take(&held)? {
            true => Some(Self { path, _held: held }),
            false => None,
        })
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        // Left behind on a failure, and removed once stale.
        if let Some(Ok(_guard)) = self.path.parent().map(guard) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Writes `bytes` to `part` and renames it to `to`; no `part` stays.
pub fn publish(part: &Path, to: &Path, bytes: &[u8]) -> Result<()> {
    let done = fs::write(part, bytes).and_then(|()| fs::rename(part, to));
    if done.is_err() {
        let _ = fs::remove_file(part);
    }
    done
}

/// Whether the work that the file `name` belongs to is still running.
fn running(folder: &Path, name: &str) -> bool {
    let Some((work, _)) = name.rsplit_once('.').filter(|_| name.starts_with(UPDATE)) else {
        return false;
    };
    match File::options().write(true).open(folder.join(format!("{work}.{BUSY}"))) {
        Ok(busy) => !take(&busy).unwrap_or(false),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Removes each judge and update file in `folder` that is older than [`STALE_AGE`] at `now`,
/// but none whose work is still running.
pub fn sweep(folder: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let old = |entry: &fs::DirEntry| {
        let written = entry.metadata().and_then(|found| found.modified());
        written.is_ok_and(|written| now.duration_since(written).is_ok_and(|age| age > STALE_AGE))
    };
    let stale: Vec<_> = entries
        .flatten()
        .filter(old)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(JUDGED) || name.starts_with(UPDATE))
        .collect();
    if stale.is_empty() {
        return;
    }
    let Ok(_guard) = guard(folder) else {
        return;
    };
    for name in stale {
        if !running(folder, &name) {
            let _ = fs::remove_file(folder.join(name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(test: &str) -> Result<PathBuf> {
        let root = std::env::temp_dir().join(format!("kapel-pylockmarks-{}-{test}", std::process::id()));
        fs::create_dir_all(&root)?;
        Ok(root)
    }

    fn left(folder: &Path) -> Result<Vec<String>> {
        let mut names: Vec<_> = fs::read_dir(folder)?
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        Ok(names)
    }

    #[test]
    fn one_worker_holds_a_busy_file_and_it_goes_when_its_work_ends() -> Result<()> {
        let root = temp("busy")?;
        let path = root.join("pylock-update-a.busy");
        let first = Busy::hold(path.clone())?;
        assert!(first.is_some() && Busy::hold(path.clone())?.is_none());
        drop(first);
        assert!(!path.exists());
        let next = Busy::hold(path.clone())?;
        assert!(next.is_some() && Busy::hold(path)?.is_none());
        drop(next);
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_published_result_leaves_no_part_and_nor_does_a_failed_one() -> Result<()> {
        let root = temp("publish")?;
        publish(&root.join("a.part"), &root.join("a.made"), b"lock")?;
        fs::create_dir_all(root.join("b.made/full"))?;
        assert!(publish(&root.join("b.part"), &root.join("b.made"), b"lock").is_err());
        assert_eq!(left(&root)?, ["a.made", "b.made"]);
        fs::remove_dir_all(root)
    }

    #[test]
    fn only_stale_files_of_work_that_ended_are_removed() -> Result<()> {
        let root = temp("sweep")?;
        for name in [
            "pylock-judged-a",
            "pylock-update-a.busy",
            "pylock-update-a.made",
            "pylock-update-a.why",
            "pylock-update-a.part",
            "pylock-update-b.part",
            "pylock-k.uv-lock",
        ] {
            fs::write(root.join(name), "")?;
        }
        let running = Busy::hold(root.join("pylock-update-b.busy"))?;
        sweep(&root, SystemTime::now());
        assert_eq!(left(&root)?.len(), 9);
        sweep(&root, SystemTime::now() + STALE_AGE + Duration::from_secs(60));
        let kept = [
            "pylock-k.uv-lock",
            "pylock-marks.lock",
            "pylock-update-b.busy",
            "pylock-update-b.part",
        ];
        assert_eq!(left(&root)?, kept);
        drop(running);
        fs::remove_dir_all(root)
    }
}
