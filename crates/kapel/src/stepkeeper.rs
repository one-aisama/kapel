//! The step keeper: records the template steps of creation sessions and sends the next one (R-109, R-124, R-010).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_project::steplog::progress;
use kapel_runs::local::Limiter;

use crate::host::Host;
use crate::stepattempt::Attempt;
use crate::stepmail::{Creation, owner_words};
use crate::steprun::Running;
use crate::wire_projectcli::raise_item;
use crate::wire_steps::StepEnv;

const ALL_DONE: &str = "All template steps are done; building starts.";

/// Keeps the template steps of one new project going with its creation sessions.
pub struct StepKeeper {
    folder: PathBuf,
    env: Arc<StepEnv>,
    sessions: HashMap<String, Creation>,
    running: Option<Running>,
}

impl StepKeeper {
    /// A keeper of the project in `folder`; a project review has 10 minutes.
    pub fn new(folder: PathBuf, claude: String, limiter: Limiter) -> StepKeeper {
        let env = StepEnv {
            claude,
            limiter,
            review_timeout: Duration::from_secs(600),
        };
        StepKeeper {
            folder,
            env: Arc::new(env),
            sessions: HashMap::new(),
            running: None,
        }
    }

    /// Marks the session due for an attempt: its turn has ended.
    pub fn turn_ended(&mut self, session_number: &str) {
        self.sessions.entry(session_number.into()).or_default().due = true;
    }

    /// Takes a returned attempt, starts a due one and sends what the idle sessions wait for; never blocks.
    pub fn advance(&mut self, core: &mut Core, project: &str, host: &Host) -> Result<(), String> {
        if let Some(run) = self.running.take_if(|run| run.is_finished()) {
            self.returned(core, project, run)?;
        }
        if self.running.is_none() {
            let words = owner_words(project, core.events_after(0));
            let due = self.sessions.iter().find(|(_, s)| s.due || words > s.words);
            if let Some(number) = due.map(|(number, _)| number.clone()) {
                self.start(core.events_after(0), project, number);
            }
        }
        for (number, session) in &mut self.sessions {
            session.deliver(number, host);
        }
        Ok(())
    }

    /// Starts an attempt of the session `number` on the next step, if one is left.
    fn start(&mut self, events: &[Recorded], project: &str, number: String) {
        let words = owner_words(project, events);
        let Some(session) = self.sessions.get_mut(&number) else {
            return;
        };
        (session.due, session.words) = (false, words);
        let Some(step) = progress(project, events).next() else {
            return;
        };
        let refused = session.refused.clone();
        let (folder, env) = (self.folder.clone(), Arc::clone(&self.env));
        let run = Running::start(folder, env, events.to_vec(), number, step, words, refused);
        self.running = Some(run);
    }

    /// Applies what a finished attempt gave.
    fn returned(&mut self, core: &mut Core, project: &str, run: Running) -> Result<(), String> {
        let (number, step, words) = (run.number.clone(), run.step, run.words);
        let (tip, outcome) = run.join()?;
        let Some(session) = self.sessions.get_mut(&number) else {
            return Ok(());
        };
        match outcome {
            None => {}
            Some(Attempt::Done(event)) => {
                if progress(project, core.events_after(0)).next() != Some(step) {
                    return Ok(());
                }
                core.record(event).map_err(|error| format!("{error:?}"))?;
                if progress(project, core.events_after(0)).next().is_none() {
                    session.outbox.push(ALL_DONE.into());
                } else {
                    self.start(core.events_after(0), project, number);
                }
            }
            Some(Attempt::NotWritten) => session.not_written(project, core.events_after(0), step),
            Some(Attempt::WaitsWord) => {
                raise_item(core, &self.folder, step)?;
                session.waits(step);
            }
            Some(Attempt::Refused(text)) => {
                session.refused(step, tip, words, text, project, core.events_after(0));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remoteclone::core_git;
    use crate::wire_register::register_event;
    use crate::wire_steps::tests::Dir;
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::card::ProjectKind;
    use kapel_project::template::Step;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// Ends a turn of the session and advances until no attempt runs.
    fn turn(keeper: &mut StepKeeper, core: &mut Core, host: &Host) -> Result<(), String> {
        keeper.turn_ended("creation-1");
        loop {
            keeper.advance(core, "demo", host)?;
            if keeper.running.is_none() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn written_steps_are_recorded_up_to_the_one_that_waits_for_the_word() -> Outcome {
        let dir = Dir::new("keeper")?;
        core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl")).map_err(|e| format!("{e:?}"))?;
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        let (_, event) = register_event(&[], "demo", ProjectKind::New, who)?.ok_or("registered")?;
        core.record(event).map_err(|e| format!("{e:?}"))?;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), Limiter::default());
        let file = dir.0.join(".kapel/template/description.toml");
        let text = std::fs::read_to_string(&file)?;
        std::fs::remove_file(&file)?;
        let next = |core: &Core| progress("demo", core.events_after(0)).next();
        turn(&mut keeper, &mut core, &host)?;
        assert_eq!(next(&core), Some(Step::Description));
        std::fs::write(&file, text)?;
        for _ in 0..2 {
            turn(&mut keeper, &mut core, &host)?;
            assert_eq!(next(&core), Some(Step::ViewConfirmation));
        }
        let events = core.events_after(0).iter();
        let items = events.filter(|r| r.event().kind == "inbox_item_added").count();
        assert_eq!(items, 1);
        Ok(())
    }
}
