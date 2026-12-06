//! The desk that re-baselines the requirements after a confirmed view change, in a thread of its own (R-046, R-028).

use crate::projectfiles::load_project_or;
use crate::viewpending::{pending, view_why};
use crate::wire_rebaseline::{Made, Stop, make_rebaseline, raise_waiting};
use crate::wire_steps::StepEnv;
use kapel_core::core::Core;
use kapel_journal::Who;
use kapel_model::Role;
use kapel_project::baselinelog::entries;
use kapel_wire::planrebuild::from_journal;
use kapel_wire::word::words_from_events;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

/// What a review was started for: the view id, the sha of the requirements and the number of owner words.
type Key = (String, String, usize);

/// The re-baseline review of one project, at most one at a time.
#[derive(Default)]
pub struct ViewRebase {
    running: Option<JoinHandle<Result<Made, Stop>>>,
    tried: Option<Key>,
}

impl ViewRebase {
    /// Joins a finished review and records its outcome, or starts one for the pending view; never waits for a review.
    pub fn advance(&mut self, core: &mut Core, project: &str, folder: &Path, env: &Arc<StepEnv>) {
        if let Some(handle) = self.running.take_if(|handle| handle.is_finished()) {
            match handle.join() {
                Ok(Ok(made)) => {
                    if let Err(error) = record_made(core, made) {
                        eprintln!("re-baseline not recorded: {error}");
                    }
                }
                Ok(Err(Stop::Waiting(waiting))) => {
                    let events = core.events_after(0).to_vec();
                    let raised = load_project_or(folder, |name| from_journal(&events, name))
                        .and_then(|files| raise_waiting(core, project, &files.requirements, &waiting));
                    if let Err(error) = raised {
                        eprintln!("re-baseline waits, its questions failed: {error}");
                    }
                }
                Ok(Err(Stop::Refused(text))) => eprintln!("{text}"),
                Err(_) => eprintln!("re-baseline review stopped unexpectedly"),
            }
        }
        if self.running.is_some() {
            return;
        }
        let events = core.events_after(0).to_vec();
        let Some(view) = pending(&events, project) else {
            return;
        };
        let Ok(files) = load_project_or(folder, |name| from_journal(&events, name)) else {
            return;
        };
        let sha = format!("{:x}", Sha256::digest(&files.requirements));
        if entries(project, &events).last().is_none_or(|entry| entry.sha == sha) {
            return;
        }
        let key = (view.id.clone(), sha, words_from_events(&events).len());
        if self.tried.as_ref() == Some(&key) {
            return;
        }
        self.tried = Some(key);
        let (folder, env) = (folder.to_path_buf(), Arc::clone(env));
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        self.running = Some(thread::spawn(move || {
            make_rebaseline(&folder, &events, who, &view.retelling, &view_why(&view.id), &env)
        }));
    }
}

fn record_made(core: &mut Core, made: Made) -> Result<(), String> {
    for event in made.review {
        let seq = core.next_seq().map_err(|e| format!("{e:?}"))?;
        core.append(event.into_event(seq)).map_err(|e| format!("{e:?}"))?;
    }
    core.record(made.event).map_err(|e| format!("{e:?}"))?;
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::wire_rebaseline::tests::{based, core_of, stand_in};
    use crate::wire_steps::tests::Dir;
    use kapel_journal::Event;
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step;
    use kapel_wire::viewchange::{record_request, record_retelling};
    use serde_json::json;
    use std::time::{Duration, Instant};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// Calls advance until the journal has no review left in flight or two seconds passed.
    fn settle(desk: &mut ViewRebase, core: &mut Core, dir: &Dir, env: &Arc<StepEnv>) {
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            desk.advance(core, "demo", &dir.0, env);
            if desk.running.is_none() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn baselines(core: &Core) -> Vec<(u32, String)> {
        let entries = entries("demo", core.events_after(0));
        entries.into_iter().map(|e| (e.number, e.why)).collect()
    }

    fn impact(core: &mut Core) -> Outcome {
        let id = record_request(core, "demo", "text").map_err(|e| format!("{e:?}"))?;
        record_retelling(core, "demo", &id, "told", &[1]).map_err(|e| format!("{e:?}"))?;
        let event = Event {
            kind: "view_impact".into(),
            data: Some(json!({ "id": id })),
            ..step_event("demo", Step::BaseVersion, crate::wire_rebaseline::tests::who())
        };
        core.record(event)?;
        Ok(())
    }

    #[test]
    fn a_view_impact_with_changed_requirements_makes_baseline_two() -> Outcome {
        let dir = Dir::new("viewrebase")?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "pass")?);
        let mut desk = ViewRebase::default();
        impact(&mut core)?;
        settle(&mut desk, &mut core, &dir, &env);
        assert_eq!(baselines(&core).last(), Some(&(2, "view change view-1".to_string())));
        Ok(())
    }

    #[test]
    fn an_unchanged_requirements_file_gives_no_baseline() -> Outcome {
        let dir = Dir::new("viewrebase-same")?;
        let sha = format!(
            "{:x}",
            Sha256::digest(std::fs::read_to_string(dir.0.join("requirements.md"))?)
        );
        based(&dir, &sha)?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "pass")?);
        impact(&mut core)?;
        let mut desk = ViewRebase::default();
        settle(&mut desk, &mut core, &dir, &env);
        assert_eq!(baselines(&core).len(), 1);
        Ok(())
    }
}
