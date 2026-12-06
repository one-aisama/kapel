//! Baseline entries of the requirements in the journal: the first from the base version step, later ones from baseline_made.

use crate::steplog::first_baseline;
use kapel_journal::{Event, Recorded, Who};
use serde_json::Value;

const STEP_DONE: &str = "project_step_done";
const BASELINE_MADE: &str = "baseline_made";

/// Why a new baseline entry is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NoFirstBaseline,
    SameRequirements,
    BlankWhat,
    BlankWhy,
}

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

/// The entries of the project: the first baseline from the base version step, then the baseline_made events.
pub fn entries(project: &str, events: &[Recorded]) -> Vec<Entry> {
    let Some(first) = first_baseline(project, events) else {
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
    let mut list = vec![Entry {
        number: first,
        sha,
        what: "first baseline".to_string(),
        why: "template".to_string(),
    }];
    let later = events
        .iter()
        .map(Recorded::event)
        .filter(|event| event.project == project && event.kind == BASELINE_MADE)
        .filter_map(|event| event.data.as_ref())
        .filter_map(|data| {
            let number = u32::try_from(data.get("number")?.as_u64()?).ok()?;
            Some(Entry {
                number,
                sha: text(data, "requirements_sha256"),
                what: text(data, "what"),
                why: text(data, "why"),
            })
        });
    list.extend(later);
    list
}

/// The number of the latest baseline.
pub fn current(project: &str, events: &[Recorded]) -> Option<u32> {
    entries(project, events).last().map(|entry| entry.number)
}

/// Builds the baseline_made event with `seq` 0 for the caller to append.
pub fn event(project: &str, who: Who, events: &[Recorded], sha: &str, what: &str, why: &str) -> Result<Event, Refusal> {
    let all = entries(project, events);
    let latest = all.last().ok_or(Refusal::NoFirstBaseline)?;
    if latest.sha == sha {
        return Err(Refusal::SameRequirements);
    }
    if what.trim().is_empty() {
        return Err(Refusal::BlankWhat);
    }
    if why.trim().is_empty() {
        return Err(Refusal::BlankWhy);
    }
    Ok(Event {
        seq: 0,
        kind: BASELINE_MADE.to_string(),
        project: project.to_string(),
        who,
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(serde_json::json!({
            "number": latest.number + 1, "requirements_sha256": sha, "what": what, "why": why,
        })),
    })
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

    fn made(project: &str, number: u32, sha: &str, what: &str) -> Event {
        let data = serde_json::json!({
            "number": number, "requirements_sha256": sha, "what": what, "why": "owner view changed"
        });
        Event {
            kind: "baseline_made".to_string(),
            project: project.to_string(),
            data: Some(data),
            ..step_event("p", Step::BaseVersion, who())
        }
    }

    #[test]
    fn later_baselines_follow_in_journal_order_and_skip_other_projects() -> Outcome {
        let mut all = based()?;
        all.push(made("p", 2, "b", "added a view"));
        all.push(made("q", 9, "z", "other project"));
        all.push(made("p", 3, "c", "changed a view"));
        let events = journaled("later", all)?;
        let list = entries("p", &events);
        let numbers: Vec<u32> = list.iter().map(|entry| entry.number).collect();
        assert_eq!(numbers, vec![1, 2, 3]);
        assert_eq!((list[2].sha.as_str(), list[2].what.as_str()), ("c", "changed a view"));
        assert_eq!(list[1].why, "owner view changed");
        assert_eq!(current("p", &events), Some(3));
        Ok(())
    }

    #[test]
    fn event_refuses_no_first_baseline_the_same_sha_and_blank_words() -> Outcome {
        let none = journaled("none", vec![])?;
        assert_eq!(
            event("p", who(), &none, "b", "w", "y").err(),
            Some(Refusal::NoFirstBaseline)
        );
        let events = journaled("refuse", based()?)?;
        let cases = [
            ("a", "w", "y", Refusal::SameRequirements),
            ("b", " ", "y", Refusal::BlankWhat),
            ("b", "w", "", Refusal::BlankWhy),
        ];
        for (sha, what, why, refusal) in cases {
            assert_eq!(event("p", who(), &events, sha, what, why).err(), Some(refusal));
        }
        Ok(())
    }

    #[test]
    fn the_made_event_is_appended_and_read_back_with_the_next_number() -> Outcome {
        let mut written = based()?;
        let before = journaled("before", written.clone())?;
        written.push(event("p", who(), &before, "b", "split R-1", "too long").map_err(|e| format!("{e:?}"))?);
        let events = journaled("after", written)?;
        let second = Entry {
            number: 2,
            sha: "b".into(),
            what: "split R-1".into(),
            why: "too long".into(),
        };
        assert_eq!(entries("p", &events).last(), Some(&second));
        assert_eq!(current("p", &events), Some(2));
        Ok(())
    }
}
