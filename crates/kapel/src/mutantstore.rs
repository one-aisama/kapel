//! The judgment store of the mutants as a JSON file, loaded and replaced whole (R-056, R-055).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use kapel_code::judgments::JudgmentStore;

/// The store kept at `path`; a missing file is an empty store.
pub fn load(path: &Path) -> Result<JudgmentStore, String> {
    let failed = |error: String| format!("judgment store {}: {error}", path.display());
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| failed(error.to_string())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(JudgmentStore::default()),
        Err(error) => Err(failed(error.to_string())),
    }
}

/// Replaces the file at `path` with `store`; a file that cannot be loaded is left as it is.
pub fn save(path: &Path, store: &JudgmentStore) -> Result<(), String> {
    load(path)?;
    let failed = |error: String| format!("judgment store {} not saved: {error}", path.display());
    let bytes = serde_json::to_vec(store).map_err(|error| failed(error.to_string()))?;
    replace(path, &bytes).map_err(|error| failed(error.to_string()))
}

/// Writes a new file beside `path`, syncs it and renames it over `path`, so a stopped write
/// never leaves `path` cut off.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let part = path.with_extension(format!("{}-{call}.part", process::id()));
    let mut file = File::create_new(&part)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    // Closed before the rename and the removal: Windows may refuse them on an open file.
    drop(file);
    let replaced = written.and_then(|()| fs::rename(&part, path));
    if replaced.is_err() {
        // The first error is the one to report, so a failed removal is ignored.
        drop(fs::remove_file(&part));
    }
    replaced
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_code::judgments::Judgment;

    #[test]
    fn a_missing_file_is_empty_and_a_save_replaces_the_file_whole() -> Result<(), String> {
        let text = |error: io::Error| error.to_string();
        let dir = TestDir::new("kapel-mutantstore", "replace").map_err(text)?;
        let path = dir.join("judgments.json");
        let mut store = load(&path)?;
        assert_eq!(store.judgment("a"), None);
        store.record("a".to_owned(), Judgment::Killed);
        save(&path, &store)?;
        let old = fs::read(&path).map_err(text)?;
        // A second name of the old file: a write in place would change it too.
        fs::hard_link(&path, dir.join("old")).map_err(text)?;
        store.record("b".to_owned(), Judgment::Survived);
        save(&path, &store)?;
        let found = load(&path)?;
        assert_eq!(found.judgment("a"), Some(Judgment::Killed));
        assert_eq!(found.judgment("b"), Some(Judgment::Survived));
        assert_eq!(fs::read(dir.join("old")).map_err(text)?, old);
        assert_eq!(fs::read_dir(&*dir).map_err(text)?.count(), 2);
        Ok(())
    }

    #[test]
    fn an_unreadable_file_is_an_error_and_is_never_overwritten() -> io::Result<()> {
        let dir = TestDir::new("kapel-mutantstore", "unreadable")?;
        let path = dir.join("judgments.json");
        for bytes in [&b""[..], b"{\"judgments\":{", b"\xff"] {
            fs::write(&path, bytes)?;
            assert!(load(&path).is_err());
            assert!(save(&path, &JudgmentStore::default()).is_err());
            assert_eq!(fs::read(&path)?, bytes);
        }
        // A folder in the place of the file cannot be read either.
        assert!(load(&dir).is_err());
        assert!(save(&dir, &JudgmentStore::default()).is_err());
        assert_eq!(fs::read_dir(&*dir)?.count(), 1);
        Ok(())
    }
}
