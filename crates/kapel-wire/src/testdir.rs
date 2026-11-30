//! Test-only temp folder guard that removes the folder when dropped.

use std::path::{Path, PathBuf};

pub(crate) struct TestDir(PathBuf);

impl TestDir {
    /// Makes `<temp>/kapel-wire-<module>-<pid>-<name>`, emptied first so a stale run cannot leak in.
    pub(crate) fn new(module: &str, name: &str) -> std::io::Result<Self> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-{module}-{}-{name}", std::process::id()));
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
    fn folder_lives_as_long_as_the_guard() -> std::io::Result<()> {
        let dir = TestDir::new("testdir", "lives")?;
        let path = dir.to_path_buf();
        std::fs::write(dir.join("file"), "x")?;
        assert!(path.is_dir());
        drop(dir);
        assert!(!path.exists());
        Ok(())
    }
}
