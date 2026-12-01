//! What an archive stops: give-out and queued runs (R-134).

use crate::archive::archived;
use kapel_journal::Recorded;
use kapel_runs::list::Run;
use kapel_runs::run::RunId;

/// Whether the project gets new give-outs: not while it is archived.
pub fn gives_out(project: &str, events: &[Recorded]) -> bool {
    !archived(project, events)
}

/// The waiting runs an archived project takes out of the queue, in queue order, for the caller to cancel.
pub fn runs_to_leave(project: &str, events: &[Recorded], queued: &[Run]) -> Vec<RunId> {
    if !archived(project, events) {
        return Vec::new();
    }
    queued
        .iter()
        .filter(|run| run.project.0 == project)
        .map(|run| run.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{archive_project, return_project};
    use crate::card::{ProjectKind, register};
    use crate::registry::registration_event;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Journal, Who, read_all};
    use kapel_model::Role;
    use kapel_runs::run::{ProjectId, Requirements, RunKind};

    fn run(id: u64, project: &str) -> Run {
        Run {
            id: RunId(id),
            project: ProjectId(project.into()),
            kind: RunKind::Short,
            requirements: Requirements::default(),
            enqueued_at: id,
        }
    }

    #[test]
    fn an_archive_stops_only_its_own_project_until_the_return() -> Result<(), Box<dyn std::error::Error>> {
        let owner = || Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let package = Package {
            version: Version(1),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        };
        let dir = std::env::temp_dir().join(format!("kapel-project-effects-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        for project in ["p", "q"] {
            let reg = register(1, project, ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
            journal.append(registration_event(&reg, owner())?)?;
        }
        let queued = [run(1, "p"), run(2, "q"), run(3, "p"), run(4, "q")];

        journal.append(archive_project("p", &read_all(&path)?.events, owner()).map_err(|e| format!("{e:?}"))?)?;
        let events = read_all(&path)?.events;
        assert!(!gives_out("p", &events));
        assert_eq!(runs_to_leave("p", &events, &queued), [RunId(1), RunId(3)]);
        assert!(gives_out("q", &events));
        assert!(runs_to_leave("q", &events, &queued).is_empty());

        journal.append(return_project("p", &events, owner()).map_err(|e| format!("{e:?}"))?)?;
        let events = read_all(&path)?.events;
        for project in ["p", "q"] {
            assert!(gives_out(project, &events));
            assert!(runs_to_leave(project, &events, &queued).is_empty());
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
