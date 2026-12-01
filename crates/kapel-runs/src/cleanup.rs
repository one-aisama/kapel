//! Store cleaning: removes the stores that no live project names (R-077).

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::store::ProjectStore;

/// What one cleaning removed, and what it failed to remove with the error text.
#[derive(Debug, Default)]
pub struct Cleaned {
    pub removed: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, String)>,
}

/// `live` are the keys of all registered and not archived projects. The store of any other
/// project is removed, unless somebody holds its lock. A relative `data_home` removes
/// nothing. An error means the projects folder cannot be listed.
pub fn clean_stores(data_home: &Path, live: &[String]) -> io::Result<Cleaned> {
    let mut cleaned = Cleaned::default();
    // Without this a relative path would give no live root, so every store would look gone.
    if !data_home.is_absolute() {
        return Ok(cleaned);
    }
    let kept: BTreeSet<PathBuf> = live
        .iter()
        .filter_map(|key| ProjectStore::new(data_home, OsStr::new(key)))
        .map(|store| store.root().to_path_buf())
        .collect();
    let entries = match fs::read_dir(data_home.join("kapel").join("projects")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(cleaned),
        Err(error) => return Err(error),
    };
    // Listed in full first, so a listing error never loses the report of a removal.
    let roots: io::Result<Vec<PathBuf>> = entries.map(|entry| Ok(entry?.path())).collect();
    for root in roots? {
        let real_folder = fs::symlink_metadata(&root).is_ok_and(|data| data.is_dir());
        if !real_folder || !is_store_name(&root) || kept.contains(&root) {
            continue;
        }
        let store = ProjectStore::at(root.clone());
        // The lock is held until the end of this turn of the loop.
        let removal = store.try_lock_for_removal().and_then(|lock| match lock {
            Some(_held) => fs::remove_dir_all(&root).map(|()| true),
            None => Ok(false),
        });
        match removal {
            Ok(true) => cleaned.removed.push(root),
            Ok(false) => {}
            Err(error) => cleaned.failed.push((root, error.to_string())),
        }
    }
    Ok(cleaned)
}

/// A name, a dash and the 16 lowercase hex digits of the key's hash.
fn is_store_name(root: &Path) -> bool {
    let name = root.file_name().and_then(OsStr::to_str);
    let hash = name.and_then(|name| name.rsplit_once('-')).map(|(_, hash)| hash);
    let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    hash.is_some_and(|hash| hash.len() == 16 && hash.bytes().all(hex))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(test: &str) -> Self {
            let name = format!("kapel-cleanup-{}-{test}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }

        fn made(&self, key: &str) -> io::Result<ProjectStore> {
            let store = ProjectStore::new(&self.0, OsStr::new(key));
            let store = store.ok_or_else(|| io::Error::other("no store"))?;
            store.create()?;
            Ok(store)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn a_gone_store_is_removed_and_a_live_one_kept() -> io::Result<()> {
        let temp = Temp::new("gone");
        let (gone, live) = (temp.made("gone")?, temp.made("live")?);
        let cleaned = clean_stores(&temp.0, &["live".to_owned()])?;
        assert_eq!(cleaned.removed, [gone.root()]);
        assert!(cleaned.failed.is_empty());
        assert!(!gone.root().exists());
        assert!(live.build().is_dir());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_entry_and_foreign_entries_are_left() -> io::Result<()> {
        let temp = Temp::new("foreign");
        let target = temp.0.join("target");
        fs::create_dir_all(&target)?;
        fs::write(target.join("kept"), "kept")?;
        let projects = temp.0.join("kapel").join("projects");
        let foreign = ["notes", "a-0123456789abcde", "a-0123456789ABCDEF"];
        for name in foreign {
            fs::create_dir_all(projects.join(name))?;
        }
        let link = projects.join("link-0123456789abcdef");
        std::os::unix::fs::symlink(&target, &link)?;
        let file = projects.join("file-0123456789abcdef");
        fs::write(&file, "kept")?;
        let cleaned = clean_stores(&temp.0, &[])?;
        assert!(cleaned.removed.is_empty() && cleaned.failed.is_empty());
        assert!(foreign.iter().all(|name| projects.join(name).is_dir()));
        assert!(link.is_symlink() && file.is_file());
        assert!(target.join("kept").is_file());
        Ok(())
    }
}
