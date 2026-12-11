//! Test-only temp folder guard that removes the folder when dropped.

use std::path::Path;

pub(crate) struct TestDir(kapel_model::testdir::TestDir);

impl TestDir {
    /// Makes a fresh empty folder named after the crate, `module` and `name`.
    pub(crate) fn new(module: &str, name: &str) -> std::io::Result<Self> {
        kapel_model::testdir::TestDir::new(&format!("wire-{module}-{name}")).map(Self)
    }
}

impl std::ops::Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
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
