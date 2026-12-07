//! The project store keeps the last fetched advisory and registry lists (R-158).

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

fn place(store: &Path, name: &str) -> PathBuf {
    store.join("lists").join(name)
}

/// Saves the fetched `list` as `<store>/lists/<name>`: a reader sees the old or the new whole file.
pub fn keep(list: &Path, store: &Path, name: &str) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let bytes = fs::read(list)?;
    let path = place(store, name);
    fs::create_dir_all(store.join("lists"))?;
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let draft = place(store, &format!("{name}.{}-{number}.new", std::process::id()));
    // A leftover or a planted link at the draft path is removed, never followed.
    drop(fs::remove_file(&draft));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&draft)?;
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    let saved = written.and_then(|()| fs::rename(&draft, &path));
    if saved.is_err() {
        drop(fs::remove_file(&draft));
    }
    saved.map(|()| path)
}

/// The kept list `name`, if it is a regular file (no link) at most 7 days old at `now`. A file
/// dated after `now` has no known age and is not given.
pub fn kept(store: &Path, name: &str, now: SystemTime) -> Option<PathBuf> {
    let path = place(store, name);
    let meta = fs::symlink_metadata(&path).ok()?;
    let age = now.duration_since(meta.modified().ok()?).ok()?;
    (meta.is_file() && age <= MAX_AGE).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kapel-listkeep-{test}-{}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).unwrap_or_default();
        fs::write(dir.join("fetched"), "new").unwrap_or_default();
        dir
    }

    fn modified(path: &Path) -> SystemTime {
        let meta = fs::metadata(path).and_then(|meta| meta.modified());
        meta.unwrap_or(SystemTime::UNIX_EPOCH)
    }

    #[test]
    fn a_fresh_list_is_given_and_an_old_one_is_not() {
        let dir = store("age");
        let path = keep(&dir.join("fetched"), &dir, "advisory.txt").unwrap_or_default();
        assert_eq!(path, dir.join("lists/advisory.txt"));
        assert_eq!(fs::read_to_string(&path).unwrap_or_default(), "new");
        let limit = modified(&path) + MAX_AGE;
        assert_eq!(kept(&dir, "advisory.txt", limit), Some(path));
        let later = limit + Duration::from_secs(1);
        assert_eq!(kept(&dir, "advisory.txt", later), None);
    }

    #[test]
    fn an_absent_list_is_not_given() {
        let dir = store("absent");
        assert_eq!(kept(&dir, "registry.txt", SystemTime::now()), None);
        assert!(keep(&dir.join("missing"), &dir, "registry.txt").is_err());
        assert_eq!(kept(&dir, "registry.txt", SystemTime::now()), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_given_and_keep_replaces_it() {
        let dir = store("link");
        let path = dir.join("lists/advisory.txt");
        fs::create_dir_all(dir.join("lists")).unwrap_or_default();
        fs::write(dir.join("victim"), "old").unwrap_or_default();
        std::os::unix::fs::symlink(dir.join("victim"), &path).unwrap_or_default();
        let now = modified(&dir.join("victim")) + Duration::from_secs(60);
        assert_eq!(kept(&dir, "advisory.txt", now), None);
        assert!(keep(&dir.join("fetched"), &dir, "advisory.txt").is_ok());
        assert_eq!(fs::read_to_string(&path).unwrap_or_default(), "new");
        assert_eq!(fs::read_to_string(dir.join("victim")).unwrap_or_default(), "old");
    }
}
