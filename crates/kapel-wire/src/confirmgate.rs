//! An added existing project gets no unit and no compose before the owner confirms its view (R-111, R-114).

use crate::centerapply::ApplyError;
use crate::pick::statuses;
use crate::viewimpact::redirect_unit;
use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_model::UnitStatus;
use kapel_project::card::ProjectKind;
use kapel_project::registry::registry;
use kapel_project::steplog::progress;
use kapel_project::template::Step;

/// Whether the project is a registered existing one that the program added (`project_created`, so the template
/// runs for it) and that has not passed the View confirmation step. Without that event there is no confirm step.
pub fn awaits_confirm(project: &str, events: &[Recorded]) -> bool {
    let registered = registry(events).into_iter().find(|reg| reg.card.name == project);
    registered.is_some_and(|reg| reg.card.kind == ProjectKind::Existing)
        && events
            .iter()
            .map(Recorded::event)
            .any(|e| e.kind == "project_created" && e.project == project)
        && matches!(
            progress(project, events).next(),
            Some(Step::Description | Step::Principles | Step::Requirements | Step::ViewConfirmation)
        )
}

/// Once for the project, at its View confirmation: tells the center that the confirmed view `retelling` reaches every
/// unit made before it (view_redirected, data id "confirm"), so the center decides each and give-out holds them
/// meanwhile. A running unit is parked as `apply_view` parks it; a Done, Merged or Dropped one is left. Returns the
/// parked units; a second call records nothing.
pub fn recheck_made_units(core: &mut Core, project: &str, retelling: &str) -> Result<Vec<String>, ApplyError> {
    let mut earlier = core.events_after(0).iter().map(Recorded::event);
    let told = |e: &kapel_journal::Event| e.project == project && e.kind == "view_redirected";
    if earlier.any(|e| told(e) && e.data.as_ref().is_some_and(|d| d["id"] == "confirm")) {
        return Ok(Vec::new());
    }
    let mut units: Vec<_> = statuses(core, project)
        .into_iter()
        .filter(|(_, status)| !matches!(status, UnitStatus::Done | UnitStatus::Merged | UnitStatus::Dropped))
        .map(|(unit, _)| unit)
        .collect();
    units.sort();
    core.batch(|core| {
        let mut parked = Vec::new();
        for unit in units {
            if redirect_unit(core, project, &unit, "confirm", retelling, true)? {
                parked.push(unit);
            }
        }
        Ok(parked)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::centercase::{CaseKind, open_cases};
    use crate::giveout::GiveOutInputs;
    use crate::pick::{LoopContext, give_out_ready, statuses};
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_metrics::settings::Settings;
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::{MoveProof, UsageReading, parse_plan};
    use kapel_project::registry::{register_next, registration_event};
    use kapel_project::steplog::step_event;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const PLAN: &str = r#"
        wave = 1
        item = [{ id = "P-1", title = "t", parent = ["R-1"], wave = 1 }, { id = "P-2", title = "t", wave = 1 }]
        [[unit]]
        id = "U-1"
        item = "P-1"
        title = "t"
        files = ["a.rs"]
        size = 50
        check = "cargo test"
        what = "w"
    "#;

    #[test]
    fn an_added_existing_project_waits_for_the_confirmed_view() -> Outcome {
        let dir = TestDir::new("confirmgate", "added")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let default = Package {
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
        let who = draft_in("demo", "x", Role::Program, None, serde_json::json!({})).who;
        let reg = register_next(&[], "demo", ProjectKind::Existing, &default).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who.clone())?)?;
        assert!(!awaits_confirm("demo", core.events_after(0)));
        let mut created = draft_in("demo", "project_created", Role::Program, None, serde_json::json!({}));
        created.project = "demo".into();
        core.record(created)?;
        for passed in Step::all().into_iter().take_while(|s| *s != Step::ViewConfirmation) {
            core.record(step_event("demo", passed, who.clone()))?;
        }
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let reading = UsageReading { percent: 10 };
        let uncomposed = |core: &Core| -> Vec<String> {
            let cases = open_cases(core.events_after(0), "demo", &plan).into_iter();
            let empty = cases.filter(|c| c.kind == CaseKind::Uncomposed);
            empty.map(|c| c.unit).collect()
        };
        let picked = give_out_ready(&mut core, &ctx, reading).map_err(|e| format!("{e:?}"))?;
        assert_eq!(picked.unit, None);
        assert_eq!(statuses(&core, "demo").get("U-1"), Some(&UnitStatus::InList));
        assert!(uncomposed(&core).is_empty());
        core.record(step_event("demo", Step::ViewConfirmation, who))?;
        let picked = give_out_ready(&mut core, &ctx, reading).map_err(|e| format!("{e:?}"))?;
        assert_eq!(picked.unit.as_deref(), Some("U-1"));
        assert_eq!(uncomposed(&core), ["P-2"]);
        Ok(())
    }

    #[test]
    fn units_made_before_the_confirm_are_rechecked_once() -> Outcome {
        let dir = TestDir::new("confirmgate", "recheck")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let unit = |id: &str| format!("[[unit]]\nid='{id}'\nitem='P-1'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
        let plan = parse_plan(&(PLAN.to_string() + &unit("U-2") + &unit("U-3"))).map_err(|e| format!("{e:?}"))?;
        let (list, run, drop) = (UnitStatus::InList, UnitStatus::Running, UnitStatus::Dropped);
        let moves = [
            ("U-1", list, Role::Program),
            ("U-2", list, Role::Program),
            ("U-2", run, Role::Program),
        ];
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for (unit, to, who) in moves
            .into_iter()
            .chain([("U-3", list, Role::Program), ("U-3", drop, Role::Center)])
        {
            record_move_in(&mut core, "demo", unit, to, who, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let default = Package {
            version: Version(1),
            elements: vec![],
            docs: vec![],
        };
        let who = draft_in("demo", "x", Role::Program, None, serde_json::json!({})).who;
        let reg = register_next(&[], "demo", ProjectKind::Existing, &default).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who.clone())?)?;
        let mut created = draft_in("demo", "project_created", Role::Program, None, serde_json::json!({}));
        created.project = "demo".into();
        core.record(created)?;
        for passed in Step::all().into_iter().take_while(|s| *s != Step::ViewConfirmation) {
            core.record(step_event("demo", passed, who.clone()))?;
        }
        core.record(step_event("demo", Step::ViewConfirmation, who))?;
        let parked = recheck_made_units(&mut core, "demo", "told").map_err(|e| e.to_string())?;
        assert_eq!(parked, ["U-2"]);
        let mut seen = open_cases(core.events_after(0), "demo", &plan);
        seen.retain(|c| c.kind == CaseKind::Redirected);
        seen.sort_by(|a, b| a.unit.cmp(&b.unit));
        let got: Vec<_> = seen.iter().map(|c| c.unit.as_str()).collect();
        assert_eq!(got, ["U-1", "U-2"]);
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let held = give_out_ready(&mut core, &ctx, UsageReading { percent: 10 }).map_err(|e| format!("{e:?}"))?;
        assert_eq!(held.unit, None);
        assert_eq!(statuses(&core, "demo").get("U-1"), Some(&UnitStatus::InList));
        let recorded = core.events_after(0).len();
        assert!(
            recheck_made_units(&mut core, "demo", "told")
                .map_err(|e| e.to_string())?
                .is_empty()
        );
        assert_eq!(core.events_after(0).len(), recorded);
        Ok(())
    }
}
