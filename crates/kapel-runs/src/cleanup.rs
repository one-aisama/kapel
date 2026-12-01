//! Store cleaning: removes gone projects' stores and live projects' unused builds (R-077).

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::list::RunList;
use crate::store::ProjectStore;

/// The default of the setting: after how many unused days a build folder is removed.
pub const DEFAULT_UNUSED_BUILD_DAYS: u64 = 7;

/// What one cleaning removed, and what it failed to remove with the error text.
#[derive(Debug, Default)]
pub struct Cleaned {
    pub removed: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, String)>,
}

/// `live` are the keys of all registered and not archived projects. The store of any other
/// project is removed, unless a run of it is started or somebody holds its lock. Under the same
/// two conditions a live store loses each build folder unused for more than `unused_days` before
/// `now`. A relative `data_home` removes nothing. An error means the projects folder cannot be
/// listed.
pub fn clean_stores(
    data_home: &Path,
    live: &[String],
    running: &RunList,
    unused_days: u64,
    now: SystemTime,
) -> io::Result<Cleaned> {
    let mut cleaned = Cleaned::default();
    // Without this a relative path would give no live root, so every store would look gone.
    if !data_home.is_absolute() {
        return Ok(cleaned);
    }
    let root_of = |key: &String| {
        let store = ProjectStore::new(data_home, OsStr::new(key))?;
        Some(store.root().to_path_buf())
    };
    let live: BTreeSet<PathBuf> = live.iter().filter_map(root_of).collect();
    let started = running.running.values().map(|(run, _)| &run.project.0);
    let started: BTreeSet<PathBuf> = started.filter_map(root_of).collect();
    let unused = Duration::from_secs(unused_days.saturating_mul(86_400));
    let entries = match fs::read_dir(data_home.join("kapel").join("projects")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(cleaned),
        Err(error) => return Err(error),
    };
    // Listed in full first, so a listing error never loses the report of a removal.
    let roots: io::Result<Vec<PathBuf>> = entries.map(|entry| Ok(entry?.path())).collect();
    for root in roots? {
        let real_folder = fs::symlink_metadata(&root).is_ok_and(|data| data.is_dir());
        if !real_folder || !is_store_name(&root) || started.contains(&root) {
            continue;
        }
        let store = ProjectStore::at(root.clone());
        if live.contains(&root) {
            clean_builds(&store, unused, now, &mut cleaned);
            continue;
        }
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

/// Judges the two build folders of a live store one by one, under its removal lock.
fn clean_builds(store: &ProjectStore, unused: Duration, now: SystemTime, cleaned: &mut Cleaned) {
    // The lock is held until the function returns.
    let _held = match store.try_lock_for_removal() {
        Ok(Some(held)) => held,
        Ok(None) => return,
        Err(error) => {
            let root = store.root().to_path_buf();
            cleaned.failed.push((root, error.to_string()));
            return;
        }
    };
    for build in [store.build(), store.merge_build()] {
        if !fs::symlink_metadata(&build).is_ok_and(|data| data.is_dir()) {
            continue;
        }
        match remove_if_unused(store, &build, unused, now) {
            Ok(true) => cleaned.removed.push(build),
            Ok(false) => {}
            Err(error) => cleaned.failed.push((build, error.to_string())),
        }
    }
}

/// True when the folder was removed. A folder without a mark gets one: its age starts now.
fn remove_if_unused(store: &ProjectStore, build: &Path, unused: Duration, now: SystemTime) -> io::Result<bool> {
    let Some(used) = store.last_used(build)? else {
        store.mark_used(build)?;
        return Ok(false);
    };
    // A mark later than `now` gives an error here, which keeps the folder.
    let old = now.duration_since(used).is_ok_and(|age| age > unused);
    if old {
        fs::remove_dir_all(build)?;
    }
    Ok(old)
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
    use crate::list::Run;
    use crate::run::{ProjectId, Requirements, RunId, RunKind};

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
        let cleaned = clean_stores(&temp.0, &["live".to_owned()], &RunList::default(), 7, SystemTime::now())?;
        assert_eq!(cleaned.removed, [gone.root()]);
        assert!(cleaned.failed.is_empty());
        assert!(!gone.root().exists());
        assert!(live.build().is_dir());
        Ok(())
    }

    #[test]
    fn a_started_run_keeps_its_store_and_a_waiting_one_does_not() -> io::Result<()> {
        let temp = Temp::new("running");
        let (started, waiting) = (temp.made("started")?, temp.made("waiting")?);
        let mut list = RunList::default();
        for (id, project) in [(1, "started"), (2, "waiting")] {
            list.enqueue(Run {
                id: RunId(id),
                project: ProjectId(project.to_owned()),
                kind: RunKind::Short,
                requirements: Requirements::default(),
                enqueued_at: id,
            });
        }
        assert!(list.start(RunId(1), "d1").is_ok());
        let cleaned = clean_stores(&temp.0, &[], &list, 7, SystemTime::now())?;
        assert_eq!(cleaned.removed, [waiting.root()]);
        assert!(cleaned.failed.is_empty());
        assert!(started.build().is_dir());
        Ok(())
    }

    #[test]
    fn a_locked_store_is_kept() -> io::Result<()> {
        let temp = Temp::new("locked");
        let store = temp.made("gone")?;
        let _held = store.lock_in_use()?;
        let cleaned = clean_stores(&temp.0, &[], &RunList::default(), 7, SystemTime::now())?;
        assert!(cleaned.removed.is_empty() && cleaned.failed.is_empty());
        assert!(store.build().is_dir());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_inside_a_removed_build_keeps_its_target() -> io::Result<()> {
        let temp = Temp::new("inside");
        let target = temp.0.join("target");
        fs::create_dir_all(&target)?;
        fs::write(target.join("kept"), "kept")?;
        let store = temp.made("gone")?;
        std::os::unix::fs::symlink(&target, store.build().join("out"))?;
        let cleaned = clean_stores(&temp.0, &[], &RunList::default(), 7, SystemTime::now())?;
        assert_eq!(cleaned.removed, [store.root()]);
        assert!(target.join("kept").is_file());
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
        let cleaned = clean_stores(&temp.0, &[], &RunList::default(), 7, SystemTime::now())?;
        assert!(cleaned.removed.is_empty() && cleaned.failed.is_empty());
        assert!(foreign.iter().all(|name| projects.join(name).is_dir()));
        assert!(link.is_symlink() && file.is_file());
        assert!(target.join("kept").is_file());
        Ok(())
    }

    /// Marks the build folder as last used at `time`.
    fn used_at(store: &ProjectStore, build: &Path, time: SystemTime) -> io::Result<()> {
        store.mark_used(build)?;
        let mut mark = build.as_os_str().to_os_string();
        mark.push(".used");
        fs::File::options().write(true).open(mark)?.set_modified(time)
    }

    #[test]
    fn each_build_of_a_live_store_is_judged_alone() -> io::Result<()> {
        let temp = Temp::new("alone");
        let store = temp.made("live")?;
        let (live, now) = (["live".to_owned()], SystemTime::now());
        let days_ago = |days: u64| now - Duration::from_secs(days * 86_400);
        let (build, merge) = (store.build(), store.merge_build());
        for (old, young) in [(&build, &merge), (&merge, &build)] {
            store.create()?;
            used_at(&store, old, days_ago(8))?;
            used_at(&store, young, days_ago(6))?;
            let cleaned = clean_stores(&temp.0, &live, &RunList::default(), 7, now)?;
            assert_eq!(cleaned.removed, std::slice::from_ref(old));
            assert!(cleaned.failed.is_empty());
            assert!(!old.exists() && young.is_dir());
            assert!(store.cargo_home().join("registry").is_dir());
        }
        Ok(())
    }

    #[test]
    fn the_exact_limit_and_a_future_mark_keep_a_build() -> io::Result<()> {
        let temp = Temp::new("limit");
        let store = temp.made("live")?;
        let live = ["live".to_owned()];
        let used = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let builds = [store.build(), store.merge_build()];
        for build in &builds {
            used_at(&store, build, used)?;
        }
        let limit = used + Duration::from_secs(DEFAULT_UNUSED_BUILD_DAYS * 86_400);
        for now in [used - Duration::from_secs(1), limit] {
            let cleaned = clean_stores(&temp.0, &live, &RunList::default(), 7, now)?;
            assert!(cleaned.removed.is_empty() && cleaned.failed.is_empty());
        }
        let past = limit + Duration::from_secs(1);
        let cleaned = clean_stores(&temp.0, &live, &RunList::default(), 7, past)?;
        assert_eq!(cleaned.removed, builds);
        assert!(store.cargo_home().join("registry").is_dir());
        Ok(())
    }

    #[test]
    fn a_build_without_a_mark_is_kept_and_marked() -> io::Result<()> {
        let temp = Temp::new("unmarked");
        let store = temp.made("live")?;
        let later = SystemTime::now() + Duration::from_secs(100 * 86_400);
        let cleaned = clean_stores(&temp.0, &["live".to_owned()], &RunList::default(), 7, later)?;
        assert!(cleaned.removed.is_empty() && cleaned.failed.is_empty());
        for build in [store.build(), store.merge_build()] {
            assert!(build.is_dir());
            assert!(store.last_used(&build)?.is_some());
        }
        Ok(())
    }

    #[test]
    fn a_running_project_and_a_locked_store_keep_old_builds() -> io::Result<()> {
        let temp = Temp::new("busy");
        let (running, locked) = (temp.made("running")?, temp.made("locked")?);
        for store in [&running, &locked] {
            used_at(store, &store.build(), SystemTime::UNIX_EPOCH)?;
            used_at(store, &store.merge_build(), SystemTime::UNIX_EPOCH)?;
        }
        let mut list = RunList::default();
        list.enqueue(Run {
            id: RunId(1),
            project: ProjectId("running".to_owned()),
            kind: RunKind::Short,
            requirements: Requirements::default(),
            enqueued_at: 1,
        });
        assert!(list.start(RunId(1), "d1").is_ok());
        let _held = locked.lock_in_use()?;
        let live = ["running".to_owned(), "locked".to_owned()];
        let cleaned = clean_stores(&temp.0, &live, &list, 7, SystemTime::now())?;
        assert!(cleaned.removed.is_empty() && cleaned.failed.is_empty());
        for store in [running, locked] {
            assert!(store.build().is_dir() && store.merge_build().is_dir());
        }
        Ok(())
    }
}
