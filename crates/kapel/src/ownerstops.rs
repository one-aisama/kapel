//! What an owner action stopped and the run must stop too: sessions and queued units (R-134).

use std::collections::HashSet;
use std::mem::take;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::host::Host;

/// The numbers of the sessions to close and the units that left the merge queue.
type Pending = (Vec<String>, Vec<String>);

/// The stops waiting for the feed; every clone shares them.
#[derive(Clone, Default)]
pub struct OwnerStops(Arc<Mutex<Pending>>);

impl OwnerStops {
    /// The sessions whose processes the run must stop.
    pub fn close_sessions(&self, numbers: &[String]) {
        self.pending().0.extend_from_slice(numbers);
    }

    /// The units the run must drop from its merge queue.
    pub fn left_queue(&self, units: &[String]) {
        self.pending().1.extend_from_slice(units);
    }

    /// The pending session numbers and units; none stay pending.
    pub fn take(&self) -> (Vec<String>, Vec<String>) {
        take(&mut *self.pending())
    }

    /// Closes the pending sessions, remembers them as stopped and holds the pending units no longer.
    pub(crate) fn apply(&self, host: &Host, stopped: &mut HashSet<String>, held: &mut HashSet<String>) {
        let (numbers, units) = self.take();
        for number in numbers {
            host.close(&number);
            stopped.insert(number);
        }
        for unit in units {
            held.remove(&unit);
        }
    }

    fn pending(&self) -> MutexGuard<'_, Pending> {
        // Two lists stay usable whatever a panicking holder of the lock did.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::drive::Feed;
    use crate::feed::{FeedParts, LocalFeed};
    use crate::sessiontask::tests::launching;
    use kapel_core::core::Core;
    use std::time::{Duration, Instant};

    #[test]
    fn take_empties_what_every_clone_wrote() {
        let stops = OwnerStops::default();
        stops.clone().close_sessions(&["7".to_owned()]);
        stops.clone().left_queue(&["U-001".to_owned()]);
        assert_eq!(stops.take(), (vec!["7".to_owned()], vec!["U-001".to_owned()]));
        assert_eq!(stops.take(), Pending::default());
    }

    #[test]
    fn the_feed_closes_a_stopped_session_without_ending_its_turn_and_holds_a_left_unit_no_longer()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-ownerstops-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let project = r#"
            name = "demo"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            roles.executor = { model = "model-a", effort = "medium" }
            roles.reviewer = { model = "model-b", effort = "high" }
        "#;
        let host = Arc::new(Host::new()?);
        let mut feed = LocalFeed::new(FeedParts {
            repo: dir.clone(),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::clone(&host),
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        host.launch(launching("sh")?)?;
        // Lets the result line arrive, so the feed reads it after the stop.
        std::thread::sleep(Duration::from_millis(500));
        feed.held.insert("U-001".to_owned());
        feed.stops().close_sessions(&["7".to_owned()]);
        feed.stops().left_queue(&["U-001".to_owned()]);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !feed.finished.contains("7") && Instant::now() < deadline {
            assert!(feed.signals(&mut core).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(feed.finished.contains("7"));
        assert!(feed.held.is_empty());
        let ends = ["session_dropped", "executor_nudged", "executor_gave_up"];
        let mut events = core.events_after(0).iter();
        assert!(!events.any(|event| ends.contains(&event.event().kind.as_str())));
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
