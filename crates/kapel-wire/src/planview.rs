//! The plan the served loop builds from: the journal's cuts, outcomes and duplicate marks, then the intake (R-031, R-032).

use crate::centerplan::with_cuts;
use crate::duplicate::merged;
use crate::outcomeview::with_outcomes;
use crate::planintake::{Reject, accepted, known_parents, linked, rejected};
use crate::planrebuild::Events;
use kapel_plan::PlanFile;

/// A view of the base plan from the journal.
pub struct PlanView {
    /// The plan with the center's cuts and outcomes applied, duplicates merged, without the rejected items and their units.
    pub plan: PlanFile,
    pub rejects: Vec<Reject>,
    /// The known parents and the items linked to them, for the give-out link check.
    pub linked: Vec<String>,
}

/// The view of the project's plan; `requirements` are the ids of the requirements document.
pub fn view<'a>(plan: &PlanFile, events: impl Events<'a>, project: &'a str, requirements: &[String]) -> PlanView {
    // Removed items come back before the cuts, which so apply to their units; then the journalled items get new titles.
    let restored = with_outcomes(plan, events.clone(), project);
    let titled = with_outcomes(&with_cuts(&restored, events.clone(), project), events.clone(), project);
    let cut = merged(&titled, events.clone(), project);
    let known = known_parents(events, project, requirements);
    let rejects = rejected(&cut, &known);
    let plan = accepted(&cut, &rejects);
    let linked = linked(&plan, &known);
    PlanView { plan, rejects, linked }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_plan::parse_plan;
    use serde_json::json;

    #[test]
    fn the_project_events_of_the_index_give_the_same_view_as_all_events() -> Result<(), Box<dyn std::error::Error>> {
        let unit = |id| format!("[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\ndeps=[]\nfiles=[]\nsize=9\nwhat='w'\n");
        let plan = parse_plan(&format!("wave=1\n{}{}", unit("A"), unit("B"))).map_err(|e| format!("{e:?}"))?;
        let dir = TestDir::new("planview", "indexed")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (project, unit) in [("other", "A"), ("kapel", "B")] {
            let part = json!({"title": "p", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
            let data = json!({"outcome": "cut", "ids": [format!("{unit}1")], "parts": [part]});
            core.record(draft_in(project, "center_decision", Role::Center, Some(unit), data))?;
        }
        let of_project = core.events_of("kapel");
        let new = view(&plan, of_project.iter().copied(), "kapel", &[]);
        let old = view(&plan, core.events_after(0), "kapel", &[]);
        assert_eq!(
            (&new.plan, &new.rejects, &new.linked),
            (&old.plan, &old.rejects, &old.linked)
        );
        assert_ne!(new.plan, plan);
        Ok(())
    }
}
