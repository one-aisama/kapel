//! An added existing project gets no unit and no compose before the owner confirms its view (R-111, R-114).

use kapel_journal::Recorded;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::centercase::{CaseKind, open_cases};
    use crate::giveout::GiveOutInputs;
    use crate::pick::{LoopContext, give_out_ready, statuses};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_metrics::settings::Settings;
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::{UsageReading, parse_plan};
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
        core.record(step_event("demo", Step::ViewConfirmation, who.clone()))?;
        // The Skeleton step gates an added existing project too, so it is passed before the first unit.
        for passed in Step::all()
            .into_iter()
            .skip_while(|s| *s != Step::ViewConfirmation)
            .skip(1)
        {
            core.record(step_event("demo", passed, who.clone()))?;
            if passed == Step::Skeleton {
                break;
            }
        }
        let picked = give_out_ready(&mut core, &ctx, reading).map_err(|e| format!("{e:?}"))?;
        assert_eq!(picked.unit.as_deref(), Some("U-1"));
        assert_eq!(uncomposed(&core), ["P-2"]);
        Ok(())
    }
}
