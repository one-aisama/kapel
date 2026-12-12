//! The unit folder remover: runs the due removals off the turn, journals and retries them (R-015, R-063, R-072, R-077).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use kapel_core::core::{Core, CoreError};
use kapel_metrics::settings::Settings;

use crate::coreremove::remove_unit_folders;
use crate::offturn::Pending;
use crate::remoteclone::RemoteRepo;
use crate::remoteremove::remove_remote_unit;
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
    /// Removed folder names not journaled yet; empty when none.
    removed: Vec<String>,
}

/// Removes the folders of the finished units of a project, on the core and on its ssh devices.
pub struct Remover {
    units: PathBuf,
    devices: BTreeMap<String, Arc<RemoteRepo>>,
    pending: Pending<Outcome>,
    tracks: BTreeMap<String, Track>,
}

impl Remover {
    /// `devices` holds the repository of each configured ssh device of the project, by device id.
    pub fn new(units: PathBuf, devices: BTreeMap<String, Arc<RemoteRepo>>) -> Remover {
        Remover {
            units,
            devices,
            pending: Pending::new(),
            tracks: BTreeMap::new(),
        }
    }

    /// Whether a removal runs or waits for its retry.
    pub(crate) fn waits(&self) -> bool {
        let pending = |t: &Track| t.running || !t.removed.is_empty() || t.not_before > 0 && t.not_before < u64::MAX;
        self.tracks.values().any(pending)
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
        for (key, done) in self.pending.finished() {
            let Some(track) = self.tracks.get_mut(&key) else {
                continue;
            };
            track.running = false;
            let Removal { unit, device } = &track.removal;
            match done.unwrap_or_else(|| Err("the removal job gave no result".to_string())) {
                Ok(folders) if folders.is_empty() => track.not_before = u64::MAX,
                Ok(folders) => track.removed = folders,
                Err(reason) => {
                    track.not_before = now_secs.saturating_add(retry);
                    if track.reason != reason {
                        eprintln!("kapel serve: removing the folders of {unit} on {device}: {reason}");
                        track.reason = reason;
                    }
                }
            }
        }
        // A result stays until it is written; the error is returned only after every one is tried,
        // and the early return keeps any new job from starting meanwhile.
        let mut journaled = Ok(());
        self.tracks.retain(|_, track| {
            if track.removed.is_empty() {
                return true;
            }
            let Removal { unit, device } = &track.removal;
            let event = removed_event(project, unit, device, &track.removed);
            let written = core.record(event).map(|_| ());
            let kept = written.is_err();
            journaled = std::mem::replace(&mut journaled, Ok(())).and(written);
            kept
        });
        journaled?;
        let due: BTreeMap<String, Removal> = due(core.events_after(0), project)
            .into_iter()
            .map(|removal| (format!("{}@{}", removal.unit, removal.device), removal))
            .collect();
        // What is no longer due is forgotten, so a unit that is finished again is looked at again.
        self.tracks.retain(|key, track| track.running || due.contains_key(key));
        for (key, removal) in due {
            if (self.tracks.get(&key)).is_some_and(|t| t.running || now_secs < t.not_before) {
                continue;
            }
            let unit = removal.unit.clone();
            let job: Box<dyn FnOnce() -> Outcome + Send> = if removal.device == "local" {
                let units = self.units.clone();
                Box::new(move || remove_unit_folders(&units, &unit))
            } else if let Some(remote) = self.devices.get(&removal.device) {
                let remote = remote.clone();
                Box::new(move || remove_remote_unit(&remote, &unit))
            } else {
                // A device that is not configured is left alone.
                continue;
            };
            if self.pending.start(&key, job) {
                let track = self.tracks.entry(key).or_insert(Track {
                    removal,
                    running: false,
                    not_before: 0,
                    reason: String::new(),
                    removed: Vec::new(),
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

    fn merged(core: &mut Core) -> R {
        let mut event = program_event("proj-a", STATUS_KIND, Some("U-1"));
        event.data = Some(json!({"status": "merged"}));
        core.record(event)?;
        Ok(())
    }

    /// The journaled removals as (device, data).
    fn removed(core: &Core) -> Vec<(Option<String>, Option<serde_json::Value>)> {
        (core.events_after(0).iter().map(|recorded| recorded.event()))
            .filter(|event| event.kind == FOLDERS_REMOVED)
            .map(|event| (event.device.clone(), event.data.clone()))
            .collect()
    }

    /// Ticks at `now` until no job runs.
    fn settle(remover: &mut Remover, core: &mut Core, settings: &Settings, now: u64) -> R {
        let start = Instant::now();
        loop {
            remover.tick(core, "proj-a", settings, now)?;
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
        merged(&mut core)?;
        let settings = Settings::default();
        let mut remover = Remover::new(units.clone(), BTreeMap::new());
        settle(&mut remover, &mut core, &settings, 10)?;
        assert!(!units.join("U-1").exists());
        let expected = (Some("local".to_string()), Some(json!({"folders": ["U-1"]})));
        assert_eq!(removed(&core), [expected]);
        let events = core.events_after(0).len();
        let mut restarted = Remover::new(units, BTreeMap::new());
        settle(&mut restarted, &mut core, &settings, 20)?;
        assert!(restarted.tracks.is_empty());
        assert_eq!(core.events_after(0).len(), events);
        Ok(())
    }

    #[test]
    fn a_removal_whose_record_fails_is_journaled_on_a_later_tick() -> R {
        let dir = TestDir::new("kapel-remover", "refused")?;
        let units = dir.join("units");
        std::fs::create_dir_all(units.join("U-1"))?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        merged(&mut core)?;
        let settings = Settings::default();
        let mut remover = Remover::new(units, BTreeMap::new());
        remover.tick(&mut core, "proj-a", &settings, 10)?;
        core.fail_journal_for_tests("disk full");
        assert!(settle(&mut remover, &mut core, &settings, 10).is_err());
        assert!(remover.tick(&mut core, "proj-a", &settings, 1000).is_err());
        assert!(!remover.tracks.values().any(|track| track.running));
        core.retry_journal()?;
        settle(&mut remover, &mut core, &settings, 1001)?;
        let expected = (Some("local".to_string()), Some(json!({"folders": ["U-1"]})));
        assert_eq!(removed(&core), [expected]);
        assert!(remover.tracks.is_empty());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn an_unreachable_device_is_retried_after_the_setting_and_then_journaled_once() -> R {
        use crate::remoteclone::tests::Fixture;
        use kapel_model::RunOutcome;
        use kapel_runs::run::RunId;
        use kapel_wire::runevents::{record_run_finished, record_run_started};

        let script = r#"echo x >> "$0.calls"; [ -e "$0.up" ] || exit 255; echo U-1"#;
        let fixture = Fixture::new("remover-remote", script);
        let mut core = Core::open(&fixture.0.join("j.jsonl"))?;
        for (run, device) in [(1, "dev-a"), (2, "dev-unknown")] {
            record_run_started(&mut core, "proj-a", RunId(run), "U-1", device)?;
            record_run_finished(&mut core, "proj-a", RunId(run), "U-1", Some(device), RunOutcome::Green)?;
        }
        merged(&mut core)?;
        let mut settings = Settings::default();
        settings.change("unit_folder_retry_secs", 50, "owner", "test", 0)?;
        let devices = BTreeMap::from([("dev-a".to_string(), Arc::new(fixture.remote()))]);
        let mut remover = Remover::new(fixture.0.join("units"), devices);
        let calls = || std::fs::read_to_string(fixture.0.join("ssh.calls")).map(|text| text.lines().count());
        settle(&mut remover, &mut core, &settings, 100)?;
        std::fs::write(fixture.0.join("ssh.up"), "")?;
        settle(&mut remover, &mut core, &settings, 149)?;
        assert_eq!((calls()?, removed(&core)), (1, Vec::new()));
        settle(&mut remover, &mut core, &settings, 150)?;
        settle(&mut remover, &mut core, &settings, 1000)?;
        let expected = (Some("dev-a".to_string()), Some(json!({"folders": ["U-1"]})));
        assert_eq!((calls()?, removed(&core)), (2, vec![expected]));
        assert!(!remover.tracks.contains_key("U-1@dev-unknown"));
        Ok(())
    }
}
