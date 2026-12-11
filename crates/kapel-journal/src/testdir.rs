//! Test-only temp folder guard: a thin wrapper over the shared `kapel_model::testdir::TestDir`.

use std::path::Path;

pub(crate) struct TestDir(kapel_model::testdir::TestDir);

impl TestDir {
    /// Makes a fresh unique folder named `<prefix>-<name>` by the shared helper.
    pub(crate) fn new(prefix: &str, name: &str) -> Self {
        match kapel_model::testdir::TestDir::new(&format!("{prefix}-{name}")) {
            Ok(dir) => Self(dir),
            Err(e) => panic!("test folder: {e}"),
        }
    }
}

impl std::ops::Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}
