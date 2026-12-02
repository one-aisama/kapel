//! Test-only temp folder guard that removes the folder when dropped.

use std::path::{Path, PathBuf};

pub(crate) struct TestDir(PathBuf);

impl TestDir {
    /// Makes `<temp>/<prefix>-<pid>-<name>`, emptied first so a stale run cannot leak in.
    pub(crate) fn new(prefix: &str, name: &str) -> std::io::Result<Self> {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl std::ops::Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_folder_is_empty_and_is_removed_on_drop() -> std::io::Result<()> {
        let first = TestDir::new("kapel-testdir", "empty")?;
        std::fs::write(first.join("file"), "x")?;
        let second = TestDir::new("kapel-testdir", "empty")?;
        let path = second.to_path_buf();
        assert!(path.is_dir() && !path.join("file").exists());
        drop(second);
        assert!(!path.exists());
        Ok(())
    }
}
