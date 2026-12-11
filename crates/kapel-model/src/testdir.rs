//! Test helper: a fresh, empty, unique temp folder removed on drop.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// An empty folder under the temp folder, removed when dropped.
#[derive(Debug)]
pub struct TestDir {
    path: PathBuf,
}

impl TestDir {
    /// Make an empty folder named from the process id, a counter, the time and `name`.
    pub fn new(name: &str) -> std::io::Result<Self> {
        let count = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("kapel-{}-{count}-{nanos}-{name}", std::process::id()));
        if path.exists() {
            std::fs::remove_dir_all(&path)?;
        }
        std::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }
}

impl Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_calls_give_different_empty_paths() -> std::io::Result<()> {
        let a = TestDir::new("same")?;
        let b = TestDir::new("same")?;
        assert_ne!(*a, *b);
        assert_eq!(std::fs::read_dir(&*a)?.count(), 0);
        assert_eq!(std::fs::read_dir(&*b)?.count(), 0);
        Ok(())
    }

    #[test]
    fn old_leftover_does_not_appear() -> std::io::Result<()> {
        let old = std::env::temp_dir().join(format!("kapel-{}-leftover", std::process::id()));
        std::fs::create_dir_all(&old)?;
        std::fs::write(old.join("stale.txt"), "x")?;
        let dir = TestDir::new("leftover")?;
        assert_eq!(std::fs::read_dir(&*dir)?.count(), 0);
        std::fs::remove_dir_all(&old)
    }

    #[test]
    fn folder_is_removed_on_drop() -> std::io::Result<()> {
        let dir = TestDir::new("drop")?;
        let path = dir.to_path_buf();
        assert!(path.is_dir());
        drop(dir);
        assert!(!path.exists());
        Ok(())
    }
}
