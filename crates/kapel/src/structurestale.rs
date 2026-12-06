//! Which requirements a new baseline changed since the structure was last made (R-028, R-046).

use crate::viewpending::view_why;
use kapel_journal::Recorded;
use kapel_project::baselinelog::{current, entries};
use kapel_project::steplog::{first_baseline, progress};
use kapel_wire::viewchange::view_record;
use std::collections::BTreeSet;

const STRUCTURE_UPDATED: &str = "structure_updated";

/// The structure is behind the requirements: the newest baseline and the requirements it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stale {
    pub baseline: u32,
    pub requirements: Vec<u16>,
}

/// The stale structure of the project; none when the template is not complete or the structure is up to date.
pub fn stale(project: &str, events: &[Recorded]) -> Option<Stale> {
    if progress(project, events).next().is_some() {
        return None;
    }
    let latest = current(project, events)?;
    let updated = events.iter().map(Recorded::event);
    let updated = updated.filter(|e| e.project == project && e.kind == STRUCTURE_UPDATED);
    let made = updated.filter_map(|e| u32::try_from(e.data.as_ref()?.get("baseline")?.as_u64()?).ok());
    let known = made.last().or_else(|| first_baseline(project, events))?;
    if latest <= known {
        return None;
    }
    let prefix = view_why("");
    let mut requirements = BTreeSet::new();
    for entry in entries(project, events).into_iter().filter(|e| e.number > known) {
        if let Some(id) = entry.why.strip_prefix(&prefix) {
            if let Some(record) = view_record(events, project, id) {
                requirements.extend(record.requirements());
            }
        }
    }
    Some(Stale {
        baseline: latest,
        requirements: requirements.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::wire_register::register_event;
    use kapel_core::core::Core;
    use kapel_journal::{Event, Who};
    use kapel_model::Role;
    use kapel_project::card::ProjectKind;
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step;
    use kapel_wire::viewchange::{record_request, record_retelling};
    use serde_json::{Value, json};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn who() -> Who {
        Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        }
    }

    fn put(core: &mut Core, kind: &str, data: Value) -> R {
        let event = Event {
            kind: kind.to_string(),
            data: Some(data),
            ..step_event("p", Step::BaseVersion, who())
        };
        core.record(event)?;
        Ok(())
    }

    /// A project "p" with the whole template done (first baseline 1) and views view-1 on R-3, R-1 and view-2 on R-3, R-2.
    fn setup(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("structurestale", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let (_, registered) = register_event(&[], "p", ProjectKind::New, who())?.ok_or("registered")?;
        core.record(registered)?;
        for step in Step::all() {
            if step == Step::BaseVersion {
                put(&mut core, "project_step_done", json!({"step": step, "baseline": 1}))?;
            } else {
                core.record(step_event("p", step, who()))?;
            }
        }
        for requirements in [[3, 1], [3, 2]] {
            let id = record_request(&mut core, "p", "text").map_err(|e| format!("{e:?}"))?;
            record_retelling(&mut core, "p", &id, "told", &requirements).map_err(|e| format!("{e:?}"))?;
        }
        Ok((dir, core))
    }

    fn baseline(core: &mut Core, number: u32, why: &str) -> R {
        let data = json!({"number": number, "requirements_sha256": "s", "what": "w", "why": why});
        put(core, "baseline_made", data)
    }

    #[test]
    fn a_new_baseline_names_the_sorted_union_of_the_requirements_of_its_views() -> R {
        let (_dir, mut core) = setup("union")?;
        assert_eq!(stale("p", core.events_after(0)), None);
        baseline(&mut core, 2, &view_why("view-2"))?;
        baseline(&mut core, 3, &view_why("view-1"))?;
        let found = stale("p", core.events_after(0));
        assert_eq!(
            found,
            Some(Stale {
                baseline: 3,
                requirements: vec![1, 2, 3]
            })
        );
        Ok(())
    }

    #[test]
    fn a_structure_update_hides_older_baselines_and_a_hand_made_one_names_nothing() -> R {
        let (_dir, mut core) = setup("update")?;
        baseline(&mut core, 2, &view_why("view-1"))?;
        put(&mut core, STRUCTURE_UPDATED, json!({"baseline": 2}))?;
        assert_eq!(stale("p", core.events_after(0)), None);
        baseline(&mut core, 3, "by hand")?;
        let found = stale("p", core.events_after(0));
        assert_eq!(
            found,
            Some(Stale {
                baseline: 3,
                requirements: Vec::new()
            })
        );
        Ok(())
    }
}
