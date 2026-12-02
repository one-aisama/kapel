//! Cleans the project stores of the build folder at most once an hour while `kapel serve` runs (R-077).

use kapel_journal::Recorded;
use kapel_metrics::settings::Settings;
use kapel_project::archive::archived;
use kapel_project::registry::registry;
use kapel_runs::cleanup::{DEFAULT_UNUSED_BUILD_DAYS, clean_stores};
use kapel_runs::list::RunList;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const EVERY: Duration = Duration::from_secs(3600);

/// Cleans the stores under one data home.
pub struct Cleaner {
    data_home: PathBuf,
    last: Option<SystemTime>,
}

impl Cleaner {
    pub fn new(data_home: PathBuf) -> Self {
        Self { data_home, last: None }
    }

    /// Cleans at once the first time and then when an hour has passed; the live stores are those of the served
    /// project unless archived and of every registered project not archived. Problems go to stderr.
    pub fn tick(&mut self, events: &[Recorded], served: &str, settings: &Settings, now: SystemTime) {
        let due = self
            .last
            .is_none_or(|last| now.duration_since(last).is_ok_and(|passed| passed >= EVERY));
        if !due {
            return;
        }
        self.last = Some(now);
        let mut live: Vec<String> = registry(events).into_iter().map(|reg| reg.card.name).collect();
        live.push(served.to_string());
        live.retain(|name| !archived(name, events));
        let days = settings.get("unused_build_days").unwrap_or(DEFAULT_UNUSED_BUILD_DAYS);
        match clean_stores(&self.data_home, &live, &RunList::default(), days, now) {
            Err(error) => eprintln!("kapel serve: cleaning the stores: {error}"),
            Ok(cleaned) => cleaned
                .failed
                .iter()
                .for_each(|(path, error)| eprintln!("kapel serve: removing {}: {error}", path.display())),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::wire_register::register_event;
    use kapel_core::core::Core;
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::archive::archive_project;
    use kapel_project::card::ProjectKind;
    use kapel_runs::store::ProjectStore;
    use std::ffi::OsStr;

    fn who(role: Role) -> Who {
        Who {
            role,
            session: None,
            env: None,
            model: None,
        }
    }

    fn store(home: &std::path::Path, key: &str) -> std::io::Result<PathBuf> {
        let store = ProjectStore::new(home, OsStr::new(key)).ok_or(std::io::ErrorKind::InvalidInput)?;
        store.create()?;
        Ok(store.root().to_path_buf())
    }

    #[test]
    fn stores_are_cleaned_by_the_journal_at_most_once_an_hour() {
        let dir = std::env::temp_dir().join(format!("kapel-cleaning-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let (_, event) = register_event(core.events_after(0), "demo", ProjectKind::Existing, who(Role::Program))
            .unwrap()
            .unwrap();
        core.record(event).unwrap();
        let home = dir.join("data");
        let (demo, other) = (store(&home, "demo").unwrap(), store(&home, "other").unwrap());
        let (settings, now) = (Settings::default(), SystemTime::now());
        let mut cleaner = Cleaner::new(home.clone());
        cleaner.tick(core.events_after(0), "demo", &settings, now);
        assert!(demo.exists() && !other.exists());
        let again = store(&home, "other").unwrap();
        cleaner.tick(core.events_after(0), "demo", &settings, now + Duration::from_secs(3599));
        assert!(again.exists());
        let event = archive_project("demo", core.events_after(0), who(Role::Owner)).unwrap();
        core.record(event).unwrap();
        cleaner.tick(core.events_after(0), "demo", &settings, now + Duration::from_secs(3600));
        assert!(!demo.exists() && !again.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
