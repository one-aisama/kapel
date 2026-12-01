//! Per-project store: the folders of one project on this device (R-077).

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The folders of one project: its cargo home and build folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectStore {
    root: PathBuf,
}

impl ProjectStore {
    /// `project` is a project key, a name or a path. `data_home` must be absolute.
    pub fn new(data_home: &Path, project: &OsStr) -> Option<Self> {
        // An empty path is not absolute either.
        if !data_home.is_absolute() || project.is_empty() {
            return None;
        }
        let last = Path::new(project).file_name().unwrap_or_default();
        let safe = |c: char| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        };
        let name: String = last.to_string_lossy().chars().map(safe).take(40).collect();
        let folder = format!("{name}-{:016x}", fnv1a(project.as_encoded_bytes()));
        Some(Self {
            root: data_home.join("kapel").join("projects").join(folder),
        })
    }

    /// The store whose root folder is already on disk.
    pub(crate) fn at(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn cargo_home(&self) -> PathBuf {
        self.root.join("cargo")
    }

    pub fn build(&self) -> PathBuf {
        self.root.join("build")
    }

    /// The merge gate's own build folder, which the unit gates never write.
    pub fn merge_build(&self) -> PathBuf {
        self.root.join("merge-build")
    }

    /// Makes the missing folders; refuses, before making any, when one of them is a symlink.
    pub fn create(&self) -> io::Result<()> {
        let cargo = self.cargo_home();
        let (build, merge) = (self.build(), self.merge_build());
        let leaves = [cargo.join("registry"), cargo.join("git"), build, merge];
        let parents = [self.root.clone(), cargo];
        if let Some(link) = parents.iter().chain(&leaves).find(|folder| folder.is_symlink()) {
            let message = format!("a project store folder is a symlink: {}", link.display());
            return Err(io::Error::other(message));
        }
        leaves.iter().try_for_each(fs::create_dir_all)
    }
}

/// FNV-1a 64: stable across runs and Rust versions, unlike the std hashers.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(test: &str) -> Self {
            let name = format!("kapel-store-{}-{test}", std::process::id());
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
    fn the_root_follows_the_whole_key() {
        let data = std::env::temp_dir();
        let root = |key: &str| ProjectStore::new(&data, OsStr::new(key)).map(|store| store.root);
        assert_ne!(root("one/app"), root("two/app"));
        assert_eq!(root("one/app"), root("one/app"));
        // The published FNV-1a 64 value of "a".
        let expected = data.join("kapel").join("projects").join("a-af63dc4c8601ec8c");
        assert_eq!(root("a"), Some(expected));
        let long = format!("x/my.app {}", "z".repeat(40));
        let cut = format!("my_app_{}-", "z".repeat(33));
        let folder = root(&long).and_then(|path| path.file_name().map(OsStr::to_os_string));
        let folder = folder.unwrap_or_default().to_string_lossy().into_owned();
        assert!(folder.starts_with(&cut), "{folder}");
        assert_eq!(folder.len(), cut.len() + 16);
    }

    #[test]
    fn bad_data_home_or_empty_key_gives_none() {
        for data in ["", "data"] {
            assert_eq!(ProjectStore::new(Path::new(data), OsStr::new("demo")), None);
        }
        assert_eq!(ProjectStore::new(&std::env::temp_dir(), OsStr::new("")), None);
    }

    #[test]
    fn create_makes_the_folders_and_keeps_the_build() -> io::Result<()> {
        let temp = Temp::new("create");
        let store = temp.store()?;
        store.create()?;
        let kept = store.build().join("kept");
        fs::write(&kept, "built")?;
        store.create()?;
        assert!(store.cargo_home().join("registry").is_dir());
        assert!(store.cargo_home().join("git").is_dir());
        assert!(store.merge_build().is_dir());
        assert_eq!(fs::read_to_string(kept)?, "built");
        Ok(())
    }

    #[test]
    fn the_merge_build_is_apart_from_the_build() -> io::Result<()> {
        let store = Temp::new("apart").store()?;
        let (build, merge) = (store.build(), store.merge_build());
        assert!(!build.starts_with(&merge));
        assert!(!merge.starts_with(&build));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_at_build_is_refused() -> io::Result<()> {
        let temp = Temp::new("link");
        let store = temp.store()?;
        fs::create_dir_all(store.root())?;
        std::os::unix::fs::symlink(&temp.0, store.build())?;
        assert!(store.create().is_err());
        assert!(!store.cargo_home().exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_at_merge_build_is_refused() -> io::Result<()> {
        let temp = Temp::new("merge-link");
        let store = temp.store()?;
        fs::create_dir_all(store.root())?;
        std::os::unix::fs::symlink(&temp.0, store.merge_build())?;
        assert!(store.create().is_err());
        assert!(!store.cargo_home().exists());
        assert!(!store.build().exists());
        Ok(())
    }
}
