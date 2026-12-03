//! The unit folder remover: runs the due removals on the core off the turn, journals and retries them (R-015, R-072, R-077).

use std::collections::BTreeMap;
use std::path::PathBuf;

use kapel_core::core::{Core, CoreError};
use kapel_metrics::settings::Settings;

use crate::coreremove::remove_unit_folders;
use crate::offturn::Pending;
use crate::unitgone::{Removal, due, removed_event};

/// The removed folder names, or why the removal failed.
type Outcome = Result<Vec<String>, String>;

/// What the remover remembers about one due removal.
struct Track {
    removal: Removal,
    running: bool,
    /// No new job before this time; `u64::MAX` after a success that found nothing.
    not_before: u64,
    /// The failure printed last.
    reason: String,
}

/// Removes the folders of the finished units of a project on the core.
pub struct Remover {
    units: PathBuf,
    pending: Pending<Outcome>,
    tracks: BTreeMap<String, Track>,
}

impl Remover {
    pub fn new(units: PathBuf) -> Remover {
        Remover {
            units,
            pending: Pending::new(),
            tracks: BTreeMap::new(),
        }
    }

    /// Journals the ended removals and starts the due ones; never waits for a job.
    pub fn tick(
        &mut self,
        core: &mut Core,
        project: &str,
        settings: &Settings,
        now_secs: u64,
    ) -> Result<(), CoreError> {
        let retry = settings.get("unit_folder_retry_secs").unwrap_or(300);
        // A failed write is returned only after every ended job is taken in: none stays running.
        let mut journaled = Ok(());
        for (key, done) in self.pending.finished() {
            let Some(track) = self.tracks.get_mut(&key) else {
                continue;
            };
            track.running = false;
            let Removal { unit, device } = &track.removal;
            match done.unwrap_or_else(|| Err("the removal job gave no result".to_string())) {
                Ok(folders) if folders.is_empty() => track.not_before = u64::MAX,
                Ok(folders) => {
                    let event = removed_event(project, unit, device, &folders);
                    journaled = journaled.and(core.record(event).map(|_| ()));
                    self.tracks.remove(&key);
                }
                Err(reason) => {
                    track.not_before = now_secs.saturating_add(retry);
                    if track.reason != reason {
                        eprintln!("kapel serve: removing the folders of {unit} on {device}: {reason}");
                        track.reason = reason;
                    }
                }
            }
        }
        journaled?;
        // Removals on other devices than this core are left alone here.
        let due: BTreeMap<String, Removal> = due(core.events_after(0), project)
            .into_iter()
            .filter(|removal| removal.device == "local")
            .map(|removal| (removal.unit.clone(), removal))
            .collect();
        // What is no longer due is forgotten, so a unit that is finished again is looked at again.
        self.tracks.retain(|key, track| track.running || due.contains_key(key));
        for (key, removal) in due {
            if (self.tracks.get(&key)).is_some_and(|t| t.running || now_secs < t.not_before) {
                continue;
            }
            let (units, unit) = (self.units.clone(), removal.unit.clone());
            if self
                .pending
                .start(&key, Box::new(move || remove_unit_folders(&units, &unit)))
            {
                let track = self.tracks.entry(key).or_insert(Track {
                    removal,
                    running: false,
                    not_before: 0,
                    reason: String::new(),
                });
                track.running = true;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recover::program_event;
    use crate::testdir::TestDir;
    use crate::unitgone::FOLDERS_REMOVED;
    use kapel_journal::state::STATUS_KIND;
    use serde_json::json;
    use std::time::{Duration, Instant};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Ticks until no job runs.
    fn settle(remover: &mut Remover, core: &mut Core) -> R {
        let start = Instant::now();
        loop {
            remover.tick(core, "proj-a", &Settings::default(), 10)?;
            if !remover.tracks.values().any(|track| track.running) {
                return Ok(());
            }
            assert!(start.elapsed() < Duration::from_secs(30), "a removal did not end");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_core_folders_of_a_merged_unit_go_once_even_after_a_restart() -> R {
        let dir = TestDir::new("kapel-remover", "local")?;
        let units = dir.join("units");
        std::fs::create_dir_all(units.join("U-1"))?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut merged = program_event("proj-a", STATUS_KIND, Some("U-1"));
        merged.data = Some(json!({"status": "merged"}));
        core.record(merged)?;
        settle(&mut Remover::new(units.clone()), &mut core)?;
        assert!(!units.join("U-1").exists());
        let removed: Vec<_> = (core.events_after(0).iter().map(|recorded| recorded.event()))
            .filter(|event| event.kind == FOLDERS_REMOVED)
            .map(|event| (event.device.clone(), event.data.clone()))
            .collect();
        let expected = (Some("local".to_string()), Some(json!({"folders": ["U-1"]})));
        assert_eq!(removed, [expected]);
        let events = core.events_after(0).len();
        let mut restarted = Remover::new(units);
        settle(&mut restarted, &mut core)?;
        assert!(restarted.tracks.is_empty());
        assert_eq!(core.events_after(0).len(), events);
        Ok(())
    }
}
