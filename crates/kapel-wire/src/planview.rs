//! The plan the served loop builds from: the journal's cuts, new titles and duplicate marks, then the intake of items (R-031, R-032).

use crate::centerplan::with_cuts;
use crate::duplicate::merged;
use crate::outcomeview::with_outcomes;
use crate::planintake::{Reject, accepted, known_parents, linked, rejected};
use kapel_journal::Recorded;
use kapel_plan::PlanFile;

/// A view of the base plan from the journal.
pub struct PlanView {
    /// The plan with the center's cuts and overridden titles, duplicates merged, without the rejected items and their units.
    pub plan: PlanFile,
    pub rejects: Vec<Reject>,
    /// The known parents and the items linked to them, for the give-out link check.
    pub linked: Vec<String>,
}

/// The view of the project's plan; `requirements` are the ids of the requirements document.
pub fn view(plan: &PlanFile, events: &[Recorded], project: &str, requirements: &[String]) -> PlanView {
    let titled = with_outcomes(&with_cuts(plan, events, project), events, project);
    let cut = merged(&titled, events, project);
    let known = known_parents(events, project, requirements);
    let rejects = rejected(&cut, &known);
    let plan = accepted(&cut, &rejects);
    let linked = linked(&plan, &known);
    PlanView { plan, rejects, linked }
}
