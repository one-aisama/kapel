//! The spots a safety-net hold names in the journal, and the spots a done safety net covers (R-111).

use crate::base::draft_in;
use crate::declaredvalue::effective_settings;
use crate::safetynet::SAFETY_NET;
use kapel_core::core::{Core, CoreError};
use kapel_env::declared::Value as Declared;
use kapel_journal::Recorded;
use kapel_model::{Role, UnitStatus};
use kapel_plan::PlanFile;
use serde_json::json;
use std::collections::HashMap;

/// The journal kind of one hot spot that held a unit; the data is `{"spot": path}`.
pub const SAFETY_NET_HELD: &str = "safety_net_held";

/// True unless the effective setting safety_nets of the project is off; settings that cannot be read
/// keep the holds.
pub(crate) fn safety_nets_on(events: &[Recorded], project: &str) -> bool {
    let off = Declared::Text("off".into());
    effective_settings(events, project).map_or(true, |all| {
        !all.iter()
            .any(|e| e.setting.declaration.name == "safety_nets" && e.setting.current == off)
    })
}

/// Records `safety_net_held` for each spot that the project has no such event for.
pub(crate) fn record_spots_held(core: &mut Core, project: &str, unit: &str, spots: &[String]) -> Result<(), CoreError> {
    for spot in spots {
        let data = json!({ "spot": spot });
        let known = core
            .events_after(0)
            .iter()
            .map(|r| r.event())
            .any(|e| e.project == project && e.kind == SAFETY_NET_HELD && e.data.as_ref() == Some(&data));
        if !known {
            core.record(draft_in(project, SAFETY_NET_HELD, Role::Program, Some(unit), data))?;
        }
    }
    Ok(())
}

/// The spots named by a done safety-net unit, or by a safety-net item whose units are all done or
/// dropped, at least one of them done.
pub(crate) fn covered_spots(plan: &PlanFile, statuses: &HashMap<String, UnitStatus>) -> Vec<String> {
    let done = |id: &str| statuses.get(id) == Some(&UnitStatus::Done);
    let units = plan.units.iter().filter(|u| done(&u.id)).map(|u| &u.title);
    let items = plan.items.iter().filter(|item| {
        let own = || plan.units.iter().filter(|u| u.item == item.id);
        own().any(|u| done(&u.id)) && own().all(|u| done(&u.id) || statuses.get(&u.id) == Some(&UnitStatus::Dropped))
    });
    units
        .chain(items.map(|i| &i.title))
        .filter_map(|title| Some(title.strip_prefix(SAFETY_NET)?.trim().to_string()))
        .collect()
}
