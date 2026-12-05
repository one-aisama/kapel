//! Baseline entries of the requirements in the journal: the first from the base version step.

use crate::steplog::baseline;
use kapel_journal::Recorded;
use serde_json::Value;

const STEP_DONE: &str = "project_step_done";

/// One baseline version of the requirements with its record of what and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub number: u32,
    pub sha: String,
    pub what: String,
    pub why: String,
}

fn text(data: &Value, key: &str) -> String {
    data.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// The entries of the project: only the first baseline, from the counted base version step.
pub fn entries(project: &str, events: &[Recorded]) -> Vec<Entry> {
    let Some(first) = baseline(project, events) else {
        return Vec::new();
    };
    let sha = events
        .iter()
        .map(Recorded::event)
        .filter(|event| event.project == project && event.kind == STEP_DONE)
        .filter_map(|event| event.data.as_ref())
        .find(|data| data.get("baseline").and_then(Value::as_u64) == Some(u64::from(first)))
        .map(|data| text(data, "requirements_sha256"))
        .unwrap_or_default();
    vec![Entry {
        number: first,
        sha,
        what: "first baseline".to_string(),
        why: "template".to_string(),
    }]
}

/// The number of the latest baseline.
pub fn current(project: &str, events: &[Recorded]) -> Option<u32> {
    entries(project, events).last().map(|entry| entry.number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{ProjectKind, register};
    use crate::registry::registration_event;
    use crate::steplog::step_event;
    use crate::template::Step;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Event, Journal, Who, read_all};
    use kapel_model::Role;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn who() -> Who {
        Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        }
    }

    /// Writes the events through a journal in a temp folder and reads them back.
    fn journaled(name: &str, events: Vec<Event>) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-baselinelog-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        for event in events {
            journal.append(event)?;
        }
        let read = read_all(&path)?.events;
        std::fs::remove_dir_all(&dir)?;
        Ok(read)
    }

    /// The events of a new project "p" up to its base version step, with the first sha "a".
    fn based() -> Result<Vec<Event>, Box<dyn std::error::Error>> {
        let element = Element {
            id: "a".into(),
            kind: ElementKind::Guard,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "x".into(),
        };
        let package = Package {
            version: Version(1),
            elements: vec![element],
            docs: vec![],
        };
        let reg = register(1, "p", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        let mut events = vec![registration_event(&reg, who())?];
        let steps = [
            Step::Description,
            Step::Principles,
            Step::Requirements,
            Step::ViewConfirmation,
        ];
        events.extend(steps.map(|step| step_event("p", step, who())));
        let data = serde_json::json!({ "step": Step::BaseVersion, "baseline": 1, "requirements_sha256": "a" });
        events.push(Event {
            data: Some(data),
            ..step_event("p", Step::BaseVersion, who())
        });
        Ok(events)
    }

    #[test]
    fn the_first_baseline_comes_from_the_base_version_step() -> Outcome {
        let events = journaled("first", based()?)?;
        let list = entries("p", &events);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].number, list[0].sha.as_str()), (1, "a"));
        assert_eq!(
            (list[0].what.as_str(), list[0].why.as_str()),
            ("first baseline", "template")
        );
        assert_eq!(current("p", &events), Some(1));
        assert_eq!(current("q", &events), None);
        Ok(())
    }
}
