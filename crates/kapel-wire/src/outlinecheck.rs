//! Records whether the plan is detailed for the near wave only and gives the findings as text (R-034).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_reqs::outline::{OutlineFinding, inspect_outline};
use serde_json::{Value, json};

const FOUND: &str = "plan_outline_finding";

fn data_of(finding: OutlineFinding, wave: u32) -> Value {
    let (item, key, ids, name) = match finding {
        OutlineFinding::LaterItemHasUnits { item, units } => (item, "units", json!(units), "later_item_has_units"),
        OutlineFinding::NoCheck { item, unit } => (item, "unit", json!(unit), "no_check"),
        OutlineFinding::UnknownDependency { item, unit, .. } => (item, "unit", json!(unit), "unknown_dependency"),
        OutlineFinding::NoRequirement { item, unit } => (item, "unit", json!(unit), "no_requirement"),
    };
    json!({"item": item, key: ids, "finding": name, "wave": wave})
}

fn found<'a>(events: &'a [Recorded], project: &'a str) -> impl Iterator<Item = &'a Event> {
    let all = events.iter().map(Recorded::event);
    all.filter(move |e| e.kind == FOUND && e.project == project)
}

/// Writes one event per finding that the journal does not hold yet with the same data; returns their number.
pub fn record(core: &mut Core, project: &str, plan: &PlanFile) -> Result<usize, CoreError> {
    core.batch(|core| {
        let mut count = 0;
        for finding in inspect_outline(plan) {
            let data = data_of(finding, plan.wave);
            if found(core.events_after(0), project).any(|e| e.data.as_ref() == Some(&data)) {
                continue;
            }
            core.record(draft_in(project, FOUND, Role::Program, None, data))?;
            count += 1;
        }
        Ok(count)
    })
}

/// One line for each finding of the item recorded for the latest wave that has findings in the project.
pub fn lines(events: &[Recorded], project: &str, item: &str) -> String {
    let data = || found(events, project).filter_map(|e| e.data.as_ref());
    let latest = data().filter_map(|d| d["wave"].as_u64()).max();
    data()
        .filter(|d| d["item"].as_str() == Some(item) && d["wave"].as_u64() == latest)
        .map(|d| {
            let units = d.get("unit").or_else(|| d.get("units")).unwrap_or(&Value::Null);
            let name = d["finding"].as_str().unwrap_or_default();
            format!("Plan outline finding: {name} {units}\n")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centercase::{Case, CaseKind};
    use crate::centerfacts::case_prompt;
    use crate::testdir::TestDir;

    const PLAN: &str = "wave=1
item=[{id='P-1',title='near',wave=1},{id='P-2',title='far',wave=2}]
unit=[{id='U-1',item='P-1',title='a',what='a',files=[],size=1,check='tests'},
{id='U-2',item='P-2',title='b',what='b',files=[],size=1}]";

    #[test]
    fn findings_are_recorded_once_and_reach_the_case_prompt() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("outlinecheck", "once")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        assert_eq!(record(&mut core, "p", &plan)?, 2);
        assert_eq!(record(&mut core, "p", &plan)?, 0);
        let data: Vec<_> = found(core.events_after(0), "p")
            .filter_map(|e| e.data.clone())
            .collect();
        let want = [
            json!({"item": "P-1", "unit": "U-1", "finding": "no_requirement", "wave": 1}),
            json!({"item": "P-2", "units": ["U-2"], "finding": "later_item_has_units", "wave": 1}),
        ];
        assert_eq!(data, want);
        for (unit, line) in [
            ("U-1", "Plan outline finding: no_requirement \"U-1\"\n"),
            ("U-2", "Plan outline finding: later_item_has_units [\"U-2\"]\n"),
        ] {
            let case = Case {
                unit: unit.to_string(),
                kind: CaseKind::Stuck,
                seq: 0,
            };
            let text = case_prompt(core.events_after(0), "p", &plan, &case, &[], "/code");
            assert!(text.contains(line), "{text}");
            assert_eq!(text.matches("Plan outline finding").count(), 1);
        }
        // In the next wave P-2 is near: the findings of the earlier wave are no longer given.
        plan.wave = 2;
        assert_eq!(record(&mut core, "p", &plan)?, 2);
        assert_eq!(lines(core.events_after(0), "p", "P-1"), "");
        Ok(())
    }
}
