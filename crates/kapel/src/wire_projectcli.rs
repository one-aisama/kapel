//! Program commands that register a project and record its template steps on the journal of a stopped core (R-108, R-109, R-110).

use std::path::Path;

use crate::projectfiles::load_project;
use crate::wire_register::register_event;
use crate::wire_steps::{StepEnv, record_step};
use kapel_core::channel::UnixStream;
use kapel_core::core::Core;
use kapel_core::failures::core_stopped_cleanly;
use kapel_journal::Who;
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::steplog::progress;
use kapel_project::template::Step;

fn who(role: Role) -> Who {
    Who {
        role,
        session: None,
        env: None,
        model: None,
    }
}

/// Runs `work` on the journal of a stopped core and records the clean stop afterwards, whatever `work` returned.
fn on_stopped_core(
    journal: &Path,
    socket: &Path,
    work: impl FnOnce(&mut Core) -> Result<String, String>,
) -> Result<String, String> {
    if UnixStream::connect(socket).is_ok() {
        return Err(format!(
            "a core answers on {}: the journal has one writer",
            socket.display()
        ));
    }
    if let Some(folder) = journal.parent() {
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    let mut core = Core::open(journal).map_err(|e| format!("{}: {e:?}", journal.display()))?;
    let result = work(&mut core);
    let stopped = core
        .record(core_stopped_cleanly())
        .map(drop)
        .map_err(|e| format!("{e:?}"));
    result.and_then(|text| stopped.map(|()| text))
}

/// Registers the project of `project` as a new card; a repeat is an error.
pub fn register(journal: &Path, socket: &Path, project: &Path, kind: ProjectKind) -> Result<String, String> {
    let name = load_project(project)?.file.name;
    on_stopped_core(journal, socket, |core| {
        let (registration, event) = register_event(core.events_after(0), &name, kind, who(Role::Owner))?
            .ok_or_else(|| format!("{name} is already registered"))?;
        core.record(event).map_err(|e| format!("{e:?}"))?;
        let card = registration.card;
        Ok(format!(
            "project {} {}: {:?}, package version {}",
            card.number, card.name, card.kind, card.package.0
        ))
    })
}

/// Records the template step `step_name` of the project; returns the step done and the next one.
pub fn step(journal: &Path, socket: &Path, project: &Path, step_name: &str, env: &StepEnv) -> Result<String, String> {
    on_stopped_core(journal, socket, |core| {
        let step: Step = serde_json::from_value(step_name.into()).map_err(|_| format!("unknown step {step_name}"))?;
        let event = record_step(project, core.events_after(0), who(Role::Program), step, env)?;
        let name = event.project.clone();
        core.record(event).map_err(|e| format!("{e:?}"))?;
        let next = progress(&name, core.events_after(0)).next();
        Ok(format!(
            "step {} done; next {}",
            step.label(),
            next.map_or("none", Step::label)
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire_steps::tests::Dir;
    use kapel_core::channel::UnixListener;
    use kapel_journal::read_all;
    use kapel_runs::local::Limiter;
    use std::time::Duration;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn env() -> StepEnv {
        StepEnv {
            claude: "claude".into(),
            limiter: Limiter::default(),
            review_timeout: Duration::from_secs(1),
        }
    }

    fn kinds(journal: &Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        Ok(read_all(journal)?
            .events
            .iter()
            .map(|r| r.event().kind.clone())
            .collect())
    }

    #[test]
    fn register_then_a_repeat_is_refused_and_steps_follow() -> Outcome {
        let dir = Dir::new("cli-register")?;
        let (journal, socket) = (dir.0.join("sub/j.jsonl"), dir.0.join("s.sock"));
        let card = register(&journal, &socket, &dir.0, ProjectKind::New)?;
        assert_eq!(card, "project 1 demo: New, package version 1");
        let repeat = register(&journal, &socket, &dir.0, ProjectKind::New);
        assert_eq!(repeat, Err("demo is already registered".into()));
        let done = step(&journal, &socket, &dir.0, "description", &env())?;
        assert_eq!(done, "step Description done; next Principles");
        Ok(())
    }

    #[test]
    fn a_refused_step_journals_only_the_open_and_the_stop() -> Outcome {
        let dir = Dir::new("cli-refused")?;
        let socket = dir.0.join("s.sock");
        for (name, why) in [("bogus", "unknown step"), ("plan", "refused")] {
            let journal = dir.0.join(format!("{name}.jsonl"));
            let error = step(&journal, &socket, &dir.0, name, &env()).err().unwrap_or_default();
            assert!(error.contains(why), "{error}");
            assert_eq!(kinds(&journal)?, ["core_started", "core_stopped"]);
        }
        Ok(())
    }

    #[test]
    fn a_running_core_is_refused_and_the_journal_is_untouched() -> Outcome {
        let dir = Dir::new("cli-running")?;
        let (journal, socket) = (dir.0.join("j.jsonl"), dir.0.join("s.sock"));
        let _listener = UnixListener::bind(&socket)?;
        let refused = register(&journal, &socket, &dir.0, ProjectKind::New);
        assert!(refused.is_err_and(|e| e.contains("a core answers")));
        let refused = step(&journal, &socket, &dir.0, "description", &env());
        assert!(refused.is_err_and(|e| e.contains("a core answers")));
        assert!(!journal.exists());
        Ok(())
    }
}
