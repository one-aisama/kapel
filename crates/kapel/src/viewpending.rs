//! Which confirmed view change still waits for a baseline of the requirements (R-046, R-028).

use kapel_journal::Recorded;
use kapel_project::baselinelog::entries;
use kapel_wire::viewchange::view_record;

const IMPACT: &str = "view_impact";

/// A view change whose impact is recorded but whose baseline is not made yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingView {
    pub id: String,
    pub retelling: String,
}

/// The why text of the baseline entry that answers the view change `id`.
pub fn view_why(id: &str) -> String {
    format!("view change {id}")
}

/// The latest view of the project with an impact and no baseline entry with its why; none when all have one.
pub fn pending(events: &[Recorded], project: &str) -> Option<PendingView> {
    let whys: Vec<String> = entries(project, events).into_iter().map(|entry| entry.why).collect();
    let impacts = events.iter().map(Recorded::event);
    let impacts = impacts.filter(|e| e.project == project && e.kind == IMPACT);
    let ids: Vec<&str> = impacts.filter_map(|e| e.data.as_ref()?.get("id")?.as_str()).collect();
    ids.into_iter()
        .rev()
        .filter(|id| !whys.contains(&view_why(id)))
        .find_map(|id| {
            let record = view_record(events, project, id)?;
            Some(PendingView {
                id: id.to_string(),
                retelling: record.retelling().to_string(),
            })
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

    /// A project "p" with its first baseline and the views view-1 and view-2 told, none with an impact yet.
    fn setup(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("viewpending", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let (_, registered) = register_event(&[], "p", ProjectKind::New, who())?.ok_or("registered")?;
        core.record(registered)?;
        for step in Step::all().into_iter().take_while(|step| *step != Step::BaseVersion) {
            core.record(step_event("p", step, who()))?;
        }
        put(
            &mut core,
            "project_step_done",
            json!({"step": Step::BaseVersion, "baseline": 1}),
        )?;
        for retelling in ["first", "second"] {
            let id = record_request(&mut core, "p", "text").map_err(|e| format!("{e:?}"))?;
            record_retelling(&mut core, "p", &id, retelling, &[1]).map_err(|e| format!("{e:?}"))?;
        }
        Ok((dir, core))
    }

    fn baseline(core: &mut Core, number: u32, id: &str) -> R {
        let why = view_why(id);
        put(
            core,
            "baseline_made",
            json!({"number": number, "requirements_sha256": "s", "what": "w", "why": why}),
        )
    }

    #[test]
    fn a_view_waits_after_its_impact_until_a_baseline_entry_has_its_why() -> R {
        let (_dir, mut core) = setup("one")?;
        assert_eq!(pending(core.events_after(0), "p"), None);
        put(&mut core, IMPACT, json!({"id": "view-1"}))?;
        let waits = PendingView {
            id: "view-1".into(),
            retelling: "first".into(),
        };
        assert_eq!(pending(core.events_after(0), "p"), Some(waits));
        baseline(&mut core, 2, "view-1")?;
        assert_eq!(pending(core.events_after(0), "p"), None);
        Ok(())
    }

    #[test]
    fn an_older_view_with_its_baseline_and_a_newer_one_without_gives_the_newer() -> R {
        let (_dir, mut core) = setup("two")?;
        put(&mut core, IMPACT, json!({"id": "view-1"}))?;
        baseline(&mut core, 2, "view-1")?;
        put(&mut core, IMPACT, json!({"id": "view-2"}))?;
        let found = pending(core.events_after(0), "p");
        assert_eq!(
            found.map(|v| (v.id, v.retelling)),
            Some(("view-2".into(), "second".into()))
        );
        Ok(())
    }
}
