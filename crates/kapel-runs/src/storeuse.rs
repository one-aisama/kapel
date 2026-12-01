//! Project store in use: the lock against removal and the last-use marks of its builds (R-077).

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::store::ProjectStore;

/// A held lock of a store, released when it is dropped.
#[derive(Debug)]
#[must_use = "the lock is released when this is dropped"]
pub struct StoreLock(File);

impl Drop for StoreLock {
    /// Closing is not enough: the lock stays while any copy of the handle is open, and a child
    /// that another thread starts holds one until it execs. An unlock releases it for all.
    fn drop(&mut self) {
        // After a failed unlock the lock still goes when the last copy is closed.
        drop(self.0.unlock());
    }
}

impl ProjectStore {
    /// Holds a shared lock until the guard is dropped; waits while a removal runs.
    pub fn lock_in_use(&self) -> io::Result<StoreLock> {
        let file = self.open_lock()?;
        file.lock_shared()?;
        Ok(StoreLock(file))
    }

    /// The exclusive lock, held until the guard is dropped; `None` when somebody holds the lock.
    pub fn try_lock_for_removal(&self) -> io::Result<Option<StoreLock>> {
        let file = self.open_lock()?;
        match file.try_lock() {
            Ok(()) => Ok(Some(StoreLock(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    /// Next to the root, so removing the root keeps it. Never removed: a new file at the same
    /// path would be a second, independent lock.
    fn open_lock(&self) -> io::Result<File> {
        let mut path = self.root().as_os_str().to_os_string();
        path.push(".lock");
        let path = PathBuf::from(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        open_kept(&path)
    }

    /// Sets the last use of `build()` or `merge_build()` to now; any other path is ignored.
    pub fn mark_used(&self, build: &Path) -> io::Result<()> {
        match self.mark(build) {
            Some(mark) => open_kept(&mark)?.set_modified(SystemTime::now()),
            None => Ok(()),
        }
    }

    /// `None` when there is no mark; a mark that cannot be read is an error.
    pub fn last_used(&self, build: &Path) -> io::Result<Option<SystemTime>> {
        let Some(mark) = self.mark(build) else {
            return Ok(None);
        };
        match fs::metadata(mark) {
            Ok(data) => data.modified().map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The mark lies in the root, out of reach of the gate steps that write a build folder.
    fn mark(&self, build: &Path) -> Option<PathBuf> {
        if build != self.build() && build != self.merge_build() {
            return None;
        }
        let mut name = build.file_name()?.to_os_string();
        name.push(".used");
        Some(self.root().join(name))
    }
}

/// Opens for writing, making the file if it is missing and keeping what it holds.
fn open_kept(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::time::Duration;

    struct Temp(PathBuf);

    impl Temp {
        fn new(test: &str) -> Self {
            let name = format!("kapel-storeuse-{}-{test}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }

        fn store(&self) -> io::Result<ProjectStore> {
            ProjectStore::new(&self.0, OsStr::new("demo")).ok_or_else(|| io::Error::other("no store"))
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn removal_waits_for_every_user() -> io::Result<()> {
        let temp = Temp::new("lock");
        let store = temp.store()?;
        let first = store.lock_in_use()?;
        let second = store.lock_in_use()?;
        assert!(store.try_lock_for_removal()?.is_none());
        drop(first);
        assert!(store.try_lock_for_removal()?.is_none());
        drop(second);
        assert!(store.try_lock_for_removal()?.is_some());
        Ok(())
    }

    // In the two tests below the copy shares the open file description of the lock, exactly
    // like the handle that a forked child holds.
    #[test]
    fn a_dropped_use_lock_is_free_while_a_copy_of_its_handle_lives() -> io::Result<()> {
        let temp = Temp::new("copy-shared");
        let store = temp.store()?;
        let held = store.lock_in_use()?;
        let copy = held.0.try_clone()?;
        drop(held);
        assert!(store.try_lock_for_removal()?.is_some());
        drop(copy);
        Ok(())
    }

    #[test]
    fn a_dropped_removal_lock_is_free_while_a_copy_of_its_handle_lives() -> io::Result<()> {
        let temp = Temp::new("copy-removal");
        let store = temp.store()?;
        let held = store.try_lock_for_removal()?;
        let held = held.ok_or_else(|| io::Error::other("no lock"))?;
        let copy = held.0.try_clone()?;
        drop(held);
        assert!(store.try_lock_for_removal()?.is_some());
        drop(copy);
        Ok(())
    }

    #[test]
    fn the_lock_outlives_the_root() -> io::Result<()> {
        let temp = Temp::new("outside");
        let store = temp.store()?;
        let held = store.try_lock_for_removal()?;
        assert!(held.is_some());
        let mut name = store.root().as_os_str().to_os_string();
        name.push(".lock");
        let lock = PathBuf::from(name);
        assert!(lock.is_file());
        assert!(!lock.starts_with(store.root()));
        store.create()?;
        fs::remove_dir_all(store.root())?;
        assert!(lock.is_file());
        Ok(())
    }

    #[test]
    fn each_build_has_its_own_mark() -> io::Result<()> {
        let temp = Temp::new("mark");
        let store = temp.store()?;
        store.create()?;
        let (build, merge) = (store.build(), store.merge_build());
        assert_eq!(store.last_used(&build)?, None);
        // File times may be coarser than the clock.
        let before = SystemTime::now() - Duration::from_secs(5);
        store.mark_used(&build)?;
        assert!(store.last_used(&build)?.is_some_and(|used| used >= before));
        assert_eq!(store.last_used(&merge)?, None);
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        open_kept(&store.root().join("build.used"))?.set_modified(old)?;
        store.mark_used(&merge)?;
        assert_eq!(store.last_used(&build)?, Some(old));
        store.mark_used(&build)?;
        assert!(store.last_used(&build)?.is_some_and(|used| used >= before));
        Ok(())
    }

    #[test]
    fn a_foreign_path_has_no_mark() -> io::Result<()> {
        let temp = Temp::new("foreign");
        let store = temp.store()?;
        store.create()?;
        for foreign in [store.cargo_home(), temp.0.join("build")] {
            store.mark_used(&foreign)?;
            assert_eq!(store.last_used(&foreign)?, None);
        }
        // Only the cargo home and the two build folders: no mark file was made.
        assert_eq!(fs::read_dir(store.root())?.count(), 3);
        Ok(())
    }
}
